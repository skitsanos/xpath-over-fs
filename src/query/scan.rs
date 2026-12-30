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
        Plan::Count(_) | Plan::CountChildren | Plan::CountExtensions(..) => {
            QueryValue::Number(scan.count as f64)
        }
        Plan::First | Plan::PerDirectory { .. } => QueryValue::Nodes(scan.matches),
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
        let mut selected: Option<ResultEntry> = None;
        self.stats.directory_reads += 1;
        let visit = |entry: &DirEntry, kind, errors: &mut ListingErrors<'_>| match kind {
            NodeKind::Directory if self.plan != Plan::CountChildren => {
                self.pending.push(ResultEntry {
                    path: entry.path(),
                    kind,
                    depth: dir.depth + 1,
                });
            }
            NodeKind::File => self.file(entry, dir.depth + 1, &mut selected, errors),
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
                selected = None;
                0
            }
        };
        self.pending.extend(selected);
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
        selected: &mut Option<ResultEntry>,
        errors: &mut ListingErrors<'_>,
    ) {
        match self.plan {
            Plan::CountChildren => self.count += 1,
            Plan::Count(test) => self.count += usize::from(self.matches_test(entry, test, errors)),
            Plan::CountExtensions(a, b) => {
                let hit = extension_matches(&entry.file_name(), a, Some(b));
                self.count += usize::from(self.checked_match(entry, hit, errors));
            }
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
            Plan::PerDirectory { test, last } => {
                if self.matches_test(entry, test, errors) {
                    select_endpoint(entry, depth, selected, last);
                }
            }
            Plan::First | Plan::Exists { .. } => select_endpoint(entry, depth, selected, false),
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
                // encoding error in predicate order (not read_dir order).
                if let Err(error) = errors.absorb(TreeError::encoding(&entry.path()))
                    && self
                        .invalid
                        .as_ref()
                        .is_none_or(|old| self.before(error.path(), old.path()))
                {
                    self.invalid = Some(error);
                }
                false
            }
        }
    }

    fn before(&self, a: &Path, b: &Path) -> bool {
        // A positional child step tests all files of a parent together.
        // A non-positional descendant step tests files in document order.
        if matches!(self.plan, Plan::PerDirectory { .. }) {
            (a.parent(), a.file_name()) < (b.parent(), b.file_name())
        } else {
            a < b
        }
    }
}

fn select_endpoint(entry: &DirEntry, depth: usize, selected: &mut Option<ResultEntry>, last: bool) {
    let update = selected.as_ref().is_none_or(|old| {
        let order = Some(entry.file_name().as_os_str()).cmp(&old.path.file_name());
        if last { order.is_gt() } else { order.is_lt() }
    });
    if update {
        *selected = Some(ResultEntry {
            path: entry.path(),
            kind: NodeKind::File,
            depth,
        });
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

#[cfg(test)]
mod tests;
