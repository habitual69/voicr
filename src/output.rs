//! Where a finished transcript goes: the `[output]` section of the config.

use crate::config::{OutputConfig, OutputMethod};
use crate::sync::LockExt;
use anyhow::{Context, Result};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

/// Deliver a transcript the way `output.method` asks for. Returns false for the
/// default method, where each command has its own idea of "output": the hotkey
/// pastes, `transcribe` prints.
pub fn deliver(settings: &OutputConfig, text: &str) -> Result<bool> {
    match settings.method {
        OutputMethod::Stdout => Ok(false),
        OutputMethod::Clipboard => set_clipboard(text).map(|()| true),
        OutputMethod::File => {
            let path = settings
                .file_path
                .as_deref()
                .context("output.method is \"file\" but output.file_path is not set")?;
            append_line(Path::new(path), text).map(|()| true)
        }
    }
}

/// Append, so that a file collects all takes rather than only the last one.
fn append_line(path: &Path, text: &str) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("Could not open {}", path.display()))?;
    file.write_all(format!("{text}\n").as_bytes())?;
    Ok(())
}

/// Put text on the system clipboard.
pub fn set_clipboard(text: &str) -> Result<()> {
    // On Wayland, `wl-copy` stays in the background to serve the clipboard.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        use std::process::{Command, Stdio};
        if let Ok(mut child) = Command::new("wl-copy")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(text.as_bytes())?;
            }
            // It forks once it has read the text, so this returns promptly.
            if child.wait().is_ok_and(|status| status.success()) {
                return Ok(());
            }
        }
    }

    // On X11 the text is gone once its owner is dropped, so keep the handle.
    static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);
    let mut clipboard = CLIPBOARD.locked();
    if clipboard.is_none() {
        *clipboard = Some(arboard::Clipboard::new().context("Clipboard is not available")?);
    }
    let result = match clipboard.as_mut() {
        Some(clipboard) => clipboard.set_text(text),
        None => Ok(()),
    };
    if result.is_err() {
        *clipboard = None; // e.g. the X server restarted
    }
    result.context("Could not write to the clipboard")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_output_appends() {
        let dir = crate::test_util::TempDir::new("output");
        let path = dir.join("out.txt");
        let mut settings = OutputConfig {
            method: OutputMethod::File,
            ..Default::default()
        };
        assert!(deliver(&settings, "one").is_err(), "no path configured");

        settings.file_path = Some(path.to_string_lossy().into_owned());
        assert!(deliver(&settings, "one").unwrap());
        assert!(deliver(&settings, "two").unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");

        settings.method = OutputMethod::Stdout;
        assert!(!deliver(&settings, "three").unwrap());
    }
}
