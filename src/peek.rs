//! A bigger live picture of a client, next to its small one while the mouse is over that.
use crate::motion;
use std::{mem::zeroed, ptr::{null, null_mut}, time::{Duration, Instant}};
use windows_sys::Win32::{Foundation::*, Graphics::{Dwm::*, Gdi::*}, UI::WindowsAndMessaging::*};

const GROW: Duration = Duration::from_millis(130);
/// Size it starts at.
const SMALL: f32 = 0.55;
/// The most it takes up, before scaling.
const MOST: (f32, f32) = (480.0, 360.0);
const GAP: f32 = 8.0;
/// Narrower than this isn't worth showing.
const LEAST: f32 = 80.0;

fn class() -> Vec<u16> {
    "LomaStrapPeek\0".encode_utf16().collect()
}


pub struct Peek {
    hwnd: HWND,
    thumb: isize,
    /// Where it ends up, and the point it grows out of.
    rest: RECT,
    from: (i32, i32),
    start: Instant,
    settled: bool,
    pid: u32,
}

/// Where the picture of a `client` this big goes, and the point on the anchor's side it grows from.
fn place(anchor: RECT, work: RECT, client: (i32, i32), scale: f32) -> Option<(RECT, (i32, i32))> {
    let (ww, wh) = ((work.right - work.left) as f32, (work.bottom - work.top) as f32);
    if client.0 <= 0 || client.1 <= 0 || ww <= 0.0 || wh <= 0.0 {
        return None;
    }
    let (cw, ch) = (client.0 as f32, client.1 as f32);
    let k = ((MOST.0 * scale).min(ww / 2.0) / cw).min((MOST.1 * scale).min(wh / 2.0) / ch);
    let gap = (GAP * scale).round() as i32;
    let (from_left, to_right) = ((anchor.right + gap).max(work.left), (anchor.left - gap).min(work.right));
    let (right, left) = (work.right - from_left, to_right - work.left);
    let full = (cw * k) as i32;
    let on_right = right >= full || right >= left;
    // Room on neither side: smaller, but never over the anchor.
    let room = if on_right { right } else { left };
    if room < full && (room as f32) < LEAST * scale {
        return None;
    }
    let k = k.min(room as f32 / cw);
    let (w, h) = (((cw * k) as i32).max(1), ((ch * k) as i32).max(1));
    let x = if on_right { from_left } else { to_right - w };
    let mid = (anchor.top + anchor.bottom) / 2;
    let y = (mid - h / 2).clamp(work.top, work.bottom - h);
    Some((RECT { left: x, top: y, right: x + w, bottom: y + h }, (if on_right { x } else { x + w }, mid.clamp(y, y + h))))
}

/// `rest` on its way out of the point `from`; `t` is eased already.
fn grown(rest: RECT, from: (i32, i32), t: f32) -> RECT {
    let k = SMALL + (1.0 - SMALL) * t;
    let f = |v: i32, o: i32| o + ((v - o) as f32 * k).round() as i32;
    RECT { left: f(rest.left, from.0), top: f(rest.top, from.1), right: f(rest.right, from.0), bottom: f(rest.bottom, from.1) }
}

fn gdi(c: u32) -> u32 {
    (c & 0xff) << 16 | c & 0xff00 | c >> 16 & 0xff
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            SetDCBrushColor(dc, GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u32);
            FillRect(dc, &ps.rcPaint, GetStockObject(DC_BRUSH) as _);
            EndPaint(hwnd, &ps);
            0
        }
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

impl Peek {
    pub unsafe fn register_class(inst: HINSTANCE) {
        let class = class();
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = inst;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
    }

    /// Shows a live picture of `client` next to `anchor` (screen coordinates), growing from it.
    /// None if there is nothing to show (hidden or minimized window) or no room for it.
    pub unsafe fn show(owner: HWND, client: HWND, pid: u32, anchor: RECT, scale: f32, backdrop: u32, border: u32) -> Option<Peek> {
        if IsWindowVisible(client) == 0 || IsIconic(client) != 0 {
            return None;
        }
        let mut c: RECT = zeroed();
        let mut m: MONITORINFO = zeroed();
        m.cbSize = size_of::<MONITORINFO>() as u32;
        if GetClientRect(client, &mut c) == 0 || GetMonitorInfoW(MonitorFromRect(&anchor, MONITOR_DEFAULTTONEAREST), &mut m) == 0 {
            return None;
        }
        let (rest, from) = place(anchor, m.rcWork, (c.right, c.bottom), scale)?;
        // Layered: border and corners fade along with the picture, and with TRANSPARENT the mouse reaches
        // whatever is below, even another program's window (HTTRANSPARENT stops at our own).
        let mut ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        if GetWindowLongPtrW(owner, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 {
            ex |= WS_EX_TOPMOST;
        }
        let hwnd = CreateWindowExW(ex, class().as_ptr(), null(), WS_POPUP, rest.left, rest.top, 1, 1, owner, null_mut(), GetWindowLongPtrW(owner, GWLP_HINSTANCE) as _, null());
        if hwnd.is_null() {
            return None;
        }
        let mut hidden = 0;
        if GetWindowDisplayAffinity(owner, &mut hidden) != 0 && hidden != WDA_NONE {
            crate::util::hide_from_capture(hwnd, true);
        }
        // From here on dropping it cleans up.
        let mut p = Peek { hwnd, thumb: 0, rest, from, start: Instant::now(), settled: false, pid };
        if DwmRegisterThumbnail(hwnd, client, &mut p.thumb) < 0 {
            p.thumb = 0;
            return None;
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, gdi(backdrop) as isize);
        // Windows' border is always solid, so a see-through color is blended here.
        let line = gdi(motion::mix(backdrop, border, (border >> 24) as f32 / 255.0));
        for (a, v) in [(DWMWA_TRANSITIONS_FORCEDISABLED, 1), (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND as u32), (DWMWA_BORDER_COLOR, line)] {
            DwmSetWindowAttribute(hwnd, a as u32, &v as *const _ as _, 4);
        }
        p.put(0.0);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
        Some(p)
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Next animation frame; false when it has settled. Cheap to call again after that.
    pub unsafe fn step(&mut self) -> bool {
        if !self.settled {
            let t = motion::at(self.start, GROW);
            self.put(t);
            self.settled = t >= 1.0;
        }
        !self.settled
    }

    unsafe fn put(&self, t: f32) {
        let r = grown(self.rest, self.from, t);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let mut p: DWM_THUMBNAIL_PROPERTIES = zeroed();
        p.dwFlags = DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY;
        p.rcDestination = RECT { left: 0, top: 0, right: w, bottom: h };
        p.fVisible = 1;
        p.fSourceClientAreaOnly = 1;
        SetLayeredWindowAttributes(self.hwnd, 0, (t * 255.0).round() as u8, LWA_ALPHA);
        SetWindowPos(self.hwnd, null_mut(), r.left, r.top, w, h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOCOPYBITS);
        DwmUpdateThumbnailProperties(self.thumb, &p);
        // Filled right away: what a window grows by is black until it's painted.
        RedrawWindow(self.hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_UPDATENOW);
    }
}

impl Drop for Peek {
    fn drop(&mut self) {
        unsafe {
            if self.thumb != 0 {
                DwmUnregisterThumbnail(self.thumb);
            }
            DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };

    fn rect(left: i32, top: i32, w: i32, h: i32) -> RECT {
        RECT { left, top, right: left + w, bottom: top + h }
    }

    /// Checks what always holds, then gives left, top, width, height.
    fn at(anchor: RECT, work: RECT, client: (i32, i32), scale: f32) -> (i32, i32, i32, i32) {
        let (r, from) = place(anchor, work, client, scale).unwrap();
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        assert!(r.left >= work.left && r.top >= work.top && r.right <= work.right && r.bottom <= work.bottom, "on screen");
        assert!(r.left >= anchor.right || r.right <= anchor.left, "the anchor stays free");
        assert!(w <= (work.right - work.left) / 2 && h <= (work.bottom - work.top) / 2);
        assert!((w as f32 / h as f32 / (client.0 as f32 / client.1 as f32) - 1.0).abs() < 0.03, "{w}x{h}");
        for t in [0.0, 0.3, 0.9] {
            let g = grown(r, from, t);
            assert!(g.left >= r.left && g.top >= r.top && g.right <= r.right && g.bottom <= r.bottom);
            assert!(if r.left >= anchor.right { g.left == r.left } else { g.right == r.right }, "held at the anchor's side");
        }
        let g = grown(r, from, 1.0);
        assert_eq!((g.left, g.top, g.right, g.bottom), (r.left, r.top, r.right, r.bottom));
        (r.left, r.top, w, h)
    }

    #[test]
    fn beside_the_anchor() {
        let a = rect(300, 400, 160, 90);
        assert_eq!(at(a, WORK, (1600, 900), 1.0), (468, 310, 480, 270));
        assert_eq!(at(rect(1500, 400, 160, 90), WORK, (1600, 900), 1.0), (1012, 310, 480, 270), "no room on the right");
        assert_eq!(at(rect(300, 5, 160, 90), WORK, (1600, 900), 1.0).1, 0, "top edge");
        assert_eq!(at(rect(300, 940, 160, 90), WORK, (1600, 900), 1.0).1, 1040 - 270, "bottom edge");
        assert_eq!(at(a, WORK, (800, 600), 1.5), (472, 185, 693, 520), "half the height is the limit");
        assert_eq!(at(a, rect(0, 0, 3840, 2100), (800, 600), 1.5), (472, 175, 720, 540));
    }

    #[test]
    fn odd_shapes() {
        let a = rect(300, 400, 160, 90);
        assert_eq!(at(a, WORK, (500, 1000), 1.0), (468, 265, 180, 360), "tall");
        assert_eq!(at(a, WORK, (3000, 500), 1.0), (468, 405, 480, 80), "wide");
        assert!(place(a, WORK, (0, 500), 1.0).is_none() && place(a, WORK, (500, -1), 1.0).is_none());
        place(a, WORK, (1, 30000), 1.0).unwrap();
    }

    #[test]
    fn little_room() {
        let work = rect(0, 0, 800, 560);
        assert_eq!(at(rect(20, 100, 160, 90), work, (1600, 900), 1.0), (188, 33, 400, 225));
        // Neither side has room for all of it: the bigger one, smaller.
        assert_eq!(at(rect(300, 100, 160, 90), work, (1600, 900), 1.0).2, 800 - 468);
        assert_eq!(at(rect(350, 100, 160, 90), work, (1600, 900), 1.0).0, 0);
        assert!(place(rect(10, 100, 780, 90), work, (1600, 900), 1.0).is_none(), "never over the anchor");
    }

    #[test]
    fn other_monitors() {
        let left = rect(-1920, -200, 1920, 1040);
        assert_eq!(at(rect(-1800, -190, 160, 90), left, (1600, 900), 1.0), (-1632, -200, 480, 270));
        assert_eq!(at(rect(-300, 300, 160, 90), left, (1600, 900), 1.0), (-788, 210, 480, 270));
        // An anchor hanging off the edge still gets a picture that's all on screen.
        at(rect(-2000, 300, 60, 90), left, (1600, 900), 1.0);
        at(rect(-20, 300, 160, 90), left, (1600, 900), 1.0);
    }
}
