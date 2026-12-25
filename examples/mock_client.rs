//! Stand-in for the Roblox client used by the `mock` feature: same window class, animated picture.
#![windows_subsystem = "windows"]
#![allow(static_mut_refs)]
use std::{mem::zeroed, ptr::{null, null_mut}};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, System::{LibraryLoader::GetModuleHandleW, Threading::*}, UI::WindowsAndMessaging::*};
fn w(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
static mut N: i32 = 0;
static mut MULTI: bool = false;
unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_TIMER => { N += 1; InvalidateRect(h, null(), 0); 0 }
        WM_PAINT => {
            let mut ps = zeroed(); let dc = BeginPaint(h, &mut ps);
            let mut r: RECT = zeroed(); GetClientRect(h, &mut r);
            let hue = GetCurrentProcessId() % 3;
            let b = CreateSolidBrush([0x905020u32, 0x307030, 0x703070][hue as usize]); FillRect(dc, &r, b); DeleteObject(b);
            let x = (N * 7) % r.right.max(1); let q = RECT { left: x, top: r.bottom / 2, right: x + 120, bottom: r.bottom / 2 + 120 };
            let b = CreateSolidBrush(0xffffff); FillRect(dc, &q, b); DeleteObject(b);
            let t = w(&format!("frame {N}  {}x{}  lock held by launcher: {MULTI}  args: {}", r.right, r.bottom, std::env::args().skip(1).collect::<Vec<_>>().join(" ")));
            // A picture to show instead, as width, height and pixels.
            let shown = std::env::var("LOMA_MOCK_DIR").ok().and_then(|d| std::fs::read(std::path::Path::new(&d).join("logs").join("screen")).ok());
            if let Some(b) = &shown {
                let n = |i: usize| i32::from_le_bytes(b[i..i + 4].try_into().unwrap());
                let mut i: BITMAPINFO = zeroed();
                i.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: n(0), biHeight: -n(4), biPlanes: 1, biBitCount: 32, ..zeroed() };
                SetDIBitsToDevice(dc, 40, 0, n(0) as u32, n(4) as u32, 0, 0, 0, n(4) as u32, b[8..].as_ptr() as _, &i, DIB_RGB_COLORS);
            }
            TextOutW(dc, 30, if shown.is_some() { 400 } else { 30 }, t.as_ptr(), t.len() as i32 - 1); EndPaint(h, &ps); 0
        }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}
/// Writes a log the way Roblox does: header with the writing thread's id, then text.
fn log() {
    use std::{io::Write, time::{SystemTime, UNIX_EPOCH}};
    let id = std::process::id();
    let d = std::path::PathBuf::from(std::env::var("LOMA_MOCK_DIR").unwrap()).join("logs");
    std::fs::create_dir_all(&d).unwrap();
    // Like Roblox: a link goes to the newest client, and this one closes.
    if let Some(l) = std::env::args().find(|a| a.starts_with("roblox:")) {
        std::fs::write(d.join("link"), &l).unwrap();
        std::fs::write(d.join(format!("sent_{id}")), &l).unwrap();
        std::process::exit(0);
    }
    // Like Roblox: the frame rate limit is read once, a moment after starting.
    std::thread::sleep(std::time::Duration::from_millis(400));
    let set = std::fs::read_to_string(d.parent().unwrap().join("GlobalBasicSettings_13.xml")).unwrap_or_default();
    let cap = set.split("FramerateCap\">").nth(1).and_then(|s| s.split('<').next()).unwrap_or("none").to_string();
    std::fs::write(d.join(format!("cap_{id}")), cap).unwrap();
    let flags = std::fs::read_to_string(std::env::current_exe().unwrap().with_file_name("ClientSettings").join("ClientAppSettings.json")).unwrap_or("none".into());
    std::fs::write(d.join(format!("flags_{id}")), flags).unwrap();
    std::fs::write(d.join("newest"), id.to_string()).unwrap();
    let mut f = std::fs::File::create(d.join(format!("0.1_x_Player_{id:X}_last.log"))).unwrap();
    let tid = unsafe { GetCurrentThreadId() };
    let mut fat: Vec<u8> = Vec::new();
    std::hint::black_box(&fat);
    for n in 0u32.. {
        let s = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() % 86400;
        let h = format!("2026-12-23T{:02}:{:02}:{:02}.000Z,{n}.0,{tid:x},6", s / 3600, s / 60 % 60, s % 60);
        match n % 6 {
            0 => writeln!(f, "{h},Info [FLog::CreatorOutput] hello {n} from client {id}, user 123456789"),
            1 => writeln!(f, "second line of that print"),
            2 => writeln!(f, "{h},Warning [FLog::CreatorWarning] Warning: careful {n}"),
            3 => writeln!(f, "{h} [FLog::Error] something broke {n}"),
            4 => writeln!(f, "{h} [FLog::Graphics] SECRET-ENGINE-LINE"),
            _ => writeln!(f, "{h} [FLog::Output] SECRET-TICKET-LINE"),
        }.unwrap();
        if d.join("play").exists() && n % 6 == 5 { writeln!(f, "{h} [FLog::GameJoinLoadTime] Report game_join_loadtime: placeid:1, userid:{}, universeid:2", 1000 + id).unwrap(); }
        if std::path::Path::new(&d).join("join").exists() && n % 6 == 5 { writeln!(f, "{h} [FLog::Output] ! Joining game 'ab' place 1 at 10.0.0.1").unwrap(); }
        let account = std::fs::read_to_string(d.join("account")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(1000 + id);
        let mut enter = |place: &str, job: &str| {
            writeln!(f, "{h} [FLog::Output] ! Joining game '{job}' place {place} at 10.0.0.1").unwrap();
            writeln!(f, "{h} [FLog::GameJoinLoadTime] Report game_join_loadtime: placeid:{place}, join_time:0.5, universeid:77, userid:{account}").unwrap();
        };
        let mine = |n: &str| { let p = d.join(format!("{n}_{id}")); let t = std::fs::read_to_string(&p).ok(); if t.is_some() { let _ = std::fs::remove_file(p); } t };
        if let Some(n) = mine("mem") { fat = vec![1u8; n.trim().parse::<usize>().unwrap() << 20]; std::hint::black_box(&fat); }
        if mine("join").is_some() { enter("555", "aa-bb"); }
        if std::fs::read_to_string(d.join("newest")).is_ok_and(|p| p == id.to_string()) {
            if let Ok(l) = std::fs::read_to_string(d.join("link")) {
                let _ = std::fs::remove_file(d.join("link"));
                let part = |k: &str| l.split(k).nth(1).map(|s| s.split('&').next().unwrap().to_string());
                if !(d.join("full").exists() && l.contains("gameInstanceId")) { enter(&part("placeId=").unwrap(), &part("gameInstanceId=").unwrap_or("cc-dd".into())); }
            }
        }
        if let Some(c) = mine("lost") {
            writeln!(f, "{h},7 [FLog::Network] Connection lost\n{h},7 [FLog::Network] Disconnection Notification. Reason: {}", c.trim()).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
}
fn main() { std::thread::spawn(log); unsafe {
    let m = CreateMutexW(null(), 0, w("LOMA_MOCK_singletonMutex").as_ptr());
    MULTI = WaitForSingleObject(m, 0) == WAIT_TIMEOUT;
    std::thread::sleep(std::time::Duration::from_millis(700));
    let i = GetModuleHandleW(null()); let c = w("WINDOWSCLIENT");
    let mut k: WNDCLASSW = zeroed(); k.lpfnWndProc = Some(proc); k.hInstance = i; k.lpszClassName = c.as_ptr(); k.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    RegisterClassW(&k);
    let h = CreateWindowExW(0, c.as_ptr(), w("Mock client").as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 200, 150, 1000, 700, null_mut(), null_mut(), i, null());
    SetTimer(h, 1, 33, None);
    let mut g: MSG = zeroed(); while GetMessageW(&mut g, null_mut(), 0, 0) > 0 { DispatchMessageW(&g); }
} }
