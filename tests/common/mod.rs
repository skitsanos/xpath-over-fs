use std::fs;
use std::io;
use std::path::PathBuf;
use tempfile::TempDir;

/// The fixture in docs/reference-tree.md. Create entries out of document order.
pub struct Reference {
    _temp: TempDir,
    pub root: PathBuf,
}

impl Reference {
    pub fn new() -> io::Result<Self> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("data");
        for name in ["vendor/dep", "tests", "src"] {
            fs::create_dir_all(root.join(name))?;
        }
        for name in [
            "vendor/dep/example.rs",
            "README.md",
            "tests/foo.rs",
            "vendor/dep/Cargo.toml",
            "src/lib.rs",
            "Cargo.toml",
        ] {
            fs::write(root.join(name), [])?;
        }
        fs::write(root.join("src/main.rs"), b"hello")?;
        Ok(Self { _temp: temp, root })
    }
}
