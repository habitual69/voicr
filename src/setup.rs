//! First-run auto-setup: downloads the default model and installs OS-level
//! dependencies (wtype on Wayland, input-group membership for evdev).

use crate::config::{update_config, Config};
use crate::managers::model::{DownloadProgress, ModelManager};
use crate::sync::LockExt;
use anyhow::Result;
use std::sync::{Arc, Mutex};

pub const DEFAULT_MODEL: &str = "parakeet-tdt-0.6b-v3";

/// Run all setup steps. Called before the hotkey loop starts.
pub async fn ensure_ready(config: &Arc<Mutex<Config>>, model_manager: &ModelManager) -> Result<()> {
    ensure_selected_model(config, model_manager).await?;

    #[cfg(target_os = "linux")]
    ensure_linux_setup();

    #[cfg(target_os = "macos")]
    check_macos_accessibility();

    Ok(())
}

pub async fn run_interactive_setup(shared: Arc<Mutex<Config>>) -> Result<()> {
    use std::io::Write;
    // Answers are collected here and saved together at the end.
    let mut config = shared.locked().clone();

    println!("--- Voicr Interactive Setup ---");
    print!("Use Cloud Mode (Groq API) instead of local models? (y/N): ");
    std::io::stdout().flush()?;
    let mut input = String::new();
    std::io::stdin().read_line(&mut input)?;

    if input.trim().eq_ignore_ascii_case("y") {
        config.cloud.enabled = true;
        config.cloud.provider = crate::config::CloudProvider::Groq;
        print!("Enter Groq API Key: ");
        std::io::stdout().flush()?;
        let mut key = String::new();
        std::io::stdin().read_line(&mut key)?;
        let key = key.trim();
        if !key.is_empty() {
            config.cloud.groq_api_key = Some(key.to_string());
            println!("API key saved.");
        } else {
            println!("No API key provided. Cloud mode will fail until a key is set.");
        }

        println!("\nAvailable Groq Models:");
        println!("1) whisper-large-v3-turbo (default, fast)");
        println!("2) whisper-large-v3 (most accurate)");
        print!("Select a model (1 or 2, default: 1): ");
        std::io::stdout().flush()?;

        let mut model_choice = String::new();
        std::io::stdin().read_line(&mut model_choice)?;

        if model_choice.trim() == "2" {
            config.cloud.model = "whisper-large-v3".to_string();
            println!("Selected: whisper-large-v3");
        } else {
            config.cloud.model = "whisper-large-v3-turbo".to_string();
            println!("Selected: whisper-large-v3-turbo");
        }

        println!("Cloud mode enabled.");
    } else {
        config.cloud.enabled = false;
        println!("Local mode selected. Local models will be used.");
    }

    let cloud = config.cloud;
    update_config(&shared, |config| {
        config.cloud = cloud;
        Ok(())
    })?;

    let models = ModelManager::new(crate::paths::models_dir()?, shared.clone(), None)?;
    ensure_ready(&shared, &models).await?;
    crate::client::notify_config_changed().await;

    println!("Setup complete!");
    Ok(())
}

// ── Model ─────────────────────────────────────────────────────────────────────

/// Make sure the selected model is installed. Selects the default one first if
/// nothing is selected yet.
async fn ensure_selected_model(
    config: &Arc<Mutex<Config>>,
    model_manager: &ModelManager,
) -> Result<()> {
    if config.locked().cloud.active() {
        return Ok(());
    }

    let mut selected = config.locked().model.selected.clone();
    if selected.is_empty() {
        model_manager.set_active_model(DEFAULT_MODEL)?;
        selected = DEFAULT_MODEL.to_string();
    }

    let Some(info) = model_manager.get_model_info(&selected) else {
        anyhow::bail!(
            "The selected model '{}' does not exist. Choose one with: voicr model set <id>",
            selected
        );
    };
    if info.is_downloaded {
        eprintln!("Model: {} (ready)", info.name);
        return Ok(());
    }

    eprintln!(
        "Downloading model: {} ({} MB) — first run only...",
        info.name, info.size_mb
    );
    // A second manager, because the progress callback is set at construction.
    let downloader = ModelManager::new(
        crate::paths::models_dir()?,
        config.clone(),
        Some(progress_printer()),
    )?;
    downloader.download_model(&selected).await?;
    eprintln!("\nModel downloaded");

    model_manager.update_download_status();
    Ok(())
}

/// Shows download progress on a terminal line that updates in place.
pub fn progress_printer() -> Arc<dyn Fn(DownloadProgress) + Send + Sync> {
    let last = Mutex::new(None);
    Arc::new(move |p: DownloadProgress| {
        let step = (p.percentage / 5.0) as u64;
        let mut last = last.locked();
        if *last != Some(step) {
            *last = Some(step);
            eprint!(
                "\r  {:.0}%  ({:.1} / {:.1} MB)   ",
                p.percentage,
                p.downloaded as f64 / 1_048_576.0,
                p.total as f64 / 1_048_576.0,
            );
        }
    })
}

// ── Linux setup ───────────────────────────────────────────────────────────────

#[cfg(target_os = "linux")]
fn ensure_linux_setup() {
    // ydotool injects keystrokes via /dev/uinput — works on all compositors
    // (GNOME doesn't support virtual keyboard protocol that wtype needs)
    if !cmd_exists("ydotool") {
        eprintln!("Installing ydotool...");
        if !try_install("ydotool") {
            eprintln!("Could not auto-install ydotool.");
            eprintln!("  Install manually:  sudo apt install ydotool");
        }
    }

    // /dev/uinput must be accessible to the input group.
    // By default Ubuntu sets it as root:root 0600 — fix with a udev rule.
    ensure_uinput_group_access();

    // Check input group for THIS process (not just login session config)
    if !current_process_in_input_group() {
        // Check if the user IS in the group in system config but session hasn't loaded it
        if user_configured_in_input_group() {
            // Group was added in a previous run — just re-exec via `sg input` to activate it
            // without requiring a full re-login.
            eprintln!("Activating input group (no re-login needed)...");
            reexec_with_input_group();
            // reexec_with_input_group calls process::exit, so we never get here
        }

        // Not in the group at all — add the user, then re-exec
        eprintln!("Setting up global hotkey access (evdev)...");
        if try_add_to_input_group() {
            eprintln!("Added to 'input' group.");
            eprintln!("Activating now (no re-login needed)...");
            reexec_with_input_group();
        } else {
            eprintln!("Could not add to 'input' group automatically.");
            eprintln!("  Run once:  sudo usermod -aG input $USER   (then re-login)");
            eprintln!("  Until then, press Enter in this terminal to toggle recording.");
        }
    } else {
        eprintln!("Input group (global hotkey) ready");
    }
}

/// Run as root: hand /dev/uinput to the `input` group now, and install a udev
/// rule so that it stays that way after a reboot. A fixed text without any
/// outside input: nothing another user controls may end up in a root shell.
#[cfg(target_os = "linux")]
const UINPUT_SETUP: &str = r#"
printf '%s\n' 'KERNEL=="uinput", GROUP="input", MODE="0660"' > /etc/udev/rules.d/99-voicr-uinput.rules &&
udevadm control --reload-rules
chgrp input /dev/uinput && chmod 0660 /dev/uinput
"#;

/// Ensure /dev/uinput is accessible to the `input` group.
/// Ubuntu sets /dev/uinput as root:root 0600 by default.
#[cfg(target_os = "linux")]
fn ensure_uinput_group_access() {
    if !std::path::Path::new("/dev/uinput").exists() {
        return;
    }
    // Already accessible?
    if std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/uinput")
        .is_ok()
    {
        return;
    }

    eprintln!("Granting input group access to /dev/uinput (one-time setup)...");

    let run_as_root = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .args(["sh", "-c", UINPUT_SETUP])
            .status()
            .is_ok_and(|s| s.success())
    };
    let chmod_ok = run_as_root("pkexec", &[]) || run_as_root("sudo", &["-n"]);

    if chmod_ok {
        eprintln!("/dev/uinput accessible (input group)");
    } else {
        eprintln!("Could not set /dev/uinput permissions automatically.");
        eprintln!("  Run once:");
        eprintln!("    echo 'KERNEL==\"uinput\", GROUP=\"input\", MODE=\"0660\"' | sudo tee /etc/udev/rules.d/99-voicr-uinput.rules");
        eprintln!(
            "    sudo udevadm control --reload-rules && sudo udevadm trigger --name-match=uinput"
        );
    }
}

/// Check if THIS running process has the input group in its supplementary groups.
/// Uses `id -Gn` which reflects the actual kernel-level groups for the current process,
/// not just what's stored in /etc/group.
#[cfg(target_os = "linux")]
fn current_process_in_input_group() -> bool {
    std::process::Command::new("id")
        .arg("-Gn")
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .any(|g| g == "input")
        })
        .unwrap_or(false)
}

/// Check if the user account is listed in the input group in /etc/group.
/// This is true even before a re-login / sg session.
#[cfg(target_os = "linux")]
fn user_configured_in_input_group() -> bool {
    let user = match std::env::var("USER").ok().filter(|u| !u.is_empty()) {
        Some(u) => u,
        None => return false,
    };
    // `getent group input` prints: input:x:GID:user1,user2,...
    std::process::Command::new("getent")
        .args(["group", "input"])
        .output()
        .map(|o| {
            let line = String::from_utf8_lossy(&o.stdout);
            line.split(':')
                .nth(3)
                .unwrap_or("")
                .split(',')
                .any(|u| u.trim() == user)
        })
        .unwrap_or(false)
}

/// Re-exec the current process under `sg input -c "..."` so the input group is
/// active immediately, without requiring the user to log out.
/// This function does not return — it calls process::exit.
#[cfg(target_os = "linux")]
fn reexec_with_input_group() {
    let exe = match std::env::current_exe() {
        Ok(p) => p.to_string_lossy().to_string(),
        Err(_) => {
            eprintln!("  (could not find current executable — please re-login)");
            return;
        }
    };
    // `sg` takes a shell command line, so quote every part of it.
    let cmd = std::iter::once(exe)
        .chain(std::env::args().skip(1))
        .map(|part| format!("'{}'", part.replace('\'', r"'\''")))
        .collect::<Vec<_>>()
        .join(" ");

    let status = std::process::Command::new("sg")
        .args(["input", "-c", &cmd])
        .status()
        .unwrap_or_else(|e| {
            eprintln!("  sg failed: {} — please re-login for hotkey to work", e);
            std::process::exit(1);
        });
    std::process::exit(status.code().unwrap_or(0));
}

#[cfg(target_os = "linux")]
fn try_add_to_input_group() -> bool {
    let user = match std::env::var("USER") {
        Ok(u) if !u.is_empty() => u,
        _ => return false,
    };

    // pkexec shows a graphical auth dialog
    if std::process::Command::new("pkexec")
        .args(["usermod", "-aG", "input", &user])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        return true;
    }

    // sudo -n = passwordless sudo (works if user has NOPASSWD in sudoers)
    std::process::Command::new("sudo")
        .args(["-n", "usermod", "-aG", "input", &user])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
pub fn cmd_exists(name: &str) -> bool {
    std::process::Command::new("which")
        .arg(name)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
fn try_install(pkg: &str) -> bool {
    // Try pkexec apt-get (graphical auth, works on GNOME/KDE)
    if std::process::Command::new("pkexec")
        .args(["apt-get", "install", "-y", pkg])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
    {
        return true;
    }

    // Try sudo -n (passwordless)
    std::process::Command::new("sudo")
        .args(["-n", "apt-get", "install", "-y", pkg])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

// ── macOS setup ───────────────────────────────────────────────────────────────

#[cfg(target_os = "macos")]
fn check_macos_accessibility() {
    // rdev requires Accessibility permissions on macOS.
    // We can't check this programmatically without extra deps, so just remind.
    eprintln!(
        "macOS: if the hotkey does not work, grant Accessibility access to your terminal:\n\
         System Settings -> Privacy & Security -> Accessibility"
    );
}
