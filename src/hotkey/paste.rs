//! Getting text into the focused application.

use crate::output::set_clipboard;
use anyhow::Result;

/// Paste `text` into the focused window once the keys of the hotkey are up.
pub fn paste_text(text: &str, append_trailing_space: bool) -> Result<()> {
    let pasted = if append_trailing_space {
        format!("{} ", text)
    } else {
        text.to_string()
    };

    // The modifier state is unknown here, so give the user time to let go.
    #[cfg(not(target_os = "windows"))]
    std::thread::sleep(std::time::Duration::from_millis(200));

    #[cfg(target_os = "linux")]
    return paste_linux(&pasted);

    #[cfg(target_os = "macos")]
    return paste_macos(&pasted);

    #[cfg(target_os = "windows")]
    return paste_windows(&pasted);

    #[allow(unreachable_code)]
    Err(anyhow::anyhow!("paste not supported on this platform"))
}

/// Linux paste strategy — auto-detected by text content:
///
/// Single-line ASCII text — zero-latency keystroke typing:
///   1. dotool   stdin pipe, no daemon, uinput-based
///   2. ydotool  uinput via daemon, works everywhere incl. GNOME Wayland
///   3. wtype    Wayland virtual keyboard (wlroots only)
///   4. xdotool  X11 / XWayland
///
/// Everything else (Unicode, or several lines, which typing would turn into
/// presses of Enter) — clipboard + Ctrl+V:
///   1. wtype    Unicode-safe direct typing (wlroots only, no clipboard needed)
///   2. clipboard + ydotool/xdotool/dotool Ctrl+V
///   3. clipboard only (manual paste)
#[cfg(target_os = "linux")]
fn paste_linux(text: &str) -> Result<()> {
    // Typed text goes out as key presses, and to dotool as one line of a
    // command stream: a line break in it would start a new command.
    let single_line = !text.contains(['\n', '\r']);
    if text.is_ascii() && single_line {
        // Fast keystroke path — no clipboard, no delay
        if type_text_dotool(text) {
            eprintln!("[paste] via dotool");
            return Ok(());
        }
        if type_text_ydotool(text) {
            eprintln!("[paste] via ydotool");
            return Ok(());
        }
        if type_text_wtype(text) {
            eprintln!("[paste] via wtype");
            return Ok(());
        }
        if type_text_xdotool(text) {
            eprintln!("[paste] via xdotool");
            return Ok(());
        }
    } else {
        // Unicode path — clipboard + Ctrl+V is the only reliable option
        // wtype can type Unicode directly on wlroots compositors (no clipboard needed)
        if single_line && type_text_wtype(text) {
            eprintln!("[paste] via wtype");
            return Ok(());
        }
        if let Ok(()) = set_clipboard(text) {
            std::thread::sleep(std::time::Duration::from_millis(80));
            if ctrl_v_ydotool() {
                eprintln!("[paste] via clipboard + ydotool Ctrl+V");
                return Ok(());
            }
            if ctrl_v_xdotool() {
                eprintln!("[paste] via clipboard + xdotool Ctrl+V");
                return Ok(());
            }
            if ctrl_v_dotool() {
                eprintln!("[paste] via clipboard + dotool Ctrl+V");
                return Ok(());
            }
        }
    }

    // Last resort: clipboard only
    set_clipboard(text)?;
    eprintln!("[paste] clipboard only — press Ctrl+V to paste (no typing tool available)");
    Ok(())
}

/// Simulate Ctrl+V via ydotool (works on Wayland and X11 via uinput).
#[cfg(target_os = "linux")]
fn ctrl_v_ydotool() -> bool {
    if !crate::setup::cmd_exists("ydotool") {
        return false;
    }
    let _ = ensure_ydotoold();
    // ydotool 1.x takes raw key codes (29 = left Ctrl, 47 = V; 1 = down), the
    // 0.1 series takes names. 1.x accepts a name without an error but presses
    // nothing, so look at which syntax the help describes.
    let help = std::process::Command::new("ydotool")
        .args(["key", "--help"])
        .output();
    let uses_key_codes = help.is_ok_and(|help| {
        let mut text = help.stdout;
        text.extend(help.stderr);
        String::from_utf8_lossy(&text)
            .to_lowercase()
            .contains("keycode")
    });
    let keys: &[&str] = if uses_key_codes {
        &["key", "29:1", "47:1", "47:0", "29:0"]
    } else {
        &["key", "ctrl+v"]
    };
    std::process::Command::new("ydotool")
        .args(keys)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Simulate Ctrl+V via xdotool (X11 / XWayland).
#[cfg(target_os = "linux")]
fn ctrl_v_xdotool() -> bool {
    if !crate::setup::cmd_exists("xdotool") {
        return false;
    }
    std::process::Command::new("xdotool")
        .args(["key", "ctrl+v"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Simulate Ctrl+V via dotool stdin pipe.
#[cfg(target_os = "linux")]
fn ctrl_v_dotool() -> bool {
    use std::io::Write;
    if !crate::setup::cmd_exists("dotool") {
        return false;
    }
    let Ok(mut child) = std::process::Command::new("dotool")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = writeln!(stdin, "key ctrl+v");
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

/// Type via dotool (stdin pipe, no daemon needed, uses /dev/uinput).
/// `echo "type hello" | dotool`
#[cfg(target_os = "linux")]
fn type_text_dotool(text: &str) -> bool {
    use std::io::Write;
    if !crate::setup::cmd_exists("dotool") {
        return false;
    }
    let Ok(mut child) = std::process::Command::new("dotool")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        // dotool protocol: "type <text>\n"
        let _ = writeln!(stdin, "type {}", text);
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

/// Type via ydotool (uinput daemon). Auto-starts ydotoold if needed.
#[cfg(target_os = "linux")]
fn type_text_ydotool(text: &str) -> bool {
    if !crate::setup::cmd_exists("ydotool") {
        return false;
    }
    let _ = ensure_ydotoold();
    let out = std::process::Command::new("ydotool")
        .args(["type", "--"])
        .arg(text)
        .output();
    match out {
        Ok(o) if o.status.success() => true,
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr);
            if !err.is_empty() {
                eprintln!("[paste] ydotool error: {}", err.trim());
            }
            false
        }
        Err(e) => {
            eprintln!("[paste] ydotool failed: {}", e);
            false
        }
    }
}

/// Return the full path to ydotoold, searching common install locations.
#[cfg(target_os = "linux")]
fn find_ydotoold() -> Option<std::path::PathBuf> {
    let candidates = [
        "/usr/bin/ydotoold",
        "/usr/local/bin/ydotoold",
        "/usr/sbin/ydotoold",
        "/usr/local/sbin/ydotoold",
    ];
    for p in &candidates {
        if std::path::Path::new(p).exists() {
            return Some(std::path::PathBuf::from(p));
        }
    }
    // Also try PATH-based lookup
    if let Ok(out) = std::process::Command::new("which")
        .arg("ydotoold")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .output()
    {
        if out.status.success() {
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !path.is_empty() {
                return Some(std::path::PathBuf::from(path));
            }
        }
    }
    None
}

/// Start ydotoold daemon if not already running.
/// Returns true if the daemon is running after this call.
#[cfg(target_os = "linux")]
pub(super) fn ensure_ydotoold() -> bool {
    let running = std::process::Command::new("pgrep")
        .args(["-x", "ydotoold"])
        .stdout(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if running {
        return true;
    }

    let Some(bin) = find_ydotoold() else {
        return false;
    };

    eprintln!("[paste] starting ydotoold daemon ({})...", bin.display());
    match std::process::Command::new(&bin)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(_) => {
            std::thread::sleep(std::time::Duration::from_millis(600));
            // Confirm it's now running
            let ok = std::process::Command::new("pgrep")
                .args(["-x", "ydotoold"])
                .stdout(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                eprintln!("[paste] ydotoold daemon started");
            } else {
                eprintln!("[paste] ydotoold started but pgrep didn't find it (may be fine)");
            }
            true
        }
        Err(e) => {
            eprintln!("[paste] could not start ydotoold: {}", e);
            false
        }
    }
}

/// Type via wtype (Wayland virtual keyboard — wlroots compositors, NOT GNOME).
#[cfg(target_os = "linux")]
fn type_text_wtype(text: &str) -> bool {
    std::process::Command::new("wtype")
        .arg("--")
        .arg(text)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Type via xdotool (X11 / XWayland).
#[cfg(target_os = "linux")]
fn type_text_xdotool(text: &str) -> bool {
    std::process::Command::new("xdotool")
        .args(["type", "--clearmodifiers", "--delay", "0", "--"])
        .arg(text)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn run_cmd(prog: &str, args: &[&str]) -> bool {
    std::process::Command::new(prog)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
fn paste_macos(text: &str) -> Result<()> {
    // Try to type directly via osascript keystroke. It drops characters outside
    // ASCII and presses Return for line breaks, so other text is pasted.
    if text.is_ascii() && !text.contains(['\n', '\r']) {
        let script = format!(
            "tell application \"System Events\" to keystroke \"{}\"",
            text.replace('\\', "\\\\").replace('"', "\\\"")
        );
        if run_cmd("osascript", &["-e", &script]) {
            return Ok(());
        }
    }
    // Clipboard + Cmd+V
    set_clipboard(text)?;
    std::thread::sleep(std::time::Duration::from_millis(80));
    if run_cmd(
        "osascript",
        &[
            "-e",
            "tell application \"System Events\" to keystroke \"v\" using {command down}",
        ],
    ) {
        return Ok(());
    }
    eprintln!("[paste] text in clipboard — press Cmd+V to paste");
    Ok(())
}

/// A modifier of the hotkey that is still down would turn Ctrl+V into another
/// shortcut. Someone who keeps it down gets the text after the timeout anyway.
#[cfg(target_os = "windows")]
fn wait_for_modifiers_released() {
    use super::listener::{actual_modifiers, Modifiers};
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_millis(280);
    while actual_modifiers().is_some_and(|held| held != Modifiers::default())
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(target_os = "windows")]
fn paste_windows(text: &str) -> Result<()> {
    use rdev::{simulate, EventType, Key};

    set_clipboard(text)?;

    wait_for_modifiers_released();

    // Simulate Ctrl+V directly — no process spawn, no window flash, no focus steal
    let _ = simulate(&EventType::KeyPress(Key::ControlLeft));
    let _ = simulate(&EventType::KeyPress(Key::KeyV));
    std::thread::sleep(std::time::Duration::from_millis(20));
    let _ = simulate(&EventType::KeyRelease(Key::KeyV));
    let _ = simulate(&EventType::KeyRelease(Key::ControlLeft));

    Ok(())
}
