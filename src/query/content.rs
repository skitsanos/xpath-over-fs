//! Experimental opt-in, terminal content predicates. The generic XPath node
//! interface never exposes file contents as a string or attribute.

mod reader;
mod syntax;

use super::{
    CompileError, CompiledQuery, EvaluationError, EvaluationStats, QueryLimits, QueryValue,
    ResultNode,
};
use crate::{NodeKind, TreeError, native};
use memchr::memmem::Finder;
use std::path::Path;

/// Traversal and content work for one successful query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentStats {
    /// Metadata query costs, excluding content revalidation.
    pub traversal: EvaluationStats,
    /// Successful opens, including empty and binary files.
    pub content_opens: usize,
    /// File bytes read, including the binary probe and any read-ahead.
    pub bytes_read: u64,
    /// Files containing a NUL in their first 8 KiB.
    pub binary_skips: usize,
}

/// Experimental XPath profile with one optional final file predicate.
///
/// ```
/// use xpath_over_fs::{ContentQuery, QueryLimits};
/// let query = ContentQuery::compile("//file[@extension='rs'][fs:contains(., 'TODO')]")?;
/// # let root = tempfile::tempdir()?;
/// let (matches, stats) = query.evaluate_with_stats(root.path(), QueryLimits::default(), 1 << 20)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug)]
pub struct ContentQuery {
    candidates: CompiledQuery,
    literal: Option<String>,
}

impl ContentQuery {
    /// Accept the ordinary profile plus a final `[fs:contains(., 'literal')]`
    /// on a child or descendant file step. No filesystem access occurs here.
    pub fn compile(source: &str) -> Result<Self, CompileError> {
        let mut expression = super::parse(source)?;
        let literal = syntax::take_literal(source, &mut expression)?;
        Ok(Self {
            candidates: CompiledQuery::validated(source, expression)?,
            literal,
        })
    }

    /// Apply traversal limits before opening any candidates. An oversized
    /// file fails the query. A NUL in the first 8 KiB excludes the file.
    /// Search for exact UTF-8 bytes and stop at the first match per file.
    pub fn evaluate_with_stats(
        &self,
        root: impl AsRef<Path>,
        limits: QueryLimits,
        max_bytes_per_file: u64,
    ) -> Result<(QueryValue, ContentStats), EvaluationError> {
        let (value, traversal) = self.candidates.evaluate_with_stats(root, limits)?;
        let mut stats = ContentStats {
            traversal,
            content_opens: 0,
            bytes_read: 0,
            binary_skips: 0,
        };
        let Some(literal) = &self.literal else {
            return Ok((value, stats));
        };
        let QueryValue::Nodes(nodes) = value else {
            return Err(EvaluationError::XPath("expected file candidates".into()));
        };
        let finder = Finder::new(literal);
        let mut matches = Vec::new();
        for node in nodes {
            let ResultNode::Entry(entry) = &node else {
                continue;
            };
            if entry.kind != NodeKind::File {
                continue;
            }
            let (file, size) = native::content::open_file(&entry.path, max_bytes_per_file)?;
            stats.content_opens += 1;
            let outcome = reader::search(file, size, |input| reader::contains(input, &finder))
                .map_err(|e| TreeError::new("read content", &entry.path, e))?;
            stats.bytes_read += outcome.bytes;
            stats.binary_skips += usize::from(outcome.binary);
            if outcome.matched {
                matches.push(node);
            }
        }
        Ok((QueryValue::Nodes(matches), stats))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Read};

    #[test]
    fn xpath_one_does_not_dispatch_prefixed_functions() {
        let temp = tempfile::tempdir().unwrap();
        let tree = crate::NativeTree::open(temp.path()).unwrap();
        let call = xpath_eval::parse("fs:contains(., 'x')").unwrap();
        let result = super::super::adapter::evaluate(&call, &tree, QueryLimits::default());
        assert!(
            matches!(result, Err(EvaluationError::XPath(msg)) if msg.contains("unknown function") && msg.contains("fs:contains"))
        );
    }

    struct Denied;
    impl Read for Denied {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }

    #[test]
    fn enforces_the_handle_length_and_propagates_read_failures() {
        let find = |input: &mut dyn Read| reader::contains(input, &Finder::new("x"));
        let mut data = &b"abcx"[..];
        let result = reader::search(&mut data, 3, find).unwrap();
        assert_eq!(data, b"x");
        assert!(!result.matched);
        assert_eq!(result.bytes, 3);
        let head = [b'a'; reader::BLOCK];
        let size = reader::BLOCK as u64 + 1;
        let error = reader::search(&head[..], size, find).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
        let input = head.as_slice().chain(Denied);
        let error = reader::search(input, size, find).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }
}
