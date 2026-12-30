//! Immutable host policy. Dropping the server revokes all bindings and cursors.
use file_id::{FileId, get_file_id};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{File, OpenOptions, symlink_metadata};
use std::io;
use std::ops::RangeInclusive;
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
    pub queue: usize,
}

impl Limits {
    pub const DEFAULT: Self = Self {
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
        queue: 8,
    };

    // Large folders need more entries, time and heap. The host can raise those
    // three. Callers can never exceed the resulting policy.
    const CEILING: Self = Self {
        max_entries: 10_000_000,
        timeout_ms: 600_000,
        worker_bytes: 2 << 30,
        ..Self::DEFAULT
    };

    fn range(key: &str) -> Option<RangeInclusive<u64>> {
        let min = match key {
            "request_bytes" => 512,
            "response_bytes" => 16384,
            "worker_bytes" => 1 << 20,
            "max_depth" | "queue" => 0,
            _ => 1,
        };
        Some(min..=json!(Self::CEILING)[key].as_u64()?)
    }

    fn set(&mut self, spec: &str) -> Result<(), String> {
        let (key, value) = spec
            .split_once('=')
            .and_then(|(key, value)| Some((key, value.parse::<u64>().ok()?)))
            .ok_or(LIMIT_USAGE)?;
        if !identifier(key) {
            return Err(LIMIT_USAGE.into());
        }
        let range = Self::range(key).ok_or_else(|| format!("unknown limit {key:?}"))?;
        if !range.contains(&value) {
            let (min, max) = range.into_inner();
            return Err(format!("{key} must be from {min} to {max}"));
        }
        let mut limits = json!(self);
        limits[key] = value.into();
        *self = serde_json::from_value(limits).map_err(|_| LIMIT_USAGE)?;
        Ok(())
    }
}

const LIMIT_USAGE: &str = "--limit needs NAME=NUMBER";
const EXCLUDE_USAGE: &str = "--exclude needs one entry name without separators";

// Only echo short identifiers. A malformed argument can contain a host path.
fn identifier(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn unknown_option(flag: &str) -> String {
    let name = flag.split_once('=').map_or(flag, |(key, _)| key);
    match name {
        "--workspace" => "use --workspace ID FOLDER as separate arguments".into(),
        "--exclude" => "use --exclude NAME as separate arguments".into(),
        "--limit" => "use --limit NAME=NUMBER as separate arguments".into(),
        _ if identifier(name) => format!("unknown option {name:?}"),
        _ => "invalid option, use --help for supported options".into(),
    }
}

fn help() -> String {
    let mut text = String::from(
        "Answer metadata XPath queries about approved folders over MCP stdio.

Usage: xfsq-mcp --workspace ID FOLDER [--workspace ID FOLDER ...] [OPTIONS]

  --workspace ID FOLDER  Approve a folder by its direct absolute path
  --exclude NAME         Hide entries with this exact name at every depth, with
                         everything below them. Repeat for more names
  --limit NAME=NUMBER    Change a limit. Repeat for more limits
  --metrics              Write query counters to stderr
  -h, --help             Show help
  -V, --version          Show version

Limits, with the default and the accepted range:
",
    );
    let defaults = json!(Limits::DEFAULT);
    for (key, value) in defaults.as_object().unwrap() {
        let value = value.to_string();
        let (min, max) = Limits::range(key).unwrap().into_inner();
        text += &format!("  {key:<15} {value:>10}   {min} to {max}\n");
    }
    text
}

pub struct Binding {
    pub path: PathBuf,
    pub identity: FileId,
    // Pin the original directory so that its ID cannot be recycled after unlink.
    _handle: File,
}

// Reasons go to the host's stderr. Leave out the absolute path.
fn reason(error: io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "folder not found".into(),
        io::ErrorKind::PermissionDenied => "access denied".into(),
        kind => kind.to_string(),
    }
}

pub fn inspect(path: &Path) -> Result<FileId, String> {
    const REDIRECTED: &str = "the path goes through a link, use the direct path of the folder";
    if !path.is_absolute() {
        return Err("use an absolute path".into());
    }
    let mut prefix = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Prefix(p) => {
                // No device paths, UNC or alternate streams on the local stdio host.
                if !matches!(p.kind(), std::path::Prefix::Disk(_)) {
                    return Err("use a path on a local drive letter".into());
                }
                prefix.push(part);
                continue;
            }
            Component::ParentDir | Component::CurDir => {
                return Err("remove \"..\" from the path".into());
            }
            Component::Normal(name) => {
                #[cfg(windows)]
                if name
                    .to_str()
                    .is_none_or(|n| n.contains(':') || n.ends_with([' ', '.']))
                {
                    return Err("a folder name in the path is not supported".into());
                }
                prefix.push(name);
            }
            Component::RootDir => prefix.push(part),
        }
        let metadata = symlink_metadata(&prefix).map_err(reason)?;
        if metadata.is_symlink() {
            return Err(REDIRECTED.into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(REDIRECTED.into());
            }
        }
        if !metadata.is_dir() {
            return Err("not a folder".into());
        }
    }
    get_file_id(path).map_err(reason)
}

impl Binding {
    fn new(path: PathBuf) -> Result<Self, String> {
        let identity = inspect(&path)?;
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT
            options.custom_flags(0x02200000);
        }
        let handle = options.open(&path).map_err(reason)?;
        if inspect(&path)? != identity {
            return Err("the folder was replaced during startup".into());
        }
        Ok(Self {
            path,
            identity,
            _handle: handle,
        })
    }
}

pub struct Policy {
    pub roots: BTreeMap<String, Binding>,
    pub limits: Limits,
    pub exclude: Vec<String>,
    pub metrics: bool,
}

pub enum Startup {
    Serve(Policy),
    Print(String),
}

impl Policy {
    pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Startup, String> {
        let mut policy = Self {
            roots: BTreeMap::new(),
            limits: Limits::DEFAULT,
            exclude: Vec::new(),
            metrics: false,
        };
        while let Some(flag) = args.next() {
            match flag.to_str() {
                Some("--workspace") => {
                    let (Some(name), Some(path)) = (args.next(), args.next()) else {
                        return Err("--workspace needs an ID and a folder".into());
                    };
                    policy.bind(name, path.into())?;
                }
                Some("--limit") => {
                    let value = args.next().and_then(|v| v.into_string().ok());
                    policy.limits.set(&value.ok_or(LIMIT_USAGE)?)?;
                }
                Some("--exclude") => {
                    let value = args.next().and_then(|v| v.into_string().ok());
                    policy.hide(value.ok_or(EXCLUDE_USAGE)?)?;
                }
                Some("--metrics") => policy.metrics = true,
                Some("-h" | "--help") => return Ok(Startup::Print(help())),
                Some("-V" | "--version") => {
                    let version = concat!("xfsq-mcp ", env!("CARGO_PKG_VERSION"), "\n");
                    return Ok(Startup::Print(version.into()));
                }
                Some(flag) if flag.starts_with('-') => {
                    return Err(unknown_option(flag));
                }
                // Probably a folder, so do not repeat it.
                _ => return Err("expected an option such as --workspace".into()),
            }
        }
        if policy.roots.is_empty() {
            return Err("no workspace given, add --workspace ID FOLDER".into());
        }
        crate::protocol::check_discovery(&policy)?;
        Ok(Startup::Serve(policy))
    }

    fn bind(&mut self, name: OsString, path: PathBuf) -> Result<(), String> {
        let number = self.roots.len() + 1;
        let name = name
            .into_string()
            .ok()
            .filter(|s| identifier(s))
            .ok_or_else(|| {
                format!("workspace {number}: use 1 to 64 ASCII letters, digits, - or _ for the ID")
            })?;
        if self.roots.contains_key(&name) {
            return Err(format!("workspace {name:?}: ID used twice"));
        }
        if number > 32 {
            return Err("at most 32 workspaces are allowed".into());
        }
        let binding = Binding::new(path).map_err(|why| format!("workspace {name:?}: {why}"))?;
        self.roots.insert(name, binding);
        Ok(())
    }

    // fs_describe must be able to report every name in one bounded response.
    fn hide(&mut self, name: String) -> Result<(), String> {
        if Path::new(&name).file_name() != Some(name.as_ref()) {
            return Err(EXCLUDE_USAGE.into());
        }
        self.exclude.push(name);
        if self.exclude.len() > 32 || self.exclude.iter().map(String::len).sum::<usize>() > 1024 {
            return Err("at most 32 excluded names and 1024 bytes are allowed".into());
        }
        Ok(())
    }
}
