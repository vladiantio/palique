//! Palique configuration and XDG paths (all in user space, no sudo).

use serde::Deserialize;
use std::fmt;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

pub const APP: &str = "palique";
pub const MODEL_BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";
pub const NEMOTRON_MODEL_BASE_URL: &str =
    "https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b/resolve/main";
pub const TINYASR_MODEL_BASE_URL: &str =
    "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main";

/// TinyASR model packs (file name without extension in `models/`) and the
/// language codes each one recognizes. Packs that share a language (`en`) are
/// listed in preference order.
pub const TINYASR_PACKS: &[(&str, &[&str])] = &[
    ("am", &["am"]),
    ("ar", &["ar"]),
    ("be", &["be"]),
    ("bn", &["bn"]),
    ("el", &["el"]),
    ("fa", &["fa"]),
    ("he", &["he"]),
    ("ja", &["ja"]),
    ("ko", &["ko"]),
    ("ku", &["ku"]),
    ("mn", &["mn"]),
    ("my", &["my"]),
    ("tg", &["tg"]),
    ("tk", &["tk"]),
    ("uz", &["uz"]),
    ("vi", &["vi"]),
    ("yue", &["yue"]),
    ("zh", &["zh"]),
    ("en-es-it-pt", &["en", "es", "it", "pt"]),
    ("en-ru-uk", &["en", "ru", "uk"]),
    ("en-fa", &["en", "fa"]),
    ("en-km", &["en", "km"]),
    ("bg-sr-hr-bs-sl-mk", &["bg", "sr", "hr", "bs", "sl", "mk"]),
    ("fr-de", &["fr", "de"]),
    ("gu-bn-pa-si-or-as", &["gu", "bn", "pa", "si", "or", "as"]),
    ("hi-mr-ur", &["hi", "mr", "ur"]),
    ("hu-fi-et", &["hu", "fi", "et"]),
    ("id-ms", &["id", "ms"]),
    ("ka-hy", &["ka", "hy"]),
    ("kk-ky", &["kk", "ky"]),
    ("lt-lv", &["lt", "lv"]),
    (
        "nl-sv-no-da-is-af",
        &["nl", "sv", "nb", "nn", "no", "da", "is", "af"],
    ),
    ("pl-cs-sk", &["pl", "cs", "sk"]),
    ("ro-sq", &["ro", "sq"]),
    ("ta-te-kn-ml", &["ta", "te", "kn", "ml"]),
    ("th-lo", &["th", "lo"]),
    ("tr-az", &["tr", "az"]),
    ("tt-ba", &["tt", "ba"]),
];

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

/// HUD position on screen (layer-shell anchor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudPosition {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl HudPosition {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "top-left" => Some(Self::TopLeft),
            "top-center" => Some(Self::TopCenter),
            "top-right" => Some(Self::TopRight),
            "center-left" => Some(Self::CenterLeft),
            "center" => Some(Self::Center),
            "center-right" => Some(Self::CenterRight),
            "bottom-left" => Some(Self::BottomLeft),
            "bottom-center" => Some(Self::BottomCenter),
            "bottom-right" => Some(Self::BottomRight),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::TopCenter => "top-center",
            Self::TopRight => "top-right",
            Self::CenterLeft => "center-left",
            Self::Center => "center",
            Self::CenterRight => "center-right",
            Self::BottomLeft => "bottom-left",
            Self::BottomCenter => "bottom-center",
            Self::BottomRight => "bottom-right",
        }
    }
}

impl Default for HudPosition {
    fn default() -> Self {
        Self::BottomCenter
    }
}

fn deserialize_hud_position<'de, D>(deserializer: D) -> Result<HudPosition, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    HudPosition::parse(&raw).ok_or_else(|| {
        serde::de::Error::custom(format!(
            "invalid HUD position {raw:?}; use top-left, top-center, top-right, center-left, center, center-right, bottom-left, bottom-center, or bottom-right"
        ))
    })
}

pub const DEFAULT_HUD_BAR_COLOR: &str = "#E5484D";
pub const DEFAULT_HUD_BACKGROUND_COLOR: &str = "#000000";

/// Converts a hexadecimal color `#RRGGBB` to RGB.
pub fn parse_hex_color(s: &str) -> Option<[u8; 3]> {
    let hex = s.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

/// HUD configuration with waveform during recording.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct HudConfig {
    pub enabled: bool,
    pub width: u32,
    pub height: u32,
    #[serde(deserialize_with = "deserialize_hud_position")]
    pub position: HudPosition,
    pub margin: u32,
    pub bars: u32,
    pub monitor: String,
    pub bar_color: String,
    pub background_color: String,
    pub background_opacity: f32,
}

impl Default for HudConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            width: 320,
            height: 64,
            position: HudPosition::BottomCenter,
            margin: 48,
            bars: 36,
            monitor: String::new(),
            bar_color: DEFAULT_HUD_BAR_COLOR.into(),
            background_color: DEFAULT_HUD_BACKGROUND_COLOR.into(),
            background_opacity: 0.7,
        }
    }
}

impl HudConfig {
    pub fn bar_rgb(&self) -> [u8; 3] {
        parse_hex_color(&self.bar_color).unwrap_or([0xE5, 0x48, 0x4D])
    }

    pub fn background_rgb(&self) -> [u8; 3] {
        parse_hex_color(&self.background_color).unwrap_or([0x00, 0x00, 0x00])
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

/// Inference device for Whisper and Nemotron (ignored by TinyASR, CPU only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelDevice {
    Auto,
    Cuda,
    Cpu,
}

impl ModelDevice {
    pub fn as_str(self) -> &'static str {
        match self {
            ModelDevice::Auto => "auto",
            ModelDevice::Cuda => "cuda",
            ModelDevice::Cpu => "cpu",
        }
    }
}

/// Transcription backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineBackend {
    Whisper,
    Nemotron,
    Tinyasr,
    TinyasrStream,
}

impl EngineBackend {
    pub fn label(self) -> &'static str {
        match self {
            EngineBackend::Whisper => "Whisper",
            EngineBackend::Nemotron => "Nemotron",
            EngineBackend::Tinyasr => "TinyASR",
            EngineBackend::TinyasrStream => "TinyASR Streaming",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            EngineBackend::Whisper => "whisper",
            EngineBackend::Nemotron => "nemotron",
            EngineBackend::Tinyasr => "tinyasr",
            EngineBackend::TinyasrStream => "tinyasr-stream",
        }
    }

    pub fn is_tinyasr(self) -> bool {
        matches!(self, EngineBackend::Tinyasr | EngineBackend::TinyasrStream)
    }
}

fn deserialize_engine_backend<'de, D>(deserializer: D) -> Result<EngineBackend, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "whisper" => Ok(EngineBackend::Whisper),
        "nemotron" => Ok(EngineBackend::Nemotron),
        "tinyasr" => Ok(EngineBackend::Tinyasr),
        "tinyasr-stream" => Ok(EngineBackend::TinyasrStream),
        _ => Err(serde::de::Error::custom(format!(
            "invalid engine.backend {raw:?}; use \"whisper\", \"nemotron\", \"tinyasr\", or \"tinyasr-stream\""
        ))),
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Language for transcription ("es", "en", ...) or "auto" to detect it.
    pub language: String,
    /// Append a trailing space to the delivered transcription.
    pub trailing_space: bool,
    pub audio: AudioConfig,
    pub engine: EngineConfig,
    pub whisper: WhisperConfig,
    pub nemotron: NemotronConfig,
    pub tinyasr: TinyasrConfig,
    pub delivery: DeliveryConfig,
    pub hud: HudConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct EngineConfig {
    #[serde(deserialize_with = "deserialize_engine_backend")]
    pub backend: EngineBackend,
    /// Seconds of inactivity before releasing the model (0 = never release).
    pub idle_unload_secs: u64,
    /// Inference device: "auto", "cuda", or "cpu" (ignored by TinyASR).
    pub device: ModelDevice,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct WhisperConfig {
    /// Model name in ggerganov/whisper.cpp (`ggml-<name>.bin`).
    pub model: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct NemotronConfig {
    /// GGUF file for the streaming model (downloaded to the models folder).
    pub model: String,
    /// Streaming latency in ms: 80, 160, 320, 560, or 1120.
    pub chunk_ms: u32,
    /// Trailing silence in ms that finalizes an utterance.
    pub endpoint_ms: u32,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            backend: EngineBackend::Whisper,
            idle_unload_secs: 120,
            device: ModelDevice::Auto,
        }
    }
}

impl Default for WhisperConfig {
    fn default() -> Self {
        Self {
            model: "large-v3-turbo-q5_0".into(),
        }
    }
}

impl Default for NemotronConfig {
    fn default() -> Self {
        Self {
            model: "nemotron-3.5-asr-streaming-0.6b.q8_0.gguf".into(),
            chunk_ms: 320,
            endpoint_ms: 800,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct TinyasrConfig {
    /// Beam width of the full-context pass (1 = greedy, faster).
    pub beam: usize,
    /// Compute threads: 0 = all available cores, 1..=256 = fixed number.
    pub threads: usize,
    /// Save CPU in streaming sessions (`tinyasr-stream` only).
    pub low_cpu: bool,
    /// Words or phrases to bias recognition toward (names, jargon).
    pub hotwords: Vec<String>,
}

impl Default for TinyasrConfig {
    fn default() -> Self {
        Self {
            beam: 4,
            threads: 0,
            low_cpu: false,
            hotwords: Vec::new(),
        }
    }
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
            engine: EngineConfig::default(),
            whisper: WhisperConfig::default(),
            nemotron: NemotronConfig::default(),
            tinyasr: TinyasrConfig::default(),
            delivery: DeliveryConfig::default(),
            hud: HudConfig::default(),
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

impl Default for DeliveryConfig {
    fn default() -> Self {
        Self {
            default_target: Target::Cursor,
        }
    }
}

impl Config {
    /// Loads `~/.config/palique/config.toml`; if it does not exist, uses the default values.
    /// Legacy configurations (`[model]`, `[streaming]`) are migrated and rewritten.
    pub fn load() -> Result<Self, String> {
        Self::load_from_path(&config_path())
    }

    fn load_from_path(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("could not read {}: {e}", path.display()))?;
        let doc: toml::Value = toml::from_str(&raw)
            .map_err(|e| format!("invalid configuration in {}: {e}", path.display()))?;
        if !has_legacy_layout(&doc) {
            let cfg: Config = toml::from_str(&raw)
                .map_err(|e| format!("invalid configuration in {}: {e}", path.display()))?;
            cfg.validate()?;
            return Ok(cfg);
        }
        let mut migrated = doc;
        migrate_legacy_layout(&mut migrated);
        let cfg: Config = migrated
            .try_into()
            .map_err(|e| format!("invalid configuration in {}: {e}", path.display()))?;
        cfg.validate()?;
        let rendered = render_config(&cfg);
        let mut backup = path.as_os_str().to_os_string();
        backup.push(".bak");
        let backup = PathBuf::from(backup);
        fs::write(&backup, &raw).map_err(|e| {
            format!(
                "could not back up {} to {}: {e}",
                path.display(),
                backup.display()
            )
        })?;
        write_config_atomic(path, &rendered)?;
        eprintln!(
            "palique: migrated configuration to the per-backend layout (backup at {})",
            backup.display()
        );
        Ok(cfg)
    }

    fn validate(&self) -> Result<(), String> {
        if self.language.trim().is_empty() {
            return Err("language cannot be empty (use \"auto\" for auto-detection)".into());
        }
        if self.engine.backend.is_tinyasr() {
            self.tinyasr_pack()?;
        }
        let name = self.whisper.model.trim();
        if name.is_empty()
            || name.contains('/')
            || name.contains('\\')
            || name.contains("..")
            || name.contains('\0')
        {
            return Err(format!("invalid whisper.model: {:?}", self.whisper.model));
        }
        let nemotron_name = self.nemotron.model.trim();
        if nemotron_name.is_empty()
            || nemotron_name.contains('/')
            || nemotron_name.contains('\\')
            || nemotron_name.contains("..")
            || nemotron_name.contains('\0')
        {
            return Err(format!(
                "invalid nemotron.model: {:?}",
                self.nemotron.model
            ));
        }
        if !matches!(self.nemotron.chunk_ms, 80 | 160 | 320 | 560 | 1120) {
            return Err(format!(
                "nemotron.chunk_ms must be 80, 160, 320, 560, or 1120: {}",
                self.nemotron.chunk_ms
            ));
        }
        if !(200..=5000).contains(&self.nemotron.endpoint_ms) {
            return Err(format!(
                "nemotron.endpoint_ms out of range (200–5000): {}",
                self.nemotron.endpoint_ms
            ));
        }
        if !(1..=8).contains(&self.tinyasr.beam) {
            return Err(format!(
                "tinyasr.beam out of range (1–8): {}",
                self.tinyasr.beam
            ));
        }
        if self.tinyasr.threads > 256 {
            return Err(format!(
                "tinyasr.threads out of range (0–256): {}",
                self.tinyasr.threads
            ));
        }
        if self.tinyasr.hotwords.iter().any(|h| h.trim().is_empty()) {
            return Err("tinyasr.hotwords entries cannot be empty".into());
        }
        let hud = &self.hud;
        if !(120..=3840).contains(&hud.width) {
            return Err(format!("hud.width out of range (120–3840): {}", hud.width));
        }
        if !(24..=512).contains(&hud.height) {
            return Err(format!("hud.height out of range (24–512): {}", hud.height));
        }
        if hud.margin > 1000 {
            return Err(format!("hud.margin out of range (0–1000): {}", hud.margin));
        }
        if !(8..=128).contains(&hud.bars) {
            return Err(format!("hud.bars out of range (8–128): {}", hud.bars));
        }
        if parse_hex_color(&hud.bar_color).is_none() {
            return Err(format!(
                "invalid hud.bar_color: {:?} (use #RRGGBB)",
                hud.bar_color
            ));
        }
        if parse_hex_color(&hud.background_color).is_none() {
            return Err(format!(
                "invalid hud.background_color: {:?} (use #RRGGBB)",
                hud.background_color
            ));
        }
        if !hud.background_opacity.is_finite() || !(0.0..=1.0).contains(&hud.background_opacity) {
            return Err(format!(
                "hud.background_opacity must be between 0.0 and 1.0: {}",
                hud.background_opacity
            ));
        }
        Ok(())
    }

    /// TinyASR pack for the configured language (tinyasr recognizes exactly one
    /// language and has no auto-detection).
    pub fn tinyasr_pack(&self) -> Result<&'static str, String> {
        let lang = self.language.trim();
        if lang.eq_ignore_ascii_case("auto") {
            return Err(
                "the TinyASR backend needs a concrete language (tinyasr does not auto-detect); set language to a supported code such as \"es\""
                    .into(),
            );
        }
        tinyasr_pack(lang).ok_or_else(|| {
            format!(
                "language {:?} has no TinyASR model pack; supported codes: {}",
                lang,
                tinyasr_supported_languages()
            )
        })
    }

    /// Trimmed, non-empty TinyASR hotwords (validation rejects empty entries).
    pub fn tinyasr_hotwords(&self) -> Vec<&str> {
        self.tinyasr
            .hotwords
            .iter()
            .map(|h| h.trim())
            .filter(|h| !h.is_empty())
            .collect()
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

    /// Language prompt as passed to the Nemotron model (`None` = auto-detect).
    pub fn nemotron_language_opt(&self) -> Option<String> {
        let lang = self.language.trim();
        if lang.eq_ignore_ascii_case("auto") {
            return None;
        }
        if lang.contains('-') {
            return Some(lang.to_string());
        }
        let locale = match lang.to_ascii_lowercase().as_str() {
            "es" => "es-ES",
            "en" => "en-US",
            "fr" => "fr-FR",
            "de" => "de-DE",
            "it" => "it-IT",
            "pt" => "pt-BR",
            "nl" => "nl-NL",
            "ru" => "ru-RU",
            "ar" => "ar-AR",
            "hi" => "hi-IN",
            "ja" => "ja-JP",
            "ko" => "ko-KR",
            "vi" => "vi-VN",
            "uk" => "uk-UA",
            "tr" => "tr-TR",
            "pl" => "pl-PL",
            "sv" => "sv-SE",
            "cs" => "cs-CZ",
            "nb" | "no" => "nb-NO",
            "da" => "da-DK",
            "bg" => "bg-BG",
            "fi" => "fi-FI",
            "hr" => "hr-HR",
            "sk" => "sk-SK",
            "zh" => "zh-CN",
            "hu" => "hu-HU",
            "ro" => "ro-RO",
            "et" => "et-EE",
            "el" => "el-GR",
            "lt" => "lt-LT",
            "lv" => "lv-LV",
            "mt" => "mt-MT",
            "sl" => "sl-SI",
            "he" => "he-IL",
            "th" => "th-TH",
            "nn" => "nn-NO",
            _ => return Some(lang.to_string()),
        };
        Some(locale.to_string())
    }
}

fn has_legacy_layout(doc: &toml::Value) -> bool {
    let Some(table) = doc.as_table() else {
        return false;
    };
    table.get("model").is_some_and(toml::Value::is_table)
        || table.get("streaming").is_some_and(toml::Value::is_table)
}

fn set_if_absent(root: &mut toml::Table, section: &str, key: &str, value: toml::Value) {
    match root.get_mut(section) {
        Some(toml::Value::Table(table)) => {
            if !table.contains_key(key) {
                table.insert(key.to_string(), value);
            }
        }
        Some(_) => {}
        None => {
            let mut table = toml::Table::new();
            table.insert(key.to_string(), value);
            root.insert(section.to_string(), toml::Value::Table(table));
        }
    }
}

/// Moves legacy `[model]` and `[streaming]` values into the per-backend layout.
/// Values already present in the new sections take precedence.
fn migrate_legacy_layout(doc: &mut toml::Value) {
    let Some(root) = doc.as_table_mut() else {
        return;
    };
    let model = match root.remove("model") {
        Some(toml::Value::Table(table)) => Some(table),
        Some(other) => {
            root.insert("model".into(), other);
            None
        }
        None => None,
    };
    let streaming = match root.remove("streaming") {
        Some(toml::Value::Table(table)) => Some(table),
        Some(other) => {
            root.insert("streaming".into(), other);
            None
        }
        None => None,
    };
    if let Some(model) = model {
        if let Some(value) = model.get("name") {
            set_if_absent(root, "whisper", "model", value.clone());
        }
        if let Some(value) = model.get("idle_unload_secs") {
            set_if_absent(root, "engine", "idle_unload_secs", value.clone());
        }
        if let Some(value) = model.get("device") {
            set_if_absent(root, "engine", "device", value.clone());
        }
    }
    if let Some(streaming) = streaming {
        for key in ["model", "chunk_ms", "endpoint_ms"] {
            if let Some(value) = streaming.get(key) {
                set_if_absent(root, "nemotron", key, value.clone());
            }
        }
    }
}

fn write_config_atomic(path: &Path, content: &str) -> Result<(), String> {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("config.toml");
    let tmp = path.with_file_name(format!(".{file_name}.tmp"));
    fs::write(&tmp, content)
        .map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("could not replace {}: {e}", path.display()));
    }
    Ok(())
}

fn toml_string(value: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn toml_string_list(values: &[String]) -> String {
    let items: Vec<String> = values.iter().map(|value| toml_string(value)).collect();
    format!("[{}]", items.join(", "))
}

/// Renders the canonical commented config file with the values from `cfg`.
fn render_config(cfg: &Config) -> String {
    format!(
        r##"# Palique configuration

# Transcription language: "es", "en", ... or "auto" to detect it.
language = {}

# Add a trailing space to every delivered transcription.
trailing_space = {}

[audio]
# Microphone PipeWire node name or id; empty = system default microphone.
device = {}
# Safety cap per dictation, in seconds (0 = no cap).
max_duration_secs = {}
# Short beep when starting and stopping recording.
beep = {}

[engine]
# Transcription backend: "whisper" (record, then transcribe), "nemotron" (streaming),
# "tinyasr" (record, then transcribe, CPU only; needs a concrete language, not "auto"),
# or "tinyasr-stream" (streaming, CPU only; needs a concrete language, not "auto").
backend = {}
# Seconds of inactivity after which the model is released from GPU/RAM (0 = never release).
idle_unload_secs = {}
# Inference device: "auto" (GPU if available; otherwise CPU), "cuda", or "cpu".
# Ignored by the TinyASR backends (CPU only).
device = {}

[whisper]
# Whisper model from https://huggingface.co/ggerganov/whisper.cpp (ggml-<name>.bin file).
model = {}

[nemotron]
# Nemotron 3.5 ASR Streaming model (GGUF from Hugging Face).
model = {}
# Streaming latency in ms: 80, 160, 320, 560, or 1120.
chunk_ms = {}
# Trailing silence in ms that finalizes an utterance while streaming.
endpoint_ms = {}

[tinyasr]
# TinyASR batch and streaming options (CPU only; the model pack comes from language).
# Beam width of the full-context pass (1 = greedy, faster; 4 = default; range 1–8).
beam = {}
# Compute threads: 0 = all available cores (range 0–256; 1 = single thread).
threads = {}
# Save CPU in streaming sessions (tinyasr-stream only).
low_cpu = {}
# Words or phrases to bias recognition toward (names, jargon).
hotwords = {}

[delivery]
# Target of `palique toggle` with no options and of the left click in the tray:
# "cursor" or "clipboard".
default_target = {}

[hud]
# Show the real-time waveform HUD during recording.
enabled = {}
# Size in logical pixels (width 120–3840, height 24–512).
width = {}
height = {}
# Position: top-left, top-center, top-right, center-left, center,
# center-right, bottom-left, bottom-center, or bottom-right ("center" ignores margin).
position = {}
# Margin in logical pixels from anchored edges (0–1000).
margin = {}
# Number of waveform bars (8–128).
bars = {}
# Monitor to show it on: empty = all; or exact output name (e.g. "DP-1").
monitor = {}
# Hexadecimal colors #RRGGBB and background opacity (0.0–1.0).
bar_color = {}
background_color = {}
background_opacity = {}
"##,
        toml_string(&cfg.language),
        cfg.trailing_space,
        toml_string(&cfg.audio.device),
        cfg.audio.max_duration_secs,
        cfg.audio.beep,
        toml_string(cfg.engine.backend.as_str()),
        cfg.engine.idle_unload_secs,
        toml_string(cfg.engine.device.as_str()),
        toml_string(&cfg.whisper.model),
        toml_string(&cfg.nemotron.model),
        cfg.nemotron.chunk_ms,
        cfg.nemotron.endpoint_ms,
        cfg.tinyasr.beam,
        cfg.tinyasr.threads,
        cfg.tinyasr.low_cpu,
        toml_string_list(&cfg.tinyasr.hotwords),
        toml_string(cfg.delivery.default_target.as_str()),
        cfg.hud.enabled,
        cfg.hud.width,
        cfg.hud.height,
        toml_string(cfg.hud.position.as_str()),
        cfg.hud.margin,
        cfg.hud.bars,
        toml_string(&cfg.hud.monitor),
        toml_string(&cfg.hud.bar_color),
        toml_string(&cfg.hud.background_color),
        cfg.hud.background_opacity,
    )
}

/// Commented template written on first installation.
pub const DEFAULT_CONFIG_TOML: &str = r##"# Palique configuration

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

[engine]
# Transcription backend: "whisper" (record, then transcribe), "nemotron" (streaming),
# "tinyasr" (record, then transcribe, CPU only; needs a concrete language, not "auto"),
# or "tinyasr-stream" (streaming, CPU only; needs a concrete language, not "auto").
backend = "whisper"
# Seconds of inactivity after which the model is released from GPU/RAM (0 = never release).
idle_unload_secs = 120
# Inference device: "auto" (GPU if available; otherwise CPU), "cuda", or "cpu".
# Ignored by the TinyASR backends (CPU only).
device = "auto"

[whisper]
# Whisper model from https://huggingface.co/ggerganov/whisper.cpp (ggml-<name>.bin file).
model = "large-v3-turbo-q5_0"

[nemotron]
# Nemotron 3.5 ASR Streaming model (GGUF from Hugging Face).
model = "nemotron-3.5-asr-streaming-0.6b.q8_0.gguf"
# Streaming latency in ms: 80, 160, 320, 560, or 1120.
chunk_ms = 320
# Trailing silence in ms that finalizes an utterance while streaming.
endpoint_ms = 800

[tinyasr]
# TinyASR batch and streaming options (CPU only; the model pack comes from language).
# Beam width of the full-context pass (1 = greedy, faster; 4 = default; range 1–8).
beam = 4
# Compute threads: 0 = all available cores (range 0–256; 1 = single thread).
threads = 0
# Save CPU in streaming sessions (tinyasr-stream only).
low_cpu = false
# Words or phrases to bias recognition toward (names, jargon).
hotwords = []

[delivery]
# Target of `palique toggle` with no options and of the left click in the tray:
# "cursor" or "clipboard".
default_target = "cursor"

[hud]
# Show the real-time waveform HUD during recording.
enabled = true
# Size in logical pixels (width 120–3840, height 24–512).
width = 320
height = 64
# Position: top-left, top-center, top-right, center-left, center,
# center-right, bottom-left, bottom-center, or bottom-right ("center" ignores margin).
position = "bottom-center"
# Margin in logical pixels from anchored edges (0–1000).
margin = 48
# Number of waveform bars (8–128).
bars = 36
# Monitor to show it on: empty = all; or exact output name (e.g. "DP-1").
monitor = ""
# Hexadecimal colors #RRGGBB and background opacity (0.0–1.0).
bar_color = "#E5484D"
background_color = "#000000"
background_opacity = 0.7
"##;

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

pub fn nemotron_model_path(name: &str) -> PathBuf {
    models_dir().join(name.trim())
}

pub fn nemotron_model_url(name: &str) -> String {
    format!("{NEMOTRON_MODEL_BASE_URL}/{}", name.trim())
}

/// TinyASR pack that covers `language` (first pack listed for shared languages).
pub fn tinyasr_pack(language: &str) -> Option<&'static str> {
    let lang = language.trim();
    if lang.is_empty() || lang.eq_ignore_ascii_case("auto") {
        return None;
    }
    let base = lang
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    TINYASR_PACKS
        .iter()
        .find_map(|(pack, langs)| langs.iter().any(|code| *code == base).then_some(*pack))
}

/// Sorted, comma-separated list of language codes with a TinyASR model pack.
pub fn tinyasr_supported_languages() -> String {
    let mut codes: Vec<&str> = TINYASR_PACKS
        .iter()
        .flat_map(|(_, langs)| langs.iter().copied())
        .collect();
    codes.sort_unstable();
    codes.dedup();
    codes.join(", ")
}

pub fn tinyasr_dir() -> PathBuf {
    models_dir().join("tinyasr")
}

pub fn tinyasr_model_path(pack: &str) -> PathBuf {
    tinyasr_dir().join(format!("{pack}.tzf"))
}

pub fn tinyasr_model_url(pack: &str) -> String {
    format!("{TINYASR_MODEL_BASE_URL}/models/{pack}.tzf.gz")
}

pub fn tinyasr_vad_path() -> PathBuf {
    tinyasr_dir().join("silero_vad.onnx")
}

pub fn tinyasr_vad_url() -> String {
    format!("{TINYASR_MODEL_BASE_URL}/models/silero_vad.onnx.gz")
}

/// User-space directory with the NeMo-Speech.cpp runtime (`bin/`, `lib/`).
pub fn nemo_sdk_dir() -> PathBuf {
    match std::env::var_os("PALIQUE_NEMO_SDK") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => data_dir().join("nemo-speech"),
    }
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

/// Updates `[engine] backend` in the config file, preserving the rest of the
/// file (comments and formatting included). Creates the default template with
/// the chosen backend if the config does not exist yet.
pub fn save_engine_backend(backend: EngineBackend) -> Result<(), String> {
    let path = config_path();
    let exists = path.exists();
    let content = if exists {
        fs::read_to_string(&path)
            .map_err(|e| format!("could not read {}: {e}", path.display()))?
    } else {
        DEFAULT_CONFIG_TOML.to_string()
    };
    let updated = patch_engine_backend(&content, backend);
    if exists && updated == content {
        return Ok(());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(config_dir())
        .map_err(|e| format!("could not create {}: {e}", config_dir().display()))?;
    fs::write(&path, updated).map_err(|e| format!("could not write {}: {e}", path.display()))?;
    Ok(())
}

fn find_comment(s: &str) -> Option<usize> {
    let mut in_string = false;
    let mut escaped = false;
    for (i, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            '#' if !in_string => return Some(i),
            _ => {}
        }
    }
    None
}

fn table_header(trimmed: &str) -> Option<String> {
    if let Some(rest) = trimmed.strip_prefix("[[") {
        let end = rest.find("]]")?;
        return Some(format!("[[{}]]", rest[..end].trim()));
    }
    let rest = trimmed.strip_prefix('[')?;
    let end = rest.find(']')?;
    Some(rest[..end].trim().to_string())
}

fn line_key(trimmed: &str) -> Option<&str> {
    if trimmed.starts_with('#') {
        return None;
    }
    let eq = trimmed.find('=')?;
    Some(trimmed[..eq].trim_end())
}

fn patch_engine_backend(content: &str, backend: EngineBackend) -> String {
    let value = backend.as_str();
    let nl = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = String::with_capacity(content.len() + 32);
    let mut at_top_level = true;
    let mut in_engine = false;
    let mut replaced = false;
    let mut engine_insert_pos: Option<usize> = None;

    for line in content.split_inclusive('\n') {
        let (body, ending) = if let Some(b) = line.strip_suffix("\r\n") {
            (b, "\r\n")
        } else if let Some(b) = line.strip_suffix('\n') {
            (b, "\n")
        } else {
            (line, "")
        };
        let trimmed = body.trim_start();
        if trimmed.starts_with('[') {
            at_top_level = false;
            in_engine = table_header(trimmed).as_deref() == Some("engine");
            out.push_str(line);
            if in_engine {
                engine_insert_pos = Some(out.len());
            }
            continue;
        }

        if !replaced {
            let key = line_key(trimmed);
            let expected = if in_engine {
                Some("backend")
            } else if at_top_level {
                Some("engine.backend")
            } else {
                None
            };
            if let Some(expected) = expected
                && key == Some(expected)
            {
                let indent_len = body.len() - trimmed.len();
                let eq = body.find('=').expect("key line has '='");
                let after_eq = &body[eq + 1..];
                let comment = find_comment(after_eq).map(|i| &after_eq[i..]);
                out.push_str(&body[..indent_len]);
                out.push_str(expected);
                out.push_str(" = \"");
                out.push_str(value);
                out.push('"');
                if let Some(c) = comment {
                    out.push(' ');
                    out.push_str(c);
                }
                out.push_str(ending);
                replaced = true;
                continue;
            }
        }
        out.push_str(line);
    }

    if replaced {
        return out;
    }

    if let Some(pos) = engine_insert_pos {
        let at_line_start = pos > 0 && out.as_bytes()[pos - 1] == b'\n';
        let mut ins = String::new();
        if !at_line_start {
            ins.push_str(nl);
        }
        ins.push_str("backend = \"");
        ins.push_str(value);
        ins.push('"');
        ins.push_str(nl);
        out.insert_str(pos, &ins);
        return out;
    }

    if !out.is_empty() {
        if !out.ends_with('\n') {
            out.push_str(nl);
        }
        let double_nl = format!("{nl}{nl}");
        if !out.ends_with(&double_nl) {
            out.push_str(nl);
        }
    }
    out.push_str("[engine]");
    out.push_str(nl);
    out.push_str("backend = \"");
    out.push_str(value);
    out.push('"');
    out.push_str(nl);
    out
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
        assert_eq!(cfg.engine.backend, EngineBackend::Whisper);
        assert_eq!(cfg.engine.idle_unload_secs, 120);
        assert_eq!(cfg.engine.device, ModelDevice::Auto);
        assert_eq!(cfg.whisper.model, "large-v3-turbo-q5_0");
        assert_eq!(
            cfg.nemotron.model,
            "nemotron-3.5-asr-streaming-0.6b.q8_0.gguf"
        );
        assert_eq!(cfg.nemotron.chunk_ms, 320);
        assert_eq!(cfg.nemotron.endpoint_ms, 800);
        assert_eq!(cfg.tinyasr.beam, 4);
        assert_eq!(cfg.tinyasr.threads, 0);
        assert!(!cfg.tinyasr.low_cpu);
        assert!(cfg.tinyasr.hotwords.is_empty());
        assert_eq!(cfg.delivery.default_target, Target::Cursor);
        assert!(cfg.hud.enabled);
        assert_eq!(cfg.hud.width, 320);
        assert_eq!(cfg.hud.height, 64);
        assert_eq!(cfg.hud.position, HudPosition::BottomCenter);
        assert_eq!(cfg.hud.margin, 48);
        assert_eq!(cfg.hud.bars, 36);
        assert_eq!(cfg.hud.monitor, "");
        assert_eq!(cfg.hud.bar_color, "#E5484D");
        assert_eq!(cfg.hud.background_color, "#000000");
        assert!((cfg.hud.background_opacity - 0.7).abs() < 1e-6);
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
    fn parses_hud_positions_and_colors() {
        for pos in [
            "top-left",
            "top-center",
            "top-right",
            "center-left",
            "center",
            "center-right",
            "bottom-left",
            "bottom-center",
            "bottom-right",
        ] {
            assert_eq!(HudPosition::parse(pos).map(|p| p.as_str()), Some(pos));
        }
        assert_eq!(HudPosition::parse("up"), None);
        assert_eq!(parse_hex_color("#E5484D"), Some([0xE5, 0x48, 0x4D]));
        assert_eq!(parse_hex_color("#00ff00"), Some([0, 255, 0]));
        assert_eq!(parse_hex_color("E5484D"), None);
        assert_eq!(parse_hex_color("#E5484"), None);
        assert_eq!(parse_hex_color("#GGGGGG"), None);
        let bad: Result<Config, _> = toml::from_str("[hud]\nposition = \"up\"\n");
        assert!(bad.is_err());
    }

    #[test]
    fn validates_hud_ranges() {
        let mut cfg = Config::default();
        cfg.hud.width = 100;
        assert!(cfg.validate().is_err());
        let mut cfg = Config::default();
        cfg.hud.height = 600;
        assert!(cfg.validate().is_err());
        let mut cfg = Config::default();
        cfg.hud.margin = 1001;
        assert!(cfg.validate().is_err());
        let mut cfg = Config::default();
        cfg.hud.bars = 200;
        assert!(cfg.validate().is_err());
        let mut cfg = Config::default();
        cfg.hud.bar_color = "red".into();
        assert!(cfg.validate().is_err());
        let mut cfg = Config::default();
        cfg.hud.background_opacity = 1.5;
        assert!(cfg.validate().is_err());
        let mut cfg = Config::default();
        cfg.hud.width = 120;
        cfg.hud.height = 24;
        cfg.hud.margin = 0;
        cfg.hud.bars = 128;
        cfg.hud.background_opacity = 1.0;
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn language_auto_is_none() {
        let mut cfg = Config::default();
        assert_eq!(cfg.language_opt(), Some("es"));
        cfg.language = "auto".into();
        assert_eq!(cfg.language_opt(), None);
    }

    #[test]
    fn nemotron_language_maps_to_locale() {
        let mut cfg = Config::default();
        assert_eq!(cfg.nemotron_language_opt().as_deref(), Some("es-ES"));
        cfg.language = "en".into();
        assert_eq!(cfg.nemotron_language_opt().as_deref(), Some("en-US"));
        cfg.language = "es-MX".into();
        assert_eq!(cfg.nemotron_language_opt().as_deref(), Some("es-MX"));
        cfg.language = "auto".into();
        assert_eq!(cfg.nemotron_language_opt(), None);
    }

    #[test]
    fn tinyasr_maps_languages_to_packs() {
        assert_eq!(TINYASR_PACKS.len(), 38);
        assert_eq!(tinyasr_pack("es"), Some("en-es-it-pt"));
        assert_eq!(tinyasr_pack("en"), Some("en-es-it-pt"));
        assert_eq!(tinyasr_pack("EN"), Some("en-es-it-pt"));
        assert_eq!(tinyasr_pack("es-MX"), Some("en-es-it-pt"));
        assert_eq!(tinyasr_pack("pt_BR"), Some("en-es-it-pt"));
        assert_eq!(tinyasr_pack("ru"), Some("en-ru-uk"));
        assert_eq!(tinyasr_pack("uk"), Some("en-ru-uk"));
        assert_eq!(tinyasr_pack("de"), Some("fr-de"));
        assert_eq!(tinyasr_pack("fa"), Some("fa"));
        assert_eq!(tinyasr_pack("km"), Some("en-km"));
        assert_eq!(tinyasr_pack("bn"), Some("bn"));
        assert_eq!(tinyasr_pack("nb"), Some("nl-sv-no-da-is-af"));
        assert_eq!(tinyasr_pack("zh-Hant"), Some("zh"));
        assert_eq!(tinyasr_pack("yue"), Some("yue"));
        assert_eq!(tinyasr_pack("ca"), None);
        assert_eq!(tinyasr_pack("auto"), None);
        assert_eq!(tinyasr_pack(""), None);
        for (_, langs) in TINYASR_PACKS {
            assert!(!langs.is_empty());
            for lang in *langs {
                assert!(tinyasr_pack(lang).is_some(), "language {lang} has no pack");
            }
        }
    }

    #[test]
    fn validates_tinyasr_language() {
        for backend in [EngineBackend::Tinyasr, EngineBackend::TinyasrStream] {
            let mut cfg = Config::default();
            cfg.engine.backend = backend;
            assert!(cfg.validate().is_ok());
            assert_eq!(cfg.tinyasr_pack().as_deref(), Ok("en-es-it-pt"));
            cfg.language = "es-MX".into();
            assert!(cfg.validate().is_ok());

            cfg.language = "auto".into();
            let err = cfg.validate().unwrap_err();
            assert!(err.contains("does not auto-detect"), "{err}");
            cfg.language = "ca".into();
            let err = cfg.validate().unwrap_err();
            assert!(err.contains("no TinyASR model pack"), "{err}");

            cfg.engine.backend = EngineBackend::Whisper;
            cfg.language = "auto".into();
            assert!(cfg.validate().is_ok());
        }

        let parsed: Config =
            toml::from_str("[engine]\nbackend = \"tinyasr\"\n").expect("tinyasr backend");
        assert_eq!(parsed.engine.backend, EngineBackend::Tinyasr);
        assert_eq!(parsed.engine.backend.label(), "TinyASR");
        assert_eq!(parsed.engine.backend.as_str(), "tinyasr");
        assert!(parsed.engine.backend.is_tinyasr());

        let parsed: Config = toml::from_str("[engine]\nbackend = \"tinyasr-stream\"\n")
            .expect("tinyasr-stream backend");
        assert_eq!(parsed.engine.backend, EngineBackend::TinyasrStream);
        assert_eq!(parsed.engine.backend.label(), "TinyASR Streaming");
        assert_eq!(parsed.engine.backend.as_str(), "tinyasr-stream");
        assert!(parsed.engine.backend.is_tinyasr());
        assert!(!EngineBackend::Whisper.is_tinyasr());
        assert!(!EngineBackend::Nemotron.is_tinyasr());
    }

    #[test]
    fn validates_tinyasr_options() {
        let mut cfg = Config::default();
        assert!(cfg.validate().is_ok());
        for beam in 1..=8 {
            cfg.tinyasr.beam = beam;
            assert!(cfg.validate().is_ok());
        }
        cfg.tinyasr.beam = 0;
        assert!(cfg.validate().unwrap_err().contains("tinyasr.beam"));
        cfg.tinyasr.beam = 9;
        assert!(cfg.validate().unwrap_err().contains("tinyasr.beam"));
        cfg.tinyasr.beam = 4;

        for threads in [0usize, 1, 256] {
            cfg.tinyasr.threads = threads;
            assert!(cfg.validate().is_ok());
        }
        cfg.tinyasr.threads = 257;
        assert!(cfg.validate().unwrap_err().contains("tinyasr.threads"));
        cfg.tinyasr.threads = 0;

        cfg.tinyasr.hotwords = vec!["Palique".into(), "  Wayland  ".into()];
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.tinyasr_hotwords(), vec!["Palique", "Wayland"]);
        cfg.tinyasr.low_cpu = true;
        assert!(cfg.validate().is_ok());

        cfg.tinyasr.hotwords = vec!["Palique".into(), "   ".into()];
        let err = cfg.validate().unwrap_err();
        assert!(err.contains("tinyasr.hotwords"), "{err}");

        let parsed: Config = toml::from_str(
            "[tinyasr]\nbeam = 2\nthreads = 4\nlow_cpu = true\nhotwords = [\"Palique\"]\n",
        )
        .expect("tinyasr options");
        assert_eq!(parsed.tinyasr.beam, 2);
        assert_eq!(parsed.tinyasr.threads, 4);
        assert!(parsed.tinyasr.low_cpu);
        assert_eq!(parsed.tinyasr_hotwords(), vec!["Palique"]);
    }

    #[test]
    fn validates_engine_and_nemotron_settings() {
        let mut cfg = Config::default();
        cfg.engine.backend = EngineBackend::Nemotron;
        assert!(cfg.validate().is_ok());
        assert!(toml::from_str::<Config>("[engine]\nbackend = \"other\"\n").is_err());
        for chunk in [80, 160, 320, 560, 1120] {
            cfg.nemotron.chunk_ms = chunk;
            assert!(cfg.validate().is_ok());
        }
        cfg.nemotron.chunk_ms = 240;
        assert!(cfg.validate().is_err());
        cfg.nemotron.chunk_ms = 320;
        cfg.nemotron.endpoint_ms = 100;
        assert!(cfg.validate().is_err());
        cfg.nemotron.endpoint_ms = 800;
        cfg.nemotron.model = "../evil.gguf".into();
        assert!(cfg.validate().is_err());
        cfg.nemotron.model = "ok.gguf".into();
        cfg.engine.device = ModelDevice::Cpu;
        assert!(cfg.validate().is_ok());

        let parsed: Config =
            toml::from_str("[engine]\nbackend = \"whisper\"\nidle_unload_secs = 30\ndevice = \"cuda\"\n[whisper]\nmodel = \"small-q5_1\"\n")
                .expect("new layout");
        assert_eq!(parsed.engine.idle_unload_secs, 30);
        assert_eq!(parsed.engine.device, ModelDevice::Cuda);
        assert_eq!(parsed.whisper.model, "small-q5_1");
    }

    #[test]
    fn rejects_traversal_in_model_name() {
        let mut cfg = Config::default();
        cfg.whisper.model = "../secret".into();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn patches_engine_backend_preserving_the_rest() {
        let source = "# top comment\nlanguage = \"es\"\n\n[engine] # backend\n# keep this\nbackend = \"whisper\" # inline comment\n\n[nemotron]\nmodel = \"x.gguf\"\n";
        let patched = patch_engine_backend(source, EngineBackend::Nemotron);
        assert_eq!(
            patched,
            "# top comment\nlanguage = \"es\"\n\n[engine] # backend\n# keep this\nbackend = \"nemotron\" # inline comment\n\n[nemotron]\nmodel = \"x.gguf\"\n"
        );
        let cfg: Config = toml::from_str(&patched).expect("valid patched config");
        assert_eq!(cfg.engine.backend, EngineBackend::Nemotron);
    }

    #[test]
    fn patches_engine_backend_inserting_missing_key_or_section() {
        let without_key = "[engine]\n# no backend yet\n\n[nemotron]\nmodel = \"x.gguf\"\n";
        let patched = patch_engine_backend(without_key, EngineBackend::Nemotron);
        assert_eq!(
            patched,
            "[engine]\nbackend = \"nemotron\"\n# no backend yet\n\n[nemotron]\nmodel = \"x.gguf\"\n"
        );

        let without_section = "language = \"es\"\n\n[nemotron]\nmodel = \"x.gguf\"\n";
        let patched = patch_engine_backend(without_section, EngineBackend::Nemotron);
        assert!(patched.starts_with(without_section));
        assert!(patched.ends_with("\n[engine]\nbackend = \"nemotron\"\n"));
        let cfg: Config = toml::from_str(&patched).expect("valid patched config");
        assert_eq!(cfg.engine.backend, EngineBackend::Nemotron);
    }

    #[test]
    fn patched_default_template_has_selected_backend() {
        let patched = patch_engine_backend(DEFAULT_CONFIG_TOML, EngineBackend::Nemotron);
        let cfg: Config = toml::from_str(&patched).expect("valid patched template");
        assert_eq!(cfg.engine.backend, EngineBackend::Nemotron);
        assert!(patched.contains("# Transcription backend:"));
    }

    #[test]
    fn rendered_default_config_matches_template() {
        assert_eq!(render_config(&Config::default()), DEFAULT_CONFIG_TOML);
    }

    #[test]
    fn renders_escaped_strings_that_parse_back() {
        let mut cfg = Config::default();
        cfg.tinyasr.hotwords = vec!["a\"b\\c".into(), "line\nbreak".into()];
        cfg.hud.monitor = "out\"1".into();
        let rendered = render_config(&cfg);
        let parsed: Config = toml::from_str(&rendered).expect("parse rendered");
        assert_eq!(parsed.tinyasr.hotwords, cfg.tinyasr.hotwords);
        assert_eq!(parsed.hud.monitor, cfg.hud.monitor);
    }

    fn temp_config_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "palique-config-test-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir.join("config.toml")
    }

    fn cleanup_config(path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn migrates_legacy_config_and_rewrites_canonical_file() {
        let path = temp_config_path("migrate");
        let original = r##"# old Spanish config
language = "en"
trailing_space = true

[audio]
device = "mic"
max_duration_secs = 60
beep = true

[model]
name = "small-q5_1"
idle_unload_secs = 30
device = "cpu"

[delivery]
default_target = "clipboard"

[hud]
enabled = false
width = 400
height = 80
position = "top-left"
margin = 10
bars = 20
monitor = "DP-1"
bar_color = "#FFFFFF"
background_color = "#111111"
background_opacity = 0.5

[engine]
backend = "nemotron"

[streaming]
model = "custom.gguf"
chunk_ms = 560
endpoint_ms = 1200

[tinyasr]
beam = 8
threads = 3
low_cpu = true
hotwords = ["Palique", "Wayland"]
"##;
        fs::write(&path, original).expect("write original");
        let cfg = Config::load_from_path(&path).expect("migrates");
        assert_eq!(cfg.language, "en");
        assert!(cfg.trailing_space);
        assert_eq!(cfg.audio.device, "mic");
        assert_eq!(cfg.audio.max_duration_secs, 60);
        assert!(cfg.audio.beep);
        assert_eq!(cfg.engine.backend, EngineBackend::Nemotron);
        assert_eq!(cfg.engine.idle_unload_secs, 30);
        assert_eq!(cfg.engine.device, ModelDevice::Cpu);
        assert_eq!(cfg.whisper.model, "small-q5_1");
        assert_eq!(cfg.nemotron.model, "custom.gguf");
        assert_eq!(cfg.nemotron.chunk_ms, 560);
        assert_eq!(cfg.nemotron.endpoint_ms, 1200);
        assert_eq!(cfg.tinyasr.beam, 8);
        assert_eq!(cfg.tinyasr.threads, 3);
        assert!(cfg.tinyasr.low_cpu);
        assert_eq!(cfg.tinyasr.hotwords, vec!["Palique", "Wayland"]);
        assert_eq!(cfg.delivery.default_target, Target::Clipboard);
        assert!(!cfg.hud.enabled);
        assert_eq!(cfg.hud.width, 400);
        assert_eq!(cfg.hud.height, 80);
        assert_eq!(cfg.hud.position, HudPosition::TopLeft);
        assert_eq!(cfg.hud.margin, 10);
        assert_eq!(cfg.hud.bars, 20);
        assert_eq!(cfg.hud.monitor, "DP-1");
        assert_eq!(cfg.hud.bar_color, "#FFFFFF");
        assert_eq!(cfg.hud.background_color, "#111111");
        assert!((cfg.hud.background_opacity - 0.5).abs() < 1e-6);

        let backup = path.with_file_name("config.toml.bak");
        assert_eq!(fs::read_to_string(&backup).expect("backup"), original);
        let rewritten = fs::read_to_string(&path).expect("rewritten");
        assert_eq!(rewritten, render_config(&cfg));
        assert!(!rewritten.contains("[model]"));
        assert!(!rewritten.contains("[streaming]"));
        assert!(!rewritten.contains("old Spanish config"));

        let reloaded = Config::load_from_path(&path).expect("reload");
        assert_eq!(reloaded.whisper.model, "small-q5_1");
        assert_eq!(reloaded.engine.device, ModelDevice::Cpu);
        assert_eq!(reloaded.nemotron.chunk_ms, 560);
        assert_eq!(reloaded.hud.bar_color, "#FFFFFF");
        cleanup_config(&path);
    }

    #[test]
    fn migration_prefers_new_sections_over_legacy_values() {
        let path = temp_config_path("mixed");
        let original = r##"[engine]
backend = "whisper"
idle_unload_secs = 5
device = "cpu"

[whisper]
model = "new-model"

[model]
name = "old-model"
idle_unload_secs = 99
device = "cuda"

[streaming]
model = "old.gguf"
chunk_ms = 560
"##;
        fs::write(&path, original).expect("write original");
        let cfg = Config::load_from_path(&path).expect("migrates mixed");
        assert_eq!(cfg.whisper.model, "new-model");
        assert_eq!(cfg.engine.idle_unload_secs, 5);
        assert_eq!(cfg.engine.device, ModelDevice::Cpu);
        assert_eq!(cfg.nemotron.model, "old.gguf");
        assert_eq!(cfg.nemotron.chunk_ms, 560);
        cleanup_config(&path);
    }

    #[test]
    fn invalid_legacy_config_is_not_rewritten() {
        let path = temp_config_path("invalid");
        let original = "[streaming]\nchunk_ms = 240\n";
        fs::write(&path, original).expect("write original");
        let err = Config::load_from_path(&path).expect_err("must reject");
        assert!(err.contains("nemotron.chunk_ms"), "{err}");
        assert_eq!(fs::read_to_string(&path).expect("original intact"), original);
        assert!(!path.with_file_name("config.toml.bak").exists());
        cleanup_config(&path);
    }

    #[test]
    fn current_layout_is_not_rewritten() {
        let path = temp_config_path("current");
        let original = "# custom comments\n[engine]\nbackend = \"whisper\"\n";
        fs::write(&path, original).expect("write original");
        let cfg = Config::load_from_path(&path).expect("loads");
        assert_eq!(cfg.engine.backend, EngineBackend::Whisper);
        assert_eq!(fs::read_to_string(&path).expect("unchanged"), original);
        assert!(!path.with_file_name("config.toml.bak").exists());
        cleanup_config(&path);
    }
}
