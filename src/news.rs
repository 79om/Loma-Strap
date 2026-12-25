//! What changed in each version, for the What's new page. Written by hand in `CHANGES.txt`, newest first.
const TEXT: &str = include_str!("../CHANGES.txt");

pub struct Version {
    pub number: &'static str,
    pub changes: Vec<&'static str>,
}

pub fn all() -> Vec<Version> {
    read(TEXT)
}

fn read(text: &'static str) -> Vec<Version> {
    let mut out: Vec<Version> = Vec::new();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match (l.strip_prefix("- "), out.last_mut()) {
            (Some(c), Some(v)) => v.changes.push(c),
            (None, _) => out.push(Version { number: l, changes: Vec::new() }),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails until a new version says what's new in it.
    #[test]
    fn this_version_is_described() {
        let all = all();
        assert_eq!(all[0].number, env!("CARGO_PKG_VERSION"), "add this version to the top of CHANGES.txt");
        for v in &all {
            assert!(!v.changes.is_empty(), "{}", v.number);
            // One line each on the page, which doesn't wrap.
            assert!(v.changes.iter().all(|c| c.chars().count() <= 80), "{}", v.number);
        }
        assert!(all.windows(2).all(|w| crate::update::newer(w[0].number, w[1].number)), "newest first");
    }

    #[test]
    fn reading() {
        let v = read("- lost\r\n1.0.1\r\n- a\r\n- b\r\n\r\n1.0.0\r\n- c");
        assert_eq!(v.iter().map(|v| (v.number, v.changes.clone())).collect::<Vec<_>>(), [("1.0.1", vec!["a", "b"]), ("1.0.0", vec!["c"])]);
    }
}
