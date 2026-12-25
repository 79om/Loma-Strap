//! Finds the server details Deepwoken shows at the top of its window and reads them, with the text reader that comes
//! with Windows. Everything happens on this PC, in the picture that was taken anyway.
use windows::{core::HSTRING, Globalization::Language, Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap}, Media::Ocr::OcrEngine, Storage::Streams::DataWriter};

/// A piece of text and where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub text: String,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Info {
    /// The server's name.
    pub name: String,
    pub region: String,
    /// How long the server has been up, such as `0d 0h 12m`.
    pub up: String,
    /// Left, top, right and bottom of those three lines, and of nothing next to or below them.
    pub area: [f32; 4],
}

/// Twice as big, which small text needs.
pub fn double(px: &[u32], w: usize, h: usize) -> Vec<u32> {
    let mix = |a: u32, b: u32| (a & 0xfe_fefe) / 2 + (b & 0xfe_fefe) / 2 + (a & b & 0x01_0101);
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h * 2 {
        let (a, b) = (y / 2, (y / 2 + y % 2).min(h - 1));
        for x in 0..w * 2 {
            let (l, r) = (x / 2, (x / 2 + x % 2).min(w - 1));
            out.push(mix(mix(px[a * w + l], px[a * w + r]), mix(px[b * w + l], px[b * w + r])));
        }
    }
    out
}

/// `k` times as big, for any `k`.
fn enlarge(px: &[u32], w: usize, h: usize, k: usize) -> Vec<u32> {
    let mut out = Vec::with_capacity(w * h * k * k);
    for y in 0..h * k {
        let (a, b, down) = (y / k, (y / k + 1).min(h - 1), y % k);
        for x in 0..w * k {
            let (l, r, over) = (x / k, (x / k + 1).min(w - 1), x % k);
            out.push([0, 8, 16].into_iter().fold(0, |all, s| {
                let of = |p: u32| (p >> s & 0xff) as usize;
                let sum = (of(px[a * w + l]) * (k - over) + of(px[a * w + r]) * over) * (k - down) + (of(px[b * w + l]) * (k - over) + of(px[b * w + r]) * over) * down;
                all | (sum as u32 / (k * k) as u32) << s
            }));
        }
    }
    out
}

/// The part of a picture between those columns and rows.
pub fn cut(px: &[u32], w: usize, [l, t, r, b]: [usize; 4]) -> Vec<u32> {
    (t..b).flat_map(|y| &px[y * w + l..y * w + r]).copied().collect()
}

/// How to show the reader a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Look {
    Plain,
    /// Only what's whiter than what's around it, in black on white. For text in front of something bright.
    Local,
    /// Only what's nearly white, the same way.
    White,
}

/// How much whiter each pixel is than the square around it, up to `far` pixels away.
fn local(px: &[u32], w: usize, h: usize, far: usize) -> Vec<u32> {
    let white = |p: u32| (p >> 16 & 0xff).min(p >> 8 & 0xff).min(p & 0xff) as i32;
    // The sums of the columns around a row, and from those of the squares around each pixel.
    let mut down = vec![0i32; w];
    (0..far.min(h)).for_each(|y| (0..w).for_each(|x| down[x] += white(px[y * w + x])));
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            down[x] += if y + far < h { white(px[(y + far) * w + x]) } else { 0 } - if y > far { white(px[(y - far - 1) * w + x]) } else { 0 };
        }
        let rows = ((y + far).min(h - 1) - y.saturating_sub(far) + 1) as i32;
        let mut sum: i32 = down[..far.min(w)].iter().sum();
        for x in 0..w {
            sum += if x + far < w { down[x + far] } else { 0 } - if x > far { down[x - far - 1] } else { 0 };
            let mean = sum / (rows * ((x + far).min(w - 1) - x.saturating_sub(far) + 1) as i32);
            out.push((255 - ((white(px[y * w + x]) - mean - 4) * 3).clamp(0, 255)) as u32 * 0x01_0101);
        }
    }
    out
}

/// How far each pixel is on the way from light gray to nearly white.
fn white(px: &[u32]) -> Vec<u32> {
    px.iter().map(|p| (255 - ((p >> 16 & 0xff).min(p >> 8 & 0xff).min(p & 0xff).saturating_sub(150) * 255 / 40).min(255)) * 0x01_0101).collect()
}

/// Windows' own text reader.
struct Reader(OcrEngine);

impl Reader {
    /// Nothing if Windows can't read here.
    fn new() -> Option<Self> {
        // The game's text is English, whatever Windows itself speaks.
        Language::CreateLanguage(&HSTRING::from("en-US")).and_then(|l| OcrEngine::TryCreateFromLanguage(&l)).or_else(|_| OcrEngine::TryCreateFromUserProfileLanguages()).ok().map(Self)
    }

    /// Every word it finds, grouped into lines. It looks at the picture `k` times as big.
    fn lines(&self, px: &[u32], w: usize, h: usize, k: usize, look: Look) -> Option<Vec<Vec<Text>>> {
        let most = OcrEngine::MaxImageDimension().ok()? as usize;
        if w.max(h) > most || w.min(h) == 0 {
            return None;
        }
        let k = k.min(most / w.max(h));
        let clear = match look {
            Look::Plain => None,
            Look::Local => Some(local(px, w, h, 5)),
            Look::White => Some(white(px)),
        };
        let px = clear.as_deref().unwrap_or(px);
        let big = match k {
            1 => px.to_vec(),
            2 => double(px, w, h),
            _ => enlarge(px, w, h, k),
        };
        let bytes: Vec<u8> = big.iter().flat_map(|p| (p | 0xff00_0000).to_le_bytes()).collect();
        let read = || -> windows::core::Result<Vec<Vec<Text>>> {
            let out = DataWriter::new()?;
            out.WriteBytes(&bytes)?;
            let map = SoftwareBitmap::CreateCopyFromBuffer(&out.DetachBuffer()?, BitmapPixelFormat::Bgra8, (w * k) as i32, (h * k) as i32)?;
            let (k, mut all) = (k as f32, Vec::new());
            for l in self.0.RecognizeAsync(&map)?.join()?.Lines()? {
                let mut line = Vec::new();
                for word in l.Words()? {
                    let r = word.BoundingRect()?;
                    line.push(Text { x: r.X / k, y: r.Y / k, w: r.Width / k, h: r.Height / k, text: word.Text()?.to_string() });
                }
                if !line.is_empty() {
                    all.push(line);
                }
            }
            Ok(all)
        };
        read().ok()
    }
}

fn join(words: &[Text]) -> Text {
    let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, 0f32, 0f32);
    for w in words {
        (l, t, r, b) = (l.min(w.x), t.min(w.y), r.max(w.x + w.w), b.max(w.y + w.h));
    }
    let mut text = String::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            text.push(' ');
        }
        text += &w.text;
    }
    let text = text.replace(" 's", "'s");
    Text { x: l, y: t, w: r - l, h: b - t, text }
}

/// The details in a window's picture, if they're there.
pub fn find(px: &[u32], w: usize, h: usize) -> Option<Info> {
    // They're at the top; the rest would only take longer.
    let h = (h / 3).max(h.min(240));
    let reader = Reader::new()?;
    let see = |look| Some((parse(&reader.lines(&px[..w * h], w, h, 2, look)?)?, look));
    let (found, how) = see(Look::Plain).or_else(|| see(Look::Local))?;
    // Only those three lines again, in other ways: what most of them say is right.
    let [l, t, r, b] = found.area;
    let (edge, end) = (found.size * 0.6, r.max(found.rows[0].x + found.rows[0].w + found.size * 1.8).min(found.end - found.size * 0.15));
    let area = [(l - edge).max(0.0) as usize, (t - edge).max(0.0) as usize, (end as usize).min(w), ((b + edge * 0.3) as usize).min(h)];
    let ways = if how == Look::Plain { [(2, Look::Plain), (3, Look::Plain), (2, Look::Local), (1, Look::Local)] } else { [(3, Look::White), (1, Look::White), (2, Look::Local), (1, Look::Local)] };
    let part = cut(px, w, area);
    let mut all: Vec<[String; 3]> = ways.into_iter().filter_map(|(k, look)| {
        let mut words = reader.lines(&part, area[2] - area[0], area[3] - area[1], k, look)?.concat();
        words.iter_mut().for_each(|t| (t.x, t.y) = (t.x + area[0] as f32, t.y + area[1] as f32));
        Some(found.rows.each_ref().map(|row| row_text(&words, row, found.size).text))
    }).collect();
    all.push(found.rows.each_ref().map(|t| t.text.clone()));
    let most = |read: &dyn Fn(&[String; 3]) -> String| vote(&all.iter().map(read).collect::<Vec<_>>());
    // A wrong name is worse than none.
    let info = Info { name: agreed(&all.iter().map(|r| name(&r[0])).collect::<Vec<_>>())?, region: most(&|r| region(&r[1])), up: most(&|r| uptime(&r[2]).map_or(String::new(), |u| u.0)), area: found.area };
    (!info.name.is_empty()).then_some(info)
}

/// What's on the same line as `row`, up to where the next column starts. `size` is how big the text is.
fn row_text(words: &[Text], row: &Text, size: f32) -> Text {
    let mut on: Vec<Text> = words.iter().filter(|t| (row.y..row.y + row.h).contains(&(t.y + t.h / 2.0))).cloned().collect();
    on.sort_by(|a, b| a.x.total_cmp(&b.x));
    join(on.chunk_by(|a, b| b.x - (a.x + a.w) < size * COLUMN).next().unwrap_or_default())
}

/// What at least two of the readings say, and more of them than say anything else. A capital in the middle of a word
/// means it was read wrong.
fn agreed(all: &[String]) -> Option<String> {
    let odd = |s: &String| s.split([' ', '-', '\'']).any(|w| w.chars().skip(1).any(char::is_uppercase));
    let all: Vec<&String> = all.iter().filter(|s| !odd(s)).collect();
    let votes = |s: &String| all.iter().filter(|t| **t == s).count();
    let best = all.iter().filter(|s| !s.is_empty()).max_by_key(|s| votes(s))?;
    let tied = all.iter().any(|s| *s != *best && !s.is_empty() && votes(s) == votes(best));
    (votes(best) > 1 && !tied).then(|| best.to_string())
}

/// What more than half of the readings say, or else the first one that says anything.
fn vote(all: &[String]) -> String {
    let said: Vec<&String> = all.iter().filter(|s| !s.is_empty()).collect();
    let most = said.iter().find(|s| said.iter().filter(|t| t == s).count() * 2 > said.len());
    most.or(said.first()).map_or(String::new(), |s| s.to_string())
}

/// A server's name as the game writes it: English words that start with a capital. Letters that were read as similar
/// digits are put right, and the question mark in a circle after it goes.
fn name(text: &str) -> String {
    let mut words: Vec<String> = Vec::new();
    // Most often it comes out as `@`, `Q)` or `(?)`, sometimes stuck to the last word. The next column can follow it.
    let c: Vec<char> = text.chars().collect();
    let icon = c.iter().position(|c| "(@?\u{a9}\u{ae}".contains(*c)).or(c.iter().position(|c| *c == ')').map(|i| i.saturating_sub(1)));
    let text = &c[..icon.unwrap_or(c.len())].iter().collect::<String>();
    let raw = without(text, |w| w.chars().count() == 1 && !"lnrstfkmy".contains(w) || !w.chars().any(char::is_alphabetic));
    // Read as part of the last word, unless it was already found on its own.
    let glued = icon.is_none() && raw.split_whitespace().count() == text.split_whitespace().count();
    for w in raw.split_whitespace().filter(|w| w.chars().any(char::is_alphabetic)) {
        let c: Vec<char> = w.chars().collect();
        let letter = |i: usize| c.get(i).is_some_and(|c| c.is_alphabetic());
        let mut word = String::new();
        for (i, &x) in c.iter().enumerate() {
            let (before, after) = (i > 0 && letter(i - 1), letter(i + 1));
            match x {
                '0' if before || after => word.push('o'),
                '1' | '|' if before || after => word.push(if before { 'l' } else { 'I' }),
                '5' if after && (before || i == 0) => word.push('s'),
                'I' if before && c[i - 1].is_lowercase() => word.push('l'),
                '\'' | '-' if before && after => word.push(x),
                _ if x.is_alphabetic() => word.push(x),
                _ => {}
            }
        }
        // Words sometimes come apart in the middle. A small letter that only looks like the capital still starts one.
        let apart = word.starts_with(|c: char| c.is_lowercase() && !"covswxz".contains(c)) && !["the", "and", "in"].contains(&word.as_str()) && !(word.starts_with('l') && word.len() > 1);
        match words.last_mut().filter(|_| apart) {
            Some(last) => last.push_str(&word),
            None => words.push(word),
        }
    }
    if let Some(last) = words.last_mut().filter(|l| glued && l.len() > 3) {
        let c: Vec<char> = last.chars().rev().take(2).collect();
        if "OQ".contains(c[0]) && c[1].is_lowercase() {
            last.pop();
        }
    }
    for w in &mut words {
        let first = w.chars().next().map(|c| if c == 'l' { 'I'.into() } else { c.to_uppercase().to_string() });
        if let Some(f) = first.filter(|_| !["of", "the", "and", "in"].contains(&w.as_str())) {
            w.replace_range(..w.chars().next().map_or(0, char::len_utf8), &f);
        }
    }
    words.join(" ")
}

/// Without the bars for the connection after it.
fn region(text: &str) -> String {
    without(text, |w| w.chars().all(|c| !c.is_alphanumeric() || "lIi1".contains(c)))
}

/// `0d 0h 0m` at the start, with letters that look like digits put right, and what follows it.
fn uptime(text: &str) -> Option<(String, &str)> {
    let (mut out, mut digits, mut units) = (Vec::new(), String::new(), "dhm".chars());
    let mut unit = units.next()?;
    for (i, c) in text.char_indices() {
        match c {
            ' ' => {}
            '0'..='9' => digits.push(c),
            'O' | 'o' | 'Q' => digits.push('0'),
            'l' | 'I' | '|' => digits.push('1'),
            _ if c == unit && !digits.is_empty() && digits.len() <= 4 => {
                out.push(format!("{digits}{c}"));
                digits.clear();
                match units.next() {
                    Some(u) => unit = u,
                    None => return Some((out.join(" "), &text[i + 1..])),
                }
            }
            _ => return None,
        }
    }
    None
}

/// Without the last words that are only an icon read as letters.
fn without(text: &str, icon: impl Fn(&str) -> bool) -> String {
    let mut words: Vec<&str> = text.split_whitespace().collect();
    while words.len() > 1 && icon(words[words.len() - 1]) {
        words.pop();
    }
    words.join(" ")
}

/// How much room there is at least between two columns, compared to how big the text is. A space takes less.
const COLUMN: f32 = 1.0;

/// Where the details are in a picture.
#[derive(Debug, PartialEq)]
struct Found {
    /// The name, the region and the times, as they were read.
    rows: [Text; 3],
    area: [f32; 4],
    /// How big the text is.
    size: f32,
    /// Where the next column starts.
    end: f32,
}

fn parse(lines: &[Vec<Text>]) -> Option<Found> {
    // Columns next to each other sometimes come as one line.
    let all: Vec<Text> = lines.iter().flat_map(|l| l.chunk_by(|a, b| b.x - (a.x + a.w) < a.h.max(b.h) * COLUMN)).map(join).collect();
    let clock = all.iter().find(|t| uptime(&t.text).is_some())?;
    let size = clock.h.max(8.0);
    let near = |t: &&Text| (t.y - clock.y).abs() < size * 5.0;
    // Only Deepwoken has these in the columns next to it.
    let year = |t: &Text| t.text.strip_suffix("CE").is_some_and(|s| s.trim_end().ends_with(|c: char| c.is_ascii_digit()));
    let level = |t: &Text| t.text.contains(':') && t.text.to_lowercase().contains("lv");
    if !all.iter().filter(near).any(|t| year(t) || level(t)) {
        return None;
    }
    // Where a column starts, words on different lines start at the same place, with more room before them than a
    // space takes. The columns can be too close together to go by one line.
    let starts: Vec<&Text> = lines.iter().flat_map(|l| l.chunk_by(|a, b| b.x - (a.x + a.w) < size * 0.45)).map(|c| &c[0]).filter(near).collect();
    let column = |t: &Text| starts.iter().any(|s| (s.x - t.x).abs() < size * 0.3 && (s.y - t.y).abs() > size * 0.6);
    let sure = all.iter().filter(near).filter(|t| year(t) || level(t));
    let end = starts.iter().copied().filter(|t| column(t)).chain(sure).map(|t| t.x).filter(|x| *x > clock.x + size).min_by(f32::total_cmp)?;
    let mut above: Vec<&Text> = all.iter().filter(near).filter(|t| (t.x - clock.x).abs() < size * 0.6 && t.y < clock.y - size * 0.5).collect();
    above.sort_by(|a, b| a.y.total_cmp(&b.y));
    let [.., name, region] = above[..] else { return None };
    let words: Vec<Text> = lines.iter().flatten().filter(|t| t.x > clock.x - size * 0.6 && t.x < end - size * 0.1).cloned().collect();
    let rows = [name, region, clock].map(|row| row_text(&words, row, size));
    let a = join(&rows);
    Some(Found { rows, area: [a.x, a.y, a.x + a.w, a.y + a.h], size, end })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(x: f32, y: f32, text: &str) -> Vec<Text> {
        let mut at = x;
        text.split(' ').map(|w| {
            let t = Text { x: at, y, w: w.len() as f32 * 7.0, h: 14.0, text: w.into() };
            at += t.w + 4.0;
            t
        }).collect()
    }
    /// The way Windows really read one.
    fn sample() -> Vec<Vec<Text>> {
        vec![
            line(18.0, 17.0, "ooo"), line(142.0, 14.0, "Glowing Amethyst Mantis O"), line(142.0, 32.0, "Netherlands .111"), line(142.0, 50.0, "Od Oh Om II 18:36 24 DEC"), line(142.0, 70.0, "Dungeon: Cathedral 's Spire"),
            line(332.0, 16.0, "Dungeon"), line(332.0, 50.0, "Rootwatch, 1672 CE"), line(476.0, 14.0, "Some One"), line(476.0, 30.0, "12345678901:A149 [LV.17]"),
        ]
    }

    #[test]
    fn reads() {
        let f = parse(&sample()).unwrap();
        assert_eq!(f.rows.each_ref().map(|r| r.text.as_str()), ["Glowing Amethyst Mantis O", "Netherlands .111", "Od Oh Om II 18:36 24 DEC"]);
        // Neither the line below nor the columns next to it.
        assert!(f.area[0] == 142.0 && f.area[1] == 14.0 && f.area[2] < f.end && f.area[3] == 64.0 && f.end == 332.0, "{f:?}");
        // One of the other columns is enough.
        for gone in [6, 8] {
            let mut l = sample();
            l.remove(gone);
            assert_eq!(parse(&l).unwrap().rows, f.rows);
        }
        let mut l = sample();
        l.remove(8);
        l.remove(6);
        assert!(parse(&l).is_none());
    }

    #[test]
    fn columns_in_one_line() {
        let mut l = sample();
        let second = l.remove(5);
        l[1].extend(second);
        l.push(line(332.0, 32.0, "version"));
        assert_eq!(parse(&l), parse(&sample()));
    }

    #[test]
    fn other_screens() {
        assert!(parse(&[]).is_none());
        assert!(parse(&[line(5.0, 5.0, "Players"), line(5.0, 25.0, "Old mod: hi 1672 CE")]).is_none());
        let mut l = sample();
        l.remove(3);
        assert!(parse(&l).is_none(), "nothing to go by");
        // Text elsewhere on the screen isn't part of it.
        let mut l = sample();
        l.push(line(142.0, 300.0, "Chat: hello"));
        assert_eq!(parse(&l), parse(&sample()));
        l.truncate(5);
        assert!(parse(&l).is_none());
    }

    #[test]
    fn names() {
        for (read, right) in [
            ("Glowing Amethyst Mantis O", "Glowing Amethyst Mantis"), ("Frozen Auburn Lightborn", "Frozen Auburn Lightborn"), ("Frozen  Auburn Lightborn (?)", "Frozen Auburn Lightborn"),
            ("Gl0wing Amethy5t Mantis 0", "Glowing Amethyst Mantis"), ("G1owing Crysta1 Ow|", "Glowing Crystal Owl"), ("0ld 1ron 5hield @", "Old Iron Shield"),
            ("CrystaI lron owl", "Crystal Iron Owl"), ("Glowing Amethyst MantisO", "Glowing Amethyst Mantis"), ("Glowing Amethyst Mantis?", "Glowing Amethyst Mantis"),
            ("Glowi ng Am ethyst Ma ntis O", "Glowing Amethyst Mantis"), ("Silent Crimson owl\u{e9}) Dungeon", "Silent Crimson Owl"), ("Old Iron Quill(i)", "Old Iron Quill"), ("Hollow Ivory Lich@ Dungeon", "Hollow Ivory Lich"),
            ("Glowing . Amethyst, _Mantis", "Glowing Amethyst Mantis"), ("Fool's Half-Moon 7", "Fool's Half-Moon"), ("Heart of Gold O", "Heart of Gold"), ("", ""), ("0 11", ""),
        ] {
            assert_eq!(name(read), right, "{read}");
        }
        assert_eq!((region("Netherlands .111"), region("New York, US ail"), region("Germany")), ("Netherlands".into(), "New York, US ail".into(), "Germany".into()));
    }

    #[test]
    fn votes() {
        let of = |all: &[&str]| vote(&all.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(of(&["a", "b", "b", "b", "a"]), "b");
        assert_eq!(of(&["a", "b", "b", "c", "d"]), "a");
        assert_eq!(of(&["", "a", "b"]), "a");
        assert_eq!(of(&["", ""]), "");
        let sure = |all: &[&str]| agreed(&all.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(sure(&["a", "b", "b", "", "c"]).as_deref(), Some("b"));
        assert_eq!(sure(&["Zealous IJtnber", "Zealous IJtnber", "Half-Moon", "Half-Moon"]).as_deref(), Some("Half-Moon"));
        for no in [&["a", "b", "c"][..], &["a", "a", "b", "b"], &["", "", "a"], &[]] {
            assert_eq!(sure(no), None);
        }
    }

    type Picture = (Vec<u32>, usize, usize);

    fn mix(a: u32, b: u32, t: f32) -> u32 {
        [0, 8, 16].into_iter().fold(0, |o, s| o | (((a >> s & 0xff) as f32 * (1.0 - t) + (b >> s & 0xff) as f32 * t) as u32) << s)
    }

    fn scaled((px, w, h): &Picture, k: f32) -> Picture {
        let (nw, nh) = ((*w as f32 * k) as usize, (*h as f32 * k) as usize);
        let at = |i: usize, most: usize| {
            let p = ((i as f32 + 0.5) / k - 0.5).clamp(0.0, most as f32 - 1.0);
            (p as usize, (p as usize + 1).min(most - 1), p.fract())
        };
        let out = (0..nw * nh).map(|i| {
            let ((l, r, x), (a, b, y)) = (at(i % nw, *w), at(i / nw, *h));
            mix(mix(px[a * w + l], px[a * w + r], x), mix(px[b * w + l], px[b * w + r], x), y)
        });
        (out.collect(), nw, nh)
    }

    /// On a bigger window with some shapes in it.
    fn framed((px, w, h): &Picture, fw: usize, fh: usize) -> Picture {
        let mut out: Vec<u32> = (0..fw * fh).map(|i| mix(0x0a4a4a, 0x35506a, ((i % fw / 37 + i / fw / 23) % 5) as f32 / 4.0)).collect();
        for y in 0..*h {
            out[y * fw..y * fw + w].copy_from_slice(&px[y * w..][..*w]);
        }
        (out, fw, fh)
    }

    /// The details of a real window (READ_PNG, READ_WANT as `name|region|age`), as they'd be in windows of other sizes.
    /// Prints only those three.
    #[test]
    #[ignore]
    fn real_picture() {
        use windows_sys::Win32::Graphics::GdiPlus::*;
        let file: Vec<u16> = std::env::var("READ_PNG").unwrap().encode_utf16().chain([0]).collect();
        let want = std::env::var("READ_WANT").unwrap();
        let one: Picture = unsafe {
            let (mut t, mut s): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
            s.GdiplusVersion = 1;
            GdiplusStartup(&mut t, &s, std::ptr::null_mut());
            let (mut b, mut w, mut h) = (std::ptr::null_mut(), 0, 0);
            assert_eq!(GdipCreateBitmapFromFile(file.as_ptr(), &mut b), 0);
            GdipGetImageWidth(b as _, &mut w);
            GdipGetImageHeight(b as _, &mut h);
            let px = (0..w * h).map(|i| {
                let mut c = 0;
                GdipBitmapGetPixel(b, (i % w) as i32, (i / w) as i32, &mut c);
                c & 0xff_ffff
            }).collect();
            GdipDisposeImage(b as _);
            (px, w as usize, h as usize)
        };
        let mut bad = 0;
        for k in [1.0, 0.8, 1.25, 1.5] {
            for size in [None, Some((1280, 720)), Some((1920, 1080)), Some((2560, 1440))] {
                let p = scaled(&one, k);
                let p = size.map_or(p.clone(), |(w, h)| framed(&p, w, h));
                let t = std::time::Instant::now();
                let got = find(&p.0, p.1, p.2).map_or("nothing".into(), |i| format!("{}|{}|{}", i.name, i.region, i.up));
                println!("{} x{k} {size:?} {:?}: {}", if got == want { "ok " } else { "BAD" }, t.elapsed(), if got == want { "" } else { &got });
                bad += (got != want) as u32;
            }
        }
        println!("{bad} wrong");
    }

    /// Made-up servers in the game's own font (READ_FONT, the folder Roblox has it in). Prints what was read wrong.
    #[test]
    #[ignore]
    fn drawn() {
        use windows_sys::Win32::Graphics::Gdi::*;
        let folder = std::env::var("READ_FONT").unwrap();
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let names = [
            "Glowing Amethyst Mantis", "Frozen Auburn Lightborn", "Silent Crimson Owl", "Hollow Ivory Lich", "Wild Ochre Jellyfish", "Old Iron Quill", "Brilliant Violet Illusion", "Little Lilac Lion",
            "Obsidian Oasis", "Swift Copper Kestrel", "Grim Cobalt Wolf", "Fiery Vermilion Fox", "Icy Azure Eagle", "Zealous Umber Ibis", "Quiet Olive Moth", "Sullen Scarlet Echo",
        ];
        let regions = ["Netherlands", "Germany", "Virginia, US", "Singapore"];
        let ages = ["0d 0h 0m", "0d 0h 12m", "1d 13h 47m", "0d 21h 5m", "2d 10h 38m"];
        let (mut bad, mut none, mut all) = (0, 0, 0);
        unsafe {
            for f in ["Regular", "Semibold", "Bold"] {
                assert!(AddFontResourceExW(wide(&format!("{folder}/SourceSansPro-{f}.ttf")).as_ptr(), FR_PRIVATE, std::ptr::null()) > 0);
            }
            for (n, name) in names.iter().enumerate() {
                for px in [15, 18, 22, 27] {
                    for back in [0x004a4a, 0x7a8a8a, 0xa0b0b0, 0xc8d0d0] {
                        let (w, h) = (px * 45, px * 14);
                        let mut bi: BITMAPINFO = std::mem::zeroed();
                        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
                        let mut bits = std::ptr::null_mut();
                        let dc = CreateCompatibleDC(std::ptr::null_mut());
                        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                        let old = SelectObject(dc, bmp);
                        std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize).fill(back);
                        SetBkMode(dc, TRANSPARENT as i32);
                        let write = |x: i32, y: i32, face: &str, color: u32, s: &str| {
                            let f = CreateFontW(-px, 0, 0, 0, if face.contains("Semi") { 600 } else { 400 }, 0, 0, 0, 0, 0, 0, ANTIALIASED_QUALITY as u32, 0, wide(face).as_ptr());
                            let (old, t) = (SelectObject(dc, f), wide(s));
                            // The game draws a dark edge around it.
                            for (dx, dy, c) in [(-1, 0, 0x202020), (1, 0, 0x202020), (0, -1, 0x202020), (0, 1, 0x202020), (0, 0, color)] {
                                SetTextColor(dc, c);
                                TextOutW(dc, x + dx, y + dy, t.as_ptr(), t.len() as i32 - 1);
                            }
                            let mut size = std::mem::zeroed();
                            GetTextExtentPoint32W(dc, t.as_ptr(), t.len() as i32 - 1, &mut size);
                            DeleteObject(SelectObject(dc, old));
                            x + size.cx
                        };
                        let (bold, thin, row) = ("Source Sans Pro Semibold", "Source Sans Pro", px + px / 8);
                        let (region, age) = (regions[n % 4], ages[(n + px as usize) % 5]);
                        let end = write(px * 8, px, bold, 0xf0c8d0, name);
                        // The question mark in its circle.
                        let pen = SelectObject(dc, GetStockObject(WHITE_PEN));
                        SelectObject(dc, GetStockObject(GRAY_BRUSH));
                        Ellipse(dc, end + px / 4, px + px / 5, end + px / 4 + px * 4 / 5, px * 2);
                        SelectObject(dc, pen);
                        write(end + px * 2 / 5, px + px / 12, bold, 0xe0e0e0, "?");
                        write(px * 8, px + row, thin, 0xe0e0e0, region);
                        let clock = write(px * 8, px + row * 2, thin, 0xe0e0e0, &format!("{age} || 18:41 24 DEC"));
                        write(px * 8, px + row * 3, thin, 0xe0e0e0, "Dungeon: Some Place");
                        let second = (end + px * 3 / 2).max(clock + px / 2);
                        write(second, px, bold, 0xf0f0f0, "Dungeon");
                        write(second, px + row, thin, 0xe0e0e0, "pv_DEC_23_02:05a");
                        write(second, px + row * 2, thin, 0xe0e0e0, "Rootwatch, 1672 CE");
                        write(second + px * 9, px, bold, 0xf0f0f0, "Some One");
                        write(second + px * 9, px + row, thin, 0xe0e0e0, "12345678901:A|49 [Lv.17]");
                        GdiFlush();
                        let p = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize).to_vec();
                        SelectObject(dc, old);
                        DeleteObject(bmp);
                        DeleteDC(dc);
                        all += 1;
                        let want = format!("{name}|{region}|{age}");
                        match find(&p, w as usize, h as usize) {
                            Some(i) if format!("{}|{}|{}", i.name, i.region, i.up) == want => {}
                            Some(i) => {
                                bad += 1;
                                println!("{px} px on {back:06x}: {want} was read as {}|{}|{}", i.name, i.region, i.up);
                            }
                            None => {
                                none += 1;
                                println!("{px} px on {back:06x}: {want} wasn't found");
                            }
                        }
                    }
                }
            }
        }
        println!("{bad} wrong and {none} not found of {all}");
    }

    /// Whether a real window (SHOT_PID) gives details.
    #[test]
    #[ignore]
    fn real_window() {
        let pid: u32 = std::env::var("SHOT_PID").unwrap().parse().unwrap();
        for (hwnd, _) in crate::instance::windows().into_iter().filter(|w| w.1 == pid) {
            let (px, w, h) = crate::shot::picture(hwnd).unwrap();
            let t = std::time::Instant::now();
            println!("window {w}x{h}: {:?} in {:?}", find(&px, w, h), t.elapsed());
            for look in [Look::Plain, Look::Local] {
                let all = Reader::new().unwrap().lines(&px[..w * (h / 3)], w, h / 3, 2, look).unwrap();
                // Only what the details are recognized by.
                let [clock, year, level] = [|t: &str| uptime(t).is_some(), |t: &str| t.trim_end().ends_with("CE"), |t: &str| t.to_lowercase().contains("lv")].map(|f| all.iter().filter(|l| f(&join(l).text)).count());
                println!("  {look:?}: {} lines, clock {clock}, year {year}, level {level}, found {}", all.len(), parse(&all).is_some());
            }
        }
    }

    #[test]
    fn times() {
        assert_eq!(uptime("1d 2Oh Im || 1:02 3 JAN"), Some(("1d 20h 1m".into(), " || 1:02 3 JAN")));
        for bad in ["", "d h m", "Od Oh", "hello", "Old man", "12:30"] {
            assert!(uptime(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn pictures() {
        assert_eq!(double(&[0x10, 0x20], 2, 1), [0x10, 0x18, 0x20, 0x20, 0x10, 0x18, 0x20, 0x20]);
        assert_eq!(enlarge(&[0x10, 0x20], 2, 1, 2), double(&[0x10, 0x20], 2, 1));
        assert_eq!(enlarge(&[0x03_0000, 0x09_0006], 2, 1, 3)[..6], [0x03_0000, 0x05_0002, 0x07_0004, 0x09_0006, 0x09_0006, 0x09_0006]);
        assert_eq!(cut(&[0, 1, 2, 3, 4, 5, 6, 7, 8], 3, [1, 1, 3, 3]), [4, 5, 7, 8]);
        // Nothing to read is fine too.
        assert!(find(&[0x336699; 400 * 300], 400, 300).is_none());
    }
}
