//! A picture of one Roblox window, taken when the user presses their key. It's the picture Windows already has of
//! that window, so nothing touches the client, and nothing lying in front of it gets in.
use crate::{card, read::{self, Info}};
use std::{mem::{size_of, transmute, zeroed}, ptr::null_mut};
use windows_sys::{core::GUID, Win32::{
    Foundation::*, Graphics::{Gdi::*, GdiPlus::*}, Storage::Xps::PrintWindow,
    System::{Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream}, Memory::*},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
}};

/// Keys to choose from; the first is none.
pub const KEYS: [(&str, u32, u16); 11] = [
    ("Off", 0, 0), ("F6", 0, VK_F6), ("F7", 0, VK_F7), ("F8", 0, VK_F8), ("F9", 0, VK_F9), ("F10", 0, VK_F10),
    ("Ctrl + F6", MOD_CONTROL, VK_F6), ("Ctrl + F8", MOD_CONTROL, VK_F8), ("Ctrl + F10", MOD_CONTROL, VK_F10),
    ("Alt + G", MOD_ALT, b'G' as u16), ("Alt + H", MOD_ALT, b'H' as u16),
];
/// What the keys are for, as Windows reports them.
pub const SHOT: i32 = 1;
pub const NAME: i32 = 2;

/// Makes `KEYS[key]` ours wherever the user is, instead of the one before for the same thing. False if another
/// program has it.
pub fn listen(hwnd: HWND, id: i32, key: usize) -> bool {
    let (_, mods, vk) = KEYS[key];
    unsafe {
        UnregisterHotKey(hwnd, id);
        vk == 0 || RegisterHotKey(hwnd, id, mods | MOD_NOREPEAT, vk as u32) != 0
    }
}

/// A window as a JPEG. If `details` and it shows Deepwoken's server details, a card with those instead, and the
/// server's color. `copy` gets the same picture before it's compressed. Takes a moment, so not for the UI thread.
pub fn take(hwnd: HWND, details: bool, copy: impl FnOnce(&[u32], usize, usize)) -> Result<(Vec<u8>, Option<(Info, u32)>), String> {
    let (px, w, h) = picture(hwnd)?;
    let Some(i) = details.then(|| read::find(&px, w, h)).flatten() else {
        copy(&px, w, h);
        return Result::Ok((jpeg(&px, w as i32, h as i32).ok_or(FAILED)?, None));
    };
    // Tight at the bottom: another line can follow right below.
    const EDGE: f32 = 6.0;
    let [l, t, r, b] = i.area;
    let area = [(l - EDGE).max(0.0) as usize, (t - EDGE).max(0.0) as usize, ((r + EDGE) as usize).min(w), ((b + 3.0) as usize).min(h)];
    let (cw, ch) = (area[2].saturating_sub(area[0]), area[3].saturating_sub(area[1]));
    let (px, w, h) = card::draw(&i.name, &i.region, &i.up, &read::cut(&px, w, area), cw, ch).ok_or(FAILED)?;
    copy(&px, w, h);
    let color = card::color(&i.name);
    Result::Ok((jpeg(&px, w as i32, h as i32).ok_or(FAILED)?, Some((i, color))))
}
const FAILED: &str = "Windows couldn't take a picture of Roblox. Try again.";

/// Only the server's name, if a window shows Deepwoken's server details. Takes a moment too.
pub fn name(hwnd: HWND) -> Result<String, String> {
    let (px, w, h) = picture(hwnd)?;
    read::find(&px, w, h).map(|i| i.name).ok_or("Couldn't read a server name for sure. Try again with something darker behind it.".into())
}

/// A picture the way the clipboard wants it: 24 bits, so nothing can take it for see-through.
pub fn dib(px: &[u32], w: usize, h: usize) -> Vec<u8> {
    let stride = (w * 3).next_multiple_of(4);
    let mut b = Vec::with_capacity(40 + stride * h);
    for v in [40, w as u32, h as u32, 1 | 24 << 16, 0, (stride * h) as u32, 0, 0, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    for row in px.chunks(w).rev() {
        let end = b.len() + stride;
        row.iter().for_each(|p| b.extend(&p.to_le_bytes()[..3]));
        b.resize(end, 0);
    }
    b
}

/// The inside of a window: its pixels, width and height.
pub fn picture(hwnd: HWND) -> Result<(Vec<u32>, usize, usize), String> {
    unsafe {
        if IsHungAppWindow(hwnd) != 0 {
            return Err("Roblox isn't responding, so there's no screenshot.".into());
        }
        let mut r: RECT = zeroed();
        if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 || GetClientRect(hwnd, &mut r) == 0 || r.right < 1 || r.bottom < 1 {
            return Err("That client is hidden. Open it first.".into());
        }
        let (w, h) = (r.right, r.bottom);
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..zeroed() };
        let mut bits = null_mut();
        let dc = CreateCompatibleDC(null_mut());
        let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bmp.is_null() {
            DeleteDC(dc);
            return Err("There wasn't enough memory for a screenshot.".into());
        }
        let old = SelectObject(dc, bmp);
        // PW_CLIENTONLY and PW_RENDERFULLCONTENT: without the second one, games come out black.
        let ok = PrintWindow(hwnd, dc, 1 | 2) != 0;
        GdiFlush();
        let px = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
        let out = (ok && !blank(px)).then(|| (px.to_vec(), w as usize, h as usize));
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        out.ok_or(FAILED.into())
    }
}

/// One color all over: Windows had no picture.
fn blank(px: &[u32]) -> bool {
    px.iter().all(|p| (p ^ px[0]) & 0xff_ffff == 0)
}

fn jpeg(px: &[u32], w: i32, h: i32) -> Option<Vec<u8>> {
    const ENCODER: GUID = GUID::from_u128(0x557cf401_1a04_11d3_9a73_0000f81ef32e);
    const QUALITY: GUID = GUID::from_u128(0x1d5be4b5_fa4a_452d_9cdd_5db35105e7eb);
    const RGB32: i32 = 0x0002_2009;
    unsafe {
        let mut stream = null_mut();
        if CreateStreamOnHGlobal(null_mut(), 1, &mut stream) < 0 {
            return None;
        }
        let quality = 88u32;
        let how = EncoderParameters {
            Count: 1,
            Parameter: [EncoderParameter { Guid: QUALITY, NumberOfValues: 1, Type: 4, Value: &quality as *const _ as _ }],
        };
        let mut b = null_mut();
        let mut ok = GdipCreateBitmapFromScan0(w, h, w * 4, RGB32, px.as_ptr() as _, &mut b) == 0;
        if ok {
            ok = GdipSaveImageToStream(b as _, stream as _, &ENCODER, &how) == 0;
            GdipDisposeImage(b as _);
        }
        let mut out = None;
        let mut mem = null_mut();
        if ok && GetHGlobalFromStream(stream, &mut mem) >= 0 {
            let at = GlobalLock(mem) as *const u8;
            if !at.is_null() {
                let all = std::slice::from_raw_parts(at, GlobalSize(mem));
                // The memory is a bit longer than the picture, which ends with this mark.
                out = all.windows(2).rposition(|m| m == [0xff, 0xd9]).map(|e| all[..e + 2].to_vec());
                GlobalUnlock(mem);
            }
        }
        // IUnknown::Release; frees the memory too.
        let release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32 = transmute(*(*(stream as *const *const usize)).add(2));
        release(stream as _);
        out
    }
}

/// Opens the same server from a browser. Private servers don't let others in this way.
pub fn link(place: u64, job: &str) -> Option<String> {
    let ok = place > 0 && !job.is_empty() && job.len() <= 64 && job.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    ok.then(|| format!("https://www.roblox.com/games/start?placeId={place}&gameInstanceId={job}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() {
        unsafe {
            let (mut t, mut i): (usize, GdiplusStartupInput) = (0, zeroed());
            i.GdiplusVersion = 1;
            GdiplusStartup(&mut t, &i, null_mut());
        }
    }

    #[test]
    fn encodes() {
        start();
        for (w, h) in [(1, 1), (37, 5), (640, 361)] {
            let px: Vec<u32> = (0..w * h).map(|i| (i as u32).wrapping_mul(0x9e37) & 0xff_ffff).collect();
            let j = jpeg(&px, w, h).unwrap();
            assert!(j.starts_with(&[0xff, 0xd8, 0xff]) && j.ends_with(&[0xff, 0xd9]), "{w}x{h}");
        }
    }

    #[test]
    fn dibs() {
        let b = dib(&[0x010203, 0x040506, 0x070809, 0xff0a0b0c], 2, 2);
        assert_eq!((b.len(), &b[..4], &b[14..16]), (40 + 16, &[40, 0, 0, 0][..], &[24, 0][..]));
        // Last row first, blue first, rows filled up to four bytes.
        assert_eq!(b[40..], [9, 8, 7, 0x0c, 0x0b, 0x0a, 0, 0, 3, 2, 1, 6, 5, 4, 0, 0]);
    }

    #[test]
    fn blanks() {
        assert!(blank(&[0, 0xff00_0000, 0]));
        assert!(!blank(&[0, 1, 0]));
    }

    #[test]
    fn links() {
        assert_eq!(link(5, "aa-0b").unwrap(), "https://www.roblox.com/games/start?placeId=5&gameInstanceId=aa-0b");
        assert!(link(0, "aa").is_none() && link(5, "").is_none() && link(5, "a)b").is_none() && link(5, "a&b").is_none());
    }

    #[test]
    fn no_window() {
        assert!(take(null_mut(), true, |_, _, _| ()).is_err() && name(null_mut()).is_err());
    }

    /// Whether a real Roblox window (SHOT_PID) gives a picture. Says only how big it is; the picture isn't kept.
    #[test]
    #[ignore]
    fn real_client() {
        start();
        let pid: u32 = std::env::var("SHOT_PID").unwrap().parse().unwrap();
        for (h, _) in crate::instance::windows().into_iter().filter(|w| w.1 == pid) {
            let t = std::time::Instant::now();
            println!("{:?} in {:?}", take(h, true, |_, _, _| ()).map(|j| format!("{} KB, server details: {}", j.0.len() / 1024, j.1.is_some())), t.elapsed());
        }
    }
}
