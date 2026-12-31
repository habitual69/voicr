use crate::sync::LockExt;
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct Config {
    pub audio: AudioConfig,
    pub model: ModelConfig,
    pub transcription: TranscriptionConfig,
    pub history: HistoryConfig,
    pub output: OutputConfig,
    pub hotkey: HotkeyConfig,
    pub cloud: CloudConfig,
    pub web: WebConfig,
    pub tray: TrayConfig,
    pub float: FloatConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TrayConfig {
    /// Show the status icon in the system tray / menu bar.
    pub enabled: bool,
}

impl Default for TrayConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FloatConfig {
    /// Show the draggable always-on-top status badge on the desktop.
    pub enabled: bool,
    /// Last top-left position; `None` means "place bottom-right at startup".
    pub x: Option<i32>,
    pub y: Option<i32>,
}

impl Default for FloatConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            x: None,
            y: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WebConfig {
    /// Whether the config web UI starts alongside `voicr daemon` (default true)
    pub enabled: bool,
    /// Port for the local config web UI (127.0.0.1 only)
    pub port: u16,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            port: 7898,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum CloudProvider {
    #[default]
    Groq,
    OpenAI,
    #[serde(alias = "sarvam", alias = "sarvam_ai")]
    SarvamAI,
    Custom,
}

/// Treat `key = ""` the same as leaving the key out. The documented config
/// shows optional values as empty strings.
fn empty_as_none<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value.filter(|v| !v.trim().is_empty()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudConfig {
    /// Whether cloud mode is enabled. Read it through [`CloudConfig::active`],
    /// which also honours `--cloud`.
    pub enabled: bool,
    /// `--cloud` was passed to this process. Never written to disk, so a later
    /// save cannot turn a one-off flag into a permanent setting.
    #[serde(skip)]
    pub session_override: bool,
    /// Which cloud provider to use
    pub provider: CloudProvider,
    /// Groq API Key
    #[serde(deserialize_with = "empty_as_none")]
    pub groq_api_key: Option<String>,
    /// OpenAI API Key
    #[serde(deserialize_with = "empty_as_none")]
    pub openai_api_key: Option<String>,
    /// Sarvam AI API Key
    #[serde(deserialize_with = "empty_as_none")]
    pub sarvam_api_key: Option<String>,
    /// Custom API Key
    #[serde(deserialize_with = "empty_as_none")]
    pub custom_api_key: Option<String>,
    /// Custom API Base URL
    #[serde(deserialize_with = "empty_as_none")]
    pub custom_base_url: Option<String>,
    /// Model ID
    #[serde(alias = "groq_model")]
    pub model: String,
}

impl CloudConfig {
    /// Whether takes go to the cloud: the saved setting or this run's `--cloud`.
    pub fn active(&self) -> bool {
        self.enabled || self.session_override
    }
}

impl Default for CloudConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            session_override: false,
            provider: CloudProvider::Groq,
            groq_api_key: None,
            openai_api_key: None,
            sarvam_api_key: None,
            custom_api_key: None,
            custom_base_url: None,
            model: "whisper-large-v3-turbo".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyConfig {
    /// Key combo to trigger push-to-talk (e.g. "ctrl+space", "alt+shift+r")
    pub combo: String,
    /// Extra hold-to-talk combos. Each one switches the active model before
    /// recording, so one key can be bound per language.
    pub profiles: Vec<HotkeyProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct HotkeyProfile {
    /// Key combo, same syntax as `hotkey.combo`.
    pub combo: String,
    /// Model id to activate when this combo is pressed.
    pub model: String,
}

/// A deterministic whole-word replacement applied after transcription.
/// `from` is matched case-insensitively; `to` is inserted verbatim.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Replacement {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// Input device name (empty = system default)
    #[serde(deserialize_with = "empty_as_none")]
    pub device: Option<String>,
    /// Silero VAD threshold 0.0–1.0 (default 0.3)
    pub vad_threshold: f32,
    /// Whether to use VAD to filter silence (default true)
    pub vad_enabled: bool,
    /// Maximum recording duration in seconds (0 = unlimited)
    pub max_duration_secs: u64,
    /// Frames of silence after speech ends before stopping (1 frame = 30ms). Only used by auto-stop transcription.
    pub vad_hangover_frames: usize,
    /// Lead-in frames captured before speech onset. Only used by auto-stop transcription.
    pub vad_prefill_frames: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelConfig {
    /// ID of the active model
    pub selected: String,
    /// How long to keep the model in memory after last use
    pub unload_timeout: ModelUnloadTimeout,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelUnloadTimeout {
    Never,
    Immediately,
    #[serde(alias = "2min")]
    Min2,
    #[serde(alias = "5min")]
    Min5,
    #[serde(alias = "10min")]
    Min10,
    #[serde(alias = "15min")]
    Min15,
    #[serde(alias = "1h")]
    Hour1,
}

impl ModelUnloadTimeout {
    pub fn to_seconds(&self) -> Option<u64> {
        match self {
            ModelUnloadTimeout::Never => None,
            ModelUnloadTimeout::Immediately => Some(0),
            ModelUnloadTimeout::Min2 => Some(120),
            ModelUnloadTimeout::Min5 => Some(300),
            ModelUnloadTimeout::Min10 => Some(600),
            ModelUnloadTimeout::Min15 => Some(900),
            ModelUnloadTimeout::Hour1 => Some(3600),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TranscriptionConfig {
    /// Language code ("auto" for automatic detection)
    pub language: String,
    /// Translate output to English (Whisper models only)
    pub translate_to_english: bool,
    /// Custom words for fuzzy correction
    pub custom_words: Vec<String>,
    /// Filter filler words like "um", "uh"
    pub filter_filler_words: bool,
    /// Override filler word list (None = use language defaults)
    pub custom_filler_words: Option<Vec<String>>,
    /// Fuzzy match threshold for custom word correction (0.0–1.0, lower = stricter)
    pub word_correction_threshold: f64,
    /// Forces the filler-word list for a language. "auto" follows the spoken
    /// language. "en" also means "auto": older versions wrote it as the default,
    /// which deleted real words such as German "um" from other languages.
    pub app_language: String,
    /// Deterministic phrase replacements and snippet expansions, applied to
    /// every transcript (local and cloud) after custom-word correction.
    pub replacements: Vec<Replacement>,
    /// Detect the spoken language mid-take and switch to the matching
    /// per-language IndicConformer model when one is downloaded.
    pub auto_route: bool,
    /// Minimum language-detector confidence (0.0–1.0) before switching.
    pub lid_threshold: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryConfig {
    /// Whether to save transcriptions to the history database
    pub enabled: bool,
    /// Maximum number of entries to keep (0 = unlimited). Only used when
    /// `retention = "preserve_limit"`.
    pub limit: usize,
    /// How long to keep recordings
    pub retention: RecordingRetention,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RecordingRetention {
    /// Never delete recordings
    Never,
    /// Keep at most N entries
    PreserveLimit,
    #[serde(alias = "3days")]
    Days3,
    #[serde(alias = "2weeks")]
    Weeks2,
    #[serde(alias = "3months")]
    Months3,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputConfig {
    /// Where to write transcription output
    pub method: OutputMethod,
    /// File path when method = "file"
    #[serde(deserialize_with = "empty_as_none")]
    pub file_path: Option<String>,
    /// Append a newline after each transcription
    pub append_newline: bool,
    /// Append a trailing space after each transcription
    pub append_trailing_space: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OutputMethod {
    /// Print to stdout
    Stdout,
    /// Copy to system clipboard
    Clipboard,
    /// Append to a file
    File,
}

// ── Defaults ──────────────────────────────────────────────────────────────────

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            combo: "ctrl+space".to_string(),
            profiles: Vec::new(),
        }
    }
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            device: None,
            vad_threshold: 0.3,
            vad_enabled: true,
            max_duration_secs: 0,
            vad_hangover_frames: 8,
            vad_prefill_frames: 5,
        }
    }
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            selected: String::new(),
            unload_timeout: ModelUnloadTimeout::Never,
        }
    }
}

impl Default for TranscriptionConfig {
    fn default() -> Self {
        Self {
            language: "auto".to_string(),
            translate_to_english: false,
            custom_words: Vec::new(),
            filter_filler_words: true,
            custom_filler_words: None,
            word_correction_threshold: 0.3,
            app_language: "auto".to_string(),
            replacements: Vec::new(),
            auto_route: false,
            lid_threshold: 0.6,
        }
    }
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            limit: 100,
            retention: RecordingRetention::Months3,
        }
    }
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            method: OutputMethod::Stdout,
            file_path: None,
            append_newline: true,
            append_trailing_space: false,
        }
    }
}

// ── Load / Save ───────────────────────────────────────────────────────────────

pub fn load_config() -> Result<Config> {
    let path = crate::paths::config_file()?;
    if !path.exists() {
        return Ok(Config::default());
    }
    let contents = std::fs::read_to_string(&path)?;
    toml::from_str(&contents).map_err(|e| {
        anyhow::anyhow!(
            "Config file {} is not valid: {}\nFix the value above, or delete the file to start from defaults.",
            path.display(),
            e
        )
    })
}

/// Change the saved config and the shared in-memory copy together.
///
/// The change is applied to what is on disk now, not to this process's copy, so
/// a running daemon does not undo a `voicr config set` made in another terminal
/// (and the other way round). `change` may reject the update by returning an
/// error, in which case nothing is written.
pub fn update_config<F>(shared: &std::sync::Mutex<Config>, change: F) -> Result<Config>
where
    F: FnOnce(&mut Config) -> Result<()>,
{
    let mut current = shared.locked();
    let _file_lock = lock_config_file();

    // If the file does not parse, someone is halfway through a manual edit:
    // report it rather than overwrite their work with our copy.
    let mut next = load_config()?;
    next.cloud.session_override = current.cloud.session_override;
    change(&mut next)?;
    save_config(&next)?;
    *current = next.clone();
    Ok(next)
}

/// Serialize read-modify-write cycles between processes. Best effort: on a
/// filesystem without locks the update still happens.
fn lock_config_file() -> Option<std::fs::File> {
    let path = crate::paths::config_file().ok()?.with_extension("lock");
    std::fs::create_dir_all(path.parent()?).ok()?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .ok()?;
    file.lock().ok()?;
    Some(file)
}

impl Config {
    /// Reject values that parse but cannot work. Used for edits made by a
    /// person (Web UI, `config set`), who can see and act on the message.
    pub fn validate(&self) -> Result<()> {
        let unit = 0.0..=1.0;
        if !unit.contains(&(self.audio.vad_threshold as f64)) {
            anyhow::bail!("audio.vad_threshold must be between 0.0 and 1.0");
        }
        if !unit.contains(&self.transcription.word_correction_threshold) {
            anyhow::bail!("transcription.word_correction_threshold must be between 0.0 and 1.0");
        }
        if !unit.contains(&(self.transcription.lid_threshold as f64)) {
            anyhow::bail!("transcription.lid_threshold must be between 0.0 and 1.0");
        }
        if self.web.port == 0 {
            anyhow::bail!("web.port must be between 1 and 65535");
        }
        crate::hotkey::parse_combo(&self.hotkey.combo)
            .map_err(|e| anyhow::anyhow!("hotkey.combo: {}", e))?;
        for profile in &self.hotkey.profiles {
            if !profile.combo.trim().is_empty() {
                crate::hotkey::parse_combo(&profile.combo)
                    .map_err(|e| anyhow::anyhow!("hotkey profile: {}", e))?;
            }
        }
        Ok(())
    }

    /// Apply a partial JSON update (the shape of RFC 7396 merge patch): objects
    /// merge, everything else replaces. Fields left out keep their value, so a
    /// client can never reset a setting it did not mention. `null` clears an
    /// optional value.
    pub fn merge_json(&mut self, patch: &serde_json::Value) -> Result<()> {
        fn merge(target: &mut serde_json::Value, patch: &serde_json::Value) {
            match (target, patch) {
                (serde_json::Value::Object(target), serde_json::Value::Object(patch)) => {
                    for (key, value) in patch {
                        merge(
                            target.entry(key.clone()).or_insert(serde_json::Value::Null),
                            value,
                        );
                    }
                }
                (target, patch) => *target = patch.clone(),
            }
        }

        if !patch.is_object() {
            anyhow::bail!("expected a JSON object");
        }
        let session_override = self.cloud.session_override;
        let mut value = serde_json::to_value(&*self)?;
        merge(&mut value, patch);
        *self = serde_json::from_value(value)?;
        self.cloud.session_override = session_override;
        Ok(())
    }
}

fn save_config(config: &Config) -> Result<()> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};

    // Unique temp name per call so the daemon thread and the web UI thread can
    // save concurrently without interleaving into the same file.
    static SAVE_COUNTER: AtomicU64 = AtomicU64::new(0);

    let path = crate::paths::config_file()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let contents = toml::to_string_pretty(config)?;

    // Write to a sibling temp file, fsync, set owner-only permissions, then
    // rename over the real config. A crash mid-write can no longer truncate the
    // config, and the API keys it contains are not world-readable.
    let nonce = SAVE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = path.with_extension(format!("toml.{}.{}.tmp", std::process::id(), nonce));
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(contents.as_bytes())?;
        file.sync_all()?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600))?;
    }

    std::fs::rename(&tmp_path, &path)?;
    Ok(())
}

/// Set a dot-separated key in the config. Supported keys:
///   model.selected, audio.device, audio.vad_threshold, audio.vad_enabled,
///   transcription.language, transcription.translate_to_english,
///   transcription.filter_filler_words, transcription.word_correction_threshold,
///   transcription.app_language, transcription.custom_words (comma-separated),
///   history.enabled, history.limit,
///   output.method, output.append_newline, output.append_trailing_space
pub fn set_config_key(config: &mut Config, key: &str, value: &str) -> Result<()> {
    match key {
        "model.selected" => config.model.selected = value.to_string(),
        "model.unload_timeout" => {
            config.model.unload_timeout = match value {
                "never" => ModelUnloadTimeout::Never,
                "immediately" => ModelUnloadTimeout::Immediately,
                "2min" | "min2" => ModelUnloadTimeout::Min2,
                "5min" | "min5" => ModelUnloadTimeout::Min5,
                "10min" | "min10" => ModelUnloadTimeout::Min10,
                "15min" | "min15" => ModelUnloadTimeout::Min15,
                "1h" | "hour1" => ModelUnloadTimeout::Hour1,
                _ => anyhow::bail!(
                    "Unknown unload timeout: {}. Use never/immediately/2min/5min/10min/15min/1h",
                    value
                ),
            }
        }
        "audio.device" => {
            config.audio.device = (!value.is_empty()).then(|| value.to_string());
        }
        "audio.vad_threshold" => {
            config.audio.vad_threshold = value.parse::<f32>().map_err(|_| {
                anyhow::anyhow!("vad_threshold must be a float between 0.0 and 1.0")
            })?;
        }
        "audio.vad_enabled" => {
            config.audio.vad_enabled = value
                .parse::<bool>()
                .map_err(|_| anyhow::anyhow!("vad_enabled must be true or false"))?;
        }
        "audio.max_duration_secs" => {
            config.audio.max_duration_secs = value
                .parse::<u64>()
                .map_err(|_| anyhow::anyhow!("max_duration_secs must be an integer"))?;
        }
        "audio.vad_hangover_frames" => {
            config.audio.vad_hangover_frames = value
                .parse::<usize>()
                .map_err(|_| anyhow::anyhow!("vad_hangover_frames must be a positive integer"))?;
        }
        "audio.vad_prefill_frames" => {
            config.audio.vad_prefill_frames = value
                .parse::<usize>()
                .map_err(|_| anyhow::anyhow!("vad_prefill_frames must be a positive integer"))?;
        }
        "transcription.language" => config.transcription.language = value.to_string(),
        "transcription.translate_to_english" => {
            config.transcription.translate_to_english = value
                .parse::<bool>()
                .map_err(|_| anyhow::anyhow!("translate_to_english must be true or false"))?;
        }
        "transcription.filter_filler_words" => {
            config.transcription.filter_filler_words = value
                .parse::<bool>()
                .map_err(|_| anyhow::anyhow!("filter_filler_words must be true or false"))?;
        }
        "transcription.word_correction_threshold" => {
            config.transcription.word_correction_threshold = value
                .parse::<f64>()
                .map_err(|_| anyhow::anyhow!("word_correction_threshold must be a float"))?;
        }
        "transcription.app_language" => config.transcription.app_language = value.to_string(),
        "transcription.custom_words" => {
            config.transcription.custom_words = value
                .split(',')
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .map(str::to_string)
                .collect();
        }
        "transcription.auto_route" => {
            config.transcription.auto_route = value
                .parse::<bool>()
                .map_err(|_| anyhow::anyhow!("auto_route must be true or false"))?;
        }
        "transcription.lid_threshold" => {
            config.transcription.lid_threshold = value
                .parse::<f32>()
                .map_err(|_| anyhow::anyhow!("lid_threshold must be a float"))?;
        }
        "history.enabled" => {
            config.history.enabled = value
                .parse::<bool>()
                .map_err(|_| anyhow::anyhow!("history.enabled must be true or false"))?;
        }
        "history.limit" => {
            config.history.limit = value
                .parse::<usize>()
                .map_err(|_| anyhow::anyhow!("history.limit must be an integer"))?;
        }
        "history.retention" => {
            config.history.retention = match value {
                "never" => RecordingRetention::Never,
                "preserve_limit" => RecordingRetention::PreserveLimit,
                "3days" | "days3" => RecordingRetention::Days3,
                "2weeks" | "weeks2" => RecordingRetention::Weeks2,
                "3months" | "months3" => RecordingRetention::Months3,
                _ => anyhow::bail!(
                    "Unknown retention: {}. Use never/preserve_limit/3days/2weeks/3months",
                    value
                ),
            }
        }
        "output.method" => {
            config.output.method = match value {
                "stdout" => OutputMethod::Stdout,
                "clipboard" => OutputMethod::Clipboard,
                "file" => OutputMethod::File,
                _ => anyhow::bail!(
                    "Unknown output method: {}. Use stdout/clipboard/file",
                    value
                ),
            }
        }
        "output.file_path" => {
            config.output.file_path = (!value.is_empty()).then(|| value.to_string());
        }
        "output.append_newline" => {
            config.output.append_newline = value
                .parse::<bool>()
                .map_err(|_| anyhow::anyhow!("append_newline must be true or false"))?;
        }
        "output.append_trailing_space" => {
            config.output.append_trailing_space = value
                .parse::<bool>()
                .map_err(|_| anyhow::anyhow!("append_trailing_space must be true or false"))?;
        }
        "hotkey.combo" => config.hotkey.combo = value.to_string(),
        "cloud.enabled" => {
            config.cloud.enabled = value
                .parse::<bool>()
                .map_err(|_| anyhow::anyhow!("cloud.enabled must be true or false"))?;
        }
        "cloud.groq_api_key" => {
            config.cloud.groq_api_key = (!value.is_empty()).then(|| value.to_string());
        }
        "cloud.openai_api_key" => {
            config.cloud.openai_api_key = (!value.is_empty()).then(|| value.to_string());
        }
        "cloud.sarvam_api_key" => {
            config.cloud.sarvam_api_key = (!value.is_empty()).then(|| value.to_string());
        }
        "cloud.custom_api_key" => {
            config.cloud.custom_api_key = (!value.is_empty()).then(|| value.to_string());
        }
        "cloud.custom_base_url" => {
            config.cloud.custom_base_url = (!value.is_empty()).then(|| value.to_string());
        }
        "cloud.model" | "cloud.groq_model" => {
            config.cloud.model = value.to_string();
        }
        "cloud.provider" => {
            config.cloud.provider = match value.to_lowercase().as_str() {
                "groq" => CloudProvider::Groq,
                "openai" => CloudProvider::OpenAI,
                "sarvam" | "sarvamai" | "sarvam_ai" => CloudProvider::SarvamAI,
                "custom" => CloudProvider::Custom,
                _ => anyhow::bail!("Invalid provider. Use groq, openai, sarvam, or custom"),
            };
        }
        "web.enabled" => {
            config.web.enabled = value
                .parse::<bool>()
                .map_err(|_| anyhow::anyhow!("web.enabled must be true or false"))?;
        }
        "web.port" => {
            config.web.port = value
                .parse::<u16>()
                .map_err(|_| anyhow::anyhow!("web.port must be a valid port number"))?;
        }
        "tray.enabled" => {
            config.tray.enabled = value
                .parse::<bool>()
                .map_err(|_| anyhow::anyhow!("tray.enabled must be true or false"))?;
        }
        "float.enabled" => {
            config.float.enabled = value
                .parse::<bool>()
                .map_err(|_| anyhow::anyhow!("float.enabled must be true or false"))?;
        }
        "float.x" => {
            config.float.x = Some(
                value
                    .parse::<i32>()
                    .map_err(|_| anyhow::anyhow!("float.x must be an integer"))?,
            );
        }
        "float.y" => {
            config.float.y = Some(
                value
                    .parse::<i32>()
                    .map_err(|_| anyhow::anyhow!("float.y must be an integer"))?,
            );
        }
        _ => anyhow::bail!("Unknown config key: {}", key),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacements_and_profiles_round_trip() {
        let mut cfg = Config::default();
        cfg.transcription.replacements.push(Replacement {
            from: "github".to_string(),
            to: "GitHub".to_string(),
        });
        cfg.hotkey.profiles.push(HotkeyProfile {
            combo: "ctrl+alt+h".to_string(),
            model: "indicconformer-120m-hi".to_string(),
        });

        let toml = toml::to_string(&cfg).unwrap();
        let back: Config = toml::from_str(&toml).unwrap();
        assert_eq!(
            back.transcription.replacements,
            cfg.transcription.replacements
        );
        assert_eq!(back.hotkey.profiles, cfg.hotkey.profiles);
    }

    #[test]
    fn old_config_without_new_fields_uses_defaults() {
        let cfg: Config = toml::from_str("").unwrap();
        assert!(cfg.transcription.replacements.is_empty());
        assert!(cfg.hotkey.profiles.is_empty());
    }

    #[test]
    fn readme_config_parses() {
        let readme = include_str!("../README.md").replace("\r\n", "\n");
        let block = readme
            .split("Full config with defaults:\n```toml\n")
            .nth(1)
            .and_then(|rest| rest.split("\n```").next())
            .expect("README documents the full config");
        let cfg: Config = toml::from_str(block).expect("documented config must load");
        cfg.validate().expect("documented config must be valid");
        // Empty strings in the example mean "not set".
        assert_eq!(cfg.audio.device, None);
        assert_eq!(cfg.output.file_path, None);
        assert_eq!(cfg.cloud.groq_api_key, None);
    }

    #[test]
    fn documented_value_spellings_parse() {
        for (value, expected) in [
            ("2min", ModelUnloadTimeout::Min2),
            ("5min", ModelUnloadTimeout::Min5),
            ("10min", ModelUnloadTimeout::Min10),
            ("15min", ModelUnloadTimeout::Min15),
            ("1h", ModelUnloadTimeout::Hour1),
            ("min5", ModelUnloadTimeout::Min5),
        ] {
            let cfg: Config =
                toml::from_str(&format!("[model]\nunload_timeout = \"{value}\"")).unwrap();
            assert_eq!(cfg.model.unload_timeout, expected);
        }
        for (value, expected) in [
            ("3days", RecordingRetention::Days3),
            ("2weeks", RecordingRetention::Weeks2),
            ("3months", RecordingRetention::Months3),
        ] {
            let cfg: Config =
                toml::from_str(&format!("[history]\nretention = \"{value}\"")).unwrap();
            assert_eq!(cfg.history.retention, expected);
        }
        let cfg: Config = toml::from_str("[cloud]\nprovider = \"sarvam\"").unwrap();
        assert_eq!(cfg.cloud.provider, CloudProvider::SarvamAI);
    }

    #[test]
    fn cloud_flag_is_never_written_to_disk() {
        let mut cfg = Config::default();
        cfg.cloud.session_override = true;
        assert!(cfg.cloud.active());

        let saved = toml::to_string_pretty(&cfg).unwrap();
        assert!(!saved.contains("session_override"));
        let reloaded: Config = toml::from_str(&saved).unwrap();
        assert!(!reloaded.cloud.active());
    }

    #[test]
    fn partial_json_update_keeps_other_fields() {
        let mut cfg = Config::default();
        cfg.cloud.groq_api_key = Some("secret".to_string());
        cfg.cloud.session_override = true;
        cfg.audio.device = Some("Mic".to_string());
        cfg.model.selected = "small".to_string();

        cfg.merge_json(&serde_json::json!({
            "audio": { "device": null },
            "web": { "port": 9000 }
        }))
        .unwrap();

        assert_eq!(cfg.web.port, 9000);
        assert_eq!(cfg.audio.device, None);
        assert_eq!(cfg.cloud.groq_api_key.as_deref(), Some("secret"));
        assert_eq!(cfg.model.selected, "small");
        assert!(cfg.cloud.active(), "--cloud must survive a settings save");
        assert!(cfg.merge_json(&serde_json::json!([1])).is_err());
    }

    #[test]
    fn validate_rejects_unusable_values() {
        assert!(Config::default().validate().is_ok());

        let mut cfg = Config::default();
        cfg.audio.vad_threshold = f32::NAN;
        assert!(cfg.validate().is_err());

        let mut cfg = Config::default();
        cfg.hotkey.combo = "ctrl+".to_string();
        assert!(cfg.validate().is_err());

        let mut cfg = Config::default();
        cfg.web.port = 0;
        assert!(cfg.validate().is_err());
    }
}
