//! CLI framing and exit status. The reusable types live in the library.
use serde::Serialize;
use std::io::{self, Write};
use std::process::ExitCode;
use xpath_over_fs::structured::{Code, Diagnostic, Report, VERSION};

#[derive(Serialize)]
struct Success<'a, T> {
    version: u8,
    status: &'static str,
    result: T,
    skipped: &'a [Diagnostic],
}

#[derive(Serialize)]
struct Failure<'a> {
    version: u8,
    status: &'static str,
    error: &'a Diagnostic,
}

fn emit(out: &mut impl Write, object: impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *out, &object)?;
    out.write_all(b"\n")?;
    out.flush()
}

pub fn write(out: &mut impl Write, report: &Report) -> io::Result<ExitCode> {
    let partial = !report.skipped.is_empty();
    emit(
        out,
        Success {
            version: VERSION,
            status: if partial { "partial" } else { "ok" },
            result: report.result(),
            skipped: &report.skipped,
        },
    )?;
    Ok(if partial {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

pub fn fail(error: &Diagnostic) -> ExitCode {
    let code = match error.code {
        Code::Usage | Code::Syntax | Code::Unsupported => 2,
        Code::DepthLimit | Code::EntryLimit => 3,
        _ => 1,
    };
    let _ = emit(
        &mut io::stderr().lock(),
        Failure {
            version: VERSION,
            status: "error",
            error,
        },
    );
    ExitCode::from(code)
}
