use serde::Serialize;
use std::path::Path;

/// Relative to the validated root. Never replace undecodable units with U+FFFD.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(super) enum RelativePath {
    Text(String),
    #[cfg(unix)]
    Bytes {
        encoding: &'static str,
        units: Vec<u8>,
    },
    #[cfg(windows)]
    Wide {
        encoding: &'static str,
        units: Vec<u16>,
    },
}

impl RelativePath {
    pub(super) fn root() -> Self {
        Self::Text(".".to_owned())
    }

    pub(super) fn new(root: &Path, path: &Path) -> Self {
        let relative = path
            .strip_prefix(root)
            .expect("entry belongs to query root");
        if relative.as_os_str().is_empty() {
            return Self::root();
        }
        if let Some(text) = relative.to_str() {
            #[cfg(windows)]
            return Self::Text(text.replace('\\', "/"));
            #[cfg(not(windows))]
            return Self::Text(text.to_owned());
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Self::Bytes {
                encoding: "unix-bytes",
                units: relative.as_os_str().as_bytes().to_vec(),
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            Self::Wide {
                encoding: "windows-utf16",
                units: relative
                    .as_os_str()
                    .encode_wide()
                    .map(|unit| if unit == 92 { 47 } else { unit })
                    .collect(),
            }
        }
        #[cfg(not(any(unix, windows)))]
        unreachable!("non-Unicode paths require a supported native encoding")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[cfg(unix)]
    fn unix_bytes_round_trip() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let root = Path::new("root");
        let bytes = b"x/\xff\\";
        let path = root.join(OsStr::from_bytes(bytes));
        let encoded = json!(RelativePath::new(root, &path));
        assert_eq!(encoded, json!({"encoding":"unix-bytes", "units":bytes}));
    }

    #[test]
    #[cfg(windows)]
    fn unpaired_surrogate_round_trips() {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        let root = Path::new("root");
        let path = root.join("x").join(OsString::from_wide(&[0xd800]));
        let encoded = json!(RelativePath::new(root, &path));
        assert_eq!(
            encoded,
            json!({"encoding":"windows-utf16", "units":[120,47,0xd800]})
        );
    }
}
