//! Finds pages, settings and open clients by what's written on them.
use crate::ui::{Action, Page};

/// Most results the list shows.
const MOST: usize = 8;

#[derive(Clone, PartialEq, Debug)]
pub enum To {
    Page(Page),
    /// A setting on a page, by its title.
    Setting(Page, String),
    /// Something in the dashboard's Options menu.
    Option(Action),
    Client(u32),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    pub title: String,
    pub about: String,
    /// Where it is, as shown next to it.
    pub place: String,
    pub to: To,
}

/// How well one word fits; lower is better.
fn fit(word: &str, title: &str, place: &str, about: &str) -> Option<u32> {
    let starts = |t: &str| t.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(word));
    if title.starts_with(word) {
        Some(0)
    } else if starts(title) {
        Some(1)
    } else if title.contains(word) {
        Some(2)
    } else if starts(place) {
        Some(4)
    } else if starts(about) {
        Some(5)
    } else {
        // The middle of a word in a description is mostly chance.
        (word.chars().count() > 2 && about.contains(word)).then_some(7)
    }
}

/// The entries every word of `query` fits, best first.
pub fn find(query: &str, all: &[Entry]) -> Vec<Entry> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(u32, &Entry)> = all
        .iter()
        .filter_map(|e| {
            let (t, p, a) = (e.title.to_lowercase(), e.place.to_lowercase(), e.about.to_lowercase());
            let sum = words.iter().map(|w| fit(w, &t, &p, &a)).sum::<Option<u32>>()?;
            Some((if t == query.trim() { 0 } else { sum + 1 }, e))
        })
        .collect();
    hits.sort_by_key(|h| h.0); // Stable: equals stay in the order of the pages.
    hits.into_iter().take(MOST).map(|h| h.1.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Entry> {
        let e = |title: &str, about: &str, place: &str| Entry { title: title.into(), about: about.into(), place: place.into(), to: To::Page(Page::Settings) };
        vec![
            e("Settings", "", "Page"), e("Gray sky", "A plain sky instead of the game's.", "FastFlags > Extras"), e("Graphics quality", "Overrides the slider.", "FastFlags > Graphics"),
            e("Streamer mode", "Hides previews and account names.", "Appearance"), e("Stream-proof", "Recordings don't show it.", "Appearance"), e("Live previews", "", "Dashboard > Options"),
        ]
    }
    fn titles(q: &str) -> Vec<String> {
        find(q, &all()).into_iter().map(|e| e.title).collect()
    }

    #[test]
    fn finds() {
        assert_eq!(titles("SKY"), ["Gray sky"]);
        assert_eq!(titles("stream"), ["Streamer mode", "Stream-proof"]);
        assert_eq!(titles("proof"), ["Stream-proof"]);
        assert_eq!(titles("preview"), ["Live previews", "Streamer mode"], "titles before descriptions");
        assert_eq!(titles("  gr   fast "), ["Gray sky", "Graphics quality"], "every word counts, the place too");
        assert_eq!(titles("settings"), ["Settings"]);
    }

    #[test]
    fn finds_nothing() {
        for q in ["", "   ", "zzz", "sky zzz"] {
            assert!(titles(q).is_empty(), "{q:?}");
        }
        assert!(find("s", &vec![all(); 9].concat()).len() == MOST);
    }
}
