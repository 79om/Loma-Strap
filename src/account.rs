//! Which Roblox account a client is using. Only ever a name and an ID: no cookies, tickets or passwords.
use std::{collections::BTreeMap, fs, path::PathBuf, time::SystemTime};

/// The account Roblox last had signed in, from the file its home screen keeps. All clients share that file.
#[derive(Default)]
pub struct SignedIn {
    seen: Option<SystemTime>,
    pub id: u64,
    pub name: String,
}

fn file() -> PathBuf {
    if cfg!(feature = "mock") {
        return crate::util::data_dir().join("appStorage.json");
    }
    crate::util::local_appdata().join("Roblox\\LocalStorage\\appStorage.json")
}

impl SignedIn {
    /// Reads the file again if it changed.
    pub fn refresh(&mut self) {
        let when = fs::metadata(file()).and_then(|m| m.modified()).ok();
        if when.is_none() || when == self.seen {
            return;
        }
        let Ok(t) = fs::read_to_string(file()) else { return };
        // Caught halfway through being written: try again next time.
        let (Some(id), Some(name)) = (value(&t, "UserId").and_then(|v| v.parse().ok()), value(&t, "Username")) else { return };
        (self.seen, self.id, self.name) = (when, id, if valid(name) { name.into() } else { String::new() });
    }
}

/// Picks one plain value out of the JSON and leaves the rest, which holds private things, alone.
fn value<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let k = format!("\"{key}\"");
    let (at, _) = json.match_indices(&k).find(|(i, _)| !json[..*i].ends_with('\\') && json[i + k.len()..].trim_start().starts_with(':'))?;
    let rest = json[at + k.len()..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"').unwrap_or(rest);
    Some(&rest[..rest.find(['"', ',', '}', '\n'])?])
}

fn valid(name: &str) -> bool {
    (1..=30).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A game's name and the place it starts in. Sends nothing but the game's ID.
pub fn look_up_game(universe: u64) -> Option<(String, u64)> {
    if cfg!(feature = "mock") {
        return Some((format!("Game {universe}"), 1));
    }
    let b = crate::net::get("games.roblox.com", &format!("/v1/games?universeIds={universe}"), 4096, |_| ()).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&b).ok()?;
    let g = &v["data"][0];
    let name: String = g["name"].as_str()?.chars().filter(|c| !c.is_control()).take(60).collect();
    Some((name.trim().to_string(), g["rootPlaceId"].as_u64()?))
}

/// The user's own labels, by account name.
#[derive(Default)]
pub struct Labels(BTreeMap<String, (String, u32)>);

impl Labels {
    /// Every account name and label in here.
    pub fn words(&self) -> impl Iterator<Item = String> + '_ {
        self.0.iter().flat_map(|(n, l)| [n.clone(), l.0.clone()])
    }
    fn file() -> PathBuf {
        crate::util::data_dir().join("labels.json")
    }
    pub fn load() -> Self {
        let v: serde_json::Value = fs::read(Self::file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let one = |(k, v): (&String, &serde_json::Value)| Some((k.clone(), (tidy(v["text"].as_str()?), crate::theme::parse_color(v["color"].as_str()?)?)));
        Self(v.as_object().into_iter().flatten().filter_map(one).filter(|x| !x.1.0.is_empty()).collect())
    }
    pub fn get(&self, account: &str) -> Option<&(String, u32)> {
        self.0.get(account)
    }
    /// Empty text removes the label.
    pub fn set(&mut self, account: &str, text: &str, color: Option<u32>) -> Result<(), String> {
        let text = tidy(text);
        if text.is_empty() {
            self.0.remove(account);
        } else {
            let color = color.or(self.get(account).map(|l| l.1)).unwrap_or_else(|| match text.to_ascii_lowercase().as_str() {
                "main" => 0xff35c26b,
                "alt" => 0xff3b82f6,
                "trading" | "trade" => 0xffe8762c,
                _ => 0xff8b5cf6,
            });
            self.0.insert(account.into(), (text, color));
        }
        let v: serde_json::Value = self.0.iter().map(|(k, l)| (k.clone(), serde_json::json!({ "text": l.0, "color": crate::theme::show_color(l.1) }))).collect::<serde_json::Map<_, _>>().into();
        fs::create_dir_all(crate::util::data_dir()).and_then(|_| fs::write(Self::file(), format!("{v:#}"))).map_err(|e| format!("Couldn't save labels: {e}"))
    }
}

fn tidy(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(16).collect::<String>().trim().to_string()
}

/// Asks Roblox's public user list for a name. Sends nothing but the ID.
pub fn look_up(id: u64) -> Option<String> {
    if cfg!(feature = "mock") {
        return Some(format!("Player_{id}"));
    }
    let b = crate::net::get("users.roblox.com", &format!("/v1/users/{id}"), 1024, |_| ()).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&b).ok()?;
    v["name"].as_str().filter(|n| valid(n)).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage() {
        let j = r#"{"Blob":"{\"Username\":\"Wrong\",\"UserId\":\"5\"}","Username": "Some_One","UserId":"123","DisplayName":"x"}"#;
        assert_eq!((value(j, "Username"), value(j, "UserId"), value(j, "Nope")), (Some("Some_One"), Some("123"), None));
        assert_eq!(value(r#"{"UserId":77}"#, "UserId"), Some("77"));
        assert_eq!(value(r#"{"Username":"cut of"#, "Username"), None);
        assert!(valid("Some_One") && !valid("") && !valid("a b") && !valid("<x>"));
    }

    /// Needs the internet: user 1 is Roblox itself.
    #[test]
    #[ignore]
    fn real_name() {
        assert_eq!(look_up(1).as_deref(), Some("Roblox"));
        assert_eq!(look_up_game(1359573625).map(|g| g.1), Some(4111023553));
    }
}
