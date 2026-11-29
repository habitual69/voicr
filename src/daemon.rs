/// Voicr daemon – listens on a named pipe (Windows) or Unix socket and processes voice commands.
///
/// Protocol: newline-delimited JSON.
///
/// Commands (client → daemon):
///   {"cmd":"start"}                          Start recording
///   {"cmd":"stop"}                           Stop recording, transcribe, emit result
///   {"cmd":"toggle"}                         Start if idle, stop if recording
///   {"cmd":"cancel"}                         Cancel current recording
///   {"cmd":"status"}                         Query daemon state
///   {"cmd":"models"}                         List available models
///   {"cmd":"set","key":"<k>","value":"<v>"}  Set a config key (e.g. model.selected)
///   {"cmd":"shutdown"}                       Shut the daemon down gracefully
///
/// Events (daemon → all connected clients):
///   {"type":"recording","state":"started"}
///   {"type":"recording","state":"stopped"}
///   {"type":"transcribing"}
///   {"type":"transcription","text":"..."}
///   {"type":"model_status","status":"loading","model_id":"..."}
///   {"type":"model_status","status":"loaded","model_id":"...","model_name":"..."}
///   {"type":"model_status","status":"unloaded"}
///   {"type":"models","models":[...]}
///   {"type":"ok","message":"..."}
///   {"type":"error","message":"..."}
///   {"type":"status","state":"idle"|"recording"|"transcribing","model":"..."}
///   {"type":"shutdown"}
use crate::audio_toolkit::AudioRecorder;
use crate::config::Config;
use crate::managers::model::ModelManager;
use crate::managers::transcription::TranscriptionManager;
use anyhow::Result;
use log::{debug, error, info, warn};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::Notify;

#[cfg(windows)]
mod badge;
#[cfg(windows)]
mod float;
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

#[derive(Clone, PartialEq)]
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

/// Resets the daemon to `Idle` when dropped — including when the transcription
/// thread panics. Without this, a panic could leave the daemon permanently in
/// `Transcribing` and refuse every new recording.
struct StateResetGuard(Arc<Mutex<DaemonState>>);

impl Drop for StateResetGuard {
    fn drop(&mut self) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *state = DaemonState::Idle;
    }
}

// ── Client broadcast infrastructure ───────────────────────────────────────────

static CLIENT_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Each entry is (client_id, sender). broadcast() retains only live senders.
type Clients = Arc<Mutex<Vec<(u64, UnboundedSender<String>)>>>;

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

fn broadcast(clients: &Clients, event: &Event) {
    let json = match serde_json::to_string(event) {
        Ok(j) => format!("{}\n", j),
        Err(e) => {
            error!("Failed to serialize event: {}", e);
            return;
        }
    };
    let mut list = clients.lock().unwrap();
    list.retain(|(_, tx)| tx.send(json.clone()).is_ok());
}

// ── Main daemon entry point ────────────────────────────────────────────────────

pub async fn run_daemon(
    socket_path: PathBuf,
    config: Arc<Mutex<Config>>,
    model_manager: Arc<ModelManager>,
    download_progress: crate::web::DownloadProgressMap,
) -> Result<()> {
    let clients: Clients = Arc::new(Mutex::new(Vec::new()));
    let shutdown_flag = Arc::new(AtomicBool::new(false));
    let shutdown_notify = Arc::new(Notify::new());

    // Build status callback that broadcasts model events to all clients
    let clients_for_status = clients.clone();
    let status_cb: crate::managers::transcription::StatusCallback = Arc::new(move |status| {
        use crate::managers::transcription::ModelStatus;
        let event = match status {
            ModelStatus::Loading { model_id } => Event::ModelStatus {
                status: "loading".to_string(),
                model_id: Some(model_id),
                model_name: None,
            },
            ModelStatus::Loaded {
                model_id,
                model_name,
            } => Event::ModelStatus {
                status: "loaded".to_string(),
                model_id: Some(model_id),
                model_name: Some(model_name),
            },
            ModelStatus::Unloaded => Event::ModelStatus {
                status: "unloaded".to_string(),
                model_id: None,
                model_name: None,
            },
            ModelStatus::Error { message, .. } => Event::Error { message },
        };
        broadcast(&clients_for_status, &event);
    });

    let transcription_manager = Arc::new(TranscriptionManager::new(
        model_manager.clone(),
        config.clone(),
        Some(status_cb),
    )?);

    // Lazily-loaded VoxLingua107 detector for auto language routing.
    let lid_engine = Arc::new(Mutex::new(
        crate::managers::language_id::LanguageIdEngine::new(),
    ));

    // Model override for the take currently being recorded. Profile hotkeys
    // and auto-routing write here; the configured `model.selected` is never
    // mutated, so the default hotkey always returns to the primary model.
    let take_model: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    // Shared with the web server so /api/status can report the live state.
    let state = Arc::new(Mutex::new(DaemonState::Idle));

    // Load model at startup
    {
        let tm = transcription_manager.clone();
        let clients_clone = clients.clone();
        std::thread::spawn(move || {
            if let Err(e) = tm.ensure_model_loaded() {
                broadcast(
                    &clients_clone,
                    &Event::Error {
                        message: format!("Model load failed: {}", e),
                    },
                );
                error!("Failed to load model: {}", e);
            }
        });
    }

    // Start the local config web UI (127.0.0.1 only)
    {
        let (web_enabled, web_port) = {
            let cfg = config.lock().unwrap();
            (cfg.web.enabled, cfg.web.port)
        };
        if web_enabled {
            let runtime_handle = tokio::runtime::Handle::current();
            let download_errors: crate::web::DownloadErrorMap =
                Arc::new(Mutex::new(std::collections::HashMap::new()));
            crate::web::spawn(
                config.clone(),
                model_manager.clone(),
                transcription_manager.clone(),
                state.clone(),
                download_progress,
                download_errors,
                runtime_handle,
                web_port,
            );
        }
    }

    // Set up Ctrl+C / SIGTERM to shutdown gracefully
    let shutdown_clone = shutdown_flag.clone();
    let notify_clone = shutdown_notify.clone();
    ctrlc::set_handler(move || {
        info!("Shutdown signal received");
        shutdown_clone.store(true, Ordering::Relaxed);
        notify_clone.notify_one();
        arm_forced_exit();
    })
    .ok();

    let recorder: Arc<Mutex<Option<AudioRecorder>>> = Arc::new(Mutex::new(None));
    // Pre-open the microphone so the first hotkey press is instant. The
    // consumer thread keeps a 300 ms pre-roll of idle audio, so the first
    // phonemes spoken right after the key press are not clipped.
    match open_recorder(&config) {
        Ok(rec) => {
            *recorder.lock().unwrap() = Some(rec);
            info!("Microphone warm (pre-rolled 300 ms)");
        }
        Err(message) => warn!(
            "Could not pre-open microphone: {} (will open on first recording)",
            message
        ),
    }

    // ── Spawn hotkey listeners for hold-to-talk ────────────────────────────────
    {
        let (combo_str, profiles) = {
            let cfg = config.lock().unwrap();
            (cfg.hotkey.combo.clone(), cfg.hotkey.profiles.clone())
        };
        let clients_hk = clients.clone();
        let state_hk = state.clone();
        let recorder_hk = recorder.clone();
        let tm_hk = transcription_manager.clone();
        let mm_hk = model_manager.clone();
        let lid_hk = lid_engine.clone();
        let take_model_hk = take_model.clone();
        let config_hk = config.clone();

        let (tx, rx) = std::sync::mpsc::channel::<crate::hotkey::HotkeySignal>();

        // Build all bindings first. rdev has one global callback, so every
        // combo must be registered in a single listener; separate rdev
        // listeners silently replaced each other and broke the main hotkey.
        let mut bindings: Vec<crate::hotkey::HotkeyBinding> = Vec::new();
        let mut seen = std::collections::HashSet::new();

        let main_hotkey = match crate::hotkey::parse_combo(&combo_str) {
            Ok(hotkey) => {
                seen.insert(combo_str.trim().to_lowercase().replace(' ', ""));
                bindings.push(crate::hotkey::HotkeyBinding {
                    hotkey,
                    model: None,
                });
                true
            }
            Err(e) => {
                warn!("Invalid hotkey combo '{}': {}", combo_str, e);
                false
            }
        };

        for profile in &profiles {
            if profile.combo.trim().is_empty() || profile.model.trim().is_empty() {
                continue;
            }
            let Ok(profile_hotkey) = crate::hotkey::parse_combo(&profile.combo) else {
                warn!("Invalid profile hotkey '{}', skipping", profile.combo);
                continue;
            };
            let combo_key = profile.combo.trim().to_lowercase().replace(' ', "");
            if !seen.insert(combo_key) {
                warn!(
                    "Profile hotkey '{}' duplicates another binding — ignored",
                    profile.combo
                );
                continue;
            }
            bindings.push(crate::hotkey::HotkeyBinding {
                hotkey: profile_hotkey,
                model: Some(profile.model.clone()),
            });
        }

        #[cfg(target_os = "linux")]
        {
            let mut failed = Vec::new();
            for binding in &bindings {
                if !crate::hotkey::spawn_evdev_listener_pub(
                    &binding.hotkey,
                    tx.clone(),
                    binding.model.clone(),
                ) {
                    failed.push(binding.clone());
                }
            }
            if !failed.is_empty()
                && crate::hotkey::detect_display_server() == crate::hotkey::DisplayServer::X11
            {
                crate::hotkey::spawn_rdev_listeners(failed, tx.clone());
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            crate::hotkey::spawn_rdev_listeners(bindings.clone(), tx.clone());
        }

        if main_hotkey {
            info!("Hotkey [{}] active (hold-to-talk)", combo_str);
        } else {
            warn!(
                "Hotkey [{}] not available — use socket commands instead",
                combo_str
            );
        }

        for binding in bindings.iter().skip(1) {
            let model = binding.model.as_deref().unwrap_or("?");
            info!("Profile hotkey active → {}", model);
        }

        // Process hotkey signals in a background thread
        std::thread::spawn(move || {
            for signal in rx {
                if signal.start {
                    // Profile takes record with their model, but do not change
                    // the configured selection: the main hotkey must keep
                    // using the primary model.
                    do_start_recording(
                        &clients_hk,
                        &state_hk,
                        &recorder_hk,
                        &config_hk,
                        &tm_hk,
                        &mm_hk,
                        &lid_hk,
                        &take_model_hk,
                        signal.model.clone(),
                    );
                } else {
                    // Key released → stop + transcribe + paste
                    do_stop_transcribe_paste(
                        &clients_hk,
                        &state_hk,
                        &recorder_hk,
                        &tm_hk,
                        &config_hk,
                        &take_model_hk,
                    );
                }
            }
        });
    }

    // ── Windows tray icon + floating desktop badge ─────────────────────────────
    #[cfg(windows)]
    {
        let (tray_enabled, float_enabled) = {
            let cfg = config.lock().unwrap();
            (cfg.tray.enabled, cfg.float.enabled)
        };
        if tray_enabled || float_enabled {
            let handles = tray::TrayHandles {
                clients: clients.clone(),
                state: state.clone(),
                recorder: recorder.clone(),
                config: config.clone(),
                tm: transcription_manager.clone(),
                mm: model_manager.clone(),
                lid: lid_engine.clone(),
                take_model: take_model.clone(),
                shutdown_flag: shutdown_flag.clone(),
                shutdown_notify: shutdown_notify.clone(),
            };
            if tray_enabled {
                tray::spawn(handles.clone());
            }
            if float_enabled {
                float::spawn(handles);
            }
        }
    }

    #[cfg(not(windows))]
    {
        let (tray_enabled, float_enabled) = {
            let cfg = config.lock().unwrap();
            (cfg.tray.enabled, cfg.float.enabled)
        };
        if tray_enabled || float_enabled {
            info!(
                "Desktop status icons are currently Windows-only; use the Web UI on this platform"
            );
        }
    }

    // ── Platform-specific IPC accept loop ──────────────────────────────────────

    #[cfg(unix)]
    {
        // Remove stale socket file
        if socket_path.exists() {
            std::fs::remove_file(&socket_path)?;
        }
        let listener = tokio::net::UnixListener::bind(&socket_path)?;
        // Only the owning user may send commands or read broadcast
        // transcriptions. The parent directory is created 0700 by
        // `paths::ensure_dirs`, and the socket itself is 0600.
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) =
                std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600))
            {
                warn!("Could not restrict control socket permissions: {}", e);
            }
        }
        info!("Daemon listening on {:?}", socket_path);

        loop {
            let conn = tokio::select! {
                result = listener.accept() => match result {
                    Ok((stream, _)) => stream,
                    Err(e) => { error!("Accept error: {}", e); continue; }
                },
                _ = shutdown_notify.notified() => break,
            };

            let clients_c = clients.clone();
            let state_c = state.clone();
            let tm_c = transcription_manager.clone();
            let mm_c = model_manager.clone();
            let config_c = config.clone();
            let recorder_c = recorder.clone();
            let lid_c = lid_engine.clone();
            let take_model_c = take_model.clone();
            let notify_c = shutdown_notify.clone();
            let flag_c = shutdown_flag.clone();

            tokio::spawn(handle_client(
                conn,
                clients_c,
                state_c,
                tm_c,
                mm_c,
                config_c,
                recorder_c,
                lid_c,
                take_model_c,
                notify_c,
                flag_c,
            ));
        }

        let _ = std::fs::remove_file(&socket_path);
    }

    #[cfg(windows)]
    {
        use std::mem;
        use tokio::net::windows::named_pipe::ServerOptions;

        let pipe_name = socket_path.to_string_lossy().into_owned();
        info!("Daemon listening on {}", pipe_name);

        let mut server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&pipe_name)?;

        loop {
            let did_connect = tokio::select! {
                result = server.connect() => match result {
                    Ok(()) => true,
                    Err(e) => { error!("Pipe accept error: {}", e); break; }
                },
                _ = shutdown_notify.notified() => false,
            };

            if !did_connect {
                break;
            }

            // Create next server instance before handing off the connected one
            let next = match ServerOptions::new().create(&pipe_name) {
                Ok(s) => s,
                Err(e) => {
                    error!("Failed to create next pipe instance: {}", e);
                    break;
                }
            };
            let connected = mem::replace(&mut server, next);

            if shutdown_flag.load(Ordering::Relaxed) {
                break;
            }

            let clients_c = clients.clone();
            let state_c = state.clone();
            let tm_c = transcription_manager.clone();
            let mm_c = model_manager.clone();
            let config_c = config.clone();
            let recorder_c = recorder.clone();
            let lid_c = lid_engine.clone();
            let take_model_c = take_model.clone();
            let notify_c = shutdown_notify.clone();
            let flag_c = shutdown_flag.clone();

            tokio::spawn(handle_client(
                connected,
                clients_c,
                state_c,
                tm_c,
                mm_c,
                config_c,
                recorder_c,
                lid_c,
                take_model_c,
                notify_c,
                flag_c,
            ));
        }
    }

    broadcast(&clients, &Event::Shutdown);
    info!("Daemon shut down");
    Ok(())
}

// ── Per-client handler ────────────────────────────────────────────────────────

// The connection handler needs the shared daemon handles; grouping them into a
// struct would obscure the call sites more than it helps.
#[allow(clippy::too_many_arguments)]
async fn handle_client<S>(
    stream: S,
    clients: Clients,
    state: Arc<Mutex<DaemonState>>,
    transcription_manager: Arc<TranscriptionManager>,
    model_manager: Arc<ModelManager>,
    config: Arc<Mutex<Config>>,
    recorder: Arc<Mutex<Option<AudioRecorder>>>,
    lid_engine: Arc<Mutex<crate::managers::language_id::LanguageIdEngine>>,
    take_model: Arc<Mutex<Option<String>>>,
    shutdown_notify: Arc<Notify>,
    shutdown_flag: Arc<AtomicBool>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (read_half, mut write_half) = tokio::io::split(stream);

    // Channel used both for broadcast messages and direct responses to this client
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let client_id = CLIENT_COUNTER.fetch_add(1, Ordering::Relaxed);
    clients.lock().unwrap().push((client_id, tx.clone()));

    // Writer task: drains the channel and writes to the stream
    tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if write_half.write_all(msg.as_bytes()).await.is_err() {
                break;
            }
        }
    });

    // Reader loop
    let mut reader = tokio::io::BufReader::new(read_half);
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) => break, // EOF — client disconnected
            Err(_) => break,
            Ok(_) => {}
        }

        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            continue;
        }

        let cmd: Command = match serde_json::from_str(trimmed) {
            Ok(c) => c,
            Err(e) => {
                let event = Event::Error {
                    message: format!("Invalid command JSON: {}", e),
                };
                let json = serde_json::to_string(&event).unwrap_or_default();
                let _ = tx.send(format!("{}\n", json));
                continue;
            }
        };

        debug!("Received command: {}", cmd.cmd);

        match cmd.cmd.as_str() {
            "start" => {
                do_start_recording(
                    &clients,
                    &state,
                    &recorder,
                    &config,
                    &transcription_manager,
                    &model_manager,
                    &lid_engine,
                    &take_model,
                    None,
                );
            }
            "stop" => {
                do_stop_and_transcribe(
                    &clients,
                    &state,
                    &recorder,
                    &transcription_manager,
                    &config,
                    &take_model,
                );
            }
            "toggle" => {
                let current = state.lock().unwrap().clone();
                match current {
                    DaemonState::Idle => do_start_recording(
                        &clients,
                        &state,
                        &recorder,
                        &config,
                        &transcription_manager,
                        &model_manager,
                        &lid_engine,
                        &take_model,
                        None,
                    ),
                    DaemonState::Recording => do_stop_and_transcribe(
                        &clients,
                        &state,
                        &recorder,
                        &transcription_manager,
                        &config,
                        &take_model,
                    ),
                    DaemonState::Transcribing => {
                        broadcast(
                            &clients,
                            &Event::Error {
                                message: "Already transcribing, please wait".to_string(),
                            },
                        );
                    }
                }
            }
            "cancel" => {
                let current = state.lock().unwrap().clone();
                if current == DaemonState::Recording {
                    let rec = recorder.lock().unwrap();
                    if let Some(r) = rec.as_ref() {
                        let _ = r.stop();
                    }
                    *take_model.lock().unwrap() = None;
                    *state.lock().unwrap() = DaemonState::Idle;
                    broadcast(
                        &clients,
                        &Event::Recording {
                            state: "cancelled".to_string(),
                        },
                    );
                }
            }
            "status" => {
                let current = state.lock().unwrap().clone();
                let model = transcription_manager
                    .get_current_model()
                    .unwrap_or_default();
                let state_str = match current {
                    DaemonState::Idle => "idle",
                    DaemonState::Recording => "recording",
                    DaemonState::Transcribing => "transcribing",
                };
                let event = Event::Status {
                    state: state_str.to_string(),
                    model,
                };
                let json = serde_json::to_string(&event).unwrap_or_default();
                let _ = tx.send(format!("{}\n", json));
            }
            "models" => {
                let models = model_manager.get_available_models();
                let event = Event::Models { models };
                let json = serde_json::to_string(&event).unwrap_or_default();
                let _ = tx.send(format!("{}\n", json));
            }
            "set" => {
                if cmd.key.is_empty() {
                    let event = Event::Error {
                        message: "set requires \"key\" and \"value\" fields".to_string(),
                    };
                    let json = serde_json::to_string(&event).unwrap_or_default();
                    let _ = tx.send(format!("{}\n", json));
                } else {
                    let result = {
                        let mut cfg = config.lock().unwrap();
                        crate::config::set_config_key(&mut cfg, &cmd.key, &cmd.value)
                            .and_then(|_| crate::config::save_config(&cfg))
                    };
                    let event = match result {
                        Ok(_) => Event::Ok {
                            message: format!("Set {} = {}", cmd.key, cmd.value),
                        },
                        Err(e) => Event::Error {
                            message: format!("Failed to set {}: {}", cmd.key, e),
                        },
                    };
                    // Reload model if model.selected changed
                    if cmd.key == "model.selected" && matches!(event, Event::Ok { .. }) {
                        let tm = transcription_manager.clone();
                        let clients_clone = clients.clone();
                        std::thread::spawn(move || {
                            if let Err(e) = tm.ensure_model_loaded() {
                                broadcast(
                                    &clients_clone,
                                    &Event::Error {
                                        message: format!("Model reload failed: {}", e),
                                    },
                                );
                            }
                        });
                    }
                    let json = serde_json::to_string(&event).unwrap_or_default();
                    let _ = tx.send(format!("{}\n", json));
                }
            }
            "shutdown" => {
                shutdown_flag.store(true, Ordering::Relaxed);
                broadcast(&clients, &Event::Shutdown);
                shutdown_notify.notify_one();
                arm_forced_exit();
                break;
            }
            unknown => {
                broadcast(
                    &clients,
                    &Event::Error {
                        message: format!("Unknown command: {}", unknown),
                    },
                );
            }
        }
    }

    // Clean up this client from the broadcast list
    clients.lock().unwrap().retain(|(id, _)| *id != client_id);
}

// ── Recording helpers ──────────────────────────────────────────────────────────

fn open_recorder(config: &Arc<Mutex<Config>>) -> Result<AudioRecorder, String> {
    let device_name = config.lock().unwrap().audio.device.clone();
    let device = device_name.as_deref().and_then(find_device_by_name);

    let mut rec =
        AudioRecorder::new().map_err(|e| format!("Failed to initialize recorder: {}", e))?;
    rec.open(device)
        .map_err(|e| format!("Failed to open microphone: {}", e))?;
    Ok(rec)
}

#[allow(clippy::too_many_arguments)]
fn do_start_recording(
    clients: &Clients,
    state: &Arc<Mutex<DaemonState>>,
    recorder: &Arc<Mutex<Option<AudioRecorder>>>,
    config: &Arc<Mutex<Config>>,
    transcription_manager: &Arc<TranscriptionManager>,
    model_manager: &Arc<ModelManager>,
    lid_engine: &Arc<Mutex<crate::managers::language_id::LanguageIdEngine>>,
    take_model: &Arc<Mutex<Option<String>>>,
    model_override: Option<String>,
) {
    let current = state.lock().unwrap().clone();
    if current != DaemonState::Idle {
        broadcast(
            clients,
            &Event::Error {
                message: "Already recording or transcribing".to_string(),
            },
        );
        return;
    }

    let mut rec = recorder.lock().unwrap();

    // If the configured microphone changed while the recorder was kept warm,
    // close the old stream so the new device is used.
    let configured_name = {
        let configured = config.lock().unwrap().audio.device.clone();
        match configured {
            Some(name) => Some(name),
            None => {
                use cpal::traits::{DeviceTrait as _, HostTrait as _};
                crate::audio_toolkit::get_cpal_host()
                    .default_input_device()
                    .and_then(|d| d.name().ok())
            }
        }
    };
    let uses_other_device = match (rec.as_ref(), configured_name.as_deref()) {
        (Some(r), Some(wanted)) => r.device_name().as_deref() != Some(wanted),
        _ => false,
    };
    if uses_other_device {
        if let Some(mut old) = rec.take() {
            let _ = old.close();
        }
    }

    // The recorder is normally pre-opened at startup; open it on demand only
    // if that failed or the stream went away.
    if rec.is_none() {
        match open_recorder(config) {
            Ok(r) => *rec = Some(r),
            Err(message) => {
                drop(rec);
                broadcast(clients, &Event::Error { message });
                return;
            }
        }
    }

    if let Err(e) = rec.as_ref().expect("recorder just opened").start() {
        drop(rec);
        broadcast(
            clients,
            &Event::Error {
                message: format!("Failed to start recording: {}", e),
            },
        );
        return;
    }
    drop(rec);

    // Resolve the model for this take. A profile override is used for this
    // take only; `config.model.selected` is left untouched so the default
    // hotkey keeps its primary model. Cloud mode ignores local models.
    let (primary, is_cloud) = {
        let cfg = config.lock().unwrap();
        (cfg.model.selected.clone(), cfg.cloud.enabled)
    };
    let take = if is_cloud {
        None
    } else {
        match model_override {
            Some(model_id) => {
                let usable = model_manager
                    .get_model_info(&model_id)
                    .map(|m| {
                        m.is_downloaded
                            && m.engine_type != crate::managers::model::EngineType::LanguageId
                    })
                    .unwrap_or(false);
                if usable {
                    Some(model_id)
                } else {
                    warn!(
                        "Profile model '{}' is not downloaded — falling back to '{}'",
                        model_id, primary
                    );
                    (!primary.is_empty()).then_some(primary)
                }
            }
            None => (!primary.is_empty()).then_some(primary),
        }
    };
    *take_model.lock().unwrap() = take.clone();

    // Preload while the user speaks. `load_model` is idempotent, so a take
    // with the already-loaded model costs nothing.
    if let Some(model_id) = take {
        let tm = transcription_manager.clone();
        std::thread::spawn(move || {
            if let Err(e) = tm.load_model(&model_id) {
                warn!("Failed to preload {}: {}", model_id, e);
            }
        });
    }

    *state.lock().unwrap() = DaemonState::Recording;
    crate::audio_toolkit::sound::play(crate::audio_toolkit::sound::Sound::RecordStart);
    broadcast(
        clients,
        &Event::Recording {
            state: "started".to_string(),
        },
    );
    info!("Recording started");

    // Auto language routing: analyze the take while the user is still speaking
    // and switch models before release, so the switch hides under the speech.
    let auto_route = config.lock().unwrap().transcription.auto_route;
    let detector_ready = model_manager
        .get_lid_model()
        .map(|m| m.is_downloaded)
        .unwrap_or(false);
    if auto_route && !is_cloud && detector_ready && model_manager.has_downloaded_indic_model() {
        spawn_lid_monitor(
            state.clone(),
            recorder.clone(),
            config.clone(),
            transcription_manager.clone(),
            model_manager.clone(),
            lid_engine.clone(),
            take_model.clone(),
        );
    }
}

/// Watch an in-progress take and route to a matching IndicConformer model.
///
/// Runs one or two decisions at ~1 s and ~1.5 s of speech. A confident match
/// switches the model while the recording continues, so the model load is
/// hidden behind the rest of the utterance. Low confidence leaves the current
/// selection untouched (sticky routing).
#[allow(clippy::too_many_arguments)]
fn spawn_lid_monitor(
    state: Arc<Mutex<DaemonState>>,
    recorder: Arc<Mutex<Option<AudioRecorder>>>,
    config: Arc<Mutex<Config>>,
    transcription_manager: Arc<TranscriptionManager>,
    model_manager: Arc<ModelManager>,
    lid_engine: Arc<Mutex<crate::managers::language_id::LanguageIdEngine>>,
    take_model: Arc<Mutex<Option<String>>>,
) {
    let _ = std::thread::Builder::new()
        .name("lid-route".into())
        .spawn(move || {
            let mut attempt = 0u32;

            loop {
                std::thread::sleep(std::time::Duration::from_millis(350));
                if *state.lock().unwrap_or_else(|e| e.into_inner()) != DaemonState::Recording {
                    return;
                }

                let (enabled, threshold) = {
                    let cfg = config.lock().unwrap_or_else(|e| e.into_inner());
                    (
                        cfg.transcription.auto_route,
                        cfg.transcription.lid_threshold.clamp(0.0, 1.0),
                    )
                };
                if !enabled {
                    return;
                }

                let snapshot = {
                    let rec = recorder.lock().unwrap_or_else(|e| e.into_inner());
                    rec.as_ref()
                        .and_then(|r| r.snapshot().ok())
                        .unwrap_or_default()
                };
                if snapshot.len() < 24_000 {
                    continue; // wait for about 1.5 s of speech
                }

                attempt += 1;

                let model_dir =
                    match model_manager.get_model_path(crate::managers::model::LID_MODEL_ID) {
                        Ok(path) => path,
                        Err(_) => return,
                    };

                let scores = {
                    let mut engine = lid_engine.lock().unwrap_or_else(|e| e.into_inner());
                    if !engine.is_loaded() {
                        if let Err(e) = engine.load_model(&model_dir) {
                            warn!("Language detector load failed: {}", e);
                            return;
                        }
                        info!("Language detector loaded");
                    }
                    engine.detect(&snapshot)
                };

                match scores {
                    Ok(scores) => {
                        let Some((code, probability)) = scores.first() else {
                            return;
                        };
                        info!("LID: {} ({:.0}%)", code, probability * 100.0);

                        if *probability >= threshold {
                            let model_id = format!("indicconformer-120m-{}", code);
                            let downloaded = model_manager
                                .get_model_info(&model_id)
                                .map(|m| m.is_downloaded)
                                .unwrap_or(false);
                            let current = take_model
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .clone()
                                .or_else(|| {
                                    let selected = config
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .model
                                        .selected
                                        .clone();
                                    if selected.is_empty() {
                                        None
                                    } else {
                                        Some(selected)
                                    }
                                });

                            if downloaded && current.as_deref() != Some(model_id.as_str()) {
                                info!(
                                    "LID: switching take model {} → {}",
                                    current.as_deref().unwrap_or("?"),
                                    model_id
                                );
                                // Per-take override only; the configured
                                // default model is not changed.
                                *take_model.lock().unwrap_or_else(|e| e.into_inner()) =
                                    Some(model_id.clone());
                                if let Err(e) = transcription_manager.load_model(&model_id) {
                                    warn!("LID: model switch failed: {}", e);
                                }
                            }
                            return;
                        }

                        if attempt >= 3 {
                            return;
                        }
                    }
                    Err(e) => {
                        warn!("Language detection failed: {}", e);
                        return;
                    }
                }
            }
        });
}

fn do_stop_and_transcribe(
    clients: &Clients,
    state: &Arc<Mutex<DaemonState>>,
    recorder: &Arc<Mutex<Option<AudioRecorder>>>,
    transcription_manager: &Arc<TranscriptionManager>,
    _config: &Arc<Mutex<Config>>,
    take_model: &Arc<Mutex<Option<String>>>,
) {
    let current = state.lock().unwrap().clone();
    if current != DaemonState::Recording {
        broadcast(
            clients,
            &Event::Error {
                message: "Not currently recording".to_string(),
            },
        );
        return;
    }

    // The model chosen at start (profile/auto-route override or the default).
    let model = take_model.lock().unwrap().take();

    let audio = {
        // Stop the current take but keep the microphone stream open so the
        // next hotkey press starts instantly (with pre-roll) instead of
        // paying device-open latency again.
        let rec = recorder.lock().unwrap();
        rec.as_ref().and_then(|r| r.stop().ok()).unwrap_or_default()
    };

    crate::audio_toolkit::sound::play(crate::audio_toolkit::sound::Sound::RecordStop);
    broadcast(
        clients,
        &Event::Recording {
            state: "stopped".to_string(),
        },
    );
    *state.lock().unwrap() = DaemonState::Transcribing;
    broadcast(clients, &Event::Transcribing);

    let clients_clone = clients.clone();
    let state_clone = state.clone();
    let tm = transcription_manager.clone();

    std::thread::spawn(move || {
        // Guarantees the daemon returns to Idle even if transcription panics.
        let _reset = StateResetGuard(state_clone);
        match tm.transcribe_with_model(audio, model) {
            Ok(text) => {
                broadcast(&clients_clone, &Event::Transcription { text: text.clone() });
                println!("{}", text);
            }
            Err(e) => {
                broadcast(
                    &clients_clone,
                    &Event::Error {
                        message: format!("Transcription failed: {}", e),
                    },
                );
                error!("Transcription error: {}", e);
            }
        }
    });
}

/// Stop recording, transcribe, and paste into the active window (used by hotkey).
fn do_stop_transcribe_paste(
    clients: &Clients,
    state: &Arc<Mutex<DaemonState>>,
    recorder: &Arc<Mutex<Option<AudioRecorder>>>,
    transcription_manager: &Arc<TranscriptionManager>,
    config: &Arc<Mutex<Config>>,
    take_model: &Arc<Mutex<Option<String>>>,
) {
    let current = state.lock().unwrap().clone();
    if current != DaemonState::Recording {
        return;
    }

    // The model chosen at start (profile/auto-route override or the default).
    let model = take_model.lock().unwrap().take();

    let audio = {
        // Keep the stream open for the next press.
        let rec = recorder.lock().unwrap();
        rec.as_ref().and_then(|r| r.stop().ok()).unwrap_or_default()
    };

    crate::audio_toolkit::sound::play(crate::audio_toolkit::sound::Sound::RecordStop);
    broadcast(
        clients,
        &Event::Recording {
            state: "stopped".to_string(),
        },
    );

    if audio.is_empty() {
        info!("Hotkey: no audio captured");
        *state.lock().unwrap() = DaemonState::Idle;
        return;
    }

    *state.lock().unwrap() = DaemonState::Transcribing;
    broadcast(clients, &Event::Transcribing);

    let clients_clone = clients.clone();
    let state_clone = state.clone();
    let tm = transcription_manager.clone();
    let config_clone = config.clone();

    std::thread::spawn(move || {
        // Guarantees the daemon returns to Idle even if transcription panics.
        let _reset = StateResetGuard(state_clone);
        let duration = audio.len() as f64 / 16000.0;
        info!("Hotkey: transcribing ({:.1}s)...", duration);

        match tm.transcribe_with_model(audio, model) {
            Ok(text) if text.trim().is_empty() => {
                info!("Hotkey: empty transcription");
            }
            Ok(text) => {
                broadcast(&clients_clone, &Event::Transcription { text: text.clone() });
                info!("Hotkey: [transcription] {}", text);

                let trailing = config_clone.lock().unwrap().output.append_trailing_space;

                std::thread::sleep(std::time::Duration::from_millis(200));

                match crate::hotkey::paste_text(&text, trailing) {
                    Ok(_) => info!("Hotkey: pasted"),
                    Err(e) => error!("Hotkey: paste failed: {}", e),
                }
            }
            Err(e) => {
                broadcast(
                    &clients_clone,
                    &Event::Error {
                        message: format!("Transcription failed: {}", e),
                    },
                );
                error!("Hotkey: transcription error: {}", e);
            }
        }
    });
}

fn find_device_by_name(name: &str) -> Option<cpal::Device> {
    use crate::audio_toolkit::list_input_devices;
    list_input_devices()
        .ok()?
        .into_iter()
        .find(|d| d.name == name)
        .map(|d| d.device)
}
