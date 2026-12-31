//! The quick menu shared by the tray icon and the floating badge.

use super::{Daemon, DaemonState, Delivery};
use crate::sync::LockExt;
use log::warn;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetWindowThreadProcessId, IsWindow, PostMessageW, SetForegroundWindow, TrackPopupMenu, HMENU,
    MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_NULL,
};

const MENU_TOGGLE: usize = 1;
const MENU_SETTINGS: usize = 2;
const MENU_HIDE: usize = 3;
const MENU_QUIT: usize = 9;
const MENU_MODEL_BASE: usize = 100;

/// Choices that the owner of the menu has to act on itself.
#[derive(PartialEq)]
pub enum Choice {
    Hide,
    Quit,
}

pub struct QuickMenu {
    daemon: Arc<Daemon>,
    owner: HWND,
    /// The application the user was last working in. Opening the menu takes the
    /// focus away from it, and a transcript has to be pasted back there.
    last_window: HWND,
}

impl QuickMenu {
    pub fn new(daemon: Arc<Daemon>, owner: HWND) -> Self {
        Self {
            daemon,
            owner,
            last_window: std::ptr::null_mut(),
        }
    }

    /// Note which application has the focus. Called regularly, because by the
    /// time our icon is clicked the taskbar already has it.
    pub unsafe fn track_focus(&mut self) {
        let window = GetForegroundWindow();
        if window.is_null() {
            return;
        }
        let mut process = 0;
        GetWindowThreadProcessId(window, &mut process);
        let mut class = [0u16; 64];
        let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32).max(0);
        let class = String::from_utf16_lossy(&class[..length as usize]);
        let is_taskbar = matches!(
            class.as_str(),
            "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "NotifyIconOverflowWindow"
                | "TopLevelWindowForOverflow_XamlRoot"
        );
        if process != std::process::id() && !is_taskbar {
            self.last_window = window;
        }
    }

    /// Show the menu at the mouse pointer and carry out what is chosen.
    pub unsafe fn show(&self, can_hide: bool) -> Option<Choice> {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        let toggle = match self.daemon.state() {
            DaemonState::Recording => "Stop and transcribe",
            _ => "Start recording",
        };
        append(menu, MF_STRING, MENU_TOGGLE, toggle);
        append(menu, MF_SEPARATOR, 0, "");

        let selected = self.daemon.config.locked().model.selected.clone();
        let mut models = self.daemon.models.get_available_models();
        models.retain(|m| m.is_downloaded);
        let submenu = CreatePopupMenu();
        for (index, model) in models.iter().enumerate() {
            let checked = if model.id == selected { MF_CHECKED } else { 0 };
            append(
                submenu,
                MF_STRING | checked,
                MENU_MODEL_BASE + index,
                &model.name,
            );
        }
        append(menu, MF_POPUP, submenu as usize, "Model");

        append(menu, MF_SEPARATOR, 0, "");
        append(menu, MF_STRING, MENU_SETTINGS, "Open settings");
        if can_hide {
            append(menu, MF_STRING, MENU_HIDE, "Hide floating icon");
        }
        append(menu, MF_STRING, MENU_QUIT, "Quit voicr");

        let mut point = POINT { x: 0, y: 0 };
        GetCursorPos(&mut point);
        // Without the focus, the menu would not close when clicking elsewhere.
        SetForegroundWindow(self.owner);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            self.owner,
            std::ptr::null(),
        ) as usize;
        DestroyMenu(menu); // includes the submenu
        PostMessageW(self.owner, WM_NULL, 0, 0);
        if !self.last_window.is_null() && IsWindow(self.last_window) != 0 {
            SetForegroundWindow(self.last_window);
        }

        match command {
            MENU_TOGGLE => self.toggle(),
            MENU_SETTINGS => self.open_settings(),
            MENU_HIDE => return Some(Choice::Hide),
            MENU_QUIT => {
                self.daemon.shut_down();
                return Some(Choice::Quit);
            }
            _ => {
                if let Some(model) = command
                    .checked_sub(MENU_MODEL_BASE)
                    .and_then(|index| models.get(index))
                {
                    self.select_model(&model.id);
                }
            }
        }
        None
    }

    fn toggle(&self) {
        // Opening the microphone can take a moment; keep the icon responsive.
        let daemon = self.daemon.clone();
        std::thread::spawn(move || match daemon.state() {
            DaemonState::Idle => daemon.start_recording(None),
            DaemonState::Recording => daemon.stop_recording(Delivery::Paste),
            DaemonState::Transcribing => {}
        });
    }

    fn select_model(&self, id: &str) {
        match self.daemon.models.set_active_model(id) {
            Ok(()) => self.daemon.preload_model(),
            Err(e) => warn!("Could not save the model selection: {}", e),
        }
    }

    pub unsafe fn open_settings(&self) {
        let web = self.daemon.config.locked().web.clone();
        let Some(url) = crate::web::ui_url(&web) else {
            return;
        };
        ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(&url).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

unsafe fn append(menu: HMENU, flags: u32, id: usize, text: &str) {
    AppendMenuW(menu, flags, id, wide(text).as_ptr());
}
