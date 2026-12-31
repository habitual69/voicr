use anyhow::Result;
use std::path::PathBuf;

/// Returns the voicr data directory: ~/.local/share/voicr (Linux),
/// ~/Library/Application Support/voicr (macOS) or %LOCALAPPDATA%\voicr (Windows).
/// The environment variable VOICR_DATA_DIR overrides it.
pub fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = dir_from_env("VOICR_DATA_DIR") {
        return Ok(dir);
    }
    let base = dirs::data_local_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".local").join("share")))
        .ok_or_else(|| anyhow::anyhow!("Cannot determine data directory"))?;
    Ok(base.join("voicr"))
}

/// Returns the voicr config directory: ~/.config/voicr (Linux),
/// ~/Library/Application Support/voicr (macOS) or %APPDATA%\voicr (Windows).
/// The environment variable VOICR_CONFIG_DIR overrides it.
pub fn config_dir() -> Result<PathBuf> {
    if let Some(dir) = dir_from_env("VOICR_CONFIG_DIR") {
        return Ok(dir);
    }
    let base = dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .ok_or_else(|| anyhow::anyhow!("Cannot determine config directory"))?;
    Ok(base.join("voicr"))
}

fn dir_from_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

pub fn config_file() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.toml"))
}

pub fn models_dir() -> Result<PathBuf> {
    Ok(data_dir()?.join("models"))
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
        data_dir()
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("voicr.pid")
    }
}

/// Size at which the daemon log is moved aside when the daemon starts.
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// Open the daemon log for appending, keeping at most one older file.
pub fn open_daemon_log() -> Result<(PathBuf, std::fs::File)> {
    let path = data_dir()?.join("daemon.log");
    let file = open_log(&path, MAX_LOG_BYTES)?;
    Ok((path, file))
}

fn open_log(path: &std::path::Path, max_bytes: u64) -> std::io::Result<std::fs::File> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > max_bytes) {
        // Fails while a running daemon has the file open on Windows; it is then
        // rotated on a later start.
        let _ = std::fs::rename(path, path.with_extension("log.old"));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
}

/// Ensure all required directories exist
pub fn ensure_dirs() -> Result<()> {
    std::fs::create_dir_all(config_dir()?)?;
    std::fs::create_dir_all(data_dir()?)?;
    std::fs::create_dir_all(models_dir()?)?;

    // Transcripts, recordings, logs and API keys are nobody else's business.
    // On Windows both directories are inside the user's private profile.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for dir in [config_dir()?, data_dir()?] {
            if let Err(e) = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)) {
                log::warn!("Could not make {} private: {}", dir.display(), e);
            }
        }
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    #[test]
    fn large_logs_are_rotated() {
        let dir = crate::test_util::TempDir::new("log");
        let path = dir.join("daemon.log");
        open_log(&path, 4).unwrap().write_all(b"12345").unwrap();
        open_log(&path, 4).unwrap().write_all(b"new").unwrap();
        open_log(&path, 4).unwrap().write_all(b"!").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new!");
        assert_eq!(std::fs::read(dir.join("daemon.log.old")).unwrap(), b"12345");
    }
}
