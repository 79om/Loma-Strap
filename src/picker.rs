//! The color picker that slides up inside the window: its state and color maths. `ui` draws it.
use std::time::{Duration, Instant};

pub const SLIDE: Duration = Duration::from_millis(100);
/// How many custom colors are kept.
pub const SLOTS: usize = 16;

/// The 48 colors of Windows' own color dialog, row by row.
pub const BASIC: [u32; 48] = [
    0xff8080, 0xffff80, 0x80ff80, 0x00ff80, 0x80ffff, 0x0080ff, 0xff80c0, 0xff80ff, 0xff0000, 0xffff00, 0x80ff00, 0x00ff40, 0x00ffff, 0x0080c0, 0x8080c0, 0xff00ff,
    0x804040, 0xff8040, 0x00ff00, 0x008080, 0x004080, 0x8080ff, 0x800040, 0xff0080, 0x800000, 0xff8000, 0x008000, 0x008040, 0x0000ff, 0x0000a0, 0x800080, 0x8000ff,
    0x400000, 0x804000, 0x004000, 0x004040, 0x000080, 0x000040, 0x400040, 0x400080, 0x000000, 0x808000, 0x808040, 0x808080, 0x408080, 0xc0c0c0, 0x400040, 0xffffff,
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Area {
    Square,
    Hue,
}

pub struct Picker {
    /// Theme color being picked; `theme::N` is the accent in Settings.
    pub target: usize,
    pub old: u32,
    /// Hue 0-360, saturation and brightness 0-1. Kept apart from RGB so greys don't lose their hue.
    pub hsv: (f32, f32, f32),
    pub alpha: u32,
    pub drag: Option<Area>,
    /// Set by the first frame, so a slow start can't eat the animation.
    pub shown: Option<Instant>,
}

impl Picker {
    pub fn new(target: usize, old: u32) -> Self {
        let mut p = Self { target, old, hsv: (0.0, 0.0, 0.0), alpha: old >> 24, drag: None, shown: None };
        p.set(old);
        p
    }

    pub fn rgb(&self) -> u32 {
        to_rgb(self.hsv)
    }
    /// With the transparency the color had before.
    pub fn color(&self) -> u32 {
        self.alpha << 24 | self.rgb()
    }

    pub fn set(&mut self, rgb: u32) {
        let n = to_hsv(rgb);
        self.hsv = (if n.1 == 0.0 { self.hsv.0 } else { n.0 }, if n.2 == 0.0 { self.hsv.1 } else { n.1 }, n.2);
    }

    /// Moves within an area; `x` and `y` run from 0 to 1.
    pub fn point(&mut self, a: Area, x: f32, y: f32) {
        let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        match a {
            Area::Square => (self.hsv.1, self.hsv.2) = (x, 1.0 - y),
            Area::Hue => self.hsv.0 = y * 359.99,
        }
    }

}

/// How far up the panel has slid after `t` seconds, 0 to 1: quick at first, settling at the end.
pub fn slid(t: f32) -> f32 {
    1.0 - (1.0 - (t / SLIDE.as_secs_f32()).clamp(0.0, 1.0)).powi(3)
}

pub fn to_rgb((h, s, v): (f32, f32, f32)) -> u32 {
    let f = |n: f32| {
        let k = (n + h / 60.0) % 6.0;
        ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u32
    };
    f(5.0) << 16 | f(3.0) << 8 | f(1.0)
}

fn to_hsv(c: u32) -> (f32, f32, f32) {
    let (r, g, b) = ((c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, if max == 0.0 { 0.0 } else { d / max }, max / 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_survive() {
        for c in (0..0x100_0000).step_by(977).chain(BASIC) {
            assert_eq!(to_rgb(to_hsv(c)), c, "{c:06x}");
        }
        let mut p = Picker::new(0, 0x80ff0000);
        p.point(Area::Hue, 0.0, 0.5);
        assert_eq!(p.rgb(), 0x00ffff);
        p.set(0x808080);
        assert!((p.hsv.0 - 180.0).abs() < 0.1, "greys keep the hue");
        p.point(Area::Square, 9.0, -1.0);
        assert_eq!(p.color(), 0x8000ffff);
    }
}
