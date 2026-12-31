use crate::audio_toolkit::{apply_custom_words, apply_replacements, filter_transcription_output};
use crate::config::{Config, ModelUnloadTimeout};
use crate::managers::history::HistoryManager;
use crate::managers::indic_conformer::IndicConformerEngine;
use crate::managers::model::{EngineType, ModelManager};
use crate::managers::tiny_asr::TinyAsrEngine;
#[cfg(all(feature = "whisper-cpu", not(feature = "whisper")))]
use crate::managers::whisper_cpu::WhisperCpuEngine;
use crate::sync::LockExt;
use anyhow::{Context, Result};
use log::{debug, error, info, warn};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
#[cfg(feature = "whisper")]
use transcribe_rs::engines::whisper::{WhisperEngine, WhisperInferenceParams};
use transcribe_rs::{
    engines::{
        gigaam::GigaAMEngine,
        moonshine::{
            ModelVariant, MoonshineEngine, MoonshineModelParams, MoonshineStreamingEngine,
            StreamingModelParams,
        },
        parakeet::{
            ParakeetEngine, ParakeetInferenceParams, ParakeetModelParams, TimestampGranularity,
        },
        sense_voice::{
            Language as SenseVoiceLanguage, SenseVoiceEngine, SenseVoiceInferenceParams,
            SenseVoiceModelParams,
        },
    },
    TranscriptionEngine,
};

pub type StatusCallback = Arc<dyn Fn(ModelStatus) + Send + Sync>;

#[derive(Debug, Clone)]
pub enum ModelStatus {
    Loading {
        model_id: String,
    },
    Loaded {
        model_id: String,
        model_name: String,
    },
    Unloaded,
    Error {
        #[allow(dead_code)]
        model_id: String,
        message: String,
    },
}

#[cfg(feature = "whisper")]
type WhisperEngineImpl = WhisperEngine;
#[cfg(all(feature = "whisper-cpu", not(feature = "whisper")))]
type WhisperEngineImpl = WhisperCpuEngine;

enum LoadedEngine {
    #[cfg(any(feature = "whisper", feature = "whisper-cpu"))]
    Whisper(WhisperEngineImpl),
    Parakeet(ParakeetEngine),
    Moonshine(MoonshineEngine),
    MoonshineStreaming(MoonshineStreamingEngine),
    SenseVoice(SenseVoiceEngine),
    GigaAM(GigaAMEngine),
    IndicConformer(IndicConformerEngine),
    TinyAsr(TinyAsrEngine),
}

// ── Worker protocol ───────────────────────────────────────────────────────────

/// All engine work happens on a single dedicated thread. Commands are processed
/// one at a time, which serializes transcriptions (no concurrent inference, no
/// duplicate model loads) and gives every engine resource a single owner.
enum WorkerCommand {
    EnsureLoaded(mpsc::SyncSender<Result<()>>),
    Load {
        model_id: String,
        reply: mpsc::SyncSender<Result<()>>,
    },
    Transcribe {
        audio: Vec<f32>,
        /// Model to use for this take only. `None` = the configured model.
        model: Option<String>,
        reply: mpsc::SyncSender<Result<String>>,
    },
    Shutdown,
}

/// Owns the worker thread. `Drop` runs once, when the last
/// `TranscriptionManager` clone is gone, and joins the worker *outside* the
/// mutex — the old implementation joined while holding the watcher mutex, which
/// deadlocked against the watcher thread's own `Drop`.
struct Worker {
    tx: Mutex<mpsc::Sender<WorkerCommand>>,
    handle: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        {
            let tx = self.tx.locked();
            let _ = tx.send(WorkerCommand::Shutdown);
        }
        let handle = self.handle.locked().take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

#[derive(Clone)]
pub struct TranscriptionManager {
    worker: Arc<Worker>,
    current_model_id: Arc<Mutex<Option<String>>>,
    model_loading: Arc<AtomicBool>,
}

impl TranscriptionManager {
    pub fn new(
        model_manager: Arc<ModelManager>,
        config: Arc<Mutex<Config>>,
        status_cb: Option<StatusCallback>,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let current_model_id = Arc::new(Mutex::new(None));
        let model_loading = Arc::new(AtomicBool::new(false));

        let state = WorkerState {
            engine: None,
            current_model: None,
            current_model_id: current_model_id.clone(),
            model_loading: model_loading.clone(),
            model_manager,
            config,
            data_dir: crate::paths::data_dir()?,
            status_cb,
            last_activity: Instant::now(),
        };

        let handle = thread::Builder::new()
            .name("voicr-transcription".to_string())
            .spawn(move || run_worker(state, rx))?;

        Ok(Self {
            worker: Arc::new(Worker {
                tx: Mutex::new(tx),
                handle: Mutex::new(Some(handle)),
            }),
            current_model_id,
            model_loading,
        })
    }

    /// Send a command to the worker and wait for its reply.
    fn send_command<T, F>(&self, build: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(mpsc::SyncSender<Result<T>>) -> WorkerCommand,
    {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        {
            let tx = self.worker.tx.locked();
            tx.send(build(reply_tx))
                .map_err(|_| anyhow::anyhow!("Transcription worker is not running"))?;
        }
        match reply_rx.recv() {
            Ok(result) => result,
            Err(_) => Err(anyhow::anyhow!("Transcription worker stopped")),
        }
    }

    /// Load the configured model if it is not already loaded.
    pub fn ensure_model_loaded(&self) -> Result<()> {
        self.send_command(WorkerCommand::EnsureLoaded)
    }

    /// Explicitly load a model. Idempotent: if the same model is already
    /// loaded this returns immediately. Used to preload a per-take override
    /// while the user is still speaking.
    pub fn load_model(&self, model_id: &str) -> Result<()> {
        let model_id = model_id.to_string();
        self.send_command(move |reply| WorkerCommand::Load { model_id, reply })
    }

    /// True only while a model is being read into memory. An idle daemon with no
    /// model (unloaded after a timeout, or in cloud mode) is not loading.
    pub fn is_model_loading(&self) -> bool {
        self.model_loading.load(Ordering::Relaxed)
    }

    pub fn get_current_model(&self) -> Option<String> {
        self.current_model_id.locked().clone()
    }

    /// Transcribe audio with the configured model. The worker serializes calls, so concurrent callers are
    /// queued rather than racing for the engine.
    pub fn transcribe(&self, audio: Vec<f32>) -> Result<String> {
        self.transcribe_with_model(audio, None)
    }

    /// Transcribe with an optional per-take model override. The override is
    /// used for this job only; the configured model stays untouched, so the
    /// next default-hotkey take returns to it.
    pub fn transcribe_with_model(&self, audio: Vec<f32>, model: Option<String>) -> Result<String> {
        self.send_command(move |reply| WorkerCommand::Transcribe {
            audio,
            model,
            reply,
        })
    }
}

// ── Worker implementation ─────────────────────────────────────────────────────

struct WorkerState {
    engine: Option<LoadedEngine>,
    current_model: Option<String>,
    current_model_id: Arc<Mutex<Option<String>>>,
    model_loading: Arc<AtomicBool>,
    model_manager: Arc<ModelManager>,
    config: Arc<Mutex<Config>>,
    /// Where `history.db` and `recordings/` live.
    data_dir: PathBuf,
    status_cb: Option<StatusCallback>,
    last_activity: Instant,
}

fn run_worker(mut state: WorkerState, rx: mpsc::Receiver<WorkerCommand>) {
    loop {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(WorkerCommand::Shutdown) => break,
            Ok(command) => state.handle(command),
            Err(RecvTimeoutError::Timeout) => {
                let tick = catch_unwind(AssertUnwindSafe(|| state.maybe_unload_idle()));
                if tick.is_err() {
                    state.recover_from_panic("idle unload panicked");
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = catch_unwind(AssertUnwindSafe(|| state.shutdown()));
}

impl WorkerState {
    fn handle(&mut self, command: WorkerCommand) {
        match command {
            WorkerCommand::EnsureLoaded(reply) => {
                let result = self.guard(|state| state.ensure_loaded());
                let _ = reply.send(result);
            }
            WorkerCommand::Load { model_id, reply } => {
                let result = self.guard(|state| state.ensure_loaded_for(&model_id));
                let _ = reply.send(result);
            }
            WorkerCommand::Transcribe {
                audio,
                model,
                reply,
            } => {
                let result = self.guard(move |state| state.transcribe_job(audio, model));
                let _ = reply.send(result);
            }
            WorkerCommand::Shutdown => {}
        }
    }

    /// Run one unit of engine work, converting a panic into an error and
    /// releasing the (possibly corrupt) engine so the next job starts clean.
    fn guard<T, F>(&mut self, job: F) -> Result<T>
    where
        F: FnOnce(&mut Self) -> Result<T>,
    {
        match catch_unwind(AssertUnwindSafe(|| job(self))) {
            Ok(result) => result,
            Err(payload) => {
                let message = panic_message(payload);
                error!("Transcription engine panicked: {}", message);
                self.recover_from_panic(&message);
                Err(anyhow::anyhow!(
                    "Transcription engine panicked: {}. Model unloaded, will reload on next attempt.",
                    message
                ))
            }
        }
    }

    fn notify(&self, status: ModelStatus) {
        if let Some(cb) = &self.status_cb {
            cb(status);
        }
    }

    fn recover_from_panic(&mut self, message: &str) {
        if let Some(ref mut engine) = self.engine {
            unload_engine(engine);
        }
        self.engine = None;
        self.current_model = None;
        *self.current_model_id.locked() = None;
        self.notify(ModelStatus::Error {
            model_id: String::new(),
            message: format!("Engine panicked: {}", message),
        });
    }

    fn shutdown(&mut self) {
        if let Some(ref mut engine) = self.engine {
            unload_engine(engine);
        }
        self.engine = None;
    }

    fn ensure_loaded(&mut self) -> Result<()> {
        let (is_cloud, selected) = {
            let cfg = self.config.locked();
            (cfg.cloud.active(), cfg.model.selected.clone())
        };

        if is_cloud {
            return Ok(());
        }

        if self.engine.is_some() && self.current_model.as_deref() == Some(selected.as_str()) {
            // Someone is about to use the model: restart the idle timer, or it
            // could be unloaded while they are still speaking.
            self.last_activity = Instant::now();
            return Ok(());
        }

        if self.engine.is_some() {
            // The selected model changed since the last load (e.g. via the web
            // UI) — drop the stale engine so the new one can be loaded.
            self.unload_internal()?;
        }

        if selected.is_empty() {
            anyhow::bail!("No model selected. Run: voicr model set <model-id>");
        }

        self.load(&selected)
    }

    /// Ensure a specific model is loaded, ignoring the configured selection.
    /// Idempotent: returns immediately when that model is already in memory.
    /// Used for per-take language overrides (hotkey profiles, auto-routing).
    fn ensure_loaded_for(&mut self, model_id: &str) -> Result<()> {
        if model_id.is_empty() {
            return self.ensure_loaded();
        }
        if self.engine.is_some() && self.current_model.as_deref() == Some(model_id) {
            self.last_activity = Instant::now();
            return Ok(());
        }
        if self.engine.is_some() {
            self.unload_internal()?;
        }
        self.load(model_id)
    }

    fn load(&mut self, model_id: &str) -> Result<()> {
        self.model_loading.store(true, Ordering::Relaxed);
        let result = catch_unwind(AssertUnwindSafe(|| self.load_engine(model_id)));
        self.model_loading.store(false, Ordering::Relaxed);
        self.last_activity = Instant::now();
        // A panic is turned into an error, with cleanup, by `guard`.
        result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }

    fn load_engine(&mut self, model_id: &str) -> Result<()> {
        let load_start = Instant::now();
        debug!("Loading model: {}", model_id);

        self.notify(ModelStatus::Loading {
            model_id: model_id.to_string(),
        });

        // Another voicr process may have installed or deleted it.
        self.model_manager.update_download_status();
        let model_info = match self.model_manager.get_model_info(model_id) {
            Some(info) => info,
            None => {
                let message = format!("Model not found: {}", model_id);
                self.notify(ModelStatus::Error {
                    model_id: model_id.to_string(),
                    message: message.clone(),
                });
                anyhow::bail!(message);
            }
        };

        if !model_info.is_downloaded {
            let message = format!(
                "Model '{}' is not downloaded. Run: voicr model download {}",
                model_info.name, model_id
            );
            self.notify(ModelStatus::Error {
                model_id: model_id.to_string(),
                message: message.clone(),
            });
            anyhow::bail!(message);
        }

        let model_path = self.model_manager.get_model_path(model_id)?;

        let loaded_engine = match model_info.engine_type {
            #[cfg(feature = "whisper")]
            EngineType::Whisper => {
                let mut engine = WhisperEngine::new();
                engine
                    .load_model(&model_path)
                    .map_err(|e| anyhow::anyhow!("Failed to load Whisper model: {}", e))?;
                LoadedEngine::Whisper(engine)
            }
            #[cfg(all(feature = "whisper-cpu", not(feature = "whisper")))]
            EngineType::Whisper => {
                let mut engine = WhisperEngineImpl::new();
                engine.load_model(&model_path)?;
                LoadedEngine::Whisper(engine)
            }
            #[cfg(not(any(feature = "whisper", feature = "whisper-cpu")))]
            EngineType::Whisper => {
                anyhow::bail!(
                    "Whisper support not compiled in. Rebuild with --features whisper-cpu (CPU) or --features whisper (GPU)."
                );
            }
            EngineType::Parakeet => {
                let mut engine = ParakeetEngine::new();
                engine
                    .load_model_with_params(&model_path, ParakeetModelParams::int8())
                    .map_err(|e| anyhow::anyhow!("Failed to load Parakeet model: {}", e))?;
                LoadedEngine::Parakeet(engine)
            }
            EngineType::Moonshine => {
                let mut engine = MoonshineEngine::new();
                engine
                    .load_model_with_params(
                        &model_path,
                        MoonshineModelParams::variant(moonshine_variant(model_id)),
                    )
                    .map_err(|e| anyhow::anyhow!("Failed to load Moonshine model: {}", e))?;
                LoadedEngine::Moonshine(engine)
            }
            EngineType::MoonshineStreaming => {
                let mut engine = MoonshineStreamingEngine::new();
                engine
                    .load_model_with_params(&model_path, StreamingModelParams::default())
                    .map_err(|e| {
                        anyhow::anyhow!("Failed to load Moonshine streaming model: {}", e)
                    })?;
                LoadedEngine::MoonshineStreaming(engine)
            }
            EngineType::SenseVoice => {
                let mut engine = SenseVoiceEngine::new();
                engine
                    .load_model_with_params(&model_path, SenseVoiceModelParams::int8())
                    .map_err(|e| anyhow::anyhow!("Failed to load SenseVoice model: {}", e))?;
                LoadedEngine::SenseVoice(engine)
            }
            EngineType::GigaAM => {
                let mut engine = GigaAMEngine::new();
                engine
                    .load_model(&model_path)
                    .map_err(|e| anyhow::anyhow!("Failed to load GigaAM model: {}", e))?;
                LoadedEngine::GigaAM(engine)
            }
            EngineType::IndicConformer => {
                let mut engine = IndicConformerEngine::new();
                engine.load_model(&model_path)?;
                LoadedEngine::IndicConformer(engine)
            }
            EngineType::TinyAsr => {
                let mut engine = TinyAsrEngine::new();
                engine
                    .load_model(&model_path)
                    .with_context(|| format!("Failed to load {}", model_info.name))?;
                LoadedEngine::TinyAsr(engine)
            }
            EngineType::LanguageId => {
                anyhow::bail!(
                    "{} is a language detector and cannot transcribe audio",
                    model_id
                );
            }
        };

        if let Some(ref mut engine) = self.engine {
            unload_engine(engine);
        }
        self.engine = Some(loaded_engine);
        self.current_model = Some(model_id.to_string());
        *self.current_model_id.locked() = Some(model_id.to_string());

        self.notify(ModelStatus::Loaded {
            model_id: model_id.to_string(),
            model_name: model_info.name.clone(),
        });

        debug!(
            "Model loaded: {} ({}ms)",
            model_id,
            load_start.elapsed().as_millis()
        );
        Ok(())
    }

    fn unload_internal(&mut self) -> Result<()> {
        if let Some(ref mut engine) = self.engine {
            unload_engine(engine);
        }
        self.engine = None;
        self.current_model = None;
        *self.current_model_id.locked() = None;
        self.notify(ModelStatus::Unloaded);
        Ok(())
    }

    fn maybe_unload_idle(&mut self) {
        if self.engine.is_none() {
            return;
        }

        let timeout = self.config.locked().model.unload_timeout.clone();

        // "Immediately" is handled at the end of each transcription.
        let Some(limit_seconds) = timeout.to_seconds().filter(|seconds| *seconds > 0) else {
            return;
        };

        if self.last_activity.elapsed() >= Duration::from_secs(limit_seconds) {
            debug!("Unloading model due to inactivity");
            let _ = self.unload_internal();
        }
    }

    fn transcribe_job(&mut self, audio: Vec<f32>, model: Option<String>) -> Result<String> {
        self.last_activity = Instant::now();

        let st = Instant::now();
        debug!("Audio samples: {}", audio.len());

        if audio.is_empty() {
            debug!("Empty audio, skipping transcription");
            return Ok(String::new());
        }

        let cfg = self.config.locked().clone();

        // The history archive keeps the original recording. Only clone when the
        // user actually wants history saved.
        let audio_for_history = if cfg.history.enabled {
            Some(audio.clone())
        } else {
            None
        };

        // Keep going on failure, so that what was said is saved either way. The
        // nested guard also covers an engine panic.
        let result = self.guard(|state| state.recognize(&cfg, audio, model.as_deref()));

        match &result {
            // Never log what was said: logs are kept, and get shared.
            Ok(text) => info!(
                "Transcription done ({}ms, {} characters)",
                st.elapsed().as_millis(),
                text.chars().count()
            ),
            Err(e) => warn!(
                "Transcription failed after {}ms: {:#}",
                st.elapsed().as_millis(),
                e
            ),
        }

        self.last_activity = Instant::now();

        if let Some(samples) = audio_for_history {
            let text = match &result {
                Ok(text) => text.as_str(),
                Err(_) => FAILED_TEXT,
            };
            if !text.trim().is_empty() {
                // History is best-effort: a storage problem must never lose the
                // transcription that was just produced.
                let _ = catch_unwind(AssertUnwindSafe(|| self.save_history(samples, text)));
            }
        }

        if cfg.model.unload_timeout == ModelUnloadTimeout::Immediately && self.engine.is_some() {
            if let Err(e) = self.unload_internal() {
                warn!("Failed to unload model immediately: {}", e);
            }
        }

        result
    }

    /// Speech to final text: recognition, then the clean-up steps.
    fn recognize(&mut self, cfg: &Config, audio: Vec<f32>, model: Option<&str>) -> Result<String> {
        let mut text = if cfg.cloud.active() {
            request_cloud_transcription(cfg, audio)?
        } else {
            match model {
                Some(model_id) => self.ensure_loaded_for(model_id)?,
                None => self.ensure_loaded()?,
            }
            let raw = self.transcribe_local(cfg, audio)?;
            // Whisper gets the custom words as a prompt instead.
            if cfg.transcription.custom_words.is_empty() || self.is_whisper_model() {
                raw
            } else {
                apply_custom_words(
                    &raw,
                    &cfg.transcription.custom_words,
                    cfg.transcription.word_correction_threshold,
                )
            }
        };

        if cfg.transcription.filter_filler_words {
            text = filter_transcription_output(
                &text,
                &filler_language(cfg, &self.spoken_languages(cfg)),
                &cfg.transcription.custom_filler_words,
            );
        }

        // Last, so that snippets are inserted exactly as configured: the steps
        // above rejoin words with single spaces and may drop short ones.
        Ok(apply_replacements(
            &text,
            cfg.transcription
                .replacements
                .iter()
                .map(|r| (r.from.as_str(), r.to.as_str())),
        ))
    }

    /// Languages the active local model understands; empty when unknown.
    fn spoken_languages(&self, cfg: &Config) -> Vec<String> {
        if cfg.cloud.active() {
            return Vec::new();
        }
        self.current_model
            .as_deref()
            .and_then(|id| self.model_manager.get_model_info(id))
            .map(|info| info.supported_languages)
            .unwrap_or_default()
    }

    fn transcribe_local(&mut self, cfg: &Config, audio: Vec<f32>) -> Result<String> {
        let engine = self
            .engine
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Model not available for transcription."))?;

        match engine {
            #[cfg(feature = "whisper")]
            LoadedEngine::Whisper(whisper_engine) => {
                let whisper_language = if cfg.transcription.language == "auto" {
                    None
                } else {
                    let normalized = if cfg.transcription.language == "zh-Hans"
                        || cfg.transcription.language == "zh-Hant"
                    {
                        "zh".to_string()
                    } else {
                        cfg.transcription.language.clone()
                    };
                    Some(normalized)
                };

                let params = WhisperInferenceParams {
                    language: whisper_language,
                    translate: cfg.transcription.translate_to_english,
                    initial_prompt: if cfg.transcription.custom_words.is_empty() {
                        None
                    } else {
                        Some(cfg.transcription.custom_words.join(", "))
                    },
                    ..Default::default()
                };

                whisper_engine
                    .transcribe_samples(audio, Some(params))
                    .map(|result| result.text)
                    .map_err(|e| anyhow::anyhow!("Whisper transcription failed: {}", e))
            }
            #[cfg(all(feature = "whisper-cpu", not(feature = "whisper")))]
            LoadedEngine::Whisper(whisper_engine) => {
                let language = if cfg.transcription.language == "auto" {
                    None
                } else if cfg.transcription.language == "zh-Hans"
                    || cfg.transcription.language == "zh-Hant"
                {
                    Some("zh".to_string())
                } else {
                    Some(cfg.transcription.language.clone())
                };

                let initial_prompt = if cfg.transcription.custom_words.is_empty() {
                    None
                } else {
                    Some(cfg.transcription.custom_words.join(", "))
                };

                let threads = std::thread::available_parallelism()
                    .map(|count| count.get().min(8) as i32)
                    .unwrap_or(4);

                whisper_engine
                    .transcribe(
                        audio,
                        language,
                        cfg.transcription.translate_to_english,
                        initial_prompt,
                        threads,
                    )
                    .map_err(|e| anyhow::anyhow!("Whisper transcription failed: {}", e))
            }
            LoadedEngine::Parakeet(parakeet_engine) => {
                let params = ParakeetInferenceParams {
                    timestamp_granularity: TimestampGranularity::Segment,
                };
                parakeet_engine
                    .transcribe_samples(audio, Some(params))
                    .map(|result| result.text)
                    .map_err(|e| anyhow::anyhow!("Parakeet transcription failed: {}", e))
            }
            LoadedEngine::Moonshine(moonshine_engine) => moonshine_engine
                .transcribe_samples(audio, None)
                .map(|result| result.text)
                .map_err(|e| anyhow::anyhow!("Moonshine transcription failed: {}", e)),
            LoadedEngine::MoonshineStreaming(streaming_engine) => streaming_engine
                .transcribe_samples(audio, None)
                .map(|result| result.text)
                .map_err(|e| anyhow::anyhow!("Moonshine streaming transcription failed: {}", e)),
            LoadedEngine::SenseVoice(sense_voice_engine) => {
                let language = match cfg.transcription.language.as_str() {
                    "zh" | "zh-Hans" | "zh-Hant" => SenseVoiceLanguage::Chinese,
                    "en" => SenseVoiceLanguage::English,
                    "ja" => SenseVoiceLanguage::Japanese,
                    "ko" => SenseVoiceLanguage::Korean,
                    "yue" => SenseVoiceLanguage::Cantonese,
                    _ => SenseVoiceLanguage::Auto,
                };
                let params = SenseVoiceInferenceParams {
                    language,
                    use_itn: true,
                };
                sense_voice_engine
                    .transcribe_samples(audio, Some(params))
                    .map(|result| result.text)
                    .map_err(|e| anyhow::anyhow!("SenseVoice transcription failed: {}", e))
            }
            LoadedEngine::GigaAM(gigaam_engine) => gigaam_engine
                .transcribe_samples(audio, None)
                .map(|result| result.text)
                .map_err(|e| anyhow::anyhow!("GigaAM transcription failed: {}", e)),
            LoadedEngine::IndicConformer(engine) => engine
                .transcribe(audio)
                .map_err(|e| anyhow::anyhow!("IndicConformer transcription failed: {}", e)),
            LoadedEngine::TinyAsr(engine) => engine
                .transcribe(&audio, &cfg.transcription.language)
                .context("TinyASR transcription failed"),
        }
    }

    fn is_whisper_model(&self) -> bool {
        self.current_model
            .as_deref()
            .and_then(|id| self.model_manager.get_model_info(id))
            .is_some_and(|info| info.engine_type == EngineType::Whisper)
    }

    /// Persist the recording and its transcription. Failures are logged and
    /// never propagated — history is a convenience, not part of transcription.
    fn save_history(&self, audio: Vec<f32>, text: &str) {
        let history = self.config.locked().history.clone();
        let saved = HistoryManager::open(&self.data_dir, &history)
            .and_then(|manager| manager.save_transcription(&audio, text));
        if let Err(e) = saved {
            warn!("Failed to save transcription history: {}", e);
        }
    }
}

/// Stored in the history in place of the text when a take could not be
/// transcribed. The recording itself is kept, so it can be tried again with
/// `voicr transcribe --file`.
const FAILED_TEXT: &str = "(transcription failed, recording kept)";

fn unload_engine(engine: &mut LoadedEngine) {
    match engine {
        #[cfg(any(feature = "whisper", feature = "whisper-cpu"))]
        LoadedEngine::Whisper(engine) => engine.unload_model(),
        LoadedEngine::Parakeet(engine) => engine.unload_model(),
        LoadedEngine::Moonshine(engine) => engine.unload_model(),
        LoadedEngine::MoonshineStreaming(engine) => engine.unload_model(),
        LoadedEngine::SenseVoice(engine) => engine.unload_model(),
        LoadedEngine::GigaAM(engine) => engine.unload_model(),
        LoadedEngine::IndicConformer(engine) => engine.unload_model(),
        LoadedEngine::TinyAsr(engine) => engine.unload_model(),
    };
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// Which language's filler words to remove. A word that is a filler in one
/// language can be ordinary in another ("um" in German or Portuguese), so when
/// the spoken language is not known this returns "auto", for which only sounds
/// that are not words anywhere are removed.
fn filler_language(cfg: &Config, model_languages: &[String]) -> String {
    let known = |language: &str| !matches!(language.trim(), "" | "auto");
    let settings = &cfg.transcription;

    if settings.translate_to_english && cfg.cloud.active() {
        "en".to_string()
    } else if known(&settings.app_language) && settings.app_language != "en" {
        settings.app_language.clone()
    } else if let [only] = model_languages {
        // The model decides what comes out, whatever language is configured.
        only.clone()
    } else if known(&settings.language) {
        settings.language.clone()
    } else {
        "auto".to_string()
    }
}

/// Map a Moonshine model id to the architecture variant its ONNX export was
/// built with. The multilingual Tiny models share the same file layout but use
/// different token rates and KV-cache dimensions.
fn moonshine_variant(model_id: &str) -> ModelVariant {
    match model_id {
        "moonshine-tiny" => ModelVariant::Tiny,
        "moonshine-tiny-ar" => ModelVariant::TinyAr,
        "moonshine-tiny-zh" => ModelVariant::TinyZh,
        "moonshine-tiny-ja" => ModelVariant::TinyJa,
        "moonshine-tiny-ko" => ModelVariant::TinyKo,
        "moonshine-tiny-uk" => ModelVariant::TinyUk,
        "moonshine-tiny-vi" => ModelVariant::TinyVi,
        "moonshine-base-es" => ModelVariant::BaseEs,
        _ => ModelVariant::Base,
    }
}

/// Sarvam expects "hi-IN" style codes and rejects anything else. `None` lets it
/// detect the language itself.
fn sarvam_language_code(language: &str) -> Option<String> {
    let base = language.split(['-', '_']).next().unwrap_or("");
    let code = match base.to_ascii_lowercase().as_str() {
        "or" | "od" => "od",
        code @ ("hi" | "bn" | "kn" | "ml" | "mr" | "pa" | "ta" | "te" | "en" | "gu" | "as"
        | "ur" | "ne" | "kok" | "ks" | "sd" | "sa" | "sat" | "mni" | "brx" | "mai"
        | "doi") => return Some(format!("{code}-IN")),
        _ => return None,
    };
    Some(format!("{code}-IN"))
}

fn request_cloud_transcription(cfg: &Config, audio: Vec<f32>) -> Result<String> {
    // Convert audio to WAV bytes
    let mut cursor = std::io::Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec)
            .map_err(|e| anyhow::anyhow!("WAV writer error: {}", e))?;
        for sample in audio {
            let s = (sample * 32768.0).clamp(-32768.0, 32767.0);
            writer
                .write_sample(s as i16)
                .map_err(|e| anyhow::anyhow!("WAV write sample error: {}", e))?;
        }
        writer
            .finalize()
            .map_err(|e| anyhow::anyhow!("WAV finalize error: {}", e))?;
    }
    let wav_bytes = cursor.into_inner();

    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .build()?;
    let file_part = reqwest::blocking::multipart::Part::bytes(wav_bytes)
        .file_name("audio.wav")
        .mime_str("audio/wav")?;

    let resp = match cfg.cloud.provider {
        crate::config::CloudProvider::SarvamAI => {
            let key = cfg
                .cloud
                .sarvam_api_key
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Sarvam AI API key not set"))?;
            let model = if cfg.cloud.model.contains("whisper") || cfg.cloud.model.is_empty() {
                "saaras:v3"
            } else {
                &cfg.cloud.model
            };
            let mode = if cfg.transcription.translate_to_english {
                "translate"
            } else {
                "transcribe"
            };

            let mut form = reqwest::blocking::multipart::Form::new()
                .part("file", file_part)
                .text("model", model.to_string())
                .text("mode", mode.to_string());

            if let Some(code) = sarvam_language_code(&cfg.transcription.language) {
                form = form.text("language_code", code);
            }

            client
                .post("https://api.sarvam.ai/speech-to-text")
                .header("api-subscription-key", key)
                .multipart(form)
                .send()?
        }
        _ => {
            let (api_key, base_url) = match cfg.cloud.provider {
                crate::config::CloudProvider::Groq => {
                    let key = cfg
                        .cloud
                        .groq_api_key
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("Groq API key not set"))?;
                    (key.clone(), "https://api.groq.com/openai/v1".to_string())
                }
                crate::config::CloudProvider::OpenAI => {
                    let key = cfg
                        .cloud
                        .openai_api_key
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("OpenAI API key not set"))?;
                    (key.clone(), "https://api.openai.com/v1".to_string())
                }
                crate::config::CloudProvider::Custom => {
                    let key = cfg
                        .cloud
                        .custom_api_key
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("Custom API key not set"))?;
                    let url = cfg
                        .cloud
                        .custom_base_url
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("Custom Base URL not set"))?;
                    (key.clone(), url.clone())
                }
                crate::config::CloudProvider::SarvamAI => unreachable!(),
            };

            let language = if cfg.transcription.language == "auto" {
                String::new()
            } else if cfg.transcription.language == "zh-Hans"
                || cfg.transcription.language == "zh-Hant"
            {
                "zh".to_string()
            } else {
                cfg.transcription.language.clone()
            };

            let prompt = if cfg.transcription.custom_words.is_empty() {
                String::new()
            } else {
                cfg.transcription.custom_words.join(", ")
            };

            let url = if cfg.transcription.translate_to_english {
                format!("{}/audio/translations", base_url.trim_end_matches('/'))
            } else {
                format!("{}/audio/transcriptions", base_url.trim_end_matches('/'))
            };

            let mut form = reqwest::blocking::multipart::Form::new()
                .part("file", file_part)
                .text("model", cfg.cloud.model.clone())
                .text("response_format", "json");

            if !language.is_empty() && !cfg.transcription.translate_to_english {
                form = form.text("language", language);
            }
            if !prompt.is_empty() {
                form = form.text("prompt", prompt);
            }

            client
                .post(url)
                .bearer_auth(api_key)
                .multipart(form)
                .send()?
        }
    };

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        return Err(anyhow::anyhow!("Cloud API error ({}): {}", status, text));
    }

    #[derive(serde::Deserialize)]
    struct ApiResponse {
        text: Option<String>,
        transcript: Option<String>,
    }

    let api_resp: ApiResponse = resp.json()?;
    Ok(api_resp
        .text
        .or(api_resp.transcript)
        .unwrap_or_default()
        .trim()
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moonshine_variants_are_mapped_by_model_id() {
        assert_eq!(moonshine_variant("moonshine-base"), ModelVariant::Base);
        assert_eq!(moonshine_variant("moonshine-tiny"), ModelVariant::Tiny);
        assert_eq!(moonshine_variant("moonshine-tiny-ar"), ModelVariant::TinyAr);
        assert_eq!(moonshine_variant("moonshine-tiny-zh"), ModelVariant::TinyZh);
        assert_eq!(moonshine_variant("moonshine-tiny-ja"), ModelVariant::TinyJa);
        assert_eq!(moonshine_variant("moonshine-tiny-ko"), ModelVariant::TinyKo);
        assert_eq!(moonshine_variant("moonshine-tiny-uk"), ModelVariant::TinyUk);
        assert_eq!(moonshine_variant("moonshine-tiny-vi"), ModelVariant::TinyVi);
        assert_eq!(moonshine_variant("moonshine-base-es"), ModelVariant::BaseEs);
        assert_eq!(moonshine_variant("some-other-model"), ModelVariant::Base);
    }

    fn worker(data_dir: &std::path::Path, config: Config) -> WorkerState {
        let mut config = config;
        // A non-empty selection keeps ModelManager from saving the real config.
        config.model.selected = "none".to_string();
        let config = Arc::new(Mutex::new(config));
        WorkerState {
            engine: None,
            current_model: None,
            current_model_id: Arc::default(),
            model_loading: Arc::default(),
            model_manager: Arc::new(
                ModelManager::new(data_dir.join("models"), config.clone(), None).unwrap(),
            ),
            config,
            data_dir: data_dir.to_path_buf(),
            status_cb: None,
            last_activity: Instant::now(),
        }
    }

    #[test]
    fn preload_survives_idle_tick() {
        let dir = crate::test_util::TempDir::new("idle");
        let mut config = Config::default();
        config.model.unload_timeout = ModelUnloadTimeout::Min2;
        let mut state = worker(&dir, config);
        let long_ago = Instant::now()
            .checked_sub(Duration::from_secs(130))
            .expect("machine has been up for two minutes");
        state.engine = Some(LoadedEngine::IndicConformer(IndicConformerEngine::new()));
        state.current_model = Some("m".to_string());

        // The key press preloads an already loaded model after a long pause.
        state.last_activity = long_ago;
        state.ensure_loaded_for("m").unwrap();
        state.maybe_unload_idle();
        assert!(state.engine.is_some());

        state.last_activity = long_ago;
        state.maybe_unload_idle();
        assert!(state.engine.is_none());
    }

    #[test]
    fn failed_take_is_kept_in_history() {
        let dir = crate::test_util::TempDir::new("failed-take");
        let mut config = Config::default();
        config.cloud.enabled = true; // no API key, so the request fails
        let history = config.history.clone();
        let mut state = worker(&dir, config);

        assert!(state.transcribe_job(vec![0.1; 1600], None).is_err());

        let manager = HistoryManager::open(&dir, &history).unwrap();
        let entries = manager.search("", 10).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].transcription_text, FAILED_TEXT);
        assert!(dir.join("recordings").join(&entries[0].file_name).exists());
    }

    #[test]
    fn a_failed_load_is_no_longer_loading() {
        let dir = crate::test_util::TempDir::new("load");
        let mut state = worker(&dir, Config::default());
        assert!(state.ensure_loaded_for("no-such-model").is_err());
        assert!(!state.model_loading.load(Ordering::Relaxed));
    }

    #[test]
    fn filler_respects_language() {
        let filter = |language: &str, app: &str, model: &[&str], text: &str| {
            let mut cfg = Config::default();
            cfg.transcription.language = language.to_string();
            cfg.transcription.app_language = app.to_string();
            let model: Vec<String> = model.iter().map(|l| l.to_string()).collect();
            filter_transcription_output(text, &filler_language(&cfg, &model), &None)
        };
        let german = "Wir treffen uns um acht";
        assert_eq!(filter("de", "auto", &["en", "de"], german), german);
        assert_eq!(filter("auto", "auto", &["en", "de"], german), german);
        // "en" was the old default, not a choice.
        assert_eq!(filter("de", "en", &[], german), german);
        assert_eq!(filter("en", "auto", &[], "so um yes"), "so yes");
        assert_eq!(filter("auto", "auto", &["en"], "so um yes"), "so yes");
        assert_eq!(filter("auto", "de", &["en"], "so äh ja"), "so ja");
    }

    #[test]
    fn sarvam_gets_the_codes_it_accepts() {
        let code = |language| sarvam_language_code(language);
        assert_eq!(code("hi").as_deref(), Some("hi-IN"));
        assert_eq!(code("hi-IN").as_deref(), Some("hi-IN"));
        assert_eq!(code("or").as_deref(), Some("od-IN"));
        assert_eq!(code("auto"), None);
        assert_eq!(code("de"), None);
    }
}
