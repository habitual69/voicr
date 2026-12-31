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

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::Arc;

use log::{debug, info, warn};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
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
    CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetMessageW, LoadCursorW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetTimer,
    TranslateMessage, HICON, ICONINFO, IDC_ARROW, MSG, WM_APP, WM_CLOSE, WM_CONTEXTMENU,
    WM_DESTROY, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
};

use super::badge::{render_badge, Kind};
use super::menu::{wide, Choice, QuickMenu};
use super::{Daemon, DaemonState};

const ICON_ID: u32 = 1;
const TIMER_ID: usize = 1;
const TRAY_CALLBACK: u32 = WM_APP + 1;

static CONTEXT: AtomicPtr<TrayRuntime> = AtomicPtr::new(std::ptr::null_mut());
static MENU_IS_OPEN: AtomicBool = AtomicBool::new(false);
/// Broadcast by Explorer when the taskbar is (re)created. Without handling it,
/// the icon disappears after an Explorer restart.
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

pub fn spawn(daemon: Arc<Daemon>) {
    let _ = std::thread::Builder::new()
        .name("voicr-tray".into())
        .spawn(move || {
            if let Err(e) = unsafe { run(daemon) } {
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
    daemon: Arc<Daemon>,
    menu: QuickMenu,
    nid: NOTIFYICONDATAW,
    icons: Icons,
    last_state: Option<String>,
    tick: u32,
}

unsafe fn run(daemon: Arc<Daemon>) -> Result<(), String> {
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
        menu: QuickMenu::new(daemon.clone(), hwnd),
        daemon,
        nid,
        icons,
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
                    ctx.menu.open_settings();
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
        self.menu.track_focus();
        let state = self.daemon.state();
        let model = self
            .daemon
            .transcriber
            .get_current_model()
            .unwrap_or_default();
        let loading = self.daemon.transcriber.is_model_loading();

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
            DaemonState::Idle if loading => ("Loading model", 0),
            DaemonState::Idle => {
                self.tick = self.tick.wrapping_add(1);
                ("Idle", self.tick as usize / 2 % self.icons.idle.len())
            }
        };

        let icon = match state {
            DaemonState::Recording => self.icons.recording[frame],
            DaemonState::Transcribing => self.icons.transcribing[frame],
            DaemonState::Idle if loading => self.icons.loading,
            DaemonState::Idle => self.icons.idle[frame],
        };

        let tooltip = if model.is_empty() {
            format!("voicr — {}", label)
        } else {
            format!("voicr — {} · {}", label, model)
        };

        let state_key = format!("{}|{}|{}", label, frame, model);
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

    unsafe fn show_menu(&mut self) {
        MENU_IS_OPEN.store(true, Ordering::Relaxed);
        let choice = self.menu.show(false);
        MENU_IS_OPEN.store(false, Ordering::Relaxed);
        if choice == Some(Choice::Quit) {
            Shell_NotifyIconW(NIM_DELETE, &self.nid);
            PostQuitMessage(0);
        }
    }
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
