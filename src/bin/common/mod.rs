//! Shell interface to the metadata-only library API.
const NAME: &str = env!("CARGO_BIN_NAME");

mod args;
mod output;

use args::Command;
use std::io::{self, Write};
use std::process::ExitCode;
use xpath_over_fs::{CompiledQuery, EvaluationError};

enum Failure {
    Usage(String),
    Query(xpath_over_fs::CompileError),
    Evaluation(EvaluationError),
    Output(io::Error),
}

impl Failure {
    fn diagnostic(&self) -> (u8, String) {
        match self {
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
        }
    }
}

fn run(out: &mut impl Write) -> Result<(), Failure> {
    match args::parse(std::env::args_os().skip(1)).map_err(Failure::Usage)? {
        Command::Help => out.write_all(args::help().as_bytes()),
        Command::Version => writeln!(out, "{NAME} {}", env!("CARGO_PKG_VERSION")),
        Command::Run {
            root,
            expression,
            limits,
            null,
        } => {
            let query = CompiledQuery::compile(&expression).map_err(Failure::Query)?;
            let value = query
                .evaluate_with_limits(root, limits)
                .map_err(Failure::Evaluation)?;
            if null {
                output::validate_paths(&value).map_err(Failure::Usage)?;
            }
            output::write(out, &value, null)
        }
    }
    .map_err(Failure::Output)?;
    out.flush().map_err(Failure::Output)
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

pub fn main() -> ExitCode {
    let result = stdout()
        .map_err(Failure::Output)
        .and_then(|out| run(&mut io::BufWriter::new(out)));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let (code, message) = error.diagnostic();
            let _ = writeln!(
                io::stderr().lock(),
                "{NAME}: {}",
                output::diagnostic(&message)
            );
            ExitCode::from(code)
        }
    }
}
