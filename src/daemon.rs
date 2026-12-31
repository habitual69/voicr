//! Voicr daemon – listens on a named pipe (Windows) or Unix socket and processes voice commands.
//!
//! Protocol: newline-delimited JSON.
//!
//! Commands (client → daemon):
//!   {"cmd":"start"}                          Start recording
//!   {"cmd":"stop"}                           Stop recording, transcribe, emit result
//!   {"cmd":"toggle"}                         Start if idle, stop if recording
//!   {"cmd":"cancel"}                         Cancel current recording
//!   {"cmd":"status"}                         Query daemon state
//!   {"cmd":"models"}                         List available models
//!   {"cmd":"set","key":"<k>","value":"<v>"}  Set a config key (e.g. model.selected)
//!   {"cmd":"reload"}                         Re-read the config file
//!   {"cmd":"shutdown"}                       Shut the daemon down gracefully
//!
//! Events (daemon → all connected clients):
//!   {"type":"recording","state":"started"}
//!   {"type":"recording","state":"stopped"}
//!   {"type":"recording","state":"cancelled"}
//!   {"type":"transcribing"}
//!   {"type":"transcription","text":"..."}
//!   {"type":"model_status","status":"loading","model_id":"..."}
//!   {"type":"model_status","status":"loaded","model_id":"...","model_name":"..."}
//!   {"type":"model_status","status":"unloaded"}
//!   {"type":"models","models":[...]}
//!   {"type":"ok","message":"..."}
//!   {"type":"error","message":"..."}
//!   {"type":"status","state":"idle"|"recording"|"transcribing","model":"..."}
//!   {"type":"shutdown"}

use crate::audio_toolkit::sound::{play, Sound};
use crate::config::Config;
use crate::managers::language_id::LanguageIdEngine;
use crate::managers::model::{ModelManager, LID_MODEL_ID};
use crate::managers::transcription::TranscriptionManager;
use crate::microphone::Microphone;
use crate::sync::LockExt;
use anyhow::Result;
use log::{debug, error, info, warn};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc::Sender;
use tokio::sync::Notify;

pub mod ipc;

#[cfg(windows)]
mod badge;
#[cfg(windows)]
mod float;
#[cfg(windows)]
mod menu;
#[cfg(windows)]
mod tray;

// ── Protocol types ─────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct Command {
    cmd: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    value: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Event {
    Recording {
        state: String,
    },
    Transcribing,
    Transcription {
        text: String,
    },
    ModelStatus {
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        model_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        model_name: Option<String>,
    },
    Models {
        models: Vec<crate::managers::model::ModelInfo>,
    },
    Ok {
        message: String,
    },
    Error {
        message: String,
    },
    Status {
        state: String,
        model: String,
    },
    Shutdown,
}

// ── Daemon state ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DaemonState {
    Idle,
    Recording,
    Transcribing,
}

impl DaemonState {
    pub fn as_str(&self) -> &'static str {
        match self {
            DaemonState::Idle => "idle",
            DaemonState::Recording => "recording",
            DaemonState::Transcribing => "transcribing",
        }
    }
}

/// The recording currently in progress, if any.
///
/// State, id and model live under one lock so that every transition is atomic:
/// two callers can never both start, or both stop, the same take.
struct Take {
    state: DaemonState,
    /// Increases with every take, so that work started for one take can tell
    /// whether it is still the current one.
    id: u64,
    /// The model chosen for this take by a profile hotkey, by language
    /// detection, or from the config. The configured model itself is never
    /// changed by a take.
    model: Option<String>,
}

impl Take {
    /// Idle → Recording. `None` if a take is already in progress.
    fn begin(&mut self, model: Option<String>) -> Option<u64> {
        if self.state != DaemonState::Idle {
            return None;
        }
        self.state = DaemonState::Recording;
        self.id += 1;
        self.model = model;
        Some(self.id)
    }

    /// Recording → Transcribing. `None` if nothing is being recorded.
    fn end(&mut self) -> Option<(u64, Option<String>)> {
        if self.state != DaemonState::Recording {
            return None;
        }
        self.state = DaemonState::Transcribing;
        Some((self.id, self.model.take()))
    }

    /// Back to Idle, unless a newer take has begun.
    fn finish(&mut self, id: u64) {
        if self.id == id {
            self.state = DaemonState::Idle;
        }
    }

    /// Change the model of a take, only while it is still being recorded.
    fn set_model(&mut self, id: u64, model: &str) -> bool {
        let is_recording = self.id == id && self.state == DaemonState::Recording;
        if is_recording {
            self.model = Some(model.to_string());
        }
        is_recording
    }
}

/// What happens to the text of a finished take.
#[derive(Clone, Copy, PartialEq)]
enum Delivery {
    /// Paste it into the focused window (hotkey, tray).
    Paste,
    /// Only report it to connected clients and on stdout (socket commands).
    Report,
}

/// Everything the daemon's threads share.
pub struct Daemon {
    pub config: Arc<Mutex<Config>>,
    pub models: Arc<ModelManager>,
    pub transcriber: TranscriptionManager,
    clients: Clients,
    take: Mutex<Take>,
    /// Lock order: `microphone` before `take`, never the other way round.
    microphone: Mutex<Microphone>,
    /// Loaded on first use.
    language_detector: Mutex<LanguageIdEngine>,
    shutdown: Notify,
}

/// Resets the daemon to `Idle` when dropped — including when the transcription
/// thread panics. Without this, a panic could leave the daemon permanently in
/// `Transcribing` and refuse every new recording.
struct FinishOnDrop<'a>(&'a Daemon, u64);

impl Drop for FinishOnDrop<'_> {
    fn drop(&mut self) {
        self.0.take.locked().finish(self.1);
    }
}

// ── Client broadcast infrastructure ───────────────────────────────────────────

/// Connected clients. A client that does not read its events is disconnected
/// once this many are waiting, so it cannot make the daemon grow forever.
const CLIENT_QUEUE: usize = 256;

/// Longest accepted command line.
const MAX_COMMAND_BYTES: u64 = 64 * 1024;

/// A client id and the lines waiting to be sent to it.
type Client = (u64, Sender<String>);

#[derive(Clone, Default)]
struct Clients(Arc<Mutex<Vec<Client>>>);

impl Clients {
    fn add(&self, tx: Sender<String>) -> u64 {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        self.0.locked().push((id, tx));
        id
    }

    fn remove(&self, id: u64) {
        self.0.locked().retain(|(client, _)| *client != id);
    }

    fn broadcast(&self, event: &Event) {
        let line = event.to_line();
        self.0
            .locked()
            .retain(|(_, tx)| tx.try_send(line.clone()).is_ok());
    }
}

impl Event {
    fn to_line(&self) -> String {
        match serde_json::to_string(self) {
            Ok(json) => format!("{}\n", json),
            Err(e) => {
                error!("Failed to serialize event: {}", e);
                String::new()
            }
        }
    }

    fn error(message: impl Into<String>) -> Self {
        Event::Error {
            message: message.into(),
        }
    }

    fn recording(state: &str) -> Self {
        Event::Recording {
            state: state.to_string(),
        }
    }
}

/// Every graceful shutdown arms a short timer that force-exits the process.
///
/// Without this, shutdown signals become a hang: `run_daemon` does complete
/// and log "Daemon shut down", but the `#[tokio::main]` runtime drop then
/// parks forever in its blocking-pool shutdown condvar, because the web UI
/// thread stays parked inside tiny_http's accept loop (which never returns
/// on its own). The 250 ms grace window lets the final broadcast and log
/// lines land; `exit` then always terminates the process.
fn arm_forced_exit() {
    std::thread::Builder::new()
        .name("forced-exit".into())
        .spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(250));
            use std::io::Write as _;
            let _ = std::io::stdout().flush();
            std::process::exit(0);
        })
        .ok();
}

// ── Main daemon entry point ────────────────────────────────────────────────────

pub async fn run_daemon(
    mut endpoint: ipc::Endpoint,
    config: Arc<Mutex<Config>>,
    models: Arc<ModelManager>,
    download_progress: crate::web::DownloadProgressMap,
) -> Result<()> {
    let clients = Clients::default();
    let transcriber = TranscriptionManager::new(
        models.clone(),
        config.clone(),
        Some(status_events(&clients)),
    )?;
    let daemon = Arc::new(Daemon {
        microphone: Mutex::new(Microphone::new(config.clone())),
        config,
        models,
        transcriber,
        clients,
        take: Mutex::new(Take {
            state: DaemonState::Idle,
            id: 0,
            model: None,
        }),
        language_detector: Mutex::new(LanguageIdEngine::new()),
        shutdown: Notify::new(),
    });

    // Ctrl+C / SIGTERM
    {
        let daemon = daemon.clone();
        ctrlc::set_handler(move || {
            info!("Shutdown signal received");
            daemon.shut_down();
        })
        .ok();
    }

    daemon.preload_model();

    let settings = daemon.config.locked().clone();

    // Local config web UI (127.0.0.1 only)
    if settings.web.enabled {
        crate::web::spawn(
            daemon.clone(),
            download_progress,
            tokio::runtime::Handle::current(),
            settings.web.port,
        );
    }

    // Pre-open the microphone so the first hotkey press is instant. In the
    // background: a slow audio driver must not hold up the rest.
    {
        let daemon = daemon.clone();
        std::thread::spawn(move || {
            if let Err(e) = daemon.microphone.locked().warm_up() {
                warn!("{} (will try again on the first recording)", e);
            }
        });
    }

    start_hotkeys(&daemon, &settings);

    #[cfg(windows)]
    {
        if settings.tray.enabled {
            tray::spawn(daemon.clone());
        }
        if settings.float.enabled {
            float::spawn(daemon.clone());
        }
    }
    #[cfg(not(windows))]
    if settings.tray.enabled || settings.float.enabled {
        info!("Desktop status icons are currently Windows-only; use the Web UI on this platform");
    }

    info!("Daemon ready");
    loop {
        let connection = tokio::select! {
            result = endpoint.accept() => result,
            _ = daemon.shutdown.notified() => break,
        };
        match connection {
            Ok(stream) => {
                tokio::spawn(handle_client(daemon.clone(), stream));
            }
            Err(e) => {
                error!("Could not accept a client: {}", e);
                // E.g. out of file handles; do not spin until that passes.
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }

    Ok(())
}

/// Forward model status changes to all connected clients.
fn status_events(clients: &Clients) -> crate::managers::transcription::StatusCallback {
    use crate::managers::transcription::ModelStatus;
    let clients = clients.clone();
    Arc::new(move |status| {
        let (status, model_id, model_name) = match status {
            ModelStatus::Loading { model_id } => ("loading", Some(model_id), None),
            ModelStatus::Loaded {
                model_id,
                model_name,
            } => ("loaded", Some(model_id), Some(model_name)),
            ModelStatus::Unloaded => ("unloaded", None, None),
            ModelStatus::Error { message, .. } => {
                clients.broadcast(&Event::Error { message });
                return;
            }
        };
        clients.broadcast(&Event::ModelStatus {
            status: status.to_string(),
            model_id,
            model_name,
        });
    })
}

fn start_hotkeys(daemon: &Arc<Daemon>, settings: &Config) {
    let combo = &settings.hotkey.combo;
    let main = match crate::hotkey::parse_combo(combo) {
        Ok(hotkey) => hotkey,
        Err(e) => {
            warn!("Hotkeys disabled, invalid hotkey.combo: {}", e);
            return;
        }
    };
    let bindings = crate::hotkey::build_bindings(main, &settings.hotkey.profiles);
    let profile_count = bindings.len() - 1;

    let (tx, rx) = std::sync::mpsc::channel();
    if crate::hotkey::spawn_listener(bindings, tx) {
        info!(
            "Hotkey [{}] active (hold-to-talk), {} language profile(s)",
            combo, profile_count
        );
    } else {
        warn!(
            "Hotkey [{}] not available — use socket commands instead",
            combo
        );
    }

    let daemon = daemon.clone();
    std::thread::spawn(move || {
        for signal in rx {
            if signal.start {
                daemon.start_recording(signal.model);
            } else {
                daemon.stop_recording(Delivery::Paste);
            }
        }
    });
}

// ── Per-client handler ────────────────────────────────────────────────────────

async fn handle_client<S>(daemon: Arc<Daemon>, stream: S)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + 'static,
{
    let (read_half, mut write_half) = tokio::io::split(stream);

    // Carries both broadcasts and direct responses to this client.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(CLIENT_QUEUE);
    let client_id = daemon.clients.add(tx.clone());

    tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            let write = write_half.write_all(line.as_bytes());
            match tokio::time::timeout(Duration::from_secs(10), write).await {
                Ok(Ok(())) => {}
                _ => break, // gone, or not reading
            }
        }
    });

    let mut reader = tokio::io::BufReader::new(read_half);
    let mut line = String::new();
    loop {
        line.clear();
        let mut limited = (&mut reader).take(MAX_COMMAND_BYTES);
        let read = tokio::select! {
            read = limited.read_line(&mut line) => read,
            _ = tx.closed() => break,
        };
        match read {
            Ok(0) | Err(_) => break,
            Ok(n) if n as u64 == MAX_COMMAND_BYTES && !line.ends_with('\n') => {
                let _ = tx.try_send(Event::error("Command too long").to_line());
                break;
            }
            Ok(_) => {}
        }
        if line.trim().is_empty() {
            continue;
        }

        let response = match serde_json::from_str::<Command>(&line) {
            Ok(command) => {
                debug!("Received command: {}", command.cmd);
                // Commands may wait for the audio device or the disk.
                let daemon = daemon.clone();
                tokio::task::spawn_blocking(move || daemon.run_command(command))
                    .await
                    .unwrap_or_else(|_| Some(Event::error("Internal error")))
            }
            Err(e) => Some(Event::error(format!("Invalid command JSON: {}", e))),
        };
        if let Some(event) = response {
            let _ = tx.try_send(event.to_line());
        }
    }

    daemon.clients.remove(client_id);
}

impl Daemon {
    /// Run a client's command. Returns the event meant for that client alone;
    /// everything that concerns all clients is broadcast.
    fn run_command(self: &Arc<Self>, command: Command) -> Option<Event> {
        match command.cmd.as_str() {
            "start" => self.start_recording(None),
            "stop" => self.stop_recording(Delivery::Report),
            "toggle" => match self.state() {
                DaemonState::Idle => self.start_recording(None),
                DaemonState::Recording => self.stop_recording(Delivery::Report),
                DaemonState::Transcribing => self
                    .clients
                    .broadcast(&Event::error("Already transcribing, please wait")),
            },
            "cancel" => self.cancel_recording(),
            "status" => {
                return Some(Event::Status {
                    state: self.state().as_str().to_string(),
                    model: self.transcriber.get_current_model().unwrap_or_default(),
                })
            }
            "models" => {
                return Some(Event::Models {
                    models: self.models.get_available_models(),
                })
            }
            "set" => return Some(self.set_config_value(&command.key, &command.value)),
            "reload" => return Some(self.reload_config()),
            "shutdown" => self.shut_down(),
            unknown => self
                .clients
                .broadcast(&Event::error(format!("Unknown command: {}", unknown))),
        }
        None
    }

    fn set_config_value(&self, key: &str, value: &str) -> Event {
        if key.is_empty() {
            return Event::error("set requires \"key\" and \"value\" fields");
        }
        let result = crate::config::update_config(&self.config, |config| {
            crate::config::set_config_key(config, key, value)?;
            config.validate()
        });
        match result {
            Ok(_) => {
                if key == "model.selected" {
                    self.preload_model();
                }
                Event::Ok {
                    message: format!("Set {} = {}", key, value),
                }
            }
            Err(e) => Event::error(format!("Failed to set {}: {}", key, e)),
        }
    }

    /// Pick up changes another voicr process made to the config file.
    fn reload_config(&self) -> Event {
        match crate::config::load_config() {
            Ok(mut fresh) => {
                let model_changed = {
                    let mut config = self.config.locked();
                    fresh.cloud.session_override = config.cloud.session_override;
                    let changed = fresh.model.selected != config.model.selected;
                    *config = fresh;
                    changed
                };
                if model_changed {
                    self.preload_model();
                }
                Event::Ok {
                    message: "Config reloaded".to_string(),
                }
            }
            Err(e) => Event::error(e.to_string()),
        }
    }

    // ── State ─────────────────────────────────────────────────────────────────

    pub fn state(&self) -> DaemonState {
        self.take.locked().state
    }

    /// Load the configured model in the background, so that the next take does
    /// not have to wait for it.
    pub fn preload_model(&self) {
        let transcriber = self.transcriber.clone();
        let clients = self.clients.clone();
        std::thread::spawn(move || {
            if let Err(e) = transcriber.ensure_model_loaded() {
                error!("Failed to load model: {}", e);
                clients.broadcast(&Event::error(format!("Model load failed: {}", e)));
            }
        });
    }

    fn shut_down(&self) {
        self.clients.broadcast(&Event::Shutdown);
        self.shutdown.notify_one();
        arm_forced_exit();
    }

    // ── Recording ─────────────────────────────────────────────────────────────

    /// Start a take, optionally with a model used for this take only.
    fn start_recording(self: &Arc<Self>, model: Option<String>) {
        let model = self.models.model_for_take(model.as_deref());

        // Held until the microphone runs: a stop or cancel arriving meanwhile
        // waits here instead of finding nothing to stop.
        let mut microphone = self.microphone.locked();
        let Some(id) = self.take.locked().begin(model.clone()) else {
            self.clients
                .broadcast(&Event::error("Already recording or transcribing"));
            return;
        };
        if let Err(message) = microphone.start() {
            self.take.locked().finish(id);
            drop(microphone);
            error!("{}", message);
            self.clients.broadcast(&Event::Error { message });
            return;
        }
        drop(microphone);

        play(Sound::RecordStart);
        self.clients.broadcast(&Event::recording("started"));
        info!("Recording started");

        // Load the model while the user speaks. Costs nothing if it already is.
        if let Some(model) = model {
            let transcriber = self.transcriber.clone();
            std::thread::spawn(move || {
                if let Err(e) = transcriber.load_model(&model) {
                    warn!("Failed to preload {}: {}", model, e);
                }
            });
        }
        self.spawn_language_routing(id);
    }

    fn cancel_recording(&self) {
        let mut microphone = self.microphone.locked();
        let cancelled = self.take.locked().end();
        if let Some((id, _)) = cancelled {
            let _ = microphone.stop();
            self.take.locked().finish(id);
            self.clients.broadcast(&Event::recording("cancelled"));
        }
    }

    /// End the take, then transcribe it in the background.
    fn stop_recording(self: &Arc<Self>, delivery: Delivery) {
        let Some((id, model)) = self.take.locked().end() else {
            // Releasing the hotkey after a failed start is not an error.
            if delivery == Delivery::Report {
                self.clients
                    .broadcast(&Event::error("Not currently recording"));
            }
            return;
        };
        // The stream stays open, so the next take starts instantly.
        let audio = self.microphone.locked().stop();
        play(Sound::RecordStop);
        self.clients.broadcast(&Event::recording("stopped"));

        let audio = match audio {
            Ok(audio) => audio,
            Err(message) => {
                self.take.locked().finish(id);
                error!("{}", message);
                self.clients.broadcast(&Event::Error { message });
                return;
            }
        };
        if audio.is_empty() && delivery == Delivery::Paste {
            info!("No audio captured");
            self.take.locked().finish(id);
            return;
        }

        self.clients.broadcast(&Event::Transcribing);
        let daemon = self.clone();
        std::thread::spawn(move || {
            let _finish = FinishOnDrop(&daemon, id);
            daemon.transcribe_and_deliver(audio, model, delivery);
        });
    }

    fn transcribe_and_deliver(&self, audio: Vec<f32>, model: Option<String>, delivery: Delivery) {
        info!("Transcribing {:.1}s of audio", audio.len() as f64 / 16000.0);
        let text = match self.transcriber.transcribe_with_model(audio, model) {
            Ok(text) => text,
            Err(e) => {
                error!("Transcription failed: {:#}", e);
                self.clients
                    .broadcast(&Event::error(format!("Transcription failed: {}", e)));
                return;
            }
        };
        if text.trim().is_empty() && delivery == Delivery::Paste {
            info!("Nothing was recognized");
            return;
        }
        self.clients
            .broadcast(&Event::Transcription { text: text.clone() });

        let output = self.config.locked().output.clone();
        match crate::output::deliver(&output, &text) {
            Ok(true) => {}
            // The background daemon has no stdout, so this reaches a terminal
            // or a pipe, never the log.
            Ok(false) if delivery == Delivery::Report => println!("{}", text),
            Ok(false) => {
                // Give the user time to let go of the hotkey's modifiers.
                std::thread::sleep(Duration::from_millis(200));
                match crate::hotkey::paste_text(&text, output.append_trailing_space) {
                    Ok(()) => info!("Pasted"),
                    Err(e) => error!("Paste failed: {}", e),
                }
            }
            Err(e) => {
                error!("Could not deliver the transcript: {:#}", e);
                self.clients.broadcast(&Event::error(format!("{:#}", e)));
            }
        }
    }

    // ── Automatic language routing ────────────────────────────────────────────

    /// Watch the take in progress and switch it to the IndicConformer model of
    /// the language being spoken, if auto-routing is on and usable.
    fn spawn_language_routing(self: &Arc<Self>, id: u64) {
        let enabled = {
            let config = self.config.locked();
            config.transcription.auto_route && !config.cloud.active()
        };
        let detector_ready = self.models.get_lid_model().is_some_and(|m| m.is_downloaded);
        if !enabled || !detector_ready || !self.models.has_downloaded_indic_model() {
            return;
        }
        let daemon = self.clone();
        let _ = std::thread::Builder::new()
            .name("lid-route".into())
            .spawn(move || {
                if let Err(e) = daemon.route_language(id) {
                    warn!("Language detection failed: {}", e);
                }
            });
    }

    /// Up to three attempts from about 1.5 s of speech on. A confident match
    /// switches the model while the recording continues, so the model load is
    /// hidden behind the rest of the utterance. Low confidence changes nothing.
    fn route_language(&self, id: u64) -> Result<()> {
        const MIN_SAMPLES: usize = 24_000;
        let model_dir = self.models.get_model_path(LID_MODEL_ID)?;

        let mut attempts = 0;
        while attempts < 3 {
            std::thread::sleep(Duration::from_millis(350));
            {
                let take = self.take.locked();
                if take.id != id || take.state != DaemonState::Recording {
                    return Ok(());
                }
            }
            let audio = self.microphone.locked().snapshot().unwrap_or_default();
            if audio.len() < MIN_SAMPLES {
                continue;
            }
            attempts += 1;

            let scores = {
                let mut detector = self.language_detector.locked();
                if !detector.is_loaded() {
                    detector.load_model(&model_dir)?;
                    info!("Language detector loaded");
                }
                detector.detect(&audio)?
            };
            let Some((code, probability)) = scores.first() else {
                return Ok(());
            };
            info!("LID: {} ({:.0}%)", code, probability * 100.0);

            let threshold = self.config.locked().transcription.lid_threshold;
            if *probability < threshold.clamp(0.0, 1.0) {
                continue;
            }
            let model = format!("indicconformer-120m-{}", code);
            let is_downloaded = self
                .models
                .get_model_info(&model)
                .is_some_and(|m| m.is_downloaded);
            // Too late once the key is released: that take already has its model.
            if is_downloaded && self.take.locked().set_model(id, &model) {
                info!("LID: using {} for this take", model);
                self.transcriber.load_model(&model)?;
            }
            return Ok(());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> Take {
        Take {
            state: DaemonState::Idle,
            id: 0,
            model: None,
        }
    }

    #[test]
    fn a_take_can_only_be_started_and_stopped_once() {
        let mut take = idle();
        assert!(take.end().is_none());
        let id = take.begin(None).unwrap();
        assert!(take.begin(None).is_none());
        assert!(take.set_model(id, "m"));
        assert_eq!(take.end(), Some((id, Some("m".to_string()))));
        assert!(take.end().is_none());
        assert!(take.begin(None).is_none(), "still transcribing");
        take.finish(id);
        assert!(take.state == DaemonState::Idle);
    }

    #[test]
    fn late_language_detection_does_not_touch_other_takes() {
        let mut take = idle();
        let first = take.begin(None).unwrap();
        take.end();
        assert!(!take.set_model(first, "late"));
        take.finish(first);

        let second = take.begin(None).unwrap();
        assert!(!take.set_model(first, "late"));
        take.finish(first);
        assert!(take.state == DaemonState::Recording);
        assert_eq!(take.end(), Some((second, None)));
    }

    #[test]
    fn clients_that_do_not_read_are_dropped() {
        let clients = Clients::default();
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        clients.add(tx);
        for _ in 0..3 {
            clients.broadcast(&Event::Transcribing);
        }
        assert!(clients.0.locked().is_empty());
        assert_eq!(rx.try_recv().unwrap(), "{\"type\":\"transcribing\"}\n");
    }
}
