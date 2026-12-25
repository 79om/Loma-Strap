//! Frame rate limit for the clients we start. Roblox has one setting for all clients and reads it only while
//! starting, so it is changed for that moment and then put back exactly as it was, read-only mark included.
use crate::util::data_dir;
use std::{fs, path::{Path, PathBuf}, sync::Mutex};

struct Held {
    file: PathBuf,
    /// The user's own file, byte for byte.
    was: Vec<u8>,
    locked: bool,
    limit: u32,
}
static HELD: Mutex<Option<Held>> = Mutex::new(None);

/// Notes on disk while the setting is changed, in case we are ended before putting it back.
fn note() -> PathBuf {
    data_dir().join("roblox-settings.restore")
}

/// Roblox's current settings file; the number in its name goes up over the years.
fn file() -> Option<PathBuf> {
    let dir = if cfg!(feature = "mock") { data_dir() } else { crate::util::local_appdata().join("Roblox") };
    let number = |p: &Path| p.file_name()?.to_str()?.strip_prefix("GlobalBasicSettings_")?.strip_suffix(".xml")?.parse::<u32>().ok();
    fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter_map(|p| Some((number(&p)?, p))).max().map(|x| x.1)
}

/// Where the number sits in the file.
fn spot(b: &[u8]) -> Option<(usize, usize)> {
    const KEY: &[u8] = b"name=\"FramerateCap\">";
    let from = b.windows(KEY.len()).position(|w| w == KEY)? + KEY.len();
    let len = b[from..].iter().position(|c| *c == b'<')?;
    (len > 0 && b[from..from + len].iter().all(|c| c.is_ascii_digit() || *c == b'-')).then_some((from, from + len))
}

fn with_limit(b: &[u8], n: u32) -> Option<Vec<u8>> {
    let (a, z) = spot(b)?;
    Some([&b[..a], n.to_string().as_bytes(), &b[z..]].concat())
}

fn lock(p: &Path, on: bool) -> std::io::Result<()> {
    let mut m = fs::metadata(p)?.permissions();
    m.set_readonly(on);
    fs::set_permissions(p, m)
}

/// Sets the limit for the client about to start. Call `restore` once it's up.
pub fn hold(limit: u32) -> Result<(), String> {
    let mut held = HELD.lock().unwrap();
    if held.as_ref().is_some_and(|h| h.limit == limit) {
        return Ok(()); // Still in place from the client before.
    }
    put_back(&mut held);
    if held.is_none() && note().exists() {
        *held = noted();
        put_back(&mut held);
    }
    if held.is_some() {
        // Ours would be taken for the user's own.
        return Err("Roblox's settings file is busy, so the FPS limit wasn't used this time.".into());
    }
    let fail = |e: std::io::Error| format!("Couldn't set the FPS limit: {e}");
    let Some(file) = file() else { return Ok(()) }; // Roblox hasn't run here yet.
    let was = fs::read(&file).map_err(fail)?;
    let Some(new) = with_limit(&was, limit).filter(|n| *n != was) else { return Ok(()) };
    if let Some((a, z)) = spot(&was) {
        let _ = fs::create_dir_all(data_dir()).and_then(|_| fs::write(own(), &was[a..z]));
    }
    let locked = fs::metadata(&file).map_err(fail)?.permissions().readonly();
    let head = format!("{}\n{}\n", locked as u8, file.display());
    fs::create_dir_all(data_dir()).and_then(|_| fs::write(note(), [head.as_bytes(), &was].concat())).map_err(fail)?;
    *held = Some(Held { file: file.clone(), was, locked, limit });
    lock(&file, false).and_then(|_| fs::write(&file, new)).map_err(|e| {
        put_back(&mut held);
        fail(e)
    })
}

pub fn restore() {
    put_back(&mut HELD.lock().unwrap());
}

fn put_back(held: &mut Option<Held>) {
    let Some(h) = held else { return };
    // Anything Roblox itself saved meanwhile stays, unless the file is meant to be locked.
    let now = fs::read(&h.file).unwrap_or_default();
    let ours = spot(&h.was).map(|(a, z)| h.was[a..z].to_vec());
    let merged = spot(&now).zip(ours).filter(|_| !h.locked).map(|((a, z), v)| [&now[..a], &v[..], &now[z..]].concat());
    let _ = lock(&h.file, false);
    if fs::write(&h.file, merged.as_ref().unwrap_or(&h.was)).is_ok() {
        let _ = lock(&h.file, h.locked);
        *held = None; // Otherwise it stays held, to be tried again.
        let _ = fs::remove_file(note());
    }
}

/// Finishes what an earlier run couldn't.
pub fn recover() {
    let mut held = HELD.lock().unwrap();
    *held = noted();
    put_back(&mut held);
}

fn noted() -> Option<Held> {
    let b = fs::read(note()).ok()?;
    let mut parts = b.splitn(3, |c| *c == b'\n');
    let (locked, file, was) = (parts.next()?, parts.next()?, parts.next()?);
    Some(Held { file: String::from_utf8_lossy(file).into_owned().into(), was: was.to_vec(), locked: locked == b"1", limit: 0 })
}

/// The user's own limit, as it was before we last changed it.
fn own() -> PathBuf {
    data_dir().join("own-fps.txt")
}

/// A client that ran with our limit may write it back when it saves its settings on closing.
pub fn undo_saved(limit: u32) {
    let held = HELD.lock().unwrap();
    let (Some(file), Ok(mine)) = (file(), fs::read(own())) else { return };
    let Ok(now) = fs::read(&file) else { return };
    let Some((a, z)) = spot(&now) else { return };
    if held.is_none() && limit > 0 && now[a..z] == *limit.to_string().as_bytes() && now[a..z] != mine[..] {
        // A read-only file fails here, and Roblox couldn't have changed that one either.
        let _ = fs::write(&file, [&now[..a], &mine[..], &now[z..]].concat());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_only_the_number() {
        let x = |n: &str| format!("<a>\r\n<int name=\"FramerateCap\">{n}</int><int name=\"Other\">240</int>\n").into_bytes();
        assert_eq!(with_limit(&x("240"), 30), Some(x("30")));
        assert_eq!(with_limit(&x("-1"), 60), Some(x("60")));
        assert_eq!(with_limit(&x(""), 60), None);
        assert_eq!(with_limit(b"<int name=\"FramerateCapX\">5</int>", 60), None);
    }
}
