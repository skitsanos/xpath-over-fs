//! Keep this test in its own executable. On macOS the pipe and close-on-exec
//! setup are separate operations. A parallel spawn could inherit the reader.
#![cfg(unix)]

use std::io;
use std::process::Command;

#[test]
fn closed_pipe() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let schema = serde_json::from_str(include_str!("../docs/xfsq-v1.schema.json"))?;
    let validator = jsonschema::validator_for(&schema)?;
    for json in [false, true] {
        for size in [4, 32768] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_xfsq"));
            if json {
                command.arg("--json");
            }
            let (reader, writer) = io::pipe()?;
            drop(reader);
            let output = command
                .arg(root.path())
                .arg(format!("'{}'", "a".repeat(size)))
                .stdout(writer)
                .output()?;
            let message = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.code() == Some(1)
                    && output.stdout.is_empty()
                    && message.lines().count() == 1
                    && message.ends_with('\n')
                    && !message.contains("panicked"),
                "closed pipe, json={json}, {size} bytes, {output:?}"
            );
            if json {
                let body: serde_json::Value = serde_json::from_slice(&output.stderr)?;
                assert!(validator.is_valid(&body), "{body}");
                assert_eq!(body["error"]["code"], "output");
                assert_eq!(body["error"]["operation"], "write stdout");
            } else {
                assert!(message.starts_with("xfsq: write stdout: "), "{message}");
            }
        }
    }
    Ok(())
}
