//! Shareable configs: the look, theme, options and FastFlags as one code to paste, and the ones the user kept.
//! Codes come from strangers, so everything in one is checked while reading; what isn't in `Config` can't be changed by one.
use crate::{
    flags::{sift, FastFlags, Flags},
    settings::{Opt, Settings, FPS, SCROLLBACK},
    skin::SKINS,
    theme::{clean_name, parse_color, Active, Custom, Themes, BUILTIN, N},
    util::{b64, data_dir, unb64},
};
use miniz_oxide::{deflate::compress_to_vec_zlib, inflate::{decompress_to_vec_zlib_with_limit, TINFLStatus}};
use serde_json::{json, Map, Value};
use std::{cell::Cell, fs, io::ErrorKind, path::{Path, PathBuf}};

const MARK: &str = "GSC1:";
const MAX_TEXT: usize = 64 * 1024;
const MAX_JSON: usize = 256 * 1024;
const MAX_KEPT: usize = 50;

/// The switches a config carries. Notifications, Discord, streamer mode and client output are the user's own business.
const SHARED: [(&str, Opt); 8] = [
    ("background", Opt::Background), ("previews", Opt::Previews), ("mute", Opt::Mute), ("tooltips", Opt::Tooltips),
    ("show_logs", Opt::ShowConsole), ("timestamps", Opt::Timestamps), ("clear_on_teleport", Opt::ClearOnTeleport), ("auto_rejoin", Opt::Rejoin),
];

#[derive(Clone, PartialEq, Debug)]
enum Look {
    System,
    Builtin(usize),
    Custom(String, Custom),
}

/// Only valid values get in here. `None`: the config doesn't say, so it's left as it is.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Config {
    skin: Option<usize>,
    theme: Option<Look>,
    accent: Option<String>,
    options: [Option<bool>; SHARED.len()],
    fps: Option<u32>,
    scrollback: Option<usize>,
    flags: Option<(bool, Flags)>,
    /// The custom theme while another one is in use. Only for Undo: it's never shared or kept.
    spare: Option<Custom>,
}

impl Config {
    pub fn capture(s: &Settings, t: &Themes, f: &FastFlags) -> Config {
        let (theme, spare) = match &t.active {
            Active::System => (Look::System, Some(t.custom.clone())),
            Active::Builtin(i) => (Look::Builtin(*i), Some(t.custom.clone())),
            Active::Custom => (Look::Custom(String::new(), t.custom.clone()), None),
            Active::Saved(n) => (Look::Custom(n.clone(), t.custom.clone()), None),
        };
        Config {
            skin: Some(s.skin),
            theme: Some(theme),
            accent: Some(t.accent.clone()),
            options: SHARED.map(|(_, o)| Some(s.is(o))),
            fps: Some(s.fps),
            scrollback: Some(s.scrollback),
            flags: Some((f.on, f.set.clone())),
            spare,
        }
    }

    /// Uses the config, all or nothing. Saving is up to the caller.
    pub fn apply(&self, s: &mut Settings, t: &mut Themes, f: &mut FastFlags) -> Result<(), String> {
        // Everything was checked on the way in, so past this point nothing can go wrong halfway.
        if self.is_empty() {
            return Err("There are no settings in that config.".into());
        }
        s.skin = self.skin.unwrap_or(s.skin);
        s.fps = self.fps.unwrap_or(s.fps);
        s.scrollback = self.scrollback.unwrap_or(s.scrollback);
        for ((_, o), on) in SHARED.iter().zip(self.options) {
            s.set(*o, on.unwrap_or(s.is(*o)));
        }
        if let Some(c) = &self.spare {
            t.custom = c.clone();
        }
        match &self.theme {
            Some(Look::System) => t.choose(Active::System),
            Some(Look::Builtin(i)) => t.choose(Active::Builtin(*i)),
            Some(Look::Custom(name, c)) => {
                t.custom = c.clone();
                // A saved theme of the user's only counts as in use if it's really the same one.
                let same = t.saved.iter().any(|x| x.0 == *name && x.1 == *c);
                t.active = if same { Active::Saved(name.clone()) } else { Active::Custom };
                if self.accent.is_none() {
                    t.own_accent();
                }
            }
            None => {}
        }
        if let Some(a) = &self.accent {
            t.accent = a.clone();
        }
        if let Some((on, set)) = &self.flags {
            f.put(*on, set.clone());
        }
        Ok(())
    }

    fn is_empty(&self) -> bool {
        *self == Config::default()
    }

    /// The config as text to share. `+` stands in for `_`, which chats take for underlining and swallow.
    pub fn code(&self) -> String {
        let json = Value::Object(self.shared().to_json()).to_string();
        format!("{MARK}{}", b64(&compress_to_vec_zlib(json.as_bytes(), 9)).replace('_', "+"))
    }

    /// Finds the code in whatever was pasted.
    pub fn read(text: &str) -> Result<Config, String> {
        if text.len() > MAX_TEXT {
            return Err("That's too much text for a config code.".into());
        }
        let mut why = "There's no config code in that text. They start with GSC1:".to_string();
        // The mark may be mentioned before the code itself; a few tries are plenty.
        for (i, _) in text.match_indices(MARK).take(8) {
            match unpack(&text[i + MARK.len()..]) {
                Ok(c) => return Ok(c),
                Err(e) => why = e,
            }
        }
        Err(why)
    }

    /// Short lines that say what's in it.
    pub fn summary(&self) -> Vec<String> {
        let mut v = Vec::new();
        v.extend(self.skin.map(|i| format!("Look: {}", SKINS[i].name)));
        let accent = self.accent.as_deref().and_then(parse_color).map(|c| format!("{} accent", color_name(c)));
        let theme = self.theme.as_ref().map(|t| match t {
            Look::System => "Match system",
            Look::Builtin(i) => BUILTIN[*i].0,
            Look::Custom(n, _) if n.is_empty() => "Custom",
            Look::Custom(n, _) => n,
        });
        v.extend(match (theme, accent) {
            (Some(t), Some(a)) => Some(format!("Theme: {t}, {a}")),
            (Some(t), None) => Some(format!("Theme: {t}")),
            (None, a) => a.map(|a| format!("Theme: {a}")),
        });
        let count = |on: bool| self.options.iter().filter(|o| **o == Some(on)).count();
        if count(true) + count(false) > 0 {
            v.push(format!("Options: {} on, {} off", count(true), count(false)));
        }
        v.extend(self.fps.map(|n| if n == 0 { "FPS limit: none".into() } else { format!("FPS limit: {n}") }));
        v.extend(self.scrollback.map(|n| format!("Console lines: {n}")));
        v.extend(self.flags.as_ref().map(|(on, set)| format!("FastFlags: {}{}", set.len(), if *on { "" } else { ", switched off" })));
        v
    }

    fn shared(&self) -> Config {
        Config { spare: None, ..self.clone() }
    }

    fn to_json(&self) -> Map<String, Value> {
        let mut m = Map::new();
        let mut put = |k: &str, v: Option<Value>| {
            v.map(|v| m.insert(k.into(), v));
        };
        put("look", self.skin.map(|i| json!(SKINS[i].name)));
        put("theme", self.theme.as_ref().map(|t| match t {
            Look::System => json!("system"),
            Look::Builtin(i) => json!(BUILTIN[*i].0),
            Look::Custom(n, c) => c.to_json(n),
        }));
        put("accent", self.accent.as_ref().map(|a| json!(a)));
        let options: Map<_, _> = SHARED.iter().zip(self.options).filter_map(|((k, _), on)| Some((k.to_string(), json!(on?)))).collect();
        put("options", (!options.is_empty()).then(|| options.into()));
        put("fps", self.fps.map(|n| json!(n)));
        put("scrollback", self.scrollback.map(|n| json!(n)));
        put("flags", self.flags.as_ref().map(|(on, set)| json!({ "on": on, "set": set })));
        put("spare", self.spare.as_ref().map(|c| c.to_json("")));
        m
    }

    /// Takes what it knows and what makes sense, and skips the rest: a newer version may have written it.
    fn from_json(v: &Value) -> Config {
        let accent = v["accent"].as_str().map(str::trim).filter(|a| a.is_empty() || color(a));
        Config {
            skin: v["look"].as_str().and_then(|n| SKINS.iter().position(|s| s.name == n)),
            theme: match v["theme"].as_str() {
                Some("system") => Some(Look::System),
                Some(n) => BUILTIN.iter().position(|b| b.0 == n).map(Look::Builtin),
                None => custom(&v["theme"]).map(|(n, c)| Look::Custom(n, c)),
            },
            accent: accent.map(str::to_string),
            options: SHARED.map(|(k, _)| v["options"][k].as_bool()),
            fps: v["fps"].as_u64().and_then(|n| FPS.into_iter().find(|f| *f as u64 == n)),
            scrollback: v["scrollback"].as_u64().map(|n| n.clamp(SCROLLBACK.0 as u64, SCROLLBACK.1 as u64) as usize),
            flags: v["flags"]["set"].is_object().then(|| (v["flags"]["on"] == true, sift(&v["flags"]["set"]).0)),
            spare: custom(&v["spare"]).map(|c| c.1),
        }
    }
}

/// Real colors are short; a valid one can still be padded to any length.
fn color(s: &str) -> bool {
    s.len() <= 64 && parse_color(s).is_some()
}

fn custom(v: &Value) -> Option<(String, Custom)> {
    let (name, mut c) = Custom::from_json(v)?;
    for i in 0..N {
        if !color(&c.over[i]) {
            c.over[i].clear();
        }
    }
    c.css.retain(|x| !x.is_control() || "\r\n\t".contains(x));
    Some((name, c))
}

/// Reads what follows the mark.
fn unpack(text: &str) -> Result<Config, String> {
    let damaged = || "That config code is damaged or incomplete. Copy all of it and try again.".to_string();
    // Chats wrap lines, quote them with > and slip in invisible characters.
    let skip = |c: &char| c.is_whitespace() || ">\u{200b}\u{2060}\u{feff}\u{ad}".contains(*c);
    let mut b: String = text.chars().filter(|c| !skip(c)).take_while(|c| c.is_ascii_alphanumeric() || "-_+".contains(*c)).map(|c| if c == '+' { '_' } else { c }).collect();
    // Words after the code end up in here too. The packed data knows its own end, so they only have to decode.
    if b.len() % 4 == 1 {
        b.pop();
    }
    let json = decompress_to_vec_zlib_with_limit(&unb64(&b).ok_or_else(damaged)?, MAX_JSON).map_err(|e| match e.status {
        TINFLStatus::HasMoreOutput => "That config is too big to be a real one.".to_string(),
        _ => damaged(),
    })?;
    let v: Value = serde_json::from_slice(&json).map_err(|_| damaged())?;
    let c = Config::from_json(&v).shared();
    if c.is_empty() { Err("There are no settings in that config that this version knows.".into()) } else { Ok(c) }
}

fn color_name(c: u32) -> &'static str {
    let [_, r, g, b] = c.to_be_bytes().map(i32::from);
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let d = hi - lo;
    if d < 24 {
        return if hi < 50 { "black" } else if lo > 225 { "white" } else { "gray" };
    }
    let hue = if hi == r { (g - b) * 60 / d } else if hi == g { 120 + (b - r) * 60 / d } else { 240 + (r - g) * 60 / d };
    match hue.rem_euclid(360) {
        0..=14 | 345..=359 => "red",
        15..=42 => "orange",
        43..=69 => "yellow",
        70..=159 => "green",
        160..=194 => "teal",
        195..=249 => "blue",
        250..=289 => "purple",
        _ => "pink",
    }
}

/// The user's own list.
#[derive(Default)]
pub struct Configs {
    pub list: Vec<(String, Config)>,
    /// Settings before the last paste or use, for Undo.
    pub before: Option<Config>,
    /// The file holds something that couldn't be read, so it's copied before it's written over.
    unread: Cell<bool>,
}

fn file() -> PathBuf {
    data_dir().join("configs.json")
}

impl Configs {
    pub fn load() -> Self {
        Self::load_from(&file())
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&file())
    }

    fn load_from(path: &Path) -> Self {
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) => return Self { unread: Cell::new(e.kind() != ErrorKind::NotFound), ..Default::default() },
        };
        let v: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let mut unread = !v["list"].is_array();
        let mut list = Vec::new();
        for x in v["list"].as_array().into_iter().flatten() {
            let (name, c) = (clean_name(x["name"].as_str().unwrap_or("")), Config::from_json(&x["config"]).shared());
            if name.is_empty() || c.is_empty() {
                unread = true;
            } else {
                list.push((name, c));
            }
        }
        let before = Some(Config::from_json(&v["before"])).filter(|c| !c.is_empty());
        Self { list, before, unread: Cell::new(unread) }
    }

    fn save_to(&self, path: &Path) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("Couldn't save your configs: {e}");
        if self.unread.get() {
            if path.exists() {
                let copy = (1..).map(|n| path.with_file_name(format!("configs.broken-{n}.json"))).find(|p| !p.exists());
                fs::copy(path, copy.unwrap_or_default()).map_err(fail)?;
            }
            self.unread.set(false);
        }
        let list: Vec<_> = self.list.iter().map(|(n, c)| json!({ "name": n, "config": c.to_json() })).collect();
        let v = json!({ "list": list, "before": self.before.as_ref().map(Config::to_json) });
        // Written beside it first, so a crash halfway can't cost the user their list.
        let new = path.with_extension("json.new");
        fs::create_dir_all(path.parent().unwrap_or(path)).and_then(|_| fs::write(&new, format!("{v:#}"))).and_then(|_| fs::rename(&new, path)).map_err(fail)
    }

    /// Adds it to the list, in place of one with the same name.
    pub fn keep(&mut self, name: &str, c: Config) -> Result<(), String> {
        let (name, c) = (clean_name(name), c.shared());
        if name.is_empty() {
            return Err("Type a config name first.".into());
        }
        match self.list.iter().position(|x| x.0 == name) {
            Some(i) => self.list[i].1 = c,
            None if self.list.len() >= MAX_KEPT => return Err(format!("You can keep {MAX_KEPT} configs. Remove one first.")),
            None => self.list.push((name, c)),
        }
        Ok(())
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.list.len() {
            self.list.remove(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backdrop, theme::ACCENT};

    type App = (Settings, Themes, FastFlags);

    fn plain() -> App {
        let t = Themes { active: Active::Builtin(0), accent: String::new(), custom: Custom::default(), saved: vec![], swatches: vec![], look: backdrop::Look::default() };
        (Settings::parse(""), t, FastFlags::default())
    }

    /// Everything a config carries is different from `plain`.
    fn busy() -> App {
        let mut a = plain();
        a.0 = Settings::parse("ui=Fluent\nfps_limit=60\nscrollback=900");
        SHARED.iter().for_each(|(_, o)| a.0.flip(*o));
        a.1.custom = Custom { base: 2, css: "/* é */\n--radius-md: 3px;".into(), ..Default::default() };
        a.1.custom.over[ACCENT] = "#123456".into();
        a.1.store("Midnight").unwrap();
        a.1.accent = "#3b82f6".into();
        a.2.low();
        a.2.on = true;
        a
    }

    fn capture(a: &App) -> Config {
        Config::capture(&a.0, &a.1, &a.2)
    }

    fn apply(c: &Config, a: &mut App) -> Result<(), String> {
        c.apply(&mut a.0, &mut a.1, &mut a.2)
    }

    fn pack(json: &[u8]) -> String {
        format!("{MARK}{}", b64(&compress_to_vec_zlib(json, 9)))
    }

    #[test]
    fn round_trip() {
        let (from, mut to) = (busy(), plain());
        let c = Config::read(&capture(&from).code()).unwrap();
        assert_eq!(c, capture(&from));
        apply(&c, &mut to).unwrap();
        assert_eq!((to.0.skin, to.0.fps, to.0.scrollback), (1, 60, 900));
        assert!(SHARED.iter().all(|(_, o)| to.0.is(*o) == from.0.is(*o)));
        assert_eq!((&to.1.active, &to.1.custom, to.1.accent.as_str()), (&Active::Custom, &from.1.custom, "#3b82f6"));
        assert!(to.2.on && to.2.set == from.2.set);
        assert_eq!(c.summary(), ["Look: Fluent", "Theme: Midnight, blue accent", "Options: 2 on, 6 off", "FPS limit: 60", "Console lines: 900", &format!("FastFlags: {}", from.2.set.len())]);
        for t in [Active::System, Active::Builtin(3)] {
            let mut a = plain();
            a.1.active = t.clone();
            apply(&Config::read(&capture(&a).code()).unwrap(), &mut to).unwrap();
            assert_eq!((&to.1.active, to.1.accent.as_str()), (&t, ""));
        }
    }

    #[test]
    fn pasted_from_a_chat() {
        let c = capture(&busy());
        let code = c.code();
        assert!(!code.contains('_'));
        let lines = |end: &str| code.as_bytes().chunks(40).map(|x| String::from_utf8_lossy(x).into_owned()).collect::<Vec<_>>().join(end);
        for text in [format!("  {code}\r\n"), lines("\r\n"), lines(" \n> "), lines("\u{200b}"), format!("```\n{code}\n```"), format!("GSC1: codes are neat, héy: {}", code.replace('+', "_"))] {
            assert_eq!(Config::read(&text).as_ref(), Ok(&c), "{text}");
        }
        // However many letters the words after it add.
        for n in 0..9 {
            assert_eq!(Config::read(&format!("try this {code} {} ok? thanks", "x".repeat(n))).as_ref(), Ok(&c), "{n}");
        }
    }

    #[test]
    fn damaged() {
        let code = capture(&busy()).code();
        for n in 0..code.len() {
            assert!(Config::read(&code[..n]).is_err(), "cut at {n}");
        }
        // The last letters may hold unused bits; before them any change shows.
        for i in MARK.len()..code.len() - 2 {
            let mut b = code.clone().into_bytes();
            b[i] = if b[i] == b'A' { b'B' } else { b'A' };
            assert!(Config::read(&String::from_utf8(b).unwrap()).is_err(), "changed at {i}");
        }
        for bad in ["", "hello", MARK, "GSC1:!!", "GSC1:AAAA", "GSC2:AAAA"] {
            assert!(Config::read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hostile() {
        let big = |r: Result<Config, String>| assert!(r.unwrap_err().contains("too"));
        big(Config::read(&pack(&vec![b' '; 40_000_000])));
        big(Config::read(&"GSC1:".repeat(20_000)));
        let deep = [b"{\"theme\":".as_slice(), &vec![b'['; 100_000]].concat();
        assert!(Config::read(&pack(&deep)).is_err());
        for v in [json!({}), json!([1]), json!("x"), json!(null), json!({ "look": 5, "theme": "Nope", "accent": "red", "options": [1], "fps": 1000, "scrollback": -5, "flags": 3 }), json!({ "spare": { "css": "x" } })] {
            assert!(Config::read(&pack(v.to_string().as_bytes())).is_err(), "{v}");
        }
        let v = json!({
            "look": "Fluent", "fps": 1e99, "scrollback": u64::MAX, "accent": format!("rgb({}1,2,3)", " ".repeat(500)), "later": { "a": [1] },
            "options": { "mute": "yes", "streamer": true, "tooltips": true },
            "theme": { "name": format!("a\n\u{0}{}", "b".repeat(999)), "base": "?", "css": format!("\u{0}\n{}", "x".repeat(50_000)), "colors": { "--accent": "nope", "--text": "#fff", "--ok": format!("rgb({}1,2,3)", " ".repeat(500)) } },
            "flags": { "on": 1, "set": { "FFlagDebugSkyGray": "true", "nonsense": "1", "FIntX": {}, "FStringX": "y".repeat(5000) } },
        });
        let c = Config::read(&pack(v.to_string().as_bytes())).unwrap();
        assert_eq!((c.skin, c.fps, c.scrollback, &c.accent), (Some(1), None, Some(10_000), &None));
        assert_eq!(c.options.iter().flatten().count(), 1);
        let Some(Look::Custom(name, t)) = &c.theme else { panic!() };
        assert!(name.len() == 40 && name.starts_with("ab") && t.base == 0 && t.css.len() < 20_000 && t.css.starts_with('\n'));
        assert_eq!(t.over.iter().filter(|o| !o.is_empty()).collect::<Vec<_>>(), ["#fff"]);
        let (on, set) = c.flags.unwrap();
        assert!(!on && set.len() == 2 && set["FFlagDebugSkyGray"] == "True" && set["FStringX"].len() == 1000);
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let c = Config::read(&pack(br#"{"v":9,"fps":60,"new":{"x":[1,2]},"options":{"mute":false,"lasers":true}}"#)).unwrap();
        assert_eq!(c.summary(), ["Options: 0 on, 1 off", "FPS limit: 60"]);
        let mut a = busy();
        apply(&c, &mut a).unwrap();
        let mut want = capture(&busy());
        (want.fps, want.options[2]) = (Some(60), Some(false));
        assert_eq!(capture(&a), want, "what it doesn't mention stays");
    }

    #[test]
    fn private_things_stay_out() {
        const OWN: [(&str, Opt); 13] = [
            ("streamer", Opt::Streamer), ("stream_proof", Opt::StreamProof), ("redirect_output", Opt::Output), ("redirect_errors", Opt::Errors), ("notify", Opt::Notify), ("memory_warning", Opt::Memory),
            ("discord_drops", Opt::TellDrops), ("discord_back", Opt::TellBack), ("discord_memory", Opt::TellMemory), ("shot_link", Opt::ShotLink), ("shot_info", Opt::ShotInfo), ("toasts", Opt::Toasts), ("shot_copy", Opt::ShotCopy),
        ];
        let options: Map<_, _> = OWN.iter().flat_map(|(k, _)| [(k.to_string(), json!(true))]).collect();
        for flipped in [false, true] {
            let mut a = plain();
            if flipped {
                OWN.iter().for_each(|(_, o)| a.0.flip(*o));
            }
            a.0.mini_at = Some((3, 4));
            a.1.swatches = vec![0xff112233];
            a.1.store("Mine").unwrap();
            let look = a.1.look.to_json();
            let was = OWN.map(|(_, o)| a.0.is(o));
            for on in [true, false] {
                let mut v = json!({ "fps": 60, "background": { "file": "C:\\x.png" }, "swatches": ["#fff"], "webhook": "x", "mini_at": "9,9" });
                v["options"] = options.keys().map(|k| (k.clone(), json!(on))).collect::<Map<_, _>>().into();
                apply(&Config::read(&pack(v.to_string().as_bytes())).unwrap(), &mut a).unwrap();
            }
            apply(&capture(&busy()), &mut a).unwrap();
            assert_eq!(OWN.map(|(_, o)| a.0.is(o)), was);
            assert_eq!((a.0.mini_at, a.1.swatches.as_slice(), a.1.look.to_json()), (Some((3, 4)), &[0xff112233][..], look));
            assert_eq!(a.1.saved.len(), 1);
            let json = Value::Object(capture(&a).to_json()).to_string();
            assert!(OWN.iter().all(|(k, _)| !json.contains(k)) && !json.contains("swatches") && !json.contains("mini"));
        }
    }

    #[test]
    fn failed_apply_changes_nothing() {
        let mut a = busy();
        a.2.draft = Some(("{".into(), "why".into()));
        assert!(apply(&Config::default(), &mut a).is_err());
        assert_eq!(capture(&a), capture(&busy()));
        assert!(a.2.draft.is_some() && a.1.active == Active::Saved("Midnight".into()));
    }

    #[test]
    fn undo_brings_everything_back() {
        // A custom theme that isn't in use or saved anywhere would be lost otherwise.
        let mut a = plain();
        a.1.custom.css = "--radius-md: 9px;".into();
        let before = capture(&a);
        assert!(!before.code().is_empty() && Config::read(&before.code()).unwrap().spare.is_none());
        apply(&capture(&busy()), &mut a).unwrap();
        assert_ne!(capture(&a), before);
        apply(&before, &mut a).unwrap();
        assert_eq!((capture(&a), a.1.custom.css.as_str()), (before, "--radius-md: 9px;"));
        let mut a = busy();
        let before = capture(&a);
        apply(&capture(&plain()), &mut a).unwrap();
        apply(&before, &mut a).unwrap();
        assert_eq!((&a.1.active, capture(&a)), (&Active::Saved("Midnight".into()), before));
    }

    #[test]
    fn keeping() {
        let (one, two) = (capture(&plain()), capture(&busy()));
        let mut l = Configs::default();
        assert!(l.keep(" \n ", one.clone()).is_err());
        l.keep("  Mine\n ", one.clone()).unwrap();
        l.keep("Mine", two.clone()).unwrap();
        assert_eq!(l.list, [("Mine".to_string(), two.clone())]);
        for i in 1..MAX_KEPT {
            l.keep(&format!("{i}{}", "x".repeat(60)), one.clone()).unwrap();
        }
        assert!(l.list.iter().all(|x| x.0.len() <= 40 && x.1.spare.is_none()));
        assert!(l.keep("One more", one.clone()).is_err() && l.keep("Mine", one.clone()).is_ok());
        l.remove(999);
        l.remove(0);
        assert_eq!(l.list.len(), MAX_KEPT - 1);
        assert!(l.keep("One more", one).is_ok());
    }

    #[test]
    fn on_disk() {
        let dir = std::env::temp_dir().join(format!("loma-configs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (path, copy) = (dir.join("configs.json"), |n: u32| dir.join(format!("configs.broken-{n}.json")));
        let mut l = Configs::load_from(&path);
        assert!(l.list.is_empty() && l.before.is_none());
        l.keep("Mine", capture(&busy())).unwrap();
        l.before = Some(capture(&plain()));
        l.save_to(&path).unwrap();
        let back = Configs::load_from(&path);
        assert_eq!((&back.list, &back.before), (&l.list, &l.before));
        back.save_to(&path).unwrap();
        assert!(!copy(1).exists());
        // Broken as a whole, then in part.
        for (n, text) in [(1, "{\"list\": [{\"na"), (2, r#"{"list":[{"name":"A","config":{"fps":30}},{"name":"B","config":7}]}"#)] {
            fs::write(&path, text).unwrap();
            let l = Configs::load_from(&path);
            assert_eq!(l.list.len(), n - 1);
            assert_eq!(fs::read_to_string(&path).unwrap(), text, "loading leaves it alone");
            l.save_to(&path).unwrap();
            l.save_to(&path).unwrap();
            assert_eq!(fs::read_to_string(copy(n as u32)).unwrap(), text);
        }
        assert!(!copy(3).exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn color_names() {
        for (c, n) in crate::theme::ACCENTS.iter().zip(["gray", "white", "red", "orange", "green", "blue", "purple", "pink"]) {
            assert_eq!(color_name(*c), n, "{c:x}");
        }
    }
}
