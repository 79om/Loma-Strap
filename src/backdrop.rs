//! Optional background picture: covers the window, blurred and dimmed toward the theme.
use crate::util::{data_dir, wide};
use serde_json::{json, Value};
use std::{
    fs, io::Read, mem::{size_of, zeroed}, os::windows::ffi::OsStrExt, path::{Path, PathBuf}, ptr::null_mut,
    time::{SystemTime, UNIX_EPOCH},
};
// GDI+ has an `Ok` of its own.
use std::result::Result::Ok;
use windows_sys::Win32::{Foundation::HWND, Graphics::GdiPlus::*, UI::Controls::Dialogs::*};

const PREFIX: &str = "background-";
const MAX_BLUR: u32 = 20;
const MAX_DIM: u32 = 90;
const MAX_BYTES: u64 = 40 << 20;
const MAX_PIXELS: u64 = 100_000_000;
const MAX_WINDOW: i32 = 16384;
const UNREADABLE: &str = "That file isn't a picture LomaStrap can read.";
/// Blur strength per step, as a share of the window's longer side, so every window size looks alike.
const SPREAD: f64 = 0.0018;
/// Pixel formats (GDI+ defines these as macros).
const RGB24: i32 = 0x0002_1808;
const PARGB32: i32 = 0x000E_200B;
const INDEXED: i32 = 0x0001_0000;
const ORIENTATION: u32 = 0x0112;

/// Saved choices.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// File name inside `data_dir()`; empty means no picture.
    pub file: String,
    /// 0..=20
    pub blur: u32,
    /// 0..=90 percent
    pub dim: u32,
}

impl Default for Look {
    fn default() -> Self {
        Self { file: String::new(), blur: 6, dim: 50 }
    }
}

impl Look {
    pub fn to_json(&self) -> Value {
        json!({ "file": self.file, "blur": self.blur, "dim": self.dim })
    }

    pub fn from_json(v: &Value) -> Self {
        let d = Self::default();
        let n = |k: &str, max: u32, or: u32| v[k].as_f64().map_or(or, |x| x.round().clamp(0.0, max as f64) as u32);
        Self { file: v["file"].as_str().filter(|f| ours(f)).unwrap_or("").into(), blur: n("blur", MAX_BLUR, d.blur), dim: n("dim", MAX_DIM, d.dim) }
    }
}

/// A bare name `adopt` could have made. Nothing else is ever opened or deleted.
fn ours(name: &str) -> bool {
    name.starts_with(PREFIX) && name.len() <= 80 && !name.contains("..") && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// Ready-to-draw pixels for one window size. Built when needed, kept until something changes.
pub struct Backdrop {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
    look: Look,
    base: u32,
}

impl Backdrop {
    /// `None` if there's no picture or it can't be read.
    pub fn build(look: &Look, base: u32, w: i32, h: i32) -> Option<Backdrop> {
        Self::build_in(&data_dir(), look, base, w, h)
    }

    fn build_in(dir: &Path, look: &Look, base: u32, w: i32, h: i32) -> Option<Backdrop> {
        if !ours(&look.file) || !(1..=MAX_WINDOW).contains(&w) || !(1..=MAX_WINDOW).contains(&h) {
            return None;
        }
        let px = Picture::open(&dir.join(&look.file)).ok()?.0.render(look, base, w as usize, h as usize)?;
        Some(Backdrop { w, h, px, look: look.clone(), base: base & 0xff_ffff })
    }

    /// Still valid?
    pub fn fits(&self, look: &Look, base: u32, w: i32, h: i32) -> bool {
        (self.w, self.h, self.base) == (w, h, base & 0xff_ffff) && self.look == *look
    }
}

/// Blue, green, red, unused: four floats fill one SSE register.
type Px = [f32; 4];

fn channels(c: u32) -> Px {
    [(c & 255) as f32, (c >> 8 & 255) as f32, (c >> 16 & 255) as f32, 0.0]
}

/// How each output pixel along one axis is mixed from source pixels.
struct Axis {
    /// Source pixels used by anything: `lo..hi`.
    lo: usize,
    hi: usize,
    /// First source pixel (counted from `lo`), and where its weights start and end.
    taps: Vec<(usize, usize, usize)>,
    weights: Vec<f32>,
}

/// Maps `from..from + len` of `src` pixels onto `out` pixels. Pixels past the edge repeat the edge, so no fringe.
fn axis(out: usize, src: usize, from: f64, len: f64, cubic: bool) -> Axis {
    let step = len / out as f64;
    let wide = step.max(1.0);
    let reach = wide * if cubic { 2.0 } else { 1.0 };
    let last = src as i64 - 1;
    let mut a = Axis { lo: src, hi: 0, taps: Vec::with_capacity(out), weights: Vec::new() };
    for i in 0..out {
        let mid = from + (i as f64 + 0.5) * step;
        let (l, r) = ((mid - reach).floor() as i64, (mid + reach).ceil() as i64);
        let (first, end) = (l.clamp(0, last), r.clamp(1, last + 1));
        let start = a.weights.len();
        a.weights.resize(start + (end - first) as usize, 0.0);
        for j in l..r {
            let x = ((j as f64 + 0.5 - mid) / wide).abs();
            let w = match (cubic, x) {
                (true, x) if x < 1.0 => (1.5 * x - 2.5) * x * x + 1.0,
                (true, x) if x < 2.0 => ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0,
                (true, _) => 0.0,
                _ => (1.0 - x).max(0.0),
            };
            a.weights[start + (j.clamp(first, end - 1) - first) as usize] += w as f32;
        }
        let sum: f32 = a.weights[start..].iter().sum();
        a.weights[start..].iter_mut().for_each(|w| *w /= sum);
        a.taps.push((first as usize, start, a.weights.len()));
        (a.lo, a.hi) = (a.lo.min(first as usize), a.hi.max(end as usize));
    }
    a.taps.iter_mut().for_each(|t| t.0 -= a.lo);
    a
}

fn add(sum: &mut Px, p: &Px, w: f32) {
    for (s, v) in sum.iter_mut().zip(p) {
        *s += v * w;
    }
}

/// Scales row by row, holding only the source rows the current output row needs. `read` fills columns `xs.lo..xs.hi`.
fn resample(xs: &Axis, ys: &Axis, mut read: impl FnMut(usize, &mut [Px]) -> bool, mut write: impl FnMut(&[Px])) -> bool {
    let w = xs.taps.len();
    let deep = ys.taps.iter().map(|t| t.2 - t.1).max().unwrap_or(1);
    let mut line = vec![[0f32; 4]; xs.hi - xs.lo];
    let mut ring = vec![[0f32; 4]; deep * w];
    let mut out = vec![[0f32; 4]; w];
    let mut next = 0;
    for &(first, a, b) in &ys.taps {
        next = next.max(first);
        while next < first + b - a {
            if !read(next + ys.lo, &mut line) {
                return false;
            }
            let at = next % deep * w;
            for (o, &(x, a, b)) in ring[at..at + w].iter_mut().zip(&xs.taps) {
                let mut sum = [0.0; 4];
                for (p, k) in line[x..].iter().zip(&xs.weights[a..b]) {
                    add(&mut sum, p, *k);
                }
                *o = sum;
            }
            next += 1;
        }
        out.fill([0.0; 4]);
        for (y, k) in (first..).zip(&ys.weights[a..b]) {
            let at = y % deep * w;
            for (o, p) in out.iter_mut().zip(&ring[at..at + w]) {
                add(o, p, *k);
            }
        }
        write(&out);
    }
    true
}

/// One box blur along the rows, written sideways: the next call does the other direction and turns it back.
fn smear(src: &[Px], out: &mut [Px], w: usize, h: usize, r: usize) {
    let share = 1.0 / (r * 2 + 1) as f32;
    for (y, row) in src.chunks_exact(w).enumerate() {
        let mut sum = [0.0; 4];
        add(&mut sum, &row[0], (r + 1) as f32);
        for x in 1..=r {
            add(&mut sum, &row[x.min(w - 1)], 1.0);
        }
        for x in 0..w {
            out[x * h + y] = sum.map(|s| s * share);
            let (new, old) = (row[(x + r + 1).min(w - 1)], row[x.saturating_sub(r)]);
            for i in 0..4 {
                sum[i] += new[i] - old[i];
            }
        }
    }
}

/// Three box radii that together come closest to a Gaussian blur of `sigma`.
fn boxes(sigma: f64) -> [usize; 3] {
    let spread = |r: usize| (r * (r + 1)) as f64 / 3.0;
    let mut r = [0; 3];
    for i in 0.. {
        let now: f64 = r.iter().map(|r| spread(*r)).sum();
        let more = spread(r[i % 3] + 1) - spread(r[i % 3]);
        if now + more / 2.0 > sigma * sigma {
            break;
        }
        r[i % 3] += 1;
    }
    r
}

/// An open GDI+ picture. The file stays locked until this is dropped.
struct Picture {
    image: *mut GpBitmap,
    w: usize,
    h: usize,
}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe { GdipDisposeImage(self.image as _) };
    }
}

impl Picture {
    /// The picture and its usual file extension.
    fn open(path: &Path) -> Result<(Picture, &'static str), String> {
        let missing = |_| "That file can't be opened.".to_string();
        let mut f = fs::File::open(path).map_err(missing)?;
        let info = f.metadata().map_err(missing)?;
        if info.len() > MAX_BYTES {
            return Err("That picture is over 40 MB. Pick a smaller one.".into());
        }
        // Looks at the content, so GDI+ never sees metafiles and other formats whatever the file is called.
        let mut head = [0u8; 4];
        let ext = match f.read_exact(&mut head).map(|_| &head) {
            Ok([0xff, 0xd8, 0xff, _]) => "jpg",
            Ok(b"\x89PNG") => "png",
            Ok(b"GIF8") => "gif",
            Ok([b'B', b'M', ..]) => "bmp",
            _ => return Err(UNREADABLE.into()),
        };
        drop(f);
        let name: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe {
            let mut p = Picture { image: null_mut(), w: 0, h: 0 };
            if GdipCreateBitmapFromFile(name.as_ptr(), &mut p.image) != 0 || p.image.is_null() {
                return Err(UNREADABLE.into());
            }
            p.measure();
            if p.w == 0 || p.h == 0 {
                return Err(UNREADABLE.into());
            }
            if p.w as u64 * p.h as u64 > MAX_PIXELS || p.w.max(p.h) > 65535 {
                return Err("That picture is over 100 megapixels. Pick a smaller one.".into());
            }
            p.turn();
            Ok((p, ext))
        }
    }

    unsafe fn measure(&mut self) {
        let (mut w, mut h) = (0, 0);
        GdipGetImageWidth(self.image as _, &mut w);
        GdipGetImageHeight(self.image as _, &mut h);
        (self.w, self.h) = (w as usize, h as usize);
    }

    /// Phones save photos sideways and note which way is up.
    unsafe fn turn(&mut self) {
        let mut n = 0;
        if GdipGetPropertyItemSize(self.image as _, ORIENTATION, &mut n) != 0 || !(size_of::<PropertyItem>() as u32..=4096).contains(&n) {
            return;
        }
        let mut b = vec![0u64; n as usize / 8 + 1];
        let item = b.as_mut_ptr() as *mut PropertyItem;
        if GdipGetPropertyItem(self.image as _, ORIENTATION, n, item) != 0 || (*item).r#type != 3 || (*item).length < 2 || (*item).value.is_null() {
            return;
        }
        let how = match ((*item).value as *const u16).read_unaligned() {
            2 => RotateNoneFlipX,
            3 => Rotate180FlipNone,
            4 => Rotate180FlipX,
            5 => Rotate90FlipX,
            6 => Rotate90FlipNone,
            7 => Rotate270FlipX,
            8 => Rotate270FlipNone,
            _ => return,
        };
        GdipImageRotateFlip(self.image as _, how);
        self.measure();
    }

    /// Scaled to cover `w` x `h`, centered, blurred, dimmed.
    fn render(&self, look: &Look, base: u32, w: usize, h: usize) -> Option<Vec<u32>> {
        let under = channels(base);
        let dim = look.dim.min(MAX_DIM) as f32 / 100.0;
        let mut px = Vec::with_capacity(w * h);
        let finish = |row: &[Px]| {
            px.extend(row.iter().map(|p| {
                let v = |i: usize| (p[i].clamp(0.0, 255.0) * (1.0 - dim) + under[i] * dim + 0.5) as u32;
                v(2) << 16 | v(1) << 8 | v(0)
            }))
        };
        let zoom = (w as f64 / self.w as f64).max(h as f64 / self.h as f64);
        let (cw, ch) = ((w as f64 / zoom).min(self.w as f64), (h as f64 / zoom).min(self.h as f64));
        let axes = |w: usize, h: usize, cubic: bool| {
            (axis(w, self.w, (self.w as f64 - cw) / 2.0, cw, cubic), axis(h, self.h, (self.h as f64 - ch) / 2.0, ch, cubic))
        };
        if look.blur == 0 {
            let (xs, ys) = axes(w, h, true);
            let mut rows = Rows::new(self, &xs, under);
            return resample(&xs, &ys, |y, out| rows.read(y, out), finish).then_some(px);
        }
        // Blurring a small copy looks the same and costs a fraction.
        let sigma = w.max(h) as f64 * SPREAD * look.blur.min(MAX_BLUR) as f64;
        let shrink = (sigma / 3.5).max(1.0);
        let small = |v: usize| (v as f64 / shrink).ceil() as usize;
        let (sw, sh) = (small(w), small(h));
        let (xs, ys) = axes(sw, sh, false);
        let mut rows = Rows::new(self, &xs, under);
        let mut a = Vec::with_capacity(sw * sh);
        if !resample(&xs, &ys, |y, out| rows.read(y, out), |row| a.extend_from_slice(row)) {
            return None;
        }
        let mut b = vec![[0f32; 4]; a.len()];
        for r in boxes(sigma / shrink) {
            smear(&a, &mut b, sw, sh, r);
            smear(&b, &mut a, sh, sw, r);
        }
        drop(b);
        let (xs, ys) = (axis(w, sw, 0.0, sw as f64, true), axis(h, sh, 0.0, sh as f64, true));
        resample(&xs, &ys, |y, out| {
            out.copy_from_slice(&a[y * sw + xs.lo..y * sw + xs.hi]);
            true
        }, finish).then_some(px)
    }
}

/// Reads the picture a few rows at a time, so it's never held a second time in another format.
struct Rows<'a> {
    from: &'a Picture,
    x: usize,
    w: usize,
    under: Px,
    alpha: bool,
    data: BitmapData,
    /// Rows locked right now.
    top: usize,
    end: usize,
}

impl<'a> Rows<'a> {
    fn new(from: &'a Picture, xs: &Axis, under: Px) -> Self {
        let (mut flags, mut format) = (0, 0);
        unsafe {
            GdipGetImageFlags(from.image as _, &mut flags);
            GdipGetImagePixelFormat(from.image as _, &mut format);
        }
        let alpha = flags & ImageFlagsHasAlpha as u32 != 0 || format & INDEXED != 0;
        Self { from, x: xs.lo, w: xs.hi - xs.lo, under, alpha, data: unsafe { zeroed() }, top: 0, end: 0 }
    }

    fn unlock(&mut self) {
        if self.end > 0 {
            unsafe { GdipBitmapUnlockBits(self.from.image, &mut self.data) };
            self.end = 0;
        }
    }

    fn read(&mut self, y: usize, out: &mut [Px]) -> bool {
        if !(self.top..self.end).contains(&y) {
            self.unlock();
            let n = 64.min(self.from.h - y);
            let r = Rect { X: self.x as i32, Y: y as i32, Width: self.w as i32, Height: n as i32 };
            let format = if self.alpha { PARGB32 } else { RGB24 };
            if unsafe { GdipBitmapLockBits(self.from.image, &r, ImageLockModeRead as u32, format, &mut self.data) } != 0 {
                return false;
            }
            (self.top, self.end) = (y, y + n);
        }
        let size = if self.alpha { 4 } else { 3 };
        let row = unsafe {
            let start = (self.data.Scan0 as *const u8).offset((y - self.top) as isize * self.data.Stride as isize);
            std::slice::from_raw_parts(start, self.w * size)
        };
        if self.alpha {
            for (o, p) in out.iter_mut().zip(row.chunks_exact(4)) {
                let clear = 1.0 - p[3] as f32 / 255.0;
                *o = [p[0] as f32 + self.under[0] * clear, p[1] as f32 + self.under[1] * clear, p[2] as f32 + self.under[2] * clear, 0.0];
            }
        } else {
            for (o, p) in out.iter_mut().zip(row.chunks_exact(3)) {
                *o = [p[0] as f32, p[1] as f32, p[2] as f32, 0.0];
            }
        }
        true
    }
}

impl Drop for Rows<'_> {
    fn drop(&mut self) {
        self.unlock();
    }
}

/// Copies a picture into our folder in place of `old`; returns the new file name, or a sentence for the user.
pub fn adopt(from: &Path, old: &str) -> Result<String, String> {
    adopt_in(&data_dir(), from, old)
}

fn adopt_in(dir: &Path, from: &Path, old: &str) -> Result<String, String> {
    let (p, ext) = Picture::open(from)?;
    // Decodes everything once: a good header says nothing about the rest. GDI+ still lets some damage pass.
    p.render(&Look { blur: 0, dim: 0, ..Look::default() }, 0, 8, 8).ok_or(UNREADABLE)?;
    drop(p);
    let failed = |e: std::io::Error| format!("Couldn't copy the picture: {e}");
    fs::create_dir_all(dir).map_err(failed)?;
    let mut stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64);
    // The clock can stand still between two quick calls.
    while ["jpg", "png", "gif", "bmp", "tmp"].iter().any(|e| dir.join(format!("{PREFIX}{stamp}.{e}")).exists()) {
        stamp += 1;
    }
    let name = format!("{PREFIX}{stamp}.{ext}");
    let temp = dir.join(format!("{PREFIX}{stamp}.tmp"));
    // Not fs::copy: that would also copy a read-only mark, and then we couldn't delete it later.
    let copy = || {
        std::io::copy(&mut fs::File::open(from)?, &mut fs::File::create(&temp)?)?;
        fs::rename(&temp, dir.join(&name))
    };
    copy().map_err(|e| {
        let _ = fs::remove_file(&temp);
        failed(e)
    })?;
    forget_in(dir, old);
    Ok(name)
}

/// Deletes our copy.
pub fn forget(file: &str) {
    forget_in(&data_dir(), file);
}

fn forget_in(dir: &Path, file: &str) {
    if ours(file) {
        let _ = fs::remove_file(dir.join(file));
    }
}

/// Windows' open-file dialog for pictures. Blocks and runs its own message loop; `None` if cancelled.
pub fn choose(owner: HWND) -> Option<PathBuf> {
    let filter = wide("Pictures\0*.jpg;*.jpeg;*.jfif;*.png;*.bmp;*.gif\0");
    let title = wide("Choose a background picture");
    let mut file = vec![0u16; 32768];
    unsafe {
        let mut o: OPENFILENAMEW = zeroed();
        o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        o.hwndOwner = owner;
        o.lpstrFilter = filter.as_ptr();
        o.lpstrFile = file.as_mut_ptr();
        o.nMaxFile = file.len() as u32;
        o.lpstrTitle = title.as_ptr();
        o.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR;
        if GetOpenFileNameW(&mut o) == 0 {
            return None;
        }
    }
    let n = file.iter().position(|c| *c == 0)?;
    Some(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&file[..n]).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Once, time::Instant};
    use windows_sys::core::GUID;

    const JPEG: u32 = 0x557C_F401;
    const PNG: u32 = 0x557C_F406;

    /// Starts GDI+ and empties a folder of the test's own.
    fn folder(name: &str) -> PathBuf {
        static START: Once = Once::new();
        START.call_once(|| unsafe {
            let (mut token, mut input): (usize, GdiplusStartupInput) = (0, zeroed());
            input.GdiplusVersion = 1;
            assert_eq!(GdiplusStartup(&mut token, &input, null_mut()), 0);
        });
        let d = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/backdrop-tests").join(name);
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A 24-bit BMP, by hand.
    fn bmp(path: &Path, w: usize, h: usize, at: impl Fn(usize, usize) -> u32) {
        let stride = (w * 3).next_multiple_of(4);
        let mut b = b"BM".to_vec();
        for v in [(54 + stride * h) as u32, 0, 54, 40, w as u32, h as u32, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
            b.extend(v.to_le_bytes());
        }
        for y in (0..h).rev() {
            let row = b.len();
            (0..w).for_each(|x| b.extend(&at(x, y).to_le_bytes()[..3]));
            b.resize(row + stride, 0);
        }
        fs::write(path, b).unwrap();
    }

    /// ARGB pixels as a file GDI+ encodes.
    fn save(path: &Path, w: usize, h: usize, px: &[u32], encoder: u32) {
        let id = GUID { data1: encoder, data2: 0x1A04, data3: 0x11D3, data4: [0x9A, 0x73, 0, 0, 0xF8, 0x1E, 0xF3, 0x2E] };
        let name = wide(path.to_str().unwrap());
        unsafe {
            let mut b = null_mut();
            assert_eq!(GdipCreateBitmapFromScan0(w as i32, h as i32, w as i32 * 4, 0x0026_200A, px.as_ptr() as _, &mut b), 0);
            assert_eq!(GdipSaveImageToFile(b as _, name.as_ptr(), &id, null_mut()), 0);
            GdipDisposeImage(b as _);
        }
    }

    fn look(file: &str, blur: u32, dim: u32) -> Look {
        Look { file: file.into(), blur, dim }
    }

    #[test]
    fn solid_stays_solid() {
        let d = folder("solid");
        bmp(&d.join("background-1.bmp"), 301, 97, |_, _| 0xc83207);
        for (w, h) in [(200, 131), (984, 641), (37, 400), (1, 1), (3, 900)] {
            for blur in [0, 1, 6, 20] {
                let b = Backdrop::build_in(&d, &look("background-1.bmp", blur, 0), 0xff00ff00, w, h).unwrap();
                assert_eq!(b.px.len(), (w * h) as usize);
                assert!(b.px.iter().all(|p| *p == 0xc83207), "{w}x{h} blur {blur}");
            }
        }
    }

    #[test]
    fn cover_keeps_the_center() {
        let d = folder("cover");
        // Red, a green middle square, blue: only the middle fits a square window.
        bmp(&d.join("background-1.bmp"), 300, 100, |x, _| [0xff0000, 0x00ff00, 0x0000ff][x / 100]);
        let b = Backdrop::build_in(&d, &look("background-1.bmp", 0, 0), 0, 50, 50).unwrap();
        for (i, p) in b.px.iter().enumerate() {
            assert!((2..48).contains(&(i % 50)) <= (*p == 0x00ff00), "{i} {p:06x}");
        }
        let b = Backdrop::build_in(&d, &look("background-1.bmp", 0, 0), 0, 300, 100).unwrap();
        assert_eq!((b.px[0], b.px[150], b.px[299], b.px[99 * 300]), (0xff0000, 0x00ff00, 0x0000ff, 0xff0000), "right way up, own size untouched");
        bmp(&d.join("background-2.bmp"), 100, 300, |_, y| [0xff0000, 0x00ff00, 0x0000ff][y / 100]);
        let b = Backdrop::build_in(&d, &look("background-2.bmp", 0, 0), 0, 400, 400).unwrap();
        assert_eq!((b.px[200 * 400], b.px[20 * 400 + 200], b.px[380 * 400 + 200]), (0x00ff00, 0x00ff00, 0x00ff00));
    }

    #[test]
    fn dim_blends_toward_the_theme() {
        let d = folder("dim");
        bmp(&d.join("background-1.bmp"), 20, 20, |_, _| 0xc86400);
        let at = |dim, blur| Backdrop::build_in(&d, &look("background-1.bmp", blur, dim), 0xff0a1464, 30, 20).unwrap().px[77];
        for blur in [0, 6] {
            assert_eq!(at(0, blur), 0xc86400);
            assert_eq!(at(50, blur), 0x693c32);
            assert_eq!(at(90, blur), 0x1d1c5a);
            assert_eq!(at(500, blur), 0x1d1c5a);
        }
    }

    #[test]
    fn blur_smooths_and_scales() {
        let d = folder("blur");
        bmp(&d.join("background-1.bmp"), 800, 500, |x, _| if x < 400 { 0 } else { 0xffffff });
        // How wide the edge is, as a share of the window.
        let edge = |blur, w: i32| {
            let b = Backdrop::build_in(&d, &look("background-1.bmp", blur, 0), 0, w, w * 5 / 8).unwrap();
            let row = &b.px[(b.h / 2 * w) as usize..][..w as usize];
            let step = row.windows(2).map(|p| (p[1] & 255) as i32 - (p[0] & 255) as i32).collect::<Vec<_>>();
            assert!(blur == 0 || step.iter().all(|s| *s >= -1), "no ripples");
            row.iter().filter(|p| (26..230).contains(&(**p & 255))).count() as f64 / w as f64
        };
        let e: Vec<f64> = [0, 1, 6, 20].iter().map(|b| edge(*b, 800)).collect();
        assert!(e[0] < 0.004 && e[0] < e[1] && e[1] * 3.0 < e[2] && e[2] * 2.5 < e[3], "{e:?}");
        for blur in [6, 13, 20] {
            let (small, big) = (edge(blur, 500), edge(blur, 2560));
            assert!((small / big - 1.0).abs() < 0.08, "blur {blur}: {small} {big}");
        }
        assert_eq!((boxes(0.0), boxes(3.47)), ([0; 3], [3; 3]));
    }

    #[test]
    fn transparent_and_turned() {
        let d = folder("formats");
        save(&d.join("background-1.png"), 2, 1, &[0x00ffffff, 0xff102030], PNG);
        let b = Backdrop::build_in(&d, &look("background-1.png", 0, 0), 0xffabcdef, 2, 1).unwrap();
        assert_eq!(b.px, [0xabcdef, 0x102030]);
        // A wide photo, red on the left; "6" says turn it clockwise, so red ends up on top.
        let px: Vec<u32> = (0..64 * 32).map(|i| if i % 64 < 32 { 0xffff0000 } else { 0xff0000ff }).collect();
        save(&d.join("plain.jpg"), 64, 32, &px, JPEG);
        let mut j = fs::read(d.join("plain.jpg")).unwrap();
        let mut exif = b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        exif.extend([6, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(exif.len(), 0x24);
        j.splice(2..2, exif);
        fs::write(d.join("background-2.jpg"), j).unwrap();
        let p = Picture::open(&d.join("background-2.jpg")).unwrap().0;
        assert_eq!((p.w, p.h), (32, 64));
        drop(p);
        let b = Backdrop::build_in(&d, &look("background-2.jpg", 0, 0), 0, 32, 64).unwrap();
        let (top, low) = (b.px[5 * 32 + 16], b.px[58 * 32 + 16]);
        assert!(top >> 16 > 200 && top & 255 < 60 && low >> 16 < 60 && low & 255 > 200, "{top:06x} {low:06x}");
    }

    #[test]
    fn fits_until_something_changes() {
        let d = folder("fits");
        bmp(&d.join("background-1.bmp"), 8, 8, |x, _| x as u32);
        let l = look("background-1.bmp", 6, 50);
        let b = Backdrop::build_in(&d, &l, 0xff112233, 40, 30).unwrap();
        assert!(b.fits(&l, 0xff112233, 40, 30));
        assert!(!b.fits(&l, 0xff112234, 40, 30) && !b.fits(&l, 0xff112233, 41, 30) && !b.fits(&l, 0xff112233, 40, 31));
        for other in [look("background-2.bmp", 6, 50), look("background-1.bmp", 7, 50), look("background-1.bmp", 6, 51), Look::default()] {
            assert!(!b.fits(&other, 0xff112233, 40, 30));
        }
        for (w, h) in [(0, 10), (10, 0), (-5, 10), (16385, 10), (10, i32::MAX)] {
            assert!(Backdrop::build_in(&d, &l, 0, w, h).is_none());
        }
        for file in ["", "background-9.bmp", "..\\fits\\background-1.bmp"] {
            assert!(Backdrop::build_in(&d, &look(file, 6, 50), 0, 9, 9).is_none(), "{file}");
        }
    }

    #[test]
    fn json() {
        let l = look("background-123.jpg", 20, 0);
        assert_eq!(Look::from_json(&l.to_json()), l);
        assert_eq!(Look::from_json(&Value::Null), look("", 6, 50));
        assert_eq!(Look::from_json(&json!({ "file": 3, "blur": "x", "dim": [] })), Look::default());
        assert_eq!(Look::from_json(&json!({ "blur": 999, "dim": -4 })), look("", 20, 0));
        assert_eq!(Look::from_json(&json!({ "blur": 1e300, "dim": 91.5 })), look("", 20, 90));
        for bad in ["..\\x", "C:\\x", "background-..\\x", "background-/x", "background-a\\b", "background-x:y", "settings.json", "background-..", "Background-1.png", "background-\0"] {
            assert_eq!(Look::from_json(&json!({ "file": bad })).file, "", "{bad}");
        }
    }

    #[test]
    fn adopt_and_forget() {
        let d = folder("adopt");
        let (ours, theirs) = (d.join("data"), d.join("theirs"));
        fs::create_dir_all(&theirs).unwrap();
        let list = || {
            let mut v: Vec<_> = fs::read_dir(&ours).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            v.sort();
            v
        };
        let good = theirs.join("böld.dat");
        bmp(&good, 40, 30, |x, y| (x * y) as u32);
        let first = adopt_in(&ours, &good, "").unwrap();
        assert!(first.starts_with("background-") && first.ends_with(".bmp"), "{first}");
        let second = adopt_in(&ours, &good, &first).unwrap();
        assert_ne!(first, second);
        assert_eq!(list(), [second.clone()], "the old copy is gone");

        fs::write(theirs.join("text.png"), "not a picture at all").unwrap();
        fs::write(theirs.join("empty.jpg"), "").unwrap();
        // Good starts, nothing sensible after.
        let mut junk = b"\x89PNG\r\n\x1a\n".to_vec();
        junk.extend([7; 500]);
        fs::write(theirs.join("junk.png"), &junk).unwrap();
        save(&theirs.join("whole.png"), 64, 64, &(0..4096u32).map(|i| i.wrapping_mul(0x9e3779b1) | 0xff000000).collect::<Vec<_>>(), PNG);
        let mut hurt = fs::read(theirs.join("whole.png")).unwrap();
        let n = hurt.len();
        hurt[n / 3..n / 3 + 200].fill(0x55);
        fs::write(theirs.join("hurt.png"), &hurt).unwrap();
        for bad in ["text.png", "empty.jpg", "junk.png"] {
            assert_eq!(adopt_in(&ours, &theirs.join(bad), &second), Err(UNREADABLE.into()), "{bad}");
        }
        assert!(adopt_in(&ours, &theirs.join("missing.png"), &second).is_err() && adopt_in(&ours, &theirs, &second).is_err());
        let big = fs::File::create(theirs.join("big.bmp")).unwrap();
        big.set_len(MAX_BYTES + 1).unwrap();
        assert!(adopt_in(&ours, &theirs.join("big.bmp"), &second).unwrap_err().contains("40 MB"));
        assert_eq!(list(), [second.clone()], "a failure leaves the old one alone");
        // GDI+ shows what it can of a picture damaged further in, so those are only kept from causing trouble.
        fs::rename(theirs.join("hurt.png"), theirs.join("background-hurt.png")).unwrap();
        let _ = Backdrop::build_in(&theirs, &look("background-hurt.png", 6, 50), 0, 30, 30);
        for (i, cut) in [30, 60, n / 2, n - 5].into_iter().enumerate() {
            let name = format!("background-cut{i}.png");
            fs::write(theirs.join(&name), &fs::read(theirs.join("whole.png")).unwrap()[..cut]).unwrap();
            let _ = Backdrop::build_in(&theirs, &look(&name, 6, 50), 0, 30, 30);
            fs::remove_file(theirs.join(&name)).expect("not left locked");
        }

        fs::write(ours.join("settings.json"), "{}").unwrap();
        for keep in ["settings.json", "..\\theirs\\text.png", "", "background-..\\settings.json"] {
            forget_in(&ours, keep);
        }
        assert!(ours.join("settings.json").exists() && theirs.join("text.png").exists());
        forget_in(&ours, &second);
        assert_eq!(list(), ["settings.json"]);
    }

    #[test]
    fn too_many_pixels() {
        let d = folder("huge");
        // Only a header: 1-bit, 20000 x 6000, about 15 MB on disk (sparse zeros).
        let mut b = b"BM".to_vec();
        for v in [62 + 2500 * 6000, 0, 62, 40, 20000, 6000, 1 | 1 << 16, 0, 0, 0, 0, 0, 0, 0, 0xffffffu32] {
            b.extend(v.to_le_bytes());
        }
        b.resize(b.len() + 2500 * 6000, 0);
        fs::write(d.join("huge.bmp"), b).unwrap();
        assert!(Picture::open(&d.join("huge.bmp")).err().unwrap().contains("megapixels"));
    }

    /// A gradient sky with a sun, hills and hard-edged boxes.
    fn scene(w: usize, h: usize) -> Vec<u32> {
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
                let mut c = [40.0 + 190.0 * v, 70.0 + 80.0 * v, 160.0 - 60.0 * v];
                if (u - 0.7).powi(2) * 1.78 + (v - 0.3).powi(2) < 0.012 {
                    c = [255.0, 225.0, 130.0];
                }
                if v > 0.68 + 0.08 * (u * 9.0).sin() {
                    c = [30.0, 90.0 + 40.0 * u, 60.0];
                }
                if (0.12..0.34).contains(&u) && (0.35..0.8).contains(&v) {
                    c = if (u * 45.0) as i32 % 2 == 0 && (v * 25.0) as i32 % 2 == 0 { [250.0, 240.0, 190.0] } else { [70.0, 40.0, 55.0] };
                }
                let grain = ((x * 7919 ^ y * 104729) % 9) as f32;
                px.push(c.iter().fold(0xff, |a, v| a << 8 | (v + grain).min(255.0) as u32));
            }
        }
        px
    }

    #[test]
    #[ignore = "timing and example pictures; run in release"]
    fn timing() {
        let d = folder("timing");
        save(&d.join("background-1.jpg"), 4000, 3000, &scene(4000, 3000), JPEG);
        for (w, h, limit) in [(984, 641, 250), (2560, 1400, 400)] {
            for blur in [0, 1, 6, 20] {
                let mut t: Vec<f64> = (0..5)
                    .map(|_| {
                        let s = Instant::now();
                        assert!(Backdrop::build_in(&d, &look("background-1.jpg", blur, 50), 0xff0a0a0a, w, h).is_some());
                        s.elapsed().as_secs_f64() * 1000.0
                    })
                    .collect();
                t.sort_by(f64::total_cmp);
                println!("{w}x{h} blur {blur}: median {:.0} ms, worst {:.0} ms", t[2], t[4]);
                assert!(t[2] < limit as f64);
            }
        }
        for (blur, dim) in [(0, 0), (6, 0), (20, 0), (6, 50)] {
            let b = Backdrop::build_in(&d, &look("background-1.jpg", blur, dim), 0xff0a0a0a, 984, 641).unwrap();
            let px: Vec<u32> = b.px.iter().map(|p| p | 0xff000000).collect();
            save(&d.join(format!("example-blur{blur}-dim{dim}.png")), 984, 641, &px, PNG);
        }
    }
}
