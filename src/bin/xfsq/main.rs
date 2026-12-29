//! Shell interface to the metadata-only library API.
#![forbid(unsafe_code)]

const NAME: &str = env!("CARGO_BIN_NAME");

mod args;
mod json;
mod output;

use args::Command;
use std::io::{self, Write};
use std::process::ExitCode;
use xpath_over_fs::structured::{self, Code, Diagnostic};
use xpath_over_fs::{CompiledQuery, EvaluationError, TreeError};

enum Failure {
    Usage(String),
    Query(xpath_over_fs::CompileError),
    Evaluation(EvaluationError),
    Output(io::Error),
    /// The results are already written, without these entries.
    Skipped(Vec<TreeError>),
}

impl Failure {
    fn report(self, json: bool) -> ExitCode {
        if json {
            let diagnostic = match self {
                Self::Usage(message) => Diagnostic::new(Code::Usage, message),
                Self::Query(error) => Diagnostic::from(&error),
                Self::Output(error) => {
                    let mut diagnostic = Diagnostic::new(Code::Output, error.to_string());
                    diagnostic.operation = Some("write stdout");
                    diagnostic
                }
                Self::Evaluation(_) | Self::Skipped(_) => unreachable!("text-only errors"),
            };
            return json::fail(&diagnostic);
        }
        let (code, messages) = self.diagnostics();
        let mut stderr = io::stderr().lock();
        for message in messages {
            let _ = writeln!(stderr, "{NAME}: {}", output::diagnostic(&message));
        }
        ExitCode::from(code)
    }

    /// The exit code and one message per line.
    fn diagnostics(&self) -> (u8, Vec<String>) {
        let (code, message) = match self {
            Self::Usage(message) => (2, format!("{message}. Try --help")),
            Self::Query(error) => (2, format!("invalid XPath: {error}")),
            Self::Evaluation(error) => {
                let code = match error {
                    EvaluationError::DepthLimit { .. } | EvaluationError::EntryLimit { .. } => 3,
                    _ => 1,
                };
                (code, error.to_string())
            }
            Self::Output(error) => (1, format!("write stdout: {error}")),
            Self::Skipped(errors) => {
                let messages = errors.iter().map(|error| format!("skipped: {error}"));
                return (1, messages.collect());
            }
        };
        (code, vec![message])
    }
}

fn run(out: &mut impl Write, json: bool) -> Result<ExitCode, Failure> {
    let mut skipped = Vec::new();
    match args::parse(std::env::args_os().skip(1)).map_err(Failure::Usage)? {
        Command::Help => out.write_all(args::help().as_bytes()),
        Command::Version => writeln!(out, "{NAME} {}", env!("CARGO_PKG_VERSION")),
        Command::Run {
            root,
            expression,
            options,
            null,
        } => {
            let query = CompiledQuery::compile(&expression).map_err(Failure::Query)?;
            if json {
                return match structured::evaluate(&query, root, &options) {
                    Ok(report) => json::write(out, &report).map_err(Failure::Output),
                    Err(error) => Ok(json::fail(&error)),
                };
            }
            let evaluation = query
                .evaluate_with_options(root, &options)
                .map_err(Failure::Evaluation)?;
            if null {
                output::validate_paths(&evaluation.value).map_err(Failure::Usage)?;
            }
            skipped = evaluation.skipped;
            output::write(out, &evaluation.value, null)
        }
    }
    .map_err(Failure::Output)?;
    out.flush().map_err(Failure::Output)?;
    if !skipped.is_empty() {
        return Err(Failure::Skipped(skipped));
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(unix)]
fn stdout() -> io::Result<impl Write> {
    use std::os::fd::AsFd;
    // The standard stdout wrapper can suppress bad-descriptor errors.
    // Use an owned duplicate so a read-only redirect fails visibly.
    let fd = io::stdout().as_fd().try_clone_to_owned()?;
    Ok(std::fs::File::from(fd))
}

#[cfg(not(unix))]
fn stdout() -> io::Result<impl Write> {
    Ok(io::stdout().lock())
}

fn main() -> ExitCode {
    let json = args::json_requested(std::env::args_os().skip(1));
    stdout()
        .map_err(Failure::Output)
        .and_then(|out| run(&mut io::BufWriter::new(out), json))
        .unwrap_or_else(|error| error.report(json))
}
