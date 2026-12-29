//! Immutable host policy. Dropping the server revokes all bindings and cursors.
use file_id::{FileId, get_file_id};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{File, OpenOptions, symlink_metadata};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub request_bytes: usize,
    pub query_bytes: usize,
    pub max_depth: usize,
    pub max_entries: usize,
    pub timeout_ms: usize,
    pub worker_bytes: usize,
    pub max_results: usize,
    pub retained_bytes: usize,
    pub page_size: usize,
    pub response_bytes: usize,
    pub cursors: usize,
    pub ttl_ms: usize,
    pub concurrency: usize,
}

impl Limits {
    pub const MAX: Self = Self {
        request_bytes: 65536,
        query_bytes: 8192,
        max_depth: 256,
        max_entries: 50000,
        timeout_ms: 5000,
        worker_bytes: 128 << 20,
        max_results: 10000,
        retained_bytes: 8 << 20,
        page_size: 256,
        response_bytes: 65536,
        cursors: 16,
        ttl_ms: 60000,
        concurrency: 1,
    };

    // Host flags can only tighten the compiled ceilings.
    fn lower(&mut self, spec: &str) -> Option<()> {
        let (key, value) = spec.split_once('=')?;
        let mut limits = serde_json::to_value(*self).ok()?;
        let target = limits.get_mut(key)?;
        let value = value.parse::<u64>().ok()?;
        let min = match key {
            "request_bytes" => 512,
            "response_bytes" => 16384,
            "worker_bytes" => 1 << 20,
            "max_depth" => 0,
            _ => 1,
        };
        if !(min..=target.as_u64()?).contains(&value) {
            return None;
        }
        *target = value.into();
        *self = serde_json::from_value(limits).ok()?;
        Some(())
    }
}

pub struct Binding {
    pub path: PathBuf,
    pub identity: FileId,
    // Pin the original directory so that its ID cannot be recycled after unlink.
    _handle: File,
}

pub fn inspect(path: &Path) -> Option<FileId> {
    if !path.is_absolute() {
        return None;
    }
    let mut prefix = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Prefix(p) => {
                // No device paths, UNC or alternate streams on the local stdio host.
                if !matches!(p.kind(), std::path::Prefix::Disk(_)) {
                    return None;
                }
                prefix.push(part);
                continue;
            }
            Component::ParentDir | Component::CurDir => return None,
            Component::Normal(name) => {
                #[cfg(windows)]
                if name.to_str()?.contains(':') || name.to_str()?.ends_with([' ', '.']) {
                    return None;
                }
                prefix.push(name);
            }
            Component::RootDir => prefix.push(part),
        }
        let metadata = symlink_metadata(&prefix).ok()?;
        if metadata.is_symlink() || !metadata.is_dir() {
            return None;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return None;
            }
        }
    }
    get_file_id(path).ok()
}

impl Binding {
    fn new(path: PathBuf) -> Option<Self> {
        let identity = inspect(&path)?;
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT
            options.custom_flags(0x02200000);
        }
        let handle = options.open(&path).ok()?;
        if inspect(&path)? != identity {
            return None;
        }
        Some(Self {
            path,
            identity,
            _handle: handle,
        })
    }
}

pub struct Policy {
    pub roots: BTreeMap<String, Binding>,
    pub limits: Limits,
    pub metrics: bool,
}

impl Policy {
    pub fn parse(mut args: impl Iterator<Item = OsString>) -> Option<Self> {
        let mut roots = BTreeMap::new();
        let mut limits = Limits::MAX;
        let mut metrics = false;
        while let Some(flag) = args.next() {
            match flag.to_str()? {
                "--workspace" => {
                    let name = args.next()?.into_string().ok()?;
                    if roots.len() >= 32
                        || roots.contains_key(&name)
                        || !(1..=64).contains(&name.len())
                        || !name
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                    {
                        return None;
                    }
                    roots.insert(name, Binding::new(args.next()?.into())?);
                }
                "--limit" => limits.lower(args.next()?.to_str()?)?,
                "--metrics" => metrics = true,
                _ => return None,
            }
        }
        (!roots.is_empty()).then_some(Self {
            roots,
            limits,
            metrics,
        })
    }
}
