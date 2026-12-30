use std::ffi::OsString;
use std::path::{Path, PathBuf};
use xpath_over_fs::{ErrorPolicy, QueryOptions};

pub fn help() -> String {
    let name = super::NAME;
    format!(
        r#"Query a directory using filesystem XPath 1.0 (metadata only).

Usage: {name} [OPTIONS] [--] [ROOT] XPATH
Omitting ROOT selects the current directory.

  --max-depth N    Maximum discovered depth, with ROOT at depth 0
  --max-entries N  Maximum discovered entries, including ROOT
  --exclude NAME   Leave out entries with this exact name at every depth, with
                   everything below them. Repeat for more names
  --strict         Print no results if anything needed cannot be read
  --json           Write one versioned JSON object. Incompatible with --null
  -0, --null       Write raw NUL-terminated entry paths only
  -h, --help       Show help
  -V, --version    Show version

Limits are inclusive and unset by default. Place options before ROOT.
Unreadable entries are reported on stderr and the remaining results are
printed with exit code 1. In JSON mode, partial results include skipped
diagnostics on stdout. Fatal errors go to stderr.
By default, print escaped absolute paths, #document, tab-separated
owner/@name/value fields, or one scalar. Empty node sets print nothing.

Examples:
  {name} . "//file[@extension='rs']"
  {name} --max-depth 1 . 'count(/directory/file)'
  {name} --exclude node_modules --exclude .git "//file[@size=0]"

Exit codes: 0 success, 1 skipped entries, I/O or evaluation error, 2 usage or
query error, 3 discovery limit exceeded.
"#
    )
}

pub enum Command {
    Help,
    Version,
    Run {
        root: PathBuf,
        expression: String,
        options: QueryOptions,
        null: bool,
    },
}

// Decide how to report even an early usage error. An option value, root or
// expression literally named "--json" must not change the output format.
pub fn json_requested(mut args: impl Iterator<Item = OsString>) -> bool {
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--json") => return true,
            Some("--max-depth" | "--max-entries" | "--exclude") => {
                args.next();
            }
            Some("--") => break,
            _ if arg.as_encoded_bytes().starts_with(b"-") => {}
            _ => break,
        }
    }
    false
}

pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Command, String> {
    let mut options = QueryOptions {
        on_error: ErrorPolicy::Skip,
        ..QueryOptions::default()
    };
    let mut null = false;
    let mut json = false;
    let first = loop {
        let arg = args.next().ok_or("missing XPATH")?;
        if arg == "--" {
            break args.next().ok_or("missing XPATH after --")?;
        }
        if !arg.as_encoded_bytes().starts_with(b"-") {
            break arg;
        }
        if arg == "--exclude" {
            exclude(&mut options, args.next())?;
            continue;
        }
        if arg
            .as_encoded_bytes()
            .starts_with(EXCLUDE_PREFIX.as_bytes())
        {
            exclude(&mut options, inline_name(arg))?;
            continue;
        }
        let option = arg.to_str().ok_or("invalid option, use -- before ROOT")?;
        match option {
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "-0" | "--null" => null = true,
            "--json" => json = true,
            "--strict" => options.on_error = ErrorPolicy::Fail,
            _ => parse_option(option, &mut args, &mut options)?,
        }
        if null && json {
            return Err("--json and --null cannot be combined".into());
        }
    };
    let (root, expression) = match args.next() {
        Some(expression) => (first, expression),
        None => (OsString::from("."), first),
    };
    let expression = expression
        .into_string()
        .map_err(|_| "XPATH must be valid Unicode")?;
    if args.next().is_some() {
        return Err("unexpected argument, quote XPATH as one argument".into());
    }
    Ok(Command::Run {
        root: root.into(),
        expression,
        options,
        null,
    })
}

const EXCLUDE_PREFIX: &str = "--exclude=";

// The prefix is ASCII, so its byte and wide-unit lengths are identical.
fn inline_name(arg: OsString) -> Option<OsString> {
    let start = EXCLUDE_PREFIX.len();
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(OsString::from_vec(arg.into_vec().split_off(start)))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let name: Vec<_> = arg.encode_wide().skip(start).collect();
        Some(OsString::from_wide(&name))
    }
    #[cfg(not(any(unix, windows)))]
    arg.to_str().map(|s| OsString::from(&s[start..]))
}

fn exclude(options: &mut QueryOptions, value: Option<OsString>) -> Result<(), String> {
    let excluded = value
        .filter(|value| Path::new(value).file_name() == Some(value))
        .ok_or("--exclude requires one entry name without separators")?;
    options.exclude.push(excluded);
    Ok(())
}

fn parse_option(
    option: &str,
    args: &mut impl Iterator<Item = OsString>,
    options: &mut QueryOptions,
) -> Result<(), String> {
    let (name, inline) = option
        .split_once('=')
        .map_or((option, None), |(name, value)| (name, Some(value)));
    let mut value = || inline.map(OsString::from).or_else(|| args.next());
    match name {
        "--max-entries" => set_limit(name, &mut options.limits.max_entries, value()),
        "--max-depth" => set_limit(name, &mut options.limits.max_depth, value()),
        _ => Err(format!("unknown option {option:?}")),
    }
}

fn set_limit(name: &str, slot: &mut Option<usize>, value: Option<OsString>) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("duplicate option {name}"));
    }
    let number = value
        .as_deref()
        .and_then(|s| s.to_str())
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("{name} requires a nonnegative integer"))?;
    *slot = Some(number);
    Ok(())
}
