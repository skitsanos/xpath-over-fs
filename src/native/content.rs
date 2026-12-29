//! Recheck each selected path and its opened handle before reading.
use super::{TreeError, metadata_kind};
use crate::{EvaluationError, NodeKind};
use std::{fs, io, path::Path};

fn check_file(path: &Path, metadata: fs::Metadata, max_bytes: u64) -> Result<u64, EvaluationError> {
    if metadata_kind(&metadata) != NodeKind::File {
        let error = io::Error::new(io::ErrorKind::InvalidInput, "expected a regular file");
        return Err(TreeError::new("validate content", path, error).into());
    }
    let size = metadata.len();
    if size > max_bytes {
        return Err(EvaluationError::ContentLimit {
            max_bytes,
            size,
            path: path.into(),
        });
    }
    Ok(size)
}

pub(crate) fn open_file(path: &Path, limit: u64) -> Result<(fs::File, u64), EvaluationError> {
    let validate = |e| TreeError::new("validate content", path, e);
    check_file(path, fs::symlink_metadata(path).map_err(validate)?, limit)?;
    let file = open_no_follow(path).map_err(|e| TreeError::new("open content", path, e))?;
    let size = check_file(path, file.metadata().map_err(validate)?, limit)?;
    Ok((file, size))
}

#[cfg(unix)]
fn open_no_follow(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    // A FIFO swapped in after validation must not block the caller.
    fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

#[cfg(windows)]
fn open_no_follow(path: &Path) -> io::Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    fs::File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(not(any(unix, windows)))]
fn open_no_follow(_: &Path) -> io::Result<fs::File> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(all(test, unix))]
#[test]
fn rejects_a_disappeared_file_and_a_final_link_even_after_selection() -> io::Result<()> {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("candidate");
    fs::write(&path, "text")?;
    fs::rename(&path, temp.path().join("target"))?;
    assert!(
        matches!(open_file(&path, 4), Err(EvaluationError::Io(e)) if e.io_error().kind() == io::ErrorKind::NotFound)
    );
    symlink("target", &path)?;
    assert!(
        matches!(open_file(&path, 4), Err(EvaluationError::Io(e)) if e.operation() == "validate content")
    );
    // Simulate the swap after the path check, at the actual open boundary.
    assert!(open_no_follow(&path).is_err());
    Ok(())
}
