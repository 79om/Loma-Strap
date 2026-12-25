//! Small messages in a corner of the screen the user is looking at, above everything and never taking the keyboard.
use crate::{motion, ui::Buffer};
use std::{mem::zeroed, ptr::{null, null_mut}, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::*, Graphics::{Dwm::*, Gdi::*}, UI::WindowsAndMessaging::*};

pub const CORNERS: [&str; 4] = ["Bottom right", "Top right", "Top left", "Bottom left"];
const IN: Duration = Duration::from_millis(180);
const OUT: Duration = Duration::from_millis(140);
const STAY: Duration = Duration::from_millis(5000);
/// Most at once; the oldest makes room.
const MOST: usize = 3;
/// Between toasts and to the screen's edges, and how far they slide, before scaling.
const GAP: f32 = 12.0;
const SLIDE: f32 = 40.0;

fn class() -> Vec<u16> {
    crate::util::wide("LomaStrapToast")
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let from = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as HDC;
            if !from.is_null() {
                let r = ps.rcPaint;
                BitBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, from, r.left, r.top, SRCCOPY);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        // Left opens LomaStrap, right only puts it away.
        WM_LBUTTONUP | WM_RBUTTONUP => {
            PostMessageW(crate::window(), crate::WM_TOASTED, hwnd as WPARAM, (msg == WM_LBUTTONUP) as LPARAM);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub unsafe fn register_class(inst: HINSTANCE) {
    let class = class();
    let mut wc: WNDCLASSW = zeroed();
    wc.lpfnWndProc = Some(proc);
    wc.hInstance = inst;
    wc.hCursor = LoadCursorW(null_mut(), IDC_HAND);
    wc.lpszClassName = class.as_ptr();
    RegisterClassW(&wc);
}

struct Toast {
    hwnd: HWND,
    /// What it looks like; the window only copies it.
    _look: Buffer,
    size: (i32, i32),
    /// The part of the screen it's on.
    work: RECT,
    born: Instant,
    until: Instant,
    gone: Option<Instant>,
    /// Distance to the corner, over the newer ones.
    up: f32,
    placed: bool,
}

impl Drop for Toast {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.hwnd) };
    }
}

#[derive(Default)]
pub struct Toasts {
    /// Oldest first.
    list: Vec<Toast>,
    stepped: Option<Instant>,
    /// Frames are being drawn right now.
    pub moving: bool,
}

/// Left and top of a toast `up` from the corner; `t` is how far it has slid in.
fn place(corner: usize, work: RECT, (w, h): (i32, i32), up: f32, t: f32, scale: f32) -> (i32, i32) {
    let (gap, off) = ((GAP * scale) as i32, (SLIDE * scale * (1.0 - t)) as i32);
    let up = up.round() as i32;
    let x = if matches!(corner, 0 | 1) { work.right - gap - w + off } else { work.left + gap - off };
    let y = if matches!(corner, 0 | 3) { work.bottom - gap - h - up } else { work.top + gap + up };
    (x, y)
}

impl Toasts {
    /// Shows one on the screen that has the window in front. `line` is the color around it.
    pub unsafe fn add(&mut self, look: Buffer, line: u32, hidden: bool) {
        let mut m: MONITORINFO = zeroed();
        m.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY), &mut m) == 0 {
            return;
        }
        let size = look.size();
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOPMOST;
        let hwnd = CreateWindowExW(ex, class().as_ptr(), null(), WS_POPUP, m.rcWork.left, m.rcWork.top, size.0, size.1, null_mut(), null_mut(), GetWindowLongPtrW(crate::window(), GWLP_HINSTANCE) as _, null());
        if hwnd.is_null() {
            return;
        }
        if hidden {
            crate::util::hide_from_capture(hwnd, true);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, look.dc() as isize);
        for (a, v) in [(DWMWA_TRANSITIONS_FORCEDISABLED, 1), (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND as u32), (DWMWA_BORDER_COLOR, line)] {
            DwmSetWindowAttribute(hwnd, a as u32, &v as *const _ as _, 4);
        }
        SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
        let now = Instant::now();
        self.list.push(Toast { hwnd, _look: look, size, work: m.rcWork, born: now, until: now + STAY, gone: None, up: 0.0, placed: false });
        let staying: Vec<usize> = (0..self.list.len()).filter(|i| self.list[*i].gone.is_none()).collect();
        for i in staying.iter().take(staying.len().saturating_sub(MOST)) {
            self.list[*i].gone = Some(now);
        }
    }

    pub fn dismiss(&mut self, hwnd: HWND) {
        for t in self.list.iter_mut().filter(|t| t.hwnd == hwnd) {
            t.gone.get_or_insert_with(Instant::now);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Moves them all a bit; false when nothing is on its way anywhere.
    pub unsafe fn step(&mut self, corner: usize, scale: f32) -> bool {
        let now = Instant::now();
        let dt = self.stepped.replace(now).map_or(0.016, |t| (now - t).as_secs_f32()).min(0.05);
        let mut mouse = POINT { x: 0, y: 0 };
        GetCursorPos(&mut mouse);
        self.list.retain(|t| t.gone.is_none_or(|g| g.elapsed() < OUT));
        let (mut over, mut moving) = (0.0, false);
        for t in self.list.iter_mut().rev() {
            // Still being read while the mouse is on it.
            if t.gone.is_none() && now >= t.until && WindowFromPoint(mouse) != t.hwnd {
                t.gone = Some(now);
            }
            if t.gone.is_none() {
                if !t.placed {
                    t.up = over;
                }
                let left = over - t.up;
                t.up = if left.abs() < 0.5 { over } else { t.up + left * (1.0 - (-dt / 0.045).exp()) };
                moving |= t.up != over;
                over += t.size.1 as f32 + GAP * scale;
            }
            let shown = motion::at(t.born, IN) * t.gone.map_or(1.0, |g| 1.0 - motion::at(g, OUT));
            moving |= shown < 1.0;
            let (x, y) = place(corner, t.work, t.size, t.up, shown, scale);
            SetLayeredWindowAttributes(t.hwnd, 0, (shown * 255.0).round() as u8, LWA_ALPHA);
            SetWindowPos(t.hwnd, null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER);
            if !std::mem::replace(&mut t.placed, true) {
                ShowWindow(t.hwnd, SW_SHOWNOACTIVATE);
                UpdateWindow(t.hwnd);
            }
        }
        if !moving {
            self.stepped = None;
        }
        moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners() {
        let work = RECT { left: -1920, top: 0, right: 0, bottom: 1040 };
        let at = |c, up, t| place(c, work, (340, 80), up, t, 1.0);
        assert_eq!([0, 1, 2, 3].map(|c| at(c, 0.0, 1.0)), [(-352, 948), (-352, 12), (-1908, 12), (-1908, 948)]);
        // Older ones are further from the corner, new ones come in from the side.
        assert_eq!((at(0, 92.0, 1.0), at(1, 92.0, 1.0)), ((-352, 856), (-352, 104)));
        assert_eq!((at(0, 0.0, 0.0).0, at(2, 0.0, 0.0).0), (-312, -1948));
    }
}
