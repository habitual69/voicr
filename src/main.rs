mod audio_toolkit;
pub mod autostart;
mod cli;
mod config;
mod daemon;
mod hotkey;
mod managers;
mod paths;
mod setup;
mod web;

use anyhow::Result;
use clap::Parser;
use cli::{AutostartCommands, Cli, Commands, ConfigCommands, HistoryCommands, ModelCommands};
use config::Config;
use log::{error, info};
use managers::model::ModelManager;
use std::io::Write as _;
use std::sync::{Arc, Mutex};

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

    // Load config
    let mut config = config::load_config()?;
    if cli.cloud {
        config.cloud.enabled = true;
    }
    let config = Arc::new(Mutex::new(config));

    match cli.command {
        None => cmd_default(config).await,
        Some(Commands::Daemon { socket, foreground }) => {
            cmd_daemon(config, socket, foreground).await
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
        Some(Commands::Config(config_cmd)) => cmd_config(config, config_cmd),
        Some(Commands::History(history_cmd)) => cmd_history(config, history_cmd),
        Some(Commands::Devices) => cmd_devices(),
        Some(Commands::Hotkey { combo, no_paste }) => cmd_hotkey(config, combo, no_paste).await,
        Some(Commands::Setup) => cmd_setup(config).await,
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

// ── Setup ─────────────────────────────────────────────────────────────────────

async fn cmd_setup(config: Arc<Mutex<Config>>) -> Result<()> {
    setup::run_interactive_setup(config).await
}

// ── Default (no-arg) mode ─────────────────────────────────────────────────────

async fn cmd_default(config: Arc<Mutex<Config>>) -> Result<()> {
    let model_manager = Arc::new(build_model_manager(config.clone(), false)?);

    // Auto-setup: download model, install deps
    {
        let mut cfg = config.lock().unwrap().clone();
        setup::ensure_ready(&mut cfg, &model_manager).await?;
        // Persist any changes made by setup (e.g. model.selected)
        *config.lock().unwrap() = cfg;
    }

    // VAD not needed in push-to-talk mode — hotkey controls recording boundaries
    tokio::task::spawn_blocking(move || hotkey::run_hotkey(config, model_manager, None, false))
        .await?
}

// ── Daemon ────────────────────────────────────────────────────────────────────

async fn cmd_daemon(
    config: Arc<Mutex<Config>>,
    socket: Option<String>,
    foreground: bool,
) -> Result<()> {
    // If not foreground, re-spawn detached with --foreground
    if !foreground {
        #[cfg(unix)]
        return daemonize(socket).await;

        #[cfg(windows)]
        return daemonize_windows(socket).await;

        #[cfg(not(any(unix, windows)))]
        anyhow::bail!(
            "Daemon background mode is not supported on this platform. Use --foreground."
        );
    }

    // Write PID file
    let pid_path = paths::pid_path();
    std::fs::write(&pid_path, std::process::id().to_string())?;

    let socket_path = socket
        .map(std::path::PathBuf::from)
        .unwrap_or_else(paths::socket_path);

    // Shared map of in-flight model downloads, updated by the progress callback
    // below and read by the web UI to render progress bars.
    let download_progress: web::DownloadProgressMap =
        Arc::new(Mutex::new(std::collections::HashMap::new()));
    let progress_cb: Arc<dyn Fn(managers::model::DownloadProgress) + Send + Sync> = {
        let download_progress = download_progress.clone();
        Arc::new(move |p| {
            download_progress
                .lock()
                .unwrap()
                .insert(p.model_id.clone(), p);
        })
    };

    let model_manager = build_model_manager_with_cb(config.clone(), true, Some(progress_cb))?;
    let model_manager = Arc::new(model_manager);

    let result = daemon::run_daemon(socket_path, config, model_manager, download_progress).await;

    // Clean up PID file on exit
    let _ = std::fs::remove_file(&pid_path);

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

/// Daemonize by re-spawning the current process with --foreground,
/// detached from the terminal with stdout/stderr redirected to a log file.
#[cfg(unix)]
async fn daemonize(socket: Option<String>) -> Result<()> {
    use std::os::unix::process::CommandExt;

    // Check if daemon is already running
    let pid_path = paths::pid_path();
    if pid_path.exists() {
        if let Ok(pid_str) = std::fs::read_to_string(&pid_path) {
            if let Ok(pid) = pid_str.trim().parse::<i32>() {
                // Check if process is still alive
                if unsafe { libc::kill(pid, 0) } == 0 {
                    anyhow::bail!(
                        "voicr daemon is already running (PID {}). Stop it with: voicr send shutdown",
                        pid
                    );
                }
            }
        }
        // Stale PID file, remove it
        let _ = std::fs::remove_file(&pid_path);
    }

    let exe = std::env::current_exe()?;
    let log_path = paths::daemon_log_path()?;
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let log_file_err = log_file.try_clone()?;

    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("daemon").arg("--foreground");

    if let Some(ref s) = socket {
        cmd.arg("--socket").arg(s);
    }

    // Forward --debug if it was set
    if std::env::args().any(|a| a == "--debug" || a == "-d") {
        cmd.arg("--debug");
    }

    // Forward --cloud if it was set
    if std::env::args().any(|a| a == "--cloud") {
        cmd.arg("--cloud");
    }

    cmd.stdin(std::process::Stdio::null());
    cmd.stdout(std::process::Stdio::from(log_file));
    cmd.stderr(std::process::Stdio::from(log_file_err));

    // Detach from terminal: create new session via setsid
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }

    let child = cmd.spawn()?;

    let socket_display = socket
        .map(std::path::PathBuf::from)
        .unwrap_or_else(paths::socket_path);

    eprintln!("voicr daemon started (PID: {})", child.id());
    eprintln!("Socket: {}", socket_display.display());
    eprintln!("Log:    {}", log_path.display());
    eprintln!("Stop with: voicr send shutdown");

    Ok(())
}

/// Windows daemonization: re-spawn with --foreground using CREATE_NO_WINDOW.
#[cfg(windows)]
async fn daemonize_windows(socket: Option<String>) -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    const DETACHED_PROCESS: u32 = 0x00000008;

    // Check if daemon is already running
    let pid_path = paths::pid_path();
    if pid_path.exists() {
        if let Ok(pid_str) = std::fs::read_to_string(&pid_path) {
            if let Ok(pid) = pid_str.trim().parse::<u32>() {
                if is_process_running_windows(pid) {
                    anyhow::bail!(
                        "voicr daemon is already running (PID {}). Stop it with: voicr send shutdown",
                        pid
                    );
                }
            }
        }
        // Stale PID file
        let _ = std::fs::remove_file(&pid_path);
    }

    let exe = std::env::current_exe()?;
    let log_path = paths::daemon_log_path()?;
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let log_file_err = log_file.try_clone()?;

    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("daemon").arg("--foreground");

    if let Some(ref s) = socket {
        cmd.arg("--socket").arg(s);
    }

    if std::env::args().any(|a| a == "--debug" || a == "-d") {
        cmd.arg("--debug");
    }

    // Forward --cloud if it was set
    if std::env::args().any(|a| a == "--cloud") {
        cmd.arg("--cloud");
    }

    cmd.stdin(std::process::Stdio::null());
    cmd.stdout(std::process::Stdio::from(log_file));
    cmd.stderr(std::process::Stdio::from(log_file_err));
    cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);

    let child = cmd.spawn()?;

    let socket_display = socket
        .map(std::path::PathBuf::from)
        .unwrap_or_else(paths::socket_path);

    eprintln!("voicr daemon started (PID: {})", child.id());
    eprintln!("Pipe:   {}", socket_display.display());
    eprintln!("Log:    {}", log_path.display());
    eprintln!("Stop with: voicr send shutdown");

    Ok(())
}

#[cfg(windows)]
fn is_process_running_windows(pid: u32) -> bool {
    let output = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {}", pid), "/NH"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
        .ok();
    output.is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()))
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
    let model_manager = Arc::new(build_model_manager(config.clone(), false)?);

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
        // Read from WAV file
        read_wav_file(&wav_path)?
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

    // Write output
    let result = if config.lock().unwrap().output.append_newline {
        format!("{}\n", text)
    } else {
        text
    };

    match output {
        Some(path) => {
            std::fs::write(&path, &result)?;
            eprintln!("Transcription saved to: {}", path);
        }
        None => print!("{}", result),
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
        let cfg = config.lock().unwrap();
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

    let device = device_name.as_deref().and_then(find_device_by_name);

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
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    eprintln!("Stopping recording...");
    let audio = rec.stop().map_err(|e| anyhow::anyhow!("{}", e))?;
    let _ = rec.close();

    Ok(audio)
}

fn read_wav_file(path: &str) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();

    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .map(|s| s.map_err(|e| anyhow::anyhow!(e)))
            .collect::<Result<Vec<_>>>()?,
        hound::SampleFormat::Int => {
            let max = (1_i64 << (spec.bits_per_sample - 1)) as f32;
            match spec.bits_per_sample {
                16 => reader
                    .samples::<i16>()
                    .map(|s| s.map(|v| v as f32 / max).map_err(|e| anyhow::anyhow!(e)))
                    .collect::<Result<Vec<_>>>()?,
                32 => reader
                    .samples::<i32>()
                    .map(|s| s.map(|v| v as f32 / max).map_err(|e| anyhow::anyhow!(e)))
                    .collect::<Result<Vec<_>>>()?,
                _ => anyhow::bail!("Unsupported bit depth: {}", spec.bits_per_sample),
            }
        }
    };

    // Resample to 16kHz if needed
    if spec.sample_rate != 16000 {
        eprintln!("Resampling {} Hz → 16000 Hz", spec.sample_rate);
        use rubato::{FftFixedIn, Resampler};
        let in_rate = spec.sample_rate as usize;
        let chunk = 1024usize;
        let mut resampler = FftFixedIn::<f32>::new(in_rate, 16000, chunk, 1, 1)
            .map_err(|e| anyhow::anyhow!("resampler init: {}", e))?;
        let mut out = Vec::new();
        let mut i = 0;
        while i + chunk <= samples.len() {
            let result = resampler
                .process(&[&samples[i..i + chunk]], None)
                .map_err(|e| anyhow::anyhow!("resample: {}", e))?;
            out.extend_from_slice(&result[0]);
            i += chunk;
        }
        if i < samples.len() {
            let mut tail = samples[i..].to_vec();
            tail.resize(chunk, 0.0);
            let result = resampler
                .process(&[&tail], None)
                .map_err(|e| anyhow::anyhow!("resample tail: {}", e))?;
            out.extend_from_slice(&result[0]);
        }
        Ok(out)
    } else {
        Ok(samples)
    }
}

// ── Send command to daemon ────────────────────────────────────────────────────

async fn cmd_send(command: &str, socket: Option<String>, wait: bool) -> Result<()> {
    #[cfg(unix)]
    {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixStream;

        let socket_path = socket
            .map(std::path::PathBuf::from)
            .unwrap_or_else(paths::socket_path);

        let mut stream = UnixStream::connect(&socket_path).await.map_err(|_| {
            anyhow::anyhow!(
                "Cannot connect to daemon at {:?}. Is it running? Start with: voicr daemon",
                socket_path
            )
        })?;

        let cmd_json = serde_json::json!({"cmd": command});
        stream
            .write_all(format!("{}\n", cmd_json).as_bytes())
            .await?;

        if wait || command == "status" {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            loop {
                line.clear();
                if reader.read_line(&mut line).await? == 0 {
                    break;
                }
                print!("{}", line);

                if command == "status" {
                    break;
                }

                let val: serde_json::Value = serde_json::from_str(line.trim()).unwrap_or_default();
                let event_type = val.get("type").and_then(|t| t.as_str()).unwrap_or("");
                if matches!(event_type, "transcription" | "error" | "shutdown") {
                    break;
                }
            }
        }

        Ok(())
    }

    #[cfg(windows)]
    {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::windows::named_pipe::ClientOptions;

        let pipe_name =
            socket.unwrap_or_else(|| paths::socket_path().to_string_lossy().into_owned());

        // Named pipe servers may not be ready yet; retry briefly
        let mut stream = None;
        for _ in 0..20 {
            match ClientOptions::new().open(&pipe_name) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) if e.raw_os_error() == Some(231) => {
                    // ERROR_PIPE_BUSY — all instances busy, wait and retry
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                Err(_) => break,
            }
        }

        let mut stream = stream.ok_or_else(|| {
            anyhow::anyhow!(
                "Cannot connect to daemon at {}. Is it running? Start with: voicr daemon",
                pipe_name
            )
        })?;

        let cmd_json = serde_json::json!({"cmd": command});
        stream
            .write_all(format!("{}\n", cmd_json).as_bytes())
            .await?;

        if wait || command == "status" {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            loop {
                line.clear();
                if reader.read_line(&mut line).await? == 0 {
                    break;
                }
                print!("{}", line);

                if command == "status" {
                    break;
                }

                let val: serde_json::Value = serde_json::from_str(line.trim()).unwrap_or_default();
                let event_type = val.get("type").and_then(|t| t.as_str()).unwrap_or("");
                if matches!(event_type, "transcription" | "error" | "shutdown") {
                    break;
                }
            }
        }

        Ok(())
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = (command, socket, wait);
        anyhow::bail!("send command is not supported on this platform");
    }
}

// ── Model commands ────────────────────────────────────────────────────────────

async fn cmd_model(config: Arc<Mutex<Config>>, cmd: ModelCommands) -> Result<()> {
    let model_manager = Arc::new(build_model_manager(config.clone(), false)?);

    match cmd {
        ModelCommands::List => {
            let models = model_manager.get_available_models();
            let selected = config.lock().unwrap().model.selected.clone();

            println!(
                "{:<32} {:<24} {:>8} {:>8} {:>8}  Status",
                "ID", "Name", "Size", "Accuracy", "Speed"
            );
            println!("{}", "-".repeat(100));

            for m in &models {
                let status = if m.is_downloading {
                    format!(
                        "Downloading ({:.0}%)",
                        m.partial_size as f64 / (m.size_mb * 1024 * 1024) as f64 * 100.0
                    )
                } else if m.is_downloaded {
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

            let last_pct = Arc::new(Mutex::new(0u64));
            let progress_cb: Arc<dyn Fn(managers::model::DownloadProgress) + Send + Sync> = {
                let last_pct = last_pct.clone();
                Arc::new(move |p| {
                    let pct = p.percentage as u64;
                    let mut last = last_pct.lock().unwrap();
                    if pct >= *last + 5 || pct == 100 {
                        eprint!(
                            "\r  {:.1}% ({:.1} / {:.1} MB)",
                            p.percentage,
                            p.downloaded as f64 / 1_048_576.0,
                            p.total as f64 / 1_048_576.0,
                        );
                        *last = pct;
                    }
                })
            };

            // Rebuild with progress callback
            let mm = Arc::new(build_model_manager_with_cb(
                config.clone(),
                false,
                Some(progress_cb),
            )?);

            mm.download_model(&model_id).await?;
            eprintln!();
            println!("✓ Downloaded '{}'", model_id);

            // Auto-set as active if none selected
            let selected = config.lock().unwrap().model.selected.clone();
            if selected.is_empty() {
                mm.set_active_model(&model_id)?;
                println!("✓ Set '{}' as active model.", model_id);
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

fn cmd_config(config: Arc<Mutex<Config>>, cmd: ConfigCommands) -> Result<()> {
    match cmd {
        ConfigCommands::Show => {
            let cfg = config.lock().unwrap();
            let toml = toml::to_string_pretty(&*cfg)?;
            println!("{}", toml);
        }
        ConfigCommands::Set { key, value } => {
            let mut cfg = config.lock().unwrap();
            config::set_config_key(&mut cfg, &key, &value)?;
            config::save_config(&cfg)?;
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
    let (history_limit, retention) = {
        let cfg = config.lock().unwrap();
        (cfg.history.limit, cfg.history.retention.clone())
    };

    let history = managers::history::HistoryManager::new(
        paths::recordings_dir()?,
        paths::history_db_path()?,
        history_limit,
        retention,
    )?;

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
                let preview = if entry.transcription_text.len() > 50 {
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
    let model_manager = Arc::new(build_model_manager(config.clone(), false)?);

    // VAD not needed in push-to-talk mode — hotkey controls recording boundaries
    tokio::task::spawn_blocking(move || hotkey::run_hotkey(config, model_manager, combo, no_paste))
        .await?
}

/// Detect the spoken language in a WAV file with the VoxLingua107 detector.
fn cmd_lid(config: Arc<Mutex<Config>>, file: String) -> Result<()> {
    let model_manager = Arc::new(build_model_manager(config, false)?);
    let info = model_manager
        .get_lid_model()
        .ok_or_else(|| anyhow::anyhow!("Language detector model is not registered"))?;

    if !info.is_downloaded {
        anyhow::bail!(
            "Language detector not downloaded. Download it from the Web UI \
             (Transcription → Auto language detection) and try again."
        );
    }

    let audio = read_wav_file(&file)?;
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

fn build_model_manager(config: Arc<Mutex<Config>>, _verbose: bool) -> Result<ModelManager> {
    build_model_manager_with_cb(config, _verbose, None)
}

fn build_model_manager_with_cb(
    config: Arc<Mutex<Config>>,
    _verbose: bool,
    progress_cb: Option<Arc<dyn Fn(managers::model::DownloadProgress) + Send + Sync>>,
) -> Result<ModelManager> {
    let models_dir = paths::models_dir()?;
    ModelManager::new(models_dir, config, progress_cb)
}

fn find_device_by_name(name: &str) -> Option<cpal::Device> {
    audio_toolkit::list_input_devices()
        .ok()?
        .into_iter()
        .find(|d| d.name == name)
        .map(|d| d.device)
}
