//! Model downloads (only once; everything else works offline afterward).

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use flate2::read::GzDecoder;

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

/// Ensures the TinyASR language pack and the Silero VAD model it needs exist at
/// `~/.local/share/palique/models/tinyasr/` (decompressed from Hugging Face).
pub fn ensure_tinyasr_models(
    pack: &str,
    notify_start: bool,
) -> Result<(PathBuf, PathBuf), String> {
    let asr = config::tinyasr_model_path(pack);
    ensure_gz_file(
        &asr,
        &config::tinyasr_model_url(pack),
        &format!("tinyasr-{pack}"),
        notify_start,
    )?;
    let vad = config::tinyasr_vad_path();
    ensure_gz_file(
        &vad,
        &config::tinyasr_vad_url(),
        "silero_vad",
        notify_start,
    )?;
    Ok((asr, vad))
}

fn valid_file(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.len() > 0)
        .unwrap_or(false)
}

fn ensure_gz_file(
    path: &Path,
    url: &str,
    name: &str,
    notify_start: bool,
) -> Result<(), String> {
    if valid_file(path) {
        return Ok(());
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid model file name")?;
    let gz = path.with_file_name(format!("{file_name}.gz"));
    ensure_file(&gz, url, name, notify_start)?;
    if let Err(e) = decompress_gz(&gz, path) {
        let _ = std::fs::remove_file(&gz);
        return Err(e);
    }
    let _ = std::fs::remove_file(&gz);
    Ok(())
}

fn decompress_gz(gz_path: &Path, dest: &Path) -> Result<(), String> {
    let gz = File::open(gz_path)
        .map_err(|e| format!("could not open {}: {e}", gz_path.display()))?;
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid model file name")?;
    let part = dest.with_file_name(format!("{file_name}.part"));
    let mut out = File::create(&part)
        .map_err(|e| format!("could not create {}: {e}", part.display()))?;
    let mut decoder = GzDecoder::new(gz);
    if let Err(e) = io::copy(&mut decoder, &mut out).and_then(|_| out.sync_all()) {
        drop(out);
        let _ = std::fs::remove_file(&part);
        return Err(format!("could not decompress {}: {e}", gz_path.display()));
    }
    drop(out);
    if let Err(e) = std::fs::rename(&part, dest) {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "could not place the model at {}: {e}",
            dest.display()
        ));
    }
    Ok(())
}

fn ensure_file(
    path: &PathBuf,
    url: &str,
    name: &str,
    notify_start: bool,
) -> Result<PathBuf, String> {
    if valid_file(path) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    #[test]
    fn decompresses_gz_into_destination() {
        let dir = std::env::temp_dir().join(format!("palique-download-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let gz_path = dir.join("model.tzf.gz");
        let dest = dir.join("model.tzf");
        let mut enc = GzEncoder::new(File::create(&gz_path).expect("gz file"), Compression::default());
        enc.write_all(b"model-bytes").expect("write gz");
        enc.finish().expect("finish gz");

        decompress_gz(&gz_path, &dest).expect("decompress");
        assert_eq!(std::fs::read(&dest).expect("read dest"), b"model-bytes");
        assert!(!dir.join("model.tzf.part").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
