use super::*;

#[test]
fn read_only_redirect() -> TestResult {
    let file = tempfile::NamedTempFile::new()?;
    let fixture = Reference::new()?;
    // A small scalar fails at flush. The large scalar exceeds BufWriter's capacity.
    for size in [4, 32768] {
        let output = xfsq()
            .arg(&fixture.root)
            .arg(format!("'{}'", "a".repeat(size)))
            .stdout(fs::File::open(file.path())?)
            .output()?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.code() == Some(1)
                && output.stdout.is_empty()
                && stderr.starts_with("xfsq: write stdout: ")
                && !stderr.contains("panicked")
                && stderr.lines().count() == 1,
            "read-only redirect, {size} bytes, stdout redirected to sink, {output:?}"
        );
    }
    assert_eq!(file.as_file().metadata()?.len(), 0);
    Ok(())
}
