//! Global push-to-talk hotkey mode.

mod listener;
mod paste;

pub use listener::{spawn as spawn_listener, Modifiers};
pub use paste::paste_text;

use crate::config::Config;
use crate::managers::{model::ModelManager, transcription::TranscriptionManager};
use crate::microphone::Microphone;
use crate::sync::LockExt;
use anyhow::Result;
use log::warn;
use rdev::Key;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex,
};

// ── Display server detection ──────────────────────────────────────────────────

#[derive(Clone, PartialEq)]
pub enum DisplayServer {
    X11,
    Wayland,
    Other,
}

pub fn detect_display_server() -> DisplayServer {
    if std::env::var("WAYLAND_DISPLAY").is_ok() {
        DisplayServer::Wayland
    } else if std::env::var("DISPLAY").is_ok() {
        DisplayServer::X11
    } else {
        DisplayServer::Other
    }
}

// ── Hotkey combo parsing ──────────────────────────────────────────────────────

#[derive(Clone, Debug)]
pub struct ParsedHotkey {
    pub modifiers: Modifiers,
    pub trigger: Key,
    /// The trigger as written, like "space". Used to look up its evdev code.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub trigger_str: String,
}

impl ParsedHotkey {
    fn same_keys(&self, other: &Self) -> bool {
        self.modifiers == other.modifiers && self.trigger == other.trigger
    }
}

pub fn parse_combo(combo: &str) -> Result<ParsedHotkey> {
    let mut modifiers = Modifiers::default();
    let mut trigger: Option<Key> = None;
    let mut trigger_str = String::new();

    for part in combo.to_lowercase().split('+') {
        match part.trim() {
            "ctrl" | "control" => modifiers.ctrl = true,
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            "meta" | "super" | "win" | "cmd" | "command" => modifiers.meta = true,
            "" => anyhow::bail!("Incomplete key combination '{}'", combo),
            key => {
                if trigger.is_some() {
                    anyhow::bail!("More than one key besides the modifiers in '{}'", combo);
                }
                trigger = Some(parse_trigger_key(key)?);
                trigger_str = key.to_string();
            }
        }
    }

    Ok(ParsedHotkey {
        modifiers,
        trigger: trigger.ok_or_else(|| anyhow::anyhow!("No trigger key in '{}'", combo))?,
        trigger_str,
    })
}

fn parse_trigger_key(s: &str) -> Result<Key> {
    Ok(match s {
        "space" => Key::Space,
        "tab" => Key::Tab,
        "escape" | "esc" => Key::Escape,
        "backspace" => Key::Backspace,
        "return" | "enter" => Key::Return,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        c if c.len() == 1 => match c.chars().next().unwrap() {
            'a' => Key::KeyA,
            'b' => Key::KeyB,
            'c' => Key::KeyC,
            'd' => Key::KeyD,
            'e' => Key::KeyE,
            'f' => Key::KeyF,
            'g' => Key::KeyG,
            'h' => Key::KeyH,
            'i' => Key::KeyI,
            'j' => Key::KeyJ,
            'k' => Key::KeyK,
            'l' => Key::KeyL,
            'm' => Key::KeyM,
            'n' => Key::KeyN,
            'o' => Key::KeyO,
            'p' => Key::KeyP,
            'q' => Key::KeyQ,
            'r' => Key::KeyR,
            's' => Key::KeyS,
            't' => Key::KeyT,
            'u' => Key::KeyU,
            'v' => Key::KeyV,
            'w' => Key::KeyW,
            'x' => Key::KeyX,
            'y' => Key::KeyY,
            'z' => Key::KeyZ,
            ch => anyhow::bail!("Unsupported key '{}'", ch),
        },
        other => anyhow::bail!("Unknown key '{}'", other),
    })
}

// ── evdev trigger key mapping (Linux only) ────────────────────────────────────

#[cfg(target_os = "linux")]
fn evdev_key(s: &str) -> Option<evdev::Key> {
    use evdev::Key as EK;
    Some(match s {
        "space" => EK::KEY_SPACE,
        "tab" => EK::KEY_TAB,
        "escape" | "esc" => EK::KEY_ESC,
        "backspace" => EK::KEY_BACKSPACE,
        "return" | "enter" => EK::KEY_ENTER,
        "f1" => EK::KEY_F1,
        "f2" => EK::KEY_F2,
        "f3" => EK::KEY_F3,
        "f4" => EK::KEY_F4,
        "f5" => EK::KEY_F5,
        "f6" => EK::KEY_F6,
        "f7" => EK::KEY_F7,
        "f8" => EK::KEY_F8,
        "f9" => EK::KEY_F9,
        "f10" => EK::KEY_F10,
        "f11" => EK::KEY_F11,
        "f12" => EK::KEY_F12,
        "a" => EK::KEY_A,
        "b" => EK::KEY_B,
        "c" => EK::KEY_C,
        "d" => EK::KEY_D,
        "e" => EK::KEY_E,
        "f" => EK::KEY_F,
        "g" => EK::KEY_G,
        "h" => EK::KEY_H,
        "i" => EK::KEY_I,
        "j" => EK::KEY_J,
        "k" => EK::KEY_K,
        "l" => EK::KEY_L,
        "m" => EK::KEY_M,
        "n" => EK::KEY_N,
        "o" => EK::KEY_O,
        "p" => EK::KEY_P,
        "q" => EK::KEY_Q,
        "r" => EK::KEY_R,
        "s" => EK::KEY_S,
        "t" => EK::KEY_T,
        "u" => EK::KEY_U,
        "v" => EK::KEY_V,
        "w" => EK::KEY_W,
        "x" => EK::KEY_X,
        "y" => EK::KEY_Y,
        "z" => EK::KEY_Z,
        _ => return None,
    })
}

// ── Bindings and signals ──────────────────────────────────────────────────────

/// Hold-to-talk signal: `start = true` on key press, `false` on release.
/// `model` carries a per-language profile's model id (None for the main combo).
#[derive(Clone, Debug)]
pub struct HotkeySignal {
    pub start: bool,
    pub model: Option<String>,
}

/// One global combo and the model it activates (`None` = current selection).
#[derive(Clone, Debug)]
pub struct HotkeyBinding {
    pub hotkey: ParsedHotkey,
    pub model: Option<String>,
}

/// The main combo followed by the language profiles. Unusable and duplicate
/// profiles are skipped with a warning.
pub fn build_bindings(
    main: ParsedHotkey,
    profiles: &[crate::config::HotkeyProfile],
) -> Vec<HotkeyBinding> {
    let mut bindings = vec![HotkeyBinding {
        hotkey: main,
        model: None,
    }];
    for profile in profiles {
        if profile.combo.trim().is_empty() || profile.model.trim().is_empty() {
            continue;
        }
        let hotkey = match parse_combo(&profile.combo) {
            Ok(hotkey) => hotkey,
            Err(e) => {
                warn!("Ignoring profile hotkey '{}': {}", profile.combo, e);
                continue;
            }
        };
        if bindings.iter().any(|b| b.hotkey.same_keys(&hotkey)) {
            warn!(
                "Ignoring profile hotkey '{}': another hotkey uses the same keys",
                profile.combo
            );
            continue;
        }
        bindings.push(HotkeyBinding {
            hotkey,
            model: Some(profile.model.clone()),
        });
    }
    bindings
}

// ── Main hotkey runner ────────────────────────────────────────────────────────

pub fn run_hotkey(
    config: Arc<Mutex<Config>>,
    model_manager: Arc<ModelManager>,
    combo_override: Option<String>,
    no_paste: bool,
) -> Result<()> {
    let combo_str = combo_override.unwrap_or_else(|| config.locked().hotkey.combo.clone());

    let hotkey = parse_combo(&combo_str)?;
    let ds = detect_display_server();

    let profiles = config.locked().hotkey.profiles.clone();
    let bindings = build_bindings(hotkey, &profiles);
    for model in bindings.iter().filter_map(|b| b.model.as_deref()) {
        if let Some(profile) = profiles.iter().find(|p| p.model == model) {
            eprintln!(" Profile: hold [{}] → {}", profile.combo, model);
        }
    }

    // ── Global listener: start/stop signals tagged with their model profile ──
    let (tx, rx) = mpsc::channel::<HotkeySignal>();
    let global_hotkey_ok = spawn_listener(bindings, tx.clone());

    // ── Stdin Enter key (toggle fallback) ──────────────────────────
    {
        let tx_stdin = tx.clone();
        let stdin_recording = Arc::new(AtomicBool::new(false));
        let sr = stdin_recording.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for _line in std::io::stdin().lock().lines().map_while(|r| r.ok()) {
                let was = sr.fetch_xor(true, Ordering::Relaxed);
                let _ = tx_stdin.send(HotkeySignal {
                    start: !was,
                    model: None,
                }); // toggle: send true then false
            }
        });
    }

    // ── Startup banner ────────────────────────────────────────────────────────
    eprintln!();
    eprintln!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    eprintln!(" voicr  hold-to-talk");
    eprintln!("─────────────────────────────────────");

    if global_hotkey_ok {
        eprintln!(" Hotkey  : hold [{}]  (global)", combo_str);
    } else {
        eprintln!(" Hotkey  : [{}]  not active", combo_str);
        match ds {
            DisplayServer::Wayland => {
                eprintln!("           Wayland: add yourself to the input group:");
                eprintln!("           sudo usermod -aG input $USER  (then re-login)");
            }
            _ => {
                eprintln!("           Could not start global listener.");
            }
        }
    }

    eprintln!(" Fallback: press Enter to toggle");
    if no_paste {
        eprintln!(" Output  : stdout (--no-paste)");
    } else {
        eprintln!(" Output  : paste into active window");
    }
    eprintln!("─────────────────────────────────────");
    eprintln!(" Ctrl+C to quit");
    eprintln!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    eprintln!();

    // Pre-start ydotoold daemon so it's ready before first paste
    #[cfg(target_os = "linux")]
    {
        if crate::setup::cmd_exists("ydotool") {
            let _ = paste::ensure_ydotoold();
        }
    }

    // ── Build transcription manager ───────────────────────────────────────────
    let status_cb: crate::managers::transcription::StatusCallback = Arc::new(|status| {
        use crate::managers::transcription::ModelStatus;
        match status {
            ModelStatus::Loading { model_id } => eprintln!("[model] loading {}...", model_id),
            ModelStatus::Loaded { model_name, .. } => {
                eprintln!("[model] {} ready", model_name)
            }
            ModelStatus::Unloaded => {}
            ModelStatus::Error { message, .. } => eprintln!("[model] error: {}", message),
        }
    });

    let mm = model_manager.clone();
    let tm = Arc::new(TranscriptionManager::new(
        model_manager,
        config.clone(),
        Some(status_cb),
    )?);
    tm.ensure_model_loaded()?;

    // Drain any stale events that arrived during model loading
    while rx.try_recv().is_ok() {}

    eprintln!("Ready — hold [{}] and speak\n", combo_str);

    // Open the microphone once and keep the stream warm between takes. The
    // consumer thread keeps a 300 ms pre-roll, so the first word is captured
    // even though the key event reaches us a few milliseconds late.
    let mut microphone = Microphone::new(config.clone());
    if let Err(e) = microphone.warm_up() {
        eprintln!("[error] {}", e);
    }

    // ── Hold-to-talk loop ────────────────────────────────────────────────────
    let mut is_recording = false;
    // Model for the current take (profile override or the configured default).
    let mut take_model: Option<String> = None;

    for signal in &rx {
        if signal.start {
            // ── KEY PRESSED: start recording ─────────────────────────────
            // Ignore if already recording
            if is_recording {
                continue;
            }

            // A profile model applies to this take only: the configured model
            // stays the default, so the main combo returns to it next time.
            let model = mm.model_for_take(signal.model.as_deref());
            take_model = model.clone();

            if let Some(model_id) = model {
                let tm_preload = tm.clone();
                eprintln!("[model] take model: {}", model_id);
                std::thread::spawn(move || {
                    if let Err(e) = tm_preload.load_model(&model_id) {
                        eprintln!("[model] preload {} failed: {}", model_id, e);
                    }
                });
            }

            match microphone.start() {
                Ok(()) => {
                    is_recording = true;
                    crate::audio_toolkit::sound::play(
                        crate::audio_toolkit::sound::Sound::RecordStart,
                    );
                    eprintln!("recording...");
                }
                Err(e) => eprintln!("[error] {}", e),
            }
        } else {
            // ── KEY RELEASED: stop recording + transcribe + paste ─────────
            if !is_recording {
                continue; // not recording, ignore release
            }
            is_recording = false;

            let audio = microphone.stop().unwrap_or_else(|e| {
                eprintln!("[error] {}", e);
                Vec::new()
            });

            if audio.is_empty() {
                eprintln!("[skip] no audio captured");
                continue;
            }

            crate::audio_toolkit::sound::play(crate::audio_toolkit::sound::Sound::RecordStop);

            let duration = audio.len() as f64 / 16000.0;
            eprintln!("transcribing ({:.1}s)...", duration);

            let tm_clone = tm.clone();
            let config_clone = config.clone();
            let model_for_take = take_model.take();

            std::thread::spawn(move || {
                match tm_clone.transcribe_with_model(audio, model_for_take) {
                    Ok(t) if t.trim().is_empty() => {
                        eprintln!("[transcription] (empty)");
                    }
                    Ok(text) => {
                        eprintln!("[transcription] {}", text);
                        if no_paste {
                            println!("{}", text);
                            return;
                        }
                        let output = config_clone.locked().output.clone();
                        match crate::output::deliver(&output, &text) {
                            Ok(true) => eprintln!("[saved] {:?}", output.method),
                            Ok(false) => {
                                // Brief pause so modifier keys are fully released
                                std::thread::sleep(std::time::Duration::from_millis(200));
                                match paste_text(&text, output.append_trailing_space) {
                                    Ok(_) => eprintln!("[pasted]"),
                                    Err(e) => eprintln!("[paste] {}", e),
                                }
                            }
                            Err(e) => eprintln!("[error] {:#}", e),
                        }
                    }
                    Err(e) => eprintln!("[error] {}", e),
                }
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HotkeyProfile;

    #[test]
    fn combos_are_parsed_strictly() {
        let hotkey = parse_combo("Ctrl + Alt+Space").unwrap();
        assert!(hotkey.modifiers.ctrl && hotkey.modifiers.alt && !hotkey.modifiers.shift);
        assert_eq!(hotkey.trigger, Key::Space);
        for bad in ["", "ctrl+", "ctrl", "a+b", "ctrl+unknown"] {
            assert!(parse_combo(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn bindings_skip_broken_and_duplicate_profiles() {
        let profile = |combo: &str, model: &str| HotkeyProfile {
            combo: combo.to_string(),
            model: model.to_string(),
        };
        let bindings = build_bindings(
            parse_combo("ctrl+space").unwrap(),
            &[
                profile("control + space", "same keys, spelled differently"),
                profile("ctrl+alt+h", "hindi"),
                profile("nonsense", "x"),
                profile("alt+ctrl+h", "duplicate"),
                profile("", "unused"),
            ],
        );
        let models: Vec<_> = bindings.iter().map(|b| b.model.as_deref()).collect();
        assert_eq!(models, [None, Some("hindi")]);
    }
}
