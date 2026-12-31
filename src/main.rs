mod audio_toolkit;
pub mod autostart;
mod cli;
mod client;
mod config;
mod daemon;
mod hotkey;
mod managers;
mod microphone;
mod output;
mod paths;
mod setup;
mod sync;
#[cfg(test)]
mod test_util;
mod web;

use anyhow::Result;
use clap::Parser;
use cli::{AutostartCommands, Cli, Commands, ConfigCommands, HistoryCommands, ModelCommands};
use config::Config;
use log::{error, info};
use managers::model::ModelManager;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use sync::LockExt;

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    // Initialize logging
    let log_level = if cli.debug { "debug" } else { "info" };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(log_level))
        .format_timestamp_secs()
        .init();

    // Ensure directories exist
    paths::ensure_dirs()?;

    // Needed to repair a config file that does not load.
    if let Some(Commands::Config(ConfigCommands::Path)) = cli.command {
        println!("{}", paths::config_file()?.display());
        return Ok(());
    }

    // Load config
    let mut config = config::load_config()?;
    config.cloud.session_override = cli.cloud;
    let config = Arc::new(Mutex::new(config));

    match cli.command {
        None => cmd_default(config).await,
        Some(Commands::Daemon { socket, foreground }) => {
            let socket = socket.map(PathBuf::from).unwrap_or_else(paths::socket_path);
            if foreground {
                cmd_daemon(config, socket).await
            } else {
                daemonize(config, socket).await
            }
        }
        Some(Commands::Transcribe {
            file,
            output,
            duration,
            no_vad,
            auto_stop,
        }) => cmd_transcribe(config, file, output, duration, no_vad, auto_stop).await,
        Some(Commands::Lid { file }) => cmd_lid(config, file),
        Some(Commands::Send {
            command,
            socket,
            wait,
        }) => cmd_send(&command, socket, wait).await,
        Some(Commands::Model(model_cmd)) => cmd_model(config, model_cmd).await,
        Some(Commands::Config(config_cmd)) => cmd_config(config, config_cmd).await,
        Some(Commands::History(history_cmd)) => cmd_history(config, history_cmd),
        Some(Commands::Devices) => cmd_devices(),
        Some(Commands::Hotkey { combo, no_paste }) => cmd_hotkey(config, combo, no_paste).await,
        Some(Commands::Ui) => cmd_ui(config),
        Some(Commands::Setup) => setup::run_interactive_setup(config).await,
        Some(Commands::Autostart(autostart_cmd)) => cmd_autostart(autostart_cmd),
    }
}

fn cmd_autostart(cmd: AutostartCommands) -> Result<()> {
    match cmd {
        AutostartCommands::Enable => {
            autostart::enable()?;
            println!(
                "✓ Auto-start on system login enabled ({})",
                autostart::autostart_file_path()?.display()
            );
        }
        AutostartCommands::Disable => {
            autostart::disable()?;
            println!("✓ Auto-start on system login disabled");
        }
        AutostartCommands::Status => {
            if autostart::is_enabled() {
                println!(
                    "Auto-start is enabled ({})",
                    autostart::autostart_file_path()?.display()
                );
            } else {
                println!("Auto-start is disabled");
            }
        }
    }
    Ok(())
}

/// Print the settings page URL. It contains the access token, so it goes to the
/// terminal of whoever asks, and is never logged.
fn cmd_ui(config: Arc<Mutex<Config>>) -> Result<()> {
    let settings = config.locked().web.clone();
    match web::ui_url(&settings) {
        Some(url) => println!("{}", url),
        None if !settings.enabled => {
            anyhow::bail!(
                "The Web UI is disabled. Enable it with: voicr config set web.enabled true"
            )
        }
        None => anyhow::bail!("Could not read or create the Web UI access token"),
    }
    Ok(())
}

// ── Default (no-arg) mode ─────────────────────────────────────────────────────

async fn cmd_default(config: Arc<Mutex<Config>>) -> Result<()> {
    let model_manager = Arc::new(build_model_manager(config.clone(), None)?);

    // Auto-setup: download model, install deps
    setup::ensure_ready(&config, &model_manager).await?;

    // VAD not needed in push-to-talk mode — hotkey controls recording boundaries
    tokio::task::spawn_blocking(move || hotkey::run_hotkey(config, model_manager, None, false))
        .await?
}

// ── Daemon ────────────────────────────────────────────────────────────────────

async fn cmd_daemon(config: Arc<Mutex<Config>>, socket: PathBuf) -> Result<()> {
    // Before anything else: if another daemon is running, stop here without
    // touching its PID file, the microphone or the hotkeys.
    let endpoint = daemon::ipc::claim(&socket).await?;
    info!("Daemon listening on {}", socket.display());

    let pid_path = paths::pid_path();
    let pid = std::process::id().to_string();
    if let Err(e) = std::fs::write(&pid_path, &pid) {
        // Only used to show the PID.
        log::warn!("Could not write {}: {}", pid_path.display(), e);
    }

    // Shared map of in-flight model downloads, updated by the progress callback
    // below and read by the web UI to render progress bars.
    let download_progress: web::DownloadProgressMap =
        Arc::new(Mutex::new(std::collections::HashMap::new()));
    let progress_cb: Arc<dyn Fn(managers::model::DownloadProgress) + Send + Sync> = {
        let download_progress = download_progress.clone();
        Arc::new(move |p| {
            download_progress.locked().insert(p.model_id.clone(), p);
        })
    };

    let result = match build_model_manager(config.clone(), Some(progress_cb)) {
        Ok(models) => {
            daemon::run_daemon(endpoint, config, Arc::new(models), download_progress).await
        }
        Err(e) => Err(e),
    };

    // Clean up our PID file on exit. A restarted daemon may already own it.
    if std::fs::read_to_string(&pid_path).is_ok_and(|contents| contents == pid) {
        let _ = std::fs::remove_file(&pid_path);
    }

    // The web UI thread parks inside tiny_http's accept loop, and the tokio
    // runtime shutdown never finishes while it's alive — so after signals like
    // SIGTERM/SIGINT or a `send shutdown` command the process would keep
    // running (mostly idle) even though `run_daemon` has returned cleanly.
    // Everything that matters has already happened at this point (events
    // broadcast, socket and PID files removed), so exit the process here.
    let _ = std::io::stdout().flush();
    let exit_code = match result {
        Ok(()) => 0,
        Err(e) => {
            error!("Daemon error: {}", e);
            1
        }
    };
    // Preserve a shutdown trace in the log: after exiting, no other thread
    // (including the signal handler) gets to write.
    info!("Daemon shut down");
    std::process::exit(exit_code);
}

/// Stop child processes from inheriting our stdin, stdout and stderr. They get
/// their own, but would also keep ours open, and a script that captures the
/// output of `voicr daemon` would then wait until the daemon ends.
#[cfg(windows)]
fn keep_std_handles_private() {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};

    for handle in [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ] {
        // SAFETY: only changes a flag; an invalid handle is an ignored error.
        unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    }
}

/// Start the daemon in the background: run this program again with
/// `--foreground`, detached from the terminal and logging to a file.
async fn daemonize(config: Arc<Mutex<Config>>, socket: PathBuf) -> Result<()> {
    if client::is_running(&socket).await {
        let pid = std::fs::read_to_string(paths::pid_path())
            .map(|pid| format!(" (PID {})", pid.trim()))
            .unwrap_or_default();
        anyhow::bail!(
            "voicr daemon is already running{}. Stop it with: voicr send shutdown",
            pid
        );
    }

    let (log_path, log_file) = paths::open_daemon_log()?;
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.args(["daemon", "--foreground", "--socket"])
        .arg(&socket);
    // The same global flags as this invocation.
    let args = Cli::parse();
    if args.debug {
        cmd.arg("--debug");
    }
    if args.cloud {
        cmd.arg("--cloud");
    }
    cmd.stdin(std::process::Stdio::null());
    // Transcripts are printed to stdout and must not end up in the log.
    cmd.stdout(std::process::Stdio::null());
    cmd.stderr(std::process::Stdio::from(log_file));

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // A new session, so that closing the terminal does not end the daemon.
        // SAFETY: setsid is async-signal-safe, as required after fork.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
        keep_std_handles_private();
    }

    let mut child = cmd.spawn()?;

    // Report a daemon that fails to start instead of claiming success.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !client::is_running(&socket).await {
        if let Some(status) = child.try_wait()? {
            anyhow::bail!(
                "voicr daemon failed to start ({}). See {}",
                status,
                log_path.display()
            );
        }
        if std::time::Instant::now() > deadline {
            eprintln!("Warning: the daemon is taking long to start.");
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    eprintln!("voicr daemon started (PID: {})", child.id());
    #[cfg(unix)]
    eprintln!("Socket: {}", socket.display());
    #[cfg(windows)]
    eprintln!("Pipe:   {}", socket.display());
    eprintln!("Log:    {}", log_path.display());
    let web_settings = config.locked().web.clone();
    if let Some(url) = web::ui_url(&web_settings) {
        eprintln!("Web UI: {}", url);
    }
    eprintln!("Stop with: voicr send shutdown");
    Ok(())
}

// ── One-shot transcription ────────────────────────────────────────────────────

async fn cmd_transcribe(
    config: Arc<Mutex<Config>>,
    file: Option<String>,
    output: Option<String>,
    duration: u64,
    no_vad: bool,
    auto_stop: bool,
) -> Result<()> {
    let model_manager = Arc::new(build_model_manager(config.clone(), None)?);

    // Ensure VAD model. `--auto-stop` needs VAD even when the user passed
    // `--no-vad`, so force the model in that case.
    let vad_path = if !no_vad || auto_stop {
        match model_manager.ensure_vad_model().await {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!(
                    "Warning: VAD unavailable ({}). Recording without silence detection.",
                    e
                );
                None
            }
        }
    } else {
        None
    };

    if auto_stop && vad_path.is_none() {
        eprintln!("Warning: --auto-stop requires the VAD model; silence will not stop recording.");
    }

    let audio = if let Some(wav_path) = file {
        audio_toolkit::read_wav_file(&wav_path)?
    } else {
        // Record from microphone
        record_from_microphone(&config, vad_path.as_deref(), duration, auto_stop)?
    };

    if audio.is_empty() {
        eprintln!("No audio captured.");
        return Ok(());
    }

    eprintln!("Transcribing {} seconds of audio...", audio.len() / 16000);

    let status_cb: managers::transcription::StatusCallback = Arc::new(|status| {
        use managers::transcription::ModelStatus;
        match status {
            ModelStatus::Loading { model_id } => {
                eprintln!("Loading model: {}", model_id);
            }
            ModelStatus::Loaded { model_name, .. } => {
                eprintln!("Model loaded: {}", model_name);
            }
            ModelStatus::Unloaded => {}
            ModelStatus::Error { message, .. } => {
                eprintln!("Model error: {}", message);
            }
        }
    });

    let tm = managers::transcription::TranscriptionManager::new(
        model_manager.clone(),
        config.clone(),
        Some(status_cb),
    )?;

    tm.ensure_model_loaded()?;

    let text = tm.transcribe(audio)?;

    // `--output` overrides the configured output method.
    let settings = config.locked().output.clone();
    let newline = if settings.append_newline { "\n" } else { "" };
    if let Some(path) = output {
        std::fs::write(&path, format!("{}{}", text, newline))?;
        eprintln!("Transcription saved to: {}", path);
    } else if !output::deliver(&settings, &text)? {
        print!("{}{}", text, newline);
    }

    Ok(())
}

fn record_from_microphone(
    config: &Arc<Mutex<Config>>,
    vad_path: Option<&std::path::Path>,
    duration: u64,
    auto_stop: bool,
) -> Result<Vec<f32>> {
    use audio_toolkit::{vad::SmoothedVad, AudioRecorder, SileroVad};

    let (vad_enabled, vad_threshold, vad_hangover, vad_prefill, device_name, max_duration_secs) = {
        let cfg = config.locked();
        (
            cfg.audio.vad_enabled,
            cfg.audio.vad_threshold,
            cfg.audio.vad_hangover_frames,
            cfg.audio.vad_prefill_frames,
            cfg.audio.device.clone(),
            cfg.audio.max_duration_secs,
        )
    };

    let max_secs = if duration > 0 {
        duration
    } else if max_duration_secs > 0 {
        max_duration_secs
    } else {
        300 // 5 min safety cap when nothing else bounds the recording
    };

    let device = device_name
        .as_deref()
        .and_then(microphone::find_input_device);
    if let (Some(name), None) = (&device_name, &device) {
        eprintln!("Microphone '{}' not found, using the system default.", name);
    }

    let mut rec = AudioRecorder::new().map_err(|e| anyhow::anyhow!("{}", e))?;

    // `--auto-stop` depends on the VAD's speech-end signal, so attach it even
    // when VAD filtering is disabled in the config.
    if vad_enabled || auto_stop {
        match vad_path {
            Some(path) if path.exists() => match SileroVad::new(path, vad_threshold) {
                Ok(silero) => {
                    let smoothed = SmoothedVad::new(Box::new(silero), vad_prefill, vad_hangover, 2);
                    rec = rec.with_vad(Box::new(smoothed));
                }
                Err(e) => {
                    if auto_stop {
                        eprintln!(
                            "Warning: could not initialize VAD ({}); --auto-stop disabled.",
                            e
                        );
                    }
                }
            },
            _ => {
                if auto_stop {
                    eprintln!("Warning: VAD model unavailable; --auto-stop disabled.");
                }
            }
        }
    }

    rec.open(device).map_err(|e| anyhow::anyhow!("{}", e))?;
    rec.start().map_err(|e| anyhow::anyhow!("{}", e))?;

    eprintln!("Recording... (press Ctrl+C to stop)");

    // Wait for duration, silence (auto-stop), or Ctrl+C
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done_clone = done.clone();

    ctrlc::set_handler(move || {
        done_clone.store(true, std::sync::atomic::Ordering::Relaxed);
    })
    .ok();

    let start = std::time::Instant::now();
    loop {
        if done.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        if auto_stop && rec.speech_ended() {
            eprintln!("Silence detected — stopping.");
            break;
        }
        if start.elapsed().as_secs() >= max_secs {
            break;
        }
        if !rec.is_healthy() {
            eprintln!("The microphone was disconnected.");
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    eprintln!("Stopping recording...");
    let audio = rec.stop().map_err(|e| anyhow::anyhow!("{}", e))?;
    let _ = rec.close();

    Ok(audio)
}

// ── Send command to daemon ────────────────────────────────────────────────────

async fn cmd_send(command: &str, socket: Option<String>, wait: bool) -> Result<()> {
    let socket = socket.map(PathBuf::from).unwrap_or_else(paths::socket_path);
    let request = serde_json::json!({"cmd": command});
    // `status` is a question, so its answer is always shown.
    let is_status = command == "status";
    if !wait && !is_status {
        return client::request_only(&socket, &request).await;
    }
    client::request(&socket, &request, |line| {
        let event = client::event_type(line);
        // Events about other clients' commands may come first.
        if is_status && !matches!(event.as_str(), "status" | "error") {
            return true;
        }
        println!("{}", line);
        !is_status
            && !matches!(
                event.as_str(),
                "transcription" | "error" | "shutdown" | "ok"
            )
    })
    .await
}

// ── Model commands ────────────────────────────────────────────────────────────

async fn cmd_model(config: Arc<Mutex<Config>>, cmd: ModelCommands) -> Result<()> {
    let model_manager = Arc::new(build_model_manager(config.clone(), None)?);

    match cmd {
        ModelCommands::List => {
            let models = model_manager.get_available_models();
            let selected = config.locked().model.selected.clone();

            println!(
                "{:<32} {:<24} {:>8} {:>8} {:>8}  Status",
                "ID", "Name", "Size", "Accuracy", "Speed"
            );
            println!("{}", "-".repeat(100));

            for m in &models {
                let status = if m.is_downloaded {
                    if m.id == selected {
                        "✓ (active)".to_string()
                    } else {
                        "✓ downloaded".to_string()
                    }
                } else {
                    "not downloaded".to_string()
                };

                let recommended = if m.is_recommended { " ⭐" } else { "" };

                println!(
                    "{:<32} {:<24} {:>6}MB {:>7.0}% {:>7.0}%  {}{}",
                    m.id,
                    m.name,
                    m.size_mb,
                    m.accuracy_score * 100.0,
                    m.speed_score * 100.0,
                    status,
                    recommended,
                );
            }

            println!();
            println!("Use 'voicr model download <id>' to download a model.");
            println!("Use 'voicr model set <id>' to select the active model.");
        }

        ModelCommands::Download { model_id } => {
            let info = model_manager.get_model_info(&model_id).ok_or_else(|| {
                anyhow::anyhow!(
                    "Unknown model: {}. Run 'voicr model list' to see available models.",
                    model_id
                )
            })?;

            if info.is_downloaded {
                println!("Model '{}' is already downloaded.", model_id);
                return Ok(());
            }

            println!("Downloading {} ({} MB)...", info.name, info.size_mb);

            // Rebuild with progress callback
            let mm = build_model_manager(config.clone(), Some(setup::progress_printer()))?;

            mm.download_model(&model_id).await?;
            eprintln!();
            println!("✓ Downloaded '{}'", model_id);

            // Auto-set as active if none selected
            let selected = config.locked().model.selected.clone();
            if selected.is_empty() {
                mm.set_active_model(&model_id)?;
                println!("✓ Set '{}' as active model.", model_id);
                client::notify_config_changed().await;
            }
        }

        ModelCommands::Delete { model_id } => {
            let info = model_manager
                .get_model_info(&model_id)
                .ok_or_else(|| anyhow::anyhow!("Unknown model: {}", model_id))?;

            if !info.is_downloaded {
                println!("Model '{}' is not downloaded.", model_id);
                return Ok(());
            }

            model_manager.delete_model(&model_id)?;
            println!("✓ Deleted '{}'", model_id);
        }

        ModelCommands::Set { model_id } => {
            let info = model_manager.get_model_info(&model_id).ok_or_else(|| {
                anyhow::anyhow!("Unknown model: {}. Run 'voicr model list'.", model_id)
            })?;

            if !info.is_downloaded {
                anyhow::bail!(
                    "Model '{}' is not downloaded. Run: voicr model download {}",
                    model_id,
                    model_id
                );
            }

            model_manager.set_active_model(&model_id)?;
            client::notify_config_changed().await;
            println!("✓ Active model set to '{}'", model_id);
        }

        ModelCommands::Info { model_id } => {
            let info = model_manager
                .get_model_info(&model_id)
                .ok_or_else(|| anyhow::anyhow!("Unknown model: {}", model_id))?;

            println!("ID:           {}", info.id);
            println!("Name:         {}", info.name);
            println!("Description:  {}", info.description);
            println!("Engine:       {:?}", info.engine_type);
            println!("Size:         {} MB", info.size_mb);
            println!("Accuracy:     {:.0}%", info.accuracy_score * 100.0);
            println!("Speed:        {:.0}%", info.speed_score * 100.0);
            println!("Translation:  {}", info.supports_translation);
            println!("Recommended:  {}", info.is_recommended);
            println!("Downloaded:   {}", info.is_downloaded);
            println!("Languages:    {}", info.supported_languages.join(", "));
        }
    }

    Ok(())
}

// ── Config commands ───────────────────────────────────────────────────────────

async fn cmd_config(config: Arc<Mutex<Config>>, cmd: ConfigCommands) -> Result<()> {
    match cmd {
        ConfigCommands::Show => {
            let cfg = config.locked();
            let toml = toml::to_string_pretty(&*cfg)?;
            println!("{}", toml);
        }
        ConfigCommands::Set { key, value } => {
            config::update_config(&config, |cfg| {
                config::set_config_key(cfg, &key, &value)?;
                cfg.validate()
            })?;
            client::notify_config_changed().await;
            println!("✓ Set {} = {}", key, value);
        }
        ConfigCommands::Path => {
            println!("{}", paths::config_file()?.display());
        }
    }
    Ok(())
}

// ── History commands ──────────────────────────────────────────────────────────

fn cmd_history(config: Arc<Mutex<Config>>, cmd: HistoryCommands) -> Result<()> {
    let settings = config.locked().history.clone();
    let history = managers::history::HistoryManager::open(&paths::data_dir()?, &settings)?;

    match cmd {
        HistoryCommands::List { limit } => {
            let entries = history.get_history_entries()?;
            let shown = entries.iter().take(limit);

            println!("{:<6} {:<8} {:<32} Transcription", "ID", "Saved", "Date");
            println!("{}", "-".repeat(100));

            for entry in shown {
                let preview = entry
                    .transcription_text
                    .chars()
                    .take(50)
                    .collect::<String>();
                let preview = if entry.transcription_text.chars().count() > 50 {
                    format!("{}...", preview)
                } else {
                    preview
                };
                println!(
                    "{:<6} {:<8} {:<32} {}",
                    entry.id,
                    if entry.saved { "★" } else { "" },
                    entry.title,
                    preview
                );
            }

            if entries.len() > limit {
                println!("... ({} more entries)", entries.len() - limit);
            }
        }

        HistoryCommands::Get { id } => match history.get_entry_by_id(id)? {
            Some(entry) => {
                println!("ID:          {}", entry.id);
                println!("Date:        {}", entry.title);
                println!("Saved:       {}", entry.saved);
                println!("File:        {}", entry.file_name);
                println!();
                println!("Transcription:");
                println!("{}", entry.transcription_text);
                if let Some(ref pp) = entry.post_processed_text {
                    println!();
                    println!("Post-processed:");
                    println!("{}", pp);
                }
            }
            None => {
                anyhow::bail!("No entry with ID {}", id);
            }
        },

        HistoryCommands::Delete { id } => {
            history.delete_entry(id)?;
            println!("✓ Deleted entry {}", id);
        }

        HistoryCommands::Save { id } => {
            history.toggle_saved_status(id)?;
            println!("✓ Toggled saved status for entry {}", id);
        }

        HistoryCommands::Export { output } => {
            let entries = history.get_history_entries()?;
            let json = serde_json::to_string_pretty(&entries)?;
            match output {
                Some(path) => {
                    std::fs::write(&path, &json)?;
                    println!("✓ Exported {} entries to {}", entries.len(), path);
                }
                None => println!("{}", json),
            }
        }
    }

    Ok(())
}

// ── Devices ───────────────────────────────────────────────────────────────────

fn cmd_devices() -> Result<()> {
    println!("Input devices:");
    println!("{}", "-".repeat(50));

    match audio_toolkit::list_input_devices() {
        Ok(devices) => {
            if devices.is_empty() {
                println!("  (none found)");
            }
            for d in &devices {
                let default = if d.is_default { " [default]" } else { "" };
                println!("  [{}] {}{}", d.index, d.name, default);
            }
        }
        Err(e) => eprintln!("  Error listing input devices: {}", e),
    }

    println!();
    println!("Output devices:");
    println!("{}", "-".repeat(50));

    match audio_toolkit::list_output_devices() {
        Ok(devices) => {
            if devices.is_empty() {
                println!("  (none found)");
            }
            for d in &devices {
                let default = if d.is_default { " [default]" } else { "" };
                println!("  [{}] {}{}", d.index, d.name, default);
            }
        }
        Err(e) => eprintln!("  Error listing output devices: {}", e),
    }

    println!();
    println!("Set a specific device with: voicr config set audio.device \"Device Name\"");

    Ok(())
}

// ── Push-to-talk hotkey mode ──────────────────────────────────────────────────

async fn cmd_hotkey(
    config: Arc<Mutex<Config>>,
    combo: Option<String>,
    no_paste: bool,
) -> Result<()> {
    let model_manager = Arc::new(build_model_manager(config.clone(), None)?);

    // VAD not needed in push-to-talk mode — hotkey controls recording boundaries
    tokio::task::spawn_blocking(move || hotkey::run_hotkey(config, model_manager, combo, no_paste))
        .await?
}

/// Detect the spoken language in a WAV file with the VoxLingua107 detector.
fn cmd_lid(config: Arc<Mutex<Config>>, file: String) -> Result<()> {
    let model_manager = Arc::new(build_model_manager(config, None)?);
    let info = model_manager
        .get_lid_model()
        .ok_or_else(|| anyhow::anyhow!("Language detector model is not registered"))?;

    if !info.is_downloaded {
        anyhow::bail!(
            "Language detector not downloaded. Download it from the Web UI \
             (Transcription → Auto language detection) and try again."
        );
    }

    let audio = audio_toolkit::read_wav_file(&file)?;
    if audio.is_empty() {
        anyhow::bail!("No audio in {}", file);
    }

    let dir = model_manager.get_model_path(managers::model::LID_MODEL_ID)?;
    let mut engine = managers::language_id::LanguageIdEngine::new();
    engine.load_model(&dir)?;

    let scores = engine.detect(&audio)?;
    if scores.is_empty() {
        anyhow::bail!("Language detector returned no scores");
    }

    println!("{:<6} {:>7}", "code", "confidence");
    for (code, probability) in scores.iter().take(5) {
        println!("{:<6} {:>6.1}%", code, probability * 100.0);
    }

    Ok(())
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn build_model_manager(
    config: Arc<Mutex<Config>>,
    progress_cb: Option<Arc<dyn Fn(managers::model::DownloadProgress) + Send + Sync>>,
) -> Result<ModelManager> {
    ModelManager::new(paths::models_dir()?, config, progress_cb)
}
