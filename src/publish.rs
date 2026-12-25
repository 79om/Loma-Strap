//! Puts a new version on GitHub, for everyone's copies to find. Only in the publisher's own build.
//!
//! Installed copies accept an update only if it's signed with the key kept here. Losing that key, or
//! quietly making another one, would cut them off for good, so everything around it refuses rather than guesses.
use crate::{discord::crypt, net, sign, update::{self, Channel}, util::{b64, data_dir, unb64}};
use serde_json::{json, Value};
use std::{
    fs, io::{ErrorKind, Read, Write}, path::{Path, PathBuf}, sync::{atomic::{AtomicU32, Ordering::Relaxed}, Arc, Mutex, MutexGuard}, time::{Duration, SystemTime, UNIX_EPOCH},
};

const EXE: &str = "LomaStrap-Setup.exe";
const MANIFEST: &str = "update.json";
const MOST: usize = 64 << 20;
const NOTES: usize = 4000;
const KEY_MARK: &str = "GSK1:";

// ---- What's kept on this computer ----

/// No `Debug` here or on anything that holds one of these, so the secrets can't end up in a message.
#[derive(Clone, Default)]
struct Saved {
    repo: String,
    token: String,
    key: Option<Vec<u8>>,
}

enum Disk {
    None,
    Good(Saved),
    Unreadable,
}

/// The settings file, shared with a running job: that one makes the key the first time.
struct Store {
    file: PathBuf,
    now: Mutex<Saved>,
}

impl Store {
    fn open(file: PathBuf) -> Self {
        let now = if let Disk::Good(s) = read(&file) { s } else { Saved::default() };
        Self { file, now: Mutex::new(now) }
    }

    fn now(&self) -> MutexGuard<'_, Saved> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What the file says now: a second LomaStrap could have made the key since we started.
    fn fresh(&self, now: &Saved) -> Result<Saved, String> {
        match read(&self.file) {
            Disk::Good(s) => Ok(s),
            Disk::None => Ok(now.clone()),
            Disk::Unreadable => Err(format!(
                "Your saved publishing key can't be read, so nothing was changed. Restore your key backup to carry on. Don't delete {}: the copies people have installed only accept updates made with that key.",
                self.file.display()
            )),
        }
    }

    fn change(&self, f: impl FnOnce(&mut Saved) -> Result<(), String>) -> Result<(), String> {
        let mut now = self.now();
        let mut next = self.fresh(&now)?;
        f(&mut next)?;
        write(&self.file, &next)?;
        *now = next;
        Ok(())
    }

    /// Keeps the current file under another name before a different key takes its place.
    fn set_aside(&self) -> Result<(), String> {
        let mut from = match fs::File::open(&self.file) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("Couldn't keep a copy of the old key, so nothing was changed: {e}")),
        };
        for i in 1..1000 {
            match fs::OpenOptions::new().write(true).create_new(true).open(self.file.with_extension(format!("old{i}.bin"))) {
                Ok(mut to) => return std::io::copy(&mut from, &mut to).and_then(|_| to.sync_all()).map_err(|e| format!("Couldn't keep a copy of the old key, so nothing was changed: {e}")),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("Couldn't keep a copy of the old key, so nothing was changed: {e}")),
            }
        }
        Err("There are too many old key copies, so nothing was changed.".into())
    }
}

fn read(file: &Path) -> Disk {
    let b = match fs::read(file) {
        Ok(b) => b,
        Err(e) if e.kind() == ErrorKind::NotFound => return Disk::None,
        Err(_) => return Disk::Unreadable,
    };
    let parse = || {
        let v: Value = serde_json::from_slice(&crypt(&b, false)?).ok()?;
        let key = match v.get("key")? {
            Value::Null => None,
            k => Some(unb64(k.as_str()?).filter(|k| public(k).is_ok())?),
        };
        Some(Saved { repo: v["repo"].as_str()?.into(), token: v["token"].as_str()?.into(), key })
    };
    parse().map_or(Disk::Unreadable, Disk::Good)
}

/// All or nothing, and read back: a key must never be used before it's certain to still be there tomorrow.
fn write(file: &Path, s: &Saved) -> Result<(), String> {
    let plain = json!({ "repo": s.repo, "token": s.token, "key": s.key.as_ref().map(|k| b64(k)) }).to_string();
    let b = crypt(plain.as_bytes(), true).ok_or("Windows couldn't encrypt the publishing details, so they weren't saved.")?;
    let fail = |e: std::io::Error| format!("Couldn't save the publishing details: {e}");
    if let Some(d) = file.parent() {
        fs::create_dir_all(d).map_err(fail)?;
    }
    let new = file.with_extension("new");
    fs::File::create(&new).and_then(|mut f| f.write_all(&b).and_then(|_| f.sync_all())).and_then(|_| fs::rename(&new, file)).map_err(|e| {
        let _ = fs::remove_file(&new);
        fail(e)
    })?;
    match read(file) {
        Disk::Good(r) if r.key == s.key && r.repo == s.repo && r.token == s.token => Ok(()),
        _ => Err("The publishing details didn't save properly. Try again.".into()),
    }
}

/// The public half, after making sure the two halves belong together.
fn public(key: &[u8]) -> Result<[u8; 64], String> {
    let p = sign::public_of(key)?;
    let ok = sign::verify(&p, b"LomaStrap", &sign::sign(key, b"LomaStrap")?);
    ok.then_some(p).ok_or_else(|| "That key is damaged.".into())
}

pub struct Publisher {
    pub repo: String,
    store: Arc<Store>,
}

impl Publisher {
    pub fn load() -> Self {
        Self::open(data_dir().join("publisher.bin"))
    }

    fn open(file: PathBuf) -> Self {
        let store = Store::open(file);
        let repo = store.now().repo.clone();
        Self { repo, store: Arc::new(store) }
    }

    /// Takes "owner/name" or a link to the repo. The key stays the same.
    pub fn set_repo(&mut self, text: &str) -> Result<(), String> {
        let repo = repo_in(text).ok_or("That isn't a GitHub repo. It looks like yourname/LomaStrap, or paste the link to it.")?;
        self.store.change(|s| {
            s.repo = repo.clone();
            Ok(())
        })?;
        self.repo = repo;
        Ok(())
    }

    /// Empty removes it.
    pub fn set_token(&mut self, token: &str) -> Result<(), String> {
        let token = token.trim();
        let known = ["github_pat_", "ghp_"].iter().any(|p| token.starts_with(p));
        if !token.is_empty() && !(known && (20..=255).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) {
            return Err("That isn't a GitHub token. It starts with github_pat_ and GitHub shows it once, right after you make it.".into());
        }
        self.store.change(|s| {
            s.token = token.into();
            Ok(())
        })
    }

    pub fn has_token(&self) -> bool {
        !self.store.now().token.is_empty()
    }
    pub fn has_key(&self) -> bool {
        self.store.now().key.is_some()
    }

    /// Never writes over a file that's already there.
    pub fn backup_key(&self, to: &Path) -> Result<(), String> {
        let key = {
            let now = self.store.now();
            self.store.fresh(&now)?.key.ok_or("There's no key yet. It's made the first time you publish.")?
        };
        public(&key)?;
        let text = format!(
            "LomaStrap publishing key\r\n\r\nWARNING: KEEP THIS FILE PRIVATE. Anyone who has it can make updates that every installed copy of your LomaStrap trusts. Never upload it or send it to anyone.\r\nKeep it somewhere safe: without it, a new PC can't publish updates for the copies people already have.\r\n\r\n{KEY_MARK}{}\r\n",
            b64(&key)
        );
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(to).map_err(|e| match e.kind() {
            ErrorKind::AlreadyExists => "There's already a file with that name. Pick another name, so an older backup isn't lost.".to_string(),
            _ => format!("Couldn't save the key backup: {e}"),
        })?;
        f.write_all(text.as_bytes()).and_then(|_| f.sync_all()).map_err(|e| {
            let _ = fs::remove_file(to);
            format!("Couldn't save the key backup: {e}")
        })
    }

    /// Also the way out when the saved file can't be read. A different key that was here is kept in a file beside it.
    pub fn restore_key(&mut self, from: &Path) -> Result<(), String> {
        let mut b = Vec::new();
        fs::File::open(from).and_then(|f| f.take(64 << 10).read_to_end(&mut b)).map_err(|e| format!("Couldn't read the key backup: {e}"))?;
        let text = String::from_utf8_lossy(&b);
        let key = text.lines().find_map(|l| l.trim().strip_prefix(KEY_MARK)).ok_or("That file isn't a LomaStrap key backup.")?;
        let key = unb64(key.trim()).filter(|k| public(k).is_ok()).ok_or("That key backup is damaged, so it wasn't used. Try another copy of it.")?;
        let mut now = self.store.now();
        let (mut next, keep) = match self.store.fresh(&now) {
            Ok(s) => {
                let other = s.key.as_ref().is_some_and(|k| *k != key);
                (s, other)
            }
            Err(_) => (now.clone(), true),
        };
        if keep {
            self.store.set_aside()?;
        }
        next.key = Some(key);
        write(&self.store.file, &next)?;
        *now = next;
        Ok(())
    }

    /// Nothing until there's a repo and a token to ask with.
    pub fn counter(&self) -> Option<Counter> {
        let s = self.store.now();
        (update::valid_repo(&s.repo) && !s.token.is_empty()).then(|| Counter { repo: s.repo.clone(), token: s.token.clone() })
    }

    /// Everything that can be checked without going online. The key is made by the job itself, once
    /// GitHub has shown that nothing was published with an earlier one.
    pub fn job(&mut self, notes: &str) -> Result<Job, String> {
        let (exe, version) = waiting(&folder()?)?;
        self.job_for(exe, version, notes)
    }

    fn job_for(&mut self, exe: Vec<u8>, version: String, notes: &str) -> Result<Job, String> {
        let s = {
            let mut now = self.store.now();
            *now = self.store.fresh(&now)?;
            now.clone()
        };
        let repo = Some(s.repo).filter(|r| update::valid_repo(r)).ok_or("Enter your GitHub repo first.")?;
        if s.token.is_empty() {
            return Err("Add your GitHub token first.".into());
        }
        let notes: String = notes.replace("\r\n", "\n").chars().filter(|c| *c == '\n' || !c.is_control()).collect();
        let notes = notes.trim().to_string();
        if notes.chars().count() > NOTES {
            return Err(format!("The notes are too long. Keep them under {NOTES} characters."));
        }
        self.repo = repo.clone();
        Ok(Job { store: self.store.clone(), repo, token: s.token, exe, version, notes })
    }
}

/// "owner/name" from what was typed or pasted.
fn repo_in(text: &str) -> Option<String> {
    let mut t = text.trim();
    let mut link = false;
    for p in ["https://", "http://", "www.", "git@github.com:", "github.com/"] {
        if let Some(rest) = t.get(..p.len()).filter(|s| s.eq_ignore_ascii_case(p)).and(t.get(p.len()..)) {
            t = rest;
            link |= p.contains("github");
        }
    }
    let t = t.split(['?', '#']).next()?.trim_end_matches('/');
    let mut parts = t.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    // A link can point at a page inside the repo.
    if !link && (parts.next().is_some() || t.len() != text.trim().trim_end_matches('/').len()) {
        return None;
    }
    let name = name.strip_suffix(".git").unwrap_or(name);
    let good = owner.len() <= 39 && !owner.starts_with('-') && owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && name.len() <= 100;
    let repo = format!("{owner}/{name}");
    (good && update::valid_repo(&repo)).then_some(repo)
}

// ---- The app that's waiting to be published ----

pub struct Ready {
    pub version: String,
    pub size: usize,
}

/// The normal build in the folder `publish` beside this exe.
pub fn ready() -> Result<Ready, String> {
    waiting(&folder()?).map(|(exe, version)| Ready { version, size: exe.len() })
}

fn folder() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Couldn't find LomaStrap's own folder: {e}"))?;
    Ok(exe.with_file_name("publish"))
}

fn waiting(folder: &Path) -> Result<(Vec<u8>, String), String> {
    let file = folder.join(EXE);
    let mut exe = Vec::new();
    fs::File::open(&file).and_then(|f| f.take(MOST as u64 + 1).read_to_end(&mut exe)).map_err(|e| match e.kind() {
        ErrorKind::NotFound => format!("There's nothing to publish yet. Put the new version here: {}", file.display()),
        _ => format!("Couldn't read {}: {e}", file.display()),
    })?;
    if exe.len() > MOST {
        return Err(format!("{EXE} is too big to be LomaStrap."));
    }
    let (version, kind, _) = update::read_stamp(&exe).map_err(|_| format!("{EXE} in the publish folder isn't LomaStrap, or it's damaged."))?;
    fit(&version, &kind)?;
    Ok((exe, version))
}

fn fit(version: &str, kind: &str) -> Result<(), String> {
    match kind {
        "normal" => {}
        "mock" if cfg!(feature = "mock") => {}
        "dev" => return Err("The app in the publish folder is the developer version. Put the normal one there, or everyone would get your Publish page.".into()),
        _ => return Err("The app in the publish folder is a test version. Put the normal one there.".into()),
    }
    if version != "0.0.0" && !update::newer(version, "0.0.0") {
        return Err("The app in the publish folder has a version number that can't be used. It should look like 1.2.3.".into());
    }
    Ok(())
}

// ---- GitHub ----

#[derive(Clone, Copy, PartialEq)]
enum Host {
    Api,
    Uploads,
}

/// The way to GitHub, so the tests can put a pretend one here.
trait Web {
    /// `Err` means there was no answer; what it says is never shown.
    fn call(&self, method: &str, host: Host, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<(u32, Vec<u8>), String>;
    /// A file anyone can download from github.com, without the token.
    fn public(&self, path: &str) -> Result<Vec<u8>, String>;
    fn wait(&self, _seconds: u64) {}
}

#[cfg_attr(feature = "mock", allow(dead_code))]
struct Real;
impl Web for Real {
    fn call(&self, method: &str, host: Host, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<(u32, Vec<u8>), String> {
        // The only two places the token ever goes.
        let host = match host {
            Host::Api => "api.github.com",
            Host::Uploads => "uploads.github.com",
        };
        net::request(method, host, path, headers, body)
    }
    fn public(&self, path: &str) -> Result<Vec<u8>, String> {
        net::get("github.com", path, 0, |_| {})
    }
    fn wait(&self, seconds: u64) {
        std::thread::sleep(Duration::from_secs(seconds));
    }
}

struct Answer {
    status: u32,
    body: Vec<u8>,
}
impl Answer {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }
    /// GitHub may still have done it, or may yet.
    fn unsure(&self) -> bool {
        self.status >= 500 || self.status == 408
    }

    /// What went wrong, for the person publishing. `writing` when the token was needed, not just the repo.
    fn problem(&self, repo: &str, writing: bool) -> String {
        let text = String::from_utf8_lossy(&self.body).to_ascii_lowercase();
        match self.status {
            401 => "GitHub doesn't accept the token. It may have expired or been deleted. Make a new one and paste it here.".into(),
            429 => BUSY.into(),
            403 if text.contains("rate limit") || text.contains("abuse") => BUSY.into(),
            403 | 404 if writing => format!("The token isn't allowed to publish to {repo}. On GitHub, open the token, pick that repo under Repository access, and set Contents to Read and write."),
            403 => format!("GitHub doesn't let this token see {repo}. Check that the token was made for that repo."),
            404 => format!("GitHub can't find {repo}. Check the spelling, and that the repo is public."),
            300..=399 => format!("{repo} was renamed or moved on GitHub. Enter its new address."),
            409 => "Something else changed the repo at the same time. Wait a minute and try again.".into(),
            410 => "This version of LomaStrap is too old to publish to GitHub.".into(),
            422 => "GitHub refused the release. That version number may have been used before: raise it and try again.".into(),
            s => format!("GitHub answered with an error ({s}). Try again in a few minutes."),
        }
    }
}
const BUSY: &str = "GitHub wants you to slow down. Wait an hour at most, then try again.";
const LOST: &str = "Couldn't reach GitHub. Check your internet connection and try again.";

struct GitHub<'a> {
    web: &'a dyn Web,
    repo: &'a str,
    token: &'a str,
}

impl GitHub<'_> {
    /// `path` is inside the repo.
    fn send(&self, method: &str, host: Host, path: &str, kind: &str, body: &[u8]) -> Result<Answer, String> {
        let bearer = format!("Bearer {}", self.token);
        let headers = [("Accept", "application/vnd.github+json"), ("X-GitHub-Api-Version", "2026-03-10"), ("Authorization", bearer.as_str()), ("Content-Type", kind)];
        let headers = if body.is_empty() { &headers[..3] } else { &headers };
        self.web.call(method, host, &format!("/repos/{}{path}", self.repo), headers, body).map(|(status, body)| Answer { status, body }).map_err(|_| LOST.into())
    }
    fn get(&self, path: &str) -> Result<Answer, String> {
        self.send("GET", Host::Api, path, "", b"")
    }
    fn json(&self, method: &str, path: &str, v: Value) -> Result<Answer, String> {
        self.send(method, Host::Api, path, "application/json", v.to_string().as_bytes())
    }

    /// Public, and ours to publish to.
    fn check_repo(&self) -> Result<(), String> {
        let a = self.get("")?;
        if a.status != 200 {
            return Err(a.problem(self.repo, false));
        }
        let v = a.json();
        if v["private"] != false || v["visibility"].as_str().is_some_and(|s| s != "public") {
            return Err(format!("{} is private, so nobody could download from it. Make it public in the repo's settings on GitHub.", self.repo));
        }
        if v["archived"] == true {
            return Err(format!("{} is archived, so nothing can be added. Unarchive it in the repo's settings on GitHub.", self.repo));
        }
        if v["permissions"]["push"] == false {
            return Err(format!("The token's account can't change {}. Use a token from the account that owns it.", self.repo));
        }
        Ok(())
    }

    fn releases(&self) -> Result<Vec<Release>, String> {
        let mut all = Vec::new();
        for page in 1..=50 {
            let a = self.get(&format!("/releases?per_page=100&page={page}"))?;
            if a.status != 200 {
                return Err(a.problem(self.repo, false));
            }
            let v = a.json();
            let list = v.as_array().ok_or("GitHub's list of releases couldn't be read. Try again in a few minutes.")?;
            all.extend(list.iter().map(Release::from));
            if list.len() < 100 {
                break;
            }
        }
        Ok(all)
    }

    /// A release needs a commit to point at.
    fn fill_empty(&self, progress: &dyn Fn(&str)) -> Result<(), String> {
        let a = self.get("/commits?per_page=1")?;
        let empty = a.status == 409 || a.status == 200 && a.json().as_array().is_some_and(|l| l.is_empty());
        if !empty {
            return if a.status == 200 { Ok(()) } else { Err(a.problem(self.repo, false)) };
        }
        progress("Adding a first page to the empty repo\u{2026}");
        let text = format!("# LomaStrap\n\n[Download the newest version](https://github.com/{}/releases/latest/download/{EXE})\n", self.repo);
        // GitHub wants the usual alphabet, with padding.
        let mut b = b64(text.as_bytes()).replace('-', "+").replace('_', "/");
        b.extend(std::iter::repeat_n('=', (4 - b.len() % 4) % 4));
        let a = self.json("PUT", "/contents/README.md", json!({ "message": "Add README", "content": b }))?;
        match a.status {
            200 | 201 => Ok(()),
            // Someone was faster and it has one now.
            422 => Ok(()),
            _ => Err(a.problem(self.repo, true)),
        }
    }

    fn upload(&self, id: u64, name: &str, kind: &str, file: &[u8]) -> Result<(), String> {
        let a = self.send("POST", Host::Uploads, &format!("/releases/{id}/assets?name={name}"), kind, file)?;
        if a.status != 201 {
            return Err(a.problem(self.repo, true));
        }
        let v = a.json();
        let hash = format!("sha256:{}", hex(&sign::sha256(file)));
        let whole = v["name"] == name && v["state"] == "uploaded" && v["size"] == file.len() && v["digest"].as_str().is_none_or(|d| d == hash);
        whole.then_some(()).ok_or_else(|| "The upload arrived damaged. Try again.".into())
    }

    /// Our own draft after a request got no answer, by the mark in its text.
    fn find_draft(&self, mark: &str) -> Option<u64> {
        self.releases().ok()?.into_iter().find(|r| r.draft && r.body == mark).map(|r| r.id)
    }

    /// Removes the draft this run made, after a last look that it still is one.
    fn discard(&self, id: u64) -> Left {
        for wait in [0, 2, 5] {
            if wait > 0 {
                self.web.wait(wait);
            }
            match self.get(&format!("/releases/{id}")) {
                Ok(a) if a.status == 404 => return Left::Nothing,
                Ok(a) if a.status == 200 => match a.json()["draft"].as_bool() {
                    Some(false) => return Left::Live,
                    Some(true) => {
                        if matches!(self.send("DELETE", Host::Api, &format!("/releases/{id}"), "", b""), Ok(a) if a.status == 204 || a.status == 404) {
                            return Left::Nothing;
                        }
                    }
                    None => {}
                },
                _ => {}
            }
        }
        Left::Draft
    }

    /// Turns the draft into the newest release.
    fn go_live(&self, id: u64, what: &Value) -> Result<(), Failed> {
        for _ in 0..2 {
            match self.json("PATCH", &format!("/releases/{id}"), what.clone()) {
                Ok(a) if a.status == 200 && a.json()["draft"] == false => return Ok(()),
                Ok(a) if a.status != 200 && !a.unsure() => return Err(Failed::Not(a.problem(self.repo, true))),
                // No clear answer: it may well be out.
                _ => {}
            }
            let mut draft = false;
            for wait in [1, 3, 6] {
                self.web.wait(wait);
                match self.get(&format!("/releases/{id}")).ok().filter(|a| a.status == 200).and_then(|a| a.json()["draft"].as_bool()) {
                    Some(false) => return Ok(()),
                    Some(true) => {
                        draft = true;
                        break;
                    }
                    None => {}
                }
            }
            if !draft {
                return Err(Failed::Unsure);
            }
        }
        Err(Failed::Not("GitHub didn't finish the last step. Try again in a few minutes.".into()))
    }
}

enum Left {
    Nothing,
    Draft,
    Live,
}
enum Failed {
    Not(String),
    Unsure,
}

struct Release {
    id: u64,
    tag: String,
    draft: bool,
    body: String,
    /// Has an update file, so installed copies may be following it.
    signed: bool,
    ours: bool,
    downloads: u64,
}
impl From<&Value> for Release {
    fn from(v: &Value) -> Self {
        let has = |n: &str| v["assets"].as_array().is_some_and(|l| l.iter().any(|a| a["name"] == n));
        let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let downloads = v["assets"].as_array().into_iter().flatten().filter(|a| a["name"] == EXE).filter_map(|a| a["download_count"].as_u64()).sum();
        Self { downloads, id: v["id"].as_u64().unwrap_or(0), tag: text("tag_name"), draft: v["draft"] == true, body: text("body"), signed: has(MANIFEST), ours: has(MANIFEST) || has(EXE) }
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

// ---- Counting downloads ----

/// How often each published version was downloaded, newest first.
pub type Downloads = Vec<(String, u64)>;

pub struct Counter {
    repo: String,
    token: String,
}
impl Counter {
    /// Blocks until GitHub answered.
    pub fn run(self) -> Result<Downloads, String> {
        #[cfg(feature = "mock")]
        {
            let dir = std::env::var_os("LOMA_FAKE_GITHUB").ok_or("LOMA_FAKE_GITHUB isn't set.")?;
            self.count(&fake::Fake::folder(dir.into()))
        }
        #[cfg(not(feature = "mock"))]
        self.count(&Real)
    }
    fn count(self, web: &dyn Web) -> Result<Downloads, String> {
        let hub = GitHub { web, repo: &self.repo, token: &self.token };
        Ok(hub.releases()?.into_iter().filter(|r| r.ours && !r.draft).map(|r| (r.tag.trim_start_matches('v').to_string(), r.downloads)).collect())
    }
}

// ---- Publishing ----

pub struct Job {
    store: Arc<Store>,
    repo: String,
    token: String,
    exe: Vec<u8>,
    version: String,
    notes: String,
}

impl Job {
    /// Blocks until it's out, and returns the address of the release's page.
    pub fn run(self, progress: impl Fn(&str)) -> Result<String, String> {
        #[cfg(feature = "mock")]
        {
            // Never the real GitHub from a test build.
            let dir = std::env::var_os("LOMA_FAKE_GITHUB").ok_or("LOMA_FAKE_GITHUB isn't set.")?;
            self.publish(&fake::Fake::folder(dir.into()), &progress)
        }
        #[cfg(not(feature = "mock"))]
        self.publish(&Real, &progress)
    }

    fn publish(self, web: &dyn Web, progress: &dyn Fn(&str)) -> Result<String, String> {
        let Job { store, repo, token, mut exe, version, notes } = self;
        let hub = GitHub { web, repo: &repo, token: &token };
        progress("Checking your repo\u{2026}");
        hub.check_repo()?;
        let old: Vec<Release> = hub.releases()?.into_iter().filter(|r| !r.draft).collect();
        for r in &old {
            let v = r.tag.trim_start_matches('v');
            if v == version {
                return Err(format!("Version {version} is already published. Raise the version number and put the new build in the publish folder."));
            }
            if r.ours && update::newer(v, &version) {
                return Err(format!("Version {v} is already published and is newer than {version}, so nobody would get this one."));
            }
        }
        let key = the_key(&hub, &store, &old)?;
        let public = public(&key)?;

        progress("Signing the update\u{2026}");
        let c = Channel { repo: repo.clone(), public };
        update::stamp(&mut exe, &c)?;
        let manifest = update::make_manifest(&version, &exe, &notes, &key)?;
        // What everyone's copy is going to check, checked here first.
        let good = update::read_manifest(&manifest, &public).is_ok_and(|m| m.version == version && m.size == exe.len() && m.sha256 == sign::sha256(&exe))
            && update::read_stamp(&exe).is_ok_and(|(v, _, c)| v == version && c.is_some_and(|c| c.repo == repo && c.public == public));
        if !good {
            return Err("The update didn't pass its own check, so nothing was published.".into());
        }

        hub.fill_empty(progress)?;
        progress("Preparing the release\u{2026}");
        let tag = format!("v{version}");
        let title = format!("LomaStrap {version}");
        let mark = format!("Unfinished upload {}. If you see this, it's safe to delete.", nonce());
        let draft = hub.json("POST", "/releases", json!({ "tag_name": tag, "name": title, "body": mark, "draft": true, "prerelease": false }));
        let id = match &draft {
            Ok(a) if a.status == 201 => a.json()["id"].as_u64().or_else(|| hub.find_draft(&mark)).ok_or("GitHub's answer couldn't be read. Try again in a few minutes.")?,
            Ok(a) if !a.unsure() => return Err(a.problem(&repo, true)),
            _ => {
                // It may be there anyway.
                if let Some(id) = hub.find_draft(&mark) {
                    hub.discard(id);
                }
                return Err(draft.map_or_else(|e| e, |a| a.problem(&repo, true)));
            }
        };

        let body = if notes.is_empty() { &title } else { &notes };
        let live = json!({ "tag_name": tag, "name": title, "body": body, "draft": false, "prerelease": false, "make_latest": "true" });
        let mb = exe.len() as f64 / (1 << 20) as f64;
        progress(&format!("Uploading the app ({mb:.1} MB)\u{2026}"));
        let done = hub.upload(id, EXE, "application/octet-stream", &exe).and_then(|_| {
            progress("Uploading the update file\u{2026}");
            hub.upload(id, MANIFEST, "application/json", manifest.as_bytes())
        });
        let done = done.map_err(Failed::Not).and_then(|_| {
            progress("Publishing\u{2026}");
            hub.go_live(id, &live)
        });
        let page = format!("https://github.com/{repo}/releases/tag/{tag}");
        match done {
            Ok(()) => Ok(page),
            Err(Failed::Unsure) => Err(format!("The connection was lost at the very last step, so version {version} may or may not be out. Look at https://github.com/{repo}/releases before you try again.")),
            Err(Failed::Not(why)) => {
                progress("Cleaning up\u{2026}");
                match hub.discard(id) {
                    Left::Nothing => Err(why),
                    Left::Live => Ok(page),
                    Left::Draft => Err(format!("{why} An unfinished draft is still on the repo's Releases page. Only you can see it, and you can delete it.")),
                }
            }
        }
    }
}

/// The key to sign with: the saved one if it's what people's copies trust, or a new one if nobody has a copy yet.
fn the_key(hub: &GitHub, store: &Store, old: &[Release]) -> Result<Vec<u8>, String> {
    let saved = {
        let now = store.now();
        store.fresh(&now)?.key
    };
    let Some(key) = saved else {
        if old.iter().any(|r| r.signed) {
            return Err(format!("{} already has LomaStrap releases, but the key that made them isn't on this PC. Restore your key backup first, or the copies people have won't accept this update.", hub.repo));
        }
        let new = sign::generate()?.private;
        public(&new)?;
        store.change(|s| {
            // Another window may have been faster.
            s.key.get_or_insert(new);
            Ok(())
        })?;
        return store.now().key.clone().ok_or_else(|| "The new key didn't save. Try again.".into());
    };
    let mut last: Option<&str> = None;
    for r in old.iter().filter(|r| r.signed) {
        let v = r.tag.trim_start_matches('v');
        if (v == "0.0.0" || update::newer(v, "0.0.0")) && last.is_none_or(|l| update::newer(v, l.trim_start_matches('v'))) {
            last = Some(&r.tag);
        }
    }
    if let Some(tag) = last {
        let b = hub.web.public(&format!("/{}/releases/download/{tag}/{MANIFEST}", hub.repo)).map_err(|_| "Couldn't check the last release on GitHub. Check your internet connection and try again.")?;
        if update::read_manifest(&String::from_utf8_lossy(&b), &public(&key)?).is_err() {
            return Err(format!("The releases on {} were made with a different key than the one on this PC. Restore the backup of that key first, or the copies people have won't accept this update.", hub.repo));
        }
    }
    Ok(key)
}

/// Something no other draft has in it.
fn nonce() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    hex(&sign::sha256(format!("{t} {} {}", std::process::id(), N.fetch_add(1, Relaxed)).as_bytes())[..8])
}

/// A pretend GitHub, for the tests and for trying the page out.
#[cfg(any(test, feature = "mock"))]
mod fake {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Clone)]
    pub struct Rel {
        pub id: u64,
        pub tag: String,
        pub draft: bool,
        pub body: String,
        pub files: Vec<(String, Vec<u8>)>,
    }

    /// What happens to the requests that a rule fits.
    #[derive(Clone, Copy, PartialEq)]
    #[cfg_attr(not(test), allow(dead_code))]
    pub enum Trouble {
        Status(u32, &'static str),
        /// No answer, and it didn't happen.
        Lost,
        /// No answer, but it did.
        DoneButLost,
    }

    pub struct Rule {
        pub method: &'static str,
        pub path: &'static str,
        pub what: Trouble,
        pub times: Cell<u32>,
    }

    pub struct Fake {
        pub empty: Cell<bool>,
        pub private: bool,
        pub rels: RefCell<Vec<Rel>>,
        pub rules: Vec<Rule>,
        pub log: RefCell<Vec<String>>,
        /// Where published files end up.
        pub folder: Option<PathBuf>,
    }

    impl Fake {
        pub fn new() -> Self {
            Self { empty: Cell::new(false), private: false, rels: RefCell::default(), rules: vec![], log: RefCell::default(), folder: None }
        }

        /// The two files in the folder are the newest release. A file `status` holding a number makes every answer that.
        #[cfg_attr(not(feature = "mock"), allow(dead_code))]
        pub fn folder(dir: PathBuf) -> Self {
            let f = Self::new();
            if let (Ok(m), Ok(e)) = (fs::read(dir.join(MANIFEST)), fs::read(dir.join(EXE))) {
                let v: Value = serde_json::from_slice(&m).unwrap_or_default();
                let p: Value = serde_json::from_str(v["payload"].as_str().unwrap_or_default()).unwrap_or_default();
                let tag = format!("v{}", p["version"].as_str().unwrap_or_default());
                f.rels.borrow_mut().push(Rel { id: 1, tag, draft: false, body: String::new(), files: vec![(EXE.into(), e), (MANIFEST.into(), m)] });
            }
            Self { folder: Some(dir), ..f }
        }

        fn show(r: &Rel) -> Value {
            let files: Vec<Value> = r.files.iter().map(|(n, b)| json!({ "name": n, "size": b.len(), "download_count": 7 * r.id })).collect();
            json!({ "id": r.id, "tag_name": r.tag, "draft": r.draft, "body": r.body, "assets": files })
        }

        fn act(&self, method: &str, path: &str, body: &[u8]) -> (u32, Value) {
            let sent: Value = serde_json::from_slice(body).unwrap_or_default();
            let mut rels = self.rels.borrow_mut();
            // Past "/repos/owner/name".
            let inside = path.splitn(5, '/').nth(4).unwrap_or("");
            let (inside, query) = inside.split_once('?').unwrap_or((inside, ""));
            let parts: Vec<&str> = inside.split('/').collect();
            match (method, parts.as_slice()) {
                ("GET", [""]) => (200, json!({ "private": self.private, "visibility": if self.private { "private" } else { "public" }, "permissions": { "push": true } })),
                ("GET", ["commits"]) if self.empty.get() => (409, json!({ "message": "Git Repository is empty." })),
                ("GET", ["commits"]) => (200, json!([{ "sha": "0" }])),
                ("PUT", ["contents", "README.md"]) => {
                    self.empty.set(false);
                    (201, json!({ "text": sent["content"] }))
                }
                ("GET", ["releases"]) => {
                    let page: usize = query.rsplit('=').next().and_then(|p| p.parse().ok()).unwrap_or(1);
                    (200, rels.iter().rev().skip((page - 1) * 100).take(100).map(Self::show).collect())
                }
                ("POST", ["releases"]) if self.empty.get() => (422, json!({ "message": "Repository is empty." })),
                ("POST", ["releases"]) => {
                    let id = rels.iter().map(|r| r.id).max().unwrap_or(0) + 1;
                    rels.push(Rel { id, tag: sent["tag_name"].as_str().unwrap_or_default().into(), draft: sent["draft"] == true, body: sent["body"].as_str().unwrap_or_default().into(), files: vec![] });
                    (201, Self::show(&rels[rels.len() - 1]))
                }
                (_, ["releases", id, rest @ ..]) => {
                    let Some(at) = rels.iter().position(|r| r.id.to_string() == *id) else { return (404, json!({ "message": "Not Found" })) };
                    match (method, rest) {
                        ("GET", []) => (200, Self::show(&rels[at])),
                        ("DELETE", []) => {
                            rels.remove(at);
                            (204, Value::Null)
                        }
                        ("PATCH", []) => {
                            rels[at].draft = sent["draft"] == true;
                            rels[at].body = sent["body"].as_str().unwrap_or_default().into();
                            if let Some(d) = self.folder.as_ref().filter(|_| !rels[at].draft) {
                                let ok = fs::create_dir_all(d).and_then(|_| rels[at].files.iter().try_for_each(|(n, b)| fs::write(d.join(n), b)));
                                if ok.is_err() {
                                    return (400, Value::Null);
                                }
                            }
                            (200, Self::show(&rels[at]))
                        }
                        ("POST", ["assets"]) => {
                            let name = query.trim_start_matches("name=");
                            rels[at].files.push((name.into(), body.to_vec()));
                            (201, json!({ "name": name, "state": "uploaded", "size": body.len(), "digest": format!("sha256:{}", hex(&sign::sha256(body))) }))
                        }
                        _ => (404, Value::Null),
                    }
                }
                _ => (404, Value::Null),
            }
        }
    }

    impl Web for Fake {
        fn call(&self, method: &str, host: Host, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<(u32, Vec<u8>), String> {
            // Uploads and everything else live on different hosts, and each wants to know who's asking.
            if (host == Host::Uploads) != path.contains("/assets?") || !headers.iter().any(|(k, v)| *k == "Authorization" && v.starts_with("Bearer g")) {
                return Ok((404, vec![]));
            }
            self.log.borrow_mut().push(format!("{method} {path}"));
            if let Some(s) = self.folder.as_ref().and_then(|d| fs::read_to_string(d.join("status")).ok()).and_then(|s| s.trim().parse().ok()) {
                return Ok((s, vec![]));
            }
            // A careless transport that repeats what it was given.
            let lost = || Err(format!("no answer {headers:?}"));
            let rule = self.rules.iter().find(|r| r.times.get() > 0 && r.method == method && path.contains(r.path));
            if let Some(r) = rule {
                r.times.set(r.times.get() - 1);
                match r.what {
                    Trouble::Status(s, text) => return Ok((s, format!("{text} {headers:?}").into_bytes())),
                    Trouble::Lost => return lost(),
                    Trouble::DoneButLost => {
                        self.act(method, path, body);
                        return lost();
                    }
                }
            }
            let (s, v) = self.act(method, path, body);
            Ok((s, v.to_string().into_bytes()))
        }

        fn public(&self, path: &str) -> Result<Vec<u8>, String> {
            let mut p = path.rsplit('/');
            let (file, tag) = (p.next().unwrap_or(""), p.next().unwrap_or(""));
            let rels = self.rels.borrow();
            let r = rels.iter().find(|r| !r.draft && r.tag == tag).ok_or("404")?;
            r.files.iter().find(|(n, _)| n == file).map(|(_, b)| b.clone()).ok_or_else(|| "404".into())
        }
    }
}

/// Where to put the key's backup, or which one to restore.
pub fn choose_key(owner: windows_sys::Win32::Foundation::HWND, save: bool) -> Option<PathBuf> {
    use crate::util::wide;
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    if cfg!(feature = "mock") {
        return Some(crate::util::data_dir().join("key-backup.txt"));
    }
    let filter = wide("LomaStrap key backup\0*.txt\0");
    let title = wide(if save { "Save the signing key's backup" } else { "Choose the signing key's backup" });
    let mut file = wide(if save { "LomaStrap signing key - keep private.txt" } else { "" });
    file.resize(32768, 0);
    unsafe {
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        o.hwndOwner = owner;
        o.lpstrFilter = filter.as_ptr();
        o.lpstrFile = file.as_mut_ptr();
        o.nMaxFile = file.len() as u32;
        o.lpstrTitle = title.as_ptr();
        let ext = wide("txt");
        o.lpstrDefExt = ext.as_ptr();
        o.Flags = OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR | if save { 0 } else { OFN_FILEMUSTEXIST };
        if (if save { GetSaveFileNameW(&mut o) } else { GetOpenFileNameW(&mut o) }) == 0 {
            return None;
        }
    }
    let n = file.iter().position(|c| *c == 0)?;
    Some(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&file[..n]).into())
}

#[cfg(test)]
mod tests {
    use super::{fake::*, *};
    use std::{cell::Cell, sync::OnceLock};

    const TOKEN: &str = "github_pat_11SECRETSECRETSECRET_abcdef0123456789";

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Self {
            let d = std::env::temp_dir().join(format!("loma-publish-{}", nonce()));
            fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn file(&self) -> PathBuf {
            self.0.join("publisher.bin")
        }
        fn publisher(&self) -> Publisher {
            let mut p = Publisher::open(self.file());
            p.set_repo("someone/app").unwrap();
            p.set_token(TOKEN).unwrap();
            p
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The test program itself carries a real stamp.
    fn exe() -> (Vec<u8>, String) {
        static E: OnceLock<(Vec<u8>, String)> = OnceLock::new();
        E.get_or_init(|| {
            let b = fs::read(std::env::current_exe().unwrap()).unwrap();
            let v = update::read_stamp(&b).unwrap().0;
            (b, v)
        })
        .clone()
    }

    fn go(p: &mut Publisher, web: &Fake) -> Result<String, String> {
        let (e, v) = exe();
        let r = p.job_for(e, v, "Faster\r\nstart").ok().unwrap().publish(web, &|s| assert!(!s.contains("SECRET")));
        if let Err(e) = &r {
            assert!(!e.contains("SECRET") && !e.contains("Bearer") && !e.contains("github_pat_1"), "{e}");
            let key = p.store.now().key.as_ref().map(|k| b64(k));
            assert!(key.is_none_or(|k| !e.contains(&k)));
        }
        r
    }
    fn rule(method: &'static str, path: &'static str, what: Trouble, times: u32) -> Vec<Rule> {
        vec![Rule { method, path, what, times: Cell::new(times) }]
    }
    fn rel(tag: &str, manifest: &str) -> Rel {
        Rel { id: 7, tag: tag.into(), draft: false, body: String::new(), files: vec![(EXE.into(), vec![1]), (MANIFEST.into(), manifest.into())] }
    }
    fn count(web: &Fake, start: &str) -> usize {
        web.log.borrow().iter().filter(|l| l.starts_with(start)).count()
    }

    #[test]
    fn happy() {
        let (d, web) = (Dir::new(), Fake::new());
        let mut p = d.publisher();
        assert!(!p.has_key());
        let v = exe().1;
        assert_eq!(go(&mut p, &web).unwrap(), format!("https://github.com/someone/app/releases/tag/v{v}"));
        assert!(p.has_key());
        let rels = web.rels.borrow();
        let r = &rels[0];
        assert!(rels.len() == 1 && !r.draft && r.body == "Faster\nstart" && r.tag == format!("v{v}"));
        let public = public(p.store.now().key.as_ref().unwrap()).unwrap();
        let m = update::read_manifest(std::str::from_utf8(&r.files[1].1).unwrap(), &public).unwrap();
        assert!(r.files[0].0 == EXE && m.sha256 == sign::sha256(&r.files[0].1) && m.notes == "Faster\nstart" && m.version == v);
        let c = update::read_stamp(&r.files[0].1).unwrap().2.unwrap();
        assert!(c.repo == "someone/app" && c.public == public);
        assert_eq!(r.files[0].1.len(), exe().0.len());
        assert_eq!(count(&web, "PUT"), 0);
        // The key survives, encrypted.
        assert_eq!(Publisher::open(d.file()).store.now().key, p.store.now().key);
        assert!(!fs::read(d.file()).unwrap().windows(6).any(|w| w == b"SECRET"));
    }

    #[test]
    fn downloads() {
        let (d, mut web) = (Dir::new(), Fake::new());
        assert!(Publisher::open(d.0.join("none.bin")).counter().is_none());
        let p = d.publisher();
        assert_eq!(p.counter().unwrap().count(&web).unwrap(), []);
        web.rels.borrow_mut().extend([
            Rel { id: 1, ..rel("v0.9.0", "{}") }, Rel { id: 2, ..rel("v0.9.1", "{}") }, Rel { id: 3, draft: true, ..rel("v0.9.2", "{}") },
            Rel { id: 4, files: vec![("other.zip".into(), vec![1])], ..rel("extras", "") },
        ]);
        // The update file is fetched all the time, so only the app counts.
        assert_eq!(p.counter().unwrap().count(&web).unwrap(), [("0.9.1".to_string(), 14), ("0.9.0".to_string(), 7)]);
        web.rules = rule("GET", "/releases", Trouble::Lost, 1);
        assert_eq!(p.counter().unwrap().count(&web).unwrap_err(), LOST);
    }

    #[test]
    fn empty_repo() {
        let (d, web) = (Dir::new(), Fake::new());
        web.empty.set(true);
        go(&mut d.publisher(), &web).unwrap();
        assert_eq!(count(&web, "PUT /repos/someone/app/contents/README.md"), 1);
    }

    #[test]
    fn private_repo() {
        let d = Dir::new();
        let web = Fake { private: true, ..Fake::new() };
        let mut p = d.publisher();
        assert!(go(&mut p, &web).unwrap_err().contains("private"));
        assert!(!p.has_key() && web.log.borrow().len() == 1);
    }

    #[test]
    fn versions() {
        let d = Dir::new();
        let mut p = d.publisher();
        let web = Fake::new();
        go(&mut p, &web).unwrap();
        assert!(go(&mut p, &web).unwrap_err().contains("already published. Raise"));
        for r in web.rels.borrow_mut().iter_mut() {
            r.tag = "v999.0.0".into();
        }
        assert!(go(&mut p, &web).unwrap_err().contains("newer than"));
        // An older one made with the same key is what every later release looks like.
        for r in web.rels.borrow_mut().iter_mut() {
            r.tag = "v0.0.1".into();
        }
        go(&mut p, &web).unwrap();
        assert_eq!(web.rels.borrow().len(), 2);
    }

    #[test]
    fn many_releases() {
        let d = Dir::new();
        let web = Fake::new();
        // The one that matters is on the second page.
        web.rels.borrow_mut().push(rel("v999.0.0", ""));
        web.rels.borrow_mut().extend((0..120).map(|i| Rel { id: 100 + i, tag: format!("other-{i}"), draft: false, body: String::new(), files: vec![] }));
        assert!(go(&mut d.publisher(), &web).unwrap_err().contains("newer than"));
    }

    #[test]
    fn failed_uploads() {
        for (path, what) in [
            (EXE, Trouble::Lost), (EXE, Trouble::DoneButLost), (EXE, Trouble::Status(502, "")), (EXE, Trouble::Status(422, "already_exists")),
            (MANIFEST, Trouble::Lost), (MANIFEST, Trouble::Status(403, "Resource not accessible by personal access token")),
        ] {
            let d = Dir::new();
            let web = Fake { rules: rule("POST", path, what, 1), ..Fake::new() };
            // Someone's own draft is none of our business.
            web.rels.borrow_mut().push(Rel { draft: true, ..rel("v0.0.1", "") });
            go(&mut d.publisher(), &web).unwrap_err();
            assert_eq!(web.rels.borrow().iter().map(|r| r.id).collect::<Vec<_>>(), [7]);
            assert_eq!(count(&web, "PATCH"), 0);
        }
        // Can't clean up either.
        let d = Dir::new();
        let mut rules = rule("POST", EXE, Trouble::Lost, 1);
        rules.extend(rule("DELETE", "", Trouble::Status(500, ""), 9));
        let web = Fake { rules, ..Fake::new() };
        assert!(go(&mut d.publisher(), &web).unwrap_err().contains("draft is still"));
    }

    #[test]
    fn draft_without_answer() {
        for what in [Trouble::Lost, Trouble::DoneButLost] {
            let d = Dir::new();
            let web = Fake { rules: rule("POST", "/releases", what, 1), ..Fake::new() };
            web.rels.borrow_mut().push(Rel { draft: true, ..rel("v0.0.1", "") });
            go(&mut d.publisher(), &web).unwrap_err();
            assert_eq!(web.rels.borrow().iter().map(|r| r.id).collect::<Vec<_>>(), [7]);
        }
    }

    #[test]
    fn last_step() {
        // It went out, only the answer got lost.
        let d = Dir::new();
        let web = Fake { rules: rule("PATCH", "", Trouble::DoneButLost, 1), ..Fake::new() };
        go(&mut d.publisher(), &web).unwrap();
        assert!(count(&web, "DELETE") == 0 && count(&web, "PATCH") == 1);
        // It didn't, and the second try works.
        let web = Fake { rules: rule("PATCH", "", Trouble::Lost, 1), ..Fake::new() };
        go(&mut Dir::new().publisher(), &web).unwrap();
        assert!(!web.rels.borrow()[0].draft && count(&web, "PATCH") == 2);
        // It never does.
        let web = Fake { rules: rule("PATCH", "", Trouble::Status(503, ""), 9), ..Fake::new() };
        go(&mut Dir::new().publisher(), &web).unwrap_err();
        assert!(web.rels.borrow().is_empty());
        // Gone for good: nothing is deleted, as it may be out.
        let mut rules = rule("PATCH", "", Trouble::DoneButLost, 9);
        rules.extend(rule("GET", "/releases/", Trouble::Lost, 99));
        let web = Fake { rules, ..Fake::new() };
        assert!(go(&mut Dir::new().publisher(), &web).unwrap_err().contains("may or may not"));
        assert!(web.rels.borrow().len() == 1 && count(&web, "DELETE") == 0);
        // Refused.
        let web = Fake { rules: rule("PATCH", "", Trouble::Status(422, ""), 1), ..Fake::new() };
        go(&mut Dir::new().publisher(), &web).unwrap_err();
        assert!(web.rels.borrow().is_empty());
    }

    #[test]
    fn answers() {
        for (method, path, status, text, says) in [
            ("GET", "app", 401, "Bad credentials", "Make a new one"),
            ("GET", "app", 404, "Not Found", "can't find someone/app"),
            ("GET", "app", 301, "Moved Permanently", "renamed"),
            ("GET", "app", 403, "API rate limit exceeded", "slow down"),
            ("GET", "/releases", 429, "", "slow down"),
            ("GET", "/commits", 500, "", "error (500)"),
            ("POST", "/releases", 403, "Resource not accessible by personal access token", "Read and write"),
            ("POST", "/releases", 404, "", "Read and write"),
            ("POST", "/releases", 409, "", "same time"),
            ("POST", "/releases", 422, "", "raise it"),
        ] {
            let web = Fake { rules: rule(method, path, Trouble::Status(status, text), 1), ..Fake::new() };
            let e = go(&mut Dir::new().publisher(), &web).unwrap_err();
            assert!(e.contains(says), "{status}: {e}");
            assert!(web.rels.borrow().is_empty());
        }
        let web = Fake { rules: rule("GET", "app", Trouble::Lost, 1), ..Fake::new() };
        assert_eq!(go(&mut Dir::new().publisher(), &web).unwrap_err(), LOST);
    }

    #[test]
    fn someone_elses_key() {
        let other = sign::generate().unwrap();
        let m = update::make_manifest("0.0.1", b"x", "", &other.private).unwrap();
        let web = Fake::new();
        web.rels.borrow_mut().push(rel("v0.0.1", &m));
        // No key here: none is made.
        let d = Dir::new();
        let mut p = d.publisher();
        for _ in 0..2 {
            assert!(go(&mut p, &web).unwrap_err().contains("Restore your key backup"));
            assert!(!p.has_key());
        }
        // A key, but not the one people have.
        go(&mut p, &Fake::new()).unwrap();
        assert!(go(&mut p, &web).unwrap_err().contains("different key"));
        assert_eq!(count(&web, "POST"), 0);
        // With the backup it works, and the key it replaced is kept.
        let b = d.0.join("backup.txt");
        fs::write(&b, format!("hi\r\n {KEY_MARK}{} \r\n", b64(&other.private))).unwrap();
        let before = fs::read(d.file()).unwrap();
        p.restore_key(&b).unwrap();
        assert_eq!(fs::read(d.0.join("publisher.old1.bin")).unwrap(), before);
        go(&mut p, &web).unwrap();
    }

    #[test]
    fn unreadable() {
        let d = Dir::new();
        let mut p = d.publisher();
        go(&mut p, &Fake::new()).unwrap();
        let b = d.0.join("backup.txt");
        p.backup_key(&b).unwrap();
        for junk in [&b"junk"[..], b"", &crypt(b"{}", true).unwrap(), &crypt(br#"{"repo":"","token":"","key":"AAAA"}"#, true).unwrap()] {
            fs::write(d.file(), junk).unwrap();
            for p in [&mut p, &mut Publisher::open(d.file())] {
                assert!(p.set_repo("a/b").is_err() && p.set_token(TOKEN).is_err() && p.backup_key(&d.0.join("no")).is_err());
                let (e, v) = exe();
                assert!(p.job_for(e, v, "").err().unwrap().contains("can't be read"));
                assert_eq!(fs::read(d.file()).unwrap(), junk);
            }
        }
        let mut p = Publisher::open(d.file());
        p.restore_key(&b).unwrap();
        assert!(p.has_key() && d.0.join("publisher.old1.bin").exists());
        p.set_repo("a/b").unwrap();
    }

    #[test]
    fn two_windows() {
        let d = Dir::new();
        let (mut a, mut b) = (d.publisher(), d.publisher());
        go(&mut a, &Fake::new()).unwrap();
        b.set_repo("other/place").unwrap();
        assert_eq!(b.store.now().key, a.store.now().key);
        assert!(b.has_key() && b.repo == "other/place");
        go(&mut b, &Fake::new()).unwrap();
        assert_eq!(b.store.now().key, a.store.now().key);
    }

    #[test]
    fn backups() {
        let d = Dir::new();
        let mut p = d.publisher();
        let b = d.0.join("key.txt");
        assert!(p.backup_key(&b).is_err() && !b.exists());
        go(&mut p, &Fake::new()).unwrap();
        p.backup_key(&b).unwrap();
        let text = fs::read_to_string(&b).unwrap();
        assert!(text.contains("WARNING") && !text.contains("SECRET"));
        assert!(p.backup_key(&b).unwrap_err().contains("already a file"));
        assert_eq!(fs::read_to_string(&b).unwrap(), text);
        // Onto another PC.
        let d2 = Dir::new();
        let mut q = Publisher::open(d2.file());
        q.restore_key(&b).unwrap();
        assert_eq!(q.store.now().key, p.store.now().key);
        for bad in ["", "hello", KEY_MARK, "GSK1:AAAA", &text[..text.len() - 12]] {
            let f = d.0.join("bad.txt");
            fs::write(&f, bad).unwrap();
            assert!(q.restore_key(&f).is_err(), "{bad}");
        }
        assert_eq!(q.store.now().key, p.store.now().key);
        assert!(!d2.0.join("publisher.old1.bin").exists());
    }

    #[test]
    fn repos() {
        for good in ["me/app", " me/app/ ", "https://github.com/me/app", "http://www.github.com/me/app.git", "GitHub.com/me/app/releases/tag/v1", "git@github.com:me/app.git", "https://github.com/me/app?tab=readme#x"] {
            assert_eq!(repo_in(good).as_deref(), Some("me/app"), "{good}");
        }
        for bad in ["", "me", "me/", "/app", "me/app/x", "https://gitlab.com/me/app", "https://github.com/me", "github.com.evil.com/app", "me/..", "me/a b", "-me/app", "me/a\r\nb", "m\u{e9}/app", "https://me/app"] {
            assert_eq!(repo_in(bad), None, "{bad}");
        }
    }

    #[test]
    fn tokens() {
        let d = Dir::new();
        let mut p = d.publisher();
        for bad in ["hello", "github_pat_", "github_pat_11SECRETSECRET\r\nHost: x", "gho_SECRETSECRETSECRETSECRET"] {
            assert!(!p.set_token(bad).unwrap_err().contains("SECRET"));
        }
        assert!(p.has_token());
        p.set_token("  ").unwrap();
        assert!(!p.has_token() && !Publisher::open(d.file()).has_token());
        let (e, v) = exe();
        assert!(p.job_for(e, v, "").err().unwrap().contains("token"));
    }

    #[test]
    fn waiting_app() {
        let d = Dir::new();
        assert!(waiting(&d.0).unwrap_err().contains("nothing to publish"));
        fs::write(d.0.join(EXE), b"MZ").unwrap();
        assert!(waiting(&d.0).unwrap_err().contains("isn't LomaStrap"));
        // This test program is a developer build.
        fs::write(d.0.join(EXE), exe().0).unwrap();
        assert!(cfg!(feature = "mock") || waiting(&d.0).unwrap_err().contains("developer version"));
        assert!(fit("1.2.3", "normal").is_ok() && fit("1.2", "normal").is_err() && fit("1.2.3", "").is_err());
    }

    #[test]
    fn folder_fake() {
        let (d, out) = (Dir::new(), Dir::new());
        let mut p = d.publisher();
        go(&mut p, &Fake::folder(out.0.clone())).unwrap();
        assert!(out.0.join(EXE).exists() && out.0.join(MANIFEST).exists());
        assert!(go(&mut p, &Fake::folder(out.0.clone())).unwrap_err().contains("already published"));
        fs::write(out.0.join("status"), "401").unwrap();
        assert!(go(&mut p, &Fake::folder(out.0.clone())).unwrap_err().contains("Make a new one"));
    }
}
