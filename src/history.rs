//! Past play sessions: which account played which game, when, for how long and how it ended.
use serde_json::{json, Value};
use std::{fs, io, io::Write, path::{Path, PathBuf}, ptr::null, time::{SystemTime, UNIX_EPOCH}};
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::Time::{SystemTimeToTzSpecificLocalTime, TIME_ZONE_INFORMATION}};

const KEEP: usize = 500;
/// Shorter sessions are joins that didn't work out.
const SHORTEST: u64 = if cfg!(feature = "mock") { 0 } else { 5 };
/// Windows reuses process IDs, so an old entry isn't picked up again forever.
const RESUME: u64 = 12 * 3600;
const DAY: u64 = 86400;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub account: String,
    pub game: String,
    pub pid: u32,
    /// Server ID.
    pub job: String,
    pub start: u64,
    /// Unix seconds; 0 while playing.
    pub end: u64,
    /// Empty: still running when LomaStrap closed.
    pub how: String,
    /// A crash or lost connection.
    pub bad: bool,
}

#[derive(Default)]
pub struct History {
    /// Finished, oldest first.
    pub list: Vec<Entry>,
    /// Being played now.
    pub open: Vec<Entry>,
}

/// What a step did: `event` when a session started or ended, `list` when the file is out of date.
#[derive(Default, Debug, PartialEq)]
struct Did {
    event: bool,
    list: bool,
}

fn file() -> PathBuf {
    crate::util::data_dir().join("history.json")
}

impl History {
    pub fn load() -> Self {
        Self { list: read(&file()), open: vec![] }
    }

    /// Called about once a second per living client. Returns true if a session started or ended.
    pub fn track(&mut self, pid: u32, account: &str, game: Option<(&str, &str)>) -> bool {
        let did = self.track_at(pid, account, game, now());
        self.finish(did)
    }

    /// Ends this client's session if it has one.
    pub fn end(&mut self, pid: u32, how: &str, bad: bool) -> bool {
        let did = self.end_at(pid, how, bad, now());
        self.finish(did)
    }

    /// LomaStrap is exiting while clients keep running.
    pub fn suspend(&mut self) {
        let did = self.suspend_at(now());
        self.finish(did);
    }

    /// Forgets finished sessions.
    pub fn clear(&mut self) {
        self.list.clear();
        self.finish(Did { event: false, list: true });
    }

    /// A failed save isn't worth bothering anyone: the next one writes everything again.
    fn finish(&self, did: Did) -> bool {
        if did.list {
            let _ = write(&file(), &self.list);
        }
        did.event
    }

    fn track_at(&mut self, pid: u32, account: &str, game: Option<(&str, &str)>, now: u64) -> Did {
        let at = self.open.iter().position(|e| e.pid == pid);
        let Some((job, name)) = game else {
            return at.map_or(Did::default(), |i| self.close(i, "Left", false, now));
        };
        if let Some(e) = at.map(|i| &mut self.open[i]).filter(|e| e.job == job) {
            e.fill(account, name);
            return Did::default();
        }
        let ended = at.is_some_and(|i| self.close(i, "Switched server", false, now).list);
        let old = self.list.iter().rposition(|e| e.how.is_empty() && e.pid == pid && e.job == job && now.saturating_sub(e.end) <= RESUME);
        let mut e = match old {
            Some(i) => Entry { end: 0, ..self.list.remove(i) },
            None => Entry { account: String::new(), game: String::new(), pid, job: job.into(), start: now, end: 0, how: String::new(), bad: false },
        };
        e.fill(account, name);
        self.open.push(e);
        Did { event: true, list: ended || old.is_some() }
    }

    fn end_at(&mut self, pid: u32, how: &str, bad: bool, now: u64) -> Did {
        self.open.iter().position(|e| e.pid == pid).map_or(Did::default(), |i| self.close(i, how, bad, now))
    }

    fn suspend_at(&mut self, now: u64) -> Did {
        let mut did = Did::default();
        while !self.open.is_empty() {
            let d = self.close(0, "", false, now);
            did = Did { event: true, list: did.list || d.list };
        }
        did
    }

    fn close(&mut self, i: usize, how: &str, bad: bool, now: u64) -> Did {
        let mut e = self.open.remove(i);
        // The clock may have been set back meanwhile.
        (e.end, e.how, e.bad) = (now.max(e.start), tidy(how, 60), bad);
        let list = e.end - e.start >= SHORTEST;
        if list {
            self.list.push(e);
            trim(&mut self.list);
        }
        Did { event: true, list }
    }
}

impl Entry {
    /// Names often arrive a little after the session started.
    fn fill(&mut self, account: &str, game: &str) {
        if self.account.is_empty() && !account.is_empty() {
            self.account = tidy(account, 30);
        }
        if self.game.is_empty() && !game.is_empty() {
            self.game = tidy(game, 60);
        }
    }

    fn to_json(&self) -> Value {
        json!({ "account": self.account, "game": self.game, "pid": self.pid, "job": self.job, "start": self.start, "end": self.end, "how": self.how, "bad": self.bad })
    }

    /// Only the times are a must.
    fn from_json(v: &Value) -> Option<Self> {
        let s = |k: &str, n| tidy(v[k].as_str().unwrap_or(""), n);
        let (start, end) = (v["start"].as_u64()?, v["end"].as_u64()?);
        let pid = v["pid"].as_u64().and_then(|p| p.try_into().ok()).unwrap_or(0);
        let e = Self { account: s("account", 30), game: s("game", 60), pid, job: s("job", 64), start, end, how: s("how", 60), bad: v["bad"].as_bool().unwrap_or(false) };
        (start > 0 && end >= start).then_some(e)
    }
}

fn tidy(s: &str, most: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(most).collect::<String>().trim().to_string()
}

fn trim(list: &mut Vec<Entry>) {
    list.drain(..list.len().saturating_sub(KEEP));
}

/// One entry per line, so a damaged file loses only the damaged lines.
fn show(list: &[Entry]) -> String {
    format!("[\n{}\n]\n", list.iter().map(|e| e.to_json().to_string()).collect::<Vec<_>>().join(",\n"))
}

fn parse(text: &str) -> Vec<Entry> {
    let mut list: Vec<_> = match serde_json::from_str::<Value>(text) {
        Ok(v) => v.as_array().into_iter().flatten().filter_map(Entry::from_json).collect(),
        Err(_) => text.lines().filter_map(|l| Entry::from_json(&serde_json::from_str(l.trim().trim_end_matches(',')).ok()?)).collect(),
    };
    trim(&mut list);
    list
}

fn read(path: &Path) -> Vec<Entry> {
    fs::read(path).map_or(vec![], |b| parse(&String::from_utf8_lossy(&b)))
}

/// Goes through a second file, so a crash midway leaves the old history in place.
fn write(path: &Path, list: &[Entry]) -> io::Result<()> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    let temp = path.with_extension("json.tmp");
    let mut f = fs::File::create(&temp)?;
    f.write_all(show(list).as_bytes())?;
    f.sync_all()?;
    drop(f);
    fs::rename(&temp, path)
}

/// Playtime over the last days, added up over all clients.
#[derive(Default, Debug, PartialEq)]
pub struct Stats {
    /// Day number and seconds, oldest first, days without any included.
    pub days: Vec<(i64, u64)>,
    /// Most played first.
    pub games: Vec<(String, u64)>,
    pub accounts: Vec<(String, u64)>,
    pub total: u64,
}

impl History {
    pub fn stats(&self, days: i64, now: u64) -> Stats {
        stats(self.list.iter().chain(&self.open), days, now, |t| {
            let l = local(t);
            (l.day, (l.hour * 60 + l.minute) as u64 * 60 + t % 60)
        })
    }
}

/// `at` gives the local day of a time and the seconds since its midnight.
fn stats<'a>(list: impl Iterator<Item = &'a Entry>, days: i64, now: u64, at: impl Fn(u64) -> (i64, u64)) -> Stats {
    let first = at(now).0 - days + 1;
    let mut s = Stats { days: (0..days).map(|d| (first + d, 0)).collect(), ..Default::default() };
    let oldest = now.saturating_sub((days as u64 + 1) * DAY);
    let add = |to: &mut Vec<(String, u64)>, name: &str, secs: u64| match to.iter_mut().find(|x| x.0 == name) {
        Some(x) => x.1 += secs,
        None => to.push((name.into(), secs)),
    };
    for e in list {
        let end = if e.end == 0 { now } else { e.end.min(now) };
        // Playing past midnight counts for both days.
        let (mut t, mut sum) = (e.start.max(oldest), 0);
        while t < end {
            let (day, since) = at(t);
            let stop = (t + DAY.saturating_sub(since).max(60)).min(end);
            if let Some(d) = usize::try_from(day - first).ok().and_then(|i| s.days.get_mut(i)) {
                d.1 += stop - t;
                sum += stop - t;
            }
            t = stop;
        }
        if sum > 0 {
            s.total += sum;
            add(&mut s.games, &e.game, sum);
            add(&mut s.accounts, &e.account, sum);
        }
    }
    s.games.sort_by_key(|x| std::cmp::Reverse(x.1));
    s.accounts.sort_by_key(|x| std::cmp::Reverse(x.1));
    s
}

/// "Mon" and "Dec 21"
pub fn short_day(day: i64) -> (String, String) {
    let name = day_name(day, day + 9);
    let (week, rest) = name.split_once(", ").unwrap_or((&name, ""));
    (week.into(), rest.split(',').next().unwrap_or("").into())
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// "<1m", "3m", "1h 12m"
pub fn length(secs: u64) -> String {
    match secs / 60 {
        0 => "<1m".into(),
        m if m < 60 => format!("{m}m"),
        m => format!("{}h {}m", m / 60, m % 60),
    }
}

pub struct Local {
    /// Days since January 1, 1970, local time.
    pub day: i64,
    pub hour: u32,
    pub minute: u32,
}

pub fn local(unix: u64) -> Local {
    local_in(unix, null())
}

/// A null zone is the one Windows is set to.
fn local_in(unix: u64, zone: *const TIME_ZONE_INFORMATION) -> Local {
    // Up to the year 9999: a nonsense time must not overflow anything.
    let unix = unix.min(253_402_300_799);
    let (y, m, d) = date((unix / DAY) as i64);
    let s = unix % DAY;
    let utc = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDayOfWeek: 0, wDay: d as u16, wHour: (s / 3600) as u16, wMinute: (s / 60 % 60) as u16, wSecond: (s % 60) as u16, wMilliseconds: 0 };
    let mut t = utc;
    if unsafe { SystemTimeToTzSpecificLocalTime(zone, &utc, &mut t) } == 0 {
        t = utc;
    }
    Local { day: day_number(t.wYear as i64, t.wMonth as i64, t.wDay as i64), hour: t.wHour as u32, minute: t.wMinute as u32 }
}

/// Year, month and day of a day number. Counts in 400-year cycles of years that start in March, which puts leap days last.
fn date(day: i64) -> (i64, i64, i64) {
    let z = day + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (era * 400 + yoe + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1)
}

/// The reverse of `date`.
fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let y = y - (m <= 2) as i64;
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    y.div_euclid(400) * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// "Today", "Yesterday" or "Mon, Dec 21", with the year if it isn't this one.
pub fn day_name(day: i64, today: i64) -> String {
    match today - day {
        0 => return "Today".into(),
        1 => return "Yesterday".into(),
        _ => {}
    }
    let (y, m, d) = date(day);
    // Day 0 was a Thursday.
    let week = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize];
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][m as usize - 1];
    let year = if y == date(today).0 { String::new() } else { format!(", {y}") };
    format!("{week}, {month} {d}{year}")
}

/// "14:05"
pub fn clock(l: &Local) -> String {
    format!("{:02}:{:02}", l.hour, l.minute)
}

// Only the `_at` functions and explicit paths in here: the others use the real data folder.
#[cfg(test)]
mod tests {
    use super::*;

    const T: u64 = 1_800_000_000;
    const EVENT: Did = Did { event: true, list: false };
    const BOTH: Did = Did { event: true, list: true };
    const NOTHING: Did = Did { event: false, list: false };

    fn entry(pid: u32, start: u64, end: u64, how: &str) -> Entry {
        Entry { account: "Some_One".into(), game: "Game".into(), pid, job: "a".into(), start, end, how: how.into(), bad: false }
    }

    #[test]
    fn start_and_leave() {
        let mut h = History::default();
        assert_eq!(h.track_at(1, "Some_One", None, T), NOTHING);
        assert_eq!(h.track_at(1, "Some_One", Some(("a", "Game")), T), EVENT);
        assert_eq!(h.track_at(1, "Some_One", Some(("a", "Game")), T + 50), NOTHING);
        assert_eq!(h.open, [entry(1, T, 0, "")]);
        assert_eq!(h.track_at(1, "Some_One", None, T + 100), BOTH);
        assert_eq!((h.list.as_slice(), h.open.len()), ([entry(1, T, T + 100, "Left")].as_slice(), 0));
        assert_eq!(h.end_at(1, "Crashed", true, T + 101), NOTHING);
        h.track_at(1, "", Some(("a", "")), T + 200);
        h.track_at(2, "", Some(("a", "")), T + 200);
        assert_eq!(h.end_at(1, "Crashed", true, T + 300), BOTH);
        assert_eq!((h.list[1].how.as_str(), h.list[1].bad, h.open[0].pid), ("Crashed", true, 2));
        h.end_at(2, "Closed", false, T);
        assert!(h.list.iter().all(|e| e.end >= e.start), "clock set back");
    }

    #[test]
    fn switching_server() {
        let mut h = History::default();
        h.track_at(1, "Some_One", Some(("a", "Game")), T);
        assert_eq!(h.track_at(1, "Some_One", Some(("b", "Other")), T + 60), BOTH);
        assert_eq!(h.list, [entry(1, T, T + 60, "Switched server")]);
        assert_eq!((h.open.len(), h.open[0].job.as_str(), h.open[0].game.as_str(), h.open[0].start), (1, "b", "Other", T + 60));
    }

    #[test]
    fn late_names() {
        let mut h = History::default();
        h.track_at(1, "", Some(("a", "")), T);
        assert_eq!(h.track_at(1, "", Some(("a", "Game")), T + 1), NOTHING);
        h.track_at(1, "Some_One", Some(("a", "")), T + 2);
        h.track_at(1, "", Some(("a", "")), T + 3);
        assert_eq!(h.open, [entry(1, T, 0, "")]);
    }

    #[test]
    fn short_sessions() {
        let mut h = History::default();
        h.track_at(1, "", Some(("a", "")), T);
        let did = h.track_at(1, "", None, T + 4);
        assert_eq!((did.event, did.list, h.list.len()), (true, SHORTEST == 0, (SHORTEST == 0) as usize));
        h.list.clear();
        h.track_at(1, "", Some(("a", "")), T);
        h.track_at(1, "", None, T + 5);
        assert_eq!(h.list.len(), 1);
    }

    #[test]
    fn keeps_the_newest() {
        let mut h = History::default();
        for i in 0..KEEP as u64 + 3 {
            h.track_at(1, "", Some(("a", "")), T + i * 100);
            h.track_at(1, "", None, T + i * 100 + 50);
        }
        assert_eq!((h.list.len(), h.list[0].start), (KEEP, T + 300));
        let many: Vec<_> = (0..KEEP as u64 + 2).map(|i| entry(1, T + i, T + i, "Left")).collect();
        assert_eq!(parse(&show(&many)), many[2..]);
    }

    #[test]
    fn suspend_and_resume() {
        let mut h = History::default();
        assert_eq!(h.suspend_at(T), NOTHING);
        h.track_at(1, "Some_One", Some(("a", "Game")), T);
        h.track_at(2, "Some_One", Some(("a", "Game")), T);
        assert_eq!(h.suspend_at(T + 60), BOTH);
        assert_eq!((h.list.as_slice(), h.open.len()), ([entry(1, T, T + 60, ""), entry(2, T, T + 60, "")].as_slice(), 0));

        let mut h = History { list: parse(&show(&h.list)), open: vec![] };
        assert_eq!(h.track_at(1, "", Some(("a", "")), T + 60 + RESUME), BOTH);
        assert_eq!((h.open.as_slice(), h.list.as_slice()), ([entry(1, T, 0, "")].as_slice(), [entry(2, T, T + 60, "")].as_slice()));
        assert_eq!(h.track_at(2, "", Some(("a", "")), T + 61 + RESUME), EVENT, "too long ago");
        assert_eq!((h.open[1].start, h.list.len()), (T + 61 + RESUME, 1));

        for (pid, job, how) in [(1, "b", ""), (3, "a", ""), (1, "a", "Left")] {
            let mut h = History { list: vec![entry(1, T, T + 60, how)], open: vec![] };
            assert_eq!(h.track_at(pid, "", Some((job, "")), T + 70), EVENT);
            assert_eq!((h.open[0].start, h.list.len()), (T + 70, 1));
        }
    }

    #[test]
    fn damaged() {
        for t in ["", "null", "{}", "[", "5", "[1, null, \"x\", [], {}]", "\u{fffd}\0"] {
            assert_eq!(parse(t), [], "{t}");
        }
        let two = [entry(1, T, T + 60, "Left"), entry(2, T, T + 90, "")];
        let whole = show(&two);
        assert_eq!(parse(&whole), two);
        assert_eq!(parse(&whole[..whole.len() - 20]), two[..1], "cut off");
        assert_eq!(parse(&whole.replacen("[\n", "[\n{\"start\": oops},\n", 1)), two);

        let v = json!([
            { "start": 9, "end": 5 }, { "start": -1, "end": 5 }, { "start": "1", "end": 5 }, { "end": 5 }, { "start": 0, "end": 5 },
            { "start": 5, "end": 9, "pid": 1u64 << 40, "account": "a\n".repeat(50), "game": "é".repeat(99), "how": "h".repeat(99), "job": 7, "bad": "yes" },
        ]);
        let list = parse(&v.to_string());
        assert_eq!(list, [Entry { account: "a".repeat(30), game: "é".repeat(60), pid: 0, job: String::new(), start: 5, end: 9, how: "h".repeat(60), bad: false }]);
    }

    #[test]
    fn on_disk() {
        let dir = std::env::temp_dir().join(format!("loma-history-{}", std::process::id()));
        let path = dir.join("history.json");
        assert_eq!(read(&path), []);
        for list in [vec![entry(1, T, T + 60, "Left")], vec![entry(2, T, T + 90, "")], vec![]] {
            write(&path, &list).unwrap();
            assert_eq!(read(&path), list);
        }
        fs::write(&path, [b"[\n\xff\xfe,\n", show(&[entry(1, T, T, "Left")])[2..].as_bytes()].concat()).unwrap();
        assert_eq!(read(&path).len(), 1);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no temp file left");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lengths() {
        for (s, t) in [(0, "<1m"), (59, "<1m"), (60, "1m"), (239, "3m"), (3599, "59m"), (3600, "1h 0m"), (4320, "1h 12m"), (93_900, "26h 5m")] {
            assert_eq!(length(s), t);
        }
    }

    #[test]
    fn days() {
        assert_eq!((date(0), day_number(1970, 1, 1), day_number(2000, 2, 29)), ((1970, 1, 1), 0, 11_016));
        for d in -800_000..800_000 {
            let (y, m, n) = date(d);
            assert_eq!(day_number(y, m, n), d);
        }
        let n = |y, m, d, today| day_name(day_number(y, m, d), today);
        let today = day_number(2026, 12, 24);
        assert_eq!((n(2026, 12, 24, today), n(2026, 12, 23, today)), ("Today".into(), "Yesterday".into()));
        assert_eq!((n(2026, 12, 21, today), n(2025, 12, 24, today)), ("Mon, Dec 21".into(), "Wed, Dec 24, 2025".into()));
        assert_eq!(n(2026, 12, 25, today), "Fri, Dec 25", "clock set back");
        assert_eq!(n(2024, 2, 29, day_number(2024, 3, 1)), "Yesterday");
        let new_year = day_number(2027, 1, 1);
        assert_eq!((n(2026, 12, 31, new_year), n(2026, 12, 30, new_year)), ("Yesterday".into(), "Wed, Dec 30, 2026".into()));
    }

    /// Central Europe, whatever zone this PC is in.
    #[test]
    fn daylight_saving() {
        let mut z: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        (z.Bias, z.DaylightBias) = (-60, -60);
        // The last (5) Sunday (0) of the month.
        let rule = |m, h| SYSTEMTIME { wYear: 0, wMonth: m, wDayOfWeek: 0, wDay: 5, wHour: h, wMinute: 0, wSecond: 0, wMilliseconds: 0 };
        (z.StandardDate, z.DaylightDate) = (rule(10, 3), rule(3, 2));
        let at = |d: (i64, i64, i64), h: u64, m: u64| {
            let l = local_in(day_number(d.0, d.1, d.2) as u64 * DAY + h * 3600 + m * 60, &z);
            (date(l.day), clock(&l))
        };
        assert_eq!(at((2026, 1, 15), 12, 5), ((2026, 1, 15), "13:05".into()));
        assert_eq!(at((2026, 7, 15), 12, 5), ((2026, 7, 15), "14:05".into()));
        assert_eq!((at((2026, 3, 29), 0, 59).1, at((2026, 3, 29), 1, 0).1), ("01:59".into(), "03:00".into()));
        assert_eq!((at((2026, 10, 25), 0, 59).1, at((2026, 10, 25), 1, 0).1), ("02:59".into(), "02:00".into()));
        assert_eq!(at((2026, 7, 31), 22, 30), ((2026, 8, 1), "00:30".into()));
        assert_eq!(at((2026, 12, 31), 23, 0), ((2027, 1, 1), "00:00".into()));
    }

    /// The zone this PC is in: no more than a day off, and no panic on nonsense.
    #[test]
    fn here() {
        for t in [T, T + DAY / 2, now()] {
            let l = local(t);
            assert!((l.day - (t / DAY) as i64).abs() <= 1 && l.hour < 24 && l.minute < 60);
        }
        assert!((-1..=0).contains(&local(0).day));
        assert!(local(u64::MAX).day > 2_900_000);
    }

    #[test]
    fn playtime() {
        const H: u64 = 3600;
        let e = |account: &str, game: &str, start: u64, end: u64| Entry { account: account.into(), game: game.into(), pid: 1, job: "a".into(), start, end, how: "Left".into(), bad: false };
        let day = |d: u64| d * DAY;
        let now = day(100) + 12 * H;
        let list = [
            e("Old", "Gone", day(50), day(50) + H),
            e("A", "X", day(97) + 23 * H, day(98) + 2 * H), // Past midnight.
            e("B", "Y", day(100), day(100) + 4 * H),
            e("A", "Y", day(100) + 11 * H, 0), // Still playing.
            e("A", "X", day(93), day(94) + H), // Only its last hour is in range.
        ];
        let s = stats(list.iter(), 7, now, |t| ((t / DAY) as i64, t % DAY));
        assert_eq!(s.days, [(94, H), (95, 0), (96, 0), (97, H), (98, 2 * H), (99, 0), (100, 5 * H)]);
        assert_eq!((s.games, s.accounts, s.total), (vec![("Y".into(), 5 * H), ("X".into(), 4 * H)], vec![("A".into(), 5 * H), ("B".into(), 4 * H)], 9 * H));
        assert_eq!(stats([].iter(), 30, now, |t| ((t / DAY) as i64, t % DAY)).days.len(), 30);
        assert_eq!(short_day(4), ("Mon".into(), "Jan 5".into()));
    }
}
