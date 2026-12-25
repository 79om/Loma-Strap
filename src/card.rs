//! The picture that goes with a server's details: its name, region and age over artwork of its own. A light deep in
//! the sea, with depth lines around it, all worked out from the name: the same server always looks the same.
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::GdiPlus::*;

const W: usize = 1200;
const H: usize = 480;
/// Left and right of everything.
const MARGIN: f32 = 72.0;
/// Where the last lines of text, and the cut-out, end.
const FLOOR: f32 = 422.0;
/// Discord's dark theme, which the colors have to stand out from.
const DARK: Rgb = [0x11 as f32 / 255.0, 0x12 as f32 / 255.0, 0x14 as f32 / 255.0];
const SERIF: [&str; 4] = ["Palatino Linotype", "Georgia", "Cambria", "Times New Roman"];
const SANS: [&str; 3] = ["Segoe UI Semibold", "Segoe UI", "Arial"];

type Rgb = [f32; 3];

/// Words that say what color a server is.
const COLORS: &[(&str, u32)] = &[
    // Reds and pinks
    ("red", 0xf0524f), ("crimson", 0xe8405c), ("scarlet", 0xff4a3d), ("ruby", 0xee3a68), ("garnet", 0xd0485a), ("carmine", 0xe53a55),
    ("vermilion", 0xff5a3c), ("vermillion", 0xff5a3c), ("cherry", 0xf04668), ("maroon", 0xc4505e), ("burgundy", 0xc24c66), ("wine", 0xc05070), ("blood", 0xdc3c3c),
    ("bloody", 0xdc3c3c), ("cinnabar", 0xec5842), ("rose", 0xff7a9c), ("pink", 0xff8ac0), ("salmon", 0xff8f7d), ("coral", 0xff7f66), ("blush", 0xf5a0a8),
    ("fuchsia", 0xf55ad0), ("magenta", 0xf050c8), ("cerise", 0xec4a8c), ("peach", 0xffb48c),
    // Browns and oranges
    ("auburn", 0xc9684a), ("russet", 0xc86f42), ("rust", 0xcf6a3c), ("rusty", 0xcf6a3c), ("sienna", 0xd0764c), ("umber", 0xb5835a), ("brown", 0xb98058),
    ("chestnut", 0xc07858), ("mahogany", 0xc66650), ("sepia", 0xb8966e), ("chocolate", 0xb87c58), ("copper", 0xe08a55), ("bronze", 0xd29a5a), ("brass", 0xd8b45c),
    ("terracotta", 0xdc7a58), ("clay", 0xc98a6c), ("orange", 0xff9440), ("tangerine", 0xff9038), ("apricot", 0xffb070), ("carnelian", 0xec6a42), ("jasper", 0xd8654c),
    ("tan", 0xd6b48a), ("beige", 0xe4d4b0), ("khaki", 0xcfc08a), ("sand", 0xe0c890), ("oak", 0xc49a68), ("cedar", 0xc67f5e), ("wooden", 0xbe945f), ("leather", 0xba845a),
    // Yellows
    ("amber", 0xffb12e), ("gold", 0xf6c445), ("golden", 0xf6c445), ("gilded", 0xf2c650), ("yellow", 0xffdc4a), ("citrine", 0xf5d04c), ("topaz", 0xffc65c),
    ("saffron", 0xf8b830), ("ochre", 0xd69a3e), ("honey", 0xf2b444), ("lemon", 0xfff06a), ("mustard", 0xdcb440), ("wheat", 0xeed49a), ("sulfur", 0xeae05a), ("brimstone", 0xe8a03c),
    // Greens
    ("green", 0x5ed070), ("emerald", 0x3ed488), ("jade", 0x4cc894), ("viridian", 0x46b494), ("verdant", 0x6ccc5c), ("olive", 0xaab450), ("lime", 0xb0ec4c),
    ("mint", 0x98f0c4), ("moss", 0x8eb45a), ("mossy", 0x8eb45a), ("sage", 0xa8c49a), ("malachite", 0x34cc7c), ("peridot", 0xb8dc50), ("chartreuse", 0xc4f03c),
    ("forest", 0x5cb06c), ("fern", 0x76b868), ("beryl", 0x78dcb4), ("verdigris", 0x5cbcac), ("serpentine", 0x7cc084), ("celadon", 0xace1af),
    // Blues
    ("teal", 0x35c0b8), ("turquoise", 0x40dccc), ("cyan", 0x46e0f0), ("aqua", 0x58e6e6), ("aquamarine", 0x7cecd0), ("azure", 0x48a8ff), ("blue", 0x5494ff),
    ("cobalt", 0x4c80f4), ("sapphire", 0x4a7cf6), ("cerulean", 0x40b0e8), ("navy", 0x6a8cd8), ("ultramarine", 0x6478ff), ("lapis", 0x567ae8), ("lazuli", 0x567ae8),
    ("zircon", 0x7ccce8), ("larimar", 0x84d4ec), ("sky", 0x84ccff), ("ice", 0xb0e6fa), ("denim", 0x6c98d0), ("mithril", 0xa4d0ec),
    // Purples
    ("amethyst", 0xac7cf4), ("purple", 0xac6cf0), ("violet", 0xa676ff), ("indigo", 0x8078f8), ("lavender", 0xc4b0fa), ("lilac", 0xd0a8ec), ("mauve", 0xd4a2dc),
    ("plum", 0xc476c4), ("orchid", 0xdc80dc), ("tanzanite", 0x8a80f8), ("byzantium", 0xc064b4), ("heliotrope", 0xdc84fc), ("periwinkle", 0xa8b0ff), ("wisteria", 0xc0a4e8),
    // Metals, stones and what has no color
    ("white", 0xf0f3f8), ("ivory", 0xf4ecd4), ("pearl", 0xece6e4), ("alabaster", 0xf0eade), ("marble", 0xe2e4ea), ("porcelain", 0xe8f0f6), ("bone", 0xe6dcc4), ("opal", 0xbce8e0),
    ("moonstone", 0xc4d4f0), ("diamond", 0xc8f0ff), ("quartz", 0xf0d0dc), ("crystal", 0xb8e4f8), ("glass", 0xb8dce4), ("silver", 0xc8d0dc), ("platinum", 0xdcdfe2), ("chrome", 0xc8d6e0),
    ("steel", 0x9cb0c8), ("iron", 0xa4a8b0), ("tin", 0xb4bcc0), ("lead", 0x98a0b0), ("pewter", 0xa4acac), ("titanium", 0xb4b4bc), ("nickel", 0xbcb8a8), ("tungsten", 0xa0a4a8),
    ("gray", 0xa8b0b8), ("grey", 0xa8b0b8), ("slate", 0x8c9cb0), ("ash", 0xb4b0ac), ("ashen", 0xb4b0ac), ("stone", 0xaca89e), ("granite", 0xa8a0a4), ("basalt", 0x8c94a0),
    ("flint", 0x949ca0), ("charcoal", 0x9098a0), ("coal", 0x8e929c), ("black", 0x9094a8), ("ebony", 0xa08c84), ("jet", 0x8c92a4), ("onyx", 0x9088a8), ("obsidian", 0x8c84b4),
    ("sable", 0x9c8c88), ("hematite", 0xa09498), ("raven", 0x8890b4), ("ink", 0x7c8cc0), ("agate", 0xd8a07c), ("sandstone", 0xdcb488), ("cream", 0xfaedc8), ("snow", 0xeaf4fc),
];

/// Words that only suggest one; a real color anywhere in the name goes first.
const MOODS: &[(&str, u32)] = &[
    ("frozen", 0x9cdcf8), ("frigid", 0x9cdcf8), ("frosty", 0xa8e4f8), ("frost", 0xa8e4f8), ("icy", 0xb0e6fa), ("glacial", 0x98dcf0), ("snowy", 0xeaf4fc), ("burning", 0xff7038),
    ("blazing", 0xff7a30), ("fiery", 0xff6a38), ("flaming", 0xff6e34), ("molten", 0xff7c34), ("scorched", 0xe0683c), ("smoldering", 0xe87040), ("infernal", 0xf05038),
    ("stormy", 0x8ca8d8), ("thundering", 0x90a0ff), ("electric", 0x70c8ff), ("abyssal", 0x4c9cc8), ("drowned", 0x4cacb0), ("tidal", 0x40b4d0), ("oceanic", 0x3ca4d8),
    ("solar", 0xffc24c), ("sunny", 0xffd45c), ("radiant", 0xffe08c), ("lunar", 0xb8c8f4), ("celestial", 0xa8b4ff), ("astral", 0x9c90ff), ("starry", 0xa0acf8),
    ("toxic", 0xa0e040), ("venomous", 0x98d048), ("poisonous", 0x98d048), ("shadowy", 0x8c88b0), ("umbral", 0x9484c0), ("ghostly", 0xc0e0dc), ("spectral", 0xa8e8dc),
];

/// The color that fits a server's name, as 0xRRGGBB. Always light enough to be seen on something dark.
pub fn color(name: &str) -> u32 {
    let words = words(name);
    let known = |list: &[(&str, u32)]| words.iter().find_map(|w| list.iter().find(|c| c.0 == w).map(|c| c.1));
    lift(known(COLORS).or_else(|| known(MOODS)).unwrap_or_else(|| {
        let h = seed(name);
        hue((h % 360) as f32, 0.74 + (h >> 16 & 15) as f32 / 100.0, 0.68)
    }))
}

fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// A number for a name (FNV-1a), whatever its spacing and capitals.
fn seed(name: &str) -> u64 {
    let h = words(name).join(" ").bytes().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    scramble(h)
}

fn scramble(mut x: u64) -> u64 {
    x = (x ^ x >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ x >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ x >> 31
}

/// Hue in degrees, saturation and lightness.
fn hue(h: f32, s: f32, l: f32) -> u32 {
    let a = s * l.min(1.0 - l);
    pack([0.0, 8.0, 4.0].map(|n| {
        let k = (n + h / 30.0) % 12.0;
        l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    }), 0.5)
}

/// Mixed with white until it's easy to see on Discord's dark theme.
fn lift(c: u32) -> u32 {
    let from = unpack(c);
    (0..=20).map(|i| pack(mix(from, [1.0; 3], i as f32 / 20.0), 0.5)).find(|c| contrast(unpack(*c), DARK) >= 5.0).unwrap_or(0xff_ffff)
}

fn contrast(a: Rgb, b: Rgb) -> f32 {
    let light = |c: Rgb| {
        let [r, g, b] = c.map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

fn unpack(c: u32) -> Rgb {
    [c >> 16, c >> 8, c].map(|v| (v & 255) as f32 / 255.0)
}

/// `round` is 0.5, or anything from 0 to 1 to hide the steps in a gradient.
fn pack(c: Rgb, round: f32) -> u32 {
    let [r, g, b] = c.map(|v| (v * 255.0 + round).clamp(0.0, 255.0) as u32);
    r << 16 | g << 8 | b
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// Light on top of a color; never goes past white.
fn glow(c: Rgb, light: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|i| c[i] + light[i] * t * (1.0 - c[i]))
}

fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far a point is outside a rounded box (negative inside).
fn outside(x: f32, y: f32, [l, t, w, h]: [f32; 4], r: f32) -> f32 {
    let (dx, dy) = ((x - l - w / 2.0).abs() - w / 2.0 + r, (y - t - h / 2.0).abs() - h / 2.0 + r);
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r
}

/// Numbers from 0 to 1 that follow from the name.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, from: f32, to: f32) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        from + (to - from) * (scramble(self.0) >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Smooth random hills, about -0.7 to 0.7 high.
struct Noise([(f32, f32); 256]);

impl Noise {
    fn new(d: &mut Dice) -> Self {
        Self(std::array::from_fn(|_| d.roll(0.0, std::f32::consts::TAU).sin_cos()))
    }
    fn at(&self, x: f32, y: f32) -> f32 {
        let (cx, cy) = (x.floor(), y.floor());
        let (fx, fy) = (x - cx, y - cy);
        let corner = |i: i32, j: i32| {
            let k = (cx as i32 + i).wrapping_mul(0x1f1f_1f1f) ^ (cy as i32 + j).wrapping_mul(0x5f35_6495);
            let g = self.0[(k ^ k >> 8 ^ k >> 16) as u32 as usize & 255];
            g.0 * (fx - i as f32) + g.1 * (fy - j as f32)
        };
        let ease = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        let (u, v) = (ease(fx), ease(fy));
        let (a, b) = (corner(0, 0), corner(0, 1));
        let (a, b) = (a + (corner(1, 0) - a) * u, b + (corner(1, 1) - b) * u);
        a + (b - a) * v
    }
}

/// Everything about the artwork that differs between servers.
struct Scene {
    noise: Noise,
    accent: Rgb,
    /// The light: middle, radius, and where its bright side is.
    x: f32,
    y: f32,
    r: f32,
    side: (f32, f32),
    /// Pixels between two depth lines, and how far they wander.
    step: f32,
    wander: f32,
    /// Waves at the bottom, back to front: height, and three times length, size and start.
    waves: [(f32, [(f32, f32, f32); 3]); 4],
    /// Specks in the light: place, size and brightness.
    specks: Vec<[f32; 4]>,
}

impl Scene {
    fn new(name: &str, low: bool) -> Self {
        let mut d = Dice(seed(name));
        let noise = Noise::new(&mut d);
        let (x, r) = (d.roll(932.0, 1016.0), d.roll(64.0, 82.0));
        let y = if low { d.roll(196.0, 226.0) } else { d.roll(128.0, 146.0) };
        let side = d.roll(0.0, std::f32::consts::TAU).sin_cos();
        let (step, wander) = (d.roll(25.0, 34.0), d.roll(2.0, 3.6));
        let waves = std::array::from_fn(|i| {
            let back = 3.0 - i as f32;
            let long = d.roll(620.0, 900.0) - back * 60.0;
            (318.0 + i as f32 * 42.0 + d.roll(-8.0, 8.0), [(long, 15.0), (long * 0.43, 6.0), (long * 0.21, 2.2)].map(|(l, a)| (std::f32::consts::TAU / l, a, d.roll(0.0, std::f32::consts::TAU))))
        });
        let specks = (0..26).map(|_| {
            let (a, far) = (d.roll(0.0, std::f32::consts::TAU), d.roll(1.35, 4.2));
            [x + a.cos() * r * far, y + a.sin() * r * far * 0.8, d.roll(0.9, 2.3), d.roll(0.2, 0.7) * (1.0 - far / 6.0)]
        }).filter(|s| s[0] > 830.0).collect();
        Self { noise, accent: unpack(color(name)), x, y, r, side, step, wander, waves, specks }
    }

    /// Height of the sea floor, in depth lines: rings around the light that wander off.
    fn depth(&self, x: f32, y: f32) -> f32 {
        let far = (x - self.x).hypot(y - self.y);
        let n = self.noise.at(x / 210.0, y / 210.0) + 0.4 * self.noise.at(x / 95.0 + 40.0, y / 95.0);
        far / self.step + n * self.wander * smooth(self.r, self.r * 3.0, far)
    }

    fn pixel(&self, x: f32, y: f32) -> Rgb {
        let (dx, dy) = (x - self.x, y - self.y);
        let far = dx.hypot(dy);
        // Water: a little of the accent near the surface, nearly nothing at the bottom.
        let deep = y / H as f32;
        let mut c = mix(mix([0.022, 0.040, 0.066], self.accent, 0.085), [0.012, 0.018, 0.030], smooth(0.0, 1.0, deep));
        // Fog that catches the light.
        let fog = 0.5 + 0.55 * self.noise.at(x / 330.0 + 9.0, y / 150.0) + 0.3 * self.noise.at(x / 120.0, y / 70.0 + 30.0);
        // Streamers around the light, longer in some directions; another part of what makes each one its own.
        let (ax, ay) = if far > 0.0 { (dx / far, dy / far) } else { (0.0, 0.0) };
        let stream = (0.5 + 0.9 * self.noise.at(ax * 1.9 + 70.0, ay * 1.9) + 0.7 * self.noise.at(ax * 6.0, ay * 6.0 + 70.0)).clamp(0.0, 1.2);
        let halo = 0.30 * (-(far / (self.r * 1.7)).powi(2)).exp() + 0.42 * stream * (-(far - self.r).max(0.0) / (self.r * (0.35 + 0.75 * stream))).exp() + 0.24 * (-far / 250.0).exp() * (0.4 + fog);
        c = glow(c, self.accent, halo);

        // Depth lines, every fourth a bit brighter; gone where the text is.
        let d = self.depth(x, y);
        let slope = (self.depth(x + 1.0, y) - d).hypot(self.depth(x, y + 1.0) - d).max(0.004);
        let near = d.round();
        let line = 1.0 - smooth(0.45, 1.45, (d - near).abs() / slope);
        let major = if near.rem_euclid(4.0) == 0.0 { 1.0 } else { 0.5 };
        let seen = smooth(self.r * 1.15, self.r * 1.7, far) * (1.0 - smooth(130.0, 560.0, far)) * smooth(760.0, 920.0, x);
        c = glow(c, mix(self.accent, [1.0; 3], 0.15), line * major * seen * 0.62);

        // The light itself: a dark disc with a bright edge, brightest on one side.
        let toward = ax * self.side.0 + ay * self.side.1;
        let lit = 0.16 + 0.84 * smooth(-0.55, 1.0, toward);
        let inside = 1.0 - smooth(-0.8, 0.8, far - self.r);
        let shade = mix([0.010, 0.014, 0.024], self.accent, 0.05 + 0.13 * (far / self.r).min(1.0).powi(4) * lit);
        c = mix(c, shade, inside);
        let edge = far - self.r;
        let hot = mix(self.accent, [1.0; 3], 0.62);
        c = glow(c, hot, lit * (-(edge / 1.9).powi(2)).exp());
        c = glow(c, self.accent, lit * 0.62 * (-edge.abs() / if edge < 0.0 { 5.0 } else { 17.0 }).exp());

        for s in &self.specks {
            let q = ((x - s[0]).powi(2) + (y - s[1]).powi(2)) / (s[2] * s[2]);
            if q < 9.0 {
                c = glow(c, hot, s[3] * (-q).exp());
            }
        }

        // Waves in front, each darker than the one behind it, with light along the top.
        for (i, (base, parts)) in self.waves.iter().enumerate() {
            let i = i as f32;
            let top = base + parts.iter().map(|(k, a, p)| a * (x * k + p).sin()).sum::<f32>();
            let under = y - top;
            if under > -2.0 {
                let light = (-(dx / 330.0).powi(2)).exp();
                let body = mix([0.014, 0.024, 0.040], self.accent, 0.115 - i * 0.027 + (0.20 - i * 0.04) * light * (-under.max(0.0) / 55.0).exp());
                c = mix(c, body, smooth(-0.8, 0.8, under) * 0.86);
                c = glow(c, self.accent, (-(under / 1.1).powi(2)).exp() * (0.09 + (0.42 - i * 0.05) * light));
            }
        }
        // Darker toward the corners.
        let (vx, vy) = (x / W as f32 - 0.5, deep - 0.5);
        mix(c, [0.008, 0.011, 0.018], smooth(0.35, 0.95, vx.hypot(vy) * 1.2) * 0.6)
    }
}

/// Text on one line, spaces tidied, and shortened only if it can't be a name at all.
fn tidy(text: &str, most: usize) -> String {
    let t = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= most { t } else { t.chars().take(most - 1).chain(['\u{2026}']).collect() }
}

/// A family that can draw, with what has to be freed.
struct Font {
    family: *mut GpFontFamily,
    own: bool,
}

impl Font {
    fn new(names: &[&str]) -> Option<Font> {
        unsafe {
            let mut family = null_mut();
            for n in names {
                if GdipCreateFontFamilyFromName(crate::util::wide(n).as_ptr(), null_mut(), &mut family) == 0 {
                    return Some(Font { family, own: true });
                }
            }
            // Belongs to GDI+ itself.
            (GdipGetGenericFontFamilySansSerif(&mut family) == 0).then_some(Font { family, own: false })
        }
    }
    /// The outline of `text`, `size` pixels high, starting at `x` with its baseline at `y`; and how wide it is.
    fn line(&self, text: &str, size: f32, x: f32, y: f32) -> Option<(Outline, f32)> {
        unsafe {
            let mut path = null_mut();
            if GdipCreatePath(FillModeWinding, &mut path) != 0 {
                return None;
            }
            let path = Outline(path);
            let (mut up, mut em, mut format) = (0, 0, null_mut());
            GdipGetCellAscent(self.family, 0, &mut up);
            GdipGetEmHeight(self.family, 0, &mut em);
            // Belongs to GDI+ itself too.
            GdipStringFormatGetGenericTypographic(&mut format);
            let place = |x: f32| RectF { X: x, Y: y - size * up as f32 / em.max(1) as f32, Width: 0.0, Height: 0.0 };
            let text: Vec<u16> = text.encode_utf16().collect();
            let put = |x: f32| {
                let mut b = RectF { X: 0.0, Y: 0.0, Width: 0.0, Height: 0.0 };
                let ok = GdipAddPathString(path.0, text.as_ptr(), text.len() as i32, self.family, 0, size, &place(x), format) == 0 && GdipGetPathWorldBounds(path.0, &mut b, null_mut(), null_mut()) == 0;
                ok.then_some(b)
            };
            if text.is_empty() {
                return Some((path, 0.0));
            }
            // Once to see where it really starts, then so that this is at `x`.
            let b = put(x)?;
            GdipResetPath(path.0);
            let b = put(2.0 * x - b.X)?;
            Some((path, b.Width.max(0.0)))
        }
    }
    fn width(&self, text: &str) -> Option<f32> {
        Some(self.line(text, 100.0, 0.0, 0.0)?.1 / 100.0)
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        if self.own {
            unsafe { GdipDeleteFontFamily(self.family) };
        }
    }
}

struct Outline(*mut GpPath);

impl Drop for Outline {
    fn drop(&mut self) {
        unsafe { GdipDeletePath(self.0) };
    }
}

/// Which byte of the text layer something is drawn in.
const NAME: u32 = 0xffff_0000;
const VALUE: u32 = 0xff00_ff00;
const LABEL: u32 = 0xff00_00ff;

/// Fills the outlines, one color channel per kind of text. The rest stays 0.
fn ink(all: &[(Outline, u32)]) -> Option<Vec<u32>> {
    const RGB32: i32 = 0x0002_2009;
    let mut px = vec![0u32; W * H];
    unsafe {
        let (mut b, mut g) = (null_mut(), null_mut());
        if GdipCreateBitmapFromScan0(W as i32, H as i32, W as i32 * 4, RGB32, px.as_mut_ptr() as _, &mut b) != 0 {
            return None;
        }
        let mut ok = GdipGetImageGraphicsContext(b as _, &mut g) == 0;
        if ok {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias8x8);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
            for (path, c) in all {
                let mut brush = null_mut();
                ok &= GdipCreateSolidFill(*c, &mut brush) == 0 && GdipFillPath(g, brush as _, path.0) == 0;
                if !brush.is_null() {
                    GdipDeleteBrush(brush as _);
                }
            }
            GdipFlush(g, FlushIntentionSync);
            GdipDeleteGraphics(g);
        }
        GdipDisposeImage(b as _);
        ok.then_some(px)
    }
}

/// The name on one line, or on the two that let it be biggest. With its size.
fn lay(font: &Font, name: &str, room: f32) -> Option<(Vec<String>, f32)> {
    const BIG: f32 = 104.0;
    let size = |w: f32| (room / w.max(0.01)).min(BIG);
    let one = size(font.width(name)?);
    let mut best = (vec![name.to_string()], one);
    // One line looks better, so two have to be worth it.
    let mut worth = one * 1.12;
    if one < BIG {
        for (at, _) in name.match_indices(' ') {
            let (a, b) = (&name[..at], &name[at + 1..]);
            let (wa, wb) = (font.width(a)?, font.width(b)?);
            // Among equals, the one with the most even lines.
            let s = size(wa.max(wb)).min(98.0) - (wa - wb).abs() * 0.01;
            if s > worth {
                (best, worth) = ((vec![a.into(), b.into()], s), s);
            }
        }
    }
    Some(best)
}

/// Smaller or bigger, sharp but without jagged edges (Catmull-Rom, widened when shrinking).
fn scale(px: &[u32], w: usize, h: usize, tw: usize, th: usize) -> Vec<Rgb> {
    let taps = |from: usize, to: usize| -> Vec<Vec<(usize, f32)>> {
        let step = from as f32 / to as f32;
        let wide = step.max(1.0);
        (0..to).map(|i| {
            let mid = (i as f32 + 0.5) * step - 0.5;
            let (a, b) = ((mid - 2.0 * wide).ceil() as i64, (mid + 2.0 * wide).floor() as i64);
            let mut t: Vec<(usize, f32)> = (a..=b).map(|j| {
                let x = (j as f32 - mid).abs() / wide;
                let k = if x < 1.0 { (1.5 * x - 2.5) * x * x + 1.0 } else if x < 2.0 { ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0 } else { 0.0 };
                (j.clamp(0, from as i64 - 1) as usize, k)
            }).collect();
            let sum: f32 = t.iter().map(|t| t.1).sum();
            t.iter_mut().for_each(|t| t.1 /= sum);
            t
        }).collect()
    };
    let sum = |t: &[(usize, f32)], get: &dyn Fn(usize) -> Rgb| t.iter().fold([0.0; 3], |s: Rgb, (j, k)| {
        let p = get(*j);
        [s[0] + p[0] * k, s[1] + p[1] * k, s[2] + p[2] * k]
    });
    let (xs, ys) = (taps(w, tw), taps(h, th));
    let rows: Vec<Rgb> = (0..h).flat_map(|y| xs.iter().map(move |t| (y, t))).map(|(y, t)| sum(t, &|x| unpack(px[y * w + x]))).collect();
    ys.iter().flat_map(|t| (0..tw).map(move |x| (t, x))).map(|(t, x)| sum(t, &|y| rows[y * tw + x]).map(|v| v.clamp(0.0, 1.0))).collect()
}

/// Three box blurs of the name, which is close to a real one. From 0 to 1.
fn blur(px: &[u32], r: usize) -> Vec<f32> {
    let mut a: Vec<f32> = px.iter().map(|p| (p >> 16 & 255) as f32 / 255.0).collect();
    let mut b = vec![0.0; a.len()];
    let pass = |from: &[f32], to: &mut [f32], n: usize, step: usize, len: usize, next: usize| {
        for l in 0..n {
            let at = |i: usize| from[l * next + i * step];
            let mut sum: f32 = (0..r.min(len)).map(at).sum();
            for i in 0..len {
                sum += if i + r < len { at(i + r) } else { 0.0 };
                to[l * next + i * step] = sum.max(0.0) / (2 * r + 1) as f32;
                sum -= if i >= r { at(i - r) } else { 0.0 };
            }
        }
    };
    for _ in 0..3 {
        pass(&a, &mut b, H, 1, W, W);
        pass(&b, &mut a, W, W, H, 1);
    }
    a
}

/// The card: pixels (0x00RRGGBB, from the top), width and height. `cut` is the piece of the game with these details;
/// it's left out if there's none. Nothing if GDI+ can't draw.
pub fn draw(name: &str, region: &str, age: &str, cut: &[u32], cut_w: usize, cut_h: usize) -> Option<(Vec<u32>, usize, usize)> {
    let (name, region, age) = (tidy(name, 80), tidy(region, 48), tidy(age, 48));
    let (serif, sans) = (Font::new(&SERIF)?, Font::new(&SANS)?);
    let right = W as f32 - MARGIN;

    // The piece of the game, at the bottom right.
    let photo = (cut_w > 0 && cut_h > 0 && cut_w.checked_mul(cut_h).is_some_and(|n| cut.len() >= n)).then(|| {
        let k = (340.0 / cut_w as f32).min(112.0 / cut_h as f32).min(2.0);
        let (w, h) = (((cut_w as f32 * k) as usize).max(1), ((cut_h as f32 * k) as usize).max(1));
        (scale(&cut[..cut_w * cut_h], cut_w, cut_h, w, h), w, [(right as usize - w) as f32, (FLOOR as usize - h) as f32, w as f32, h as f32])
    });

    let mut text = Vec::new();
    text.push((sans.line("LomaStrap", 23.0, MARGIN, 66.0)?.0, LABEL));
    let (lines, size) = lay(&serif, &name, 736.0)?;
    let gap = size * 1.04;
    // Capitals are about 0.7 high; in the middle between the wordmark and the facts.
    let first = 196.0 + (size * 0.7 - gap * (lines.len() - 1) as f32) / 2.0;
    for (i, l) in lines.iter().enumerate() {
        text.push((serif.line(l, size, MARGIN, first + gap * i as f32)?.0, NAME));
    }

    // Region and age next to each other, both as big as the longer one allows.
    let facts: Vec<(&str, &str)> = [("Region", region.as_str()), ("Server age", age.as_str())].into_iter().filter(|f| !f.1.is_empty()).collect();
    let end = photo.as_ref().map_or(right, |p| p.2[0]) - 48.0;
    const APART: f32 = 60.0;
    const LABELS: f32 = 25.0;
    let mut wide = Vec::new();
    for (l, v) in &facts {
        wide.push((sans.width(l)? * LABELS, sans.width(v)?));
    }
    let total = |s: f32| wide.iter().map(|w| w.0.max(w.1 * s)).sum::<f32>() + APART * (facts.len().max(1) - 1) as f32;
    let mut size = 44.0;
    while size > 10.0 && total(size) > end - MARGIN {
        size -= 1.0;
    }
    let mut x = MARGIN;
    for ((l, v), w) in facts.iter().zip(&wide) {
        text.push((sans.line(l, LABELS, x, FLOOR - 56.0)?.0, LABEL));
        text.push((sans.line(v, size, x, FLOOR - 4.0)?.0, VALUE));
        x += w.0.max(w.1 * size) + APART;
    }
    let ink = ink(&text)?;
    let soft = blur(&ink, 9);

    let scene = Scene::new(&name, photo.is_none());
    let accent = scene.accent;
    let (bright, label) = (mix(accent, [1.0; 3], 0.90), mix(accent, [0.60, 0.66, 0.74], 0.25));
    let row = |y: usize, out: &mut [u32]| {
        for (x, o) in out.iter_mut().enumerate() {
            let (i, fx, fy) = (y * W + x, x as f32 + 0.5, y as f32 + 0.5);
            let mut c = scene.pixel(fx, fy);
            if let Some((px, w, at)) = &photo {
                let far = outside(fx, fy, *at, 10.0);
                if far < 40.0 {
                    // A shadow, the picture, and a thin frame around it.
                    c = mix(c, [0.0; 3], 0.55 * (-far.max(0.0) / 13.0).exp());
                    if far < 0.5 {
                        let (px_x, px_y) = ((fx - at[0]) as usize, (fy - at[1]) as usize);
                        if fx >= at[0] && fy >= at[1] && px_x < *w && px_y < at[3] as usize {
                            c = mix(c, px[px_y * w + px_x], (0.5 - far).clamp(0.0, 1.0));
                        }
                    }
                    c = mix(c, accent, 0.75 * (1.5 - (far - 0.5).abs()).clamp(0.0, 1.0));
                }
            }
            if soft[i] > 0.0 {
                c = glow(c, accent, soft[i] * 0.20);
            }
            let p = ink[i];
            if p & 0xff_ffff != 0 {
                let part = |s: u32| (p >> s & 255) as f32 / 255.0;
                c = mix(c, bright, part(16));
                c = mix(c, [0.93, 0.95, 0.97], part(8));
                c = mix(c, label, part(0));
            }
            // Less than one step of brightness, only to keep dark gradients from showing bands.
            let n = scramble(i as u64 + 1);
            *o = pack(c, ((n & 0xffff) + (n >> 16 & 0xffff)) as f32 / 131072.0);
        }
    };
    let mut px = vec![0u32; W * H];
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8);
    let some = H.div_ceil(threads);
    std::thread::scope(|s| {
        for (i, part) in px.chunks_mut(some * W).enumerate() {
            let row = &row;
            s.spawn(move || part.chunks_exact_mut(W).enumerate().for_each(|(y, out)| row(i * some + y, out)));
        }
    });
    Some((px, W, H))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::zeroed;
    use windows_sys::{core::GUID, Win32::System::Threading::{GetCurrentProcess, GetGuiResources}};

    fn start() {
        unsafe {
            let (mut t, mut i): (usize, GdiplusStartupInput) = (0, zeroed());
            i.GdiplusVersion = 1;
            GdiplusStartup(&mut t, &i, null_mut());
        }
    }

    #[test]
    fn same_every_time() {
        start();
        let cut: Vec<u32> = (0..200 * 70).map(|i| i * 7 & 0xff_ffff).collect();
        let a = draw("Glowing Amethyst Mantis", "Netherlands", "0d 0h 0m", &cut, 200, 70).unwrap();
        assert_eq!((a.0.len(), a.1, a.2), (W * H, W, H));
        assert!(a.0.iter().all(|p| p >> 24 == 0));
        assert!(a == draw("Glowing Amethyst Mantis", "Netherlands", "0d 0h 0m", &cut, 200, 70).unwrap());
        assert!(a.0 != draw("Frozen Auburn Lightborn", "Netherlands", "0d 0h 0m", &cut, 200, 70).unwrap().0);
    }

    #[test]
    fn odd_input() {
        start();
        let long = "Glowing Amethyst ".repeat(40);
        let word = "W".repeat(300);
        for (n, r, a, cut, w, h) in [
            ("", "", "", vec![], 0, 0), (" \n\t", "\0", " ", vec![], 5, 5), (&*long, &*long, &*long, vec![1; 9], 3, 3), (&*word, &*word, &*word, vec![1; 4000], 4000, 1),
            ("\u{6df1}\u{6d77} \u{0416}\u{1f30a}", "\u{202e}abc", "e\u{301}", vec![1; 4000], 1, 4000), ("a", "b", "c", vec![1; 10], usize::MAX, 2), ("a", "", "c", vec![0xffff_ffff; 1], 1, 1),
        ] {
            let c = draw(n, r, a, &cut, w, h).unwrap();
            assert_eq!((c.0.len(), c.1, c.2), (W * H, W, H));
        }
    }

    /// The name is never cut off and never reaches the light.
    #[test]
    fn names_fit() {
        start();
        let f = Font::new(&SERIF).unwrap();
        for n in ["Ox", "Glowing Amethyst Mantis", "Thundering Aquamarine Constellationborne", &"W".repeat(40), &"Wide ".repeat(16)] {
            let (lines, size) = lay(&f, n, 736.0).unwrap();
            assert_eq!(lines.join(" "), *n);
            assert!(lines.len() <= 2 && size <= 104.0);
            for l in lines {
                assert!(f.line(&l, size, MARGIN, 200.0).unwrap().1 <= 737.0, "{l}");
            }
        }
        let forty = lay(&f, "Thundering Aquamarine Constellationborne", 736.0).unwrap();
        assert!(forty.1 > 60.0, "{}", forty.1);
    }

    #[test]
    fn colors() {
        for (w, c) in COLORS.iter().chain(MOODS) {
            assert_eq!(*w, w.to_lowercase());
            assert_eq!(COLORS.iter().chain(MOODS).filter(|o| o.0 == *w).count(), 1, "{w} twice");
            assert!(contrast(unpack(color(w)), DARK) >= 5.0, "{w}");
            assert_eq!(color(&format!("Glowing {} Mantis", w.to_uppercase())), lift(*c), "{w}");
        }
        for i in 0..2000 {
            let n = format!("Server{i}");
            assert!(contrast(unpack(color(&n)), DARK) >= 5.0 && color(&n) <= 0xff_ffff, "{n}");
        }
        assert_eq!(color("Frozen Auburn Lightborn"), color("auburn"));
        assert_eq!(color("Frozen Lightborn"), color("frozen"));
        // Whole words only, and spacing doesn't matter.
        assert_ne!(color("Reddish Owl"), color("red"));
        assert_eq!(color(" lightborn  OWL "), color("Lightborn Owl"));
        color("");
    }

    #[test]
    fn no_leaks() {
        start();
        let count = || unsafe { GetGuiResources(GetCurrentProcess(), 0) };
        draw("Warm Up", "a", "b", &[], 0, 0);
        let before = count();
        for i in 0..50 {
            draw(&format!("Jade Owl {i}"), "Netherlands", "0d 0h 0m", &[0x336699; 400], 20, 20).unwrap();
        }
        // Tests running beside this one hold a few too; one lost per card would be 50.
        assert!(count() <= before + 25, "{before} -> {}", count());
    }

    /// Saves cards as PNGs in CARD_OUT to look at, with CARD_CUT (raw 0x00RRGGBB, 200x62) as the piece of the game.
    #[test]
    #[ignore]
    fn look() {
        const PNG: GUID = GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
        start();
        let out = std::env::var("CARD_OUT").unwrap();
        let cut: Vec<u32> = std::env::var("CARD_CUT").map_or(vec![], |p| std::fs::read(p).unwrap().chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect());
        for (i, (n, r, a)) in [
            ("Glowing Amethyst Mantis", "Netherlands", "0d 0h 0m"), ("Frozen Auburn Lightborn", "United States", "2d 14h 37m"), ("Jade Owl", "Singapore", "0d 3h 12m"),
            ("Thundering Aquamarine Constellationborne", "United Kingdom of Great Britain", "12d 23h 59m"), ("Silent Obsidian Leviathan", "Germany", "1d 6h 20m"),
            ("Ox", "Japan", "0d 0h 4m"), ("Wandering Ivory Kestrel", "Australia", "0d 9h 41m"), ("Incomprehensibilitiesandmoreletters", "Brazil", "0d 1h 2m"),
            ("Restless Crimson Tide", "France", "4d 1h 8m"), ("\u{6df1}\u{6d77} \u{041c}\u{043e}\u{0440}\u{0435}", "India", "0d 2h 2m"), ("Drifting Gold Heron", "Poland", ""),
        ].into_iter().enumerate() {
            let t = std::time::Instant::now();
            let bare = i == 8 || cut.is_empty();
            let (px, w, h) = draw(n, r, a, if bare { &[] } else { &cut }, if bare { 0 } else { 200 }, if bare { 0 } else { 62 }).unwrap();
            println!("{n}: {:?}", t.elapsed());
            unsafe {
                let mut b = null_mut();
                assert_eq!(GdipCreateBitmapFromScan0(w as i32, h as i32, w as i32 * 4, 0x0002_2009, px.as_ptr() as _, &mut b), 0);
                assert_eq!(GdipSaveImageToFile(b as _, crate::util::wide(&format!("{out}/card-{i}.png")).as_ptr(), &PNG, null_mut()), 0);
                GdipDisposeImage(b as _);
            }
        }
    }
}
