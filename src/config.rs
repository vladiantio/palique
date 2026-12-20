//! Palique configuration and XDG paths (all in user space, no sudo).

use serde::Deserialize;
use std::fmt;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

pub const APP: &str = "palique";
pub const MODEL_BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

/// Delivery target of a transcription.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Cursor,
    Clipboard,
}

impl Target {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "cursor" => Some(Target::Cursor),
            "clipboard" => Some(Target::Clipboard),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Target::Cursor => "cursor",
            Target::Clipboard => "clipboard",
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

fn deserialize_target<'de, D>(deserializer: D) -> Result<Target, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    Target::parse(&raw).ok_or_else(|| {
        serde::de::Error::custom(format!(
            "invalid target {raw:?}; use \"cursor\" or \"clipboard\""
        ))
    })
}

/// Inference device for Whisper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelDevice {
    Auto,
    Cuda,
    Cpu,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Language for Whisper ("es", "en", ...) or "auto" to detect it.
    pub language: String,
    /// Append a trailing space to the delivered transcription.
    pub trailing_space: bool,
    pub audio: AudioConfig,
    pub model: ModelConfig,
    pub delivery: DeliveryConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// PipeWire node name or id; empty = default microphone.
    pub device: String,
    /// Safety cap per dictation in seconds (0 = no cap).
    pub max_duration_secs: u64,
    /// Short beep when starting/stopping recording.
    pub beep: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ModelConfig {
    /// Model name in ggerganov/whisper.cpp (`ggml-<name>.bin`).
    pub name: String,
    /// Seconds of inactivity before releasing the model (0 = never release).
    pub idle_unload_secs: u64,
    pub device: ModelDevice,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct DeliveryConfig {
    #[serde(deserialize_with = "deserialize_target")]
    pub default_target: Target,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: "es".into(),
            trailing_space: false,
            audio: AudioConfig::default(),
            model: ModelConfig::default(),
            delivery: DeliveryConfig::default(),
        }
    }
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            device: String::new(),
            max_duration_secs: 300,
            beep: false,
        }
    }
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            name: "large-v3-turbo-q5_0".into(),
            idle_unload_secs: 120,
            device: ModelDevice::Auto,
        }
    }
}

impl Default for DeliveryConfig {
    fn default() -> Self {
        Self {
            default_target: Target::Cursor,
        }
    }
}

impl Config {
    /// Loads `~/.config/palique/config.toml`; if it does not exist, uses the default values.
    pub fn load() -> Result<Self, String> {
        let path = config_path();
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("could not read {}: {e}", path.display()))?;
        let cfg: Config = toml::from_str(&raw)
            .map_err(|e| format!("invalid configuration in {}: {e}", path.display()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    fn validate(&self) -> Result<(), String> {
        if self.language.trim().is_empty() {
            return Err("language cannot be empty (use \"auto\" for auto-detection)".into());
        }
        let name = self.model.name.trim();
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name.contains("..")
            || name.contains('\0')
        {
            return Err(format!("invalid model.name: {:?}", self.model.name));
        }
        Ok(())
    }

    /// Language as passed to whisper.cpp (`None` = auto-detect).
    pub fn language_opt(&self) -> Option<&str> {
        let lang = self.language.trim();
        if lang.eq_ignore_ascii_case("auto") {
            None
        } else {
            Some(lang)
        }
    }
}

/// Commented template written on first installation.
pub const DEFAULT_CONFIG_TOML: &str = r#"# Palique configuration

# Transcription language: "es", "en", ... or "auto" to detect it.
language = "es"

# Add a trailing space to every delivered transcription.
trailing_space = false

[audio]
# Microphone PipeWire node name or id; empty = system default microphone.
device = ""
# Safety cap per dictation, in seconds (0 = no cap).
max_duration_secs = 300
# Short beep when starting and stopping recording.
beep = false

[model]
# Whisper model from https://huggingface.co/ggerganov/whisper.cpp (ggml-<name>.bin file).
name = "large-v3-turbo-q5_0"
# Seconds of inactivity after which the model is released from GPU/RAM (0 = never release).
idle_unload_secs = 120
# Inference device: "auto" (GPU if available; otherwise CPU), "cuda", or "cpu".
device = "auto"

[delivery]
# Target of `palique toggle` with no options and of the left click in the tray:
# "cursor" or "clipboard".
default_target = "cursor"
"#;

fn home_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home);
    }
    PathBuf::from("/tmp")
}

fn xdg_dir(var: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(var) {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => home_dir().join(fallback),
    }
}

pub fn config_dir() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config").join(APP)
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

pub fn data_dir() -> PathBuf {
    xdg_dir("XDG_DATA_HOME", ".local/share").join(APP)
}

pub fn models_dir() -> PathBuf {
    data_dir().join("models")
}

pub fn model_path(name: &str) -> PathBuf {
    models_dir().join(format!("ggml-{}.bin", name.trim()))
}

pub fn model_url(name: &str) -> String {
    format!("{MODEL_BASE_URL}/ggml-{}.bin", name.trim())
}

/// User runtime directory (`$XDG_RUNTIME_DIR/palique`).
pub fn runtime_dir() -> PathBuf {
    let base = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => {
            let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
            std::env::temp_dir().join(format!("palique-runtime-{user}"))
        }
    };
    base.join(APP)
}

pub fn socket_path() -> PathBuf {
    runtime_dir().join("palique.sock")
}

pub fn log_path() -> PathBuf {
    runtime_dir().join("service.log")
}

pub fn ensure_runtime_dir() -> std::io::Result<PathBuf> {
    let dir = runtime_dir();
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    Ok(dir)
}

pub fn ensure_parent(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(parent)?;
    }
    Ok(())
}

/// Writes the default config if it does not exist; never overwrites an existing one.
pub fn write_default_config_if_missing() -> Result<bool, String> {
    let path = config_path();
    if path.exists() {
        return Ok(false);
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(config_dir())
        .map_err(|e| format!("could not create {}: {e}", config_dir().display()))?;
    fs::write(&path, DEFAULT_CONFIG_TOML)
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_toml_matches_defaults() {
        let cfg: Config = toml::from_str(DEFAULT_CONFIG_TOML).expect("valid template");
        cfg.validate().expect("valid configuration");
        assert_eq!(cfg.language, "es");
        assert!(!cfg.trailing_space);
        assert_eq!(cfg.audio.device, "");
        assert_eq!(cfg.audio.max_duration_secs, 300);
        assert!(!cfg.audio.beep);
        assert_eq!(cfg.model.name, "large-v3-turbo-q5_0");
        assert_eq!(cfg.model.idle_unload_secs, 120);
        assert_eq!(cfg.model.device, ModelDevice::Auto);
        assert_eq!(cfg.delivery.default_target, Target::Cursor);
    }

    #[test]
    fn parses_targets_and_rejects_unknown() {
        assert_eq!(Target::parse("cursor"), Some(Target::Cursor));
        assert_eq!(Target::parse("clipboard"), Some(Target::Clipboard));
        assert_eq!(Target::parse("telepathy"), None);
        let bad: Result<Config, _> = toml::from_str("[delivery]\ndefault_target = \"telepathy\"\n");
        assert!(bad.is_err());
    }

    #[test]
    fn language_auto_is_none() {
        let mut cfg = Config::default();
        assert_eq!(cfg.language_opt(), Some("es"));
        cfg.language = "auto".into();
        assert_eq!(cfg.language_opt(), None);
    }

    #[test]
    fn rejects_traversal_in_model_name() {
        let mut cfg = Config::default();
        cfg.model.name = "../secret".into();
        assert!(cfg.validate().is_err());
    }
}
