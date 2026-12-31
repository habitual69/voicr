use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(
    name = "voicr",
    about = "Headless speech-to-text CLI and daemon",
    version,
    long_about = "voicr — headless speech-to-text\n\nRun without arguments to start push-to-talk mode with automatic setup.\nHotkey: Ctrl+Space (configurable).  Transcription is pasted into the active window."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,

    /// Enable verbose debug logging
    #[arg(short, long, global = true)]
    pub debug: bool,

    /// Enable cloud mode (transcription via Groq API)
    #[arg(long, global = true)]
    pub cloud: bool,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Run as a background daemon, listening on a Unix socket
    Daemon {
        /// Socket path (default: $XDG_RUNTIME_DIR/voicr/voicr.sock, or a per-user temp dir)
        #[arg(short, long)]
        socket: Option<String>,

        /// Run in the foreground instead of daemonizing
        #[arg(short, long)]
        foreground: bool,
    },

    /// Record audio and transcribe (one-shot)
    Transcribe {
        /// Read audio from a WAV file instead of the microphone
        #[arg(short, long)]
        file: Option<String>,

        /// Output file path (default: stdout)
        #[arg(short, long)]
        output: Option<String>,

        /// Maximum recording duration in seconds (0 = use audio.max_duration_secs, or a 5-minute safety cap)
        #[arg(long, default_value_t = 0)]
        duration: u64,

        /// Disable VAD (record raw audio without silence filtering)
        #[arg(long)]
        no_vad: bool,

        /// Wait for silence before auto-stopping (requires VAD)
        #[arg(long)]
        auto_stop: bool,
    },

    /// Detect the spoken language in a WAV file
    Lid {
        /// WAV file to analyze
        #[arg(short, long)]
        file: String,
    },

    /// Send a command to a running daemon
    Send {
        /// Command to send: start, stop, toggle, cancel, status, reload, shutdown
        command: String,

        /// Socket path (default: $XDG_RUNTIME_DIR/voicr/voicr.sock, or a per-user temp dir)
        #[arg(short, long)]
        socket: Option<String>,

        /// Wait for and print the daemon's response
        #[arg(short, long)]
        wait: bool,
    },

    /// Model management
    #[command(subcommand)]
    Model(ModelCommands),

    /// Configuration management
    #[command(subcommand)]
    Config(ConfigCommands),

    /// Transcription history
    #[command(subcommand)]
    History(HistoryCommands),

    /// List audio input and output devices
    Devices,

    /// Run in push-to-talk mode with a global hotkey (default: Ctrl+Space)
    Hotkey {
        /// Override the key combo (e.g. "ctrl+space", "alt+shift+r")
        #[arg(short, long)]
        combo: Option<String>,

        /// Print transcription to stdout instead of pasting into the active window
        #[arg(long)]
        no_paste: bool,
    },

    /// Print the address of the settings page, including its access token
    Ui,

    /// Run interactive setup wizard
    Setup,

    /// Manage automatic startup on system login
    #[command(subcommand)]
    Autostart(AutostartCommands),
}

#[derive(Subcommand, Debug)]
pub enum AutostartCommands {
    /// Enable autostart on system login
    Enable,

    /// Disable autostart on system login
    Disable,

    /// Check autostart status
    Status,
}

#[derive(Subcommand, Debug)]
pub enum ModelCommands {
    /// List all available models
    List,

    /// Download a model
    Download {
        /// Model ID (e.g. parakeet-tdt-0.6b-v3)
        model_id: String,
    },

    /// Delete a downloaded model
    Delete {
        /// Model ID
        model_id: String,
    },

    /// Set the active model for transcription
    Set {
        /// Model ID
        model_id: String,
    },

    /// Show detailed info about a model
    Info {
        /// Model ID
        model_id: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum ConfigCommands {
    /// Show current configuration
    Show,

    /// Set a configuration value
    Set {
        /// Config key (e.g. model.selected, audio.vad_threshold)
        key: String,
        /// Value to set
        value: String,
    },

    /// Show the path to the config file
    Path,
}

#[derive(Subcommand, Debug)]
pub enum HistoryCommands {
    /// List transcription history
    List {
        /// Maximum number of entries to show
        #[arg(short, long, default_value_t = 20)]
        limit: usize,
    },

    /// Show a specific history entry
    Get {
        /// Entry ID
        id: i64,
    },

    /// Delete a history entry
    Delete {
        /// Entry ID
        id: i64,
    },

    /// Toggle saved status of an entry
    Save {
        /// Entry ID
        id: i64,
    },

    /// Export history to JSON
    Export {
        /// Output file (default: stdout)
        #[arg(short, long)]
        output: Option<String>,
    },
}
