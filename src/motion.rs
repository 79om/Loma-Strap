//! Timing and frame blending for everything in the window that moves.
use std::time::{Duration, Instant};

pub const PAGE: Duration = Duration::from_millis(140);
pub const MENU: Duration = Duration::from_millis(90);
pub const KNOB: Duration = Duration::from_millis(120);

/// 0..1 -> 0..1, quick start, settling at the end.
pub fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Progress of something that started at `since`, eased; 1.0 when done.
pub fn at(since: Instant, length: Duration) -> f32 {
    let gone = since.elapsed();
    if gone >= length { 1.0 } else { ease(gone.as_secs_f32() / length.as_secs_f32()) }
}

/// Blend of two 0xAARRGGBB colors, alpha included.
pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let mut o = [0];
    blend(&mut o, &[a], &[b], weight(t));
    o[0]
}

/// Out of 256, so both ends are exact.
fn weight(t: f32) -> u16 {
    (t.clamp(0.0, 1.0) * 256.0).round() as u16
}

/// Blend of two pictures of the same size.
pub fn cross(out: &mut [u32], a: &[u32], b: &[u32], t: f32) {
    blend(out, a, b, weight(t));
}

/// From this many pixels on, one core can't move the memory in time and a few share the work.
const BIG: usize = 1_500_000;
const BANDS: usize = 4;

/// Works on bytes: 16-bit multiplications are the widest ones every x64 processor has.
fn blend(out: &mut [u32], a: &[u32], b: &[u32], k: u16) {
    let n = out.len().min(a.len()).min(b.len()) * 4;
    // Any u32 is four valid bytes.
    let (o, a, b) = unsafe {
        (std::slice::from_raw_parts_mut(out.as_mut_ptr() as *mut u8, n), std::slice::from_raw_parts(a.as_ptr() as *const u8, n), std::slice::from_raw_parts(b.as_ptr() as *const u8, n))
    };
    let j = 256 - k;
    for ((o, a), b) in o.iter_mut().zip(a).zip(b) {
        *o = ((*a as u16 * j + *b as u16 * k) >> 8) as u8;
    }
}

/// A page turning into another: both drawn once, every frame put together from them.
pub struct Turn {
    from: Vec<u32>,
    to: Vec<u32>,
    size: (i32, i32),
    main: usize,
    rise: i32,
    start: Instant,
}

impl Turn {
    /// `main_left` = left edge of the page area (everything left of it is the sidebar).
    /// `rise` = pixels the new page moves up by. The clock starts now.
    pub fn new(from: Vec<u32>, to: Vec<u32>, size: (i32, i32), main_left: i32, rise: i32) -> Self {
        Self { from, to, size, main: main_left.clamp(0, size.0.max(0)) as usize, rise, start: Instant::now() }
    }

    pub fn size(&self) -> (i32, i32) {
        self.size
    }

    pub fn done(&self) -> bool {
        self.start.elapsed() >= PAGE
    }

    /// Writes the current frame. After `done` it is exactly the new page.
    pub fn frame(&self, out: &mut [u32]) {
        self.draw(out, at(self.start, PAGE));
    }

    /// Puts back the part of the new page that shouldn't move: `x` and `y` are where it starts and ends.
    pub fn hold(&self, out: &mut [u32], x: (i32, i32), y: (i32, i32)) {
        let (w, h) = self.size;
        if self.to.len() != out.len() || out.len() != (w.max(0) * h.max(0)) as usize {
            return;
        }
        let (a, b) = (x.0.clamp(0, w), x.1.clamp(0, w));
        for y in y.0.clamp(0, h)..y.1.clamp(0, h) {
            let at = (y * w + a) as usize..(y * w + b.max(a)) as usize;
            out[at.clone()].copy_from_slice(&self.to[at]);
        }
    }

    fn draw(&self, out: &mut [u32], t: f32) {
        let (w, h) = (self.size.0.max(0) as usize, self.size.1.max(0) as usize);
        let n = w * h;
        if n == 0 || [out.len(), self.from.len(), self.to.len()] != [n; 3] {
            return;
        }
        if t >= 1.0 {
            return out.copy_from_slice(&self.to);
        }
        let k = weight(t);
        let down = (self.rise as f32 * (1.0 - t)).round() as i64;
        let row = |y: usize| &self.to[y * w..(y + 1) * w];
        let band = |top: usize, out: &mut [u32]| {
            for (y, o) in (top..).zip(out.chunks_exact_mut(w)) {
                // Where the new page hasn't got a row yet, its nearest one stands in.
                let risen = row((y as i64 - down).clamp(0, h as i64 - 1) as usize);
                let old = &self.from[y * w..];
                let (side, main) = o.split_at_mut(self.main);
                blend(side, old, row(y), k);
                blend(main, &old[self.main..], &risen[self.main..], k);
            }
        };
        if n < BIG {
            return band(0, out);
        }
        let rows = h.div_ceil(BANDS);
        std::thread::scope(|s| {
            let mut bands = out.chunks_mut(rows * w).enumerate();
            let first = bands.next();
            let band = &band;
            for (i, o) in bands {
                s.spawn(move || band(i * rows, o));
            }
            if let Some((_, o)) = first {
                band(0, o);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing() {
        assert_eq!((ease(-1.0), ease(0.0), ease(1.0), ease(7.0)), (0.0, 0.0, 1.0, 1.0));
        assert!((0..100).all(|i| ease(i as f32 / 100.0) < ease((i + 1) as f32 / 100.0)));
        assert!(ease(0.5) > 0.8, "most of the way is quick");
        let now = Instant::now();
        assert!(at(now, Duration::from_secs(60)) < 0.1);
        assert_eq!((at(now, Duration::ZERO), at(now - PAGE, PAGE)), (1.0, 1.0));
    }

    #[test]
    fn mixing() {
        let (a, b) = (0x00ff_8001, 0xff00_40ff);
        assert_eq!((mix(a, b, 0.0), mix(a, b, 1.0), mix(a, b, 9.0)), (a, b, b));
        assert_eq!(mix(a, b, 0.5), 0x7f7f_6080);
        assert_eq!(mix(a, a, 0.3), a);
    }

    #[test]
    fn page_turns() {
        let (w, h) = (6, 40);
        let from = vec![0u32; w * h];
        // Every row its own color, so it shows which one was used.
        let to: Vec<u32> = (0..w * h).map(|i| (i / w) as u32 * 4).collect();
        let t = Turn::new(from.clone(), to.clone(), (w as i32, h as i32), 2, 10);
        let run = |t: &Turn, p| {
            let mut o = vec![7; w * h];
            t.draw(&mut o, p);
            o
        };
        assert_eq!(run(&t, 0.0), from);
        assert_eq!(run(&t, 1.0), to);
        let o = run(&t, 0.5); // Half way: five rows still to go.
        let px = |x: usize, y: usize| o[y * w + x];
        assert_eq!((px(0, 20), px(1, 20)), (40, 40), "the sidebar stays put");
        assert_eq!((px(2, 20), px(5, 20), px(2, 3), px(2, 39)), (30, 30, 0, 68));
        for rise in [-10, -9999, 9999, i32::MAX, i32::MIN] {
            run(&Turn::new(from.clone(), to.clone(), (w as i32, h as i32), 2, rise), 0.1);
        }
        let mut late = t;
        late.start -= PAGE;
        let mut o = from.clone();
        late.frame(&mut o);
        assert!(late.done() && o == to);
    }

    #[test]
    fn big_pages_match() {
        let (w, h) = (1500, 1003);
        let from: Vec<u32> = (0..(w * h) as u32).map(|i| i.wrapping_mul(2654435761) >> 8).collect();
        let to: Vec<u32> = from.iter().rev().copied().collect();
        let mut o = vec![0; from.len()];
        assert!(o.len() >= BIG);
        Turn::new(from.clone(), to.clone(), (w, h), 200, 14).draw(&mut o, 0.5);
        for (i, &p) in o.iter().enumerate() {
            let (x, y) = (i as i32 % w, i as i32 / w);
            let y = if x < 200 { y } else { (y - 7).max(0) };
            assert_eq!(p, mix(from[i], to[(y * w + x) as usize], 0.5), "{x} {y}");
        }
    }

    #[test]
    fn wrong_sizes_write_nothing() {
        for (from, to, out, size) in [(5, 6, 6, (3, 2)), (6, 5, 6, (3, 2)), (6, 6, 5, (3, 2)), (6, 6, 7, (3, 2)), (0, 0, 0, (0, 0)), (6, 6, 6, (-3, -2)), (0, 0, 4, (0, 9))] {
            for main in [-5, 1, 99] {
                let mut o = vec![9; out];
                let t = Turn::new(vec![1; from], vec![2; to], size, main, 14);
                t.draw(&mut o, 0.5);
                t.draw(&mut o, 1.0);
                assert!(o.iter().all(|&p| p == 9));
            }
        }
        let mut o = vec![9; 6];
        Turn::new(vec![0; 6], vec![4; 6], (3, 2), 99, 14).draw(&mut o, 0.5);
        assert_eq!(o, [2; 6], "all sidebar");
    }

    /// cargo test --release -- --ignored --nocapture speed
    #[test]
    #[ignore]
    fn speed() {
        for (w, h) in [(2560, 1400), (984, 641)] {
            let n = (w * h) as usize;
            let pages = [3u32, 5].map(|s| (0..n as u32).map(|i| i.wrapping_mul(s * 2654435761) >> 8).collect::<Vec<_>>());
            let [from, to] = pages;
            let (t, mut o) = (Turn::new(from, to, (w, h), 200, 14), vec![0; n]);
            let mut ms: Vec<f32> = (0..300)
                .map(|i| {
                    let s = Instant::now();
                    t.draw(std::hint::black_box(&mut o), i as f32 / 300.0);
                    s.elapsed().as_secs_f32() * 1000.0
                })
                .collect();
            ms.sort_by(f32::total_cmp);
            println!("{w}x{h}: median {:.3} ms, 99% {:.3} ms, worst {:.3} ms", ms[150], ms[297], ms[299]);
        }
    }
}
