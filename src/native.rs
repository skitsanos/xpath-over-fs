//! All native filesystem access. Return owned paths, never live DirEntry handles.

#[cfg(feature = "content")]
pub(crate) mod content;

use crate::NodeKind;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A failed filesystem operation, including the native path and original cause.
#[derive(Clone, Debug)]
pub struct TreeError {
    operation: Operation,
    path: PathBuf,
    cause: Arc<io::Error>,
}

#[derive(Clone, Debug)]
enum Operation {
    Io(&'static str),
    EncodeAttribute,
}

impl TreeError {
    pub(crate) fn new(operation: &'static str, path: &Path, cause: io::Error) -> Self {
        Self {
            operation: Operation::Io(operation),
            path: path.to_owned(),
            cause: Arc::new(cause),
        }
    }

    pub(crate) fn encoding(path: &Path) -> Self {
        Self {
            operation: Operation::EncodeAttribute,
            path: path.to_owned(),
            cause: Arc::new(io::Error::new(
                io::ErrorKind::InvalidData,
                "attribute is not valid Unicode",
            )),
        }
    }

    pub(crate) fn is_encoding_error(&self) -> bool {
        matches!(self.operation, Operation::EncodeAttribute)
    }

    /// The operation that failed, such as `read directory` or `classify entry`.
    pub fn operation(&self) -> &'static str {
        match self.operation {
            Operation::Io(operation) => operation,
            Operation::EncodeAttribute => "encode attribute",
        }
    }

    /// The affected entry, or its directory if the entry name was unavailable.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The underlying error, including its operating-system code if available.
    pub fn io_error(&self) -> &io::Error {
        &self.cause
    }
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {:?}: {}", self.operation(), self.path, self.cause)
    }
}

impl Error for TreeError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(self.io_error())
    }
}

pub(crate) fn attribute_metadata(path: &Path) -> Result<fs::Metadata, TreeError> {
    fs::symlink_metadata(path).map_err(|e| TreeError::new("read metadata", path, e))
}

pub(crate) fn root_path(input: &Path) -> Result<PathBuf, TreeError> {
    // Drop trailing separators and "." before checking the final component.
    // Canonicalization would silently resolve a symlink supplied as the root.
    let absolute =
        std::path::absolute(input).map_err(|e| TreeError::new("resolve root", input, e))?;
    let path = absolute.components().as_path();
    require_directory(path, "validate root")?;
    // A terminal ".." has no basename. Resolve it once after validation,
    // respecting any intermediate symlinks rather than stripping components.
    if path.ends_with("..") {
        return fs::canonicalize(path).map_err(|e| TreeError::new("resolve root", path, e));
    }
    Ok(path.to_owned())
}

fn require_directory(path: &Path, operation: &'static str) -> Result<(), TreeError> {
    let metadata = fs::symlink_metadata(path).map_err(|e| TreeError::new(operation, path, e))?;
    if metadata_kind(&metadata) != NodeKind::Directory {
        let cause = io::Error::new(
            io::ErrorKind::NotADirectory,
            "expected a directory without redirection",
        );
        return Err(TreeError::new(operation, path, cause));
    }
    Ok(())
}

fn metadata_kind(metadata: &fs::Metadata) -> NodeKind {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            && !metadata.file_type().is_symlink()
        {
            // Junctions and unknown reparse points are opaque leaves.
            return NodeKind::Other;
        }
    }
    file_kind(metadata.file_type())
}

fn file_kind(kind: fs::FileType) -> NodeKind {
    if kind.is_symlink() {
        NodeKind::Symlink
    } else if kind.is_dir() {
        NodeKind::Directory
    } else if kind.is_file() {
        NodeKind::File
    } else {
        NodeKind::Other
    }
}

fn classify(entry: &fs::DirEntry) -> Result<NodeKind, TreeError> {
    #[cfg(windows)]
    let result = entry.metadata().map(|metadata| metadata_kind(&metadata));
    #[cfg(not(windows))]
    let result = entry.file_type().map(file_kind);

    result.map_err(|e| TreeError::new("classify entry", &entry.path(), e))
}

type Entries = Vec<(PathBuf, NodeKind)>;

/// None means the listing exceeded the allowance. Never return a partial listing.
pub(crate) fn children(path: &Path, allowance: usize) -> Result<Option<Entries>, TreeError> {
    let mut listing = Vec::new();
    let count = scan(path, allowance, |entry, kind| {
        listing.push((entry.path(), kind))
    })?;
    Ok(count.map(|_| {
        sort_by_file_name(&mut listing);
        listing
    }))
}

/// Both executors classify the same entries and stop at the same budget boundary.
/// The callback must discard provisional work on failure or a missing count.
pub(crate) fn scan(
    path: &Path,
    allowance: usize,
    visit: impl FnMut(&fs::DirEntry, NodeKind),
) -> Result<Option<usize>, TreeError> {
    // Recheck a cached directory in case it became a link before expansion.
    require_directory(path, "read directory")?;
    let entries = fs::read_dir(path).map_err(|e| TreeError::new("read directory", path, e))?;
    scan_entries(path, entries, allowance, visit)
}

fn scan_entries(
    path: &Path,
    entries: impl Iterator<Item = io::Result<fs::DirEntry>>,
    allowance: usize,
    mut visit: impl FnMut(&fs::DirEntry, NodeKind),
) -> Result<Option<usize>, TreeError> {
    let mut count = 0;
    for entry in entries {
        let entry = entry.map_err(|e| TreeError::new("read directory entry", path, e))?;
        if count == allowance {
            return Ok(None);
        }
        visit(&entry, classify(&entry)?);
        count += 1;
    }
    Ok(Some(count))
}

fn sort_by_file_name(listing: &mut [(PathBuf, NodeKind)]) {
    listing.sort_unstable_by(|(a, _), (b, _)| a.file_name().cmp(&b.file_name()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn native_sort_preserves_distinct_non_unicode_bytes() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let paths = [0xff, 0xfe, 0x61].map(|b| Path::new("root").join(OsStr::from_bytes(&[b])));
        let mut entries = paths.map(|p| (p, NodeKind::File));
        sort_by_file_name(&mut entries);
        let bytes = entries.map(|(p, _)| p.file_name().unwrap().as_bytes().to_vec());
        assert_eq!(bytes, [vec![0x61], vec![0xfe], vec![0xff]]);
    }

    #[test]
    fn failed_iteration_discards_the_partial_listing() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        fs::write(root.path().join("first"), [])?;
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        let entries = fs::read_dir(root.path())?.chain(std::iter::once(Err(denied)));
        let error = scan_entries(root.path(), entries, usize::MAX, |_, _| {}).unwrap_err();
        assert_eq!(error.path(), root.path());
        assert_eq!(error.operation(), "read directory entry");
        assert_eq!(error.io_error().kind(), io::ErrorKind::PermissionDenied);
        Ok(())
    }
}
