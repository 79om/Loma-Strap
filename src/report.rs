//! What someone can send along when LomaStrap misbehaves. It ends up in public places, so nothing in it may say who they are.
use crate::{console::mask, util::{data_dir, wide}};
use std::{collections::VecDeque, fs, path::PathBuf, ptr::null_mut};
use windows_sys::Win32::System::{Registry::*, SystemInformation::GetLocalTime};

/// Problems kept for a report.
const MOST: usize = 20;

/// The last problems shown, with the time.
#[derive(Default)]
pub struct Problems(VecDeque<String>);
impl Problems {
    pub fn add(&mut self, m: &str) {
        self.0.push_back(format!("{} {m}", time()));
        if self.0.len() > MOST {
            self.0.pop_front();
        }
    }
}

fn time() -> String {
    unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        format!("{:04}-{:02}-{:02} {:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
    }
}

/// `facts` is one line each; `secrets` are names to take out.
pub fn write(facts: &[String], problems: &Problems, crash: Option<&str>, user: &str, secrets: &[String]) -> String {
    let mut t = format!("LomaStrap {}\n{}\n", env!("CARGO_PKG_VERSION"), windows());
    facts.iter().for_each(|f| t += &format!("{f}\n"));
    t += "\nProblems since it started:\n";
    if problems.0.is_empty() {
        t += "none\n";
    }
    problems.0.iter().for_each(|p| t += &format!("{p}\n"));
    if let Some(c) = crash {
        t += &format!("\nLast crash:\n{}\n", c.trim());
    }
    clean(&t, user, secrets)
}

fn clean(text: &str, user: &str, secrets: &[String]) -> String {
    let mut names: Vec<&str> = secrets.iter().map(String::as_str).chain(Some(user)).filter(|s| s.chars().count() > 2).collect();
    names.sort_by_key(|n| std::cmp::Reverse(n.len())); // Or a short name would break up a longer one.
    let mut t = text.to_string();
    for n in names {
        t = without(&t, n);
    }
    mask(&homes(&t), user)
}

/// Hides the folder after `Users` in every path, so even a one-letter Windows name stays out.
fn homes(text: &str) -> String {
    let hay = text.to_ascii_lowercase(); // Keeps every byte in place.
    let (mut out, mut from) = (String::new(), 0);
    while let Some(i) = hay[from..].find("users").map(|i| i + from + 5) {
        let slash = hay[i..].starts_with(['\\', '/']);
        let start = if slash { i + hay[i..].len() - hay[i..].trim_start_matches(['\\', '/']).len() } else { i };
        out += &text[from..start];
        from = start;
        if slash {
            out += "*****";
            from += hay[start..].find(['\\', '/', '"', '\n', ':']).unwrap_or(hay.len() - start);
        }
    }
    out + &text[from..]
}

/// Whole words only: someone called "Roblox" shouldn't make the report unreadable. Any case.
fn without(text: &str, name: &str) -> String {
    let lower = |s: &str| s.chars().map(|c| c.to_ascii_lowercase()).collect::<String>(); // Keeps every byte in place.
    let (hay, needle) = (lower(text), lower(name));
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let (mut out, mut from, mut at) = (String::new(), 0, 0);
    while let Some(i) = hay[at..].find(&needle).map(|i| i + at) {
        let end = i + needle.len();
        if !word(hay[..i].chars().next_back()) && !word(hay[end..].chars().next()) {
            out += &text[from..i];
            out += "*****";
            from = end;
        }
        at = end;
    }
    out + &text[from..]
}

fn windows() -> String {
    let get = |name: &str| {
        let (mut b, mut n) = ([0u16; 64], 128u32);
        let key = wide("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, null_mut(), b.as_mut_ptr() as _, &mut n) };
        if r == 0 { String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]) } else { "?".into() }
    };
    let build = get("CurrentBuild");
    // Windows 11 still calls itself 10 in there.
    format!("Windows {} {} (build {build})", if build.parse().is_ok_and(|b: u32| b >= 22000) { 11 } else { 10 }, get("DisplayVersion"))
}

// ---- Crashes

fn crash_file() -> PathBuf {
    data_dir().join("crash.txt")
}
fn old_crash_file() -> PathBuf {
    data_dir().join("last-crash.txt")
}

/// Leaves a note when a bug ends the program.
pub fn watch_crashes() {
    std::panic::set_hook(Box::new(|p| {
        let what = p.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        let place = p.location().map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()));
        let what: String = what.chars().take(500).collect();
        let _ = fs::create_dir_all(data_dir()).and_then(|_| fs::write(crash_file(), format!("{} version {} at {place}: {what}\n", time(), env!("CARGO_PKG_VERSION"))));
    }));
}

/// True once after a crash; the note is kept for a report.
pub fn crashed() -> bool {
    fs::rename(crash_file(), old_crash_file()).is_ok()
}
pub fn last_crash() -> Option<String> {
    fs::read_to_string(old_crash_file()).ok().filter(|t| !t.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_nothing_about_the_user() {
        let mut p = Problems::default();
        p.add("Couldn't read C:\\Users\\bobby\\AppData\\x");
        p.add("My_Alt (1) left, my_alt2 stayed, id 1234567890 at 10.0.0.12");
        let t = write(&["Look: Loma".into()], &p, Some("2026 at src\\main.rs:5: no BOBBY"), "bobby", &["My_Alt".into(), "My_Alt2".into(), "".into(), "s".into()]);
        for s in ["bobby", "BOBBY", "My_Alt", "my_alt", "1234567890", "10.0.0.12"] {
            assert!(!t.contains(s), "{s} in {t}");
        }
        assert!(t.contains("LomaStrap ") && t.contains("Look: Loma") && t.contains("src\\main.rs:5") && t.contains("left"), "{t}");
        assert!(windows().starts_with("Windows 1") && !windows().contains('?'), "{}", windows());
    }

    #[test]
    fn short_windows_names() {
        let mut p = Problems::default();
        p.add("Couldn't read C:\\Users\\c\\x.txt: no. \"c:/users/Al B/y\" C:\\\\Users\\\\c\\\\z");
        let t = write(&[], &p, Some("at C:\\Users\\c"), "c", &[]);
        assert!(t.contains(r"C:\Users\*****\x.txt: no.") && t.contains("\"c:/users/*****/y\"") && t.contains(r"C:\\Users\\*****\\z") && t.contains("at C:\\Users\\*****"), "{t}");
        assert_eq!(homes("users: 3 users"), "users: 3 users");
    }

    #[test]
    fn whole_words() {
        assert_eq!(without("Sam's sample SAM", "sam"), "*****'s sample *****");
        assert_eq!(without("\u{130}stanbul \u{e9}t\u{e9} x", "\u{e9}t\u{e9}"), "\u{130}stanbul ***** x");
        assert_eq!(without("aaaa", "aa"), "aaaa");
    }

    #[test]
    fn keeps_the_newest() {
        let mut p = Problems::default();
        (0..50).for_each(|i| p.add(&format!("n{i}.")));
        assert!(p.0.len() == MOST && p.0[0].ends_with("n30.") && write(&[], &Problems::default(), None, "", &[]).contains("none"));
    }
}
