use super::*;
use std::io;
use std::process::Stdio;

fn check(name: &str, sink: impl Fn() -> io::Result<Stdio>) -> TestResult {
    let fixture = Reference::new()?;
    // A small scalar fails at flush. The large scalar exceeds BufWriter's capacity.
    for size in [4, 32768] {
        let output = cli()
            .arg(&fixture.root)
            .arg(format!("'{}'", "a".repeat(size)))
            .stdout(sink()?)
            .output()?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.code() == Some(1)
                && output.stdout.is_empty()
                && stderr.starts_with("xpath-over-fs: write stdout: ")
                && !stderr.contains("panicked")
                && stderr.lines().count() == 1,
            "{name}, {size} bytes, stdout redirected to sink, {output:?}"
        );
    }
    Ok(())
}

#[test]
fn closed_pipe() -> TestResult {
    check("closed pipe", || {
        let (reader, writer) = io::pipe()?;
        drop(reader);
        Ok(writer.into())
    })
}

#[test]
fn read_only_redirect() -> TestResult {
    let file = tempfile::NamedTempFile::new()?;
    check("read-only redirect", || {
        fs::File::open(file.path()).map(Stdio::from)
    })?;
    assert_eq!(file.as_file().metadata()?.len(), 0);
    Ok(())
}
