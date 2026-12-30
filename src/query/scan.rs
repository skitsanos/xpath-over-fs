//! Streaming traversal for the small set of shapes recognized by plan.rs.
//! All directory scans use the same validation, budget and classification as
//! the reference tree. Size aggregates defer reads until discovery succeeds.

use super::plan::{FileTest, Plan};
use super::{EvaluationError, EvaluationStats, QueryLimits, QueryValue, ResultEntry, ResultNode};
use crate::native::{self, Access, ListingErrors};
use crate::{NodeKind, TreeError};
use std::ffi::OsStr;
use std::fs::DirEntry;
use std::path::{Path, PathBuf};

struct Scan<'a> {
    plan: Plan<'a>,
    pending: Vec<ResultEntry>,
    matches: Vec<ResultNode>,
    sizes: Vec<PathBuf>,
    count: usize,
    invalid: Option<TreeError>,
    stats: EvaluationStats,
}

pub(super) fn evaluate(
    plan: Plan<'_>,
    root: PathBuf,
    limits: QueryLimits,
    access: &Access,
) -> Result<(QueryValue, EvaluationStats), EvaluationError> {
    evaluate_with_size(plan, root, limits, access, |path| {
        native::attribute_metadata(path, false).map(|metadata| metadata.len())
    })
}

fn evaluate_with_size(
    plan: Plan<'_>,
    root: impl Into<PathBuf>,
    limits: QueryLimits,
    access: &Access,
    read_size: impl FnMut(&Path) -> Result<u64, TreeError>,
) -> Result<(QueryValue, EvaluationStats), EvaluationError> {
    let mut scan = Scan {
        plan,
        pending: vec![ResultEntry {
            path: root.into(),
            kind: NodeKind::Directory,
            depth: 0,
        }],
        matches: Vec::new(),
        sizes: Vec::new(),
        count: 0,
        invalid: None,
        stats: EvaluationStats {
            directory_reads: 0,
            metadata_reads: 0,
            peak_retained_entries: 1,
        },
    };
    let mut visited = 1;
    while let Some(entry) = scan.pending.pop() {
        if entry.kind == NodeKind::Directory {
            visited += scan.expand(entry, limits, visited, access)?;
        } else if matches!(
            plan,
            Plan::SumSizes | Plan::SumFiltered(..) | Plan::CountNonempty(_)
        ) {
            scan.sizes.push(entry.path);
        } else if let Plan::Exists { negate } = plan {
            // XPath boolean conversion already stops at the first successful
            // file in document order, after reading its entire sibling group.
            return Ok((QueryValue::Boolean(!negate), scan.stats));
        } else {
            scan.matches.push(ResultNode::Entry(entry));
            if plan == Plan::First {
                // Stop selecting files. Later directories still have to be
                // checked for errors, even after the result is known.
                scan.pending.retain(|e| e.kind == NodeKind::Directory);
            }
        }
    }
    if let Some(error) = scan.invalid {
        return Err(error.into());
    }
    let value = match plan {
        Plan::SumSizes | Plan::SumFiltered(..) | Plan::CountNonempty(_) => {
            scan.aggregate(access, read_size)?
        }
        Plan::Exists { negate } => QueryValue::Boolean(negate),
        Plan::Count(_) | Plan::CountChildren => QueryValue::Number(scan.count as f64),
        Plan::First | Plan::FirstPerDirectory => QueryValue::Nodes(scan.matches),
    };
    Ok((value, scan.stats))
}

impl Scan<'_> {
    // All traversal and extension checks finish before the first metadata read.
    // Keep document order even for sums above 2^53.
    fn aggregate(
        &mut self,
        access: &Access,
        mut read_size: impl FnMut(&Path) -> Result<u64, TreeError>,
    ) -> Result<QueryValue, TreeError> {
        let mut sum = 0.0;
        for path in &self.sizes {
            self.stats.metadata_reads += 1;
            let size = match read_size(path) {
                Ok(size) => size,
                Err(error) => {
                    access.absorb(error)?;
                    continue;
                }
            };
            if !matches!(self.plan, Plan::CountNonempty(_)) {
                sum += size as f64;
            } else {
                self.count += usize::from(size > 0);
            }
        }
        Ok(QueryValue::Number(
            if !matches!(self.plan, Plan::CountNonempty(_)) {
                sum
            } else {
                self.count as f64
            },
        ))
    }

    fn expand(
        &mut self,
        dir: ResultEntry,
        limits: QueryLimits,
        visited: usize,
        access: &Access,
    ) -> Result<usize, EvaluationError> {
        let start = self.pending.len();
        let counted = self.count;
        let is_root = dir.depth == 0;
        let allowance = limits.allowance(dir.depth, visited);
        let mut first: Option<ResultEntry> = None;
        self.stats.directory_reads += 1;
        let visit = |entry: &DirEntry, kind, errors: &mut ListingErrors<'_>| match kind {
            NodeKind::Directory if self.plan != Plan::CountChildren => {
                self.pending.push(ResultEntry {
                    path: entry.path(),
                    kind,
                    depth: dir.depth + 1,
                });
            }
            NodeKind::File => self.file(entry, dir.depth + 1, &mut first, errors),
            _ => {}
        };
        let count = match native::scan(&dir.path, is_root, allowance, access, visit) {
            Ok(Some(count)) => count,
            Ok(None) => return Err(limits.exceeded(dir.depth, dir.path)),
            Err(error) => {
                access.absorb_listing(error, is_root)?;
                // Discard whatever the listing yielded before it failed.
                self.pending.truncate(start);
                self.count = counted;
                first = None;
                0
            }
        };
        self.pending.extend(first);
        // Include the active directory. Final result copies are not tree state.
        self.stats.peak_retained_entries = self
            .stats
            .peak_retained_entries
            .max(self.pending.len() + self.sizes.len() + 1);
        // Reverse sibling order on a LIFO stack yields native preorder,
        // including subtrees that come before a parent's first regular file.
        self.pending[start..].sort_unstable_by(|a, b| b.path.file_name().cmp(&a.path.file_name()));
        Ok(count)
    }

    fn file(
        &mut self,
        entry: &DirEntry,
        depth: usize,
        first: &mut Option<ResultEntry>,
        errors: &mut ListingErrors<'_>,
    ) {
        match self.plan {
            Plan::CountChildren => self.count += 1,
            Plan::Count(test) => self.count += usize::from(self.matches_test(entry, test, errors)),
            Plan::SumSizes => self.queue_file(entry, depth),
            Plan::SumFiltered(ext, other) => {
                let hit = extension_matches(&entry.file_name(), ext, other);
                if self.checked_match(entry, hit, errors) {
                    self.queue_file(entry, depth);
                }
            }
            Plan::CountNonempty(ext) => {
                if self.matches_test(entry, FileTest::Extension(ext), errors) {
                    self.queue_file(entry, depth);
                }
            }
            Plan::First if !self.matches.is_empty() => {}
            Plan::First | Plan::FirstPerDirectory | Plan::Exists { .. } => {
                if first
                    .as_ref()
                    .is_none_or(|old| Some(entry.file_name().as_os_str()) < old.path.file_name())
                {
                    *first = Some(ResultEntry {
                        path: entry.path(),
                        kind: NodeKind::File,
                        depth,
                    });
                }
            }
        }
    }

    fn queue_file(&mut self, entry: &DirEntry, depth: usize) {
        self.pending.push(ResultEntry {
            path: entry.path(),
            kind: NodeKind::File,
            depth,
        });
    }

    fn matches_test(
        &mut self,
        entry: &DirEntry,
        test: FileTest<'_>,
        errors: &mut ListingErrors<'_>,
    ) -> bool {
        let matches = match test {
            FileTest::All => Some(true),
            FileTest::Name(expected) => equals(&entry.file_name(), expected),
            FileTest::Extension(expected) => extension_matches(&entry.file_name(), expected, None),
        };
        self.checked_match(entry, matches, errors)
    }

    fn checked_match(
        &mut self,
        entry: &DirEntry,
        matches: Option<bool>,
        errors: &mut ListingErrors<'_>,
    ) -> bool {
        match matches {
            Some(matched) => matched,
            None => {
                // The reference collects all descendants before testing any
                // predicates. Traversal failures take priority, then the first
                // encoding error in document order (not read_dir order).
                if let Err(error) = errors.absorb(TreeError::encoding(&entry.path()))
                    && self
                        .invalid
                        .as_ref()
                        .is_none_or(|old| error.path() < old.path())
                {
                    self.invalid = Some(error);
                }
                false
            }
        }
    }
}

// None denotes an encoding error. A missing extension is an empty node set,
// which compares false even against the empty string.
fn extension_matches(name: &OsStr, expected: &str, other: Option<&str>) -> Option<bool> {
    Path::new(name).extension().map_or(Some(false), |ext| {
        ext.to_str()
            .map(|value| value == expected || Some(value) == other)
    })
}

fn equals(actual: &OsStr, expected: &str) -> Option<bool> {
    actual.to_str().map(|value| value == expected)
}

#[cfg(all(test, unix))]
#[test]
fn encode_only_the_requested_name_component() {
    use std::os::unix::ffi::OsStrExt;

    let name = OsStr::from_bytes(b"\xff.rs");
    assert_eq!(equals(name, "f.rs"), None);
    assert_eq!(extension_matches(name, "rs", None), Some(true));
    assert_eq!(
        extension_matches(OsStr::from_bytes(b"f.\xff"), "rs", Some("RS")),
        None
    );
    assert_eq!(extension_matches(OsStr::new("f."), "", None), Some(true));
    assert_eq!(extension_matches(OsStr::new(".rs"), "", None), Some(false));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io};

    #[test]
    fn discovery_failure_wins_over_earlier_missing_metadata() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::write(root.join("a.rs"), [])?;
        fs::create_dir(root.join("later"))?;
        fs::write(root.join("later/b.rs"), [])?;
        for plan in [
            Plan::SumSizes,
            Plan::SumFiltered("rs", None),
            Plan::CountNonempty("rs"),
        ] {
            let mut attempts = 0;
            let mut read = |path: &Path| {
                attempts += 1;
                Err(TreeError::new(
                    "read metadata",
                    path,
                    io::ErrorKind::NotFound.into(),
                ))
            };
            for limits in [
                QueryLimits {
                    max_depth: Some(1),
                    max_entries: None,
                },
                QueryLimits {
                    max_entries: Some(3),
                    max_depth: None,
                },
            ] {
                let err = evaluate_with_size(plan, root, limits, &Access::default(), &mut read)
                    .unwrap_err();
                assert!(
                    matches!(err,EvaluationError::DepthLimit{path,..}|EvaluationError::EntryLimit{path,..} if path==root.join("later"))
                );
            }
            let err =
                evaluate_with_size(plan, root, QueryLimits::default(), &Access::default(), read)
                    .unwrap_err();
            assert!(matches!(err,EvaluationError::Io(e) if e.path()==root.join("a.rs")));
            assert_eq!(attempts, 1);
        }
        Ok(())
    }

    #[test]
    fn skipped_sizes_leave_the_other_files_in_the_aggregate() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        for name in ["denied.rs", "gone.rs", "kept.rs"] {
            fs::write(root.join(name), [])?;
        }
        for (plan, expected) in [
            (Plan::SumSizes, 7.0),
            (Plan::SumFiltered("rs", Some("RS")), 7.0),
            (Plan::CountNonempty("rs"), 1.0),
        ] {
            let access = Access::new(crate::ErrorPolicy::Skip, &[]);
            let read = |path: &Path| {
                let kind = match path.file_stem().and_then(OsStr::to_str) {
                    Some("denied") => io::ErrorKind::PermissionDenied,
                    Some("gone") => io::ErrorKind::NotFound,
                    _ => return Ok(7),
                };
                Err(TreeError::new("read metadata", path, kind.into()))
            };
            let limits = QueryLimits::default();
            let (value, stats) = evaluate_with_size(plan, root, limits, &access, read).unwrap();
            assert_eq!(value, QueryValue::Number(expected));
            assert_eq!(stats.metadata_reads, 3);
            let skipped = access.into_skipped();
            assert_eq!(skipped.len(), 1);
            assert_eq!(skipped[0].path(), root.join("denied.rs"));
        }
        Ok(())
    }

    #[test]
    fn document_order_controls_floating_point_addition() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::create_dir(root.join("middle"))?;
        for path in ["z.rs", "middle/file.RS", "a.rs"] {
            fs::write(root.join(path), [])?;
        }
        for plan in [Plan::SumSizes, Plan::SumFiltered("rs", Some("RS"))] {
            let (value, _) = evaluate_with_size(
                plan,
                root,
                QueryLimits::default(),
                &Access::default(),
                |path| Ok(if path.ends_with("a.rs") { 1 << 53 } else { 1 }),
            )
            .unwrap();
            assert_eq!(value, QueryValue::Number((1u64 << 53) as f64));
        }
        Ok(())
    }
}
