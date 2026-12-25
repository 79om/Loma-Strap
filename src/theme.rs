//! Colors and fonts: built-in themes, the custom theme editor's data, sharing as JSON.
use crate::{backdrop::Look, util::{data_dir, wide}};
use serde_json::{json, Map, Value};
use std::{fs, ptr::null_mut};
use windows_sys::Win32::System::Registry::*;

pub const N: usize = 20;
/// Editor label and CSS variable for each color, in display order.
pub const TOKENS: [(&str, &str); N] = [
    ("App background", "--bg-app"), ("Titlebar", "--bg-chrome"), ("Sidebar", "--bg-sidebar"), ("Preview background", "--bg-editor"),
    ("Console", "--bg-panel"), ("Status bar", "--bg-status"), ("Menus and cards", "--bg-elevated"), ("Inputs", "--bg-input"),
    ("Hover", "--bg-hover"), ("Selection", "--bg-active"), ("Borders", "--border"), ("Strong borders", "--border-strong"),
    ("Text", "--text"), ("Muted text", "--text-muted"), ("Faint text", "--text-faint"), ("Accent", "--accent"),
    ("Text on accent", "--on-accent"), ("Success", "--ok"), ("Warning", "--warn"), ("Danger", "--danger"),
];
pub const APP: usize = 0;
pub const CHROME: usize = 1;
pub const SIDEBAR: usize = 2;
pub const PREVIEW: usize = 3;
pub const PANEL: usize = 4;
pub const STATUS: usize = 5;
pub const CARD: usize = 6;
pub const INPUT: usize = 7;
pub const HOVER: usize = 8;
pub const ACTIVE: usize = 9;
pub const BORDER: usize = 10;
pub const STRONG: usize = 11;
pub const TEXT: usize = 12;
pub const MUTED: usize = 13;
pub const FAINT: usize = 14;
pub const ACCENT: usize = 15;
pub const ON_ACCENT: usize = 16;
pub const OK: usize = 17;
pub const WARN: usize = 18;
pub const DANGER: usize = 19;

/// 0xAARRGGBB
type Palette = [u32; N];
pub const BUILTIN: [(&str, Palette); 4] = [
    ("Dark", [0xff0a0a0a, 0xff111111, 0xff121212, 0xff080808, 0xff0c0c0c, 0xff141414, 0xff121212, 0xff1a1a1a, 0x12ffffff, 0x24ffffff, 0x14ffffff, 0x2effffff,
        0xfff4f4f5, 0xffa6a6ad, 0xff6f6f77, 0xffa1a1aa, 0xff0b0b0d, 0xff35c26b, 0xfff5b82e, 0xffff5c5c]),
    ("Light", [0xfff6f7f9, 0xffeceef2, 0xffeceef2, 0xffdfe3e9, 0xffffffff, 0xffe6e9ee, 0xffffffff, 0xfff6f7f9, 0x0f0b1a33, 0x1f0b1a33, 0x1f0b1a33, 0x3d0b1a33,
        0xff161a22, 0xff4e5868, 0xff6f7a8b, 0xff1f62c9, 0xffffffff, 0xff1a7a4a, 0xff8a5a00, 0xffc42b3c]),
    ("Winter", [0xff070d19, 0xff0a1222, 0xff0a1222, 0xff0c1526, 0xff0a1222, 0xff060b15, 0xff132038, 0xff070d19, 0x148cc8ff, 0x298cc8ff, 0x248cc8ff, 0x3d8cc8ff,
        0xffe6f1fb, 0xffa3b8cf, 0xff5d7390, 0xff6cc7ff, 0xff04121f, 0xff5cf0c0, 0xffffd27a, 0xffff6b81]),
    ("Loma", [0xff16120f, 0xff16120f, 0xff1c1613, 0xff0d0a08, 0xff1a1512, 0xff110e0b, 0xff231c17, 0xff120e0c, 0x14ffd9b8, 0x29ffd9b8, 0x1fffd9b8, 0x3dffd9b8,
        0xfff6ede4, 0xffb3a497, 0xff85776b, 0xffc9401f, 0xfffff5ee, 0xff7ccb7a, 0xfff0b45a, 0xffff8a70]),
];
const WINTER: usize = 2;
/// The radius until custom CSS sets one: then the look of the window decides. For fonts that's an empty name.
pub const UNSET: f32 = -1.0;
/// One-click accents on the settings page.
pub const ACCENTS: [u32; 8] = [0xffa1a1aa, 0xfff2f2f4, 0xffe5262b, 0xffe8762c, 0xff2fa866, 0xff3b82f6, 0xff8b5cf6, 0xffe0529c];

#[derive(Clone)]
pub struct Theme {
    pub c: Palette,
    pub radius: f32,
    pub font: String,
    pub mono: String,
}

/// What the custom theme editor holds. Empty strings mean "use the base theme".
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Custom {
    pub base: usize,
    pub over: [String; N],
    pub css: String,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Active {
    System,
    Builtin(usize),
    Custom,
    Saved(String),
}

pub struct Themes {
    pub active: Active,
    /// Accent chosen in Settings; wins over every theme. Empty means the theme's own.
    pub accent: String,
    pub custom: Custom,
    pub saved: Vec<(String, Custom)>,
    /// Colors added in the color picker, oldest first.
    pub swatches: Vec<u32>,
    /// Picture behind the app.
    pub look: Look,
}

pub fn parse_color(s: &str) -> Option<u32> {
    let s = s.trim().to_ascii_lowercase();
    if let Some(h) = s.strip_prefix('#') {
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(h, 16).ok()?;
        return match h.len() {
            3 => Some(0xff00_0000 | (v >> 8 & 15) * 0x11_0000 | (v >> 4 & 15) * 0x1100 | (v & 15) * 0x11),
            6 => Some(0xff00_0000 | v),
            8 => Some(v >> 8 | v << 24),
            _ => None,
        };
    }
    let inner = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb("))?.strip_suffix(')')?;
    let p = inner.split(',').map(|x| x.trim().parse::<f32>().ok()).collect::<Option<Vec<_>>>()?;
    if !(3..=4).contains(&p.len()) {
        return None;
    }
    let b = |v: f32| v.clamp(0.0, 255.0).round() as u32;
    let a = p.get(3).map_or(255, |a| b(a * 255.0));
    Some(a << 24 | b(p[0]) << 16 | b(p[1]) << 8 | b(p[2]))
}

pub fn show_color(c: u32) -> String {
    let (a, r, g, b) = (c >> 24, c >> 16 & 255, c >> 8 & 255, c & 255);
    if a == 255 { format!("#{:06x}", c & 0xff_ffff) } else { format!("rgba({r}, {g}, {b}, .{:02})", (a * 100 + 127) / 255) }
}

/// Black or white, whichever reads better on `c`.
fn ink_on(c: u32) -> u32 {
    let l = |s: u32| ((c >> s & 255) as f32 / 255.0).powf(2.2);
    if 0.2126 * l(16) + 0.7152 * l(8) + 0.0722 * l(0) > 0.19 { 0xff0b0b0d } else { 0xffffffff }
}

/// Every `--name: value` in the text, whatever selectors surround it.
fn css_vars(css: &str) -> Vec<(String, String)> {
    let mut clean = String::new();
    let mut rest = css;
    while let Some((a, b)) = rest.split_once("/*") {
        clean += a;
        rest = b.split_once("*/").map_or("", |x| x.1);
    }
    clean += rest;
    clean
        .split([';', '{', '}'])
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, _)| k.starts_with("--"))
        .collect()
}

impl Custom {
    /// The finished theme, plus the variables that couldn't be used.
    pub fn resolve(&self) -> (Theme, Vec<String>) {
        let mut t = builtin(self.base);
        for (c, o) in t.c.iter_mut().zip(&self.over) {
            *c = parse_color(o).unwrap_or(*c);
        }
        let mut bad = Vec::new();
        for (k, v) in css_vars(&self.css) {
            let family = || v.split(',').next().unwrap_or("").trim().trim_matches(['"', '\'']).chars().take(31).collect::<String>();
            let used = if let Some(i) = TOKENS.iter().position(|x| x.1 == k) {
                parse_color(&v).map(|c| t.c[i] = c).is_some()
            } else {
                match k.as_str() {
                    "--radius-md" => v.trim_end_matches("px").trim().parse::<f32>().ok().filter(|r| r.is_finite()).map(|r| t.radius = r.clamp(0.0, 24.0)).is_some(),
                    "--font-ui" => { t.font = family(); true }
                    "--font-mono" => { t.mono = family(); true }
                    _ => false,
                }
            };
            if !used {
                bad.push(k);
            }
        }
        (t, bad)
    }

    pub fn to_json(&self, name: &str) -> Value {
        let colors: Map<_, _> = TOKENS.iter().zip(&self.over).filter(|(_, v)| !v.is_empty()).map(|(t, v)| (t.1.to_string(), json!(v))).collect();
        json!({ "name": name, "base": BUILTIN[self.base].0, "colors": colors, "css": self.css })
    }

    pub fn from_json(v: &Value) -> Option<(String, Custom)> {
        let o = v.as_object()?;
        if !o.contains_key("base") && !o.contains_key("colors") && !o.contains_key("css") {
            return None;
        }
        let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("");
        let mut c = Custom { base: BUILTIN.iter().position(|b| b.0.eq_ignore_ascii_case(s("base"))).unwrap_or(0), css: s("css").chars().take(20_000).collect(), ..Default::default() };
        for (t, slot) in TOKENS.iter().zip(&mut c.over) {
            if let Some(x) = o.get("colors").and_then(|m| m.get(t.1)).and_then(Value::as_str).filter(|x| parse_color(x).is_some()) {
                *slot = x.into();
            }
        }
        Some((clean_name(s("name")), c))
    }
}

pub fn clean_name(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(40).collect::<String>().trim().to_string()
}

fn builtin(i: usize) -> Theme {
    Theme { c: BUILTIN[i].1, radius: UNSET, font: String::new(), mono: "Consolas".into() }
}

fn system_is_light() -> bool {
    let (mut v, mut n) = (0u32, 4u32);
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), wide("AppsUseLightTheme").as_ptr(), RRF_RT_REG_DWORD, null_mut(), &mut v as *mut _ as _, &mut n) == 0 && v == 1 }
}

impl Themes {
    pub fn load() -> Self {
        let v: Value = fs::read(data_dir().join("themes.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
        let saved: Vec<_> = v["saved"].as_array().into_iter().flatten().filter_map(Custom::from_json).filter(|s| !s.0.is_empty()).collect();
        let name = v["active"].as_str().unwrap_or("Dark");
        let active = match (name.strip_prefix("saved:"), BUILTIN.iter().position(|b| b.0 == name)) {
            (Some(n), _) if saved.iter().any(|s| s.0 == n) => Active::Saved(n.into()),
            (_, Some(i)) => Active::Builtin(i),
            _ if name == "system" => Active::System,
            _ if name == "custom" => Active::Custom,
            _ => Active::Builtin(0),
        };
        let custom = Custom::from_json(&v["custom"]).map_or(Custom { base: WINTER, ..Default::default() }, |c| c.1);
        let accent = v["accent"].as_str().filter(|a| parse_color(a).is_some()).unwrap_or("").to_string();
        let swatches = v["swatches"].as_array().into_iter().flatten().filter_map(|c| parse_color(c.as_str()?)).take(crate::picker::SLOTS).collect();
        let mut t = Self { active, accent, custom, saved, swatches, look: Look::from_json(&v["background"]) };
        t.follow_base();
        t
    }

    /// Until something is customized, the custom theme starts from the theme in use.
    fn follow_base(&mut self) {
        if let Active::Builtin(i) = self.active {
            if self.custom == (Custom { base: self.custom.base, ..Default::default() }) {
                self.custom.base = i;
            }
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let active = match &self.active {
            Active::System => "system".into(),
            Active::Builtin(i) => BUILTIN[*i].0.to_string(),
            Active::Custom => "custom".into(),
            Active::Saved(n) => format!("saved:{n}"),
        };
        let v = json!({ "active": active, "accent": self.accent, "background": self.look.to_json(), "swatches": self.swatches.iter().map(|c| show_color(*c)).collect::<Vec<_>>(), "custom": self.custom.to_json(""), "saved": self.saved.iter().map(|(n, c)| c.to_json(n)).collect::<Vec<_>>() });
        fs::create_dir_all(data_dir()).and_then(|_| fs::write(data_dir().join("themes.json"), format!("{v:#}"))).map_err(|e| format!("Couldn't save themes: {e}"))
    }

    pub fn resolve(&self) -> (Theme, Vec<String>) {
        let (mut t, bad) = match self.active {
            Active::System => (builtin(system_is_light() as usize), vec![]),
            Active::Builtin(i) => (builtin(i), vec![]),
            _ => self.custom.resolve(),
        };
        if let Some(a) = parse_color(&self.accent) {
            t.c[ACCENT] = a | 0xff00_0000;
            t.c[ON_ACCENT] = ink_on(a);
        }
        (t, bad)
    }

    /// The custom theme was just given an accent of its own: the newest choice wins.
    pub fn own_accent(&mut self) {
        if !self.custom.over[ACCENT].is_empty() || css_vars(&self.custom.css).iter().any(|v| v.0 == "--accent") {
            self.accent.clear();
        }
    }

    /// Entries of the theme list, in order.
    pub fn choices(&self) -> Vec<(String, Active)> {
        let mut v = vec![("Match system".to_string(), Active::System)];
        v.extend(BUILTIN.iter().enumerate().map(|(i, b)| (b.0.to_string(), Active::Builtin(i))));
        v.extend(self.saved.iter().map(|s| (s.0.clone(), Active::Saved(s.0.clone()))));
        v.push(("Custom".into(), Active::Custom));
        v
    }

    pub fn choose(&mut self, a: Active) {
        if let Active::Saved(n) = &a {
            if let Some(s) = self.saved.iter().find(|s| s.0 == *n) {
                self.custom = s.1.clone();
            }
        }
        self.active = a;
        self.follow_base();
    }

    pub fn store(&mut self, name: &str) -> Result<(), String> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("Type a theme name first.".into());
        }
        match self.saved.iter_mut().find(|s| s.0 == name) {
            Some(s) => s.1 = self.custom.clone(),
            None => self.saved.push((name.clone(), self.custom.clone())),
        }
        self.active = Active::Saved(name);
        Ok(())
    }

    pub fn copy(&self) -> String {
        let name = if let Active::Saved(n) = &self.active { n } else { "" };
        format!("{:#}", self.custom.to_json(name))
    }

    /// Returns the shared theme's name so it can be offered for saving.
    pub fn paste(&mut self, text: &str) -> Result<String, String> {
        let (name, c) = serde_json::from_str(text).ok().as_ref().and_then(Custom::from_json).ok_or("The clipboard doesn't hold a LomaStrap theme.")?;
        self.custom = c;
        self.active = Active::Custom;
        self.own_accent();
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(parse_color("#6cc7ff"), Some(0xff6cc7ff));
        assert_eq!(parse_color(" #ABC "), Some(0xffaabbcc));
        assert_eq!(parse_color("#11223380"), Some(0x80112233));
        assert_eq!(parse_color("rgba(140, 200, 255, .5)"), Some(0x808cc8ff));
        for bad in ["", "#12", "#gggggg", "#+12345", "rgb(1,2)", "red", "#é"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
        for (_, p) in BUILTIN {
            assert!(p.iter().all(|c| parse_color(&show_color(*c)).is_some()));
        }
    }

    #[test]
    fn css() {
        let c = Custom { css: ":root[data-theme] {\n --radius-md: 10px; /* --text: #000; */ --accent: #ff0000;\n}\n.x{--nope:1;--font-ui:\"Arial\", sans-serif}".into(), ..Default::default() };
        let (t, bad) = c.resolve();
        assert_eq!((t.radius, t.c[ACCENT], t.c[TEXT], t.font.as_str()), (10.0, 0xffff0000, BUILTIN[0].1[TEXT], "Arial"));
        assert_eq!(bad, ["--nope"]);
    }

    #[test]
    fn share_round_trip() {
        let mut a = Themes { active: Active::Custom, accent: String::new(), custom: Custom { base: 2, css: "--radius-md: 3px;".into(), ..Default::default() }, saved: vec![], swatches: vec![], look: Look::default() };
        a.custom.over[ACCENT] = "#123456".into();
        a.store("  Mine ").unwrap();
        let mut b = Themes { active: Active::System, accent: "#808080".into(), custom: Custom::default(), saved: vec![], swatches: vec![], look: Look::default() };
        assert_eq!(b.paste(&a.copy()).unwrap(), "Mine");
        assert_eq!(a.custom, b.custom);
        assert_eq!((b.accent.as_str(), b.resolve().0.c[ACCENT]), ("", 0xff123456));
        b.accent = "#a1a1aa".into();
        let t = b.resolve().0;
        assert_eq!((t.c[ACCENT], t.c[ON_ACCENT]), (0xffa1a1aa, 0xff0b0b0d));
        assert_eq!(ink_on(0xffe5262b), 0xffffffff);
        assert!(b.paste("[1]").is_err() && b.paste("{}").is_err() && b.paste("hi").is_err());
        assert!(a.store("  ").is_err());
        a.choose(Active::Builtin(0));
        assert_eq!(a.custom.base, 2, "someone's custom theme is left alone");
        a.custom = Custom { base: 2, ..Default::default() };
        a.choose(Active::Builtin(1));
        assert_eq!(a.custom.base, 1);
    }
}
