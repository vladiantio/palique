//! Clipboard delivery via `wl-copy` (wl-clipboard).

use std::io::Write;
use std::process::{Command, Stdio};

pub fn copy(text: &str) -> Result<(), String> {
    let mut child = Command::new("wl-copy")
        .args(["--type", "text/plain;charset=utf-8"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not run wl-copy: {e}"))?;
    {
        let mut stdin = child.stdin.take().ok_or("wl-copy did not open standard input")?;
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("could not send text to wl-copy: {e}"))?;
    }
    let status = child
        .wait()
        .map_err(|e| format!("could not wait for wl-copy: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "wl-copy exited with an error (code {:?})",
            status.code()
        ))
    }
}
