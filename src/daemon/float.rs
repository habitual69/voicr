//! Draggable always-on-top desktop status badge (Windows).
//!
//! A 64 px layered window that lives on the desktop, above other windows:
//! pulsing green when idle, red while recording, a rotating blue arc while
//! transcribing, amber while a model loads. Drag to move (the position is
//! saved); click or right-click for the quick menu.
//!
//! Runs on its own thread with a hidden window class, independent of the tray
//! icon and the daemon's hotkey/tokio threads.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use log::{info, warn};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, ScreenToClient,
    SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowRect, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos,
    ShowWindow, TrackPopupMenu, TranslateMessage, UpdateLayeredWindow, HTCLIENT, HTTRANSPARENT,
    HWND_TOPMOST, IDC_ARROW, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, SM_CXSCREEN,
    SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOSIZE, SW_SHOWNOACTIVATE, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    ULW_ALPHA, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCHITTEST, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
};

use super::badge::{render_badge, Kind};
use super::tray::TrayHandles;
use super::DaemonState;

const BASE_SIZE: f32 = 64.0;
const TIMER_ID: usize = 2;
const MENU_TOGGLE: usize = 1;
const MENU_SETTINGS: usize = 2;
const MENU_HIDE: usize = 3;
const MENU_QUIT: usize = 9;
const MENU_MODEL_BASE: usize = 100;
/// Posted after a left click so the popup opens only once the mouse-up has
/// been fully processed (otherwise the same click can dismiss it).
const FLOAT_MENU_MESSAGE: u32 = WM_APP + 2;

static CONTEXT: AtomicPtr<FloatRuntime> = AtomicPtr::new(std::ptr::null_mut());
static MENU_IS_OPEN: AtomicBool = AtomicBool::new(false);

pub fn spawn(handles: TrayHandles) {
    let _ = std::thread::Builder::new()
        .name("voicr-float".into())
        .spawn(move || {
            if let Err(e) = unsafe { run(handles) } {
                warn!("Floating desktop icon failed: {}", e);
            }
        });
}

struct FloatRuntime {
    handles: TrayHandles,
    hwnd: HWND,
    x: i32,
    y: i32,
    size: i32,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u8,
    last_frame: Option<String>,
    tick: u32,
    menu_models: Vec<String>,
    dragging: bool,
    drag_offset: (i32, i32),
    drag_start: (i32, i32),
    moved: bool,
}

unsafe fn run(handles: TrayHandles) -> Result<(), String> {
    let (enabled, saved_x, saved_y) = {
        let config = handles.config.lock().unwrap_or_else(|e| e.into_inner());
        (config.float.enabled, config.float.x, config.float.y)
    };
    if !enabled {
        return Ok(());
    }

    // Per-monitor DPI awareness: the badge renders at physical pixels, so it
    // stays sharp on scaled displays instead of being bitmap-stretched.
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

    let hinstance = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
    let class_name = wide("VoicrFloatWindow");
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(float_wndproc),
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

    let window_name = wide("voicr");
    let hwnd = CreateWindowExW(
        windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_LAYERED
            | windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_TOOLWINDOW
            | windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_TOPMOST,
        class_name.as_ptr(),
        window_name.as_ptr(),
        windows_sys::Win32::UI::WindowsAndMessaging::WS_POPUP,
        0,
        0,
        BASE_SIZE as i32,
        BASE_SIZE as i32,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        hinstance,
        std::ptr::null(),
    );
    if hwnd.is_null() {
        return Err("CreateWindowExW failed".to_string());
    }

    let dpi = GetDpiForWindow(hwnd);
    let scale = (dpi as f32 / 96.0).max(1.0);
    let size = (BASE_SIZE * scale).round() as i32;
    let screen_width = GetSystemMetrics(SM_CXSCREEN);
    let screen_height = GetSystemMetrics(SM_CYSCREEN);
    let default_x = (screen_width - size - (24.0 * scale) as i32).max(0);
    let default_y = (screen_height - size - (96.0 * scale) as i32).max(0);
    let x = saved_x.unwrap_or(default_x);
    let y = saved_y.unwrap_or(default_y);
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, size, size, SWP_NOACTIVATE);

    let screen_dc = GetDC(std::ptr::null_mut());
    let mem_dc = CreateCompatibleDC(screen_dc);
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: size,
        biHeight: -size,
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
    let bitmap = CreateDIBSection(
        screen_dc,
        &info,
        DIB_RGB_COLORS,
        &mut bits,
        std::ptr::null_mut(),
        0,
    );
    let old_bitmap = SelectObject(mem_dc, bitmap);
    ReleaseDC(std::ptr::null_mut(), screen_dc);

    if bitmap.is_null() || bits.is_null() || mem_dc.is_null() {
        DestroyWindow(hwnd);
        return Err("could not create the layered bitmap".to_string());
    }

    let runtime = Box::new(FloatRuntime {
        handles,
        hwnd,
        x,
        y,
        size,
        mem_dc,
        bitmap,
        old_bitmap,
        bits: bits as *mut u8,
        last_frame: None,
        tick: 0,
        menu_models: Vec::new(),
        dragging: false,
        drag_offset: (0, 0),
        drag_start: (0, 0),
        moved: false,
    });
    CONTEXT.store(Box::into_raw(runtime), Ordering::Relaxed);

    if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
        ctx.paint(Kind::Idle, 0);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_ID, 200, None);
        ctx.tick();
    }
    info!("Floating desktop icon active");

    let mut msg: MSG = zeroed();
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
        SelectObject(ctx.mem_dc, ctx.old_bitmap);
        DeleteObject(ctx.bitmap);
        DeleteDC(ctx.mem_dc);
    }
    CONTEXT.store(std::ptr::null_mut(), Ordering::Relaxed);

    Ok(())
}

unsafe extern "system" fn float_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == FLOAT_MENU_MESSAGE {
        if !MENU_IS_OPEN.load(Ordering::Relaxed) {
            if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
                ctx.show_menu();
            }
        }
        return 0;
    }

    match msg {
        WM_TIMER => {
            if wparam == TIMER_ID && !MENU_IS_OPEN.load(Ordering::Relaxed) {
                if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
                    ctx.tick();
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
                ctx.begin_drag();
            }
            0
        }
        WM_MOUSEMOVE => {
            if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
                ctx.drag();
            }
            0
        }
        WM_LBUTTONUP => {
            if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
                ctx.end_drag();
            }
            0
        }
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            if !MENU_IS_OPEN.load(Ordering::Relaxed) {
                if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
                    ctx.show_menu();
                }
            }
            0
        }
        WM_NCHITTEST => {
            // Transparent corners: only the badge circle is clickable.
            let mut point = POINT {
                x: (lparam & 0xFFFF) as i16 as i32,
                y: ((lparam >> 16) & 0xFFFF) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut point);
            let mut rect: RECT = zeroed();
            GetWindowRect(hwnd, &mut rect);
            let radius = (rect.right - rect.left) as f32 / 2.0 - 1.0;
            let dx = point.x as f32 - radius - 1.0;
            let dy = point.y as f32 - radius - 1.0;
            if dx * dx + dy * dy > radius * radius {
                HTTRANSPARENT as LRESULT
            } else {
                HTCLIENT as LRESULT
            }
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

impl FloatRuntime {
    unsafe fn paint(&mut self, kind: Kind, phase: usize) {
        let pixels = render_badge(self.size as usize, kind, phase);
        std::ptr::copy_nonoverlapping(
            pixels.as_ptr(),
            self.bits,
            self.size as usize * self.size as usize * 4,
        );

        let screen_dc = GetDC(std::ptr::null_mut());
        let destination = POINT {
            x: self.x,
            y: self.y,
        };
        let size = SIZE {
            cx: self.size,
            cy: self.size,
        };
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            self.hwnd,
            screen_dc,
            &destination,
            &size,
            self.mem_dc,
            &source,
            0,
            &blend,
            ULW_ALPHA,
        );
        ReleaseDC(std::ptr::null_mut(), screen_dc);
    }

    unsafe fn tick(&mut self) {
        let state = self
            .handles
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let loaded = self.handles.tm.is_model_loaded();

        self.tick = self.tick.wrapping_add(1);
        let (kind, phase) = match state {
            DaemonState::Recording => (Kind::Recording, (self.tick as usize / 2) % 2),
            DaemonState::Transcribing => (Kind::Transcribing, self.tick as usize % 6),
            DaemonState::Idle if !loaded => (Kind::Loading, 0),
            DaemonState::Idle => (Kind::Idle, (self.tick as usize / 3) % 2),
        };

        let key = format!("{:?}|{}", kind, phase);
        if self.last_frame.as_deref() == Some(key.as_str()) {
            return;
        }
        self.last_frame = Some(key);
        self.paint(kind, phase);
    }

    unsafe fn begin_drag(&mut self) {
        let mut point: POINT = zeroed();
        GetCursorPos(&mut point);
        let mut rect: RECT = zeroed();
        GetWindowRect(self.hwnd, &mut rect);
        self.drag_offset = (point.x - rect.left, point.y - rect.top);
        self.drag_start = (self.x, self.y);
        self.dragging = true;
        self.moved = false;
        SetCapture(self.hwnd);
    }

    unsafe fn drag(&mut self) {
        if !self.dragging {
            return;
        }
        let mut point: POINT = zeroed();
        GetCursorPos(&mut point);
        let x = point.x - self.drag_offset.0;
        let y = point.y - self.drag_offset.1;
        if (x - self.drag_start.0).abs() > 6 || (y - self.drag_start.1).abs() > 6 {
            self.moved = true;
        }
        self.x = x;
        self.y = y;
        SetWindowPos(
            self.hwnd,
            HWND_TOPMOST,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }

    unsafe fn end_drag(&mut self) {
        if !self.dragging {
            return;
        }
        self.dragging = false;
        ReleaseCapture();

        if self.moved {
            let mut config = self
                .handles
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            config.float.x = Some(self.x);
            config.float.y = Some(self.y);
            if let Err(e) = crate::config::save_config(&config) {
                warn!("Could not save floating-icon position: {}", e);
            }
        } else {
            // A plain click opens the quick menu. Defer it until the mouse-up
            // has been fully processed, otherwise the same click can dismiss
            // the popup immediately.
            PostMessageW(self.hwnd, FLOAT_MENU_MESSAGE, 0, 0);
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
        append(menu, MF_STRING, MENU_HIDE, "Hide floating icon");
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

        match command as usize {
            MENU_TOGGLE => self.toggle(),
            MENU_SETTINGS => self.open_ui(),
            MENU_HIDE => self.hide(),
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
                super::do_start_recording(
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
                super::do_stop_transcribe_paste(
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
                warn!("Floating icon: could not save model selection: {}", e);
            }
        }
        let tm = self.handles.tm.clone();
        std::thread::spawn(move || {
            if let Err(e) = tm.ensure_model_loaded() {
                warn!("Floating icon: model switch failed: {}", e);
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
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }

    unsafe fn hide(&mut self) {
        {
            let mut config = self
                .handles
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            config.float.enabled = false;
            if let Err(e) = crate::config::save_config(&config) {
                warn!("Could not save floating-icon setting: {}", e);
            }
        }
        info!("Floating desktop icon hidden");
        DestroyWindow(self.hwnd);
    }

    unsafe fn quit(&mut self) {
        self.handles.shutdown_flag.store(true, Ordering::Relaxed);
        self.handles.shutdown_notify.notify_one();
        super::arm_forced_exit();
        DestroyWindow(self.hwnd);
    }
}

fn wide(value: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(value)
        .encode_wide()
        .chain(Some(0))
        .collect()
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
