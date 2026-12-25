//! Automatic updates. What passes the checks here gets run on people's PCs, so nothing counts until the publisher's
//! signature does: the signed note names one version, size and SHA-256, and the exe must match all of them.
#[cfg(any(feature = "dev", test))]
use crate::util::b64;
use crate::{net, sign, util::{data_dir, unb64}};
use serde_json::{json, Value};
use std::{
    fs, io::{self, Write}, os::windows::process::CommandExt, path::{Path, PathBuf}, process::Command, sync::{Mutex, MutexGuard},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// A dev build stays "dev" whatever else is on: it must never pass for the one everybody gets.
const KIND: &str = if cfg!(feature = "dev") { "dev" } else if cfg!(feature = "mock") { "mock" } else { "normal" };
/// The kind of exe we accept. Only UI tests take anything but the normal one.
const WANTED: &str = if cfg!(feature = "mock") { "mock" } else { "normal" };
const HOST: &str = "github.com";
const MOST_NOTE: usize = 64 * 1024;
const MOST_EXE: usize = 64 * 1024 * 1024;
/// Starts a new version gets to prove itself.
const TRIES: u64 = 2;

// The stamp: marker, version, kind, repo, public key. Fixed places, unused bytes are zero.
const MARK: usize = 32;
const V_AT: usize = MARK;
const K_AT: usize = V_AT + 24;
const R_AT: usize = K_AT + 8;
const P_AT: usize = R_AT + 144;
const SIZE: usize = P_AT + 64;

const fn put(mut b: [u8; SIZE], at: usize, end: usize, s: &[u8]) -> [u8; SIZE] {
    assert!(s.len() <= end - at);
    let mut i = 0;
    while i < s.len() {
        b[at + i] = s[i];
        i += 1;
    }
    b
}

/// Who this exe is and where its updates come from; publishing fills in the last two.
#[used]
static STAMP: [u8; SIZE] = {
    let b = put([0; SIZE], 0, MARK, b"<<LomaStrap update stamp v1>>");
    put(put(b, V_AT, K_AT, VERSION.as_bytes()), K_AT, R_AT, KIND.as_bytes())
};

/// Our own stamp as it is in the file. Volatile, or the compiler would go by what it was while building.
fn own() -> [u8; SIZE] {
    unsafe { std::ptr::read_volatile(&STAMP) }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Channel {
    pub repo: String,
    pub public: [u8; 64],
}

#[derive(Clone, PartialEq, Debug)]
pub struct Manifest {
    pub version: String,
    pub size: usize,
    pub sha256: [u8; 32],
    pub notes: String,
}

/// Where our updates come from; nothing for a copy that was never published and for the dev build.
pub fn channel() -> Option<Channel> {
    if cfg!(feature = "dev") {
        return None;
    }
    #[cfg(feature = "mock")]
    if let Ok(v) = std::env::var("LOMA_REPO_KEY") {
        let (repo, key) = v.split_once('|')?;
        return Some(Channel { repo: Some(repo).filter(|r| valid_repo(r))?.into(), public: unb64(key)?.try_into().ok()? });
    }
    parse(&own()).ok()?.2
}

pub fn valid_repo(s: &str) -> bool {
    let Some((owner, name)) = s.split_once('/') else { return false };
    let plain = |s: &str, more: &str| s.bytes().all(|b| b.is_ascii_alphanumeric() || more.as_bytes().contains(&b));
    (1..=39).contains(&owner.len()) && plain(owner, "-") && !owner.starts_with('-') && !owner.ends_with('-')
        && (1..=100).contains(&name.len()) && plain(name, "-_.") && name != "." && name != ".." && !name.to_ascii_lowercase().ends_with(".git")
}

/// `x.y.z`, plain numbers only.
fn version(s: &str) -> Option<[u32; 3]> {
    let mut out = [0; 3];
    let mut parts = s.split('.');
    for n in &mut out {
        let p = parts.next()?;
        if p.is_empty() || p.len() > 6 || !p.bytes().all(|b| b.is_ascii_digit()) || p.len() > 1 && p.starts_with('0') {
            return None;
        }
        *n = p.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

pub fn newer(a: &str, than: &str) -> bool {
    matches!((version(a), version(than)), (Some(a), Some(b)) if a > b)
}

fn parse(b: &[u8]) -> Result<(String, String, Option<Channel>), String> {
    let bad = || "This LomaStrap file is damaged.".to_string();
    let text = |from: usize, to: usize| {
        let s = b.get(from..to)?;
        let n = s.iter().position(|c| *c == 0).unwrap_or(s.len());
        (s[..n].is_ascii() && s[n..].iter().all(|c| *c == 0)).then(|| String::from_utf8_lossy(&s[..n]).into_owned())
    };
    let v = text(V_AT, K_AT).filter(|v| version(v).is_some()).ok_or_else(bad)?;
    let kind = text(K_AT, R_AT).filter(|k| ["normal", "dev", "mock"].contains(&k.as_str())).ok_or_else(bad)?;
    let repo = text(R_AT, P_AT).ok_or_else(bad)?;
    let public: [u8; 64] = b.get(P_AT..SIZE).and_then(|p| p.try_into().ok()).ok_or_else(bad)?;
    let c = match (repo.is_empty(), public == [0; 64]) {
        (true, true) => None,
        (false, false) if valid_repo(&repo) => Some(Channel { repo, public }),
        _ => return Err(bad()),
    };
    Ok((v, kind, c))
}

/// Where the one stamp is. The marker to look for comes from our own stamp, so the code never holds a second one.
fn find(exe: &[u8]) -> Result<usize, String> {
    let own = own();
    let mark = &own[..MARK];
    let mut at = exe.windows(MARK).enumerate().filter(|(_, w)| w[0] == mark[0] && *w == mark).map(|(i, _)| i);
    match (at.next(), at.next()) {
        (Some(i), None) if i + SIZE <= exe.len() && exe.starts_with(b"MZ") => Ok(i),
        _ => Err("This isn't a LomaStrap file, or it's damaged.".into()),
    }
}

/// Version, kind and channel of a LomaStrap exe.
pub fn read_stamp(exe: &[u8]) -> Result<(String, String, Option<Channel>), String> {
    let i = find(exe)?;
    parse(&exe[i..i + SIZE])
}

/// Tells an exe where its updates will come from.
#[cfg(any(feature = "dev", test))]
pub fn stamp(exe: &mut [u8], c: &Channel) -> Result<(), String> {
    if !valid_repo(&c.repo) || c.public == [0; 64] {
        return Err("The GitHub repository or the signing key isn't set up right.".into());
    }
    let i = find(exe)?;
    parse(&exe[i..i + SIZE])?;
    let b = &mut exe[i..i + SIZE];
    b[R_AT..P_AT].fill(0);
    b[R_AT..R_AT + c.repo.len()].copy_from_slice(c.repo.as_bytes());
    b[P_AT..].copy_from_slice(&c.public);
    Ok(())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(any(feature = "dev", test))]
pub fn make_manifest(version: &str, exe: &[u8], notes: &str, private: &[u8]) -> Result<String, String> {
    let payload = json!({ "app": "LomaStrap", "v": 1, "version": version, "size": exe.len(), "sha256": hex(&sign::sha256(exe)), "notes": notes }).to_string();
    let text = json!({ "sig": b64(&sign::sign(private, payload.as_bytes())?), "payload": payload }).to_string();
    if text.len() > MOST_NOTE {
        return Err("The release notes are too long.".into());
    }
    // Better to hear it now than from everybody's copy.
    read_manifest(&text, &sign::public_of(private)?)?;
    Ok(text)
}

/// Reads the signed note. Nothing inside it is looked at before its signature is right.
pub fn read_manifest(text: &str, public: &[u8; 64]) -> Result<Manifest, String> {
    let bad = || "The update information is damaged, so it was ignored.".to_string();
    if text.len() > MOST_NOTE {
        return Err(bad());
    }
    let outer: Value = serde_json::from_str(text).map_err(|_| bad())?;
    let payload = outer["payload"].as_str().ok_or_else(bad)?;
    let sig = outer["sig"].as_str().and_then(unb64).ok_or_else(bad)?;
    if !sign::verify(public, payload.as_bytes(), &sig) {
        return Err("The update isn't signed by LomaStrap's publisher, so it was ignored.".into());
    }
    let p: Value = serde_json::from_str(payload).map_err(|_| bad())?;
    if p["app"] != "LomaStrap" || p["v"] != 1 {
        return Err("This update is for a different kind of LomaStrap. Download the newest version yourself.".into());
    }
    Ok(Manifest {
        version: p["version"].as_str().filter(|v| version(v).is_some()).ok_or_else(bad)?.into(),
        size: p["size"].as_u64().filter(|n| (1..=MOST_EXE as u64).contains(n)).ok_or_else(bad)? as usize,
        sha256: p["sha256"].as_str().and_then(unhex).ok_or_else(bad)?,
        notes: p["notes"].as_str().unwrap_or("").chars().filter(|c| *c == '\n' || !c.is_control()).collect(),
    })
}

/// Everything an exe has to be before it may replace us.
fn genuine(exe: &[u8], m: &Manifest, c: &Channel) -> Result<(), String> {
    if exe.len() != m.size || sign::sha256(exe) != m.sha256 {
        return Err("The downloaded update is damaged, so it wasn't installed. Try again later.".into());
    }
    let (v, kind, from) = read_stamp(exe)?;
    if v != m.version || kind != WANTED || from.as_ref() != Some(c) {
        return Err("The downloaded update isn't the right file, so it wasn't installed.".into());
    }
    Ok(())
}

/// One release file; `None` if it isn't there. `path` is the part after the repo.
fn download(repo: &str, path: &str, hint: usize, most: usize, on_bytes: impl FnMut(usize)) -> Result<Option<Vec<u8>>, String> {
    #[cfg(feature = "mock")]
    if let Some(d) = std::env::var_os("LOMA_UPDATE_DIR") {
        let mut on_bytes = on_bytes;
        let b = fs::read(Path::new(&d).join(path.rsplit('/').next().unwrap_or(""))).ok().filter(|b| b.len() <= most);
        on_bytes(b.as_ref().map_or(0, Vec::len));
        let _ = hint;
        return Ok(b);
    }
    match net::get_up_to(HOST, &format!("/{repo}/releases/{path}"), hint, most, on_bytes) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.ends_with("HTTP 404") => Ok(None),
        Err(e) if e.contains("HTTP") => Err(format!("GitHub has a problem right now ({e}). Try again later.")),
        Err(e) if e.contains("network error") => Err("Couldn't reach GitHub. Check your internet connection and try again.".into()),
        Err(e) => Err(e),
    }
}

/// Is there a version worth having? A repo without releases just has no update.
pub fn check(c: &Channel) -> Result<Option<Manifest>, String> {
    if !valid_repo(&c.repo) {
        return Err("This copy doesn't know where its updates come from.".into());
    }
    let Some(b) = download(&c.repo, "latest/download/update.json", 4096, MOST_NOTE, |_| {})? else { return Ok(None) };
    let m = read_manifest(&String::from_utf8_lossy(&b), &c.public)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(Some(m).filter(|m| State::load(&state_file()).wants(m, &exe, VERSION)))
}

/// Downloads and checks it. `progress` gets the bytes so far, out of `m.size`.
pub fn fetch(c: &Channel, m: &Manifest, mut progress: impl FnMut(usize)) -> Result<PathBuf, String> {
    // The version goes into a URL and a file name.
    if !valid_repo(&c.repo) || !newer(&m.version, VERSION) || m.size > MOST_EXE {
        return Err("There's no newer version to download.".into());
    }
    let mut done = 0;
    let exe = download(&c.repo, &format!("download/v{}/LomaStrap-Setup.exe", m.version), m.size, m.size, |n| {
        done += n;
        progress(done);
    })?
    .ok_or("That version isn't on the download page any more. Try again later.")?;
    genuine(&exe, m, c)?;
    store(&data_dir().join("updates"), &m.version, &exe).map_err(|e| format!("Couldn't save the update: {e}"))
}

/// Puts a download under a name nothing had before, and clears out earlier ones.
fn store(dir: &Path, version: &str, exe: &[u8]) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    for e in fs::read_dir(dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("LomaStrap-") && name.ends_with(".exe") {
            let _ = fs::remove_file(e.path());
        }
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let path = dir.join(format!("LomaStrap-{version}-{}-{now:x}.exe", std::process::id()));
    write_new(&path, exe).inspect_err(|_| drop(fs::remove_file(&path)))?;
    Ok(path)
}

/// Writes a file that mustn't exist yet, all the way to the disk.
fn write_new(path: &Path, b: &[u8]) -> io::Result<()> {
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(b)?;
    f.sync_all()
}

/// `LomaStrap.exe` -> `LomaStrap.old.exe`, beside it.
fn beside(exe: &Path, what: &str) -> PathBuf {
    exe.with_file_name(format!("{}.{what}.exe", exe.file_stem().unwrap_or_default().to_string_lossy()))
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Virus scanners like to hold a fresh exe for a moment.
fn patient(mut f: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..9 {
        if f().is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    f()
}

/// Puts `new` in place of `exe`, which may be running, and keeps the previous one as `aside`. All in one folder.
///
/// Giving the current exe a second name first lets Windows replace it in one step: there's an exe at its path at every moment.
/// Drives without second names (FAT, exFAT) need two renames. A crash or power cut in the instant between them leaves only `aside`,
/// which then has to be renamed back by hand.
fn swap(exe: &Path, new: &Path, aside: &Path) -> Result<(), String> {
    swap_with(exe, new, aside, |a, b| fs::hard_link(a, b))
}

fn swap_with(exe: &Path, new: &Path, aside: &Path, link: impl Fn(&Path, &Path) -> io::Result<()>) -> Result<(), String> {
    let fail = |e: io::Error| match e.raw_os_error() {
        Some(5 | 32) => "Windows wouldn't let LomaStrap replace its own file. Close other LomaStrap windows and try again.".to_string(),
        _ => format!("Couldn't replace LomaStrap: {e}"),
    };
    patient(|| remove(aside)).map_err(fail)?;
    if link(exe, aside).is_ok() {
        if patient(|| fs::rename(new, exe)).is_ok() {
            return Ok(());
        }
        patient(|| remove(aside)).map_err(fail)?;
    }
    patient(|| fs::rename(exe, aside)).map_err(fail)?;
    patient(|| fs::rename(new, exe)).map_err(|e| {
        // Back as it was; a copy will do if the name can't be changed.
        if patient(|| fs::rename(aside, exe)).is_ok() || fs::copy(aside, exe).is_ok() {
            fail(e)
        } else {
            format!("Couldn't replace LomaStrap: {e}. The version you had is now called {}.", aside.display())
        }
    })
}

/// A process, by number and start time, as numbers get used again.
type Proc = (u32, u64);

fn born(h: HANDLE) -> u64 {
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut a, mut b, mut c, mut d) = (z, z, z, z);
    unsafe { GetProcessTimes(h, &mut a, &mut b, &mut c, &mut d) };
    (a.dwHighDateTime as u64) << 32 | a.dwLowDateTime as u64
}

fn me() -> Proc {
    unsafe { (GetCurrentProcessId(), born(GetCurrentProcess())) }
}

fn alive(p: Proc) -> bool {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, p.0);
        if h.is_null() {
            return false;
        }
        let on = WaitForSingleObject(h, 0) == WAIT_TIMEOUT && born(h) == p.1;
        CloseHandle(h);
        on
    }
}

/// A fresh version at `exe` that still has to show it works.
#[derive(Clone, PartialEq, Debug)]
struct Trial {
    /// In lower case: each copy of LomaStrap has its own trial.
    exe: String,
    version: String,
    /// SHA-256 of the version to go back to.
    old: [u8; 32],
    starts: u64,
    /// The last start.
    by: Proc,
}

/// Kept on disk. Anything unreadable in it counts as not there: the worst that does is skip a rollback.
#[derive(Default, Clone, PartialEq, Debug)]
struct State {
    trials: Vec<Trial>,
    /// Versions that didn't work here.
    bad: Vec<String>,
}

fn state_file() -> PathBuf {
    data_dir().join("updates.json")
}

fn key(exe: &Path) -> String {
    exe.to_string_lossy().to_lowercase()
}

impl State {
    fn load(file: &Path) -> State {
        let v: Value = fs::read(file).ok().filter(|b| b.len() <= MOST_NOTE).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
        let trial = |t: &Value| {
            Some(Trial {
                exe: t["exe"].as_str()?.into(),
                version: t["version"].as_str().filter(|v| version(v).is_some())?.into(),
                old: unhex(t["old"].as_str()?)?,
                starts: t["starts"].as_u64()?,
                by: (t["pid"].as_u64()?.try_into().ok()?, t["born"].as_u64()?),
            })
        };
        State {
            trials: list("trials").iter().filter_map(trial).collect(),
            bad: list("bad").iter().filter_map(|v| v.as_str().filter(|v| version(v).is_some()).map(Into::into)).collect(),
        }
    }

    fn save(&self, file: &Path) -> io::Result<()> {
        let trials: Vec<Value> = self.trials.iter().map(|t| json!({ "exe": t.exe, "version": t.version, "old": hex(&t.old), "starts": t.starts, "pid": t.by.0, "born": t.by.1 })).collect();
        let text = json!({ "trials": trials, "bad": self.bad }).to_string();
        if let Some(d) = file.parent() {
            fs::create_dir_all(d)?;
        }
        // Through a second file, so a crash can't leave half of one.
        let temp = file.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&temp, text).and_then(|_| fs::rename(&temp, file)).inspect_err(|_| drop(fs::remove_file(&temp)))
    }

    fn trial(&mut self, exe: &Path) -> Option<&mut Trial> {
        let k = key(exe);
        self.trials.iter_mut().find(|t| t.exe == k)
    }

    fn end(&mut self, exe: &Path) {
        let k = key(exe);
        self.trials.retain(|t| t.exe != k);
    }

    fn arm(&mut self, t: Trial) {
        self.trials.retain(|o| o.exe != t.exe);
        self.trials.push(t);
        // Copies that were deleted mid-trial never clean up after themselves.
        let extra = self.trials.len().saturating_sub(20);
        self.trials.drain(..extra);
    }

    fn mark_bad(&mut self, v: &str) {
        self.bad.retain(|b| b != v);
        self.bad.push(v.into());
        let extra = self.bad.len().saturating_sub(20);
        self.bad.drain(..extra);
    }

    /// Newer than what runs and than what already waits for a restart, and not one that failed here.
    fn wants(mut self, m: &Manifest, exe: &Path, current: &str) -> bool {
        newer(&m.version, current) && !self.bad.contains(&m.version) && self.trial(exe).is_none_or(|t| t.version == current || newer(&m.version, &t.version))
    }
}

/// Installing, starting and settling change the same files.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Puts a fetched version in our place. It runs from the next start on.
pub fn install(new: &Path, m: &Manifest) -> Result<(), String> {
    let c = channel().ok_or("This copy of LomaStrap doesn't update itself.")?;
    let exe = std::env::current_exe().map_err(|e| format!("Couldn't find LomaStrap's own file: {e}"))?;
    install_at(&exe, new, m, &c, VERSION, &state_file())
}

fn install_at(exe: &Path, new: &Path, m: &Manifest, c: &Channel, current: &str, file: &Path) -> Result<(), String> {
    let _turn = turn();
    if !newer(&m.version, current) {
        return Err("That isn't newer than the version you have.".into());
    }
    let gone = |e: io::Error| format!("Couldn't read the downloaded update: {e}");
    if fs::metadata(new).map_err(gone)?.len() != m.size as u64 {
        return Err("The downloaded update is damaged, so it wasn't installed. Try again later.".into());
    }
    let bytes = fs::read(new).map_err(gone)?;
    genuine(&bytes, m, c)?;

    let before = State::load(file);
    let mut state = before.clone();
    // An earlier update may still wait for a restart. Then the file to keep is already aside (it's the one running), and what's at our path never ran.
    let waiting = state.trial(exe).filter(|t| t.version != current).cloned();
    if waiting.as_ref().is_some_and(|w| !newer(&m.version, &w.version)) {
        return Err("That version is already installed. Restart LomaStrap to use it.".into());
    }
    let old = match &waiting {
        Some(w) => w.old,
        None => sign::sha256(&fs::read(exe).map_err(|e| format!("Couldn't read LomaStrap's own file: {e}"))?),
    };

    let staged = beside(exe, "new");
    let failed = |e: io::Error| match e.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            format!("LomaStrap can't change files in its folder, {}. Move it to a folder of yours, or install it again.", exe.parent().unwrap_or(exe).display())
        }
        _ => format!("Couldn't save the update: {e}"),
    };
    // From the bytes just checked, not from the file they came from. Read back, in case the disk is at fault.
    let ready = remove(&staged).and_then(|_| write_new(&staged, &bytes)).map_err(failed).and_then(|_| match fs::read(&staged) {
        Ok(b) if b == bytes => Ok(()),
        _ => Err("The update couldn't be saved properly, so it wasn't installed.".into()),
    });
    // The trial goes first: a crash before the swap leaves a note that doesn't fit the exe, which the next start drops.
    let done = ready.and_then(|_| {
        state.arm(Trial { exe: key(exe), version: m.version.clone(), old, starts: 0, by: me() });
        state.save(file).map_err(|e| format!("Couldn't prepare the update: {e}"))?;
        let r = if waiting.is_some() { patient(|| fs::rename(&staged, exe)).map_err(|e| format!("Couldn't replace LomaStrap: {e}")) } else { swap(exe, &staged, &beside(exe, "old")) };
        r.inspect_err(|_| drop(before.save(file)))
    });
    let _ = fs::remove_file(if done.is_ok() { new } else { &staged });
    done
}

enum Start {
    Go(Option<String>),
    /// The previous version is back at our path.
    Back,
}

/// First thing in `main`. Counts the starts of a fresh version; if it never settled, the previous one comes back and runs instead.
/// Returns the version while it's new.
pub fn started() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    match start_at(&exe, VERSION, &state_file(), me(), alive) {
        Start::Go(v) => v,
        Start::Back => {
            if Command::new(&exe).args(std::env::args_os().skip(1)).creation_flags(CREATE_DEFAULT_ERROR_MODE).spawn().is_ok() {
                std::process::exit(0);
            }
            None // Better this one than nothing; the next start gets the old one.
        }
    }
}

fn start_at(exe: &Path, current: &str, file: &Path, me: Proc, alive: impl Fn(Proc) -> bool) -> Start {
    let _turn = turn();
    let mut state = State::load(file);
    let Some(t) = state.trial(exe) else { return Start::Go(None) };
    if t.version != current {
        // Somebody put another exe here, or the update never got to the swap.
        state.end(exe);
        let _ = state.save(file);
        return Start::Go(None);
    }
    if t.starts > 0 && alive(t.by) {
        return Start::Go(None); // A link opened while it runs: that says nothing about how it does.
    }
    if t.starts < TRIES {
        (t.starts, t.by) = (t.starts + 1, me);
        let _ = state.save(file);
        return Start::Go(Some(current.into()));
    }
    let (old, want) = (beside(exe, "old"), t.old);
    // Remembered before the swap: a crash after it must not bring the same version again.
    state.mark_bad(current);
    let _ = state.save(file);
    let back = fs::read(&old).is_ok_and(|b| sign::sha256(&b) == want) && swap(exe, &old, &beside(exe, "bad")).is_ok();
    if back {
        state.end(exe);
        let _ = state.save(file);
    }
    if back { Start::Back } else { Start::Go(None) }
}

/// This version works: about 20 s after the start, or when it's closed normally.
pub fn settled() {
    if let Ok(exe) = std::env::current_exe() {
        settle_at(&exe, VERSION, &state_file());
    }
}

fn settle_at(exe: &Path, current: &str, file: &Path) {
    let _turn = turn();
    let mut state = State::load(file);
    if let Some(t) = state.trial(exe) {
        if t.version != current {
            return; // The next version waits for its turn, and we are the one to go back to.
        }
        state.end(exe);
        state.bad.retain(|b| b != current);
        let _ = state.save(file);
    }
    for f in ["old", "bad"].map(|w| beside(exe, w)) {
        // Only what's ours: the folder can be anybody's Downloads.
        if fs::read(&f).is_ok_and(|b| read_stamp(&b).is_ok()) {
            let _ = fs::remove_file(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("loma-update-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn publisher() -> (sign::Key, Channel) {
        let k = sign::generate().unwrap();
        let c = Channel { repo: "some-one/Loma.Strap_1".into(), public: k.public };
        (k, c)
    }

    /// Something with one stamp in it.
    fn fake(v: &str, kind: &str, c: Option<&Channel>) -> Vec<u8> {
        let mut s = own();
        s[V_AT..].fill(0);
        s[V_AT..V_AT + v.len()].copy_from_slice(v.as_bytes());
        s[K_AT..K_AT + kind.len()].copy_from_slice(kind.as_bytes());
        let mut b = [b"MZ", &[7u8; 999][..], &s, v.as_bytes(), &[9; 500]].concat();
        if let Some(c) = c {
            stamp(&mut b, c).unwrap();
        }
        b
    }

    /// Any signed payload, right or wrong.
    fn signed(k: &sign::Key, payload: &str) -> String {
        json!({ "payload": payload, "sig": b64(&sign::sign(&k.private, payload.as_bytes()).unwrap()) }).to_string()
    }

    #[test]
    fn versions() {
        assert!(newer("0.9.1", "0.9.0") && newer("0.10.0", "0.9.9") && newer("1.0.0", "0.99.99"));
        assert!(!newer("0.9.0", "0.9.0") && !newer("0.8.9", "0.9.0"));
        for bad in ["", "1", "1.0", "1.0.0.0", "1.0.x", "v1.0.0", "1.0.0-beta", "01.0.0", " 1.0.0", "1.0.0 ", "+1.0.0", "1..0", "9999999.0.0", "1.0.0/..", "\u{661}.0.0"] {
            assert!(!newer(bad, "0.0.1") && !newer("9.0.0", bad), "{bad}");
        }
        assert!(version(VERSION).is_some());
    }

    #[test]
    fn repos() {
        for ok in ["a/b", "some-one/Loma.Strap_1", "A1/.github"] {
            assert!(valid_repo(ok), "{ok}");
        }
        for bad in ["", "a", "/b", "a/", "a/b/c", "a/..", "a/.", "-a/b", "a-/b", "a b/c", "a/b?x", "a/b#", "a/%2e", "a@b/c", "a/b.git", "a\\b/c", "\u{e9}/b", "https://github.com/a/b"] {
            assert!(!valid_repo(bad), "{bad}");
        }
        assert!(!valid_repo(&format!("{}/b", "a".repeat(40))) && !valid_repo(&format!("a/{}", "b".repeat(101))));
    }

    #[test]
    fn stamps() {
        let (_, c) = publisher();
        let mut b = fake("1.2.3", "normal", None);
        let n = b.len();
        assert_eq!(read_stamp(&b).unwrap(), ("1.2.3".into(), "normal".into(), None));
        stamp(&mut b, &c).unwrap();
        assert_eq!((read_stamp(&b).unwrap(), b.len()), (("1.2.3".into(), "normal".into(), Some(c.clone())), n));
        // Again, with a shorter name: nothing of the first may stay.
        let short = Channel { repo: "a/b".into(), ..c.clone() };
        stamp(&mut b, &short).unwrap();
        assert_eq!(read_stamp(&b).unwrap().2, Some(short));

        let twice = [&b[..], &b].concat();
        assert!(read_stamp(&twice).is_err() && stamp(&mut twice.clone(), &c).is_err());
        assert!(read_stamp(b"MZ nothing here").is_err() && read_stamp(&[]).is_err() && read_stamp(&b[1..]).is_err());
        let at = find(&b).unwrap();
        assert!(read_stamp(&b[..at + SIZE - 1]).is_err());
        for (i, v) in [(V_AT, b'x'), (V_AT + 10, b'1'), (K_AT, b'x'), (R_AT, b'/'), (R_AT, 0), (R_AT + 100, b'a')] {
            let mut h = b.clone();
            h[at + i] = v;
            assert!(read_stamp(&h).is_err(), "{i}");
        }
        assert!(stamp(&mut b, &Channel { repo: "a/../b".into(), ..c.clone() }).is_err() && stamp(&mut b, &Channel { public: [0; 64], ..c }).is_err());
    }

    #[test]
    fn manifests() {
        let (k, c) = publisher();
        let exe = fake("1.2.3", WANTED, Some(&c));
        let text = make_manifest("1.2.3", &exe, "New:\n- \"quotes\" \u{fc}\u{7}", &k.private).unwrap();
        let m = read_manifest(&text, &c.public).unwrap();
        assert_eq!((m.version.as_str(), m.size, m.notes.as_str()), ("1.2.3", exe.len(), "New:\n- \"quotes\" \u{fc}"));
        assert_eq!(m.sha256, sign::sha256(&exe));

        // One changed letter anywhere in the payload, or somebody else's key.
        let v: Value = serde_json::from_str(&text).unwrap();
        let payload = v["payload"].as_str().unwrap();
        for i in (0..payload.len()).filter(|i| payload.as_bytes()[*i].is_ascii_alphanumeric()) {
            let mut p = payload.as_bytes().to_vec();
            p[i] ^= 1;
            assert!(read_manifest(&json!({ "payload": String::from_utf8(p).unwrap(), "sig": v["sig"] }).to_string(), &c.public).is_err());
        }
        assert!(read_manifest(&text, &publisher().1.public).is_err());
        for bad in ["", "{}", "[]", "null", "{\"payload\":1,\"sig\":2}", &text[..text.len() - 1], &json!({ "payload": payload }).to_string(), &json!({ "payload": payload, "sig": "" }).to_string()] {
            assert!(read_manifest(bad, &c.public).is_err());
        }

        // Signed, but nonsense.
        let good: Value = serde_json::from_str(payload).unwrap();
        assert!(read_manifest(&signed(&k, &good.to_string()), &c.public).is_ok());
        for (f, bad) in [
            ("app", json!("Other")), ("v", json!(2)), ("version", json!("../../x")), ("version", json!("1.2")), ("version", json!(1)), ("size", json!(0)), ("size", json!(-1)),
            ("size", json!(MOST_EXE + 1)), ("size", json!("5")), ("sha256", json!("zz")), ("sha256", json!("+1".repeat(32))), ("sha256", Value::Null),
        ] {
            let mut p = good.clone();
            p[f] = bad;
            assert!(read_manifest(&signed(&k, &p.to_string()), &c.public).is_err(), "{f}");
        }
        assert!(read_manifest(&signed(&k, "not json"), &c.public).is_err());
        assert!(make_manifest("1.2", &exe, "", &k.private).is_err() && make_manifest("1.2.3", &exe, &"x".repeat(MOST_NOTE), &k.private).is_err());
    }

    #[test]
    fn only_the_signed_exe() {
        let (k, c) = publisher();
        let check = |exe: &[u8], v: &str| genuine(exe, &read_manifest(&make_manifest(v, exe, "", &k.private).unwrap(), &c.public).unwrap(), &c);
        let exe = fake("1.2.3", WANTED, Some(&c));
        assert!(check(&exe, "1.2.3").is_ok());
        assert!(check(&exe, "1.2.4").is_err() && check(&fake("1.2.3", "dev", Some(&c)), "1.2.3").is_err());
        assert!(check(&fake("1.2.3", WANTED, None), "1.2.3").is_err() && check(b"MZ", "1.2.3").is_err());
        for other in [Channel { repo: "a/b".into(), ..c.clone() }, Channel { public: sign::generate().unwrap().public, ..c.clone() }] {
            assert!(check(&fake("1.2.3", WANTED, Some(&other)), "1.2.3").is_err());
        }
        let m = read_manifest(&make_manifest("1.2.3", &exe, "", &k.private).unwrap(), &c.public).unwrap();
        let mut hurt = exe.clone();
        *hurt.last_mut().unwrap() ^= 1;
        assert!(genuine(&hurt, &m, &c).is_err() && genuine(&exe[..exe.len() - 1], &m, &c).is_err());
    }

    /// An app folder at 1.0.0, and what's needed to update it.
    struct Bench { d: PathBuf, exe: PathBuf, file: PathBuf, k: sign::Key, c: Channel }
    impl Bench {
        fn new(name: &str) -> Bench {
            let (d, (k, c)) = (dir(name), publisher());
            let exe = d.join("LomaStrap.exe");
            fs::write(&exe, fake("1.0.0", WANTED, Some(&c))).unwrap();
            Bench { exe, file: d.join("data").join("updates.json"), d, k, c }
        }
        fn fetched(&self, v: &str) -> (PathBuf, Manifest) {
            let b = fake(v, WANTED, Some(&self.c));
            let m = read_manifest(&make_manifest(v, &b, "", &self.k.private).unwrap(), &self.c.public).unwrap();
            (store(&self.d.join("updates"), v, &b).unwrap(), m)
        }
        fn install(&self, v: &str, current: &str) -> Result<(), String> {
            let (p, m) = self.fetched(v);
            install_at(&self.exe, &p, &m, &self.c, current, &self.file)
        }
        fn version(&self, what: &str) -> Option<String> {
            let p = if what.is_empty() { self.exe.clone() } else { beside(&self.exe, what) };
            Some(read_stamp(&fs::read(p).ok()?).unwrap().0)
        }
        fn start(&self, v: &str, running: bool) -> Option<Option<String>> {
            match start_at(&self.exe, v, &self.file, (1, 1), |_| running) {
                Start::Go(v) => Some(v),
                Start::Back => None,
            }
        }
        fn wants(&self, v: &str, current: &str) -> bool {
            State::load(&self.file).wants(&self.fetched(v).1, &self.exe, current)
        }
    }
    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.d);
        }
    }
    fn some(v: &str) -> Option<String> {
        Some(v.into())
    }

    #[test]
    fn good_update() {
        let b = Bench::new("good");
        b.install("1.1.0", "1.0.0").unwrap();
        assert_eq!((b.version(""), b.version("old"), b.version("new")), (some("1.1.0"), some("1.0.0"), None));
        assert_eq!(fs::read_dir(b.d.join("updates")).unwrap().count(), 0);
        // The one still running closes; that says nothing about the next.
        settle_at(&b.exe, "1.0.0", &b.file);
        assert_eq!(b.version("old"), some("1.0.0"));
        assert_eq!(b.start("1.1.0", false), Some(some("1.1.0")));
        settle_at(&b.exe, "1.1.0", &b.file);
        assert_eq!((b.version(""), b.version("old")), (some("1.1.0"), None));
        assert_eq!(b.start("1.1.0", false), Some(None));
        assert_eq!(State::load(&b.file), State::default());
    }

    #[test]
    fn bad_update_goes_back() {
        let b = Bench::new("back");
        b.install("1.1.0", "1.0.0").unwrap();
        assert!(b.start("1.1.0", false).unwrap().is_some() && b.start("1.1.0", false).unwrap().is_some());
        assert_eq!(b.start("1.1.0", true), Some(None)); // Still running: a link was opened.
        assert_eq!(b.start("1.1.0", false), None);
        assert_eq!((b.version(""), b.version("bad"), b.version("old")), (some("1.0.0"), some("1.1.0"), None));
        assert_eq!(b.start("1.0.0", false), Some(None));
        assert!(!b.wants("1.1.0", "1.0.0") && b.wants("1.1.1", "1.0.0"));
        settle_at(&b.exe, "1.0.0", &b.file);
        assert_eq!(b.version("bad"), None);
        assert!(!b.wants("1.1.0", "1.0.0"));
        // A fixed one goes in as usual.
        b.install("1.1.1", "1.0.0").unwrap();
        assert_eq!(b.start("1.1.1", false), Some(some("1.1.1")));
    }

    #[test]
    fn nothing_to_go_back_to() {
        for hurt in [false, true] {
            let b = Bench::new(if hurt { "hurt" } else { "lost" });
            b.install("1.1.0", "1.0.0").unwrap();
            let old = beside(&b.exe, "old");
            if hurt { fs::write(&old, "not what it was").unwrap() } else { fs::remove_file(&old).unwrap() }
            for _ in 0..4 {
                assert!(b.start("1.1.0", false).is_some());
            }
            assert_eq!(b.version(""), some("1.1.0"));
        }
    }

    #[test]
    fn second_update_before_restart() {
        let b = Bench::new("second");
        b.install("1.1.0", "1.0.0").unwrap();
        assert!(!b.wants("1.1.0", "1.0.0") && b.wants("1.2.0", "1.0.0"));
        assert!(b.install("1.1.0", "1.0.0").unwrap_err().contains("Restart"));
        b.install("1.2.0", "1.0.0").unwrap();
        assert_eq!((b.version(""), b.version("old")), (some("1.2.0"), some("1.0.0")));
        b.start("1.2.0", false);
        b.start("1.2.0", false);
        assert_eq!(b.start("1.2.0", false), None);
        assert_eq!(b.version(""), some("1.0.0"));
    }

    #[test]
    fn refused_installs() {
        let b = Bench::new("refused");
        assert!(b.install("1.0.0", "1.0.0").is_err() && b.install("0.9.0", "1.0.0").is_err());
        let (p, m) = b.fetched("1.1.0");
        // Changed after it was fetched.
        let mut x = fs::read(&p).unwrap();
        x[500] ^= 1;
        fs::write(&p, &x).unwrap();
        assert!(install_at(&b.exe, &p, &m, &b.c, "1.0.0", &b.file).is_err());
        assert!(install_at(&b.exe, &b.d.join("none.exe"), &m, &b.c, "1.0.0", &b.file).is_err());
        assert_eq!((b.version(""), b.version("old"), b.version("new")), (some("1.0.0"), None, None));
        assert!(!b.file.exists());
    }

    #[test]
    fn failed_installs_leave_things_alone() {
        use std::os::windows::fs::OpenOptionsExt;
        let b = Bench::new("undo");
        // Held open without sharing: neither replaceable nor renamable.
        let (p, m) = b.fetched("1.1.0");
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(&b.exe).unwrap();
        assert!(install_at(&b.exe, &p, &m, &b.c, "1.0.0", &b.file).is_err());
        drop(held);
        assert_eq!((b.version(""), b.version("old"), b.version("new")), (some("1.0.0"), None, None));
        assert_eq!(State::load(&b.file), State::default());
        // The note can't be saved: nothing is touched.
        fs::remove_dir_all(b.d.join("data")).unwrap();
        fs::write(b.d.join("data"), "a file in the way").unwrap();
        assert!(install_at(&b.exe, &p, &m, &b.c, "1.0.0", &b.file).is_err());
        assert_eq!((b.version(""), b.version("old"), b.version("new")), (some("1.0.0"), None, None));
    }

    #[test]
    fn swap_without_second_names() {
        let d = dir("fat");
        let (exe, new, old) = (d.join("a.exe"), d.join("a.new.exe"), d.join("a.old.exe"));
        fs::write(&exe, "one").unwrap();
        let none = |_: &Path, _: &Path| Err(io::Error::from_raw_os_error(1));
        assert!(swap_with(&exe, &new, &old, none).is_err()); // The new one is missing: undone after the first rename.
        assert!(fs::read(&exe).unwrap() == b"one" && !old.exists());
        fs::write(&new, "two").unwrap();
        fs::write(&old, "stale").unwrap();
        swap_with(&exe, &new, &old, none).unwrap();
        assert!(fs::read(&exe).unwrap() == b"two" && fs::read(&old).unwrap() == b"one" && !new.exists());
        assert!(swap(&exe, &new, &old).is_err());
        assert!(fs::read(&exe).unwrap() == b"two");
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn broken_state_files() {
        let b = Bench::new("state");
        fs::create_dir_all(b.file.parent().unwrap()).unwrap();
        for bad in ["", "{", "[]", "null", "{\"trials\":5,\"bad\":{}}", "{\"trials\":[1,{},{\"exe\":\"x\"}],\"bad\":[1,\"../x\"]}", "\u{0}\u{1}"] {
            fs::write(&b.file, bad).unwrap();
            assert_eq!(State::load(&b.file), State::default(), "{bad}");
            assert_eq!(b.start("1.0.0", false), Some(None));
        }
        b.install("1.1.0", "1.0.0").unwrap();
        // Another copy, and an exe that was replaced by hand, don't get this trial.
        let other = b.d.join("Other.exe");
        assert!(matches!(start_at(&other, "1.1.0", &b.file, (1, 1), |_| false), Start::Go(None)));
        assert_eq!(State::load(&b.file).trials.len(), 1);
        assert_eq!(b.start("1.5.0", false), Some(None));
        assert!(State::load(&b.file).trials.is_empty());
    }

    #[test]
    fn processes() {
        assert!(alive(me()) && !alive((me().0, me().1 + 1)) && !alive((0, 0)));
    }

    /// Runs as a second process for the tests below; does nothing in a normal run.
    #[test]
    #[ignore]
    fn helper() {
        match std::env::var("LOMA_HELPER").as_deref() {
            Ok("sleep") => std::thread::sleep(Duration::from_secs(3)),
            Ok("channel") => {
                let c = channel().map_or("none".into(), |c| format!("{} {}", c.repo, hex(&c.public)));
                fs::write(std::env::var_os("LOMA_OUT").unwrap(), c).unwrap();
            }
            #[cfg(feature = "mock")]
            Ok("start") => {
                let r = started();
                let line = format!("{r:?} {:?}\n", std::env::args().skip(1).collect::<Vec<_>>());
                fs::OpenOptions::new().create(true).append(true).open(data_dir().join("out.txt")).unwrap().write_all(line.as_bytes()).unwrap();
            }
            _ => {}
        }
    }
    fn help(exe: &Path, what: &str) -> Command {
        let mut c = Command::new(exe);
        c.args(["--ignored", "--exact", "update::tests::helper"]).env("LOMA_HELPER", what);
        c
    }

    /// A stamped copy of this very program knows its channel, and the program holds one stamp, not two.
    #[test]
    fn stamped_copy_reads_itself() {
        let d = dir("stamped");
        let (exe, out) = (d.join("copy.exe"), d.join("out.txt"));
        let mut b = fs::read(std::env::current_exe().unwrap()).unwrap();
        assert_eq!(read_stamp(&b).unwrap(), (VERSION.into(), KIND.into(), None));
        let (_, c) = publisher();
        stamp(&mut b, &c).unwrap();
        fs::write(&exe, &b).unwrap();
        assert!(help(&exe, "channel").env("LOMA_OUT", &out).env_remove("LOMA_REPO_KEY").status().unwrap().success());
        let want = if cfg!(feature = "dev") { "none".into() } else { format!("{} {}", c.repo, hex(&c.public)) };
        assert_eq!(fs::read_to_string(&out).unwrap(), want);
        let _ = fs::remove_dir_all(d);
    }

    /// Windows lets a running exe be replaced, with one at its path at every moment.
    #[test]
    fn swap_while_running() {
        let d = dir("running");
        let (exe, new, old) = (d.join("a.exe"), d.join("a.new.exe"), d.join("a.old.exe"));
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        fs::write(&new, "new").unwrap();
        let mut c = help(&exe, "sleep").spawn().unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let gap = Cell::new(false);
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            let watch = s.spawn(|| {
                let mut missing = false;
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    missing |= matches!(fs::symlink_metadata(&exe), Err(e) if e.kind() == io::ErrorKind::NotFound);
                }
                missing
            });
            let r = swap(&exe, &new, &old);
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            gap.set(watch.join().unwrap());
            r.unwrap();
        });
        assert!(c.try_wait().unwrap().is_none(), "ended too early to prove anything");
        assert!(!gap.get() && fs::read(&exe).unwrap() == b"new" && fs::metadata(&old).unwrap().len() > 1000);
        c.wait().unwrap();
        let _ = fs::remove_dir_all(d);
    }

    /// The whole way back, with real processes: the failing exe puts the old one at its own path and starts it with the same arguments.
    #[cfg(feature = "mock")]
    #[test]
    fn real_rollback() {
        let d = dir("rollback");
        let exe = d.join("LomaStrap.exe");
        let b = fs::read(std::env::current_exe().unwrap()).unwrap();
        fs::write(&exe, &b).unwrap();
        fs::write(beside(&exe, "old"), &b).unwrap();
        let mut s = State::default();
        s.arm(Trial { exe: key(&exe), version: VERSION.into(), old: sign::sha256(&b), starts: 0, by: (0, 0) });
        s.save(&d.join("updates.json")).unwrap();
        for _ in 0..3 {
            assert!(help(&exe, "start").env("LOMA_MOCK_DIR", &d).status().unwrap().success());
        }
        let lines = || fs::read_to_string(d.join("out.txt")).unwrap();
        for _ in 0..100 {
            if lines().lines().count() == 3 { break }
            std::thread::sleep(Duration::from_millis(100));
        }
        let args = "[\"--ignored\", \"--exact\", \"update::tests::helper\"]";
        assert_eq!(lines(), format!("Some({VERSION:?}) {args}\nSome({VERSION:?}) {args}\nNone {args}\n"));
        assert_eq!(State::load(&d.join("updates.json")), State { trials: vec![], bad: vec![VERSION.into()] });
        assert!(exe.exists() && beside(&exe, "bad").exists() && !beside(&exe, "old").exists());
        std::thread::sleep(Duration::from_millis(500));
        let _ = fs::remove_dir_all(d);
    }

    /// Looks at the finished exe: LOMA_EXE=path cargo test -- --ignored built_exe
    #[test]
    #[ignore]
    fn built_exe() {
        let Some(p) = std::env::var_os("LOMA_EXE") else { return };
        let mut b = fs::read(p).unwrap();
        let (v, kind, c) = read_stamp(&b).unwrap();
        println!("{v} {kind} {c:?}, stamp at {:#x} of {} bytes", find(&b).unwrap(), b.len());
        assert_eq!((v.as_str(), kind.as_str(), c), (VERSION, "normal", None));
        let (_, c) = publisher();
        stamp(&mut b, &c).unwrap();
        assert_eq!(read_stamp(&b).unwrap().2, Some(c));
    }

    /// GitHub hands downloads over to another host.
    #[test]
    #[ignore]
    fn redirects() {
        let b = net::get_up_to(HOST, "/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS", 0, MOST_NOTE, |_| {}).unwrap();
        assert!(String::from_utf8(b).unwrap().contains("yt-dlp.exe"));
    }
}
