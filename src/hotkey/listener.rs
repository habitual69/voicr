//! Global keyboard listeners for hold-to-talk.
//!
//! What a key event means is decided in one place, [`Tracker`], whichever
//! backend delivers it: evdev on Linux, rdev elsewhere.

use super::{HotkeyBinding, HotkeySignal};
use crate::sync::LockExt;
use log::warn;
use rdev::Key;
use std::sync::{mpsc, Arc, Mutex};

/// Modifier keys that are down, left and right separately: releasing one Ctrl
/// while the other is still held must not count as "no Ctrl".
#[derive(Debug, Default)]
struct HeldModifiers(Vec<Key>);

impl HeldModifiers {
    /// Record a key event; keys that are not modifiers are ignored.
    fn update(&mut self, key: Key, pressed: bool) {
        self.0.retain(|held| *held != key);
        if pressed && modifier_of(key).is_some() {
            self.0.push(key);
        }
    }

    fn current(&self) -> Modifiers {
        let mut modifiers = Modifiers::default();
        for set in self.0.iter().filter_map(|key| modifier_of(*key)) {
            set(&mut modifiers);
        }
        modifiers
    }
}

fn modifier_of(key: Key) -> Option<fn(&mut Modifiers)> {
    match key {
        Key::ControlLeft | Key::ControlRight => Some(|m| m.ctrl = true),
        Key::Alt | Key::AltGr => Some(|m| m.alt = true),
        Key::ShiftLeft | Key::ShiftRight => Some(|m| m.shift = true),
        Key::MetaLeft | Key::MetaRight => Some(|m| m.meta = true),
        _ => None,
    }
}

/// A combination of modifier keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

impl Modifiers {
    /// Whether all modifiers in `needed` are among these. Extra ones are fine.
    fn include(self, needed: Modifiers) -> bool {
        (self.ctrl || !needed.ctrl)
            && (self.alt || !needed.alt)
            && (self.shift || !needed.shift)
            && (self.meta || !needed.meta)
    }

    fn count(self) -> u8 {
        self.ctrl as u8 + self.alt as u8 + self.shift as u8 + self.meta as u8
    }
}

/// Turns key events into start and stop signals.
struct Tracker {
    bindings: Vec<HotkeyBinding>,
    held: HeldModifiers,
    /// The binding whose trigger key is being held down.
    active: Option<usize>,
    signals: mpsc::Sender<HotkeySignal>,
}

impl Tracker {
    fn new(bindings: Vec<HotkeyBinding>, signals: mpsc::Sender<HotkeySignal>) -> Self {
        Self {
            bindings,
            held: HeldModifiers::default(),
            active: None,
            signals,
        }
    }

    /// Handle a key press or auto-repeat. Returns true if the key belongs to a
    /// hotkey and should not reach the focused application.
    ///
    /// `actual` is the modifier state according to the system, where it can be
    /// asked. It is preferred over the tracked events, which miss key releases
    /// that happen on the lock screen or in an elevated window.
    fn press(&mut self, key: Key, actual: Option<Modifiers>) -> bool {
        self.held.update(key, true);

        if let Some(active) = self.active {
            // A held trigger repeats; swallow the repeats.
            return self.bindings[active].hotkey.trigger == key;
        }

        // Prefer the most specific match, so that Ctrl+Alt+Space does not also
        // fire Ctrl+Space. The first binding wins a tie.
        let modifiers = actual.unwrap_or_else(|| self.held.current());
        let best = self
            .bindings
            .iter()
            .enumerate()
            .filter(|(_, b)| b.hotkey.trigger == key && modifiers.include(b.hotkey.modifiers))
            .min_by_key(|(_, b)| std::cmp::Reverse(b.hotkey.modifiers.count()))
            .map(|(index, _)| index);
        let Some(index) = best else {
            return false;
        };
        self.active = Some(index);
        self.signal(index, true);
        true
    }

    /// Handle a key release. Returns true if it should be swallowed.
    fn release(&mut self, key: Key) -> bool {
        self.held.update(key, false);
        match self.active {
            Some(active) if self.bindings[active].hotkey.trigger == key => {
                self.release_all();
                true
            }
            _ => false,
        }
    }

    /// End the running take because key releases can no longer be seen: the
    /// screen was locked, or the keyboard was unplugged.
    fn release_all(&mut self) {
        self.held = HeldModifiers::default();
        if let Some(index) = self.active.take() {
            self.signal(index, false);
        }
    }

    fn signal(&self, index: usize, start: bool) {
        let _ = self.signals.send(HotkeySignal {
            start,
            model: self.bindings[index].model.clone(),
        });
    }
}

/// Start listening for all bindings. Returns false if no global listener could
/// be started, in which case only the socket and tray can control recording.
pub fn spawn(bindings: Vec<HotkeyBinding>, signals: mpsc::Sender<HotkeySignal>) -> bool {
    if bindings.is_empty() {
        return false;
    }
    let tracker = Arc::new(Mutex::new(Tracker::new(bindings, signals)));

    #[cfg(target_os = "linux")]
    {
        // evdev works on Wayland and X11 but needs access to /dev/input.
        if evdev_backend::spawn(tracker.clone()) {
            return true;
        }
        if super::detect_display_server() != super::DisplayServer::X11 {
            // Nothing readable yet. Keep looking: a keyboard may be plugged in.
            evdev_backend::spawn_rescan(tracker);
            return false;
        }
    }

    spawn_rdev(tracker)
}

/// rdev has one global callback per process, so all bindings share one listener.
///
/// `grab` (instead of `listen`) lets us swallow the trigger key itself. Without
/// that, holding Ctrl+Space typed spaces into the focused application.
fn spawn_rdev(tracker: Arc<Mutex<Tracker>>) -> bool {
    #[cfg(windows)]
    windows_state::spawn_lock_watchdog(tracker.clone());

    let (failed_tx, failed_rx) = mpsc::channel();
    std::thread::spawn(move || {
        let callback = move |event: rdev::Event| -> Option<rdev::Event> {
            let swallow = match event.event_type {
                rdev::EventType::KeyPress(key) => tracker.locked().press(key, actual_modifiers()),
                rdev::EventType::KeyRelease(key) => tracker.locked().release(key),
                _ => false,
            };
            (!swallow).then_some(event)
        };
        // Blocks for as long as the listener works.
        if let Err(e) = rdev::grab(callback) {
            warn!("Global hotkey listener stopped: {:?}", e);
            let _ = failed_tx.send(());
        }
    });
    // A listener that cannot start fails right away.
    failed_rx
        .recv_timeout(std::time::Duration::from_millis(300))
        .is_err()
}

/// Ask the system which modifiers are down right now.
pub(super) fn actual_modifiers() -> Option<Modifiers> {
    #[cfg(windows)]
    return Some(windows_state::modifiers());
    #[cfg(not(windows))]
    None
}

#[cfg(windows)]
mod windows_state {
    use super::*;
    use windows_sys::Win32::System::StationsAndDesktops::{
        CloseDesktop, OpenInputDesktop, DESKTOP_READOBJECTS,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };

    pub fn modifiers() -> Modifiers {
        // SAFETY: no preconditions. The high bit is set while the key is down.
        let down = |key: u16| unsafe { GetAsyncKeyState(key as i32) } < 0;
        Modifiers {
            ctrl: down(VK_CONTROL),
            alt: down(VK_MENU),
            shift: down(VK_SHIFT),
            meta: down(VK_LWIN) || down(VK_RWIN),
        }
    }

    /// The lock screen and UAC prompts run on a separate desktop where our hook
    /// sees nothing, so the release of a held hotkey is lost and the recording
    /// would never end. End it when that happens.
    pub fn spawn_lock_watchdog(tracker: Arc<Mutex<Tracker>>) {
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if tracker.locked().active.is_some() && !on_user_desktop() {
                warn!("Screen locked while the hotkey was held: ending the recording");
                tracker.locked().release_all();
            }
        });
    }

    fn on_user_desktop() -> bool {
        // SAFETY: the handle is closed right away; opening fails while another
        // desktop has the input.
        unsafe {
            let desktop = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
            if desktop.is_null() {
                return false;
            }
            CloseDesktop(desktop);
            true
        }
    }
}

#[cfg(target_os = "linux")]
mod evdev_backend {
    use super::*;
    use crate::hotkey::evdev_key;
    use evdev::{InputEventKind, Key as EvKey};
    use std::collections::HashSet;
    use std::path::PathBuf;

    const RESCAN_INTERVAL: std::time::Duration = std::time::Duration::from_secs(3);

    /// Devices with a running listener thread.
    type OpenDevices = Arc<Mutex<HashSet<PathBuf>>>;

    /// Listen on every keyboard, now and as they are plugged in. Returns false,
    /// without starting anything, if none can be read.
    pub fn spawn(tracker: Arc<Mutex<Tracker>>) -> bool {
        let open = OpenDevices::default();
        if open_new_keyboards(&tracker, &open) == 0 {
            return false;
        }
        rescan(tracker, open);
        true
    }

    pub fn spawn_rescan(tracker: Arc<Mutex<Tracker>>) {
        rescan(tracker, OpenDevices::default());
    }

    fn rescan(tracker: Arc<Mutex<Tracker>>, open: OpenDevices) {
        std::thread::spawn(move || loop {
            std::thread::sleep(RESCAN_INTERVAL);
            open_new_keyboards(&tracker, &open);
        });
    }

    fn open_new_keyboards(tracker: &Arc<Mutex<Tracker>>, open: &OpenDevices) -> usize {
        // List the nodes first: opening a device that is already being read
        // every few seconds would be wasteful.
        let Ok(nodes) = std::fs::read_dir("/dev/input") else {
            return 0;
        };
        let mut added = 0;
        for path in nodes.flatten().map(|node| node.path()) {
            let is_event_node = path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("event"));
            if !is_event_node || open.locked().contains(&path) {
                continue;
            }
            let Ok(device) = evdev::Device::open(&path) else {
                continue;
            };
            if !is_physical_keyboard(&device) {
                continue;
            }
            open.locked().insert(path.clone());
            added += 1;

            let (tracker, open) = (tracker.clone(), open.clone());
            std::thread::spawn(move || {
                let name = device.name().unwrap_or("unknown").to_string();
                let error = listen(device, &tracker);
                log::info!("Keyboard '{}' is gone: {}", name, error);
                // Its key releases will never arrive.
                tracker.locked().release_all();
                open.locked().remove(&path);
            });
        }
        added
    }

    fn is_physical_keyboard(device: &evdev::Device) -> bool {
        // Skip the virtual keyboards that typing tools create, or our own
        // output would be read back as input.
        let name = device.name().unwrap_or("").to_lowercase();
        let is_virtual = ["virtual", "dotool", "voicr", "uinput"]
            .iter()
            .any(|marker| name.contains(marker));
        !is_virtual
            && device
                .supported_keys()
                .is_some_and(|keys| keys.contains(EvKey::KEY_A))
    }

    /// Forward key events until the device disappears.
    fn listen(mut device: evdev::Device, tracker: &Mutex<Tracker>) -> std::io::Error {
        // Trigger keys in both notations. Everything else is irrelevant.
        let triggers: Vec<(EvKey, Key)> = tracker
            .locked()
            .bindings
            .iter()
            .filter_map(|b| Some((evdev_key(&b.hotkey.trigger_str)?, b.hotkey.trigger)))
            .collect();
        let translate = |key: EvKey| match key {
            EvKey::KEY_LEFTCTRL => Some(Key::ControlLeft),
            EvKey::KEY_RIGHTCTRL => Some(Key::ControlRight),
            EvKey::KEY_LEFTALT => Some(Key::Alt),
            EvKey::KEY_RIGHTALT => Some(Key::AltGr),
            EvKey::KEY_LEFTSHIFT => Some(Key::ShiftLeft),
            EvKey::KEY_RIGHTSHIFT => Some(Key::ShiftRight),
            EvKey::KEY_LEFTMETA => Some(Key::MetaLeft),
            EvKey::KEY_RIGHTMETA => Some(Key::MetaRight),
            other => triggers
                .iter()
                .find(|(trigger, _)| *trigger == other)
                .map(|(_, key)| *key),
        };

        loop {
            let events = match device.fetch_events() {
                Ok(events) => events,
                Err(e) => return e,
            };
            for event in events {
                let InputEventKind::Key(key) = event.kind() else {
                    continue;
                };
                let Some(key) = translate(key) else {
                    continue;
                };
                match event.value() {
                    1 => {
                        tracker.locked().press(key, None);
                    }
                    0 => {
                        tracker.locked().release(key);
                    }
                    _ => {} // auto-repeat
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkey::parse_combo;

    fn tracker(bindings: &[(&str, Option<&str>)]) -> (Tracker, mpsc::Receiver<HotkeySignal>) {
        let bindings = bindings
            .iter()
            .map(|(combo, model)| HotkeyBinding {
                hotkey: parse_combo(combo).unwrap(),
                model: model.map(str::to_string),
            })
            .collect();
        let (tx, rx) = mpsc::channel();
        (Tracker::new(bindings, tx), rx)
    }

    fn signals(rx: &mpsc::Receiver<HotkeySignal>) -> Vec<(bool, Option<String>)> {
        rx.try_iter().map(|s| (s.start, s.model)).collect()
    }

    #[test]
    fn most_specific_combo_wins_in_any_order() {
        for bindings in [
            [("ctrl+space", None), ("ctrl+alt+space", Some("hi"))],
            [("ctrl+alt+space", Some("hi")), ("ctrl+space", None)],
        ] {
            let (mut t, rx) = tracker(&bindings);
            t.press(Key::ControlLeft, None);
            t.press(Key::Alt, None);
            assert!(t.press(Key::Space, None));
            assert!(t.release(Key::Space));
            let hi = Some("hi".to_string());
            assert_eq!(signals(&rx), [(true, hi.clone()), (false, hi)]);

            t.press(Key::ControlLeft, None);
            t.release(Key::Alt);
            assert!(t.press(Key::Space, None));
            assert_eq!(signals(&rx), [(true, None)]);
        }
    }

    #[test]
    fn repeats_are_swallowed_and_plain_keys_pass() {
        let (mut t, rx) = tracker(&[("ctrl+space", None)]);
        assert!(!t.press(Key::Space, None), "no modifier, not a hotkey");
        assert!(!t.release(Key::Space));

        t.press(Key::ControlLeft, None);
        assert!(t.press(Key::Space, None));
        assert!(t.press(Key::Space, None), "auto-repeat");
        assert!(!t.press(Key::KeyA, None), "other keys still type");
        // Letting go of the modifier first does not end the take.
        t.release(Key::ControlLeft);
        assert!(t.press(Key::Space, None));
        assert!(t.release(Key::Space));
        assert_eq!(signals(&rx), [(true, None), (false, None)]);
    }

    #[test]
    fn left_and_right_modifiers_are_independent() {
        let (mut t, rx) = tracker(&[("ctrl+space", None)]);
        t.press(Key::ControlLeft, None);
        t.press(Key::ControlRight, None);
        t.release(Key::ControlLeft);
        assert!(t.press(Key::Space, None));
        assert_eq!(signals(&rx).len(), 1);
    }

    #[test]
    fn system_state_overrides_missed_events() {
        let (mut t, rx) = tracker(&[("ctrl+space", None)]);
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        // The release of Ctrl was lost: Space alone must still type a space.
        t.press(Key::ControlLeft, Some(ctrl));
        assert!(!t.press(Key::Space, Some(Modifiers::default())));
        // The press of Ctrl was lost.
        t.release(Key::ControlLeft);
        assert!(t.press(Key::Space, Some(ctrl)));
        assert_eq!(signals(&rx).len(), 1);
    }

    #[test]
    fn lost_release_ends_the_take_once() {
        let (mut t, rx) = tracker(&[("ctrl+space", None)]);
        t.press(Key::ControlLeft, None);
        t.press(Key::Space, None);
        t.release_all();
        t.release_all();
        assert!(!t.release(Key::Space));
        assert_eq!(signals(&rx), [(true, None), (false, None)]);
        // The next press starts a new take.
        t.press(Key::ControlLeft, None);
        assert!(t.press(Key::Space, None));
        assert_eq!(signals(&rx).len(), 1);
    }
}
