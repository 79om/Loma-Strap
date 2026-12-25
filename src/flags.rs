//! FastFlags for the clients we start: Roblox's local settings file, limited to what Roblox still accepts.
//! Other launchers keep their flags in the same file, so ours are only in it while a client is starting.
use crate::util::data_dir;
use serde_json::{json, Map, Value};
use std::{collections::BTreeMap, fs, path::{Path, PathBuf}, sync::Mutex};

pub type Flags = BTreeMap<String, String>;

/// Roblox's allowlist (devforum.roblox.com/t/3966569). The client ignores every other flag.
pub const ALLOWED: [&str; 18] = [
    "DFFlagDebugPauseVoxelizer", "DFFlagDisableDPIScale", "DFFlagTextureQualityOverrideEnabled", "DFIntCSGLevelOfDetailSwitchingDistance",
    "DFIntCSGLevelOfDetailSwitchingDistanceL12", "DFIntCSGLevelOfDetailSwitchingDistanceL23", "DFIntCSGLevelOfDetailSwitchingDistanceL34",
    "DFIntDebugFRMQualityLevelOverride", "DFIntTextureQualityOverride", "FFlagDebugGraphicsPreferD3D11", "FFlagDebugGraphicsPreferOpenGL",
    "FFlagDebugGraphicsPreferVulkan", "FFlagDebugSkyGray", "FFlagHandleAltEnterFullscreenManually", "FIntDebugForceMSAASamples",
    "FIntFRMMaxGrassDistance", "FIntFRMMinGrassDistance", "FIntGrassMovementReducedMotionFactor",
];

/// A choice and the flags that make it. The first of every setting is "leave it to Roblox".
type Choice = (&'static str, &'static [(&'static str, &'static str)]);
pub struct Setting {
    pub name: &'static str,
    pub about: &'static str,
    pub choices: &'static [Choice],
}

macro_rules! mesh {
    ($d:literal) => {
        &[("DFIntCSGLevelOfDetailSwitchingDistance", $d), ("DFIntCSGLevelOfDetailSwitchingDistanceL12", $d), ("DFIntCSGLevelOfDetailSwitchingDistanceL23", $d), ("DFIntCSGLevelOfDetailSwitchingDistanceL34", $d)]
    };
}
macro_rules! texture {
    ($n:literal) => {
        &[("DFFlagTextureQualityOverrideEnabled", "True"), ("DFIntTextureQualityOverride", $n)]
    };
}
macro_rules! quality {
    ($n:literal) => {
        ($n, &[("DFIntDebugFRMQualityLevelOverride", $n)])
    };
}

pub const SETTINGS: [Setting; 10] = [
    Setting { name: "Graphics API", about: "What Roblox draws with. If clients crash or look wrong, go back to Default.", choices: &[
        ("Default", &[]), ("Direct3D 11", &[("FFlagDebugGraphicsPreferD3D11", "True")]), ("Vulkan", &[("FFlagDebugGraphicsPreferVulkan", "True")]), ("OpenGL", &[("FFlagDebugGraphicsPreferOpenGL", "True")]),
    ] },
    Setting { name: "Graphics quality", about: "Overrides the slider in Roblox's own menu. 1 is the lightest, 21 the best.", choices: &[
        ("Default", &[]), quality!("1"), quality!("3"), quality!("5"), quality!("8"), quality!("12"), quality!("16"), quality!("21"),
    ] },
    Setting { name: "Textures", about: "Lower ones use less video memory.", choices: &[
        ("Default", &[]), ("Lowest", texture!("0")), ("Low", texture!("1")), ("Medium", texture!("2")), ("High", texture!("3")),
    ] },
    Setting { name: "Anti-aliasing", about: "Smooths jagged edges, at a cost.", choices: &[
        ("Default", &[]), ("Off", &[("FIntDebugForceMSAASamples", "1")]), ("2x", &[("FIntDebugForceMSAASamples", "2")]), ("4x", &[("FIntDebugForceMSAASamples", "4")]),
    ] },
    Setting { name: "Mesh detail", about: "How far away builds keep their full shape.", choices: &[
        ("Default", &[]), ("Lowest", mesh!("0")), ("Low", mesh!("250")), ("High", mesh!("1000")), ("Highest", mesh!("2000")),
    ] },
    Setting { name: "No grass", about: "Hides the grass that grows on terrain.", choices: &[("", &[]), ("", &[("FIntFRMMaxGrassDistance", "0"), ("FIntFRMMinGrassDistance", "0")])] },
    Setting { name: "Simple lighting", about: "Stops updating light in the world, which saves work but looks flat.", choices: &[("", &[]), ("", &[("DFFlagDebugPauseVoxelizer", "True")])] },
    Setting { name: "Gray sky", about: "A plain sky instead of the game's.", choices: &[("", &[]), ("", &[("FFlagDebugSkyGray", "True")])] },
    Setting { name: "Ignore Windows scaling", about: "Draws at your screen's real resolution even if Windows enlarges apps.", choices: &[("", &[]), ("", &[("DFFlagDisableDPIScale", "True")])] },
    Setting { name: "Exclusive fullscreen", about: "Alt+Enter switches to true fullscreen instead of a borderless window.", choices: &[("", &[]), ("", &[("FFlagHandleAltEnterFullscreenManually", "False")])] },
];

/// Setting and choice for each part of the "Low graphics" preset.
const LOW: [(usize, usize); 6] = [(1, 1), (2, 1), (3, 1), (4, 1), (5, 1), (6, 1)];

#[derive(Default)]
pub struct FastFlags {
    /// Off: clients use whatever is in Roblox's folder already.
    pub on: bool,
    /// The user has had `on` before, so there's nothing to take over from another launcher.
    started: bool,
    pub set: Flags,
    /// JSON the user typed that doesn't read as such, and what's wrong with it. Kept until it's fixed.
    pub draft: Option<(String, String)>,
}

impl FastFlags {
    fn file() -> PathBuf {
        data_dir().join("flags.json")
    }

    pub fn load() -> Self {
        let v: Value = fs::read(Self::file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { on: v["on"] == true, started: v["started"] == true, set: sift(&v["flags"]).0, draft: None }
    }

    pub fn save(&self) -> Result<(), String> {
        let v = json!({ "on": self.on, "started": self.started, "flags": self.set });
        fs::create_dir_all(data_dir()).and_then(|_| fs::write(Self::file(), format!("{v:#}"))).map_err(|e| format!("Couldn't save the FastFlags: {e}"))
    }

    /// Switches them on or off. The first time, starts from the flags in `folder`; returns how many came along and how many of them Roblox ignores.
    pub fn flip(&mut self, folder: Option<&Path>) -> Option<(usize, usize)> {
        self.on = !self.on;
        if !self.on || std::mem::replace(&mut self.started, true) || !self.set.is_empty() {
            return None;
        }
        self.set = sift(&serde_json::from_slice(&fs::read(place(folder?)).ok()?).ok()?).0;
        Some((self.set.len(), self.ignored().count()))
    }

    /// Which choice of a setting the flags amount to; `None` for a mix no choice stands for.
    pub fn choice(&self, setting: usize) -> Option<usize> {
        let s = &SETTINGS[setting];
        let mine = |c: &Choice| c.1.iter().all(|(k, v)| self.set.get(*k).is_some_and(|x| x == v));
        let none = !s.choices.iter().flat_map(|c| c.1).any(|(k, _)| self.set.contains_key(*k));
        if none { Some(0) } else { (1..s.choices.len()).find(|i| mine(&s.choices[*i])) }
    }

    pub fn choose(&mut self, setting: usize, choice: usize) {
        let s = &SETTINGS[setting];
        for (k, _) in s.choices.iter().flat_map(|c| c.1) {
            self.set.remove(*k);
        }
        self.set.extend(s.choices[choice].1.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    }

    /// One further or back, stopping at the ends.
    pub fn step(&mut self, setting: usize, by: i32) {
        let last = SETTINGS[setting].choices.len() as i32 - 1;
        self.choose(setting, self.choice(setting).map_or(0, |c| (c as i32 + by).clamp(0, last)) as usize);
    }

    pub fn low(&mut self) {
        LOW.iter().for_each(|(s, c)| self.choose(*s, *c));
    }

    pub fn json(&self) -> String {
        format!("{:#}", json!(self.set))
    }

    /// Flags Roblox won't read. They're kept, in case it does one day.
    pub fn ignored(&self) -> impl Iterator<Item = &str> {
        self.set.keys().map(String::as_str).filter(|k| !ALLOWED.contains(k))
    }

    /// Replaces everything with flags in Roblox's own format. Returns how many entries weren't flags at all.
    pub fn paste(&mut self, text: &str) -> Result<usize, String> {
        let (set, skipped) = if text.trim().is_empty() { Default::default() } else { sift(&read(text)?) };
        if set.is_empty() && skipped > 0 {
            return Err("None of those are FastFlags. They look like \"FFlagDebugSkyGray\": \"True\".".into());
        }
        (self.set, self.draft) = (set, None);
        Ok(skipped)
    }

    /// Replaces everything, as a shared config does.
    pub fn put(&mut self, on: bool, set: Flags) {
        (self.on, self.set, self.draft) = (on, set, None);
        self.started |= on;
    }

    /// Takes what was typed into the JSON box. A mistake keeps the text and the flags as they were.
    pub fn typed(&mut self, text: &str) -> Option<usize> {
        match self.paste(text) {
            Ok(n) => Some(n),
            Err(e) => {
                self.draft = Some((text.to_string(), e));
                None
            }
        }
    }

    /// What the JSON box shows.
    pub fn text(&self) -> String {
        self.draft.as_ref().map_or_else(|| self.json(), |d| d.0.clone())
    }
}

/// Reads JSON the way people write it: a comma after the last flag is fine, and so are missing outer braces and a bare True.
fn read(text: &str) -> Result<Value, String> {
    let text = text.trim().trim_start_matches('\u{feff}');
    let braces = !text.starts_with(['{', '[']);
    let mut s = if braces { format!("{{{text}}}") } else { text.to_string() };
    let (mut quoted, mut escaped, mut comma) = (false, false, None);
    let (mut extra, mut bare) = (Vec::new(), Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => (quoted, comma) = (!quoted, None),
            _ if quoted => {}
            ',' => comma = Some(i),
            '}' => extra.extend(comma.take()),
            c if !c.is_whitespace() => {
                comma = None;
                if s[i..].starts_with("True") || s[i..].starts_with("False") {
                    bare.push(i);
                }
            }
            _ => {}
        }
    }
    extra.iter().for_each(|i| s.replace_range(*i..*i + 1, " "));
    bare.iter().for_each(|i| s[*i..*i + 1].make_ascii_lowercase());
    let v: Value = serde_json::from_str(&s).map_err(|e| {
        let why = e.to_string();
        if why.starts_with("control character") {
            return format!("Line {}: a closing quote is missing.", e.line().max(2) - 1); // It ran on into the next one.
        }
        let why = match why.split(" at line").next().unwrap_or(&why) {
            "expected value" => "there's no value here, or its quotes are missing",
            "expected `,` or `}`" => "a comma is missing at the end of the line before",
            "key must be a string" => "the flag's name needs quotes",
            w if w.starts_with("EOF") => "it ends too early, a quote or } is missing",
            w => w,
        };
        format!("Line {}: {why}.", e.line())
    })?;
    if v.is_object() { Ok(v) } else { Err("FastFlags go between { and }.".into()) }
}

/// The FastFlags in there, tidied up, and how many other entries there were.
pub fn sift(v: &Value) -> (Flags, usize) {
    let all = v.as_object().cloned().unwrap_or_else(Map::new);
    let good: Flags = all.iter().filter_map(|(k, v)| Some((k.trim().to_string(), value(k.trim(), v)?))).collect();
    let skipped = all.len() - good.len();
    (good, skipped)
}

/// The value as Roblox writes it; `None` if this isn't a FastFlag or can't be its value.
fn value(name: &str, v: &Value) -> Option<String> {
    let rest = ["DF", "SF", "F"].iter().find_map(|p| name.strip_prefix(p))?;
    if name.len() > 150 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    let t = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Bool(_) | Value::Number(_) => v.to_string(),
        _ => return None,
    };
    if rest.starts_with("Flag") {
        return ["True", "False"].iter().find(|x| x.eq_ignore_ascii_case(&t)).map(|x| x.to_string());
    }
    if rest.starts_with("Int") {
        return t.parse::<i64>().ok().map(|n| n.to_string());
    }
    ["String", "Log"].iter().any(|k| rest.starts_with(k)).then(|| t.chars().filter(|c| !c.is_control()).take(1000).collect())
}

// ---- Putting them in place for a starting client

struct Held {
    file: PathBuf,
    /// What was there before; `None` if there was no file.
    was: Option<Vec<u8>>,
    ours: Vec<u8>,
}
static HELD: Mutex<Option<Held>> = Mutex::new(None);

fn place(folder: &Path) -> PathBuf {
    folder.join("ClientSettings").join("ClientAppSettings.json")
}

/// Notes on disk while the file is ours, in case we are ended before putting it back.
fn note() -> PathBuf {
    data_dir().join("roblox-flags.restore")
}

/// Puts the flags in Roblox's folder for the client about to start. Call `restore` once it's up.
pub fn hold(folder: &Path, json: &str) -> Result<(), String> {
    let (file, ours) = (place(folder), json.as_bytes().to_vec());
    let mut held = HELD.lock().unwrap();
    if held.as_ref().is_some_and(|h| h.file == file && h.ours == ours) {
        return Ok(()); // Still in place from the client before.
    }
    ready(&mut held)?;
    let was = match fs::read(&file) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        // Taking this for "no file" would delete it afterwards.
        Err(e) => return Err(format!("Couldn't read Roblox's FastFlags, so yours weren't used: {e}")),
    };
    if was.as_ref() == Some(&ours) {
        return Ok(());
    }
    if fs::metadata(&file).is_ok_and(|m| m.permissions().readonly()) {
        return Err("Roblox's FastFlags file is locked (read-only), so yours weren't used.".into());
    }
    let fail = |e: std::io::Error| format!("Couldn't set the FastFlags: {e}");
    let head = format!("{}\n", json!({ "file": file.to_string_lossy(), "was": was.is_some(), "ours": json }));
    fs::create_dir_all(data_dir()).and_then(|_| fs::write(note(), [head.as_bytes(), was.as_deref().unwrap_or(&[])].concat())).map_err(fail)?;
    *held = Some(Held { file: file.clone(), was, ours: ours.clone() });
    fs::create_dir_all(file.parent().unwrap()).and_then(|_| fs::write(&file, ours)).map_err(|e| {
        put_back(&mut held);
        fail(e)
    })
}

pub fn restore() {
    put_back(&mut HELD.lock().unwrap());
}

/// Nothing of ours may still be in the file: it would be taken for the user's own.
fn ready(held: &mut Option<Held>) -> Result<(), String> {
    put_back(held);
    if held.is_none() && note().exists() {
        *held = noted();
        put_back(held);
    }
    if held.is_some() { Err("Roblox's FastFlags file is busy, so yours weren't used this time.".into()) } else { Ok(()) }
}

fn put_back(held: &mut Option<Held>) {
    if held.is_some() && write_back(held) {
        let _ = fs::remove_file(note());
    }
}

/// True once the file is the user's again.
fn write_back(held: &mut Option<Held>) -> bool {
    let Some(h) = held else { return true };
    // Changed by someone else meanwhile: theirs is the newer wish. Cut short by a crash of ours: still ours.
    let now = fs::read(&h.file).unwrap_or_default();
    let done = if !h.ours.starts_with(&now) {
        true
    } else {
        match &h.was {
            Some(w) => fs::write(&h.file, w).is_ok(),
            None => fs::remove_file(&h.file).is_ok() || !h.file.exists(),
        }
    };
    // Otherwise it stays held, to be tried again.
    if done {
        *held = None;
    }
    done
}

/// Finishes what an earlier run couldn't.
pub fn recover() {
    let mut held = HELD.lock().unwrap();
    *held = noted();
    put_back(&mut held);
}

fn noted() -> Option<Held> {
    read_note(&fs::read(note()).ok()?)
}

/// One line of JSON, then the original file byte for byte.
fn read_note(b: &[u8]) -> Option<Held> {
    let (head, was) = b.split_at(b.iter().position(|c| *c == b'\n')? + 1);
    let v: Value = serde_json::from_slice(head).ok()?;
    let file = PathBuf::from(v["file"].as_str()?);
    let ours = v["ours"].as_str()?.as_bytes().to_vec();
    file.ends_with("ClientSettings\\ClientAppSettings.json").then(|| Held { file, was: (v["was"] == true).then(|| was.to_vec()), ours })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_allowed_flags() {
        for (k, v) in SETTINGS.iter().flat_map(|s| s.choices).flat_map(|c| c.1) {
            assert!(ALLOWED.contains(k), "{k}");
            assert_eq!(value(k, &json!(v)).as_deref(), Some(*v));
        }
        let mut f = FastFlags::default();
        let show = |f: &FastFlags| f.set.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ");
        assert_eq!(f.paste(r#"{"FFlagDebugSkyGray": true, "FIntFRMMaxGrassDistance": 0, "DFIntSomethingElse": "1", "DFIntTextureQualityOverride": "x", "hello": 1}"#), Ok(2));
        assert_eq!(show(&f), "DFIntSomethingElse=1 FFlagDebugSkyGray=True FIntFRMMaxGrassDistance=0");
        assert_eq!(f.ignored().collect::<Vec<_>>(), ["DFIntSomethingElse"]);
    }

    #[test]
    fn typing_json() {
        let mut f = FastFlags::default();
        // The slips people make: last comma, no braces, a comma and brace inside a value.
        assert_eq!(f.typed("{\n  \"FFlagDebugSkyGray\": \"true\",\n}"), Some(0));
        assert_eq!(f.typed("{\"FFlagDebugSkyGray\": False, \"FStringX\": \"True é\", \"FFlagB\": True}"), Some(0));
        assert_eq!((f.set["FFlagDebugSkyGray"].as_str(), f.set["FStringX"].as_str(), f.set["FFlagB"].as_str()), ("False", "True é", "True"));
        assert_eq!(f.choice(7), None);
        assert_eq!(f.typed("\"FFlagDebugSkyGray\": \"False\",\n\"FStringX\": \"a,}\\\",}\","), Some(0));
        assert_eq!((f.set["FFlagDebugSkyGray"].as_str(), f.set["FStringX"].as_str()), ("False", "a,}\",}"));
        let before = f.set.clone();
        for (bad, line) in [("{\n\"FFlagA\": Yes\n}", "Line 2: there's no value"), ("{\n\"FFlagA\": \"True\"", "Line 2: it ends"), ("{FFlagA: 1}", "Line 1: the flag's name"), ("{\n\"FFlagA\": \"True\n}", "Line 2: a closing quote"), ("{\"FFlagA\": \"True\"\n\"FFlagB\": \"True\"}", "Line 2: a comma"), ("[1]", "FastFlags go"), ("{\"hello\": 1}", "None of those")] {
            assert_eq!(f.typed(bad), None);
            let (text, why) = f.draft.clone().unwrap();
            assert!(text == bad && why.starts_with(line) && f.text() == bad, "{why}");
        }
        assert_eq!(f.set, before);
        assert_eq!(f.typed(&f.json()), Some(0));
        assert!(f.draft.is_none() && f.set == before);
        assert_eq!(f.typed("  "), Some(0));
        assert!(f.set.is_empty());
    }

    #[test]
    fn notes_keep_every_byte() {
        let file = "C:\\x\\ClientSettings\\ClientAppSettings.json";
        let was = b"\xff\xfe{\n\x00}\r\n";
        let head = |has: bool| format!("{}\n", json!({ "file": file, "was": has, "ours": "{}" }));
        let h = read_note(&[head(true).as_bytes(), was].concat()).unwrap();
        assert_eq!((h.was.as_deref(), h.ours.as_slice()), (Some(&was[..]), &b"{}"[..]));
        assert_eq!(read_note(head(false).as_bytes()).unwrap().was, None);
        assert!(read_note(b"").is_none() && read_note(b"{}\n").is_none() && read_note(b"{\"file\":\"C:\\\\x\",\"ours\":\"\"}\n").is_none());
    }

    #[test]
    fn a_failed_restore_is_kept() {
        let dir = std::env::temp_dir().join(format!("loma-flags-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("f.json");
        fs::write(&file, "ours").unwrap();
        let lock = |on: bool| {
            let mut p = fs::metadata(&file).unwrap().permissions();
            p.set_readonly(on);
            fs::set_permissions(&file, p).unwrap();
        };
        let mut h = Some(Held { file: file.clone(), was: Some(b"theirs".to_vec()), ours: b"ours".to_vec() });
        lock(true);
        write_back(&mut h);
        assert!(h.is_some());
        lock(false);
        write_back(&mut h);
        assert!(h.is_none() && fs::read(&file).unwrap() == b"theirs");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn choices() {
        let mut f = FastFlags::default();
        for (i, s) in SETTINGS.iter().enumerate() {
            for c in (0..s.choices.len()).rev() {
                f.choose(i, c);
                assert_eq!(f.choice(i), Some(c), "{} {c}", s.name);
            }
        }
        assert!(f.set.is_empty());
        f.set.insert("DFIntDebugFRMQualityLevelOverride".into(), "7".into());
        assert_eq!(f.choice(1), None);
        f.step(1, 1);
        assert_eq!((f.choice(1), f.set.len()), (Some(0), 0));
        f.step(1, -1);
        assert_eq!(f.choice(1), Some(0));
        f.low();
        assert!(LOW.iter().all(|(s, c)| f.choice(*s) == Some(*c)));
    }
}
