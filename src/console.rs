//! Shows what each client prints by following the log file Roblox itself writes. The client is never touched.
use std::{
    collections::{HashMap, HashSet, VecDeque}, fs::{self, File}, io::{Read, Seek, SeekFrom}, mem::{size_of, zeroed}, path::PathBuf,
    time::{Duration, Instant, SystemTime},
};
use windows_sys::Win32::{Foundation::*, System::{Diagnostics::ToolHelp::*, SystemInformation::{GetLocalTime, GetSystemTime}}};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    Print,
    Warn,
    Error,
    /// LomaStrap's own news about a client.
    Opened,
    Closed,
}

pub struct Line {
    pub pid: u32,
    pub time: String,
    pub level: Level,
    pub text: String,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Game {
    pub place: u64,
    /// The server's id.
    pub job: String,
    pub universe: u64,
}

/// What a client's log says it is doing.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct State {
    /// Account in the last game it joined; 0 until it joins one.
    pub user: u64,
    pub game: Option<Game>,
    /// Why the connection ended, unless the player left.
    pub lost: Option<u32>,
    lost_at: Option<Instant>,
    /// The code is a guess; a later line may name the real one.
    guess: bool,
    moving: bool,
}

impl State {
    fn take(&mut self, p: &Parsed) -> bool {
        match *p {
            Parsed::Join(job, place) => {
                let user = self.user;
                *self = State { user, game: Some(Game { place, job: job.into(), universe: 0 }), ..Default::default() };
            }
            Parsed::Load(user, universe) => {
                if user > 0 {
                    self.user = user;
                }
                if let Some(g) = &mut self.game {
                    g.universe = universe;
                }
            }
            Parsed::Leave => *self = State { user: self.user, ..Default::default() },
            Parsed::Teleport => self.moving = true,
            Parsed::Lost(code) if self.game.is_some() && !self.moving && code != Some(LEFT) => {
                if self.lost.is_none() || self.guess && code.is_some() {
                    self.lost = Some(code.unwrap_or(LOST));
                    self.guess = code.is_none();
                    self.lost_at.get_or_insert_with(Instant::now);
                }
            }
            _ => return false,
        }
        true
    }
}
/// The player asked to leave.
const LEFT: u32 = 285;
/// Connection lost, when the log gives no code.
const LOST: u32 = 277;

struct Tail {
    path: PathBuf,
    pos: u64,
    partial: Vec<u8>,
    state: State,
    /// Up to here the state is known already; older lines are only read to show them.
    known: u64,
    /// Last message shown, so its extra lines (which carry no header) stay with it.
    last: Option<(String, Level)>,
}

#[derive(Default)]
pub struct Console {
    pub lines: VecDeque<Line>,
    /// Lines scrolled up from the newest.
    pub scroll: usize,
    tails: HashMap<u32, Tail>,
    tried: HashMap<u32, (Instant, u32)>,
}

pub struct Options {
    pub output: bool,
    pub errors: bool,
    pub clear_on_teleport: bool,
    pub scrollback: usize,
}

#[derive(PartialEq, Debug)]
enum Parsed<'a> {
    Message(&'a str, Level, &'a str),
    /// Server and place.
    Join(&'a str, u64),
    /// Account and universe; 0 where missing.
    Load(u64, u64),
    Leave,
    Teleport,
    Lost(Option<u32>),
    Other,
    More(&'a str),
}

/// `2026-12-23T22:53:06.088Z,4580.08,1fec,6,Info [FLog::CreatorOutput] text`
fn header(line: &str) -> Option<(&str, &str, &str)> {
    let b = line.as_bytes();
    if b.len() < 24 || b[4] != b'-' || b[10] != b'T' || b[13] != b':' {
        return None;
    }
    let (head, rest) = line.split_once(" [")?;
    let tid = head.split(',').nth(2)?;
    Some((line.get(11..19)?, tid, rest))
}

/// The number after `key`; 0 if there is none.
fn number(text: &str, key: &str) -> u64 {
    let t = text.rsplit_once(key).map_or("", |x| x.1).trim_start();
    t[..t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len())].parse().unwrap_or(0)
}

/// `! Joining game 'server' place 123 at 1.2.3.4`
fn joined(text: &str) -> Option<Parsed<'_>> {
    let job = text.split('\'').nth(1)?;
    let ok = !job.is_empty() && job.len() <= 64 && job.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    let place = number(text, "' place ");
    (ok && place > 0).then_some(Parsed::Join(job, place))
}

/// Works out the state from everything logged before we started following.
fn catch_up(path: &PathBuf) -> State {
    const MOST: u64 = 16 << 20;
    let mut b = Vec::new();
    if let Ok(mut f) = File::open(path) {
        let len = f.metadata().map_or(0, |m| m.len());
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(MOST)));
        let _ = f.take(MOST).read_to_end(&mut b);
    }
    let mut s = State::default();
    for l in String::from_utf8_lossy(&b).lines() {
        s.take(&parse(l.trim_end()));
    }
    s
}

fn parse(line: &str) -> Parsed<'_> {
    let Some((time, _, rest)) = header(line) else { return Parsed::More(line) };
    let Some((tag, text)) = rest.split_once(']') else { return Parsed::Other };
    let text = text.trim();
    let level = match tag {
        "FLog::CreatorOutput" => Level::Print,
        "FLog::CreatorWarning" => Level::Warn,
        "FLog::CreatorError" | "FLog::Error" => Level::Error,
        "FLog::Output" if text.starts_with("! Joining game") => return joined(text).unwrap_or(Parsed::Other),
        "FLog::GameJoinLoadTime" => return Parsed::Load(number(text, "userid:"), number(text, "universeid:")),
        "FLog::SingleSurfaceApp" if text.starts_with("leaveUGCGameInternal") => return Parsed::Leave,
        "FLog::UgcExperienceController" if text.contains("doTeleport") => return Parsed::Teleport,
        "FLog::Network" if text == "Connection lost" => return Parsed::Lost(None),
        "FLog::Network" if text.starts_with("Sending disconnect with reason:") || text.starts_with("Disconnection Notification.") => {
            let n = number(&text.to_ascii_lowercase(), "reason:") as u32;
            return Parsed::Lost((n > 0).then_some(n));
        }
        _ => return Parsed::Other,
    };
    let text = ["Info: ", "Warning: ", "Error: "].iter().find_map(|p| text.strip_prefix(p)).unwrap_or(text);
    Parsed::Message(time, level, text)
}

/// Minutes to add to UTC for the clock on the wall.
fn utc_offset() -> i32 {
    let (l, u) = unsafe {
        let (mut l, mut u) = (zeroed(), zeroed());
        GetLocalTime(&mut l);
        GetSystemTime(&mut u);
        (l, u)
    };
    let d = (l.wHour as i32 * 60 + l.wMinute as i32) - (u.wHour as i32 * 60 + u.wMinute as i32);
    ((d + if d < 0 { -7 } else { 7 }) / 15 * 15).rem_euclid(1440)
}

fn to_local(t: &str, offset: i32) -> String {
    let n = |r: std::ops::Range<usize>| t.get(r).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
    let m = (n(0..2) * 60 + n(3..5) + offset).rem_euclid(1440);
    format!("{:02}:{:02}:{:02}", m / 60, m % 60, n(6..8))
}

fn log_dir() -> PathBuf {
    #[cfg(feature = "mock")]
    return crate::util::data_dir().join("logs");
    #[cfg(not(feature = "mock"))]
    crate::util::local_appdata().join("Roblox").join("logs")
}

fn threads_of(pids: &HashSet<u32>) -> HashMap<u32, u32> {
    let mut m = HashMap::new();
    unsafe {
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if s == INVALID_HANDLE_VALUE {
            return m;
        }
        let mut e: THREADENTRY32 = zeroed();
        e.dwSize = size_of::<THREADENTRY32>() as u32;
        let mut ok = Thread32First(s, &mut e);
        while ok != 0 {
            if pids.contains(&e.th32OwnerProcessID) {
                m.insert(e.th32ThreadID, e.th32OwnerProcessID);
            }
            ok = Thread32Next(s, &mut e);
        }
        CloseHandle(s);
    }
    m
}

/// Ids of the threads that wrote a log, from its start and end.
fn writers(path: &PathBuf) -> HashSet<u32> {
    const PART: u64 = 48 * 1024;
    let mut b = Vec::new();
    if let Ok(mut f) = File::open(path) {
        let _ = f.by_ref().take(PART).read_to_end(&mut b);
        b.push(b'\n');
        let end = f.seek(SeekFrom::End(0)).unwrap_or(0);
        if end > PART && f.seek(SeekFrom::Start(PART.max(end - PART.min(end)))).is_ok() {
            let _ = f.take(PART).read_to_end(&mut b);
        }
    }
    String::from_utf8_lossy(&b).lines().filter_map(|l| u32::from_str_radix(header(l)?.1, 16).ok()).collect()
}

impl Console {
    /// Adds a line of LomaStrap's own.
    pub fn note(&mut self, pid: u32, level: Level, text: String) {
        let mut t = unsafe { zeroed() };
        unsafe { GetLocalTime(&mut t) };
        self.lines.push_back(Line { pid, time: format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond), level, text });
        if self.scroll > 0 {
            self.scroll += 1;
        }
    }

    pub fn follows(&self, pid: u32) -> bool {
        self.tails.contains_key(&pid)
    }

    pub fn state(&self, pid: u32) -> Option<&State> {
        self.tails.get(&pid).map(|t| &t.state)
    }

    /// Clients whose connection ended a moment ago, each reported once.
    pub fn dropped(&mut self) -> Vec<(u32, u32)> {
        let ripe = |s: &mut State| s.lost.filter(|_| s.lost_at.is_some_and(|t| t.elapsed() > Duration::from_secs(2)) && s.lost_at.take().is_some());
        self.tails.iter_mut().filter_map(|(p, t)| Some((*p, ripe(&mut t.state)?))).collect()
    }

    /// Starts over, so what was recently printed shows up when output is switched on.
    pub fn restart(&mut self) {
        self.tails.clear();
        self.tried.clear();
    }

    /// Reads whatever is new. Returns true if the picture changed.
    pub fn poll(&mut self, clients: &[(u32, SystemTime)], o: &Options) -> bool {
        self.tails.retain(|p, _| clients.iter().any(|c| c.0 == *p));
        self.tried.retain(|p, _| clients.iter().any(|c| c.0 == *p));
        self.find_logs(clients);
        let offset = utc_offset();
        let before = self.lines.len();
        let mut changed = false;
        let mut tails = std::mem::take(&mut self.tails);
        for (pid, t) in &mut tails {
            changed |= self.follow(*pid, t, o, offset);
        }
        self.tails = tails;
        if self.scroll > 0 {
            self.scroll += self.lines.len().saturating_sub(before); // Hold the reader's place.
        }
        changed |= self.trim(o.scrollback);
        changed
    }

    pub fn trim(&mut self, keep: usize) -> bool {
        let extra = self.lines.len().saturating_sub(keep);
        self.lines.drain(..extra);
        extra > 0
    }

    fn find_logs(&mut self, clients: &[(u32, SystemTime)]) {
        let now = Instant::now();
        let due: Vec<_> = clients
            .iter()
            .filter(|c| !self.tails.contains_key(&c.0))
            .filter(|c| self.tried.get(&c.0).is_none_or(|(t, n)| t.elapsed() > Duration::from_secs(if *n < 30 { 1 } else { 15 })))
            .collect();
        if due.is_empty() {
            return;
        }
        let threads = threads_of(&due.iter().map(|c| c.0).collect());
        let oldest = due.iter().map(|c| c.1).min().unwrap() - Duration::from_secs(5);
        for c in &due {
            self.tried.entry(c.0).and_modify(|e| *e = (now, e.1 + 1)).or_insert((now, 1));
        }
        for e in fs::read_dir(log_dir()).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            if !name.contains("_Player_") || name.contains("CrashHandler") || self.tails.values().any(|t| t.path == path) {
                continue;
            }
            if e.metadata().and_then(|m| m.created()).is_ok_and(|t| t < oldest) {
                continue;
            }
            // Each line names the thread that wrote it, and Windows knows whose thread that is.
            let mut votes: HashMap<u32, usize> = HashMap::new();
            for t in writers(&path) {
                if let Some(p) = threads.get(&t) {
                    *votes.entry(*p).or_default() += 1;
                }
            }
            let need = if cfg!(feature = "mock") { 1 } else { 3 };
            if let Some((pid, _)) = votes.into_iter().filter(|v| v.1 >= need).max_by_key(|v| v.1) {
                let len = fs::metadata(&path).map_or(0, |m| m.len());
                let pos = len.saturating_sub(256 * 1024);
                let mut state = catch_up(&path);
                state.lost_at = None; // Whatever ended before we looked is old news.
                self.tails.entry(pid).or_insert(Tail { path, state, known: len, pos, partial: Vec::new(), last: None });
            }
        }
    }

    fn follow(&mut self, pid: u32, t: &mut Tail, o: &Options, offset: i32) -> bool {
        const MAX: u64 = 1 << 20;
        let Ok(mut f) = File::open(&t.path) else { return false };
        let end = f.seek(SeekFrom::End(0)).unwrap_or(0);
        if end <= t.pos {
            return false;
        }
        if end - t.pos > MAX * 4 {
            t.pos = end - MAX; // Hopelessly behind: jump to what's recent.
            t.partial.clear();
        }
        let mut b = std::mem::take(&mut t.partial);
        if f.seek(SeekFrom::Start(t.pos)).is_err() {
            return false;
        }
        t.pos += f.take(MAX).read_to_end(&mut b).unwrap_or(0) as u64;
        let whole = b.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
        t.partial = b.split_off(whole);
        if t.partial.len() > MAX as usize {
            t.partial.clear();
        }
        let mut changed = false;
        let mut at = t.pos - t.partial.len() as u64 - b.len() as u64;
        for raw in b.split_inclusive(|c| *c == b'\n') {
            at += raw.len() as u64;
            let raw = String::from_utf8_lossy(raw);
            let parsed = parse(raw.trim_end());
            if at > t.known {
                changed |= t.state.take(&parsed);
            }
            let (time, level, text) = match parsed {
                Parsed::Message(time, level, text) => {
                    let on = if level == Level::Print { o.output } else { o.errors };
                    t.last = on.then(|| (to_local(time, offset), level));
                    if !on {
                        continue;
                    }
                    (to_local(time, offset), level, text)
                }
                Parsed::More(text) => match &t.last {
                    Some((time, level)) if !text.trim().is_empty() => (time.clone(), *level, text),
                    _ => continue,
                },
                Parsed::Join(..) => {
                    t.last = None;
                    if o.clear_on_teleport {
                        self.lines.retain(|l| l.pid != pid || matches!(l.level, Level::Opened | Level::Closed));
                        changed = true;
                    }
                    continue;
                }
                _ => {
                    t.last = None;
                    continue;
                }
            };
            let text = text.chars().take(2000).map(|c| if c.is_control() { ' ' } else { c }).collect();
            self.lines.push_back(Line { pid, time, level, text });
            changed = true;
        }
        changed
    }
}

/// Streamer mode: hides long ids, IP addresses and the Windows user name.
pub fn mask(text: &str, user: &str) -> String {
    let named = if user.len() > 1 { text.replace(&format!("\\{user}"), "\\*****") } else { text.to_string() };
    let mut out = String::new();
    let mut run = String::new();
    for c in named.chars().chain(Some('\0')) {
        if c.is_ascii_digit() || (c == '.' && !run.is_empty()) {
            run.push(c);
            continue;
        }
        let core = run.trim_end_matches('.');
        let ip = core.split('.').count() == 4 && core.split('.').all(|p| (1..=3).contains(&p.len()));
        if ip || (!core.contains('.') && core.len() >= 6) {
            out += "*****";
            out += &run[core.len()..];
        } else {
            out += &run;
        }
        run.clear();
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing() {
        let l = "2026-12-23T22:53:22.240Z,4596.240234,383c,6,Info [FLog::CreatorOutput] talent received";
        assert_eq!(parse(l), Parsed::Message("22:53:22", Level::Print, "talent received"));
        assert_eq!(header(l).unwrap().1, "383c");
        assert_eq!(parse("2026-12-23T22:53:23.784Z,4597.7,3838,6,Warning [FLog::CreatorWarning] Warning: uh oh"), Parsed::Message("22:53:23", Level::Warn, "uh oh"));
        assert_eq!(parse("2026-12-23T22:53:23.784Z,4597.7,3838,6 [FLog::Error] bad"), Parsed::Message("22:53:23", Level::Error, "bad"));
        assert_eq!(parse("2026-12-23T22:53:23.784Z,4597.7,3838,6 [FLog::Graphics] x"), Parsed::Other);
        assert!(matches!(parse("2026-12-23T22:53:23.784Z,4597.7,3838,6 [FLog::Output] ! Joining game 'x' place 1 at 1.1.1.1"), Parsed::Other | Parsed::Join(..)));
        assert_eq!(parse("[PROGRESSION] Burns enabled? YES"), Parsed::More("[PROGRESSION] Burns enabled? YES"));
        assert_eq!(parse("2026-12-23T22:é"), Parsed::More("2026-12-23T22:é"));
    }

    /// Follows a real running client, read-only: LOMA_TEST_PID=1234 cargo test -- --ignored follow_real --nocapture
    #[test]
    #[ignore]
    fn follow_real() {
        let pid = std::env::var("LOMA_TEST_PID").unwrap().parse().unwrap();
        let mut c = Console::default();
        let t = Instant::now();
        let o = Options { output: true, errors: true, clear_on_teleport: false, scrollback: 500 };
        c.poll(&[(pid, SystemTime::now() - Duration::from_secs(86_400))], &o);
        let n = |l| c.lines.iter().filter(|x| x.level == l).count();
        println!("follows {} in {:?}: {} prints, {} warnings, {} errors", c.follows(pid), t.elapsed(), n(Level::Print), n(Level::Warn), n(Level::Error));
        println!("state {:?}", c.state(pid));
        for e in fs::read_dir(crate::util::local_appdata().join("Roblox\\logs")).unwrap().flatten() {
            let s = catch_up(&e.path());
            if s.user > 0 {
                println!("{:?}: {s:?}", e.file_name());
            }
        }
        assert!(c.follows(pid));
    }

    #[test]
    fn games() {
        let l = |tag: &str, text: &str| format!("2026-12-24T04:11:30.000Z,31.0,1fec,6 [{tag}] {text}");
        let run = |lines: &[String]| {
            let mut s = State::default();
            lines.iter().for_each(|x| { s.take(&parse(x)); });
            s
        };
        let join = l("FLog::Output", "! Joining game 'fba4acaa-ab18-4e37-a9ad-000c9c63bdfe' place 4111023553 at 10.0.0.1");
        let load = l("FLog::GameJoinLoadTime", "Report game_join_loadtime: placeid:4111023553, join_time:0.58, universeid:1359573625, referral_page:Home, userid:123456");
        let net = |t: &str| l("FLog::Network", t);
        let leave = l("FLog::SingleSurfaceApp", "leaveUGCGameInternal");
        let on = run(&[join.clone(), load.clone()]);
        assert_eq!(on.game, Some(Game { place: 4111023553, job: "fba4acaa-ab18-4e37-a9ad-000c9c63bdfe".into(), universe: 1359573625 }));
        assert_eq!((on.user, on.lost), (123456, None));
        // Leaving on purpose, in the order Roblox logs it.
        let off = run(&[join.clone(), load.clone(), leave, net("Client:Disconnect"), net("Sending disconnect with reason: 285"), net("Connection lost"), net("Disconnection Notification. Reason: 285")]);
        assert_eq!((off.game, off.lost, off.user), (None, None, 123456));
        // A real code replaces the guess, and the first real one stays.
        let lost = |x: &[&str]| run(&[&[join.clone()][..], &x.iter().map(|t| net(t)).collect::<Vec<_>>()].concat()).lost;
        assert_eq!(lost(&["Connection lost"]), Some(277));
        assert_eq!(lost(&["Connection lost", "Disconnection Notification. Reason: 267", "Sending disconnect with reason: 277"]), Some(267));
        assert_eq!(lost(&["Sending disconnect with reason: 288"]), Some(288));
        let hop = l("FLog::UgcExperienceController", "UgcExperienceController: doTeleport: joinScriptUrl x");
        assert_eq!(run(&[join.clone(), hop, net("Connection lost")]).lost, None);
        assert_eq!(run(&[l("FLog::CreatorOutput", "! Joining game 'aa' place 5 at 1"), net("Connection lost")]), State::default(), "a game can't fake it");
        assert_eq!(run(&[l("FLog::Output", "! Joining game 'x&y=1' place 5 at 1")]).game, None);
    }

    #[test]
    fn time_and_mask() {
        assert_eq!(to_local("23:30:05", 60), "00:30:05");
        assert_eq!(to_local("01:00:00", 1440 - 300), "20:00:00");
        assert_eq!(mask("id 123456789 at 10.0.0.12. took 1.5 s, 42", "bob"), "id ***** at *****. took 1.5 s, 42");
        assert_eq!(mask("C:\\Users\\bob\\x", "bob"), "C:\\Users\\*****\\x");
    }
}
