use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::Cell,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};
include!("icon.rs");
pub const TITLE: &str = "Codex Switcher • Панель";
const CLASS: *const u16 = w!("CodexMeter.Strip");
const OPEN: u32 = WM_APP + 452;
const TICK: usize = 0x45cd;
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Hidden,
    Preview,
    Pinned,
    Suppressed,
}
#[derive(Clone, Copy)]
struct State {
    h: HWND,
    strip: HWND,
    mode: Mode,
    hover: bool,
    entered: Instant,
    away: Option<Instant>,
    layout: Instant,
    initial: bool,
    focused: bool,
}
thread_local! {
 static STATE:Cell<Option<State>>=const{Cell::new(None)};
 static VALUE:Cell<i32>=const{Cell::new(-1)};
}
unsafe fn rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    GetWindowRect(h, &mut r);
    r
}
unsafe fn work(h: HWND) -> RECT {
    let mut i = MONITORINFO::default();
    i.cbSize = std::mem::size_of_val(&i) as u32;
    GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut i);
    i.rcWork
}
fn contains(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
pub fn existing() -> bool {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let title: Vec<u16> = TITLE.encode_utf16().chain([0]).collect();
        let h = FindWindowW(null(), title.as_ptr());
        if h.is_null() {
            return false;
        }
        let strip = FindWindowExW(
            FindWindowW(w!("Shell_TrayWnd"), null()),
            null_mut(),
            CLASS,
            null(),
        );
        if !strip.is_null() {
            PostMessageW(strip, OPEN, 0, 0);
        } else {
            ShowWindow(h, SW_SHOW);
            SetForegroundWindow(h);
        }
        true
    }
}
unsafe fn repaint(h: HWND) {
    if !h.is_null() && IsWindow(h) != 0 {
        InvalidateRect(h, null(), 0);
    }
}
unsafe fn paint(h: HWND) {
    let mut ps = PAINTSTRUCT::default();
    BeginPaint(h, &mut ps);
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    let scale = GetDpiForWindow(h) as f32 / 96.;
    let px = |n: i32| (n as f32 * scale).round() as i32;
    let size = SIZE {
        cx: r.right,
        cy: r.bottom,
    };
    if size.cx <= 0 || size.cy <= 0 {
        EndPaint(h, &ps);
        return;
    }
    let dc = CreateCompatibleDC(null_mut());
    let mut bits = null_mut();
    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: size.cx,
        biHeight: -size.cy,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..Default::default()
    };
    let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bmp.is_null() || dc.is_null() {
        if !bmp.is_null() {
            DeleteObject(bmp);
        }
        DeleteDC(dc);
        EndPaint(h, &ps);
        return;
    }
    let prev_bmp = SelectObject(dc, bmp);
    let count = size.cx as usize * size.cy as usize;
    std::ptr::write_bytes(bits.cast::<u32>(), 0, count);
    let oldpen = SelectObject(dc, GetStockObject(NULL_PEN));
    let cy = r.bottom / 2;
    let cx = px(13);
    let lit = STATE
        .get()
        .is_some_and(|s| s.hover || s.mode == Mode::Pinned);
    let green = CreateSolidBrush(if lit { 0xc6ff99 } else { 0xb2e781 });
    let old = SelectObject(dc, green);
    RoundRect(
        dc,
        cx - px(8),
        cy - px(8),
        cx + px(8),
        cy + px(8),
        px(5),
        px(5),
    );
    let pen = CreatePen(PS_SOLID, px(1).max(2), 0x172319);
    SelectObject(dc, pen);
    MoveToEx(dc, cx - px(5), cy - px(3), null_mut());
    LineTo(dc, cx - px(1), cy);
    LineTo(dc, cx - px(5), cy + px(3));
    MoveToEx(dc, cx, cy + px(3), null_mut());
    LineTo(dc, cx + px(5), cy + px(3));
    SelectObject(dc, oldpen);
    DeleteObject(pen);
    SelectObject(dc, old);
    DeleteObject(green);
    let font = CreateFontW(
        -px(13),
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        1,
        0,
        0,
        ANTIALIASED_QUALITY as u32,
        0,
        w!("Segoe UI"),
    );
    let prev = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    let v = VALUE.get();
    SetTextColor(dc, 0xffffff);
    let label: Vec<u16> = match v {
        -2 => "API".into(),
        -1 => "—".into(),
        _ => format!("{v}%"),
    }
    .encode_utf16()
    .collect();
    r.left = px(22);
    r.right -= px(2);
    DrawTextW(
        dc,
        label.as_ptr(),
        label.len() as i32,
        &mut r,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
    );
    SelectObject(dc, prev);
    DeleteObject(font);
    GdiFlush();
    let tint = if (0..=10).contains(&v) {
        [146u32, 172, 255]
    } else {
        [245, 245, 245]
    };
    // GDI writes a grayscale coverage mask for the text. Supply premultiplied BGRA.
    for (i, pixel) in std::slice::from_raw_parts_mut(bits.cast::<u32>(), count)
        .iter_mut()
        .enumerate()
    {
        let x = (i % size.cx as usize) as i32;
        let y = (i / size.cx as usize) as i32;
        if *pixel & 0xffffff == 0 {
            // Fully transparent pixels are click-through on Windows. Preserve the hit area
            // with the smallest nonzero alpha, leaving the taskbar edges entirely clear.
            *pixel = if y >= px(2) && y < size.cy - px(2) {
                0x01000000
            } else {
                0
            };
        } else if x >= r.left {
            let a = *pixel & 255;
            let channel = |c: u32| (c * a + 127) / 255;
            *pixel =
                (a << 24) | (channel(tint[2]) << 16) | (channel(tint[1]) << 8) | channel(tint[0]);
        } else {
            *pixel |= 0xff000000;
        }
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    UpdateLayeredWindow(
        h,
        null_mut(),
        null(),
        &size,
        dc,
        &POINT::default(),
        0,
        &blend,
        ULW_ALPHA,
    );
    SelectObject(dc, prev_bmp);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(h, &ps);
}
unsafe extern "system" fn proc_strip(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_PAINT => {
            paint(h);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_LBUTTONUP | OPEN => {
            if let Some(mut s) = STATE.get() {
                if s.mode == Mode::Pinned && m != OPEN {
                    s.close()
                } else {
                    s.open(true)
                }
                STATE.set(Some(s));
            }
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}
impl State {
    unsafe fn arrange(&mut self) {
        self.layout = Instant::now();
        let bar = FindWindowW(w!("Shell_TrayWnd"), null());
        if bar.is_null() {
            return;
        }
        let b = rect(bar);
        let dpi = GetDpiForWindow(bar) as i32;
        let tray = FindWindowExW(bar, null_mut(), w!("TrayNotifyWnd"), null());
        if tray.is_null() || b.right - b.left < b.bottom - b.top {
            return;
        }
        let mut end = rect(tray).left;
        let battery = FindWindowExW(bar, null_mut(), w!("BatteryHub.Taskbar.Strip"), null());
        if !battery.is_null() && IsWindowVisible(battery) != 0 {
            end = end.min(rect(battery).left)
        }
        let width = 64 * dpi / 96;
        let x = end - width - 3 * dpi / 96;
        if IsWindow(self.strip) == 0 || GetParent(self.strip) != bar {
            self.strip = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_LAYERED,
                CLASS,
                w!("Codex Widget"),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                x - b.left,
                0,
                width,
                b.bottom - b.top,
                bar,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            if !self.strip.is_null() {
                repaint(self.strip);
            }
        }
        if self.strip.is_null() {
            return;
        }
        let r = rect(self.strip);
        if r.left != x
            || r.right != x + width
            || r.bottom != b.bottom
            || r.top != b.top
            || GetWindow(self.strip, GW_HWNDPREV) != null_mut()
        {
            SetWindowPos(
                self.strip,
                HWND_TOP,
                x - b.left,
                0,
                width,
                b.bottom - b.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
    unsafe fn open(&mut self, pin: bool) {
        let anchor = if self.strip.is_null() {
            self.h
        } else {
            self.strip
        };
        let r = work(anchor);
        let dpi = GetDpiForWindow(anchor) as i32;
        let w = 398 * dpi / 96;
        let gap = 8 * dpi / 96;
        let height = (542 * dpi / 96).min(r.bottom - r.top - 2 * gap);
        let a = rect(anchor);
        let x = ((a.left + a.right - w) / 2)
            .min(r.right - w - gap)
            .max(r.left + gap);
        let y = if a.bottom <= r.top {
            r.top + gap
        } else {
            r.bottom - height - gap
        };
        self.initial = false;
        self.mode = if pin { Mode::Pinned } else { Mode::Preview };
        self.away = None;
        SetWindowPos(
            self.h,
            HWND_TOPMOST,
            x,
            y,
            w,
            height,
            SWP_SHOWWINDOW | SWP_NOACTIVATE,
        );
        if pin {
            SetForegroundWindow(self.h);
        }
        self.focused = GetForegroundWindow() == self.h;
        repaint(self.strip);
        repaint(self.h);
    }
    unsafe fn close(&mut self) {
        self.mode = Mode::Suppressed;
        self.focused = false;
        self.away = None;
        ShowWindow(self.h, SW_HIDE);
        PostMessageW(self.h, WM_PAINT, 0, 0);
        repaint(self.strip);
    }
    unsafe fn poll(&mut self) {
        if self.layout.elapsed() >= Duration::from_secs(1) {
            self.arrange();
            if IsWindowVisible(self.h) == 0 {
                PostMessageW(self.h, WM_PAINT, 0, 0);
            }
        }
        if self.initial {
            self.close();
            self.initial = false;
        }
        let mut p = POINT::default();
        if GetCursorPos(&mut p) == 0 {
            return;
        }
        let over = !self.strip.is_null()
            && contains(rect(self.strip), p)
            && WindowFromPoint(p) == self.strip;
        let inside = IsWindowVisible(self.h) != 0 && contains(rect(self.h), p);
        if over != self.hover {
            self.hover = over;
            self.entered = Instant::now();
            repaint(self.strip)
        }
        let fg = GetForegroundWindow();
        if fg == self.h && IsWindowVisible(self.h) != 0 {
            self.focused = true;
            if self.mode != Mode::Pinned {
                self.mode = Mode::Pinned;
                repaint(self.strip)
            }
        }
        match self.mode {
            Mode::Hidden if over && self.entered.elapsed() >= Duration::from_millis(150) => {
                self.open(false)
            }
            Mode::Suppressed if !over => self.mode = Mode::Hidden,
            Mode::Preview if over || inside => self.away = None,
            Mode::Preview => {
                if self.away.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(240)
                {
                    self.close()
                }
            }
            Mode::Pinned
                if self.focused
                    && !over
                    && fg != self.h
                    && !fg.is_null()
                    && GetAncestor(fg, GA_ROOTOWNER) != self.h =>
            {
                let mut pid = 0;
                GetWindowThreadProcessId(fg, &mut pid);
                if pid != std::process::id() {
                    self.close()
                }
            }
            _ => {}
        }
    }
}
unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
    if let Some(mut s) = STATE.get() {
        s.poll();
        STATE.set(Some(s))
    }
}
pub struct Panel {
    h: isize,
    _fallback: Option<TrayIcon>,
}
impl Panel {
    pub fn new(cc: &eframe::CreationContext) -> Self {
        unsafe {
            let RawWindowHandle::Win32(win) = cc.window_handle().unwrap().as_raw() else {
                unreachable!()
            };
            let h = win.hwnd.get();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc_strip),
                hInstance: GetModuleHandleW(null()),
                hCursor: LoadCursorW(null_mut(), IDC_HAND),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let corner = 2i32;
            DwmSetWindowAttribute(
                h as HWND,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&corner as *const i32).cast(),
                4,
            );
            let mut s = State {
                h: h as HWND,
                strip: null_mut(),
                mode: Mode::Hidden,
                hover: false,
                entered: Instant::now(),
                away: None,
                layout: Instant::now(),
                initial: true,
                focused: false,
            };
            s.arrange();
            STATE.set(Some(s));
            SetTimer(h as HWND, TICK, 60, Some(tick));
            let fallback = if s.strip.is_null() {
                TrayIconEvent::set_event_handler(Some(move |e| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = e
                    {
                        if let Some(mut s) = STATE.get() {
                            s.open(true);
                            STATE.set(Some(s))
                        }
                    }
                }));
                TrayIconBuilder::new()
                    .with_tooltip("Codex Widget")
                    .with_icon(tray_icon::Icon::from_rgba(icon_pixels(), 32, 32).unwrap())
                    .build()
                    .ok()
            } else {
                None
            };
            Self {
                h,
                _fallback: fallback,
            }
        }
    }
    pub fn align(&self, ctx: &eframe::egui::Context) {
        unsafe {
            let dpi = GetDpiForWindow(self.h as HWND) as f32 / 96.;
            if dpi > 0. && (ctx.pixels_per_point() - dpi).abs() > 0.01 {
                ctx.set_pixels_per_point(dpi)
            }
        }
    }
    pub fn hide(&self, _: &eframe::egui::Context) {
        if let Some(mut s) = STATE.get() {
            unsafe { s.close() }
            STATE.set(Some(s))
        }
    }
    pub fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.h as HWND) != 0 }
    }
    pub fn value(&self, n: i32) {
        if VALUE.replace(n) != n {
            if let Some(s) = STATE.get() {
                unsafe { repaint(s.strip) }
            }
        }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            KillTimer(self.h as HWND, TICK);
            if let Some(s) = STATE.take() {
                if !s.strip.is_null() {
                    DestroyWindow(s.strip);
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Needs a running widget and an idle mouse"]
    fn hover_and_pin() {
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let bar = FindWindowW(w!("Shell_TrayWnd"), null());
            let strip = FindWindowExW(bar, null_mut(), CLASS, null());
            assert!(!strip.is_null());
            let title: Vec<u16> = TITLE.encode_utf16().chain([0]).collect();
            let h = FindWindowW(null(), title.as_ptr());
            assert!(!h.is_null());
            let r = rect(strip);
            let battery = FindWindowExW(bar, null_mut(), w!("BatteryHub.Taskbar.Strip"), null());
            if !battery.is_null() {
                assert!(r.right <= rect(battery).left)
            }
            let mid = POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            };
            assert_eq!(WindowFromPoint(mid), strip);
            let dc = GetDC(null_mut());
            let bg = GetPixel(dc, r.left + 3, r.top + 6);
            let neighbor = GetPixel(dc, r.left - 2, r.top + 6);
            println!("background {bg:x} adjacent {neighbor:x}");
            assert_eq!(bg, neighbor);
            let color = GetPixel(
                dc,
                r.left + 13 * GetDpiForWindow(strip) as i32 / 96,
                mid.y - 8,
            );
            ReleaseDC(null_mut(), dc);
            println!("badge pixel {color:x}");
            let mut old = POINT::default();
            GetCursorPos(&mut old);
            struct Reset(POINT);
            impl Drop for Reset {
                fn drop(&mut self) {
                    unsafe {
                        SetCursorPos(self.0.x, self.0.y);
                    }
                }
            }
            let _guard = Reset(old);
            let pause = || std::thread::sleep(Duration::from_millis(490));
            let fg = GetForegroundWindow();
            SetCursorPos(mid.x, mid.y);
            pause();
            assert_ne!(IsWindowVisible(h), 0, "hover");
            assert_eq!(GetForegroundWindow(), fg, "preview stole focus");
            let card = rect(h);
            let dc = GetDC(null_mut());
            let sample = GetPixel(dc, card.left + 120, card.top + 24);
            println!("card background {sample:x}");
            ReleaseDC(null_mut(), dc);
            assert_eq!(sample, 0x1e1a18, "Card content missing");
            assert!(card.bottom < r.top && card.left < mid.x && card.right > mid.x);
            SetCursorPos(mid.x, card.bottom - 28);
            pause();
            assert_ne!(IsWindowVisible(h), 0, "crossing");
            SetCursorPos(card.left - 45, card.top + 120);
            pause();
            assert_eq!(IsWindowVisible(h), 0, "leave");
            SetCursorPos(mid.x, mid.y);
            pause();
            PostMessageW(strip, WM_LBUTTONUP, 0, 0);
            pause();
            SetCursorPos(card.left - 45, card.top + 120);
            pause();
            assert_ne!(IsWindowVisible(h), 0, "pin");
            PostMessageW(strip, WM_LBUTTONUP, 0, 0);
            pause();
            assert_eq!(IsWindowVisible(h), 0, "unpin");
            assert_eq!(color, 0xb2e781, "meter not painted");
        }
    }
}
