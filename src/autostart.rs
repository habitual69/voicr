use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// Path to the autostart entry for the current platform.
pub fn autostart_file_path() -> Result<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let config_dir = dirs::config_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
            .context("Cannot determine user config directory")?;
        Ok(config_dir.join("autostart").join("voicr.desktop"))
    }

    #[cfg(target_os = "macos")]
    {
        let home = dirs::home_dir().context("Cannot determine home directory")?;
        Ok(home
            .join("Library")
            .join("LaunchAgents")
            .join("com.voicr.daemon.plist"))
    }

    #[cfg(target_os = "windows")]
    {
        let app_data = dirs::data_dir().context("Cannot determine APPDATA directory")?;
        Ok(app_data
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup")
            .join("voicr.cmd"))
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        anyhow::bail!("Autostart is not supported on this operating system");
    }
}

/// Checks whether autostart is currently enabled.
pub fn is_enabled() -> bool {
    autostart_file_path().map(|p| p.exists()).unwrap_or(false)
}

/// Enables autostart for the current user.
pub fn enable() -> Result<()> {
    let exe = std::env::current_exe().context("Cannot determine current executable path")?;
    enable_at(&autostart_file_path()?, &exe.to_string_lossy())
}

/// Disables autostart for the current user.
pub fn disable() -> Result<()> {
    disable_at(&autostart_file_path()?)
}

fn enable_at(entry: &Path, exe: &str) -> Result<()> {
    if let Some(parent) = entry.parent() {
        fs::create_dir_all(parent)?;
    }
    #[cfg(target_os = "linux")]
    let contents = desktop_entry(exe);
    #[cfg(target_os = "macos")]
    let contents = launch_agent(exe);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let contents = startup_script(exe);

    fs::write(entry, contents).with_context(|| format!("Could not write {}", entry.display()))
}

fn disable_at(entry: &Path) -> Result<()> {
    match fs::remove_file(entry) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// XDG autostart entry (Linux).
#[cfg(any(target_os = "linux", test))]
fn desktop_entry(exe: &str) -> String {
    // The Exec value is unescaped twice: as a string, then as an argument.
    let mut quoted = String::new();
    for c in exe.chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str(r"\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Voicr\n\
         Comment=Speech-to-text daemon\n\
         Exec=\"{quoted}\" daemon\n\
         Terminal=false\n\
         Categories=Utility;Audio;\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

/// launchd agent (macOS).
#[cfg(any(target_os = "macos", test))]
fn launch_agent(exe: &str) -> String {
    let exe = exe
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
             <key>Label</key>\n\
             <string>com.voicr.daemon</string>\n\
             <key>ProgramArguments</key>\n\
             <array>\n\
                 <string>{exe}</string>\n\
                 <string>daemon</string>\n\
             </array>\n\
             <key>RunAtLoad</key>\n\
             <true/>\n\
             <key>KeepAlive</key>\n\
             <false/>\n\
         </dict>\n\
         </plist>\n"
    )
}

/// Batch file for the Startup folder (Windows).
#[cfg(any(windows, test))]
fn startup_script(exe: &str) -> String {
    // cmd reads batch files in the legacy code page unless told otherwise, which
    // breaks user names with accents or non-Latin letters.
    format!(
        "@echo off\r\nchcp 65001 >nul\r\nstart \"\" \"{}\" daemon\r\n",
        exe.replace('%', "%%")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_autostart_file_path() {
        let path = autostart_file_path().expect("should determine path");
        #[cfg(target_os = "linux")]
        assert!(path.to_string_lossy().ends_with("autostart/voicr.desktop"));
        #[cfg(target_os = "macos")]
        assert!(path
            .to_string_lossy()
            .ends_with("LaunchAgents/com.voicr.daemon.plist"));
        #[cfg(target_os = "windows")]
        assert!(path.to_string_lossy().ends_with("Startup\\voicr.cmd"));
    }

    // Works on a scratch file: the real entry belongs to the user.
    #[test]
    fn enable_and_disable_cycle() {
        let dir = crate::test_util::TempDir::new("autostart");
        let entry = dir.join("startup").join("voicr-entry");

        disable_at(&entry).expect("disabling twice is fine");
        enable_at(&entry, "/opt/voicr").expect("enable should succeed");
        let content = fs::read_to_string(&entry).expect("content should be readable");
        assert!(content.contains("/opt/voicr") && content.contains("daemon"));
        disable_at(&entry).expect("disable should succeed");
        assert!(!entry.exists());
    }

    #[test]
    fn special_characters_in_the_path_are_escaped() {
        let entry = desktop_entry(r#"/opt/my "app"/$x/50%/a\b"#);
        let exec = r#"Exec="/opt/my \\"app\\"/\\$x/50%%/a\\\\b" daemon"#;
        assert!(entry.contains(exec), "{entry}");
        assert!(launch_agent("/a&b<c>").contains("<string>/a&amp;b&lt;c&gt;</string>"));
        let script = startup_script(r"C:\Users\Zoë\50%\voicr.exe");
        assert!(script.contains("start \"\" \"C:\\Users\\Zoë\\50%%\\voicr.exe\" daemon\r\n"));
    }
}
