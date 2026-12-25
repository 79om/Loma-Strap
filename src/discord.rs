//! Alerts to the user's own Discord channel, through a webhook they made there.
use crate::{net, read::Info, util::data_dir};
use serde_json::json;
use std::{fs, path::PathBuf, ptr::{null, null_mut}, time::Duration};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

pub const RED: u32 = 0xff5c5c;
pub const GREEN: u32 = 0x35c26b;
pub const YELLOW: u32 = 0xf5b82e;

/// Anyone who has the address can post to the channel, so it's kept encrypted for this Windows account.
#[derive(Default)]
pub struct Webhook {
    url: String,
}

fn file() -> PathBuf {
    data_dir().join("discord.bin")
}

impl Webhook {
    pub fn load() -> Self {
        let url = fs::read(file()).ok().and_then(|b| crypt(&b, false)).and_then(|b| String::from_utf8(b).ok()).filter(|u| split(u).is_some());
        Self { url: url.unwrap_or_default() }
    }

    pub fn set(&self) -> bool {
        !self.url.is_empty()
    }
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Which webhook it is, without giving it away.
    pub fn hint(&self) -> String {
        split(&self.url).and_then(|(_, p)| p.split('/').nth(3).map(|id| format!("Webhook \u{2026}{}", &id[id.len().saturating_sub(4)..]))).unwrap_or_default()
    }

    /// Empty removes it.
    pub fn change(&mut self, url: &str) -> Result<(), String> {
        let url = url.trim();
        if url.is_empty() {
            self.url.clear();
            return fs::remove_file(file()).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }).map_err(|e| format!("Couldn't remove the webhook: {e}"));
        }
        split(url).ok_or("That isn't a Discord webhook. It starts with https://discord.com/api/webhooks/")?;
        let b = crypt(url.as_bytes(), true).ok_or("Windows couldn't encrypt the webhook, so it wasn't saved.")?;
        fs::create_dir_all(data_dir()).and_then(|_| fs::write(file(), b)).map_err(|e| format!("Couldn't save the webhook: {e}"))?;
        self.url = url.into();
        Ok(())
    }

    /// Posts in the background; `done` hears how it went.
    pub fn send(&self, title: &str, text: &str, color: u32, done: impl FnOnce(Result<(), String>) + Send + 'static) {
        let Some((host, path)) = split(&self.url).map(|(h, p)| (h.to_string(), p.to_string())) else { return };
        let body = message(title, text, color);
        std::thread::spawn(move || done(post(&host, &path, "application/json", body.as_bytes())));
    }

    /// Posts the picture `take` makes, with a link under the text if there is one. If it found server details, they
    /// are the message, in the color that comes with them. All in the background.
    pub fn send_picture(&self, title: &str, text: &str, link: Option<String>, take: impl FnOnce() -> Result<(Vec<u8>, Option<(Info, u32)>), String> + Send + 'static, done: impl FnOnce(Result<(), String>) + Send + 'static) {
        let Some((host, path)) = split(&self.url).map(|(h, p)| (h.to_string(), p.to_string())) else { return };
        let (title, text) = (title.to_string(), text.to_string());
        std::thread::spawn(move || {
            done(take().and_then(|(jpg, info)| {
                let v = match &info {
                    Some((i, color)) => server_message(i, *color, crate::history::now()),
                    None => picture_message(&title, &text, link.as_deref()),
                };
                let (kind, body) = form(&v.to_string(), &jpg);
                post(&host, &path, &kind, &body)
            }))
        });
    }
}

fn picture_message(title: &str, text: &str, link: Option<&str>) -> serde_json::Value {
    let mut v = embed(title, text, GREEN);
    let e = &mut v["embeds"][0];
    if let Some(l) = link {
        let above = e["description"].as_str().map_or(String::new(), |d| format!("{d}\n"));
        e["description"] = format!("{above}[Join this server]({l})").into();
    }
    e["image"] = json!({ "url": "attachment://server.jpg" });
    v
}

/// Only the server's name, in a block that Discord copies at once, its region and its age. `now` is in Unix seconds.
fn server_message(i: &Info, color: u32, now: u64) -> serde_json::Value {
    let mut age = plain(&i.up, 50);
    if let Some(start) = seconds(&i.up).and_then(|s| now.checked_sub(s)) {
        // Discord counts on from there by itself.
        age += &format!("\n<t:{}:R>", (start + 30) / 60 * 60);
    }
    let fields: Vec<_> = [("Region", plain(&i.region, 100)), ("Server age", age)].into_iter().filter(|f| !f.1.trim().is_empty()).map(|(k, t)| json!({ "name": k, "value": t, "inline": true })).collect();
    let mut e = json!({ "color": color, "fields": fields, "image": { "url": "attachment://server.jpg" } });
    // Nothing is escaped in there, so what could end the block has to go.
    let name: String = i.name.chars().filter(|c| *c != '`' && !c.is_control()).take(100).collect();
    if !name.trim().is_empty() {
        e["description"] = format!("```\n{}\n```", name.trim()).into();
    }
    wrap(e)
}

/// How long `0d 0h 12m` is.
fn seconds(age: &str) -> Option<u64> {
    let mut parts = age.split_whitespace();
    let mut all = 0u64;
    for (unit, long) in [('d', 86400), ('h', 3600), ('m', 60)] {
        let n: u64 = parts.next()?.strip_suffix(unit)?.parse().ok()?;
        all = all.checked_add(n.checked_mul(long)?)?;
    }
    parts.next().is_none().then_some(all)
}

/// The message and the picture as one upload: its type and its bytes.
fn form(message: &str, jpg: &[u8]) -> (String, Vec<u8>) {
    // Must not turn up in the picture itself.
    let mut mark = String::from("LomaStrap-7c1f0e52");
    while jpg.windows(mark.len()).any(|w| w == mark.as_bytes()) {
        mark.push('x');
    }
    let mut b = format!("--{mark}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n{message}\r\n--{mark}\r\nContent-Disposition: form-data; name=\"files[0]\"; filename=\"server.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n").into_bytes();
    b.extend_from_slice(jpg);
    b.extend_from_slice(format!("\r\n--{mark}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={mark}"), b)
}

fn post(host: &str, path: &str, kind: &str, body: &[u8]) -> Result<(), String> {
    for again in [true, false] {
        let (status, answer) = if cfg!(feature = "mock") { pretend(path, body) } else { net::post(host, path, kind, body)? };
        match status {
            200..=299 => return Ok(()),
            429 if again => {
                let wait = serde_json::from_str::<serde_json::Value>(&answer).ok().and_then(|v| v["retry_after"].as_f64()).unwrap_or(2.0);
                std::thread::sleep(Duration::from_secs_f64(wait.clamp(0.5, 30.0)));
            }
            401 | 403 | 404 => return Err("Discord doesn't know that webhook. Was it deleted?".into()),
            413 => return Err("The screenshot is too big for Discord.".into()),
            s => return Err(format!("Discord answered with an error ({s}).")),
        }
    }
    Err("Discord is busy, so that alert was dropped.".into())
}

fn pretend(path: &str, body: &[u8]) -> (u32, String) {
    let status = fs::read_to_string(data_dir().join("discord_status")).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(204);
    #[cfg(feature = "mock")]
    {
        if body.starts_with(b"--") {
            let _ = fs::write(data_dir().join("upload.bin"), body);
        }
        crate::util::note("discord.txt", &format!("{path} {}", String::from_utf8_lossy(&body[..body.len().min(1500)])));
    }
    let _ = (path, body);
    (status, String::new())
}

fn message(title: &str, text: &str, color: u32) -> String {
    embed(title, text, color).to_string()
}

fn embed(title: &str, text: &str, color: u32) -> serde_json::Value {
    let mut embed = json!({ "title": plain(title, 250), "color": color });
    if !text.is_empty() {
        embed["description"] = plain(text, 1000).into();
    }
    wrap(embed)
}

/// A whole message around an embed.
fn wrap(embed: serde_json::Value) -> serde_json::Value {
    json!({
        "username": "LomaStrap",
        // Names can't ping anyone.
        "allowed_mentions": { "parse": [] },
        "embeds": [embed],
    })
}

/// Discord would read `_a_` in a name as italics.
fn plain(s: &str, most: usize) -> String {
    s.chars().take(most).fold(String::new(), |mut o, c| {
        if "\\_*~`|>#[]".contains(c) {
            o.push('\\');
        }
        o.push(c);
        o
    })
}

/// Host and path of a genuine webhook address.
fn split(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let at = rest.find('/')?;
    let (host, path) = rest.split_at(at);
    let mut p = path.strip_prefix("/api/webhooks/")?.split('/');
    let (id, token) = (p.next()?, p.next()?);
    let ok = ["discord.com", "discordapp.com", "ptb.discord.com", "canary.discord.com"].contains(&host)
        && p.next().is_none() && (5..=25).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
        && (20..=120).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    ok.then_some((host, path))
}

pub(crate) fn crypt(b: &[u8], lock: bool) -> Option<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as _ };
    let mut to = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    unsafe {
        let ok = if lock {
            CryptProtectData(&from, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut to)
        } else {
            CryptUnprotectData(&from, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut to)
        };
        if ok == 0 || to.pbData.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        LocalFree(to.pbData as _);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "https://discord.com/api/webhooks/123456789012345678/abcDEF-_0123456789abcDEF0123456789";

    #[test]
    fn addresses() {
        assert_eq!(split(GOOD).unwrap().0, "discord.com");
        assert_eq!(Webhook { url: GOOD.into() }.hint(), "Webhook \u{2026}5678");
        let token = "abcDEF-_0123456789abcDEF0123456789";
        for bad in ["", "hi", "http://discord.com/api/webhooks/123456789/x", &GOOD.replace("discord.com", "evil.com"), &GOOD.replace("discord.com", "discord.com.evil.com"), &GOOD.replace("discord.com", "a@evil.com"), &format!("{GOOD}/github"), &format!("https://discord.com/api/webhooks/12345x/{token}"), &format!("{GOOD}?wait=true")] {
            assert!(split(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn secret_and_message() {
        let b = crypt(GOOD.as_bytes(), true).unwrap();
        assert!(!b.windows(8).any(|w| w == b"webhooks"));
        assert_eq!(crypt(&b, false).unwrap(), GOOD.as_bytes());
        assert!(crypt(b"junk", false).is_none());
        let v: serde_json::Value = serde_json::from_str(&message("a_b (1) \"x\"", "l1\nl2 @everyone", RED)).unwrap();
        assert_eq!((v["embeds"][0]["title"].as_str(), v["embeds"][0]["description"].as_str()), (Some("a\\_b (1) \"x\""), Some("l1\nl2 @everyone")));
        assert_eq!(v["allowed_mentions"]["parse"], json!([]));
    }

    #[test]
    fn picture_messages() {
        let v = picture_message("A (1)", "Game\n12/20 players, 3m in this server", Some("https://x"));
        assert_eq!(v["embeds"][0], json!({ "title": "A (1)", "description": "Game\n12/20 players, 3m in this server\n[Join this server](https://x)", "color": GREEN, "image": { "url": "attachment://server.jpg" } }));
        assert_eq!(picture_message("A", "Game", None)["embeds"][0]["description"], "Game");
    }

    #[test]
    fn server_messages() {
        let i = Info { name: "Frozen Auburn Lightborn".into(), region: "Nether_lands".into(), up: "1d 2h 12m".into(), ..Default::default() };
        let v = server_message(&i, 0x123456, 1_800_000_000);
        // Nothing else may be in it.
        assert_eq!(v, json!({
            "username": "LomaStrap",
            "allowed_mentions": { "parse": [] },
            "embeds": [{
                "color": 0x123456,
                "description": "```\nFrozen Auburn Lightborn\n```",
                "fields": [
                    { "name": "Region", "value": "Nether\\_lands", "inline": true },
                    { "name": "Server age", "value": "1d 2h 12m\n<t:1799905680:R>", "inline": true },
                ],
                "image": { "url": "attachment://server.jpg" },
            }],
        }));
        let field = |up: &str, now| server_message(&Info { up: up.into(), ..Default::default() }, 0, now)["embeds"][0]["fields"].clone();
        assert_eq!(field("0d 0h 1m", 1_000_000_049)[0]["value"], "0d 0h 1m\n<t:999999960:R>");
        assert_eq!(field("0d 0h 1m", 1_000_000_050)[0]["value"], "0d 0h 1m\n<t:1000000020:R>");
        for bad in ["soon", "0d 1h", "9999999999999999999d 0h 0m", "999999999999999999d 0h 0m", "0d 0h 5m 1s"] {
            assert_eq!(field(bad, 1_800_000_000)[0]["value"], bad);
        }
        assert_eq!(field("", 5), json!([]));
    }

    #[test]
    fn name_blocks() {
        let text = |name: &str| server_message(&Info { name: name.into(), ..Default::default() }, 0, 0)["embeds"][0]["description"].as_str().map(str::to_string);
        assert_eq!(text("Red_Owl *x*").unwrap(), "```\nRed_Owl *x*\n```");
        assert_eq!(text("A```\n@everyone\u{7}`").unwrap(), "```\nA@everyone\n```");
        assert_eq!(text(&"\u{e9}".repeat(500)).unwrap().chars().count(), 108);
        assert_eq!(text("```"), None);
    }

    #[test]
    fn upload() {
        let (kind, b) = form("{}", b"\xff\xd8 LomaStrap-7c1f0e52 \xff\xd9");
        let mark = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
        assert_eq!(mark, "LomaStrap-7c1f0e52x");
        assert!(b.starts_with(format!("--{mark}\r\n").as_bytes()) && b.ends_with(format!("\r\n--{mark}--\r\n").as_bytes()));
        assert_eq!(b.windows(mark.len() + 2).filter(|w| *w == format!("--{mark}").as_bytes()).count(), 3);
    }

    /// Reaches Discord with a webhook that doesn't exist.
    #[test]
    #[ignore]
    fn real_answer() {
        let (_, path) = split(GOOD).unwrap();
        assert_eq!(post("discord.com", path, "application/json", message("t", "x", RED).as_bytes()), Err("Discord doesn't know that webhook. Was it deleted?".into()));
        let (kind, b) = form(&message("t", "x", RED), &vec![7; 1_500_000]);
        assert_eq!(post("discord.com", path, &kind, &b), Err("Discord doesn't know that webhook. Was it deleted?".into()));
    }
}
