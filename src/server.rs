//! How full a client's server is, from Roblox's public server list. That list allows three requests a minute
//! and doesn't show every server, so it's asked rarely, one game at a time.
use std::{collections::HashMap, time::{Duration, Instant}};

const fn secs(real: u64, mock: u64) -> Duration {
    Duration::from_secs(if cfg!(feature = "mock") { mock } else { real })
}
const BETWEEN: Duration = secs(25, 1);
const AGAIN: Duration = secs(60, 2);
/// For games whose list didn't have our servers.
const RARELY: Duration = secs(600, 10);
/// Older numbers aren't shown.
const STALE: Duration = secs(240, 60);

pub struct Found {
    pub job: String,
    pub playing: u32,
    pub most: u32,
}

#[derive(Default)]
pub struct Servers {
    seen: HashMap<String, (u32, u32, Instant)>,
    /// Per place: when it was asked last, and how often in a row without finding ours.
    asked: HashMap<u64, (Instant, u32)>,
    last: Option<Instant>,
}

impl Servers {
    /// Players in and room of a server.
    pub fn get(&self, job: &str) -> Option<(u32, u32)> {
        self.seen.get(job).filter(|s| s.2.elapsed() < STALE).map(|s| (s.0, s.1))
    }

    /// The place to ask about now, if any, and whether to start with its emptiest servers this time.
    pub fn due(&mut self, places: impl Iterator<Item = u64>) -> Option<(u64, bool)> {
        if self.last.is_some_and(|t| t.elapsed() < BETWEEN) {
            return None;
        }
        let ripe = |p: &u64| self.asked.get(p).is_none_or(|(t, n)| t.elapsed() > if *n < 2 { AGAIN } else { RARELY });
        let place = places.filter(ripe).max_by_key(|p| self.asked.get(p).map_or(Duration::MAX, |a| a.0.elapsed()))?;
        let now = Instant::now();
        self.last = Some(now);
        let a = self.asked.entry(place).or_insert((now, 0));
        a.0 = now;
        a.1 += 1;
        Some((place, a.1 % 2 == 0))
    }

    /// Keeps what's about our servers; `ours` are the ones clients are in.
    pub fn take(&mut self, place: u64, found: Vec<Found>, ours: &[&str]) {
        self.seen.retain(|j, _| ours.contains(&j.as_str()));
        for f in found.into_iter().filter(|f| ours.contains(&f.job.as_str())) {
            self.seen.insert(f.job, (f.playing, f.most, Instant::now()));
            if let Some(a) = self.asked.get_mut(&place) {
                a.1 = 0;
            }
        }
    }
}

/// Sends nothing but the place's ID.
pub fn look_up(place: u64, emptiest: bool) -> Vec<Found> {
    let text = if cfg!(feature = "mock") {
        std::fs::read(crate::util::data_dir().join("servers.json")).unwrap_or_default()
    } else {
        let order = if emptiest { "Asc" } else { "Desc" };
        crate::net::get("games.roblox.com", &format!("/v1/games/{place}/servers/Public?limit=100&sortOrder={order}"), 64 << 10, |_| ()).unwrap_or_default()
    };
    parse(&text)
}

fn parse(b: &[u8]) -> Vec<Found> {
    let v: serde_json::Value = serde_json::from_slice(b).unwrap_or_default();
    let one = |s: &serde_json::Value| Some(Found { job: s["id"].as_str()?.into(), playing: s["playing"].as_u64()? as u32, most: s["maxPlayers"].as_u64()? as u32 });
    v["data"].as_array().into_iter().flatten().filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_sparingly() {
        let mut s = Servers::default();
        assert_eq!(s.due([7, 8].into_iter()).map(|d| d.1), Some(false));
        assert_eq!(s.due([7, 8].into_iter()), None, "not twice in a row");
        s.last = None;
        assert!(s.due([7, 8].into_iter()).is_some(), "the other one");
        s.last = None;
        assert_eq!(s.due([7, 8].into_iter()), None);
        assert_eq!(s.due(std::iter::empty()), None);
    }

    #[test]
    fn keeps_only_ours() {
        let mut s = Servers::default();
        let list = || parse(br#"{"data":[{"id":"a","playing":3,"maxPlayers":30},{"id":"b","playing":28,"maxPlayers":30},{"id":"c","maxPlayers":30}]}"#);
        assert_eq!(list().len(), 2);
        s.take(1, list(), &["b", "x"]);
        assert_eq!((s.get("a"), s.get("b"), s.seen.len()), (None, Some((28, 30)), 1));
        s.take(1, list(), &["x"]);
        assert_eq!(s.get("b"), None);
        assert!(parse(b"nope").is_empty());
    }

    #[test]
    #[ignore]
    fn real_list() {
        assert!(!look_up(4111023553, false).is_empty());
    }
}
