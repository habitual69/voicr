use super::model_files::{self, RemoteFile};
use crate::config::Config;
use crate::sync::LockExt;
use anyhow::{Context, Result};
use futures_util::StreamExt;
use log::{debug, info, warn};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum EngineType {
    Whisper,
    Parakeet,
    Moonshine,
    MoonshineStreaming,
    SenseVoice,
    GigaAM,
    IndicConformer,
    TinyAsr,
    /// Utility model: VoxLingua107 language detector, not usable as a transcriber.
    LanguageId,
}

/// The error of a download that was stopped with `cancel_download`.
pub const CANCELLED: &str = "Download cancelled";

/// Hidden utility model used by auto language routing.
pub const LID_MODEL_ID: &str = "voxlingua107-lid";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub filename: String,
    pub url: Option<String>,
    pub size_mb: u64,
    pub is_downloaded: bool,
    pub is_downloading: bool,
    pub is_directory: bool,
    pub engine_type: EngineType,
    pub accuracy_score: f32,
    pub speed_score: f32,
    pub supports_translation: bool,
    pub is_recommended: bool,
    pub supported_languages: Vec<String>,
    pub is_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub model_id: String,
    pub downloaded: u64,
    pub total: u64,
    pub percentage: f64,
}

pub struct ModelManager {
    models_dir: PathBuf,
    available_models: Mutex<HashMap<String, ModelInfo>>,
    /// One entry per download running in this process.
    cancel_flags: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Optional callback invoked with download progress updates
    progress_cb: Option<Arc<dyn Fn(DownloadProgress) + Send + Sync>>,
    /// Config reference for selected model updates
    config: Arc<Mutex<Config>>,
}

impl ModelManager {
    pub fn new(
        models_dir: PathBuf,
        config: Arc<Mutex<Config>>,
        progress_cb: Option<Arc<dyn Fn(DownloadProgress) + Send + Sync>>,
    ) -> Result<Self> {
        if !models_dir.exists() {
            fs::create_dir_all(&models_dir)?;
        }

        let mut available_models = HashMap::new();

        let whisper_languages: Vec<String> = vec![
            "en", "zh", "zh-Hans", "zh-Hant", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl",
            "ca", "nl", "ar", "sv", "it", "id", "hi", "fi", "vi", "he", "uk", "el", "ms", "cs",
            "ro", "da", "hu", "ta", "no", "th", "ur", "hr", "bg", "lt", "la", "mi", "ml", "cy",
            "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn", "et", "mk", "br", "eu", "is",
            "hy", "ne", "mn", "bs", "kk", "sq", "sw", "gl", "mr", "pa", "si", "km", "sn", "yo",
            "so", "af", "oc", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo", "ht",
            "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln",
            "ha", "ba", "jw", "su", "yue",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        available_models.insert(
            "tiny".to_string(),
            ModelInfo {
                id: "tiny".to_string(),
                name: "Whisper Tiny".to_string(),
                description:
                    "Multilingual, fastest CPU. Low accuracy for Indian languages; use Small."
                        .to_string(),
                filename: "ggml-tiny.bin".to_string(),
                url: Some(format!("{}/ggml-tiny.bin", model_files::WHISPER_CPP_URL)),
                size_mb: 75,
                is_downloaded: false,
                is_downloading: false,
                is_directory: false,
                engine_type: EngineType::Whisper,
                accuracy_score: 0.55,
                speed_score: 0.90,
                supports_translation: true,
                is_recommended: false,
                supported_languages: whisper_languages.clone(),
                is_custom: false,
            },
        );

        available_models.insert(
            "base".to_string(),
            ModelInfo {
                id: "base".to_string(),
                name: "Whisper Base".to_string(),
                description:
                    "Multilingual, low RAM. Hindi may use Urdu script; use Small for Indian languages."
                        .to_string(),
                filename: "ggml-base.bin".to_string(),
                url: Some(format!("{}/ggml-base.bin", model_files::WHISPER_CPP_URL)),
                size_mb: 142,
                is_downloaded: false,
                is_downloading: false,
                is_directory: false,
                engine_type: EngineType::Whisper,
                accuracy_score: 0.65,
                speed_score: 0.80,
                supports_translation: true,
                is_recommended: false,
                supported_languages: whisper_languages.clone(),
                is_custom: false,
            },
        );

        available_models.insert(
            "small".to_string(),
            ModelInfo {
                id: "small".to_string(),
                name: "Whisper Small".to_string(),
                description: "Multilingual. Recommended CPU model for Hindi and Indian languages."
                    .to_string(),
                filename: "ggml-small.bin".to_string(),
                url: Some("https://blob.handy.computer/ggml-small.bin".to_string()),
                size_mb: 487,
                is_downloaded: false,
                is_downloading: false,
                is_directory: false,
                engine_type: EngineType::Whisper,
                accuracy_score: 0.60,
                speed_score: 0.85,
                supports_translation: true,
                is_recommended: false,
                supported_languages: whisper_languages.clone(),
                is_custom: false,
            },
        );

        available_models.insert(
            "medium".to_string(),
            ModelInfo {
                id: "medium".to_string(),
                name: "Whisper Medium".to_string(),
                description: "Good accuracy, medium speed.".to_string(),
                filename: "whisper-medium-q4_1.bin".to_string(),
                url: Some("https://blob.handy.computer/whisper-medium-q4_1.bin".to_string()),
                size_mb: 492,
                is_downloaded: false,
                is_downloading: false,
                is_directory: false,
                engine_type: EngineType::Whisper,
                accuracy_score: 0.75,
                speed_score: 0.60,
                supports_translation: true,
                is_recommended: false,
                supported_languages: whisper_languages.clone(),
                is_custom: false,
            },
        );

        available_models.insert(
            "turbo".to_string(),
            ModelInfo {
                id: "turbo".to_string(),
                name: "Whisper Turbo".to_string(),
                description: "Balanced accuracy and speed.".to_string(),
                filename: "ggml-large-v3-turbo.bin".to_string(),
                url: Some("https://blob.handy.computer/ggml-large-v3-turbo.bin".to_string()),
                size_mb: 1600,
                is_downloaded: false,
                is_downloading: false,
                is_directory: false,
                engine_type: EngineType::Whisper,
                accuracy_score: 0.80,
                speed_score: 0.40,
                supports_translation: false,
                is_recommended: false,
                supported_languages: whisper_languages.clone(),
                is_custom: false,
            },
        );

        available_models.insert(
            "large".to_string(),
            ModelInfo {
                id: "large".to_string(),
                name: "Whisper Large".to_string(),
                description: "High accuracy, slower.".to_string(),
                filename: "ggml-large-v3-q5_0.bin".to_string(),
                url: Some("https://blob.handy.computer/ggml-large-v3-q5_0.bin".to_string()),
                size_mb: 1100,
                is_downloaded: false,
                is_downloading: false,
                is_directory: false,
                engine_type: EngineType::Whisper,
                accuracy_score: 0.85,
                speed_score: 0.30,
                supports_translation: true,
                is_recommended: false,
                supported_languages: whisper_languages.clone(),
                is_custom: false,
            },
        );

        available_models.insert(
            "breeze-asr".to_string(),
            ModelInfo {
                id: "breeze-asr".to_string(),
                name: "Breeze ASR".to_string(),
                description: "Optimized for Taiwanese Mandarin. Code-switching support."
                    .to_string(),
                filename: "breeze-asr-q5_k.bin".to_string(),
                url: Some("https://blob.handy.computer/breeze-asr-q5_k.bin".to_string()),
                size_mb: 1080,
                is_downloaded: false,
                is_downloading: false,
                is_directory: false,
                engine_type: EngineType::Whisper,
                accuracy_score: 0.85,
                speed_score: 0.35,
                supports_translation: false,
                is_recommended: false,
                supported_languages: whisper_languages,
                is_custom: false,
            },
        );

        available_models.insert(
            "parakeet-tdt-0.6b-v2".to_string(),
            ModelInfo {
                id: "parakeet-tdt-0.6b-v2".to_string(),
                name: "Parakeet V2".to_string(),
                description: "English only. The best model for English speakers.".to_string(),
                filename: "parakeet-tdt-0.6b-v2-int8".to_string(),
                url: Some("https://blob.handy.computer/parakeet-v2-int8.tar.gz".to_string()),
                size_mb: 473,
                is_downloaded: false,
                is_downloading: false,
                is_directory: true,
                engine_type: EngineType::Parakeet,
                accuracy_score: 0.85,
                speed_score: 0.85,
                supports_translation: false,
                is_recommended: false,
                supported_languages: vec!["en".to_string()],
                is_custom: false,
            },
        );

        let parakeet_v3_languages: Vec<String> = vec![
            "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv",
            "lt", "mt", "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        available_models.insert(
            "parakeet-tdt-0.6b-v3".to_string(),
            ModelInfo {
                id: "parakeet-tdt-0.6b-v3".to_string(),
                name: "Parakeet V3".to_string(),
                description: "Fast and accurate. Supports 25 European languages.".to_string(),
                filename: "parakeet-tdt-0.6b-v3-int8".to_string(),
                url: Some("https://blob.handy.computer/parakeet-v3-int8.tar.gz".to_string()),
                size_mb: 478,
                is_downloaded: false,
                is_downloading: false,
                is_directory: true,
                engine_type: EngineType::Parakeet,
                accuracy_score: 0.80,
                speed_score: 0.85,
                supports_translation: false,
                is_recommended: true,
                supported_languages: parakeet_v3_languages,
                is_custom: false,
            },
        );

        available_models.insert(
            "moonshine-base".to_string(),
            ModelInfo {
                id: "moonshine-base".to_string(),
                name: "Moonshine Base".to_string(),
                description: "Very fast, English only. Handles accents well.".to_string(),
                filename: "moonshine-base".to_string(),
                url: Some("https://blob.handy.computer/moonshine-base.tar.gz".to_string()),
                size_mb: 58,
                is_downloaded: false,
                is_downloading: false,
                is_directory: true,
                engine_type: EngineType::Moonshine,
                accuracy_score: 0.70,
                speed_score: 0.90,
                supports_translation: false,
                is_recommended: false,
                supported_languages: vec!["en".to_string()],
                is_custom: false,
            },
        );

        // Moonshine V2 Tiny multilingual models. All are CPU-only ONNX models
        // (roughly 106–144 MB on disk), so they run comfortably on a machine
        // with 8 GB of RAM and no GPU.
        insert_moonshine_tiny(
            &mut available_models,
            "moonshine-tiny",
            "Moonshine Tiny (EN)",
            "English. CPU-only, ultra-low RAM.",
            "tiny",
            106,
            "en",
        );
        insert_moonshine_tiny(
            &mut available_models,
            "moonshine-tiny-ar",
            "Moonshine Tiny (AR)",
            "Arabic. CPU-only, ultra-low RAM.",
            "tiny-ar",
            144,
            "ar",
        );
        insert_moonshine_tiny(
            &mut available_models,
            "moonshine-tiny-zh",
            "Moonshine Tiny (ZH)",
            "Chinese. CPU-only, ultra-low RAM.",
            "tiny-zh",
            144,
            "zh",
        );
        insert_moonshine_tiny(
            &mut available_models,
            "moonshine-tiny-ja",
            "Moonshine Tiny (JA)",
            "Japanese. CPU-only, ultra-low RAM.",
            "tiny-ja",
            144,
            "ja",
        );
        insert_moonshine_tiny(
            &mut available_models,
            "moonshine-tiny-ko",
            "Moonshine Tiny (KO)",
            "Korean. CPU-only, ultra-low RAM.",
            "tiny-ko",
            144,
            "ko",
        );
        insert_moonshine_tiny(
            &mut available_models,
            "moonshine-tiny-uk",
            "Moonshine Tiny (UK)",
            "Ukrainian. CPU-only, ultra-low RAM.",
            "tiny-uk",
            144,
            "uk",
        );
        insert_moonshine_tiny(
            &mut available_models,
            "moonshine-tiny-vi",
            "Moonshine Tiny (VI)",
            "Vietnamese. CPU-only, ultra-low RAM.",
            "tiny-vi",
            144,
            "vi",
        );

        available_models.insert(
            "moonshine-tiny-streaming-en".to_string(),
            ModelInfo {
                id: "moonshine-tiny-streaming-en".to_string(),
                name: "Moonshine V2 Tiny".to_string(),
                description: "Ultra-fast, English only.".to_string(),
                filename: "moonshine-tiny-streaming-en".to_string(),
                url: Some(
                    "https://blob.handy.computer/moonshine-tiny-streaming-en.tar.gz".to_string(),
                ),
                size_mb: 31,
                is_downloaded: false,
                is_downloading: false,
                is_directory: true,
                engine_type: EngineType::MoonshineStreaming,
                accuracy_score: 0.55,
                speed_score: 0.95,
                supports_translation: false,
                is_recommended: false,
                supported_languages: vec!["en".to_string()],
                is_custom: false,
            },
        );

        available_models.insert(
            "moonshine-small-streaming-en".to_string(),
            ModelInfo {
                id: "moonshine-small-streaming-en".to_string(),
                name: "Moonshine V2 Small".to_string(),
                description: "Fast, English only. Good balance of speed and accuracy.".to_string(),
                filename: "moonshine-small-streaming-en".to_string(),
                url: Some(
                    "https://blob.handy.computer/moonshine-small-streaming-en.tar.gz".to_string(),
                ),
                size_mb: 100,
                is_downloaded: false,
                is_downloading: false,
                is_directory: true,
                engine_type: EngineType::MoonshineStreaming,
                accuracy_score: 0.65,
                speed_score: 0.90,
                supports_translation: false,
                is_recommended: false,
                supported_languages: vec!["en".to_string()],
                is_custom: false,
            },
        );

        available_models.insert(
            "moonshine-medium-streaming-en".to_string(),
            ModelInfo {
                id: "moonshine-medium-streaming-en".to_string(),
                name: "Moonshine V2 Medium".to_string(),
                description: "English only. High quality.".to_string(),
                filename: "moonshine-medium-streaming-en".to_string(),
                url: Some(
                    "https://blob.handy.computer/moonshine-medium-streaming-en.tar.gz".to_string(),
                ),
                size_mb: 192,
                is_downloaded: false,
                is_downloading: false,
                is_directory: true,
                engine_type: EngineType::MoonshineStreaming,
                accuracy_score: 0.75,
                speed_score: 0.80,
                supports_translation: false,
                is_recommended: false,
                supported_languages: vec!["en".to_string()],
                is_custom: false,
            },
        );

        let sense_voice_languages: Vec<String> =
            vec!["zh", "zh-Hans", "zh-Hant", "en", "yue", "ja", "ko"]
                .into_iter()
                .map(String::from)
                .collect();

        available_models.insert(
            "sense-voice-int8".to_string(),
            ModelInfo {
                id: "sense-voice-int8".to_string(),
                name: "SenseVoice".to_string(),
                description: "Very fast. Chinese, English, Japanese, Korean, Cantonese."
                    .to_string(),
                filename: "sense-voice-int8".to_string(),
                url: Some("https://blob.handy.computer/sense-voice-int8.tar.gz".to_string()),
                size_mb: 160,
                is_downloaded: false,
                is_downloading: false,
                is_directory: true,
                engine_type: EngineType::SenseVoice,
                accuracy_score: 0.65,
                speed_score: 0.95,
                supports_translation: false,
                is_recommended: false,
                supported_languages: sense_voice_languages,
                is_custom: false,
            },
        );

        available_models.insert(
            "gigaam-v3-e2e-ctc".to_string(),
            ModelInfo {
                id: "gigaam-v3-e2e-ctc".to_string(),
                name: "GigaAM v3".to_string(),
                description: "Russian speech recognition. Fast and accurate.".to_string(),
                filename: "giga-am-v3.int8.onnx".to_string(),
                url: Some("https://blob.handy.computer/giga-am-v3.int8.onnx".to_string()),
                size_mb: 225,
                is_downloaded: false,
                is_downloading: false,
                is_directory: false,
                engine_type: EngineType::GigaAM,
                accuracy_score: 0.85,
                speed_score: 0.75,
                supports_translation: false,
                is_recommended: false,
                supported_languages: vec!["ru".to_string()],
                is_custom: false,
            },
        );

        // IndicConformer 120M: fast CPU-only CTC models for Indian languages.
        insert_indic_conformer(&mut available_models, "as", "Assamese");
        insert_indic_conformer(&mut available_models, "bn", "Bengali");
        insert_indic_conformer(&mut available_models, "gu", "Gujarati");
        insert_indic_conformer(&mut available_models, "hi", "Hindi");
        insert_indic_conformer(&mut available_models, "kn", "Kannada");
        insert_indic_conformer(&mut available_models, "ml", "Malayalam");
        insert_indic_conformer(&mut available_models, "mr", "Marathi");
        insert_indic_conformer(&mut available_models, "or", "Odia");
        insert_indic_conformer(&mut available_models, "pa", "Punjabi");
        insert_indic_conformer(&mut available_models, "ta", "Tamil");
        insert_indic_conformer(&mut available_models, "te", "Telugu");
        insert_indic_conformer(&mut available_models, "ur", "Urdu");

        for (pack, size_mb, languages) in TINY_ASR_PACKS {
            insert_tiny_asr(&mut available_models, pack, *size_mb, languages);
        }

        // Language detector used by auto-routing. Hidden from the transcription
        // model gallery but downloadable from the Transcription settings card.
        insert_language_detector(&mut available_models);

        // Auto-discover custom Whisper .bin files
        if let Err(e) = Self::discover_custom_whisper_models(&models_dir, &mut available_models) {
            warn!("Failed to discover custom models: {}", e);
        }

        let manager = Self {
            models_dir,
            available_models: Mutex::new(available_models),
            cancel_flags: Mutex::new(HashMap::new()),
            progress_cb,
            config,
        };

        manager.remove_abandoned_downloads();
        manager.update_download_status();
        manager.auto_select_model_if_needed()?;

        Ok(manager)
    }

    pub fn get_available_models(&self) -> Vec<ModelInfo> {
        // Models may have been added or removed by another voicr process.
        self.update_download_status();
        let models = self.available_models.locked();
        let mut list: Vec<ModelInfo> = models
            .values()
            .filter(|m| m.engine_type != EngineType::LanguageId)
            .cloned()
            .collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    /// The hidden language-detector utility model.
    pub fn get_lid_model(&self) -> Option<ModelInfo> {
        self.get_model_info(LID_MODEL_ID)
    }

    /// True when at least one per-language IndicConformer model is on disk.
    pub fn has_downloaded_indic_model(&self) -> bool {
        let models = self.available_models.locked();
        models
            .values()
            .any(|m| m.engine_type == EngineType::IndicConformer && m.is_downloaded)
    }

    pub fn is_tiny_asr(&self, model_id: &str) -> bool {
        self.available_models
            .locked()
            .get(model_id)
            .is_some_and(|m| m.engine_type == EngineType::TinyAsr)
    }

    pub fn get_model_info(&self, model_id: &str) -> Option<ModelInfo> {
        let models = self.available_models.locked();
        models.get(model_id).cloned()
    }

    pub fn get_model_path(&self, model_id: &str) -> Result<PathBuf> {
        let models = self.available_models.locked();
        let model = models
            .get(model_id)
            .ok_or_else(|| anyhow::anyhow!("Model not found: {}", model_id))?;
        Ok(self.models_dir.join(&model.filename))
    }

    pub fn set_active_model(&self, model_id: &str) -> Result<()> {
        let models = self.available_models.locked();
        let model = models
            .get(model_id)
            .ok_or_else(|| anyhow::anyhow!("Model not found: {}", model_id))?;
        if model.engine_type == EngineType::LanguageId {
            anyhow::bail!(
                "{} is a language detector and cannot be used as a transcription model",
                model_id
            );
        }
        drop(models);

        crate::config::update_config(&self.config, |cfg| {
            cfg.model.selected = model_id.to_string();
            Ok(())
        })?;
        Ok(())
    }

    /// The model for the next take: the requested one (a hotkey profile's) if it
    /// can be used, otherwise the configured one. `None` when the cloud does the
    /// transcription or nothing is configured.
    pub fn model_for_take(&self, requested: Option<&str>) -> Option<String> {
        let (selected, is_cloud) = {
            let config = self.config.locked();
            (config.model.selected.clone(), config.cloud.active())
        };
        if is_cloud {
            return None;
        }
        if let Some(id) = requested {
            let usable = self
                .get_model_info(id)
                .is_some_and(|m| m.is_downloaded && m.engine_type != EngineType::LanguageId);
            if usable {
                return Some(id.to_string());
            }
            warn!(
                "Profile model '{}' is not downloaded, using '{}'",
                id, selected
            );
        }
        (!selected.is_empty()).then_some(selected)
    }

    /// Re-read from disk which models are installed.
    pub fn update_download_status(&self) {
        let mut models = self.available_models.locked();
        for model in models.values_mut() {
            let path = self.models_dir.join(&model.filename);
            model.is_downloaded =
                model_files::is_installed(&model.engine_type, &path, model.is_directory);
        }
    }

    /// Delete what an interrupted download left behind. A download running in
    /// another voicr process holds its lock file, and is left alone.
    fn remove_abandoned_downloads(&self) {
        let filenames: Vec<String> = self
            .available_models
            .locked()
            .values()
            .map(|m| m.filename.clone())
            .collect();
        for filename in filenames {
            let leftovers = [
                self.models_dir.join(format!("{filename}.partial")),
                self.models_dir.join(format!("{filename}.extracting")),
                self.models_dir.join(format!("{filename}.partial.tar.gz")),
            ];
            if !leftovers.iter().any(|path| path.exists()) {
                continue;
            }
            let Ok(_lock) = self.lock_download(&filename) else {
                continue;
            };
            for path in &leftovers {
                if let Err(e) = model_files::remove_path(path) {
                    warn!("Could not remove {}: {}", path.display(), e);
                }
            }
        }
    }

    /// Exclusive right to write a model's files, across threads and processes.
    /// Released when the returned handle is dropped.
    fn lock_download(&self, filename: &str) -> Result<File> {
        let path = self.models_dir.join(format!(".{filename}.lock"));
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .with_context(|| format!("Could not create {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(fs::TryLockError::WouldBlock) => {
                anyhow::bail!("This model is already being downloaded")
            }
            Err(fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }

    fn auto_select_model_if_needed(&self) -> Result<()> {
        let selected = {
            let cfg = self.config.locked();
            cfg.model.selected.clone()
        };

        if !selected.is_empty() {
            return Ok(());
        }

        // Try Parakeet V3 first (recommended), then any downloaded model.
        let candidate = {
            let models = self.available_models.locked();
            let preferred = ["parakeet-tdt-0.6b-v3", "parakeet-tdt-0.6b-v2", "small"];
            preferred
                .iter()
                .filter_map(|id| models.get(*id))
                .chain(models.values())
                .find(|m| m.is_downloaded && m.engine_type != EngineType::LanguageId)
                .map(|m| m.id.clone())
        };

        if let Some(id) = candidate {
            self.set_active_model(&id)?;
            info!("Auto-selected model: {}", id);
        }

        Ok(())
    }

    fn discover_custom_whisper_models(
        models_dir: &Path,
        available_models: &mut HashMap<String, ModelInfo>,
    ) -> Result<()> {
        if !models_dir.exists() {
            return Ok(());
        }

        let known_filenames: HashSet<String> = available_models
            .values()
            .map(|m| m.filename.clone())
            .collect();

        for entry in fs::read_dir(models_dir)? {
            let entry = entry?;
            let path = entry.path();

            if path.extension().and_then(|e| e.to_str()) == Some("bin") {
                let filename = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();

                if known_filenames.contains(&filename) {
                    continue;
                }

                let model_id = format!(
                    "custom-{}",
                    path.file_stem()
                        .and_then(|n| n.to_str())
                        .unwrap_or("unknown")
                );

                let size_mb = fs::metadata(&path)
                    .map(|m| m.len() / (1024 * 1024))
                    .unwrap_or(0);

                available_models.insert(
                    model_id.clone(),
                    ModelInfo {
                        id: model_id,
                        name: filename.clone(),
                        description: "Custom Whisper model".to_string(),
                        filename,
                        url: None,
                        size_mb,
                        is_downloaded: true,
                        is_downloading: false,
                        is_directory: false,
                        engine_type: EngineType::Whisper,
                        accuracy_score: 0.0,
                        speed_score: 0.0,
                        supports_translation: true,
                        is_recommended: false,
                        supported_languages: vec!["auto".to_string()],
                        is_custom: true,
                    },
                );
            }
        }

        Ok(())
    }

    /// Download and install a model. Does nothing if it is already installed,
    /// and fails if another thread or process is downloading it right now.
    pub async fn download_model(&self, model_id: &str) -> Result<()> {
        let info = self
            .get_model_info(model_id)
            .ok_or_else(|| anyhow::anyhow!("Model not found: {}", model_id))?;

        let _lock = self.lock_download(&info.filename)?;
        self.update_download_status();
        if self
            .get_model_info(model_id)
            .is_some_and(|m| m.is_downloaded)
        {
            return Ok(());
        }

        let url = info
            .url
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Model {} has no download URL", model_id))?;
        let files = model_files::remote_files(model_id, url)?;

        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_flags
            .locked()
            .insert(model_id.to_string(), cancel.clone());
        self.set_downloading(model_id, true);
        // Runs on every way out, including a dropped future.
        let _cleanup = OnDrop(|| {
            self.cancel_flags.locked().remove(model_id);
            self.set_downloading(model_id, false);
        });

        let staging = self.models_dir.join(format!("{}.partial", info.filename));
        let result = self
            .download_and_install(&info, &files, &staging, &cancel)
            .await;
        if let Err(e) = model_files::remove_path(&staging) {
            warn!("Could not remove {}: {}", staging.display(), e);
        }
        self.update_download_status();
        result?;

        info!("Successfully downloaded model: {}", model_id);
        Ok(())
    }

    fn set_downloading(&self, model_id: &str, downloading: bool) {
        if let Some(model) = self.available_models.locked().get_mut(model_id) {
            model.is_downloading = downloading;
        }
    }

    /// Fetch all files into `staging`, then move the finished model into place.
    async fn download_and_install(
        &self,
        info: &ModelInfo,
        files: &[RemoteFile],
        staging: &Path,
        cancel: &AtomicBool,
    ) -> Result<()> {
        model_files::remove_path(staging)?;
        fs::create_dir_all(staging)?;

        let client = download_client()?;
        let mut progress = Progress {
            model_id: &info.id,
            downloaded: 0,
            total: total_size(&client, files)
                .await
                .unwrap_or(info.size_mb * 1024 * 1024),
            callback: self.progress_cb.as_deref(),
        };
        for file in files {
            let path = staging.join(&file.name);
            fetch_with_retry(&client, &file.url, &path, cancel, &mut progress).await?;
        }

        let target = self.models_dir.join(&info.filename);
        if !info.is_directory {
            let file = files.first().context("Nothing to download")?;
            fs::rename(staging.join(&file.name), &target)?;
            return Ok(());
        }

        let engine = info.engine_type.clone();
        match files {
            [archive] => {
                debug!("Unpacking {}", archive.name);
                let archive = staging.join(&archive.name);
                let work_dir = self
                    .models_dir
                    .join(format!("{}.extracting", info.filename));
                // Unpacking takes seconds; keep it off the async threads.
                tokio::task::spawn_blocking(move || {
                    model_files::install_archive(&engine, &archive, &work_dir, &target)
                })
                .await?
            }
            _ => model_files::install_directory(&engine, staging, &target),
        }
    }

    /// Ask a running download to stop. Returns false if there is none.
    pub fn cancel_download(&self, model_id: &str) -> bool {
        match self.cancel_flags.locked().get(model_id) {
            Some(flag) => {
                flag.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    pub fn delete_model(&self, model_id: &str) -> Result<()> {
        let filename = {
            let models = self.available_models.locked();
            let model = models
                .get(model_id)
                .ok_or_else(|| anyhow::anyhow!("Model not found: {}", model_id))?;

            if !model.is_downloaded {
                anyhow::bail!("Model {} is not downloaded", model_id);
            }

            model.filename.clone()
        };

        let path = self.models_dir.join(&filename);

        model_files::remove_path(&path)?;

        let mut models = self.available_models.locked();
        if let Some(m) = models.get_mut(model_id) {
            m.is_downloaded = false;
        }

        info!("Deleted model: {}", model_id);
        Ok(())
    }

    /// Ensure the Silero VAD model is present, downloading if necessary.
    pub async fn ensure_vad_model(&self) -> Result<PathBuf> {
        let vad_path = self.models_dir.join("silero_vad_v4.onnx");

        if vad_path.exists() {
            return Ok(vad_path);
        }

        info!("Downloading Silero VAD model...");
        let _lock = self.lock_download("silero_vad_v4.onnx")?;
        let partial = self.models_dir.join("silero_vad_v4.onnx.partial");
        let mut progress = Progress {
            model_id: "silero-vad",
            downloaded: 0,
            total: 0,
            callback: None,
        };
        let never = AtomicBool::new(false);
        fetch_with_retry(
            &download_client()?,
            model_files::VAD_URL,
            &partial,
            &never,
            &mut progress,
        )
        .await?;
        fs::rename(&partial, &vad_path)?;
        info!("VAD model downloaded to {:?}", vad_path);
        Ok(vad_path)
    }
}

/// Runs a closure when it goes out of scope.
struct OnDrop<F: FnMut()>(F);

impl<F: FnMut()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        (self.0)()
    }
}

// ── Downloading ───────────────────────────────────────────────────────────────

type ProgressCallback = dyn Fn(DownloadProgress) + Send + Sync;

struct Progress<'a> {
    model_id: &'a str,
    downloaded: u64,
    total: u64,
    callback: Option<&'a ProgressCallback>,
}

impl Progress<'_> {
    fn add(&mut self, bytes: u64) {
        self.downloaded += bytes;
        if let Some(callback) = self.callback {
            callback(DownloadProgress {
                model_id: self.model_id.to_string(),
                downloaded: self.downloaded,
                total: self.total,
                percentage: if self.total > 0 {
                    (self.downloaded as f64 / self.total as f64 * 100.0).min(100.0)
                } else {
                    0.0
                },
            });
        }
    }
}

/// No overall timeout, since a large model on a slow line legitimately takes
/// hours, but a connection that stops sending is dropped.
fn download_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .http1_only()
        .build()?)
}

/// Combined size of the files, or `None` if any server does not say.
async fn total_size(client: &reqwest::Client, files: &[RemoteFile]) -> Option<u64> {
    let mut total = 0;
    for file in files {
        let response = client.head(&file.url).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        // `content_length()` reports the (empty) body of a HEAD response.
        total += response
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)?
            .to_str()
            .ok()?
            .parse::<u64>()
            .ok()?;
    }
    (total > 0).then_some(total)
}

async fn fetch_with_retry(
    client: &reqwest::Client,
    url: &str,
    path: &Path,
    cancel: &AtomicBool,
    progress: &mut Progress<'_>,
) -> Result<()> {
    const MAX_ATTEMPTS: u64 = 3;
    let before = progress.downloaded;
    let mut attempt = 1;
    loop {
        let error = match fetch(client, url, path, cancel, progress).await {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        progress.downloaded = before;
        let _ = fs::remove_file(path);
        if cancel.load(Ordering::Relaxed) || attempt == MAX_ATTEMPTS {
            return Err(error);
        }
        warn!("Download attempt {} failed: {:#}", attempt, error);
        tokio::time::sleep(Duration::from_secs(2 * attempt)).await;
        attempt += 1;
    }
}

/// Download one file and verify its checksum.
async fn fetch(
    client: &reqwest::Client,
    url: &str,
    path: &Path,
    cancel: &AtomicBool,
    progress: &mut Progress<'_>,
) -> Result<()> {
    use sha2::{Digest, Sha256};

    let response = client.get(url).send().await?.error_for_status()?;
    let expected_len = response.content_length();

    let mut file = File::create(path)?;
    let mut hasher = Sha256::new();
    let mut written = 0u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        if cancel.load(Ordering::Relaxed) {
            anyhow::bail!(CANCELLED);
        }
        let chunk = chunk?;
        file.write_all(&chunk)?;
        hasher.update(&chunk);
        written += chunk.len() as u64;
        progress.add(chunk.len() as u64);
    }
    file.sync_all()?;

    if let Some(expected_len) = expected_len.filter(|len| *len != written) {
        anyhow::bail!("Download of {url} was cut short ({written} of {expected_len} bytes)");
    }
    if let Some(expected) = model_files::checksum(url) {
        let actual = format!("{:x}", hasher.finalize());
        if actual != expected {
            anyhow::bail!("Checksum mismatch for {url}: expected {expected}, got {actual}");
        }
    }
    Ok(())
}

/// Insert one of the CPU-only Moonshine V2 Tiny models. The ONNX pair and the
/// tokenizer are downloaded from Hugging Face into a single model directory by
/// the `hf-dir:` download path.
fn insert_moonshine_tiny(
    models: &mut HashMap<String, ModelInfo>,
    id: &str,
    name: &str,
    description: &str,
    hf_variant: &str,
    size_mb: u64,
    language: &str,
) {
    models.insert(
        id.to_string(),
        ModelInfo {
            id: id.to_string(),
            name: name.to_string(),
            description: description.to_string(),
            filename: id.to_string(),
            url: Some(format!(
                "hf-dir:{}/{}/float",
                model_files::MOONSHINE_URL,
                hf_variant
            )),
            size_mb,
            is_downloaded: false,
            is_downloading: false,
            is_directory: true,
            engine_type: EngineType::Moonshine,
            accuracy_score: 0.60,
            speed_score: 0.90,
            supports_translation: false,
            is_recommended: false,
            supported_languages: vec![language.to_string()],
            is_custom: false,
        },
    );
}

/// Insert the hidden VoxLingua107 language detector used by auto-routing.
fn insert_language_detector(models: &mut HashMap<String, ModelInfo>) {
    models.insert(
        LID_MODEL_ID.to_string(),
        ModelInfo {
            id: LID_MODEL_ID.to_string(),
            name: "VoxLingua107 Language Detector".to_string(),
            description:
                "ECAPA-TDNN spoken-language detector, 107 languages (~22 MB). Used by auto language routing."
                    .to_string(),
            filename: LID_MODEL_ID.to_string(),
            url: Some(format!("hf-lid:{}", model_files::LID_URL)),
            size_mb: 22,
            is_downloaded: false,
            is_downloading: false,
            is_directory: true,
            engine_type: EngineType::LanguageId,
            accuracy_score: 0.0,
            speed_score: 1.0,
            supports_translation: false,
            is_recommended: false,
            supported_languages: vec!["107 languages".to_string()],
            is_custom: false,
        },
    );
}

/// Insert one of the IndicConformer 120M per-language CTC models.
fn insert_indic_conformer(
    models: &mut HashMap<String, ModelInfo>,
    language_code: &str,
    language_name: &str,
) {
    let id = format!("indicconformer-120m-{}", language_code);
    models.insert(
        id.clone(),
        ModelInfo {
            id: id.clone(),
            name: format!("IndicConformer 120M ({})", language_name),
            description: format!("{}. Fast CPU-only CTC model (~470 MB).", language_name),
            filename: id,
            url: Some(format!(
                "hf-ctc:{}/{}",
                model_files::INDIC_CONFORMER_URL,
                language_code
            )),
            size_mb: 470,
            is_downloaded: false,
            is_downloading: false,
            is_directory: true,
            engine_type: EngineType::IndicConformer,
            accuracy_score: 0.88,
            speed_score: 0.95,
            supports_translation: false,
            is_recommended: false,
            supported_languages: vec![language_code.to_string()],
            is_custom: false,
        },
    );
}

/// Name, download size in MB (with the speech and language detectors every pack
/// needs), and languages as code and name.
type TinyAsrPack = (&'static str, u64, &'static [(&'static str, &'static str)]);

/// The TinyASR language packs.
#[rustfmt::skip]
const TINY_ASR_PACKS: &[TinyAsrPack] = &[
    ("am", 43, &[("am", "Amharic")]),
    ("ar", 37, &[("ar", "Arabic")]),
    ("be", 43, &[("be", "Belarusian")]),
    ("bg-sr-hr-bs-sl-mk", 43, &[("bg", "Bulgarian"), ("sr", "Serbian"), ("hr", "Croatian"), ("bs", "Bosnian"), ("sl", "Slovenian"), ("mk", "Macedonian")]),
    ("bn", 42, &[("bn", "Bengali")]),
    ("el", 42, &[("el", "Greek")]),
    ("en-es-it-pt", 38, &[("en", "English"), ("es", "Spanish"), ("it", "Italian"), ("pt", "Portuguese")]),
    ("en-fa", 36, &[("en", "English"), ("fa", "Persian")]),
    ("en-km", 36, &[("en", "English"), ("km", "Khmer")]),
    ("en-ru-uk", 39, &[("en", "English"), ("ru", "Russian"), ("uk", "Ukrainian")]),
    ("fa", 42, &[("fa", "Persian")]),
    ("fr-de", 38, &[("fr", "French"), ("de", "German")]),
    ("gu-bn-pa-si-or-as", 44, &[("gu", "Gujarati"), ("bn", "Bengali"), ("pa", "Punjabi"), ("si", "Sinhala"), ("or", "Odia"), ("as", "Assamese")]),
    ("he", 44, &[("he", "Hebrew")]),
    ("hi-mr-ur", 38, &[("hi", "Hindi"), ("mr", "Marathi"), ("ur", "Urdu")]),
    ("hu-fi-et", 44, &[("hu", "Hungarian"), ("fi", "Finnish"), ("et", "Estonian")]),
    ("id-ms", 37, &[("id", "Indonesian"), ("ms", "Malay")]),
    ("ja", 45, &[("ja", "Japanese")]),
    ("ka-hy", 43, &[("ka", "Georgian"), ("hy", "Armenian")]),
    ("kk-ky", 44, &[("kk", "Kazakh"), ("ky", "Kyrgyz")]),
    ("ko", 44, &[("ko", "Korean")]),
    ("ku", 43, &[("ku", "Kurdish")]),
    ("lt-lv", 43, &[("lt", "Lithuanian"), ("lv", "Latvian")]),
    ("mn", 43, &[("mn", "Mongolian")]),
    ("my", 42, &[("my", "Burmese")]),
    ("nl-sv-no-da-is-af", 44, &[("nl", "Dutch"), ("sv", "Swedish"), ("no", "Norwegian"), ("da", "Danish"), ("is", "Icelandic"), ("af", "Afrikaans")]),
    ("pl-cs-sk", 38, &[("pl", "Polish"), ("cs", "Czech"), ("sk", "Slovak")]),
    ("ro-sq", 43, &[("ro", "Romanian"), ("sq", "Albanian")]),
    ("ta-te-kn-ml", 45, &[("ta", "Tamil"), ("te", "Telugu"), ("kn", "Kannada"), ("ml", "Malayalam")]),
    ("tg", 43, &[("tg", "Tajik")]),
    ("th-lo", 43, &[("th", "Thai"), ("lo", "Lao")]),
    ("tk", 43, &[("tk", "Turkmen")]),
    ("tr-az", 37, &[("tr", "Turkish"), ("az", "Azerbaijani")]),
    ("tt-ba", 44, &[("tt", "Tatar"), ("ba", "Bashkir")]),
    ("uz", 40, &[("en", "English"), ("uz", "Uzbek")]),
    ("vi", 43, &[("vi", "Vietnamese")]),
    ("yue", 46, &[("yue", "Cantonese")]),
    ("zh", 43, &[("zh", "Chinese")]),
];

/// Insert one of the TinyASR language packs.
fn insert_tiny_asr(
    models: &mut HashMap<String, ModelInfo>,
    pack: &str,
    size_mb: u64,
    languages: &[(&str, &str)],
) {
    let id = format!("tinyasr-{pack}");
    let codes: Vec<&str> = languages.iter().map(|(code, _)| *code).collect();
    let names: Vec<&str> = languages.iter().map(|(_, name)| *name).collect();
    models.insert(
        id.clone(),
        ModelInfo {
            id: id.clone(),
            name: format!("TinyASR ({})", codes.join("/").to_uppercase()),
            description: format!("{}. Light and fast, CPU-only.", names.join(", ")),
            filename: id,
            url: Some(format!("hf-tzf:{}/{pack}.tzf.gz", model_files::TINYASR_URL)),
            size_mb,
            is_downloaded: false,
            is_downloading: false,
            is_directory: true,
            engine_type: EngineType::TinyAsr,
            accuracy_score: 0.75,
            speed_score: 0.90,
            supports_translation: false,
            is_recommended: false,
            supported_languages: codes.iter().map(|code| code.to_string()).collect(),
            is_custom: false,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;
    use std::io::Read as _;

    fn manager(dir: &Path) -> ModelManager {
        let mut config = Config::default();
        // A non-empty selection keeps `new` from touching the real config file.
        config.model.selected = "none".to_string();
        ModelManager::new(dir.to_path_buf(), Arc::new(Mutex::new(config)), None).unwrap()
    }

    #[test]
    fn every_catalog_download_has_a_checksum() {
        let dir = TempDir::new("catalog");
        let manager = manager(&dir);
        let models = manager.available_models.locked().clone();
        assert!(models.len() > 20);
        for model in models.values() {
            let url = model.url.as_deref().expect("catalog models have a URL");
            for file in model_files::remote_files(&model.id, url).unwrap() {
                assert!(
                    model_files::checksum(&file.url).is_some(),
                    "no checksum for {}",
                    file.url
                );
                assert!(!file.url.contains("/main/"), "unpinned: {}", file.url);
            }
        }
        assert!(model_files::checksum(model_files::VAD_URL).is_some());
    }

    #[test]
    fn a_model_is_downloaded_by_one_caller_at_a_time() {
        let dir = TempDir::new("lock");
        let (first, second) = (manager(&dir), manager(&dir));
        let lock = first.lock_download("x").unwrap();
        assert!(second.lock_download("x").is_err());
        assert!(second.lock_download("y").is_ok());
        drop(lock);
        assert!(second.lock_download("x").is_ok());
    }

    #[test]
    fn leftovers_are_removed_unless_a_download_is_running() {
        let dir = TempDir::new("leftovers");
        let first = manager(&dir);
        let partial = dir.join("ggml-tiny.bin.partial");
        fs::create_dir_all(&partial).unwrap();

        let lock = first.lock_download("ggml-tiny.bin").unwrap();
        manager(&dir);
        assert!(partial.exists());
        drop(lock);
        manager(&dir);
        assert!(!partial.exists());
    }

    /// Serve `body` to every request on a local port, announcing `length` bytes.
    fn serve(body: &'static [u8], length: usize) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let _ = stream.read(&mut [0u8; 2048]);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        format!("http://{address}")
    }

    async fn fetch_once(url: String, path: &Path, cancelled: bool) -> Result<u64> {
        let mut progress = Progress {
            model_id: "test",
            downloaded: 0,
            total: 0,
            callback: None,
        };
        let cancel = AtomicBool::new(cancelled);
        fetch(&download_client()?, &url, path, &cancel, &mut progress).await?;
        Ok(progress.downloaded)
    }

    #[tokio::test]
    async fn downloads_are_verified() {
        let dir = TempDir::new("fetch");
        let path = dir.join("file");

        let url = serve(b"hello", 5);
        assert_eq!(
            fetch_once(format!("{url}/other"), &path, false)
                .await
                .unwrap(),
            5
        );
        assert_eq!(fs::read(&path).unwrap(), b"hello");

        // Known name, wrong content.
        let error = fetch_once(format!("{url}/ggml-tiny.bin"), &path, false).await;
        assert!(error.unwrap_err().to_string().contains("Checksum mismatch"));

        let error = fetch_once(format!("{url}/other"), &path, true).await;
        assert!(error.unwrap_err().to_string().contains("cancelled"));

        let short = serve(b"hello", 50);
        assert!(fetch_once(format!("{short}/other"), &path, false)
            .await
            .is_err());
    }
}
