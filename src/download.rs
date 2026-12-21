//! Model downloads (only once; everything else works offline afterward).

use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::{config, notify};

/// Ensures the configured Whisper model `name` exists at `~/.local/share/palique/models/`.
pub fn ensure_model(name: &str, notify_start: bool) -> Result<PathBuf, String> {
    let path = config::model_path(name);
    let url = config::model_url(name);
    ensure_file(&path, &url, name, notify_start)
}

/// Ensures the configured streaming GGUF model exists at `~/.local/share/palique/models/`.
pub fn ensure_streaming_model(name: &str, notify_start: bool) -> Result<PathBuf, String> {
    let path = config::streaming_model_path(name);
    let url = config::streaming_model_url(name);
    ensure_file(&path, &url, name, notify_start)
}

fn ensure_file(
    path: &PathBuf,
    url: &str,
    name: &str,
    notify_start: bool,
) -> Result<PathBuf, String> {
    if let Ok(meta) = std::fs::metadata(path)
        && meta.is_file()
        && meta.len() > 0
    {
        return Ok(path.clone());
    }
    config::ensure_parent(path).map_err(|e| format!("could not create the model folder: {e}"))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid model name")?;
    let part = path.with_file_name(format!("{file_name}.part"));

    if notify_start {
        notify::send(
            "Palique",
            &format!("Downloading model {name}… (first time only)"),
        );
    }
    eprintln!("palique: downloading {url}");
    let status = Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--continue-at",
            "-",
            "--output",
        ])
        .arg(&part)
        .arg(url)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| format!("could not run curl: {e}"))?;

    if !status.success() {
        // Keep a non-empty .part so we can resume with --continue-at.
        if std::fs::metadata(&part)
            .map(|m| m.len() == 0)
            .unwrap_or(false)
        {
            let _ = std::fs::remove_file(&part);
        }
        return Err(format!(
            "could not download model {name} (curl code {:?})",
            status.code()
        ));
    }
    if std::fs::metadata(&part)
        .map(|m| m.len() == 0)
        .unwrap_or(true)
    {
        let _ = std::fs::remove_file(&part);
        return Err(format!("the download of model {name} was empty"));
    }
    std::fs::rename(&part, path)
        .map_err(|e| format!("could not place the model at {}: {e}", path.display()))?;
    Ok(path.clone())
}
