use std::fmt::Write as _;
use std::io::{self, Write};
use std::path::Path;
use xpath_over_fs::{QueryValue, ResultNode};

/// Validate the entire result before emitting even the first path.
pub fn validate_paths(value: &QueryValue) -> Result<(), String> {
    let QueryValue::Nodes(nodes) = value else {
        return Err("--null requires entry paths, got a scalar".into());
    };
    for node in nodes {
        let ResultNode::Entry(entry) = node else {
            return Err("--null requires entry paths, got a document or attribute".into());
        };
        if !cfg!(unix) && entry.path.to_str().is_none() {
            return Err("--null requires Unicode paths on this platform".into());
        }
    }
    Ok(())
}

pub fn write(out: &mut impl Write, value: &QueryValue, null: bool) -> io::Result<()> {
    match value {
        QueryValue::Nodes(nodes) => {
            for node in nodes {
                match node {
                    ResultNode::Document => writeln!(out, "#document")?,
                    ResultNode::Entry(entry) if null => {
                        out.write_all(path_bytes(&entry.path))?;
                        out.write_all(b"\0")?;
                    }
                    ResultNode::Entry(entry) => writeln!(out, "{}", path(&entry.path))?,
                    ResultNode::Attribute { owner, name, value } => {
                        writeln!(out, "{}\t@{name}\t{}", path(&owner.path), text(value))?;
                    }
                }
            }
            Ok(())
        }
        QueryValue::Boolean(value) => writeln!(out, "{value}"),
        QueryValue::Number(n) if *n == f64::INFINITY => writeln!(out, "Infinity"),
        QueryValue::Number(n) if *n == f64::NEG_INFINITY => writeln!(out, "-Infinity"),
        QueryValue::Number(n) if *n == 0.0 => writeln!(out, "0"),
        QueryValue::Number(n) => writeln!(out, "{n}"),
        QueryValue::String(value) => writeln!(out, "{}", text(value)),
    }
}

// Errors already use Debug for native paths. Keep their escape sequences
// intact while protecting the record boundary and terminal.
pub fn diagnostic(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    for c in value.chars() {
        if c == '\\' {
            result.push(c);
        } else {
            push_char(&mut result, c);
        }
    }
    result
}

fn text(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    for c in value.chars() {
        push_char(&mut result, c);
    }
    result
}

fn push_char(out: &mut String, c: char) {
    match c {
        '\\' => out.push_str("\\\\"),
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        '\t' => out.push_str("\\t"),
        c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
            out.extend(c.escape_unicode())
        }
        _ => out.push(c),
    }
}

#[cfg(unix)]
fn path_bytes(value: &Path) -> &[u8] {
    use std::os::unix::ffi::OsStrExt;
    value.as_os_str().as_bytes()
}

#[cfg(not(unix))]
fn path_bytes(value: &Path) -> &[u8] {
    value.as_os_str().as_encoded_bytes()
}

#[cfg(not(windows))]
fn path(value: &Path) -> String {
    let bytes = path_bytes(value);
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            push_char(&mut out, c);
        }
        for b in chunk.invalid() {
            write!(out, "\\x{b:02X}").unwrap();
        }
    }
    out
}

#[cfg(windows)]
fn path(value: &Path) -> String {
    use std::os::windows::ffi::OsStrExt;
    let mut out = String::new();
    for unit in char::decode_utf16(value.as_os_str().encode_wide()) {
        match unit {
            Ok(c) => push_char(&mut out, c),
            Err(e) => write!(out, "\\u{{{:x}}}", e.unpaired_surrogate()).unwrap(),
        }
    }
    out
}

#[cfg(all(test, unix))]
#[test]
fn invalid_filename_bytes_are_distinct_from_literal_escapes() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let native = Path::new(OsStr::from_bytes(b"f\xff\xfe\n"));
    assert_eq!(path(native), r"f\xFF\xFE\n");
    assert_eq!(path(Path::new(r"f\xFF\xFE\n")), r"f\\xFF\\xFE\\n");
}

#[cfg(all(test, unix))]
#[test]
fn null_output_preserves_non_unicode_bytes_in_memory() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use xpath_over_fs::{NodeKind, ResultEntry};
    let entry = ResultEntry {
        path: OsStr::from_bytes(b"/root/\xff\n").into(),
        kind: NodeKind::File,
        depth: 1,
    };
    let value = QueryValue::Nodes(vec![ResultNode::Entry(entry)]);
    validate_paths(&value).unwrap();
    let mut bytes = vec![];
    write(&mut bytes, &value, true).unwrap();
    assert_eq!(bytes, b"/root/\xff\n\0");
}

#[cfg(all(test, windows))]
#[test]
fn unpaired_surrogate_is_escaped_and_rejected_in_null_mode() {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use xpath_over_fs::{NodeKind, ResultEntry};
    let entry = ResultEntry {
        path: OsString::from_wide(&[0xd800]).into(),
        kind: NodeKind::File,
        depth: 1,
    };
    assert_eq!(path(&entry.path), r"\u{d800}");
    let value = QueryValue::Nodes(vec![ResultNode::Entry(entry)]);
    assert!(validate_paths(&value).is_err());
}
