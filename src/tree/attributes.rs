//! Attribute projection for native entries. Only metadata-backed names trigger I/O.

use super::{Entry, Node, NodeKind, ROOT};
use crate::{TreeError, native};
use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// The complete attribute vocabulary, in wildcard enumeration order.
pub const ATTRIBUTE_NAMES: [&str; 9] = [
    "created",
    "depth",
    "extension",
    "modified",
    "name",
    "path",
    "readonly",
    "size",
    "stem",
];

/// An attribute node with its owning entry and XPath string value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Attribute<'tree> {
    owner: Node<'tree>,
    name: &'static str,
    value: String,
}

impl<'tree> Attribute<'tree> {
    pub fn owner(&self) -> Node<'tree> {
        self.owner
    }

    /// The local name without the XPath `@` prefix.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// An empty string is distinct from an absent attribute.
    pub fn value(&self) -> &str {
        &self.value
    }

    pub(crate) fn into_value(self) -> String {
        self.value
    }
}

impl<'tree> Node<'tree> {
    /// Check membership without encoding an unrequested path or reading a file's
    /// size. Only optional timestamps require metadata to determine presence.
    pub(crate) fn has_attribute(self, name: &'static str) -> Result<bool, TreeError> {
        if self.tree.access.skips_errors() {
            // Only a value that can be read counts as present.
            return Ok(self.resolve_attribute(name)?.is_some());
        }
        let entries = self.tree.entries.borrow();
        let entry = &entries[self.index];
        let Some(path) = entry.path.as_deref() else {
            return Ok(false);
        };
        Ok(match name {
            "created" | "modified" => self.metadata_value(entry, path, name)?.is_some(),
            "size" | "stem" => entry.kind == NodeKind::File,
            "extension" => entry.kind == NodeKind::File && path.extension().is_some(),
            "depth" | "name" | "path" | "readonly" => true,
            _ => false,
        })
    }

    /// Resolve a single bare attribute name. Missing names, inapplicable fields
    /// and unsupported timestamps return `None`. Query validation can check
    /// names against [`ATTRIBUTE_NAMES`] before accessing the tree.
    pub fn attribute(self, name: &str) -> Result<Option<Attribute<'tree>>, TreeError> {
        let Some(name) = ATTRIBUTE_NAMES.into_iter().find(|&key| key == name) else {
            return Ok(None);
        };
        self.resolve_attribute(name)
    }

    /// Resolve all present attributes in name order. This can read metadata.
    pub fn attributes(self) -> Result<Vec<Attribute<'tree>>, TreeError> {
        ATTRIBUTE_NAMES
            .into_iter()
            .filter_map(|name| self.resolve_attribute(name).transpose())
            .collect()
    }

    fn resolve_attribute(self, name: &'static str) -> Result<Option<Attribute<'tree>>, TreeError> {
        self.read_attribute(name).or_else(|error| {
            self.tree.access.absorb(error)?;
            Ok(None)
        })
    }

    fn read_attribute(self, name: &'static str) -> Result<Option<Attribute<'tree>>, TreeError> {
        let entries = self.tree.entries.borrow();
        let entry = &entries[self.index];
        let Some(path) = entry.path.as_deref() else {
            return Ok(None);
        };
        let root = entries[ROOT].path.as_deref().expect("root has a path");
        let value = match name {
            "depth" => Some(entry.depth.expect("entry has a depth").to_string()),
            "name" => Some(unicode(path, path.file_name().unwrap_or(path.as_os_str()))?),
            "path" => Some(relative_path(root, path)?),
            "extension" | "stem" | "size" if entry.kind != NodeKind::File => None,
            "extension" => path.extension().map(|ext| unicode(path, ext)).transpose()?,
            "stem" => path
                .file_stem()
                .map(|stem| unicode(path, stem))
                .transpose()?,
            _ => self.metadata_value(entry, path, name)?,
        };
        Ok(value.map(|value| Attribute {
            owner: self,
            name,
            value,
        }))
    }

    fn metadata_value(
        self,
        entry: &Entry,
        path: &Path,
        name: &str,
    ) -> Result<Option<String>, TreeError> {
        let cached = entry.metadata.get_or_init(|| {
            self.tree.metadata_reads.set(self.tree.metadata_reads() + 1);
            Box::new(native::attribute_metadata(path, entry.depth == Some(0)))
        });
        let metadata = cached.as_ref().as_ref().map_err(Clone::clone)?;
        match name {
            "created" => timestamp(path, "read creation time", metadata.created()),
            "modified" => timestamp(path, "read modification time", metadata.modified()),
            "readonly" => Ok(Some(metadata.permissions().readonly().to_string())),
            "size" => Ok(Some(metadata.len().to_string())),
            _ => unreachable!("only metadata-backed attributes reach this point"),
        }
    }
}

fn unicode(path: &Path, value: &OsStr) -> Result<String, TreeError> {
    value
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| TreeError::encoding(path))
}

fn relative_path(root: &Path, path: &Path) -> Result<String, TreeError> {
    let relative = path
        .strip_prefix(root)
        .expect("all nodes descend from the root");
    if relative.as_os_str().is_empty() {
        return Ok(".".to_owned());
    }
    let value = unicode(path, relative.as_os_str())?;
    #[cfg(windows)]
    let value = value.replace('\\', "/");
    Ok(value)
}

fn timestamp(
    path: &Path,
    operation: &'static str,
    time: io::Result<SystemTime>,
) -> Result<Option<String>, TreeError> {
    let time = match time {
        Ok(time) => time,
        Err(e) if e.kind() == io::ErrorKind::Unsupported => return Ok(None),
        Err(e) => return Err(TreeError::new(operation, path, e)),
    };
    // Negative fractional seconds round down, e.g. -1.5 seconds becomes -2.
    let seconds = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i128::from(after.as_secs()),
        Err(before) => {
            let duration = before.duration();
            -i128::from(duration.as_secs()) - i128::from(duration.subsec_nanos() != 0)
        }
    };
    Ok(Some(seconds.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn epoch_seconds_are_floored_on_both_sides_of_zero() {
        let cases = [
            (UNIX_EPOCH - Duration::from_millis(1500), "-2"),
            (UNIX_EPOCH - Duration::from_secs(1), "-1"),
            (UNIX_EPOCH - Duration::from_micros(1), "-1"),
            (UNIX_EPOCH, "0"),
            (UNIX_EPOCH + Duration::from_millis(1999), "1"),
        ];
        for (time, expected) in cases {
            let actual = timestamp(Path::new("entry"), "read modification time", Ok(time));
            assert_eq!(actual.unwrap().as_deref(), Some(expected));
        }
    }

    #[test]
    fn only_unsupported_timestamps_are_omitted() {
        let path = Path::new("entry");
        let read = |kind| timestamp(path, "read creation time", Err(io::Error::from(kind)));
        assert_eq!(read(io::ErrorKind::Unsupported).unwrap(), None);
        let error = read(io::ErrorKind::PermissionDenied).unwrap_err();
        assert_eq!(error.path(), path);
        assert_eq!(error.operation(), "read creation time");
        assert_eq!(error.io_error().kind(), io::ErrorKind::PermissionDenied);
    }

    #[cfg(unix)]
    #[test]
    fn non_unicode_entry_only_fails_for_fields_needing_those_bytes() {
        use crate::NativeTree;
        use std::os::unix::ffi::OsStrExt;

        // Insert the native entry in memory because macOS rejects these bytes on disk.
        let temp = tempfile::tempdir().unwrap();
        let tree = NativeTree::open(temp.path()).unwrap();
        let path = temp.path().join(OsStr::from_bytes(b"\xff.rs"));
        let mut entries = tree.entries.borrow_mut();
        let index = entries.len();
        entries.push(Entry::native(path.clone(), NodeKind::File, ROOT, 1));
        entries[ROOT].children = Some(Ok(index..index + 1));
        drop(entries);

        let node = tree.root().children().unwrap().next().unwrap();
        assert_eq!(node.path().as_deref(), Some(path.as_path()));
        assert_eq!(node.attribute("extension").unwrap().unwrap().value(), "rs");
        assert_eq!(node.attribute("depth").unwrap().unwrap().value(), "1");
        for name in ["name", "path", "stem"] {
            let error = node.attribute(name).unwrap_err();
            assert_eq!(error.operation(), "encode attribute");
            assert_eq!(error.io_error().kind(), io::ErrorKind::InvalidData);
            assert_eq!(error.path(), path);
        }
        assert_eq!(tree.metadata_reads(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn volume_root_uses_its_native_name() {
        let tree = crate::NativeTree::open("/").unwrap();
        assert_eq!(tree.root().attribute("name").unwrap().unwrap().value(), "/");
        assert_eq!(tree.root().attribute("path").unwrap().unwrap().value(), ".");
    }
}
