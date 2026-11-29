//! Native Windows tray icon: animated status + quick menu.
//!
//! Runs on its own thread with a hidden message window, so the tokio daemon and
//! the hotkey hooks are untouched. The icon doubles as the status indicator:
//! a pulsing green mic when idle, pulsing red while recording, a rotating
//! blue arc while transcribing, and amber while a model is loading.
//!
//! The menu can start/stop a take, switch the default model, open the Web UI,
//! and quit the daemon. All actions call the daemon helpers directly; no
//! socket round-trip is involved.

use std::ffi::{c_void, OsStr};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use log::{debug, info, warn};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, LoadCursorW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, SetTimer,
    TrackPopupMenu, TranslateMessage, HICON, ICONINFO, IDC_ARROW, MF_CHECKED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, MSG, SW_SHOWNORMAL, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE,
    WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDBLCLK, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
};

use super::badge::{render_badge, Kind};
use super::{
    do_start_recording, do_stop_transcribe_paste, AudioRecorder, Clients, Config, DaemonState,
    ModelManager, TranscriptionManager,
};
use crate::managers::language_id::LanguageIdEngine;

const ICON_ID: u32 = 1;
const TIMER_ID: usize = 1;
const TRAY_CALLBACK: u32 = WM_APP + 1;
const MENU_TOGGLE: usize = 1;
const MENU_SETTINGS: usize = 2;
const MENU_QUIT: usize = 9;
const MENU_MODEL_BASE: usize = 100;

static CONTEXT: AtomicPtr<TrayRuntime> = AtomicPtr::new(std::ptr::null_mut());
static MENU_IS_OPEN: AtomicBool = AtomicBool::new(false);
/// Broadcast by Explorer when the taskbar is (re)created. Without handling it,
/// the icon disappears after an Explorer restart.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// Handles the tray needs from the daemon. Kept free of Win32 handles so it can
/// be moved to the tray thread.
#[derive(Clone)]
pub struct TrayHandles {
    pub clients: Clients,
    pub state: Arc<Mutex<DaemonState>>,
    pub recorder: Arc<Mutex<Option<AudioRecorder>>>,
    pub config: Arc<Mutex<Config>>,
    pub tm: Arc<TranscriptionManager>,
    pub mm: Arc<ModelManager>,
    pub lid: Arc<Mutex<LanguageIdEngine>>,
    pub take_model: Arc<Mutex<Option<String>>>,
    pub shutdown_flag: Arc<AtomicBool>,
    pub shutdown_notify: Arc<tokio::sync::Notify>,
}

pub fn spawn(handles: TrayHandles) {
    let _ = std::thread::Builder::new()
        .name("voicr-tray".into())
        .spawn(move || {
            if let Err(e) = unsafe { run(handles) } {
                warn!("Tray icon failed: {}", e);
            }
        });
}

struct Icons {
    idle: Vec<HICON>,
    recording: Vec<HICON>,
    transcribing: Vec<HICON>,
    loading: HICON,
}

impl Icons {
    unsafe fn build() -> Self {
        // 64 px HICONs: Windows scales them down for the tray, which looks
        // sharper than generating a 32 px icon with no anti-aliasing.
        const ICON: usize = 64;
        let idle = vec![
            create_icon(&render_badge(ICON, Kind::Idle, 0), ICON),
            create_icon(&render_badge(ICON, Kind::Idle, 1), ICON),
        ];
        let recording = vec![
            create_icon(&render_badge(ICON, Kind::Recording, 0), ICON),
            create_icon(&render_badge(ICON, Kind::Recording, 1), ICON),
        ];
        let transcribing = (0..6)
            .map(|phase| create_icon(&render_badge(ICON, Kind::Transcribing, phase), ICON))
            .collect();
        let loading = create_icon(&render_badge(ICON, Kind::Loading, 0), ICON);
        Self {
            idle,
            recording,
            transcribing,
            loading,
        }
    }
}

struct TrayRuntime {
    handles: TrayHandles,
    hwnd: HWND,
    nid: NOTIFYICONDATAW,
    icons: Icons,
    menu_models: Vec<String>,
    last_state: Option<String>,
    tick: u32,
}

unsafe fn run(handles: TrayHandles) -> Result<(), String> {
    let hinstance = GetModuleHandleW(std::ptr::null());

    let class_name = wide("VoicrTrayWindow");
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: std::ptr::null_mut(),
        hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    RegisterClassW(&wc);

    let window_name = wide("voicr tray");
    let hwnd = CreateWindowExW(
        0,
        class_name.as_ptr(),
        window_name.as_ptr(),
        0,
        0,
        0,
        0,
        0,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        hinstance,
        std::ptr::null(),
    );
    if hwnd.is_null() {
        return Err("CreateWindowExW failed".to_string());
    }

    let icons = Icons::build();
    let mut nid: NOTIFYICONDATAW = zeroed();
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = ICON_ID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = TRAY_CALLBACK;
    nid.hIcon = icons.idle[0];
    set_tip(&mut nid, "voicr — starting");

    if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
        DestroyWindow(hwnd);
        return Err("Shell_NotifyIconW(NIM_ADD) failed".to_string());
    }

    let runtime = Box::new(TrayRuntime {
        handles,
        hwnd,
        nid,
        icons,
        menu_models: Vec::new(),
        last_state: None,
        tick: 0,
    });
    CONTEXT.store(Box::into_raw(runtime), Ordering::Relaxed);

    SetTimer(hwnd, TIMER_ID, 250, None);
    let taskbar_created = wide("TaskbarCreated");
    TASKBAR_CREATED.store(
        RegisterWindowMessageW(taskbar_created.as_ptr()),
        Ordering::Relaxed,
    );
    info!("Tray icon active");

    let mut msg: MSG = zeroed();
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    if let Some(ctx) = (CONTEXT.load(Ordering::Relaxed)).as_mut() {
        Shell_NotifyIconW(NIM_DELETE, &ctx.nid);
    }
    CONTEXT.store(std::ptr::null_mut(), Ordering::Relaxed);

    Ok(())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
    if taskbar_created != 0 && msg == taskbar_created {
        if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
            Shell_NotifyIconW(NIM_ADD, &ctx.nid);
            ctx.last_state = None;
            ctx.tick();
        }
        return 0;
    }

    if msg == WM_TIMER {
        if wparam == TIMER_ID && !MENU_IS_OPEN.load(Ordering::Relaxed) {
            if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
                ctx.tick();
            }
        }
        return 0;
    }

    if msg == TRAY_CALLBACK {
        if MENU_IS_OPEN.load(Ordering::Relaxed) {
            return 0;
        }
        let event = (lparam & 0xFFFF) as u32;
        match event {
            WM_RBUTTONUP | WM_CONTEXTMENU => {
                if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
                    ctx.show_menu();
                }
            }
            WM_LBUTTONDBLCLK => {
                if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_ref() {
                    ctx.open_ui();
                }
            }
            _ => {}
        }
        return 0;
    }

    match msg {
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
                Shell_NotifyIconW(NIM_DELETE, &ctx.nid);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

impl TrayRuntime {
    unsafe fn tick(&mut self) {
        let state = self
            .handles
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let model = self.handles.tm.get_current_model().unwrap_or_default();
        let loaded = self.handles.tm.is_model_loaded();

        let (label, frame) = match state {
            DaemonState::Recording => {
                self.tick = self.tick.wrapping_add(1);
                (
                    "Recording",
                    self.tick as usize / 2 % self.icons.recording.len(),
                )
            }
            DaemonState::Transcribing => {
                self.tick = self.tick.wrapping_add(1);
                (
                    "Transcribing",
                    self.tick as usize % self.icons.transcribing.len(),
                )
            }
            DaemonState::Idle if !loaded => ("Loading model", 0),
            DaemonState::Idle => {
                self.tick = self.tick.wrapping_add(1);
                ("Idle", self.tick as usize / 2 % self.icons.idle.len())
            }
        };

        let icon = match state {
            DaemonState::Recording => self.icons.recording[frame],
            DaemonState::Transcribing => self.icons.transcribing[frame],
            DaemonState::Idle if !loaded => self.icons.loading,
            DaemonState::Idle => self.icons.idle[frame],
        };

        let tooltip = if model.is_empty() {
            format!("voicr — {}", label)
        } else {
            format!("voicr — {} · {}", label, model)
        };

        let state_key = format!("{}|{}|{}", state.as_str(), frame, model);
        if self.last_state.as_deref() == Some(state_key.as_str()) {
            return;
        }
        self.last_state = Some(state_key);

        self.nid.uFlags = NIF_ICON | NIF_TIP;
        self.nid.hIcon = icon;
        set_tip(&mut self.nid, &tooltip);
        if Shell_NotifyIconW(NIM_MODIFY, &self.nid) == 0 {
            debug!("Tray tooltip update failed");
        }
    }

    unsafe fn is_recording(&self) -> bool {
        *self.handles.state.lock().unwrap_or_else(|e| e.into_inner()) == DaemonState::Recording
    }

    unsafe fn downloaded_models(&self) -> Vec<(String, String, bool)> {
        let selected = self
            .handles
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .model
            .selected
            .clone();
        self.handles
            .mm
            .get_available_models()
            .into_iter()
            .filter(|m| m.is_downloaded)
            .map(|m| (m.id.clone(), m.name.clone(), m.id == selected))
            .collect()
    }

    unsafe fn show_menu(&mut self) {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }

        let toggle = if self.is_recording() {
            "Stop and transcribe"
        } else {
            "Start recording"
        };
        append(menu, MF_STRING, MENU_TOGGLE, toggle);
        append(menu, MF_SEPARATOR, 0, "");

        let models = self.downloaded_models();
        self.menu_models = models.iter().map(|(id, _, _)| id.clone()).collect();
        let submenu = CreatePopupMenu();
        for (index, (_, name, selected)) in models.iter().enumerate() {
            let mut flags = MF_STRING;
            if *selected {
                flags |= MF_CHECKED;
            }
            append(submenu, flags, MENU_MODEL_BASE + index, name);
        }
        append_submenu(menu, submenu, "Model");

        append(menu, MF_SEPARATOR, 0, "");
        append(menu, MF_STRING, MENU_SETTINGS, "Open settings");
        append(menu, MF_STRING, MENU_QUIT, "Quit voicr");

        let mut point: POINT = zeroed();
        GetCursorPos(&mut point);
        SetForegroundWindow(self.hwnd);
        MENU_IS_OPEN.store(true, Ordering::Relaxed);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            self.hwnd,
            std::ptr::null(),
        );
        MENU_IS_OPEN.store(false, Ordering::Relaxed);
        DestroyMenu(menu);
        PostMessageW(self.hwnd, WM_NULL, 0, 0);

        let command = command as usize;
        match command {
            MENU_TOGGLE => self.toggle(),
            MENU_SETTINGS => self.open_ui(),
            MENU_QUIT => self.quit(),
            id if id >= MENU_MODEL_BASE => self.select_model(id),
            _ => {}
        }
    }

    unsafe fn toggle(&mut self) {
        let state = self
            .handles
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match state {
            DaemonState::Idle => {
                do_start_recording(
                    &self.handles.clients,
                    &self.handles.state,
                    &self.handles.recorder,
                    &self.handles.config,
                    &self.handles.tm,
                    &self.handles.mm,
                    &self.handles.lid,
                    &self.handles.take_model,
                    None,
                );
            }
            DaemonState::Recording => {
                do_stop_transcribe_paste(
                    &self.handles.clients,
                    &self.handles.state,
                    &self.handles.recorder,
                    &self.handles.tm,
                    &self.handles.config,
                    &self.handles.take_model,
                );
            }
            DaemonState::Transcribing => {}
        }
    }

    unsafe fn select_model(&mut self, command: usize) {
        let index = command - MENU_MODEL_BASE;
        let Some(model_id) = self.menu_models.get(index).cloned() else {
            return;
        };
        {
            let mut config = self
                .handles
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            config.model.selected = model_id.clone();
            if let Err(e) = crate::config::save_config(&config) {
                warn!("Tray: could not save model selection: {}", e);
            }
        }
        let tm = self.handles.tm.clone();
        std::thread::spawn(move || {
            if let Err(e) = tm.ensure_model_loaded() {
                warn!("Tray: model switch failed: {}", e);
            }
        });
    }

    unsafe fn open_ui(&self) {
        let (enabled, port) = {
            let config = self
                .handles
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            (config.web.enabled, config.web.port)
        };
        if !enabled {
            return;
        }
        let token = crate::paths::data_dir()
            .ok()
            .and_then(|dir| std::fs::read_to_string(dir.join("ui_token")).ok())
            .map(|token| token.trim().to_string());
        let Some(token) = token else {
            return;
        };
        let url = format!("http://127.0.0.1:{}/?token={}", port, token);
        let operation = wide("open");
        let file = wide(&url);
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }

    unsafe fn quit(&mut self) {
        Shell_NotifyIconW(NIM_DELETE, &self.nid);
        self.handles.shutdown_flag.store(true, Ordering::Relaxed);
        self.handles.shutdown_notify.notify_one();
        super::arm_forced_exit();
        PostQuitMessage(0);
    }
}

fn wide(value: &str) -> Vec<u16> {
    OsStr::new(value).encode_wide().chain(Some(0)).collect()
}

unsafe fn append(
    menu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU,
    flags: u32,
    id: usize,
    text: &str,
) {
    let text = wide(text);
    AppendMenuW(menu, flags, id, text.as_ptr());
}

unsafe fn append_submenu(
    menu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU,
    submenu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU,
    text: &str,
) {
    let text = wide(text);
    AppendMenuW(menu, MF_POPUP, submenu as usize, text.as_ptr());
}

fn set_tip(nid: &mut NOTIFYICONDATAW, text: &str) {
    let encoded: Vec<u16> = text.encode_utf16().take(127).collect();
    nid.szTip = [0; 128];
    nid.szTip[..encoded.len()].copy_from_slice(&encoded);
}

// ── Icon drawing ─────────────────────────────────────────────────────────────

unsafe fn create_icon(
    pixels: &[u8],
    size: usize,
) -> windows_sys::Win32::UI::WindowsAndMessaging::HICON {
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: size as i32,
        biHeight: -(size as i32),
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: 0,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };

    let mut bits: *mut c_void = std::ptr::null_mut();
    let colour = CreateDIBSection(
        std::ptr::null_mut(),
        &info,
        DIB_RGB_COLORS,
        &mut bits,
        std::ptr::null_mut(),
        0,
    );
    if colour.is_null() || bits.is_null() {
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, size * size * 4);

    // 1bpp mask: each row is padded to a 4-byte boundary.
    let mask_row_bytes = size.div_ceil(32) * 4;
    let mask_bits = vec![0u8; mask_row_bytes * size];
    let mask = CreateBitmap(
        size as i32,
        size as i32,
        1,
        1,
        mask_bits.as_ptr() as *const c_void,
    );

    let icon_info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: colour,
    };
    let icon = CreateIconIndirect(&icon_info);

    DeleteObject(colour);
    DeleteObject(mask);

    icon
}
