use std::ffi::OsString;
use std::path::PathBuf;
use xpath_over_fs::QueryLimits;

fn short() -> bool {
    super::NAME == "xfsq"
}

pub fn help() -> String {
    let name = super::NAME;
    let (root, note) = if short() {
        ("[ROOT]", "Omitting ROOT selects the current directory.")
    } else {
        ("ROOT", "")
    };
    format!(
        r#"Query a directory using filesystem XPath 1.0 (metadata only).

Usage: {name} [OPTIONS] [--] {root} XPATH
{note}
  --max-depth N    Maximum discovered depth, with ROOT at depth 0
  --max-entries N  Maximum discovered entries, including ROOT
  -0, --null       Write raw NUL-terminated entry paths only
  -h, --help       Show help
  -V, --version    Show version

Limits are inclusive and unset by default. Place options before ROOT.
By default, print escaped absolute paths, #document, tab-separated
owner/@name/value fields, or one scalar. Empty node sets print nothing.

Examples:
  {name} . "//file[@extension='rs']"
  {name} --max-depth 1 . 'count(/directory/file)'

Exit codes: 0 success, 1 I/O or evaluation error, 2 usage or query error,
3 discovery limit exceeded.
"#
    )
}

pub enum Command {
    Help,
    Version,
    Run {
        root: PathBuf,
        expression: String,
        limits: QueryLimits,
        null: bool,
    },
}

pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Command, String> {
    let mut limits = QueryLimits::default();
    let mut null = false;
    let first = loop {
        let arg = args.next().ok_or(if short() {
            "missing XPATH"
        } else {
            "missing ROOT and XPATH"
        })?;
        if arg == "--" {
            break args.next().ok_or(if short() {
                "missing XPATH after --"
            } else {
                "missing ROOT after --"
            })?;
        }
        if !arg.as_encoded_bytes().starts_with(b"-") {
            break arg;
        }
        let option = arg.to_str().ok_or("invalid option, use -- before ROOT")?;
        match option {
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "-0" | "--null" => null = true,
            _ => parse_limit(option, &mut args, &mut limits)?,
        }
    };
    let (root, expression) = match args.next() {
        Some(expression) => (first, expression),
        None if short() => (OsString::from("."), first),
        None => return Err("missing XPATH".into()),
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
        limits,
        null,
    })
}

fn parse_limit(
    option: &str,
    args: &mut impl Iterator<Item = OsString>,
    limits: &mut QueryLimits,
) -> Result<(), String> {
    let (name, inline) = option
        .split_once('=')
        .map_or((option, None), |(name, n)| (name, Some(n)));
    let slot = match name {
        "--max-entries" => &mut limits.max_entries,
        "--max-depth" => &mut limits.max_depth,
        _ => return Err(format!("unknown option {option:?}")),
    };
    if slot.is_some() {
        return Err(format!("duplicate option {name}"));
    }
    let raw = inline.map(OsString::from).or_else(|| args.next());
    let number = raw
        .as_deref()
        .and_then(|s| s.to_str())
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("{name} requires a nonnegative integer"))?;
    *slot = Some(number);
    Ok(())
}
