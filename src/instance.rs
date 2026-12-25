//! One running client: finding its window, parking it out of sight, bringing it back.
use crate::{audio, roblox::EXE, util::wide};
use std::{collections::VecDeque, mem::{size_of, zeroed}, ptr::null_mut, time::{Duration, Instant, SystemTime}};
use windows_sys::Win32::{
    Foundation::*, Graphics::{Dwm::*, Gdi::*}, System::{ProcessStatus::*, SystemInformation::*, Threading::*},
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

const OFFSCREEN: i32 = -30000;
/// Parked clients render at about this size, so they cost far less GPU time and video memory.
const PARK_W: i32 = 816;
const PARK_H: i32 = 638;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    /// Never touched by us yet, or on the user's desktop.
    Open,
    /// Off-screen at a small size but still composed, so live previews work.
    Parked,
    /// Hidden: the compositor skips it entirely.
    Asleep,
}

/// A client using this much memory is worth a warning, and so is every further step of the same size.
pub const HEAVY_MB: u64 = if cfg!(feature = "mock") { 100 } else { 4096 };

/// Ten minutes of memory readings.
pub const TRAIL: usize = 120;
const READ_EVERY: Duration = Duration::from_millis(if cfg!(feature = "mock") { 100 } else { 4900 });

pub struct Instance {
    pub number: u32,
    /// Account name, once known.
    pub name: String,
    pub pid: u32,
    pub hwnd: HWND,
    pub background: bool,
    pub cpu: f32,
    pub mem_mb: u64,
    /// Memory steps already warned about.
    warned: u64,
    /// When the process itself started, even if we found it later.
    pub created: SystemTime,
    pub stop_armed: Option<Instant>,
    /// FPS limit and FastFlags it started with.
    pub setup: (u32, Option<String>),
    pub restart_armed: Option<Instant>,
    /// Memory in MB, one reading every few seconds, oldest first.
    pub trail: VecDeque<u32>,
    read: Option<Instant>,
    pub view: View,
    handle: HANDLE,
    hook: HWINEVENTHOOK,
    saved: Option<(RECT, bool)>,
    thumb: isize,
    thumb_rect: Option<RECT>,
    muted: bool,
    eco: bool,
    last: (u64, u64),
}

impl Instance {
    pub fn new(number: u32, pid: u32, handle: HANDLE, background: bool, hook_proc: WINEVENTPROC) -> Self {
        // Told about new windows by the system, for this process only, instead of polling for them.
        let hook = unsafe { SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, null_mut(), hook_proc, pid, 0, WINEVENT_OUTOFCONTEXT) };
        Self {
            number, name: String::new(), pid, hwnd: null_mut(), background, cpu: 0.0, mem_mb: 0, warned: 0, created: created(handle), stop_armed: None, setup: Default::default(), restart_armed: None, trail: VecDeque::new(), read: None,
            view: View::Open, handle, hook, saved: None, thumb: 0, thumb_rect: None, muted: false, eco: false, last: (0, 0),
        }
    }

    pub fn alive(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle, 0) == WAIT_TIMEOUT }
    }

    /// How a client that is gone ended. We end them with 0; Task Manager uses 1.
    pub fn crashed(&self) -> bool {
        let mut c = 0;
        unsafe { GetExitCodeProcess(self.handle, &mut c) != 0 && !matches!(c, 0 | 1) }
    }

    pub fn attach(&mut self, hwnd: HWND) {
        if self.hwnd != hwnd {
            self.drop_thumb();
            self.hwnd = hwnd;
            self.saved = None;
            self.view = View::Open;
            // Left hidden or off-screen by an earlier LomaStrap run that ended unexpectedly.
            if unsafe { IsWindowVisible(hwnd) == 0 && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0 } || offscreen(hwnd) {
                self.background = true;
            }
        }
    }

    /// Moves the window to where it should be. Cheap when nothing changed.
    pub fn apply(&mut self, live: bool, mute: bool) {
        unsafe {
            if self.hwnd.is_null() {
                return;
            }
            if IsWindow(self.hwnd) == 0 {
                self.drop_thumb();
                self.hwnd = null_mut();
                return;
            }
            if IsHungAppWindow(self.hwnd) != 0 {
                return; // Would block us; the next tick tries again.
            }
            let want = match (self.background, live) {
                (false, _) => View::Open,
                (true, true) => View::Parked,
                (true, false) => View::Asleep,
            };
            // Roblox can show or move its own window while loading.
            let drifted = match want {
                View::Open => false,
                View::Parked => IsWindowVisible(self.hwnd) == 0 || IsIconic(self.hwnd) != 0 || !offscreen(self.hwnd),
                View::Asleep => IsWindowVisible(self.hwnd) != 0,
            };
            if want != self.view || drifted {
                match want {
                    View::Open => self.show(),
                    View::Parked => self.park(),
                    View::Asleep => self.sleep(),
                }
                self.view = want;
            }
            self.set_eco(self.background);
            let want_mute = self.background && mute;
            if want_mute != self.muted && audio::set_mute(self.pid, want_mute) {
                self.muted = want_mute;
            }
        }
    }

    unsafe fn hide_from_desktop(&mut self) {
        if !offscreen(self.hwnd) && IsIconic(self.hwnd) == 0 {
            let mut r = zeroed();
            GetWindowRect(self.hwnd, &mut r);
            self.saved = Some((r, IsZoomed(self.hwnd) != 0));
        } else if self.view == View::Open && IsIconic(self.hwnd) != 0 {
            let mut p: WINDOWPLACEMENT = zeroed();
            p.length = size_of::<WINDOWPLACEMENT>() as u32;
            GetWindowPlacement(self.hwnd, &mut p);
            self.saved = Some((p.rcNormalPosition, p.flags & WPF_RESTORETOMAXIMIZED != 0));
        }
        ShowWindow(self.hwnd, SW_HIDE);
        // Tool windows stay out of the taskbar and Alt+Tab.
        let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | WS_EX_TOOLWINDOW as isize);
        SetWindowPos(self.hwnd, HWND_BOTTOM, OFFSCREEN, OFFSCREEN, PARK_W, PARK_H, SWP_NOACTIVATE);
    }

    unsafe fn park(&mut self) {
        self.hide_from_desktop();
        ShowWindow(self.hwnd, if IsIconic(self.hwnd) != 0 { SW_SHOWNOACTIVATE } else { SW_SHOWNA });
        SetWindowPos(self.hwnd, HWND_BOTTOM, OFFSCREEN, OFFSCREEN, PARK_W, PARK_H, SWP_NOACTIVATE);
    }

    unsafe fn sleep(&mut self) {
        self.drop_thumb();
        self.hide_from_desktop();
        // Never minimise here: Roblox's Vulkan renderer exits when its surface shrinks to nothing.
    }

    unsafe fn show(&mut self) {
        ShowWindow(self.hwnd, SW_HIDE);
        let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex & !(WS_EX_TOOLWINDOW as isize));
        let (r, max) = self.saved.take().unwrap_or_else(|| {
            let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let (cw, ch) = (w * 2 / 3, h * 2 / 3);
            (RECT { left: (w - cw) / 2, top: (h - ch) / 2, right: (w + cw) / 2, bottom: (h + ch) / 2 }, false)
        });
        if IsIconic(self.hwnd) != 0 {
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        SetWindowPos(self.hwnd, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE);
        ShowWindow(self.hwnd, if max { SW_SHOWMAXIMIZED } else { SW_SHOW });
        SetForegroundWindow(self.hwnd);
    }

    pub fn focus(&self) {
        unsafe {
            if IsIconic(self.hwnd) != 0 {
                ShowWindow(self.hwnd, SW_RESTORE);
            }
            SetForegroundWindow(self.hwnd);
        }
    }

    /// Same switches as Task Manager's Efficiency mode, plus "trim my memory first".
    fn set_eco(&mut self, on: bool) {
        if self.eco == on {
            return;
        }
        self.eco = on;
        // Coarser timers alone roughly halved a background client's CPU use in a test.
        const SAVE: u32 = PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
        unsafe {
            let own = OpenProcess(PROCESS_SET_INFORMATION, 0, self.pid);
            let h = if own.is_null() { self.handle } else { own };
            SetPriorityClass(h, if on { BELOW_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS });
            let p = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: if on { SAVE } else { 0 },
                StateMask: if on { SAVE } else { 0 },
            };
            SetProcessInformation(h, ProcessPowerThrottling, &p as *const _ as _, size_of_val(&p) as u32);
            let m = MEMORY_PRIORITY_INFORMATION { MemoryPriority: if on { MEMORY_PRIORITY_LOW } else { MEMORY_PRIORITY_NORMAL } };
            SetProcessInformation(h, ProcessMemoryPriority, &m as *const _ as _, size_of_val(&m) as u32);
            if !own.is_null() {
                CloseHandle(own);
            }
        }
    }

    /// True once for each new memory step reached.
    pub fn grew_heavy(&mut self) -> bool {
        let step = self.mem_mb / HEAVY_MB;
        // Hovering around a step doesn't count as reaching it again; giving back a whole one does.
        if step + 1 < self.warned {
            self.warned = step + 1;
        }
        let new = step > self.warned;
        self.warned = self.warned.max(step);
        new
    }

    /// A live picture of it is on the dashboard right now.
    pub fn showing(&self) -> bool {
        self.thumb != 0
    }

    pub fn memory(&self) -> String {
        if self.mem_mb >= 1024 { format!("{:.1} GB", self.mem_mb as f32 / 1024.0) } else { format!("{} MB", self.mem_mb) }
    }

    pub fn sample(&mut self) {
        unsafe {
            let mut t: [FILETIME; 4] = zeroed();
            let [a, b, k, u] = &mut t;
            if GetProcessTimes(self.handle, a, b, k, u) != 0 {
                let f = |x: &FILETIME| (x.dwHighDateTime as u64) << 32 | x.dwLowDateTime as u64;
                let cpu = f(&t[2]) + f(&t[3]);
                let now = GetTickCount64() * 10_000;
                let cores = GetActiveProcessorCount(ALL_PROCESSOR_GROUPS).max(1) as f32;
                if self.last.0 != 0 && now > self.last.0 {
                    self.cpu = (cpu - self.last.1) as f32 / (now - self.last.0) as f32 / cores * 100.0;
                }
                self.last = (now, cpu);
            }
            let mut m: PROCESS_MEMORY_COUNTERS = zeroed();
            if K32GetProcessMemoryInfo(self.handle, &mut m, size_of::<PROCESS_MEMORY_COUNTERS>() as u32) != 0 {
                self.mem_mb = m.WorkingSetSize as u64 >> 20;
                if self.read.is_none_or(|t| t.elapsed() >= READ_EVERY) {
                    self.read = Some(Instant::now());
                    if self.trail.len() >= TRAIL {
                        self.trail.pop_front();
                    }
                    self.trail.push_back(self.mem_mb as u32);
                }
            }
        }
    }

    /// Lets the compositor draw the client into `area` of `host`: live, on the GPU, with no copying by us.
    /// Returns whether a picture is showing.
    pub fn preview(&mut self, host: HWND, area: Option<RECT>) -> bool {
        unsafe {
            let ready = !self.hwnd.is_null() && self.view != View::Asleep && IsWindowVisible(self.hwnd) != 0 && IsIconic(self.hwnd) == 0;
            let Some(area) = area.filter(|_| ready) else {
                self.drop_thumb();
                return false;
            };
            if self.thumb == 0 && DwmRegisterThumbnail(host, self.hwnd, &mut self.thumb) < 0 {
                self.thumb = 0;
                return false;
            }
            let mut c = zeroed();
            GetClientRect(self.hwnd, &mut c);
            let (sw, sh) = (c.right.max(1) as f32, c.bottom.max(1) as f32);
            let (w, h) = ((area.right - area.left) as f32, (area.bottom - area.top) as f32);
            let k = (w / sw).min(h / sh);
            let (dw, dh) = ((sw * k) as i32, (sh * k) as i32);
            let (x, y) = ((area.left + area.right - dw) / 2, (area.top + area.bottom - dh) / 2);
            let r = RECT { left: x, top: y, right: x + dw, bottom: y + dh };
            let same = self.thumb_rect.is_some_and(|o| (o.left, o.top, o.right, o.bottom) == (r.left, r.top, r.right, r.bottom));
            if !same {
                let mut p: DWM_THUMBNAIL_PROPERTIES = zeroed();
                p.dwFlags = DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY;
                p.rcDestination = r;
                p.fVisible = 1;
                p.fSourceClientAreaOnly = 1;
                DwmUpdateThumbnailProperties(self.thumb, &p);
                self.thumb_rect = Some(r);
            }
            true
        }
    }

    fn drop_thumb(&mut self) {
        if self.thumb != 0 {
            unsafe { DwmUnregisterThumbnail(self.thumb) };
            self.thumb = 0;
            self.thumb_rect = None;
        }
    }

    pub fn stop(&mut self) {
        unsafe {
            // Windows remembers mute per app; don't leave the next Roblox silent.
            if self.muted {
                audio::set_mute(self.pid, false);
                self.muted = false;
            }
            let own = OpenProcess(PROCESS_TERMINATE, 0, self.pid);
            let ok = TerminateProcess(if own.is_null() { self.handle } else { own }, 0) != 0;
            if !own.is_null() {
                CloseHandle(own);
            }
            if !ok && !self.hwnd.is_null() {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            }
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.drop_thumb();
        unsafe {
            UnhookWinEvent(self.hook);
            CloseHandle(self.handle);
        }
    }
}

fn offscreen(h: HWND) -> bool {
    unsafe { IsIconic(h) == 0 && MonitorFromWindow(h, MONITOR_DEFAULTTONULL).is_null() }
}

fn created(h: HANDLE) -> SystemTime {
    unsafe {
        let (mut c, mut e, mut k, mut u) = (zeroed::<FILETIME>(), zeroed(), zeroed(), zeroed());
        if GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) == 0 {
            return SystemTime::now();
        }
        // FILETIME counts 100 ns steps from 1601; Unix time starts 11,644,473,600 s later.
        let t = ((c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64).saturating_sub(116_444_736_000_000_000);
        SystemTime::UNIX_EPOCH + Duration::from_nanos(t * 100)
    }
}

/// Every client window on this desktop with its process id.
pub fn windows() -> Vec<(HWND, u32)> {
    let class = wide("WINDOWSCLIENT");
    let (mut out, mut h) = (Vec::new(), null_mut());
    unsafe {
        loop {
            h = FindWindowExW(null_mut(), h, class.as_ptr(), null_mut());
            if h.is_null() || out.len() > 200 {
                return out;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            out.push((h, pid));
        }
    }
}

/// Opens a process for monitoring if it really is the Roblox player.
pub fn open_client(pid: u32) -> Option<HANDLE> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return None;
        }
        let (mut b, mut n) = ([0u16; 1024], 1024u32);
        let ok = QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n) != 0
            && String::from_utf16_lossy(&b[..n as usize]).rsplit('\\').next().is_some_and(|f| f.eq_ignore_ascii_case(EXE));
        if !ok {
            CloseHandle(h);
        }
        ok.then_some(h)
    }
}

/// Roblox allows one client by claiming these names. If we own them first, each client runs on its own.
#[derive(Default)]
pub struct Locks([Option<usize>; 2]);

impl Locks {
    /// Must run on the UI thread: Windows ties mutex ownership to the calling thread.
    pub fn acquire(&mut self) -> bool {
        #[cfg(not(feature = "mock"))]
        const NAMES: [&str; 2] = ["ROBLOX_singletonMutex", "ROBLOX_singletonEvent"];
        #[cfg(feature = "mock")]
        const NAMES: [&str; 2] = ["LOMA_MOCK_singletonMutex", "LOMA_MOCK_singletonEvent"];
        for (slot, name) in self.0.iter_mut().zip(NAMES) {
            if slot.is_none() {
                unsafe {
                    let h = CreateMutexW(null_mut(), 0, wide(name).as_ptr());
                    if h.is_null() {
                        continue;
                    }
                    match WaitForSingleObject(h, 0) {
                        WAIT_OBJECT_0 | WAIT_ABANDONED => *slot = Some(h as usize),
                        _ => {
                            CloseHandle(h);
                        }
                    }
                }
            }
        }
        self.0.iter().all(Option::is_some)
    }
}
