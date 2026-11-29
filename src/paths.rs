use anyhow::Result;
use std::path::PathBuf;

/// Returns the voicr data directory: ~/.local/share/voicr (Linux/macOS) or %APPDATA%\voicr (Windows)
pub fn data_dir() -> Result<PathBuf> {
    let base = dirs::data_local_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".local").join("share")))
        .ok_or_else(|| anyhow::anyhow!("Cannot determine data directory"))?;
    Ok(base.join("voicr"))
}

/// Returns the voicr config directory: ~/.config/voicr (Linux/macOS) or %APPDATA%\voicr (Windows)
pub fn config_dir() -> Result<PathBuf> {
    let base = dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .ok_or_else(|| anyhow::anyhow!("Cannot determine config directory"))?;
    Ok(base.join("voicr"))
}

pub fn config_file() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.toml"))
}

pub fn models_dir() -> Result<PathBuf> {
    Ok(data_dir()?.join("models"))
}

pub fn recordings_dir() -> Result<PathBuf> {
    Ok(data_dir()?.join("recordings"))
}

pub fn history_db_path() -> Result<PathBuf> {
    Ok(data_dir()?.join("history.db"))
}

pub fn socket_path() -> PathBuf {
    #[cfg(windows)]
    return PathBuf::from(r"\\.\pipe\voicr");
    #[cfg(unix)]
    {
        // Prefer the per-user runtime directory (mode 0700, cleared at logout).
        // Falling back to /tmp keeps the socket per-user too, so two accounts
        // never share a control socket.
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            let dir = PathBuf::from(dir);
            if dir.is_dir() {
                return dir.join("voicr").join("voicr.sock");
            }
        }
        let uid = unsafe { libc::getuid() };
        std::env::temp_dir()
            .join(format!("voicr-{}", uid))
            .join("voicr.sock")
    }
    #[cfg(not(any(unix, windows)))]
    return std::env::temp_dir().join("voicr.sock");
}

pub fn pid_path() -> PathBuf {
    #[cfg(unix)]
    {
        // Keep the PID file beside the socket so it is per-user as well.
        socket_path().with_file_name("voicr.pid")
    }
    #[cfg(not(unix))]
    {
        std::env::temp_dir().join("voicr.pid")
    }
}

pub fn daemon_log_path() -> Result<PathBuf> {
    Ok(data_dir()?.join("daemon.log"))
}

/// Ensure all required directories exist
pub fn ensure_dirs() -> Result<()> {
    std::fs::create_dir_all(config_dir()?)?;
    std::fs::create_dir_all(data_dir()?)?;
    std::fs::create_dir_all(models_dir()?)?;
    std::fs::create_dir_all(recordings_dir()?)?;

    // The control socket lives in a per-user directory that only this user can
    // traverse. Create it now and lock it down before the daemon binds.
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        if let Some(parent) = socket_path().parent() {
            std::fs::create_dir_all(parent)?;
            let metadata = std::fs::symlink_metadata(parent)?;
            let uid = unsafe { libc::getuid() };
            if !metadata.is_dir() {
                anyhow::bail!(
                    "Refusing to use {:?} for the control socket: not a directory",
                    parent
                );
            }
            if metadata.uid() != uid {
                anyhow::bail!(
                    "Refusing to use {:?} for the control socket: not owned by the current user",
                    parent
                );
            }
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }

    Ok(())
}
