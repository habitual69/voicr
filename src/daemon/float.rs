//! Draggable always-on-top desktop status badge (Windows).
//!
//! Five small dots on a dark pill, above other windows: breathing green when
//! idle, a moving wave of colour while recording, hopping blue while
//! transcribing, amber while a model loads. The window is a transparent square
//! of 64 px around them. Drag to move (the position is
//! saved); click or right-click for the quick menu.
//!
//! Runs on its own thread with a hidden window class, independent of the tray
//! icon and the daemon's hotkey/tokio threads.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::Arc;
use std::time::Instant;

use log::{info, warn};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, MonitorFromPoint,
    ReleaseDC, ScreenToClient, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    MONITOR_DEFAULTTONULL,
};
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetSystemMetrics, GetWindowRect, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetTimer, SetWindowPos, ShowWindow, TranslateMessage, UpdateLayeredWindow, HTCLIENT,
    HTTRANSPARENT, HWND_TOPMOST, IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE,
    SWP_NOSIZE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSW,
};

use super::badge::{render_dots, Kind, LOOP_SECONDS, PILL};
use super::menu::{wide, Choice, QuickMenu};
use super::{Daemon, DaemonState};
use crate::sync::LockExt;

const BASE_SIZE: f32 = 64.0;
const TIMER_ID: usize = 2;
/// Milliseconds between frames: relaxed at rest, smooth while something happens.
const RESTING_FRAME: u32 = 100;
const ACTIVE_FRAME: u32 = 33;
/// Seconds the dots take to turn into the wave and back.
const TRANSITION: f32 = 0.2;
/// Posted after a left click so the popup opens only once the mouse-up has
/// been fully processed (otherwise the same click can dismiss it).
const FLOAT_MENU_MESSAGE: u32 = WM_APP + 2;

static CONTEXT: AtomicPtr<FloatRuntime> = AtomicPtr::new(std::ptr::null_mut());
static MENU_IS_OPEN: AtomicBool = AtomicBool::new(false);

pub fn spawn(daemon: Arc<Daemon>) {
    let _ = std::thread::Builder::new()
        .name("voicr-float".into())
        .spawn(move || {
            if let Err(e) = unsafe { run(daemon) } {
                warn!("Floating desktop icon failed: {}", e);
            }
        });
}

struct FloatRuntime {
    daemon: Arc<Daemon>,
    menu: QuickMenu,
    hwnd: HWND,
    x: i32,
    y: i32,
    size: i32,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u8,
    started: Instant,
    last_frame: Instant,
    frame_interval: u32,
    /// 0 for resting dots, 1 for the full wave.
    energy: f32,
    dragging: bool,
    drag_offset: (i32, i32),
    drag_start: (i32, i32),
    moved: bool,
}

unsafe fn run(daemon: Arc<Daemon>) -> Result<(), String> {
    let saved_position = {
        let config = daemon.config.locked();
        config.float.x.zip(config.float.y)
    };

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
    // The monitor it was last on may be gone.
    let (x, y) = saved_position
        .filter(|(x, y)| is_on_screen(*x, *y, size))
        .unwrap_or_else(|| default_position(size));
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
        menu: QuickMenu::new(daemon.clone(), hwnd),
        daemon,
        hwnd,
        x,
        y,
        size,
        mem_dc,
        bitmap,
        old_bitmap,
        bits: bits as *mut u8,
        started: Instant::now(),
        last_frame: Instant::now(),
        frame_interval: RESTING_FRAME,
        energy: 0.0,
        dragging: false,
        drag_offset: (0, 0),
        drag_start: (0, 0),
        moved: false,
    });
    CONTEXT.store(Box::into_raw(runtime), Ordering::Relaxed);

    if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
        ctx.tick();
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, TIMER_ID, ctx.frame_interval, None);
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
        WM_DISPLAYCHANGE => {
            if let Some(ctx) = CONTEXT.load(Ordering::Relaxed).as_mut() {
                ctx.keep_on_screen();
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
            // Only the pill is clickable, not the empty space around it.
            let mut point = POINT {
                x: (lparam & 0xFFFF) as i16 as i32,
                y: ((lparam >> 16) & 0xFFFF) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut point);
            let mut rect: RECT = zeroed();
            GetWindowRect(hwnd, &mut rect);
            let unit = (rect.right - rect.left) as f32 / BASE_SIZE;
            let dx = (point.x as f32 / unit - BASE_SIZE / 2.0).abs();
            let dy = (point.y as f32 / unit - BASE_SIZE / 2.0).abs();
            if dx > PILL.0 || dy > PILL.1 {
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

/// Whether the middle of the badge is on some monitor.
unsafe fn is_on_screen(x: i32, y: i32, size: i32) -> bool {
    let centre = POINT {
        x: x.saturating_add(size / 2),
        y: y.saturating_add(size / 2),
    };
    !MonitorFromPoint(centre, MONITOR_DEFAULTTONULL).is_null()
}

/// Bottom right of the primary monitor, clear of the taskbar.
unsafe fn default_position(size: i32) -> (i32, i32) {
    let scale = size as f32 / BASE_SIZE;
    let x = GetSystemMetrics(SM_CXSCREEN) - size - (24.0 * scale) as i32;
    let y = GetSystemMetrics(SM_CYSCREEN) - size - (96.0 * scale) as i32;
    (x.max(0), y.max(0))
}

impl FloatRuntime {
    /// A monitor was removed or rearranged: bring the badge back if it is now
    /// out of reach. The saved position is kept for when the monitor returns.
    unsafe fn keep_on_screen(&mut self) {
        if is_on_screen(self.x, self.y, self.size) {
            return;
        }
        (self.x, self.y) = default_position(self.size);
        SetWindowPos(
            self.hwnd,
            HWND_TOPMOST,
            self.x,
            self.y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }

    unsafe fn paint(&mut self, kind: Kind) {
        let time = self.started.elapsed().as_secs_f64() % LOOP_SECONDS as f64;
        let pixels = render_dots(self.size as usize, kind, time as f32, self.energy);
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
        self.menu.track_focus();
        let state = self.daemon.state();
        let loading = self.daemon.transcriber.is_model_loading();

        let kind = match state {
            DaemonState::Recording => Kind::Recording,
            DaemonState::Transcribing => Kind::Transcribing,
            DaemonState::Idle if loading => Kind::Loading,
            DaemonState::Idle => Kind::Idle,
        };

        let step = self.last_frame.elapsed().as_secs_f32() / TRANSITION;
        self.last_frame = Instant::now();
        self.energy = if kind == Kind::Recording {
            (self.energy + step).min(1.0)
        } else {
            (self.energy - step).max(0.0)
        };
        self.paint(kind);

        let is_resting = matches!(kind, Kind::Idle | Kind::Loading) && self.energy == 0.0;
        let interval = if is_resting {
            RESTING_FRAME
        } else {
            ACTIVE_FRAME
        };
        if interval != self.frame_interval {
            self.frame_interval = interval;
            // The same id replaces the running timer.
            SetTimer(self.hwnd, TIMER_ID, interval, None);
        }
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
            let (x, y) = (self.x, self.y);
            let saved = crate::config::update_config(&self.daemon.config, |config| {
                config.float.x = Some(x);
                config.float.y = Some(y);
                Ok(())
            });
            if let Err(e) = saved {
                warn!("Could not save floating-icon position: {}", e);
            }
        } else {
            // A plain click opens the quick menu. Defer it until the mouse-up
            // has been fully processed, otherwise the same click can dismiss
            // the popup immediately.
            PostMessageW(self.hwnd, FLOAT_MENU_MESSAGE, 0, 0);
        }
    }

    unsafe fn show_menu(&mut self) {
        MENU_IS_OPEN.store(true, Ordering::Relaxed);
        let choice = self.menu.show(true);
        MENU_IS_OPEN.store(false, Ordering::Relaxed);
        match choice {
            Some(Choice::Hide) => self.hide(),
            Some(Choice::Quit) => {
                DestroyWindow(self.hwnd);
            }
            None => {}
        }
    }

    unsafe fn hide(&mut self) {
        let saved = crate::config::update_config(&self.daemon.config, |config| {
            config.float.enabled = false;
            Ok(())
        });
        if let Err(e) = saved {
            warn!("Could not save floating-icon setting: {}", e);
        }
        info!("Floating desktop icon hidden");
        DestroyWindow(self.hwnd);
    }
}
