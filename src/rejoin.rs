//! Getting a client back into its game after a crash or a lost connection: what counts, and the steps.
use std::time::{Duration, Instant};

const fn secs(real: u64, mock: u64) -> Duration {
    Duration::from_secs(if cfg!(feature = "mock") { mock } else { real })
}
/// Lets the last log lines arrive, and a short network hiccup pass.
pub const PAUSE: Duration = secs(5, 2);
/// A fresh client needs this long to sign in before it takes a link.
pub const SETTLE: Duration = secs(12, 2);
/// Longest wait for the game after sending the link.
pub const JOIN: Duration = secs(45, 5);
/// Between checks while the internet is down, and how many before giving up: about half an hour.
pub const AGAIN: Duration = secs(10, 1);
pub const ASKS: u32 = 180;
/// Give up on an account that drops this often within the window.
pub const MOST: usize = 3;
pub const WINDOW: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verdict {
    SameServer,
    /// That server is gone; any other will do.
    AnyServer,
    /// Being put back would be wrong or pointless.
    No,
}

/// Judges Roblox's `Enum.ConnectionError` codes. Anything unknown is left to the player.
pub fn judge(code: u32) -> Verdict {
    match code {
        256 | 260..=262 | 266 | 277 | 279 | 284 | 290 | 296..=298 | 1024..=1030 => Verdict::SameServer,
        274 | 275 | 288 | 289 => Verdict::AnyServer,
        _ => Verdict::No,
    }
}

pub fn reason(code: u32) -> String {
    let t = match code {
        264 | 265 => "this account joined from somewhere else",
        267 => "kicked by the game",
        278 => "idle for 20 minutes",
        274 | 275 | 288 => "the server shut down",
        289 => "the server ran out of memory",
        5 | 281 | 282 | 287 | 309 | 600 | 601 => "not allowed in this game",
        256 | 260..=262 | 266 | 277 | 279 | 284 | 290 | 296..=298 | 1024..=1030 => "connection lost",
        _ => return format!("Roblox code {code}"),
    };
    format!("{t} ({code})")
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    Wait(Instant),
    /// Finding out whether Roblox can be reached.
    Asking,
    /// Good to go once no other rejoin is under way.
    Ready,
    /// Waiting for the old client to be really gone: Roblox takes a moment, and an account can't be in twice.
    Closing(Instant),
    Starting,
    Loading(Instant),
    Joining(Instant),
}

pub struct Rejoin {
    pub id: u32,
    pub name: String,
    pub user: u64,
    pub number: u32,
    pub background: bool,
    /// 0 when it was on the home screen.
    pub place: u64,
    /// Server to go back to; empty for any.
    pub job: String,
    pub universe: u64,
    /// The disconnected client, then the one that replaces it.
    pub pid: u32,
    /// The old client is still open, showing the error.
    pub open: bool,
    pub retried: bool,
    /// The user pressed Restart.
    pub manual: bool,
    /// Times Roblox couldn't be reached.
    pub offline: u32,
    pub stage: Stage,
}

impl Rejoin {
    pub fn link(&self) -> String {
        let mut l = format!("roblox://experiences/start?placeId={}", self.place);
        if !self.job.is_empty() {
            l += &format!("&gameInstanceId={}", self.job);
        }
        l
    }
}

/// Whether Roblox answers at all.
pub fn online() -> bool {
    if cfg!(feature = "mock") {
        return !crate::util::data_dir().join("offline").exists();
    }
    crate::net::get("users.roblox.com", "/v1/users/1", 1024, |_| ()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy() {
        for c in [266, 277, 279, 1026] {
            assert_eq!(judge(c), Verdict::SameServer);
        }
        assert_eq!(judge(288), Verdict::AnyServer);
        for c in [0, 264, 267, 273, 278, 282, 285, 287, 600, 9999] {
            assert_eq!(judge(c), Verdict::No, "{c}");
        }
        assert_eq!(reason(277), "connection lost (277)");
    }
}
