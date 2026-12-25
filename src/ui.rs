//! Hand-drawn interface: GDI+ for smooth shapes, GDI for crisp text, one back buffer.
use crate::{
    backdrop::Backdrop, flags, history::{self, Entry}, motion::{self, mix, Turn}, skin::{Nav, Skin, SKINS},
    console::{mask, Level}, search::{Entry as Found, To}, instance::{Instance, View, HEAVY_MB, TRAIL}, settings::Opt,
    picker::{slid, to_rgb, Area, Picker, BASIC, SLIDE, SLOTS},
    theme::{self, show_color, parse_color, Active, Theme, BUILTIN, TOKENS}, App, Ask, Question,
};
use std::{mem::{size_of, zeroed}, ptr::null_mut, time::{Instant, SystemTime}};
use windows_sys::Win32::{Foundation::*, Graphics::{Gdi::*, GdiPlus::*}, UI::WindowsAndMessaging::{DrawIconEx, GetClientRect, DI_NORMAL}};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Dashboard,
    History,
    Flags,
    Configs,
    Appearance,
    Settings,
    /// What changed in each version. Not in the sidebar: Settings, the version number and updates lead here.
    News,
    #[cfg(feature = "dev")]
    Publish,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Menu {
    Clients,
    Theme,
    Base,
    Options,
    /// Results under the search box.
    Search,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Field {
    Color(usize),
    Css,
    /// All FastFlags as JSON.
    Json,
    Webhook,
    /// What to call the config being saved.
    Config,
    #[cfg(feature = "dev")]
    Repo,
    #[cfg(feature = "dev")]
    Token,
    #[cfg(feature = "dev")]
    Notes,
    Name,
    /// Label of the account a client uses.
    Label(u32),
    Accent,
    /// In the color picker: hex, red, green, blue.
    Pick(usize),
    /// Top right of the window.
    Search,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Launch,
    Open(u32),
    Toggle(u32),
    Stop(u32),
    Restart(u32),
    /// Into or out of the small window.
    Mini(bool),
    Hide,
    Dismiss,
    Go(Page),
    Menu(Menu),
    Select(Option<u32>),
    KillSelected,
    Theme(usize),
    Base(usize),
    Flip(Opt),
    /// Streamer mode and stream-proof together.
    Recording,
    PlayButton,
    /// Start with Windows.
    AtStart,
    CopyReport,
    OpenIssues,
    Fps(u32),
    Scrollback(i32),
    /// Another screenshot key.
    ShotKey(i32),
    /// Another key for the server's name.
    NameKey(i32),
    /// Another corner for toasts.
    Corner(i32),
    TestToast,
    ClearHistory,
    /// Days the playtime chart covers.
    Span(i64),
    /// Hovering a day in it.
    Day(usize),
    TestDiscord,
    Skin(usize),
    AskRestart,
    /// Yes to any other question.
    AskYes,
    AskLater,
    CopyConfig,
    PasteConfig,
    UndoConfig,
    SaveConfig,
    /// One of the saved configs.
    UseConfig(usize),
    ShareConfig(usize),
    DropConfig(usize),
    CheckUpdate,
    #[cfg(feature = "dev")]
    Dev(Dev),
    UseFlags,
    /// Another choice for one of `flags::SETTINGS`.
    Flag(usize, i32),
    LowFlags,
    ResetFlags,
    CopyFlags,
    PasteFlags,
    PickImage,
    DropImage,
    Blur(i32),
    Dim(i32),
    ClearConsole,
    CopyConsole,
    Edit(Field),
    /// Color picker for a theme color; `theme::N` is the settings page's accent.
    Swatch(usize),
    LabelColor(u32),
    Accent(usize),
    ResetAccent,
    /// Color picker: the square or hue bar, a ready-made color, keep it, finish.
    Drag(Area),
    PickColor(u32),
    KeepColor,
    PickOk,
    PickCancel,
    Nothing,
    SaveTheme,
    DeleteTheme,
    CopyTheme,
    PasteTheme,
    ClearTheme,
    /// One of the search results.
    Found(usize),
}

/// Buttons on the Publish page.
#[cfg(feature = "dev")]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dev {
    NewRepo,
    NewToken,
    Backup,
    Restore,
    Look,
    Publish,
    CopyLink,
}

impl Field {
    /// Has several lines.
    pub fn long(self) -> bool {
        #[cfg(feature = "dev")]
        if self == Field::Notes {
            return true;
        }
        matches!(self, Field::Css | Field::Json)
    }
    /// Words rather than code.
    pub fn prose(self) -> bool {
        #[cfg(feature = "dev")]
        if self == Field::Notes {
            return true;
        }
        matches!(self, Field::Name | Field::Label(_) | Field::Config | Field::Search)
    }
}

pub fn tip(a: Action) -> Option<&'static str> {
    Some(match a {
        Action::Launch => "Start another Roblox client",
        Action::Edit(Field::Label(_)) => "Label this account",
        Action::LabelColor(_) => "Pick the label's color",
        Action::ResetAccent => "Go back to the theme's own accent",
        Action::Menu(Menu::Clients) => "Choose which client the logs and Kill act on",
        Action::Toggle(_) => "Move between the desktop and the background",
        Action::Stop(_) => "Ends this client. Click twice.",
        Action::Restart(_) => "Close it and put it back in the same game. Click twice.",
        Action::Mini(true) => "Mini mode",
        Action::Mini(false) => "Back to the full window",
        Action::LowFlags => "Everything set for speed over looks",
        Action::ResetFlags => "Back to Roblox's defaults",
        Action::CopyFlags => "Copy them as JSON, the format Bloxstrap and Fishstrap use",
        Action::PasteFlags => "Replace them with JSON from the clipboard",
        Action::TestDiscord => "Sends a message to your channel",
        Action::CopyConfig => "Copies a code you can send to anyone with LomaStrap",
        Action::PasteConfig => "Shows what's in the code on your clipboard before using it",
        Action::ShareConfig(_) => "Copy this config's code",
        Action::DropConfig(_) => "Deletes this config. Click twice.",
        Action::ClearHistory => "Forget every finished session. Click twice.",
        Action::ClearConsole => "Empty the logs",
        Action::CopyConsole => "Copy the lines shown",
        Action::Swatch(_) => "Pick a color",
        Action::CopyTheme => "Copy this theme as JSON",
        Action::PasteTheme => "Load a theme from the clipboard",
        Action::ClearTheme => "Remove every change from the custom theme",
        Action::SaveTheme => "Save under this name",
        Action::DeleteTheme => "Delete the saved theme in use",
        Action::CopyReport => "Nothing is sent. You paste it yourself.",
        Action::OpenIssues => "Opens LomaStrap's page on GitHub",
        Action::Go(Page::News) => "What's new",
        Action::PlayButton => "Changes which app opens roblox.com links",
        _ => return None,
    })
}

pub const UI: usize = 0;
pub const BOLD: usize = 1;
pub const TITLE: usize = 2;
pub const SMALL: usize = 3;
pub const MONO: usize = 4;
pub const ICON: usize = 5;
pub const TINY: usize = 6;
/// The color picker's target when it colors a label.
pub const LABEL: usize = theme::N + 1;

pub fn fonts(t: &Theme, k: f32) -> [HFONT; 7] {
    let f = |px: f32, w: u32, face: &str| unsafe {
        CreateFontW(-(px * k) as i32, 0, 0, 0, w as i32, 0, 0, 0, DEFAULT_CHARSET as _, 0, 0, CLEARTYPE_QUALITY as _, 0, crate::util::wide(face).as_ptr())
    };
    [f(13.0, 400, &t.font), f(13.0, 600, &t.font), f(20.0, 600, &t.font), f(12.0, 400, &t.font), f(12.0, 400, &t.mono), f(16.0, 400, "Segoe MDL2 Assets"), f(11.0, 400, "Segoe MDL2 Assets")]
}

/// ARGB to the 0xBBGGRR order GDI wants.
pub const fn gdi(c: u32) -> u32 {
    (c & 0xff) << 16 | c & 0xff00 | c >> 16 & 0xff
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}
fn wd(r: RECT) -> i32 {
    r.right - r.left
}
fn ht(r: RECT) -> i32 {
    r.bottom - r.top
}
fn inset(r: RECT, x: i32, y: i32) -> RECT {
    RECT { left: r.left + x, top: r.top + y, right: r.right - x, bottom: r.bottom - y }
}

struct Regions {
    side: RECT,
    /// Everything right of the sidebar, above the message bar.
    main: RECT,
    bar: RECT,
    /// Page title, for looks that have one.
    title: Option<RECT>,
    search: RECT,
}
fn regions(r: RECT, k: f32, bar: bool, skin: &Skin) -> Regions {
    let s = |v: f32| (v * k) as i32;
    let edge = s(12.0);
    let r = inset(r, edge, edge);
    let floor = r.bottom - if bar { s(38.0) + edge } else { 0 };
    if skin.nav == Nav::Top {
        let side = RECT { bottom: r.top + s(50.0), ..r };
        let search = rect(r.right - s(206.0), r.top + s(10.0), s(196.0), s(30.0));
        return Regions { side, main: RECT { top: side.bottom + edge, bottom: floor, ..r }, bar: RECT { top: r.bottom - s(38.0), ..r }, title: None, search };
    }
    let left = r.left + s(match skin.nav {
        Nav::Fluent => 186.0,
        Nav::Rail => 60.0,
        Nav::Text => 150.0,
        _ => 170.0,
    });
    let search = rect(r.right - s(240.0), r.top + s(3.0), s(240.0), s(30.0));
    let title = RECT { left: left + edge + s(4.0), top: r.top, right: search.left - edge, bottom: r.top + s(36.0) };
    Regions {
        side: RECT { right: left, ..r },
        main: RECT { left: left + edge, top: title.bottom + s(8.0), bottom: floor, ..r },
        bar: RECT { left: left + edge, top: r.bottom - s(38.0), ..r },
        title: Some(title),
        search,
    }
}

pub struct Row {
    pub all: RECT,
    pub picture: RECT,
    /// A big card rather than a row.
    card: bool,
}
pub struct Dash {
    pub card: RECT,
    /// One per client; `None` while scrolled out of view.
    pub rows: Vec<Option<Row>>,
    pub first: usize,
    pub fit: usize,
    /// Clients the list moves by when it scrolls.
    pub step: usize,
    /// The furthest `first` can be.
    last: usize,
    logs: RECT,
}

/// Where everything on the dashboard goes. The list scrolls by whole rows, so previews never need clipping.
pub fn dash(client: RECT, n: usize, k: f32, logs: bool, bar: bool, first: usize, skin: &Skin) -> Dash {
    let s = |v: f32| (v * k) as i32;
    let m = regions(client, k, bar, skin).main;
    let (head, pad, row, gap) = (s(56.0), s(14.0), s(70.0), s(8.0));
    let room = if logs { ht(m) * 57 / 100 } else { ht(m) };
    if skin.grid {
        // Cards as big as the height allows, but never so wide that one alone looks lost.
        let (gap, below, most, least) = (s(12.0), s(136.0), s(400.0), s(250.0));
        let (w, h) = (wd(m) - pad * 2 - s(14.0), room - head - pad);
        let ph = (h - below).min((most - s(24.0)) * 9 / 16).max(s(48.0));
        let want = (ph * 16 / 9 + s(24.0)).clamp(least, most);
        let cols = ((w + gap) / (want + gap)).max(1);
        let (cw, ch) = (((w + gap) / cols - gap).min(most), ph + below);
        let lines = ((h + gap) / (ch + gap)).max(1);
        let (cols, fit) = (cols as usize, (cols * lines) as usize);
        let last = n.div_ceil(cols).saturating_sub(lines as usize) * cols;
        let first = (first / cols * cols).min(last);
        let rows = (0..n)
            .map(|i| {
                (i >= first && i < first + fit).then(|| {
                    let at = (i - first) as i32;
                    let all = rect(m.left + pad + at % cols as i32 * (cw + gap), m.top + head + at / cols as i32 * (ch + gap), cw, ch);
                    Row { all, picture: rect(all.left + s(12.0), all.top + s(12.0), cw - s(24.0), ph), card: true }
                })
            })
            .collect();
        let card = RECT { bottom: if logs { m.top + head + pad + lines * (ch + gap) - gap } else { m.bottom }, ..m };
        return Dash { card, rows, first, fit, step: cols, last, logs: RECT { top: card.bottom + s(12.0), ..m } };
    }
    let fit = ((room - head - pad + gap) / (row + gap)).max(1) as usize;
    let first = first.min(n.saturating_sub(fit));
    let h = if logs { head + pad + fit as i32 * (row + gap) - gap } else { ht(m) };
    let card = RECT { bottom: m.top + h, ..m };
    let w = wd(card) - pad * 2 - if n > fit { s(14.0) } else { 0 };
    let rows = (0..n)
        .map(|i| {
            (i >= first && i < first + fit).then(|| {
                let all = rect(card.left + pad, card.top + head + (i - first) as i32 * (row + gap), w, row);
                Row { all, picture: rect(all.left + s(18.0), all.top + s(8.0), s(96.0), s(54.0)), card: false }
            })
        })
        .collect();
    Dash { card, rows, first, fit, step: 1, last: n.saturating_sub(fit), logs: RECT { top: card.bottom + s(12.0), ..m } }
}

pub fn dash_of(app: &App, client: RECT) -> Dash {
    dash(client, app.instances.len(), app.scale, app.settings.is(Opt::ShowConsole), banner(app).is_some(), app.list_scroll, app.skin())
}

pub type Hits = Vec<(RECT, Action)>;

/// Something on a page that search can find.
struct Mark {
    title: String,
    about: String,
    top: i32,
    /// Heads a card; what follows belongs to it.
    section: bool,
}

struct Canvas<'a> {
    dc: HDC,
    g: *mut GpGraphics,
    k: f32,
    t: &'a Theme,
    hits: Hits,
    hover: Option<Action>,
    clip: Option<RECT>,
    /// Switch that was just flipped, and how far its knob has come.
    moved: Option<(Action, f32)>,
    fonts: [HFONT; 7],
    /// Collects what's on the page, while someone wants to know.
    marks: Option<std::cell::RefCell<Vec<Mark>>>,
    /// Title of the setting search just went to.
    glow: Option<&'a str>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Primary,
    Plain,
}

impl Canvas<'_> {
    fn s(&self, v: f32) -> i32 {
        (v * self.k) as i32
    }
    fn c(&self, i: usize) -> u32 {
        self.t.c[i]
    }

    fn set_clip(&mut self, r: Option<RECT>) {
        self.clip = r;
        unsafe {
            GdipFlush(self.g, FlushIntentionSync);
            match r {
                Some(r) => {
                    GdipSetClipRectI(self.g, r.left, r.top, wd(r), ht(r), CombineModeReplace);
                    let h = CreateRectRgn(r.left, r.top, r.right, r.bottom);
                    SelectClipRgn(self.dc, h);
                    DeleteObject(h as _);
                }
                None => {
                    GdipResetClip(self.g);
                    SelectClipRgn(self.dc, null_mut());
                }
            }
        }
    }

    fn hit(&mut self, r: RECT, a: Action) {
        let r = self.clip.map_or(r, |c| RECT { left: r.left.max(c.left), top: r.top.max(c.top), right: r.right.min(c.right), bottom: r.bottom.min(c.bottom) });
        if r.right > r.left && r.bottom > r.top {
            self.hits.push((r, a));
        }
    }

    /// Lets search find this, and says which color its title gets.
    fn mark(&self, title: &str, about: &str, top: i32, section: bool) -> u32 {
        if let Some(m) = &self.marks {
            m.borrow_mut().push(Mark { title: title.into(), about: about.into(), top, section });
        }
        self.c(if self.glow == Some(title) { theme::ACCENT } else { theme::TEXT })
    }

    /// Scrolled out of sight, so not worth drawing.
    fn unseen(&self, r: RECT) -> bool {
        self.clip.is_some_and(|c| r.bottom <= c.top || r.top >= c.bottom)
    }

    fn shape(&self, r: RECT, radius: f32, fill: Option<u32>, line: Option<u32>) {
        if self.unseen(r) {
            return;
        }
        unsafe {
            let mut path = null_mut();
            GdipCreatePath(FillModeAlternate, &mut path);
            // Lines sit on pixel centres so they stay one crisp pixel.
            let e = if line.is_some() { 0.5 } else { 0.0 };
            let (x, y, w, h) = (r.left as f32 + e, r.top as f32 + e, wd(r) as f32 - e * 2.0, ht(r) as f32 - e * 2.0);
            let d = (radius * 2.0 * self.k).min(w).min(h);
            if d < 1.0 {
                GdipAddPathRectangle(path, x, y, w, h);
            } else {
                GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
                GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
                GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
                GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
                GdipClosePathFigure(path);
            }
            if let Some(c) = fill {
                let mut b = null_mut();
                GdipCreateSolidFill(c, &mut b);
                GdipFillPath(self.g, b as _, path);
                GdipDeleteBrush(b as _);
            }
            if let Some(c) = line {
                let mut p = null_mut();
                GdipCreatePen1(c, 1.0, UnitPixel, &mut p);
                GdipDrawPath(self.g, p, path);
                GdipDeletePen(p);
            }
            GdipDeletePath(path);
        }
    }
    fn fill(&self, r: RECT, radius: f32, c: u32) {
        self.shape(r, radius, Some(c), None);
    }
    fn polyline(&self, pts: &[(f32, f32)], o: (i32, i32), c: u32) {
        unsafe {
            let mut p = null_mut();
            GdipCreatePen1(c, 1.5 * self.k, UnitPixel, &mut p);
            for w in pts.windows(2) {
                let f = |q: (f32, f32)| (o.0 as f32 + q.0 * self.k, o.1 as f32 + q.1 * self.k);
                let (a, b) = (f(w[0]), f(w[1]));
                GdipDrawLine(self.g, p, a.0, a.1, b.0, b.1);
            }
            GdipDeletePen(p);
        }
    }

    fn text_flags(&self, t: &str, mut r: RECT, font: usize, c: u32, flags: u32) {
        if t.is_empty() || self.unseen(r) { // Windows may read past an empty string.
            return;
        }
        let mut w: Vec<u16> = t.encode_utf16().collect();
        unsafe {
            GdipFlush(self.g, FlushIntentionSync);
            SelectObject(self.dc, self.fonts[font] as _);
            SetTextColor(self.dc, gdi(c));
            DrawTextW(self.dc, w.as_mut_ptr(), w.len() as i32, &mut r, flags | DT_NOPREFIX);
        }
    }
    fn text(&self, t: &str, r: RECT, font: usize, c: u32, align: u32) {
        self.text_flags(t, r, font, c, align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    }
    fn width(&self, t: &str, font: usize) -> i32 {
        if t.is_empty() {
            return 0;
        }
        let w: Vec<u16> = t.encode_utf16().collect();
        unsafe {
            let mut z = zeroed::<SIZE>();
            SelectObject(self.dc, self.fonts[font] as _);
            GetTextExtentPoint32W(self.dc, w.as_ptr(), w.len() as i32, &mut z);
            z.cx
        }
    }

    fn button(&mut self, r: RECT, label: &str, a: Action, kind: Kind) {
        let hot = self.hover == Some(a);
        let radius = self.t.radius * 0.75;
        match kind {
            Kind::Primary => self.fill(r, radius, self.c(theme::ACCENT)),
            Kind::Plain => self.shape(r, radius, Some(self.c(theme::INPUT)), Some(self.c(theme::STRONG))),
        }
        if hot {
            self.fill(r, radius, if kind == Kind::Plain { self.c(theme::ACTIVE) } else { 0x2effffff });
        }
        let ink = if kind == Kind::Plain { theme::TEXT } else { theme::ON_ACCENT };
        self.text(label, r, BOLD, self.c(ink), DT_CENTER);
        self.hit(r, a);
    }

    fn icon_button(&mut self, r: RECT, icon: &str, a: Action, kind: Kind) {
        self.button(r, "", a, kind);
        self.text(icon, r, ICON, self.c(if kind == Kind::Plain { theme::TEXT } else { theme::ON_ACCENT }), DT_CENTER);
    }

    /// Line of readings, oldest on the left, faintly filled below.
    fn graph(&self, r: RECT, points: &std::collections::VecDeque<u32>, most: usize, top: f32, ink: u32) {
        if points.len() < 2 {
            return;
        }
        let (step, h) = (wd(r) as f32 / (most - 1) as f32, ht(r) as f32);
        let from = r.right as f32 - step * (points.len() - 1) as f32;
        let mut p: Vec<PointF> = points.iter().enumerate().map(|(i, v)| PointF { X: from + step * i as f32, Y: r.bottom as f32 - (*v as f32 / top).min(1.0) * h }).collect();
        unsafe {
            let mut pen = null_mut();
            GdipCreatePen1(ink, 1.3 * self.k, UnitPixel, &mut pen);
            GdipDrawLines(self.g, pen, p.as_ptr(), p.len() as i32);
            GdipDeletePen(pen);
            p.push(PointF { X: r.right as f32, Y: r.bottom as f32 });
            p.push(PointF { X: from, Y: r.bottom as f32 });
            let mut b = null_mut();
            GdipCreateSolidFill(ink & 0xff_ffff | 0x28 << 24, &mut b);
            GdipFillPolygon(self.g, b as _, p.as_ptr(), p.len() as i32, FillModeAlternate);
            GdipDeleteBrush(b as _);
        }
    }

    /// Button that opens a menu below itself.
    fn dropdown(&mut self, r: RECT, label: &str, m: Menu) {
        let hot = self.hover == Some(Action::Menu(m));
        self.shape(r, self.t.radius * 0.75, Some(self.c(theme::INPUT)), Some(self.c(if hot { theme::ACCENT } else { theme::STRONG })));
        self.text(label, RECT { left: r.left + self.s(10.0), right: r.right - self.s(26.0), ..r }, UI, self.c(theme::TEXT), DT_LEFT);
        self.polyline(&[(0.0, 0.0), (4.0, 4.0), (8.0, 0.0)], (r.right - self.s(19.0), (r.top + r.bottom) / 2 - self.s(2.0)), self.c(theme::MUTED));
        self.hit(r, Action::Menu(m));
    }

    fn switch(&mut self, row: RECT, on: bool, a: Action) {
        let (w, h) = (self.s(34.0), self.s(18.0));
        let r = rect(row.right - w, (row.top + row.bottom - h) / 2, w, h);
        let line = if self.hover == Some(a) { theme::ACCENT } else { theme::STRONG };
        let done = self.moved.filter(|m| m.0 == a).map_or(1.0, |m| m.1);
        let t = if on { done } else { 1.0 - done };
        self.shape(r, 9.0, Some(mix(self.c(theme::INPUT), self.c(theme::ACCENT), t)), Some(self.c(line)));
        let m = self.s(4.0);
        let d = h - m * 2;
        let x = r.left + m + ((w - m * 2 - d) as f32 * t).round() as i32;
        self.fill(rect(x, r.top + m, d, d), 9.0, mix(self.c(theme::MUTED), self.c(theme::ON_ACCENT), t));
        self.hit(row, a); // The whole row is the target.
    }

    fn field(&mut self, r: RECT, value: &str, hint: &str, f: Field, editing: bool) {
        let hot = self.hover == Some(Action::Edit(f));
        self.shape(r, self.t.radius * 0.6, Some(self.c(theme::INPUT)), Some(self.c(if editing || hot { theme::ACCENT } else { theme::BORDER })));
        if !editing {
            let (t, ink) = if value.is_empty() { (hint, theme::FAINT) } else { (value, theme::TEXT) };
            let font = if f.prose() { UI } else { MONO };
            if f.long() {
                self.text_flags(t, inset(r, self.s(10.0), self.s(8.0)), font, self.c(ink), DT_LEFT | DT_EDITCONTROL);
            } else {
                self.text(t, inset(r, self.s(9.0), 0), font, self.c(ink), DT_LEFT);
            }
        }
        self.hit(r, Action::Edit(f));
    }

    fn label(&self, row: RECT, title: &str, about: &str, room: i32) {
        let r = RECT { right: row.right - room, ..row };
        let mid = (row.top + row.bottom) / 2;
        let ink = self.mark(title, about, row.top, false);
        self.text(title, RECT { top: mid - self.s(18.0), bottom: mid, ..r }, BOLD, ink, DT_LEFT);
        self.text(about, RECT { top: mid, bottom: mid + self.s(17.0), ..r }, SMALL, self.c(theme::MUTED), DT_LEFT);
    }
}

impl Canvas<'_> {
    fn panel(&self, r: RECT) {
        self.shape(r, self.t.radius, Some(self.c(theme::CARD)), Some(self.c(theme::BORDER)));
    }
    /// Card title with its icon.
    fn heading(&self, card: RECT, icon: &str, title: &str) {
        let r = rect(card.left + self.s(16.0), card.top, wd(card) - self.s(32.0), self.s(56.0));
        self.text(icon, r, ICON, self.c(theme::ACCENT), DT_LEFT);
        self.text(title, RECT { left: r.left + self.s(28.0), ..r }, BOLD, self.c(theme::TEXT), DT_LEFT);
    }
    fn badge(&self, r: RECT, label: &str, ink: u32) {
        let tint = |a: u32| Some(ink & 0xff_ffff | a << 24);
        self.shape(r, 99.0, tint(0x22), tint(0x70));
        self.text(label, r, SMALL, ink, DT_CENTER);
    }
    fn swatch(&mut self, r: RECT, color: u32, chosen: bool, a: Action) {
        let line = if chosen || self.hover == Some(a) { theme::TEXT } else { theme::STRONG };
        self.shape(r, self.t.radius * 0.5, Some(color | 0xff00_0000), Some(self.c(line)));
        if chosen {
            self.shape(inset(r, -self.s(3.0), -self.s(3.0)), self.t.radius * 0.8, None, Some(self.c(theme::TEXT)));
        }
        self.hit(r, a);
    }
}

impl Canvas<'_> {
    /// Rectangle fading from `a` to `b`, sideways or downwards.
    fn fade(&self, r: RECT, a: u32, b: u32, down: bool) {
        unsafe {
            // A pixel larger than the shape: GDI+ wraps the first color round at the very edge.
            let f = RectF { X: r.left as f32 - 1.0, Y: r.top as f32 - 1.0, Width: wd(r) as f32 + 2.0, Height: ht(r) as f32 + 2.0 };
            let mut p = null_mut();
            GdipCreateLineBrushFromRect(&f, a, b, if down { LinearGradientModeVertical } else { LinearGradientModeHorizontal }, WrapModeTileFlipXY, &mut p);
            GdipFillRectangleI(self.g, p as _, r.left, r.top, wd(r), ht(r));
            GdipDeleteBrush(p as _);
        }
    }
    fn ring(&self, x: i32, y: i32, size: f32) {
        for (d, ink) in [(size, 0xff000000), (size - 2.0, 0xffffffff)] {
            let n = self.s(d);
            self.shape(rect(x - n / 2, y - n / 2, n, n), 99.0, None, Some(ink));
        }
    }
}

/// Where the panel in front goes: the color picker or the question.
fn front_at(app: &App, r: RECT) -> RECT {
    let (w, h) = if app.picker.is_some() { (552.0, 384.0) } else { (430.0, app.ask.as_ref().map_or(196.0, |a| wording(app, a).height())) };
    let (w, h) = ((w * app.scale) as i32, (h * app.scale) as i32);
    rect((r.left + r.right - w) / 2, (r.top + r.bottom - h) / 2, w, h)
}

/// Puts a picture out of focus: blurs a quarter-size copy, then stretches that back over it.
fn soften(px: &mut [u32], w: usize, h: usize, scale: f32) {
    const Q: usize = 4;
    if w < Q || h < Q || px.len() != w * h {
        return;
    }
    let (sw, sh) = (w.div_ceil(Q), h.div_ceil(Q));
    let mut a = vec![[0u32; 3]; sw * sh];
    for (y, row) in a.chunks_exact_mut(sw).enumerate() {
        for (x, o) in row.iter_mut().enumerate() {
            let (mut sum, mut n) = ([0u32; 3], 0);
            for line in px[y * Q * w..].chunks(w).take(Q.min(h - y * Q)) {
                for p in &line[x * Q..(x * Q + Q).min(w)] {
                    sum = [sum[0] + (p & 255), sum[1] + (p >> 8 & 255), sum[2] + (p >> 16 & 255)];
                    n += 1;
                }
            }
            *o = sum.map(|s| s * 16 / n); // Sixteenths, so rounding doesn't show as bands.
        }
    }
    let r = ((2.6 * scale) as usize).max(1);
    let mut b = vec![[0u32; 3]; a.len()];
    // Two box blurs each way, writing sideways so both directions run along rows.
    let pass = |src: &[[u32; 3]], out: &mut [[u32; 3]], w: usize, h: usize| {
        for (y, row) in src.chunks_exact(w).enumerate() {
            let at = |x: isize| row[x.clamp(0, w as isize - 1) as usize];
            let mut sum = [0u32; 3];
            for x in -(r as isize)..=r as isize {
                (0..3).for_each(|i| sum[i] += at(x)[i]);
            }
            for x in 0..w {
                out[x * h + y] = sum.map(|s| s / (2 * r as u32 + 1));
                let (new, old) = (at((x + r + 1) as isize), at(x as isize - r as isize));
                (0..3).for_each(|i| sum[i] = sum[i] + new[i] - old[i]);
            }
        }
    };
    for _ in 0..2 {
        pass(&a, &mut b, sw, sh);
        pass(&b, &mut a, sh, sw);
    }
    // Position in the small picture, in 1/8 of its pixels.
    let spot = |v: usize, most: usize| {
        let p = (v * 2 + 1).saturating_sub(Q);
        ((p / (2 * Q)).min(most - 1), (p / (2 * Q) + 1).min(most - 1), (p % (2 * Q)) as u32)
    };
    let xs: Vec<_> = (0..w).map(|x| spot(x, sw)).collect();
    for (y, line) in px.chunks_exact_mut(w).enumerate() {
        let (t, u, fy) = spot(y, sh);
        let (top, low) = (&a[t * sw..(t + 1) * sw], &a[u * sw..(u + 1) * sw]);
        for (o, &(l, r, fx)) in line.iter_mut().zip(&xs) {
            let v = |i: usize| ((top[l][i] * (8 - fx) + top[r][i] * fx) * (8 - fy) + (low[l][i] * (8 - fx) + low[r][i] * fx) * fy) >> 10;
            *o = v(2) << 16 | v(1) << 8 | v(0);
        }
    }
}

/// What a question says.
struct Wording {
    icon: &'static str,
    title: String,
    lines: Vec<String>,
    small: &'static str,
    yes: (String, Action),
}
impl Wording {
    fn height(&self) -> f32 {
        62.0 + 20.0 * self.lines.len() as f32 + 24.0 + 70.0
    }
}

fn wording(app: &App, a: &Ask) -> Wording {
    match &a.about {
        Question::Restart { what, pids } => {
            let n = pids.len();
            Wording {
                icon: "\u{E72C}",
                title: "Restart for changes".into(),
                lines: vec![
                    format!("Roblox only reads the {what} when it starts."),
                    if n == 1 { "1 open client still has the old settings.".into() } else { format!("{n} open clients still have the old settings.") },
                ],
                small: "Anyone in a game goes back to the same server.",
                yes: (if n == 1 { "Restart client".into() } else { format!("Restart {n} clients") }, Action::AskRestart),
            }
        }
        Question::Config(new) => Wording {
            icon: "\u{E8F1}",
            title: "Use this config?".into(),
            lines: new.summary(),
            small: "Replaces your setup. Undo is on the Configs page.",
            yes: ("Use it".into(), Action::AskYes),
        },
        Question::Update { version, notes } => {
            let mut lines: Vec<String> = notes.lines().map(str::trim).filter(|l| !l.is_empty()).take(5).map(str::to_string).collect();
            if lines.is_empty() {
                lines.push("It's downloaded and checked.".into());
            }
            Wording {
                icon: "\u{E896}",
                title: format!("Version {version} is ready"),
                lines,
                small: if app.instances.is_empty() { "Or it starts by itself the next time you open LomaStrap." } else { "Your clients stay open and come to the desktop." },
                yes: ("Restart now".into(), Action::AskYes),
            }
        }
        #[cfg(feature = "dev")]
        Question::Publish(version) => Wording {
            icon: "\u{E724}",
            title: format!("Publish {version}?"),
            lines: vec![format!("It goes to {}.", app.dev.publisher.repo), "Everyone's LomaStrap will update to it.".into()],
            small: "To take something back, publish a newer version.",
            yes: ("Publish".into(), Action::AskYes),
        },
    }
}

/// The question, filling `b`.
fn ask(c: &mut Canvas, app: &App, b: RECT) {
    let Some(a) = &app.ask else { return };
    let w = wording(app, a);
    c.shape(b, c.t.radius, Some(c.c(theme::CARD) | 0xff00_0000), Some(c.c(theme::STRONG)));
    c.hit(b, Action::Nothing);
    let row = |y: f32, h: f32| rect(b.left + c.s(24.0), b.top + c.s(y), wd(b) - c.s(48.0), c.s(h));
    let t = row(22.0, 28.0);
    c.text(w.icon, t, ICON, c.c(theme::ACCENT), DT_LEFT);
    c.text(&w.title, RECT { left: t.left + c.s(30.0), ..t }, TITLE, c.c(theme::TEXT), DT_LEFT);
    for (i, l) in w.lines.iter().enumerate() {
        c.text(l, row(62.0 + 20.0 * i as f32, 20.0), UI, c.c(theme::TEXT), DT_LEFT);
    }
    c.text(w.small, row(66.0 + 20.0 * w.lines.len() as f32, 18.0), SMALL, c.c(theme::MUTED), DT_LEFT);
    let (y, h, right) = (b.bottom - c.s(54.0), c.s(34.0), b.right - c.s(24.0));
    c.button(rect(right - c.s(150.0), y, c.s(150.0), h), &w.yes.0, w.yes.1, Kind::Primary);
    c.button(rect(right - c.s(238.0), y, c.s(80.0), h), if matches!(a.about, Question::Restart { .. } | Question::Update { .. }) { "Later" } else { "Cancel" }, Action::AskLater, Kind::Plain);
}

/// The color picker's panel, filling `b`.
fn picker(c: &mut Canvas, app: &App, p: &Picker, b: RECT) {
    c.shape(b, c.t.radius, Some(c.c(theme::CARD) | 0xff00_0000), Some(c.c(theme::STRONG)));
    c.hit(b, Action::Nothing);
    let k = c.k;
    let at = |x: f32, y: f32, w: f32, h: f32| {
        let s = |v: f32| (v * k) as i32;
        rect(b.left + s(x), b.top + s(y), s(w), s(h))
    };
    let name = match p.target {
        LABEL => "Label color",
        theme::N => "Accent",
        i => TOKENS[i].0,
    };
    c.text(name, at(20.0, 12.0, 512.0, 26.0), BOLD, c.c(theme::TEXT), DT_LEFT);

    let now = p.rgb();
    c.text("Basic colors", at(20.0, 44.0, 240.0, 20.0), SMALL, c.c(theme::MUTED), DT_LEFT);
    let cell = |i: usize, y: f32| at(20.0 + (i % 8) as f32 * 31.0, y + (i / 8) as f32 * 31.0, 24.0, 24.0);
    for (i, v) in BASIC.into_iter().enumerate() {
        c.swatch(cell(i, 68.0), v, v == now, Action::PickColor(v));
    }
    c.text("Custom colors", at(20.0, 262.0, 240.0, 20.0), SMALL, c.c(theme::MUTED), DT_LEFT);
    for i in 0..SLOTS {
        match app.themes.swatches.get(i) {
            Some(v) => c.swatch(cell(i, 288.0), *v, v & 0xff_ffff == now, Action::PickColor(v & 0xff_ffff)),
            None => c.shape(cell(i, 288.0), c.t.radius * 0.5, None, Some(c.c(theme::BORDER))),
        }
    }

    let q = at(285.0, 46.0, 214.0, 190.0);
    c.fade(q, 0xffffffff, 0xff00_0000 | to_rgb((p.hsv.0, 1.0, 1.0)), false);
    c.fade(q, 0, 0xff00_0000, true);
    c.hit(q, Action::Drag(Area::Square));
    let bar = at(510.0, 46.0, 22.0, 190.0);
    let edge = |i: i32| bar.top + ht(bar) * i / 6;
    for i in 0..6 {
        let part = RECT { top: edge(i), bottom: edge(i + 1), ..bar };
        c.fade(part, 0xff00_0000 | to_rgb((i as f32 * 60.0, 1.0, 1.0)), 0xff00_0000 | to_rgb(((i + 1) as f32 * 60.0 % 360.0, 1.0, 1.0)), true);
    }
    c.hit(bar, Action::Drag(Area::Hue));
    c.set_clip(Some(b));
    c.ring(q.left + (wd(q) as f32 * p.hsv.1) as i32, q.top + (ht(q) as f32 * (1.0 - p.hsv.2)) as i32, 14.0);
    let m = bar.top + (ht(bar) as f32 * p.hsv.0 / 360.0) as i32;
    let mark = rect(bar.left - c.s(3.0), m - c.s(3.0), wd(bar) + c.s(6.0), c.s(6.0));
    c.shape(mark, 3.0, None, Some(0xffffffff));
    c.set_clip(None);

    // Before on the left, after on the right.
    let old = at(285.0, 252.0, 32.0, 66.0);
    c.fill(old, 0.0, p.old | 0xff00_0000);
    c.fill(RECT { left: old.right, right: old.right + wd(old), ..old }, 0.0, now | 0xff00_0000);
    c.shape(RECT { right: old.right + wd(old), ..old }, 0.0, None, Some(c.c(theme::STRONG)));
    let mut entry = |label: &str, x: f32, y: f32, gap: f32, w: f32, v: String, f: usize| {
        c.text(label, at(x, y, gap, 28.0), SMALL, c.c(theme::MUTED), DT_LEFT);
        c.field(at(x + gap, y, w, 28.0), &v, "", Field::Pick(f), app.editing == Some(Field::Pick(f)));
    };
    entry("Hex", 361.0, 252.0, 28.0, 143.0, format!("#{now:06x}"), 0);
    for (i, l) in ["R", "G", "B"].into_iter().enumerate() {
        entry(l, 361.0 + i as f32 * 59.0, 290.0, 13.0, 40.0, (now >> (16 - i * 8) & 255).to_string(), i + 1);
    }
    c.button(at(285.0, 336.0, 112.0, 30.0), "Add to custom", Action::KeepColor, Kind::Plain);
    c.button(at(403.0, 336.0, 68.0, 30.0), "Cancel", Action::PickCancel, Kind::Plain);
    c.button(at(477.0, 336.0, 55.0, 30.0), "OK", Action::PickOk, Kind::Primary);
}

/// Stacks titled cards of rows down the settings page.
struct Flow {
    x: i32,
    y: i32,
    w: i32,
}
impl Flow {
    fn section(&mut self, c: &Canvas, title: &str, heights: &[f32]) -> Vec<RECT> {
        let ink = c.mark(title, "", self.y, true);
        c.text(title, rect(self.x, self.y, self.w, c.s(28.0)), BOLD, ink, DT_LEFT);
        self.y += c.s(32.0);
        let total: i32 = heights.iter().map(|h| c.s(*h)).sum();
        c.shape(rect(self.x, self.y, self.w, total), c.t.radius, Some(c.c(theme::CARD)), Some(c.c(theme::BORDER)));
        let mut y = self.y;
        let rows = heights
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let r = rect(self.x + c.s(14.0), y, self.w - c.s(28.0), c.s(*h));
                if i > 0 {
                    c.fill(RECT { bottom: y + 1, ..r }, 0.0, c.c(theme::BORDER));
                }
                y = r.bottom;
                r
            })
            .collect();
        self.y = y + c.s(20.0);
        rows
    }
}

/// Picture in ordinary memory: GDI+ draws there directly instead of fetching every touched pixel back from Windows.
pub struct Buffer {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}
impl Buffer {
    fn new(w: i32, h: i32) -> Self {
        let (w, h) = (w.max(1), h.max(1));
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut i: BITMAPINFO = zeroed();
            i.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..zeroed() };
            let mut bits = null_mut();
            let bmp = CreateDIBSection(dc, &i, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            Self { dc, bmp, old: SelectObject(dc, bmp as _), bits: bits as _, w, h }
        }
    }
    fn pixels(&mut self) -> &mut [u32] {
        if self.bits.is_null() {
            return &mut [];
        }
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize)
        }
    }
    pub fn dc(&self) -> HDC {
        self.dc
    }
    pub fn size(&self) -> (i32, i32) {
        (self.w, self.h)
    }
    fn show(&self, screen: HDC) {
        unsafe { BitBlt(screen, 0, 0, self.w, self.h, self.dc, 0, 0, SRCCOPY) };
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp as _);
            DeleteDC(self.dc);
        }
    }
}

fn draw(app: &App, b: &Buffer, t: &Theme, hover: Option<Action>, back: Back, f: impl FnOnce(&mut Canvas, RECT)) -> Hits {
    unsafe {
        let r = rect(0, 0, b.w, b.h);
        let old_font = GetCurrentObject(b.dc, OBJ_FONT as _);
        SetBkMode(b.dc, TRANSPARENT as _);
        let mut g = null_mut();
        GdipCreateFromHDC(b.dc, &mut g);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        let mut c = Canvas { dc: b.dc, g, k: app.scale, t, hits: Vec::new(), hover, clip: None, moved: app.moved.map(|(a, s)| (a, motion::at(s, motion::KNOB))), fonts: app.fonts, marks: None, glow: app.glow() };
        match back {
            Back::Keep => {}
            Back::Plain(color) => c.fill(r, 0.0, color | 0xff00_0000),
            Back::Picture(p) => {
                let mut i: BITMAPINFO = zeroed();
                i.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: p.w, biHeight: -p.h, biPlanes: 1, biBitCount: 32, ..zeroed() };
                // Same size nearly always; stretched only while the window is being resized.
                SetStretchBltMode(b.dc, COLORONCOLOR as _);
                StretchDIBits(b.dc, 0, 0, b.w, b.h, 0, 0, p.w, p.h, p.px.as_ptr() as _, &i, DIB_RGB_COLORS, SRCCOPY);
            }
        }
        GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
        f(&mut c, r);
        c.set_clip(None);
        let hits = std::mem::take(&mut c.hits);
        GdipDeleteGraphics(g);
        SelectObject(b.dc, old_font);
        hits
    }
}

fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut r = unsafe { zeroed() };
    unsafe { GetClientRect(hwnd, &mut r) };
    (r.right.max(1), r.bottom.max(1))
}

enum Back<'a> {
    /// Draws over what's there.
    Keep,
    Plain(u32),
    Picture(&'a Backdrop),
}

/// Returns true while something is still moving.
pub fn paint(app: &mut App, hwnd: HWND, screen: HDC) -> bool {
    let (w, h) = client_size(hwnd);
    let mut b = app.buffer.take().filter(|b| (b.w, b.h) == (w, h)).unwrap_or_else(|| {
        app.buffer_shown = false;
        Buffer::new(w, h)
    });
    if !app.fronted() {
        app.slide = None;
    }
    let sliding = slide(app, &mut b);
    let turning = !sliding && turn(app, &mut b);
    let scrolling = !sliding && !turning && app.step_scroll();
    if !sliding && !turning {
        page(app, &mut b, true);
    }
    let flipping = app.moved.is_some_and(|m| motion::at(m.1, motion::KNOB) < 1.0);
    if !flipping {
        app.moved = None;
    }
    b.show(screen);
    app.buffer = Some(b);
    app.buffer_shown = true;
    #[cfg(feature = "mock")]
    crate::util::dump("hits.txt", &app.hits);
    sliding || turning || scrolling || flipping
}

/// Puts one frame of a page change in `b`. False when none is going on.
fn turn(app: &mut App, b: &mut Buffer) -> bool {
    if std::mem::take(&mut app.turning) && app.buffer_shown {
        let from = b.pixels().to_vec();
        page(app, b, true); // Its buttons work from the first frame on.
        let still = app.skin().nav == Nav::Top || std::mem::take(&mut app.reskinned); // Only fades where the navigation would move along.
        let left = regions(rect(0, 0, b.w, b.h), app.scale, false, app.skin()).main.left;
        app.turn = Some(Turn::new(from, b.pixels().to_vec(), (b.w, b.h), left, if still { 0 } else { (14.0 * app.scale) as i32 }));
    }
    let on = app.turn.as_ref().is_some_and(|t| !t.done() && t.size() == (b.w, b.h) && !app.fronted());
    if on {
        #[cfg(feature = "mock")]
        let t0 = Instant::now();
        app.turn.as_ref().unwrap().frame(b.pixels());
        // The search box is the same on every page, so it stays put.
        let s = regions(rect(0, 0, b.w, b.h), app.scale, false, app.skin()).search;
        app.turn.as_ref().unwrap().hold(b.pixels(), (s.left, s.right), (s.top, s.bottom));
        #[cfg(feature = "mock")]
        crate::util::log("turn.txt", t0.elapsed().as_secs_f32() * 1000.0, 0);
    } else if app.turn.take().is_some() {
        app.resume = true; // Live pictures lie on top of everything, so they waited for the end.
    }
    on
}

/// Keeps the background picture ready for this window size.
fn backdrop(app: &mut App, w: i32, h: i32) {
    let (look, base) = (&app.themes.look, app.theme.c[theme::APP]);
    if look.file.is_empty() || app.mini {
        app.backdrop = None;
    } else if !(app.backdrop.as_ref().is_some_and(|b| b.fits(look, base, w, h) || app.sizing) || app.unreadable == look.file) {
        app.backdrop = Backdrop::build(look, base, w, h);
        if app.backdrop.is_none() {
            app.unreadable = look.file.clone(); // Don't try again sixty times a second.
        }
    }
}

fn page(app: &mut App, b: &mut Buffer, with_front: bool) {
    let asking = with_front && app.ask.is_some() && !app.mini;
    if !asking {
        app.soft = None;
    }
    // Moving the mouse over the question needn't draw and blur the whole page again.
    if app.soft.as_ref().is_some_and(|s| s.1 == (b.w, b.h) && s.2.elapsed().as_millis() < 950) {
        b.pixels().copy_from_slice(&app.soft.as_ref().unwrap().0);
        return question(app, b);
    }
    #[cfg(feature = "mock")]
    let t0 = Instant::now();
    let mut settings_height = app.settings_height;
    let seek = app.seek.take();
    let mut found = None;
    backdrop(app, b.w, b.h);
    app.refresh_stats();
    let mut t = app.theme.clone();
    let back = match &app.backdrop {
        Some(p) => {
            for i in [theme::SIDEBAR, theme::CARD, theme::PANEL, theme::STATUS] {
                t.c[i] = t.c[i] & 0xff_ffff | GLASS << 24;
            }
            Back::Picture(p)
        }
        None => Back::Plain(app.theme.c[theme::APP]),
    };
    app.hits = draw(app, b, &t, app.hover, back, |c, r| {
        let line = banner(app);
        if app.mini {
            return mini(c, app, r, line);
        }
        let g = regions(r, c.k, line.is_some(), app.skin());
        c.marks = seek.is_some().then(Default::default);
        if let Some(t) = g.title {
            c.text(PAGES[app.page as usize].1, t, TITLE, c.c(theme::TEXT), DT_LEFT);
        }
        match app.page {
            Page::Dashboard => dashboard(c, app, dash_of(app, r)),
            Page::History => settings_height = scrolled(c, app, g.main, history),
            Page::Flags => settings_height = scrolled(c, app, g.main, fast_flags),
            Page::Configs => settings_height = scrolled(c, app, g.main, configs),
            #[cfg(feature = "dev")]
            Page::Publish => settings_height = scrolled(c, app, g.main, publish),
            Page::Appearance => settings_height = scrolled(c, app, g.main, appearance),
            Page::Settings => settings_height = scrolled(c, app, g.main, settings),
            Page::News => settings_height = scrolled(c, app, g.main, news),
        }
        if let Some((m, title)) = c.marks.take().zip(seek.as_ref()) {
            found = m.into_inner().iter().find(|m| m.title == *title).map(|m| m.top - g.main.top);
        }
        sidebar(c, app, g.side);
        search_box(c, app, g.search);
        if let Some((t, ink)) = line {
            message(c, app, g.bar, &t, ink);
        }
        if let Some(p) = app.picker.as_ref().filter(|_| with_front) {
            c.hits.clear(); // Nothing behind it can be clicked.
            c.fill(r, 0.0, DIM << 24);
            c.hit(r, Action::PickCancel);
            picker(c, app, p, front_at(app, r));
        }
    });
    if let Some(y) = found {
        // Leaves some room above, so it's clear which card it is in.
        let to = (app.settings_scroll + y - (44.0 * app.scale) as i32).min(settings_height).max(0);
        app.settings_height = settings_height;
        if to != app.settings_scroll {
            app.jump(to);
            return page(app, b, with_front);
        }
    }
    if asking {
        let (w, h) = (b.w, b.h);
        soften(b.pixels(), w as usize, h as usize, app.scale);
        app.soft = Some((b.pixels().to_vec(), (w, h), Instant::now()));
        question(app, b);
    }
    app.settings_height = settings_height;
    #[cfg(feature = "mock")]
    let _ = std::fs::write(crate::util::data_dir().join("names.txt"), app.instances.iter().map(|i| format!("{} {} ({}) [{}]{}\n", i.pid, app.name_of(i), i.number, app.game_of(i), app.label_of(i.pid).map_or(String::new(), |l| format!(" <{}>", l.0)))).collect::<String>());
    #[cfg(feature = "mock")]
    crate::util::log("paint.txt", t0.elapsed().as_secs_f32() * 1000.0, app.settings_scroll);
}

/// Draws the question over the softened page.
fn question(app: &mut App, b: &Buffer) {
    app.hits = draw(app, b, &app.theme, app.hover, Back::Keep, |c, r| {
        c.fill(r, 0.0, DIM_SOFT << 24);
        c.hit(r, Action::AskLater);
        ask(c, app, front_at(app, r));
    });
}

/// How solid cards are over a background picture, out of 255.
const GLASS: u32 = 200;
/// How dark the page behind the color picker gets, out of 255.
const DIM: u32 = 150;
/// The same where it's out of focus too.
const DIM_SOFT: u32 = 90;
/// The blur covers what the panel moved in this long, like a camera shutter.
const SHUTTER: f32 = 0.014;

/// The page and the panel, each drawn once; every frame of the slide is put together from these.
pub struct Slide {
    size: (i32, i32),
    page: Vec<u32>,
    /// The page out of focus, and room to blend towards it; empty if it stays sharp.
    soft: Vec<u32>,
    blend: Vec<u32>,
    /// Premultiplied, so the rounded corners stay smooth.
    panel: Vec<u32>,
    at: RECT,
}

/// Puts one frame of the panel in front sliding up in `b`. False when it isn't sliding.
fn slide(app: &mut App, b: &mut Buffer) -> bool {
    let Some(shown) = app.front_shown().map(|s| *s) else { return false };
    if shown.is_some_and(|t| t.elapsed() >= SLIDE) || app.slide.as_ref().is_some_and(|s| s.size != (b.w, b.h)) {
        app.slide = None;
        if let Some(s) = app.front_shown() {
            s.get_or_insert_with(Instant::now);
        }
        return false;
    }
    if shown.is_some() && app.slide.is_none() {
        return false; // The window changed size on the way: it's simply there.
    }
    if app.slide.is_none() {
        page(app, b, false);
        app.hits.clear();
        let at = front_at(app, rect(0, 0, b.w, b.h));
        // Drawn on black and on white: the difference is how see-through each pixel is.
        let [black, white] = [0, 0xff_ffff].map(|back| {
            let mut s = Buffer::new(wd(at), ht(at));
            draw(app, &s, &app.theme, None, Back::Plain(back), |c, r| match &app.picker {
                Some(p) => picker(c, app, p, r),
                None => ask(c, app, r),
            });
            s.pixels().to_vec()
        });
        let panel = black.iter().zip(&white).map(|(k, w)| k & 0xff_ffff | (255 - (w >> 8 & 255).saturating_sub(k >> 8 & 255)) << 24).collect();
        let page = b.pixels().to_vec();
        let mut soft = Vec::new();
        if app.ask.is_some() {
            soft = page.clone();
            soften(&mut soft, b.w as usize, b.h as usize, app.scale);
        }
        app.slide = Some(Slide { size: (b.w, b.h), blend: soft.clone(), page, soft, panel, at });
        *app.front_shown().unwrap() = Some(Instant::now()); // Only now does the clock start.
    }
    let t = app.front_shown().and_then(|s| *s).map_or(0.0, |t| t.elapsed().as_secs_f32());
    let s = app.slide.as_mut().unwrap();
    if !s.soft.is_empty() {
        motion::cross(&mut s.blend, &s.page, &s.soft, slid(t));
    }
    let y = |t: f32| b.h + ((s.at.top - b.h) as f32 * slid(t)).round() as i32;
    let (top, from) = (y(t), y(t - SHUTTER));
    let (w, h) = s.size;
    compose(b.pixels(), if s.soft.is_empty() { &s.page } else { &s.blend }, (w, h), &s.panel, (s.at.left, wd(s.at), ht(s.at)), (top, from), 255 - (slid(t) * if s.soft.is_empty() { DIM } else { DIM_SOFT } as f32) as u32);
    #[cfg(feature = "mock")]
    {
        crate::util::log("frames.txt", t * 1000.0, top);
        crate::util::keep(b.pixels(), w, h, from - top);
    }
    true
}

/// Darkens the page and lays the panel over it, smeared evenly between its rows `from` and `top`.
fn compose(out: &mut [u32], page: &[u32], (w, h): (i32, i32), panel: &[u32], (x, pw, ph): (i32, i32, i32), (top, from): (i32, i32), light: u32) {
    if out.len() != page.len() || w < pw {
        return;
    }
    for (o, p) in out.iter_mut().zip(page) {
        *o = ((p & 0xff00ff) * light >> 8) & 0xff00ff | ((p >> 8 & 0xff) * light) & 0xff00;
    }
    let steps = (from - top).max(0) + 1;
    let share = 65536 / steps as u32;
    let row = |y: i32| (0..ph).contains(&y).then(|| &panel[(y * pw) as usize..((y + 1) * pw) as usize]);
    // Running totals of the panel rows that cross the current line while the shutter is open.
    let mut sum = vec![[0u32; 4]; pw as usize];
    for y in top..(top + ph + steps - 1).min(h) {
        if let Some(r) = row(y - top) {
            for (s, p) in sum.iter_mut().zip(r) {
                for (i, s) in s.iter_mut().enumerate() {
                    *s += p >> (i * 8) & 255;
                }
            }
        }
        if let Some(r) = row(y - top - steps) {
            for (s, p) in sum.iter_mut().zip(r) {
                for (i, s) in s.iter_mut().enumerate() {
                    *s -= p >> (i * 8) & 255;
                }
            }
        }
        if y < 0 {
            continue;
        }
        let start = (y * w + x) as usize;
        for (o, s) in out[start..start + pw as usize].iter_mut().zip(&sum) {
            let v = s.map(|s| (s * share + 32768) >> 16);
            let under = 256 - v[3] - (v[3] >> 7);
            let mix = |i: usize| (v[i] + ((*o >> (i * 8) & 255) * under >> 8)).min(255) << (i * 8);
            *o = mix(0) | mix(1) | mix(2);
        }
    }
}

/// In the order of `Page`.
const PAGES: &[(&str, &str, Page)] = &[
    ("\u{ECA5}", "Dashboard", Page::Dashboard), ("\u{E81C}", "History", Page::History), ("\u{E7C1}", "FastFlags", Page::Flags),
    ("\u{E8F1}", "Configs", Page::Configs), ("\u{E790}", "Appearance", Page::Appearance), ("\u{E713}", "Settings", Page::Settings),
    ("\u{E789}", "What's new", Page::News),
    #[cfg(feature = "dev")]
    ("\u{E724}", "Publish", Page::Publish),
];

/// Those with a place of their own in the sidebar.
fn tabs() -> impl Iterator<Item = &'static (&'static str, &'static str, Page)> {
    PAGES.iter().filter(|p| p.2 != Page::News)
}

fn sidebar(c: &mut Canvas, app: &App, r: RECT) {
    let nav = app.skin().nav;
    if nav != Nav::Fluent {
        c.shape(r, c.t.radius, Some(c.c(theme::SIDEBAR)), Some(c.c(theme::BORDER)));
    }
    let n = c.s(app.skin().logo());
    let logo = |c: &Canvas, x: i32, y: i32| unsafe {
        GdipFlush(c.g, FlushIntentionSync);
        DrawIconEx(c.dc, x, y, app.logo, n, n, 0, null_mut(), DI_NORMAL);
    };
    let version = if cfg!(feature = "dev") { concat!("v", env!("CARGO_PKG_VERSION"), " dev") } else { concat!("v", env!("CARGO_PKG_VERSION")) };
    let foot = RECT { top: r.bottom - c.s(32.0), ..r };
    let faint = if c.hover == Some(Action::Go(Page::News)) || app.page == Page::News { theme::TEXT } else { theme::FAINT };
    let mut y = match nav {
        Nav::Side => {
            logo(c, (r.left + r.right - n) / 2, r.top + c.s(18.0));
            c.text("LomaStrap", rect(r.left, r.top + c.s(26.0) + n, wd(r), c.s(28.0)), TITLE, c.c(theme::TEXT), DT_CENTER);
            c.text(version, foot, SMALL, c.c(faint), DT_CENTER);
            r.top + c.s(68.0) + n
        }
        Nav::Fluent => {
            logo(c, r.left + c.s(8.0), r.top + c.s(4.0));
            c.text("LomaStrap", rect(r.left + c.s(48.0), r.top + c.s(4.0), wd(r) - c.s(48.0), n), BOLD, c.c(theme::TEXT), DT_LEFT);
            c.text(version, RECT { left: r.left + c.s(12.0), ..foot }, SMALL, c.c(faint), DT_LEFT);
            r.top + c.s(50.0)
        }
        Nav::Rail => {
            logo(c, (r.left + r.right - n) / 2, r.top + c.s(12.0));
            r.top + c.s(62.0)
        }
        Nav::Text => {
            c.text("loma>", rect(r.left + c.s(14.0), r.top + c.s(12.0), wd(r) - c.s(20.0), c.s(26.0)), BOLD, c.c(theme::ACCENT), DT_LEFT);
            c.text(version, RECT { left: r.left + c.s(14.0), ..foot }, SMALL, c.c(faint), DT_LEFT);
            r.top + c.s(48.0)
        }
        Nav::Top => {
            logo(c, r.left + c.s(14.0), (r.top + r.bottom - n) / 2);
            c.text("LomaStrap", RECT { left: r.left + c.s(52.0), right: r.left + c.s(160.0), ..r }, BOLD, c.c(theme::TEXT), DT_LEFT);
            let mut x = r.left + c.s(170.0);
            let end = r.right - c.s(214.0); // The search box is there.
            // In a narrow window only the page in use keeps its name.
            let room = tabs().map(|p| c.width(p.1, BOLD) + c.s(52.0)).sum::<i32>() <= end - x;
            for &(icon, name, p) in tabs() {
                let on = app.page == p;
                let named = room || on;
                let b = rect(x, r.top, if named { c.width(name, BOLD) + c.s(52.0) } else { c.s(44.0) }, ht(r));
                let ink = c.c(if on || c.hover == Some(Action::Go(p)) { theme::TEXT } else { theme::MUTED });
                c.text(icon, RECT { left: b.left + c.s(12.0), ..b }, ICON, ink, DT_LEFT);
                if named {
                    c.text(name, RECT { left: b.left + c.s(36.0), ..b }, if on { BOLD } else { UI }, ink, DT_LEFT);
                }
                if on {
                    c.fill(rect(b.left + c.s(12.0), r.bottom - c.s(4.0), wd(b) - c.s(24.0), c.s(3.0)), 2.0, c.c(theme::ACCENT));
                }
                c.hit(b, Action::Go(p));
                x = b.right;
            }
            if end - c.s(8.0) - x > c.width(version, SMALL) {
                let v = RECT { right: end - c.s(8.0), left: end - c.s(8.0) - c.width(version, SMALL), ..r };
                c.text(version, v, SMALL, c.c(faint), DT_RIGHT);
                c.hit(v, Action::Go(Page::News));
            }
            return;
        }
    };
    if nav != Nav::Rail {
        c.hit(foot, Action::Go(Page::News));
    }
    for &(icon, name, p) in tabs() {
        let (on, hot) = (app.page == p, c.hover == Some(Action::Go(p)));
        let b = rect(r.left + c.s(8.0), y, wd(r) - c.s(16.0), c.s(if nav == Nav::Text { 28.0 } else { 38.0 }));
        let (mut ink, mut back) = (if on { theme::TEXT } else { theme::MUTED }, on.then_some(theme::ACTIVE).or(hot.then_some(theme::HOVER)));
        match nav {
            Nav::Text => {
                back = None;
                ink = if on { theme::ACCENT } else if hot { theme::TEXT } else { theme::MUTED };
                c.text(&format!("{} {}", if on { ">" } else { " " }, name.to_lowercase()), RECT { left: b.left + c.s(6.0), ..b }, if on { BOLD } else { UI }, c.c(ink), DT_LEFT);
            }
            Nav::Side | Nav::Rail if on => (ink, back) = (theme::ON_ACCENT, Some(theme::ACCENT)),
            _ => {}
        }
        if let Some(i) = back {
            c.fill(b, c.t.radius * 0.75, c.c(i));
        }
        if on && nav == Nav::Fluent {
            c.fill(rect(b.left, b.top + c.s(10.0), c.s(3.0), ht(b) - c.s(20.0)), 2.0, c.c(theme::ACCENT));
        }
        match nav {
            Nav::Rail => c.text(icon, b, ICON, c.c(ink), DT_CENTER),
            Nav::Text => {}
            _ => {
                c.text(icon, RECT { left: b.left + c.s(12.0), ..b }, ICON, c.c(ink), DT_LEFT);
                c.text(name, RECT { left: b.left + c.s(38.0), ..b }, if on { BOLD } else { UI }, c.c(ink), DT_LEFT);
            }
        }
        c.hit(b, Action::Go(p));
        y = b.bottom + c.s(if nav == Nav::Text { 2.0 } else { 6.0 });
    }
}

fn search_box(c: &mut Canvas, app: &App, r: RECT) {
    c.field(r, "", "", Field::Search, app.editing == Some(Field::Search));
    let y = RECT { left: r.left + c.s(10.0), right: r.left + c.s(28.0), ..r };
    c.text("\u{E721}", y, TINY, c.c(theme::MUTED), DT_LEFT);
    if app.editing != Some(Field::Search) {
        c.text("Search", RECT { left: r.left + c.s(29.0), ..r }, UI, c.c(theme::FAINT), DT_LEFT);
        c.text("Ctrl+F", RECT { right: r.right - c.s(10.0), ..r }, SMALL, c.c(theme::FAINT), DT_RIGHT);
    }
}

/// Everything search can find right now. Reads the settings off the pages themselves, so new ones are in by default.
pub fn searchable(app: &App) -> Vec<Found> {
    let mut all: Vec<Found> = PAGES.iter().map(|p| Found { title: p.1.into(), about: String::new(), place: "Page".into(), to: To::Page(p.2) }).collect();
    all.extend(app.instances.iter().filter(|i| !i.hwnd.is_null()).map(|i| Found {
        title: format!("{} ({})", app.name_of(i), i.number),
        about: format!("{} {}", app.game_of(i), app.label_of(i.pid).map_or("", |l| &l.0)),
        place: "Open client".into(),
        to: To::Client(i.pid),
    }));
    all.extend(menu_items(app, Menu::Options).into_iter().map(|i| Found { title: i.label, about: String::new(), place: "Dashboard > Options".into(), to: To::Option(i.action) }));
    let b = Buffer::new((900.0 * app.scale) as i32, 64);
    let mut read = |p: Page, f: fn(&mut Canvas, &App, &mut Flow)| {
        let name = PAGES[p as usize].1;
        let mut marks = Vec::new();
        draw(app, &b, &app.theme, None, Back::Keep, |c, r| {
            c.marks = Some(Default::default());
            scrolled(c, app, r, f);
            marks = c.marks.take().map_or(Vec::new(), |m| m.into_inner());
        });
        let mut card = String::new();
        for m in marks {
            if m.section {
                card = m.title.clone();
            }
            // A card named like its page would only be the page again.
            if m.section && m.title == name {
                continue;
            }
            let place = if m.section || card == name { name.into() } else { format!("{name} > {card}") };
            all.push(Found { to: To::Setting(p, m.title.clone()), title: m.title, about: m.about, place });
        }
    };
    read(Page::Flags, fast_flags);
    read(Page::Configs, configs);
    read(Page::Appearance, appearance);
    read(Page::Settings, settings);
    read(Page::News, news);
    #[cfg(feature = "dev")]
    read(Page::Publish, publish);
    all
}

/// A tiny drawing of what a look does with the window.
fn sketch(c: &Canvas, r: RECT, s: &Skin) {
    let (line, fill, mark) = (c.c(theme::STRONG), c.c(theme::ACTIVE), c.c(theme::ACCENT));
    c.shape(r, 4.0, Some(c.c(theme::APP) | 0xff00_0000), Some(line));
    let at = |x: f32, y: f32, w: f32, h: f32| rect(r.left + (wd(r) as f32 * x) as i32, r.top + (ht(r) as f32 * y) as i32, ((wd(r) as f32 * w) as i32).max(1), ((ht(r) as f32 * h) as i32).max(1));
    let round = s.radius * 0.25;
    let mut left = 0.04;
    let mut top = 0.08;
    match s.nav {
        Nav::Top => {
            c.fill(at(0.04, 0.08, 0.92, 0.13), round, fill);
            c.fill(at(0.3, 0.19, 0.12, 0.03), 0.0, mark);
            top = 0.28;
        }
        Nav::Rail => {
            c.fill(at(0.04, 0.08, 0.09, 0.84), round, fill);
            c.fill(at(0.055, 0.3, 0.06, 0.1), round, mark);
            left = 0.17;
        }
        nav => {
            if nav != Nav::Fluent {
                c.fill(at(0.04, 0.08, 0.22, 0.84), round, fill);
            }
            for i in 0..3 {
                let (y, on) = (0.42 + i as f32 * 0.14, i == 0);
                match nav {
                    Nav::Side => c.fill(at(0.065, y, 0.17, 0.09), round, if on { mark } else { line }),
                    Nav::Fluent => {
                        c.fill(at(0.06, y - 0.16, 0.18, 0.09), round, if on { fill } else { c.c(theme::HOVER) });
                        if on {
                            c.fill(at(0.06, y - 0.15, 0.012, 0.07), 0.0, mark);
                        }
                    }
                    _ => c.fill(at(0.07, y - 0.12, 0.13, 0.04), 0.0, if on { mark } else { line }),
                }
            }
            if nav == Nav::Side {
                let d = ht(r) / 5;
                c.shape(rect(r.left + wd(r) * 15 / 100 - d / 2, r.top + ht(r) * 14 / 100, d, d), 99.0, None, Some(mark));
            }
            left = 0.3;
        }
    }
    let w = 0.96 - left;
    if s.grid {
        for i in 0..2 {
            let (x, cw) = (left + i as f32 * w * 0.52, w * 0.48);
            c.fill(at(x, top, cw, 0.54), round, fill);
            c.fill(at(x + cw * 0.08, top + 0.05, cw * 0.84, 0.3), round, line);
        }
    } else {
        for i in 0..2 {
            let y = top + i as f32 * 0.2;
            c.fill(at(left, y, w, 0.16), round, fill);
            c.fill(at(left + 0.02, y + 0.03, w * 0.16, 0.1), round, line);
        }
    }
    c.fill(at(left, 0.7, w, 0.22), round, fill);
}

const MINI_HEAD: f32 = 36.0;
const MINI_ROW: f32 = 30.0;
/// More clients than this scroll out of the mini window; the full one lists them all.
const MINI_MOST: usize = 16;

pub fn mini_size(app: &App) -> (i32, i32) {
    let n = app.instances.len().clamp(1, MINI_MOST);
    ((270.0 * app.scale) as i32, ((MINI_HEAD + MINI_ROW * n as f32 + 8.0) * app.scale) as i32)
}

fn mini(c: &mut Canvas, app: &App, r: RECT, line: Option<(String, usize)>) {
    c.fill(r, 0.0, c.c(theme::SIDEBAR));
    let head = RECT { bottom: r.top + c.s(MINI_HEAD), ..r };
    let b = c.s(26.0);
    let y = (head.top + head.bottom - b) / 2;
    for (i, (icon, a)) in [("\u{E8BB}", Action::Hide), ("\u{E740}", Action::Mini(false))].into_iter().enumerate() {
        let q = rect(head.right - c.s(8.0) - (i as i32 + 1) * (b + c.s(2.0)), y, b, b);
        if c.hover == Some(a) {
            c.fill(q, c.t.radius * 0.6, c.c(theme::ACTIVE));
        }
        c.text(icon, q, TINY, c.c(theme::MUTED), DT_CENTER);
        c.hit(q, a);
    }
    let t = RECT { left: head.left + c.s(12.0), right: head.right - c.s(70.0), ..head };
    match line {
        Some((l, ink)) => c.text(&l, t, SMALL, c.c(ink), DT_LEFT),
        None => c.text(&format!("LomaStrap ({})", app.instances.len()), t, BOLD, c.c(theme::TEXT), DT_LEFT),
    }
    let row = |i: usize| rect(r.left + (6.0 * app.scale) as i32, head.bottom + ((i as f32 * MINI_ROW) * app.scale) as i32, wd(r) - (12.0 * app.scale) as i32, (MINI_ROW * app.scale) as i32);
    if app.instances.is_empty() {
        c.text("No clients open", row(0), SMALL, c.c(theme::MUTED), DT_CENTER);
    }
    for (n, i) in app.instances.iter().take(MINI_MOST).enumerate() {
        let (q, a) = (row(n), Action::Toggle(i.pid));
        if c.hover == Some(a) {
            c.fill(q, c.t.radius * 0.6, c.c(theme::HOVER));
        }
        let (state, ink) = state_of(app, i);
        let d = c.s(8.0);
        c.fill(rect(q.left + c.s(8.0), (q.top + q.bottom - d) / 2, d, d), 9.0, c.c(ink));
        // Worth a word only when something's up; otherwise its memory.
        let (side, tint) = if matches!(ink, theme::OK | theme::MUTED) { (i.memory(), if i.mem_mb >= HEAVY_MB { theme::WARN } else { theme::MUTED }) } else { (state.to_string(), ink) };
        let w = c.width(&side, SMALL);
        c.text(&side, RECT { right: q.right - c.s(8.0), ..q }, SMALL, c.c(tint), DT_RIGHT);
        let (name, number) = (app.name_of(i), format!(" ({})", i.number));
        let at = RECT { left: q.left + c.s(24.0), right: q.right - w - c.s(16.0), ..q };
        let label = app.labels.get(&i.name);
        let room = c.width(&number, UI) + if label.is_some() { c.s(16.0) } else { 0 };
        let end = at.left + c.width(name, UI).min(wd(at) - room);
        c.text(name, RECT { right: end, ..at }, UI, c.c(theme::TEXT), DT_LEFT);
        c.text(&number, RECT { left: end, ..at }, UI, c.c(theme::TEXT), DT_LEFT);
        if let Some((_, color)) = label {
            c.fill(rect(end + c.width(&number, UI) + c.s(6.0), (q.top + q.bottom - d) / 2, d, d), 9.0, *color);
        }
        if !i.hwnd.is_null() {
            c.hit(q, a);
        }
    }
    c.shape(r, 8.0, None, Some(c.c(theme::STRONG)));
}

fn state_of(app: &App, i: &Instance) -> (&'static str, usize) {
    if app.rejoins.iter().any(|r| r.pid == i.pid) {
        ("Rejoining", theme::WARN)
    } else if app.console.state(i.pid).is_some_and(|s| s.lost.is_some()) {
        ("Disconnected", theme::DANGER)
    } else if i.hwnd.is_null() {
        ("Loading", theme::WARN)
    } else if i.background {
        ("Background", theme::OK)
    } else {
        ("On screen", theme::MUTED)
    }
}

/// What the message bar says; there's no bar when all is quiet.
fn banner(app: &App) -> Option<(String, usize)> {
    Some(match (&app.notice, app.progress, app.pending) {
        (Some((e, bad)), ..) => (e.clone(), if *bad { theme::DANGER } else { theme::OK }),
        (_, Some(p), _) => (format!("Downloading Roblox: {:.0}%", p * 100.0), theme::WARN),
        (_, _, 1..) => ("Starting Roblox\u{2026}".into(), theme::WARN),
        _ if crate::other_open() => ("GoulashStrap is open too, and both control the same Roblox windows. Exit one of them.".into(), theme::WARN),
        _ if !app.multi_ok => ("Roblox was opened outside LomaStrap. Close it once to run several at a time.".into(), theme::WARN),
        _ => return None,
    })
}

fn message(c: &mut Canvas, app: &App, r: RECT, line: &str, ink: usize) {
    c.shape(r, c.t.radius, Some(c.c(theme::STATUS)), Some(c.c(theme::BORDER)));
    c.text(line, inset(r, c.s(14.0), 0), SMALL, c.c(ink), DT_LEFT);
    if app.notice.is_some() {
        c.hit(r, Action::Dismiss);
    } else if let Some(p) = app.progress {
        let b = inset(r, c.s(14.0), 0);
        c.fill(rect(b.left, r.bottom - c.s(5.0), (wd(b) as f32 * p) as i32, c.s(2.0)), 1.0, c.c(theme::ACCENT));
    }
}

fn picker_label(app: &App) -> String {
    app.selected.map_or("All clients".into(), |p| format!("PID {p}"))
}

fn dashboard(c: &mut Canvas, app: &App, d: Dash) {
    let r = d.card;
    c.panel(r);
    c.heading(r, "\u{E716}", &format!("Active Instances: {}", app.instances.len()));
    let (y, h, right) = (r.top + c.s(12.0), c.s(32.0), r.right - c.s(14.0));
    let label = if app.pending > 0 { "Launching\u{2026}" } else { "Launch Roblox" };
    c.button(rect(right - c.s(126.0), y, c.s(126.0), h), label, Action::Launch, Kind::Primary);
    c.dropdown(rect(right - c.s(230.0), y, c.s(96.0), h), "Options", Menu::Options);
    c.dropdown(rect(right - c.s(366.0), y, c.s(128.0), h), &picker_label(app), Menu::Clients);
    c.icon_button(rect(right - c.s(406.0), y, c.s(32.0), h), "\u{E73F}", Action::Mini(true), Kind::Plain);
    if app.instances.is_empty() {
        let mid = (r.top + c.s(42.0) + r.bottom) / 2;
        let row = |y: i32, h: i32| RECT { top: y, bottom: y + h, ..r };
        c.text("Nothing cooking yet", row(mid - c.s(28.0), c.s(30.0)), TITLE, c.c(theme::TEXT), DT_CENTER);
        c.text("Launch Roblox here, or turn on the website Play button in Options.", row(mid + c.s(4.0), c.s(20.0)), UI, c.c(theme::MUTED), DT_CENTER);
    }
    for (i, row) in app.instances.iter().zip(&d.rows) {
        if let Some(row) = row {
            client(c, app, i, row);
        }
    }
    let n = app.instances.len();
    if n > d.fit {
        let top = r.top + c.s(56.0);
        let track = r.bottom - c.s(14.0) - top;
        let len = track * d.fit as i32 / n as i32;
        let y = top + (track - len) * d.first as i32 / d.last.max(1) as i32;
        c.fill(rect(right - c.s(6.0), y, c.s(6.0), len), 3.0, c.c(theme::ACCENT));
    }
    if app.settings.is(Opt::ShowConsole) {
        logs(c, app, d.logs);
    }
}

fn client(c: &mut Canvas, app: &App, i: &Instance, row: &Row) {
    let (a, p) = (row.all, row.picture);
    let line = if app.selected == Some(i.pid) { theme::ACCENT } else { theme::BORDER };
    c.shape(a, c.t.radius, Some(c.c(theme::HOVER)), Some(c.c(line)));
    let loading = i.hwnd.is_null();
    let (state, ink) = state_of(app, i);
    if !row.card {
        c.fill(rect(a.left + c.s(7.0), p.top, c.s(5.0), ht(p)), 3.0, c.c(ink));
    }

    c.fill(p, c.t.radius * 0.5, c.c(theme::PREVIEW));
    let msg = if app.fronted() || i.showing() {
        ""
    } else if loading {
        "Starting\u{2026}"
    } else if app.settings.is(Opt::Streamer) {
        "Hidden"
    } else if i.view == View::Asleep || !app.settings.is(Opt::Previews) {
        "Preview off"
    } else {
        "Minimized"
    };
    c.text(msg, p, SMALL, c.c(theme::MUTED), DT_CENTER); // The live picture covers this.

    let (h, mid) = (c.s(32.0), (a.top + a.bottom) / 2);
    let mut x = a.right - c.s(12.0);
    let mut spot = |w: f32, h: i32| {
        x -= c.s(w);
        let r = rect(x, mid - h / 2, c.s(w), h);
        x -= c.s(8.0);
        r
    };
    let (state_at, stop, again, open) = (spot(92.0, c.s(26.0)), spot(64.0, h), spot(34.0, h), spot(64.0, h));
    // On a card the buttons go below everything and the state next to the name.
    let (state_at, stop, again, open) = if row.card {
        let y = a.bottom - c.s(12.0) - h;
        let part = (wd(p) - c.s(50.0)) / 2;
        (rect(p.right - c.s(92.0), p.bottom + c.s(8.0), c.s(92.0), c.s(24.0)), rect(p.right - part, y, part, h), rect(p.left + part + c.s(8.0), y, c.s(34.0), h), rect(p.left, y, part, h))
    } else {
        (state_at, stop, again, open)
    };
    c.badge(state_at, state, c.c(ink));
    let sure = i.stop_armed.is_some();
    c.button(stop, if sure { "Sure?" } else { "Stop" }, Action::Stop(i.pid), if sure { Kind::Primary } else { Kind::Plain });
    if !loading && !app.rejoins.iter().any(|r| r.pid == i.pid) {
        c.icon_button(again, "\u{E72C}", Action::Restart(i.pid), if i.restart_armed.is_some() { Kind::Primary } else { Kind::Plain });
    }
    if !loading {
        c.hit(p, Action::Open(i.pid));
        c.button(open, if i.background { "Open" } else { "Hide" }, Action::Toggle(i.pid), Kind::Plain);
    }

    let s = |v: f32| (v * app.scale) as i32;
    // The memory graph, where the window is wide enough for it.
    let mut edge = open.left - s(8.0);
    if row.card || edge - p.right > s(300.0) {
        let g = if row.card { rect(p.right - s(92.0), p.bottom + s(40.0), s(92.0), s(28.0)) } else { rect(edge - s(100.0), a.top + s(16.0), s(96.0), ht(a) - s(32.0)) };
        // Never zoomed in so far that normal wobbling looks like a leak.
        let top = (i.trail.iter().copied().max().unwrap_or(0) as f32 * 1.15).max(HEAVY_MB as f32 / 2.0);
        c.fill(RECT { top: g.bottom, bottom: g.bottom + 1, ..g }, 0.0, c.c(theme::BORDER));
        c.graph(g, &i.trail, TRAIL, top, c.c(if i.mem_mb >= HEAVY_MB { theme::WARN } else { theme::ACCENT }));
        edge = g.left - s(10.0);
    }
    let line = |y: f32| {
        if row.card {
            let top = p.bottom + s(y + 3.0);
            return RECT { left: p.left, top, right: if y < 20.0 { state_at.left - s(8.0) } else { edge }, bottom: top + s(18.0) };
        }
        RECT { left: p.right + s(14.0), top: a.top + s(y), right: edge, bottom: a.top + s(y + 18.0) }
    };
    // A long name gives way before the number does.
    let (name, number, at) = (app.name_of(i), format!(" ({})", i.number), line(8.0));
    let room = c.width(&number, BOLD);
    // The label sits after the name, or an invitation to add one.
    let (label, editing) = (app.labels.get(&i.name), app.editing == Some(Field::Label(i.pid)));
    // The name comes first: a label squeezes it a little when space is short, the invitation never does.
    let spare = wd(at) - room - c.width(name, BOLD) - c.s(8.0);
    let wide = match label {
        _ if i.name.is_empty() => 0,
        Some(l) => (c.width(&l.0, SMALL) + c.s(26.0)).max(c.s(78.0)).min(spare.max(wd(at) / 3)),
        None if spare >= c.s(44.0) => spare.min(c.s(78.0)),
        None => 0,
    };
    let end = at.left + c.width(name, BOLD).min(wd(at) - room - if wide > 0 { wide + c.s(8.0) } else { 0 });
    if wide > 0 {
        let spot = rect(end + room + c.s(8.0), at.top - c.s(2.0), wide, c.s(22.0));
        if editing {
            c.field(spot, "", "", Field::Label(i.pid), true);
        } else if let Some((text, color)) = label {
            let chip = RECT { right: spot.left + (c.width(text, SMALL) + c.s(26.0)).min(wide), ..spot };
            c.badge(chip, "", *color);
            let dot = rect(chip.left + c.s(8.0), (chip.top + chip.bottom - c.s(8.0)) / 2, c.s(8.0), c.s(8.0));
            c.fill(dot, 9.0, *color);
            c.text(text, RECT { left: dot.right + c.s(5.0), right: chip.right - c.s(4.0), ..chip }, SMALL, c.c(theme::TEXT), DT_LEFT);
            c.hit(spot, Action::Edit(Field::Label(i.pid)));
            c.hit(RECT { right: dot.right + c.s(3.0), ..chip }, Action::LabelColor(i.pid));
        } else {
            let on = c.hover == Some(Action::Edit(Field::Label(i.pid)));
            c.text("+ Label", spot, SMALL, c.c(if on { theme::TEXT } else { theme::FAINT }), DT_LEFT);
            c.hit(spot, Action::Edit(Field::Label(i.pid)));
        }
    }
    c.text(name, RECT { right: end, ..at }, BOLD, c.c(theme::TEXT), DT_LEFT);
    c.text(&number, RECT { left: end, ..at }, BOLD, c.c(theme::TEXT), DT_LEFT);
    let (pid, at) = (format!("PID {}", i.pid), line(26.0));
    c.text(&pid, at, MONO, c.c(theme::MUTED), DT_LEFT);
    let game = app.game_of(i);
    if !game.is_empty() {
        // The server's details give way before the game's name does.
        let at = RECT { left: at.left + c.width(&pid, MONO) + c.s(10.0), ..at };
        let left = wd(at) - c.width(&game, SMALL) - c.s(10.0);
        let more = app.server_of(i).into_iter().find(|t| c.width(t, SMALL) <= left).unwrap_or_default();
        c.text(&game, at, SMALL, c.c(theme::TEXT), DT_LEFT);
        c.text(&more, RECT { left: at.left + c.width(&game, SMALL) + c.s(10.0), ..at }, SMALL, c.c(theme::MUTED), DT_LEFT);
    }
    let m = SystemTime::now().duration_since(i.created).map_or(0, |d| d.as_secs() / 60);
    let age = if m >= 60 { format!("{}h {}m", m / 60, m % 60) } else { format!("{m}m") };
    c.text(&format!("{:.0}% CPU, {}, {age}", i.cpu, i.memory()), line(43.0), SMALL, c.c(if i.mem_mb >= HEAVY_MB { theme::WARN } else { theme::MUTED }), DT_LEFT);
}

fn logs(c: &mut Canvas, app: &App, r: RECT) {
    c.panel(r);
    c.heading(r, "\u{E8A5}", if app.selected.is_some() { "Logs of the chosen client" } else { "Logs" });
    let (y, h, w, right) = (r.top + c.s(13.0), c.s(30.0), c.s(64.0), r.right - c.s(14.0));
    c.button(rect(right - w, y, w, h), "Clear", Action::ClearConsole, Kind::Plain);
    c.button(rect(right - w * 2 - c.s(8.0), y, w, h), "Copy", Action::CopyConsole, Kind::Plain);
    output(c, app, RECT { left: r.left + c.s(14.0), top: r.top + c.s(56.0), right, bottom: r.bottom - c.s(14.0) });
}

fn output(c: &mut Canvas, app: &App, r: RECT) {
    c.shape(r, c.t.radius, Some(c.c(theme::PANEL)), Some(c.c(theme::BORDER)));
    let area = inset(r, c.s(12.0), c.s(8.0));
    let step = c.s(18.0).max(1);
    let fit = (ht(area) / step).max(1) as usize;
    let picked = || app.console.lines.iter().rev().filter(|l| app.selected.is_none_or(|p| l.pid == p));
    let scroll = if app.console.scroll == 0 { 0 } else { app.console.scroll.min(picked().count().saturating_sub(fit)) };
    let many = app.selected.is_none() && app.instances.len() > 1;
    let mut lines: Vec<_> = picked().skip(scroll).take(fit).collect();
    lines.reverse();
    if lines.is_empty() {
        let off = !app.settings.is(Opt::Output) && !app.settings.is(Opt::Errors);
        let waiting = app.instances.iter().any(|i| app.selected.is_none_or(|p| p == i.pid) && !app.console.follows(i.pid));
        let t = if off || app.instances.is_empty() {
            "Clients show up here when they open and close."
        } else if waiting {
            "Looking for the client's log\u{2026}"
        } else {
            "Nothing printed yet."
        };
        c.text(t, area, UI, c.c(theme::MUTED), DT_CENTER);
    }
    c.set_clip(Some(area));
    let digit = c.width("0", MONO);
    for (n, l) in lines.iter().enumerate() {
        let mut row = rect(area.left, area.top + n as i32 * step, wd(area), step);
        if app.settings.is(Opt::Timestamps) {
            c.text(&format!("[{}]", l.time), row, MONO, c.c(theme::FAINT), DT_LEFT);
            row.left += digit * 11;
        }
        let (tag, ink) = match l.level {
            Level::Print => ("[PRINT]", theme::MUTED),
            Level::Warn => ("[WARN]", theme::WARN),
            Level::Error => ("[ERROR]", theme::DANGER),
            Level::Opened => ("", theme::TEXT),
            Level::Closed => ("", theme::DANGER),
        };
        let own = tag.is_empty();
        let body = if own { ink } else { theme::TEXT };
        if !own {
            c.text(tag, row, MONO, c.c(ink), DT_LEFT);
            row.left += digit * (tag.len() as i32 + 1);
        }
        if many && !own {
            c.text(&l.pid.to_string(), row, MONO, c.c(theme::ACCENT), DT_LEFT);
            row.left += digit * 7;
        }
        if app.settings.is(Opt::Streamer) {
            c.text(&mask(&l.text, &app.user), row, MONO, c.c(body), DT_LEFT);
        } else {
            c.text(&l.text, row, MONO, c.c(body), DT_LEFT);
        }
    }
    c.set_clip(None);
    if scroll > 0 {
        c.text(&format!("{scroll} newer below"), RECT { top: r.bottom - c.s(26.0), right: r.right - c.s(14.0), ..r }, SMALL, c.c(theme::ACCENT), DT_RIGHT);
    }
}

/// Draws a page of settings and returns how far it can scroll.
fn scrolled(c: &mut Canvas, app: &App, m: RECT, page: fn(&mut Canvas, &App, &mut Flow)) -> i32 {
    c.set_clip(Some(m));
    let mut f = Flow { x: m.left, y: m.top - app.settings_scroll, w: wd(m) - c.s(14.0) };
    let start = f.y;
    page(c, app, &mut f);
    let height = f.y - start - c.s(20.0);
    if height > ht(m) {
        let track = ht(m);
        let len = (track * track / height).max(c.s(30.0));
        let y = m.top + (track - len) * app.settings_scroll / (height - track).max(1);
        c.fill(rect(m.right - c.s(6.0), y, c.s(6.0), len), 3.0, c.c(theme::ACCENT));
    }
    c.set_clip(None);
    height - ht(m)
}

fn toggles(c: &mut Canvas, app: &App, rows: &[RECT], items: &[(Opt, &str, &str)]) {
    for (r, (o, title, about)) in rows.iter().zip(items) {
        c.label(*r, title, about, c.s(50.0));
        c.switch(*r, app.settings.is(*o), Action::Flip(*o));
    }
}

fn settings(c: &mut Canvas, app: &App, f: &mut Flow) {
    let rows = f.section(c, "Accent", &[56.0, 50.0]);
    let r = rows[0];
    c.label(r, "Accent color", "The selected page, main buttons, switches and every Sure? button.", c.s(290.0));
    let n = theme::ACCENTS.len() as i32;
    for (i, a) in theme::ACCENTS.into_iter().enumerate() {
        let sw = rect(r.right - c.s(4.0) - (n - i as i32) * c.s(34.0) + c.s(8.0), (r.top + r.bottom - c.s(24.0)) / 2, c.s(24.0), c.s(24.0));
        c.swatch(sw, a, c.c(theme::ACCENT) == a, Action::Accent(i));
    }
    let r = rows[1];
    c.label(r, "Your own", "Stays the same whichever theme you use. Reset goes back to the theme's.", c.s(250.0));
    let mid = (r.top + r.bottom) / 2;
    c.button(rect(r.right - c.s(62.0), mid - c.s(14.0), c.s(62.0), c.s(28.0)), "Reset", Action::ResetAccent, Kind::Plain);
    let b = rect(r.right - c.s(170.0), mid - c.s(14.0), c.s(100.0), c.s(28.0));
    c.field(b, &app.themes.accent, &show_color(c.c(theme::ACCENT)), Field::Accent, app.editing == Some(Field::Accent));
    c.swatch(rect(b.left - c.s(34.0), mid - c.s(12.0), c.s(26.0), c.s(24.0)), c.c(theme::ACCENT), false, Action::Swatch(theme::N));

    let r = f.section(c, "Startup", &[50.0])[0];
    c.label(r, "Start with Windows", "Opens quietly in the tray when you sign in.", c.s(50.0));
    c.switch(r, app.at_start, Action::AtStart);

    let rows = f.section(c, "Console", &[50.0; 6]);
    toggles(c, app, &rows[..2], &[
        (Opt::ShowConsole, "Show console", "Show the Logs panel on the dashboard."),
        (Opt::Timestamps, "Timestamps", "Put the time it came in at the front of every line."),
    ]);
    toggles(c, app, &rows[3..], &[
        (Opt::Output, "Redirect output", "Show whatever the client prints in the logs too."),
        (Opt::Errors, "Redirect errors", "Show its errors and warnings in the logs too."),
        (Opt::ClearOnTeleport, "Clear on teleport", "Clear a client's lines when it joins another server."),
    ]);
    let r = rows[2];
    c.label(r, "Scrollback", "How many lines to keep before the old ones fall off.", c.s(140.0));
    stepper(c, r, &app.settings.scrollback.to_string(), Action::Scrollback(-100), Action::Scrollback(100));

    let on = app.webhook.set();
    let rows = f.section(c, "Discord alerts", &vec![50.0; if on { 5 } else { 1 }]);
    let r = rows[0];
    c.label(r, "Webhook", if on { "Alerts go to this channel. Click to change it, or empty it to stop." } else { "In Discord: your server's settings > Integrations > Webhooks > New > Copy URL." }, c.s(250.0));
    c.field(rect(r.right - c.s(236.0), (r.top + r.bottom - c.s(28.0)) / 2, c.s(236.0), c.s(28.0)), &app.webhook.hint(), "Paste the webhook URL here", Field::Webhook, app.editing == Some(Field::Webhook));
    if on {
        toggles(c, app, &rows[1..4], &[
            (Opt::TellDrops, "Crashes and disconnects", "With the account, the game and whether it's rejoining."),
            (Opt::TellBack, "Back in the game", "When auto-rejoin got a client back."),
            (Opt::TellMemory, "High memory", "Together with the memory warning in Options."),
        ]);
        let r = rows[4];
        c.label(r, "Try it", "Sends a test message. The webhook is stored encrypted on this PC.", c.s(130.0));
        c.button(rect(r.right - c.s(110.0), (r.top + r.bottom - c.s(30.0)) / 2, c.s(110.0), c.s(30.0)), "Send test", Action::TestDiscord, Kind::Plain);
    }

    let copy = app.settings.is(Opt::ShotCopy);
    let rows = f.section(c, "Server screenshot", &vec![50.0; if on { 5 } else { 4 }]);
    let does = match (on, copy) {
        (true, true) => "Press it in Roblox to send a picture to your Discord channel and copy it.",
        (true, false) => "Press it in Roblox to send a picture of that window to your Discord channel.",
        (false, true) => "Press it in Roblox to copy a picture of that window.",
        _ => "Turn on Copy below, or add a Discord webhook above, so it has somewhere to go.",
    };
    let key = |i: usize| crate::shot::KEYS[i].0;
    c.label(rows[0], "Screenshot key", does, c.s(140.0));
    stepper(c, rows[0], key(app.settings.shot_key), Action::ShotKey(-1), Action::ShotKey(1));
    toggles(c, app, &rows[1..3], &[
        (Opt::ShotCopy, "Copy", "Puts the picture on your clipboard. Paste it into a group chat with Ctrl+V."),
        (Opt::ShotInfo, "Deepwoken server info", "Makes it a card with the server name, the region and the age."),
    ]);
    c.label(rows[3], "Server name key", "Press it in Deepwoken to copy only the server's name, as text.", c.s(140.0));
    stepper(c, rows[3], key(app.settings.name_key), Action::NameKey(-1), Action::NameKey(1));
    if on {
        toggles(c, app, &rows[4..], &[(Opt::ShotLink, "Join link", "For other games: anyone in the channel can join you. Left out in streamer mode.")]);
    }

    let ours = app.settings.is(Opt::Toasts);
    let rows = f.section(c, "Notifications", &vec![50.0; if ours { 4 } else { 2 }]);
    toggles(c, app, &rows[..2], &[
        (Opt::Notify, "Notifications", "Crashes, disconnects, high memory and sent screenshots, with a sound."),
        (Opt::Toasts, "Toasts", "LomaStrap's own pop-ups, over your game. Off uses Windows' notifications."),
    ]);
    if ours {
        c.label(rows[2], "Corner", "Where they show up.", c.s(180.0));
        stepper_wide(c, rows[2], 164.0, crate::toast::CORNERS[app.settings.corner], Action::Corner(-1), Action::Corner(1));
        c.label(rows[3], "Try it", "Click a toast to open LomaStrap, right-click to put it away.", c.s(130.0));
        buttons(c, rows[3], &[("Show one", 110.0, Action::TestToast, Kind::Plain)]);
    }

    let u = &app.updates;
    let rows = f.section(c, "Updates", &vec![50.0; if u.connected() { 2 } else { 1 }]);
    let r = rows[rows.len() - 1];
    c.label(r, concat!("Version ", env!("CARGO_PKG_VERSION")), &u.status(), c.s(130.0));
    if u.connected() {
        toggles(c, app, &rows[..1], &[(Opt::Updates, "Automatic updates", "New versions download by themselves and start the next time LomaStrap does.")]);
        c.button(rect(r.right - c.s(110.0), (r.top + r.bottom - c.s(30.0)) / 2, c.s(110.0), c.s(30.0)), if u.ready.is_some() { "Restart" } else { "Check now" }, Action::CheckUpdate, Kind::Plain);
    }

    let rows = f.section(c, "Help", &[50.0; 2]);
    c.label(rows[0], "What's new", "What changed in this version and the ones before.", c.s(80.0));
    buttons(c, rows[0], &[("Show", 72.0, Action::Go(Page::News), Kind::Plain)]);
    let online = app.issues().is_some();
    c.label(rows[1], "Report a problem", "Copies your version, options and recent errors. No names or IDs.", c.s(if online { 236.0 } else { 120.0 }));
    let copy = ("Copy report", 110.0, Action::CopyReport, Kind::Plain);
    let open = ("Open GitHub", 110.0, Action::OpenIssues, Kind::Plain);
    buttons(c, rows[1], &[copy, open][..1 + online as usize]);
}

fn news(c: &mut Canvas, _: &App, f: &mut Flow) {
    const LINE: f32 = 24.0;
    for v in crate::news::all() {
        let now = v.number == env!("CARGO_PKG_VERSION");
        let r = f.section(c, &if now { format!("Version {} (this one)", v.number) } else { format!("Version {}", v.number) }, &[LINE * v.changes.len() as f32 + 20.0])[0];
        for (i, l) in v.changes.iter().enumerate() {
            let line = rect(r.left, r.top + c.s(10.0 + LINE * i as f32), wd(r), c.s(LINE));
            let dot = c.s(5.0);
            c.fill(rect(line.left + c.s(2.0), (line.top + line.bottom - dot) / 2, dot, dot), 3.0, c.c(theme::ACCENT));
            c.text(l, RECT { left: line.left + c.s(18.0), ..line }, UI, c.c(theme::TEXT), DT_LEFT);
        }
    }
}

/// Buttons at the right end of a row, last one outermost.
fn buttons(c: &mut Canvas, r: RECT, list: &[(&str, f32, Action, Kind)]) {
    let mut x = r.right;
    for (t, w, a, kind) in list.iter().rev() {
        x -= c.s(*w);
        c.button(rect(x, (r.top + r.bottom - c.s(30.0)) / 2, c.s(*w), c.s(30.0)), t, *a, *kind);
        x -= c.s(8.0);
    }
}

fn configs(c: &mut Canvas, app: &App, f: &mut Flow) {
    let all = &app.configs;
    let rows = f.section(c, "Share", &vec![56.0; 1 + all.before.is_some() as usize]);
    c.label(rows[0], "Your setup as a code", "UI, theme, accent, options, FPS limit and FastFlags. Never your webhook, names or history.", c.s(206.0));
    buttons(c, rows[0], &[("Paste", 82.0, Action::PasteConfig, Kind::Plain), ("Copy code", 104.0, Action::CopyConfig, Kind::Primary)]);
    if let Some(r) = rows.get(1) {
        c.label(*r, "Changed your mind?", "Puts back what you had before the last config you used.", c.s(90.0));
        buttons(c, *r, &[("Undo", 72.0, Action::UndoConfig, Kind::Plain)]);
    }
    let rows = f.section(c, "Saved configs", &vec![54.0; 1 + all.list.len()]);
    let r = rows[0];
    c.label(r, "Save your setup", "Keep it here under a name to switch back to later.", c.s(310.0));
    c.field(rect(r.right - c.s(296.0), (r.top + r.bottom - c.s(28.0)) / 2, c.s(216.0), c.s(28.0)), &app.config_name, "Name", Field::Config, app.editing == Some(Field::Config));
    buttons(c, r, &[("Save", 72.0, Action::SaveConfig, Kind::Plain)]);
    for (i, (r, (name, config))) in rows[1..].iter().zip(&all.list).enumerate() {
        if c.unseen(*r) {
            continue;
        }
        let sure = app.drop_armed.is_some_and(|(n, t)| n == i && t.elapsed().as_secs() < 3);
        let about: Vec<String> = config.summary().into_iter().filter(|l| !l.starts_with("Options") && !l.starts_with("Console")).collect();
        c.label(*r, name, &about.join("  \u{b7}  "), c.s(236.0));
        buttons(c, *r, &[("Use", 62.0, Action::UseConfig(i), Kind::Plain), ("Copy", 62.0, Action::ShareConfig(i), Kind::Plain),
            (if sure { "Sure?" } else { "Delete" }, 74.0, Action::DropConfig(i), if sure { Kind::Primary } else { Kind::Plain })]);
    }
}

#[cfg(feature = "dev")]
fn publish(c: &mut Canvas, app: &App, f: &mut Flow) {
    use std::result::Result::Ok; // GDI+ has one of its own.
    let (d, p) = (&app.dev, &app.dev.publisher);
    let r = f.section(c, "New version", &[196.0])[0];
    let head = RECT { bottom: r.top + c.s(56.0), ..r };
    let (title, about) = match (&d.ready, &d.doing) {
        (Ok(v), None) => (format!("Version {}", v.version), format!("Built and waiting, {:.1} MB. Everyone gets it once you publish.", v.size as f32 / 1048576.0)),
        (Ok(v), Some(s)) => (format!("Publishing {}", v.version), s.clone()),
        (Err(e), _) => ("Nothing to publish".into(), e.clone()),
    };
    c.label(head, &title, &about, c.s(200.0));
    let go = d.ready.is_ok() && d.doing.is_none();
    buttons(c, head, &[("Refresh", 78.0, Action::Dev(Dev::Look), Kind::Plain), ("Publish", 96.0, if go { Action::Dev(Dev::Publish) } else { Action::Nothing }, if go { Kind::Primary } else { Kind::Plain })]);
    c.text("What's new, shown to everyone. Click to edit.", rect(r.left, head.bottom, wd(r), c.s(18.0)), SMALL, c.c(theme::MUTED), DT_LEFT);
    c.field(RECT { top: head.bottom + c.s(24.0), bottom: r.bottom - c.s(14.0), ..r }, &d.notes, "Bug fixes", Field::Notes, app.editing == Some(Field::Notes));

    let rows = f.section(c, "Where it goes", &[54.0; 4]);
    let mut entry = |r: RECT, title: &str, about: &str, value: &str, hint: &str, field: Field, act: Action| {
        c.label(r, title, about, c.s(330.0));
        c.field(rect(r.right - c.s(316.0), (r.top + r.bottom - c.s(28.0)) / 2, c.s(236.0), c.s(28.0)), value, hint, field, app.editing == Some(field));
        buttons(c, r, &[("New", 72.0, act, Kind::Plain)]);
    };
    entry(rows[0], "GitHub repository", "Public, or nobody can download.", &p.repo, "name/repository", Field::Repo, Action::Dev(Dev::NewRepo));
    entry(rows[1], "GitHub token", "Stored encrypted on this PC only.", if p.has_token() { "Saved. Click to change" } else { "" }, "Paste the token here", Field::Token, Action::Dev(Dev::NewToken));
    let r = rows[2];
    c.label(r, "Signing key", if p.has_key() { "Without it you can never update anyone again. Keep a private backup." } else { "Made the first time you publish. Restore yours if you moved PCs." }, c.s(190.0));
    if p.has_key() {
        buttons(c, r, &[("Back up", 82.0, Action::Dev(Dev::Backup), Kind::Plain), ("Restore", 82.0, Action::Dev(Dev::Restore), Kind::Plain)]);
    } else {
        buttons(c, r, &[("Restore", 82.0, Action::Dev(Dev::Restore), Kind::Plain)]);
    }
    c.label(rows[3], "Download link", "Send this to people. It always gives the newest version.", c.s(110.0));
    buttons(c, rows[3], &[("Copy link", 96.0, Action::Dev(Dev::CopyLink), Kind::Plain)]);

    let none = Vec::new();
    let (list, about) = match &d.downloads {
        Some(Ok(l)) if l.is_empty() => (&none, "Shows up once you've published.".to_string()),
        Some(Ok(l)) => (l, "Every version together, installs and automatic updates.".into()),
        Some(Err(e)) => (&none, e.clone()),
        None if p.repo.is_empty() || !p.has_token() => (&none, "Needs your GitHub repository and token.".into()),
        None => (&none, "Asking GitHub\u{2026}".into()),
    };
    let times = |n: u64| if n == 1 { "1 download".into() } else { format!("{n} downloads") };
    // Older ones are in the total.
    let rows = f.section(c, "Downloads", &[&[54.0][..], &vec![34.0; list.len().min(5)]].concat());
    c.label(rows[0], &if list.is_empty() { "No downloads to show".into() } else { times(list.iter().map(|l| l.1).sum()) }, &about, 0);
    for (r, (v, n)) in rows[1..].iter().zip(list) {
        c.text(&format!("Version {v}"), *r, UI, c.c(theme::TEXT), DT_LEFT);
        c.text(&times(*n), *r, UI, c.c(theme::MUTED), DT_RIGHT);
    }
}

fn fast_flags(c: &mut Canvas, app: &App, f: &mut Flow) {
    let fl = &app.flags;
    let rows = f.section(c, "FastFlags", &[50.0, 50.0]);
    c.label(rows[0], "Use my own FastFlags", "Only for clients launched from LomaStrap. Other launchers keep theirs. Open clients need a restart.", c.s(50.0));
    c.switch(rows[0], fl.on, Action::UseFlags);
    let r = rows[1];
    c.label(r, "All at once", "Low graphics sets the controls below for speed. Copy and Paste use JSON.", c.s(340.0));
    for (i, (t, w, a)) in [("Paste", 62.0, Action::PasteFlags), ("Copy", 62.0, Action::CopyFlags), ("Reset", 62.0, Action::ResetFlags), ("Low graphics", 112.0, Action::LowFlags)].into_iter().enumerate() {
        let x = r.right - c.s([62.0, 132.0, 202.0, 322.0][i]);
        c.button(rect(x, (r.top + r.bottom - c.s(30.0)) / 2, c.s(w), c.s(30.0)), t, a, Kind::Plain);
    }
    let split = flags::SETTINGS.iter().position(|s| s.choices.len() == 2).unwrap_or(0);
    let rows = f.section(c, "Graphics", &vec![50.0; split]);
    for (i, (r, s)) in rows.iter().zip(&flags::SETTINGS).enumerate() {
        c.label(*r, s.name, s.about, c.s(180.0));
        stepper_wide(c, *r, 164.0, fl.choice(i).map_or("Custom", |n| s.choices[n].0), Action::Flag(i, -1), Action::Flag(i, 1));
    }
    let rows = f.section(c, "Extras", &vec![50.0; flags::SETTINGS.len() - split]);
    for (i, (r, s)) in (split..).zip(rows.iter().zip(&flags::SETTINGS[split..])) {
        c.label(*r, s.name, s.about, c.s(50.0));
        let on = fl.choice(i) == Some(1);
        c.switch(*r, on, Action::Flag(i, 0));
    }

    let text = fl.text();
    let tall = (text.lines().count() as f32 * 14.5 + 20.0).clamp(120.0, 340.0);
    let r = f.section(c, "Custom JSON", &[tall + 82.0])[0];
    c.text("Every flag as JSON, together with the controls above. Click to edit, click outside to save, Escape to cancel.", rect(r.left, r.top + c.s(10.0), wd(r), c.s(18.0)), SMALL, c.c(theme::MUTED), DT_LEFT);
    c.field(rect(r.left, r.top + c.s(36.0), wd(r), c.s(tall)), &text, "{\n  \"FFlagDebugSkyGray\": \"True\"\n}", Field::Json, app.editing == Some(Field::Json));
    let ignored: Vec<&str> = fl.ignored().collect();
    let (line, ink) = if let Some((_, why)) = &fl.draft {
        (format!("Not saved yet. {why}"), theme::DANGER)
    } else if !fl.on && !fl.set.is_empty() {
        ("Not used until you turn on \u{201c}Use my own FastFlags\u{201d} at the top.".into(), theme::WARN)
    } else if !ignored.is_empty() {
        (format!("{} flags. Roblox ignores {}: {}", fl.set.len(), ignored.len(), ignored.join(", ")), theme::WARN)
    } else if fl.set.is_empty() {
        ("No flags set.".into(), theme::MUTED)
    } else {
        (format!("{} flags, all accepted by Roblox.", fl.set.len()), theme::OK)
    };
    c.text(&line, rect(r.left, r.bottom - c.s(36.0), wd(r), c.s(18.0)), SMALL, c.c(ink), DT_LEFT);
}

fn stepper(c: &mut Canvas, row: RECT, value: &str, less: Action, more: Action) {
    stepper_wide(c, row, 124.0, value, less, more);
}

fn stepper_wide(c: &mut Canvas, row: RECT, wide: f32, value: &str, less: Action, more: Action) {
    let (w, h) = (c.s(34.0), c.s(28.0));
    let b = rect(row.right - c.s(wide), (row.top + row.bottom - h) / 2, c.s(wide), h);
    c.shape(b, c.t.radius * 0.75, Some(c.c(theme::INPUT)), Some(c.c(theme::BORDER)));
    for (x, sign, a) in [(b.left, "\u{2212}", less), (b.right - w, "+", more)] {
        let q = rect(x, b.top, w, h);
        if c.hover == Some(a) {
            c.fill(q, c.t.radius * 0.75, c.c(theme::HOVER));
        }
        c.text(sign, q, UI, c.c(theme::MUTED), DT_CENTER);
        c.hit(q, a);
    }
    c.text(value, b, UI, c.c(theme::TEXT), DT_CENTER);
}

/// Playtime by day, and the most played games and busiest accounts.
fn playtime(c: &mut Canvas, app: &App, f: &mut Flow) {
    let s = &app.stats;
    let hide = app.settings.is(Opt::Streamer);
    let lines = s.games.len().max(s.accounts.len()).min(5);
    let mut heights = vec![230.0];
    if lines > 0 && !hide {
        heights.push(lines as f32 * 30.0 + 52.0);
    }
    let rows = f.section(c, "Playtime", &heights);
    let r = rows[0];
    let days = s.days.len();
    let hovered = match c.hover {
        Some(Action::Day(i)) => s.days.get(i).copied(),
        _ => None,
    };
    let today = s.days.last().map_or(0, |d| d.0);
    let head = RECT { bottom: r.top + c.s(56.0), ..r };
    let (title, about) = match hovered {
        Some((d, secs)) => (if secs == 0 { "Nothing".into() } else { history::length(secs) }, history::day_name(d, today)),
        None => (if s.total == 0 { "Nothing yet".into() } else { history::length(s.total) }, format!("In the last {days} days, all clients added up")),
    };
    c.text(&title, RECT { top: head.top + c.s(8.0), bottom: head.top + c.s(34.0), ..head }, TITLE, c.c(theme::TEXT), DT_LEFT);
    c.text(&about, RECT { top: head.top + c.s(34.0), bottom: head.top + c.s(52.0), ..head }, SMALL, c.c(theme::MUTED), DT_LEFT);
    for (i, n) in [30, 7].into_iter().enumerate() {
        let on = days == n as usize;
        let b = rect(r.right - c.s(76.0) * (i as i32 + 1) + c.s(4.0), head.top + c.s(12.0), c.s(72.0), c.s(28.0));
        c.button(b, &format!("{n} days"), Action::Span(n), if on { Kind::Primary } else { Kind::Plain });
    }

    // One scale from zero, up to a round number of hours.
    let plot = RECT { left: r.left + c.s(34.0), top: head.bottom + c.s(10.0), right: r.right, bottom: r.bottom - c.s(28.0) };
    let most = s.days.iter().map(|d| d.1).max().unwrap_or(0) as f32 / 3600.0;
    let top = [1.0, 2.0, 4.0, 6.0, 8.0, 12.0, 16.0, 24.0, 36.0, 48.0, 72.0, 96.0, 144.0, 240.0].into_iter().find(|t| *t >= most).unwrap_or((most / 100.0).ceil() * 100.0);
    for (at, label) in [(0.0, "0".to_string()), (0.5, if top == 1.0 { "30m".into() } else { format!("{}h", top / 2.0) }), (1.0, format!("{top}h"))] {
        let y = plot.bottom - (ht(plot) as f32 * at) as i32;
        c.fill(RECT { top: y, bottom: y + 1, ..plot }, 0.0, c.c(if at == 0.0 { theme::STRONG } else { theme::BORDER }));
        c.text(&label, RECT { left: r.left, right: plot.left - c.s(8.0), top: y - c.s(9.0), bottom: y + c.s(9.0) }, SMALL, c.c(theme::FAINT), DT_RIGHT);
    }
    let slot = |i: usize| plot.left + (wd(plot) as f32 * i as f32 / days.max(1) as f32) as i32;
    for (i, (day, secs)) in s.days.iter().enumerate() {
        let column = RECT { left: slot(i), right: slot(i + 1), top: plot.top, bottom: plot.bottom };
        let w = (wd(column) - c.s(4.0)).min(c.s(24.0)).max(2);
        let h = ((ht(plot) as f32 * *secs as f32 / 3600.0 / top) as i32).max(if *secs > 0 { c.s(2.0) } else { 0 });
        let hot = c.hover == Some(Action::Day(i));
        if hot {
            c.fill(column, 4.0, c.c(theme::HOVER));
        }
        if h > 0 {
            let b = rect((column.left + column.right - w) / 2, plot.bottom - h, w, h);
            let ink = c.c(theme::ACCENT);
            c.fill(b, 4.0, ink);
            c.fill(RECT { top: b.bottom - (h / 2).min(c.s(4.0)), ..b }, 0.0, ink); // Flat where it stands on the line.
            if hot {
                c.fill(b, 4.0, 0x2effffff);
            }
        }
        let (week, date) = history::short_day(*day);
        let name = if days <= 7 { Some(if *day == today { "Today".into() } else { week }) } else if (days - 1 - i) % 7 == 0 { Some(date) } else { None };
        if let Some(n) = name {
            let mid = (column.left + column.right) / 2;
            let half = c.s(40.0);
            let mut at = RECT { left: mid - half, right: mid + half, top: plot.bottom + c.s(6.0), bottom: plot.bottom + c.s(24.0) };
            let over = (at.right - r.right).max(0).min(half - c.width(&n, SMALL) / 2);
            (at.left, at.right) = (at.left - over, at.right - over);
            c.text(&n, at, SMALL, c.c(theme::MUTED), DT_CENTER);
        }
        c.hit(RECT { bottom: r.bottom, ..column }, Action::Day(i));
    }

    let Some(r) = rows.get(1) else { return };
    let gap = c.s(28.0);
    let w = (wd(*r) - gap) / 2;
    for (col, (name, list, other)) in [("Games", &s.games, "A game"), ("Accounts", &s.accounts, "Unknown account")].into_iter().enumerate() {
        let x = r.left + col as i32 * (w + gap);
        c.text(name, rect(x, r.top + c.s(10.0), w, c.s(22.0)), BOLD, c.c(theme::TEXT), DT_LEFT);
        let most = list.first().map_or(1, |l| l.1).max(1);
        for (i, (label, secs)) in list.iter().take(5).enumerate() {
            let y = r.top + c.s(38.0) + i as i32 * c.s(30.0);
            let at = rect(x, y, w, c.s(18.0));
            c.text(if label.is_empty() { other } else { label }, RECT { right: at.right - c.s(74.0), ..at }, SMALL, c.c(theme::TEXT), DT_LEFT);
            c.text(&history::length(*secs), at, SMALL, c.c(theme::MUTED), DT_RIGHT);
            let bar = rect(x, y + c.s(20.0), w, c.s(4.0));
            c.fill(bar, 2.0, c.c(theme::HOVER));
            c.fill(RECT { right: bar.left + ((w as f32 * *secs as f32 / most as f32) as i32).max(c.s(4.0)), ..bar }, 2.0, c.c(theme::ACCENT));
        }
    }
}

/// Who played what: running sessions first, then finished ones by day, newest on top.
fn history(c: &mut Canvas, app: &App, f: &mut Flow) {
    let (now, all) = (history::now(), &app.sessions);
    let today = history::local(now).day;
    let hide = app.settings.is(Opt::Streamer);
    let line = |c: &Canvas, r: RECT, e: &Entry| {
        if c.unseen(r) {
            return;
        }
        let end = if e.end == 0 { now } else { e.end };
        let or = |s: &str, other: &str| if s.is_empty() || hide { other.to_string() } else { s.to_string() };
        let mid = (r.top + r.bottom) / 2;
        let (top, low) = (RECT { top: mid - c.s(18.0), bottom: mid, ..r }, RECT { top: mid, bottom: mid + c.s(17.0), ..r });
        let split = r.right - c.s(270.0);
        c.text(&or(&e.game, "A game"), RECT { right: split, ..top }, BOLD, c.c(theme::TEXT), DT_LEFT);
        c.text(&or(&e.account, "Roblox"), RECT { right: split, ..low }, SMALL, c.c(theme::MUTED), DT_LEFT);
        c.text(&history::length(end.saturating_sub(e.start)), top, BOLD, c.c(theme::TEXT), DT_RIGHT);
        let (how, ink) = match e.how.as_str() {
            _ if e.end == 0 => ("Playing now", theme::OK),
            "" => ("Still open when LomaStrap closed", theme::MUTED),
            h => (h, if e.bad { theme::DANGER } else { theme::MUTED }),
        };
        let from = history::clock(&history::local(e.start));
        let times = if e.end == 0 { format!("since {from}  \u{b7}  ") } else { format!("{from} \u{2013} {}  \u{b7}  ", history::clock(&history::local(e.end))) };
        let w = c.width(how, SMALL).min(c.s(200.0));
        c.text(how, RECT { left: r.right - w, ..low }, SMALL, c.c(ink), DT_RIGHT);
        c.text(&times, RECT { left: split - c.s(60.0), right: r.right - w, ..low }, SMALL, c.c(theme::FAINT), DT_RIGHT);
    };
    let played: u64 = all.list.iter().chain(&all.open).filter(|e| history::local(e.start).day == today).map(|e| if e.end == 0 { now } else { e.end }.saturating_sub(e.start)).sum();
    playtime(c, app, f);
    let rows = f.section(c, "Session history", &[50.0]);
    let note = if all.list.is_empty() && all.open.is_empty() { "Games you play show up here. It stays on this PC.".to_string() } else { format!("{} sessions kept on this PC, the newest 500 at most.", all.list.len() + all.open.len()) };
    c.label(rows[0], &format!("Played today: {}", if played == 0 { "nothing yet".into() } else { history::length(played) }), &note, c.s(90.0));
    if !all.list.is_empty() {
        let sure = app.clear_armed.is_some_and(|t| t.elapsed().as_secs() < 3);
        let r = rows[0];
        c.button(rect(r.right - c.s(72.0), (r.top + r.bottom - c.s(30.0)) / 2, c.s(72.0), c.s(30.0)), if sure { "Sure?" } else { "Clear" }, Action::ClearHistory, if sure { Kind::Primary } else { Kind::Plain });
    }
    if !all.open.is_empty() {
        let rows = f.section(c, "Now", &vec![52.0; all.open.len()]);
        rows.iter().zip(&all.open).for_each(|(r, e)| line(c, *r, e));
    }
    let mut rest = &all.list[..];
    while let Some(last) = rest.last() {
        let day = history::local(last.start).day;
        let n = rest.iter().rev().take_while(|e| history::local(e.start).day == day).count();
        let rows = f.section(c, &history::day_name(day, today), &vec![52.0; n]);
        rows.iter().zip(rest.iter().rev()).for_each(|(r, e)| line(c, *r, e));
        rest = &rest[..rest.len() - n];
    }
}

fn appearance(c: &mut Canvas, app: &App, f: &mut Flow) {
    let th = &app.themes;
    let pick = |r: RECT, c: &Canvas| rect(r.right - c.s(150.0), (r.top + r.bottom - c.s(30.0)) / 2, c.s(150.0), c.s(30.0));
    let rows = f.section(c, "Interface", &[266.0]);
    let r = rows[0];
    let (gap, across) = (c.s(12.0), 3);
    let (w, h) = ((wd(r) - gap * (across - 1)) / across, c.s(115.0));
    for (i, s) in SKINS.iter().enumerate() {
        let (x, y) = (i as i32 % across, i as i32 / across);
        let b = rect(r.left + x * (w + gap), r.top + c.s(12.0) + y * (h + gap), w, h);
        let (on, hot) = (app.settings.skin == i, c.hover == Some(Action::Skin(i)));
        c.shape(b, c.t.radius, Some(c.c(if on || hot { theme::ACTIVE } else { theme::HOVER })), Some(c.c(if on { theme::ACCENT } else { theme::BORDER })));
        let sw = c.s(118.0).min(wd(b) - c.s(20.0));
        sketch(c, rect((b.left + b.right - sw) / 2, b.top + c.s(10.0), sw, c.s(72.0)), s);
        let foot = RECT { top: b.bottom - c.s(28.0), left: b.left + c.s(10.0), right: b.right - c.s(10.0), bottom: b.bottom - c.s(6.0) };
        let ink = c.mark(s.name, &format!("Interface look. {}", s.about), b.top, false);
        c.text(s.name, foot, BOLD, ink, DT_LEFT);
        if wd(foot) > c.width(s.name, BOLD) + c.width(s.about, SMALL) + c.s(10.0) {
            c.text(s.about, foot, SMALL, c.c(theme::MUTED), DT_RIGHT);
        }
        c.hit(b, Action::Skin(i));
    }

    let rows = f.section(c, "Appearance", &[50.0; 5]);
    c.label(rows[0], "Theme", "Match system just follows whatever Windows is set to.", c.s(160.0));
    let name = match &th.active {
        Active::System => "Match system",
        Active::Builtin(i) => BUILTIN[*i].0,
        Active::Custom => "Custom",
        Active::Saved(n) => n,
    };
    c.dropdown(pick(rows[0], c), name, Menu::Theme);
    c.label(rows[1], "Recording mode", "Turns Streamer mode and Stream-proof on or off together.", c.s(50.0));
    c.switch(rows[1], app.recording(), Action::Recording);
    toggles(c, app, &rows[2..], &[
        (Opt::Streamer, "Streamer mode", "Hides previews and account names, and masks IDs, IPs and your Windows name in the logs."),
        (Opt::StreamProof, "Stream-proof", "You still see LomaStrap, but recordings, screenshots and screen shares don't. Roblox stays visible."),
        (Opt::Tooltips, "Tooltips", "The little labels that appear when you hover a control."),
    ]);

    let set = !th.look.file.is_empty();
    let rows = f.section(c, "Background image", &vec![50.0; if set { 3 } else { 1 }]);
    c.label(rows[0], "Picture", "Shows behind the app, like a wallpaper. LomaStrap keeps its own copy.", c.s(180.0));
    let at = |r: RECT, back: f32, w: f32, c: &Canvas| rect(r.right - c.s(back), (r.top + r.bottom - c.s(30.0)) / 2, c.s(w), c.s(30.0));
    let r = rows[0];
    if set {
        c.button(at(r, 164.0, 78.0, c), "Change", Action::PickImage, Kind::Plain);
        c.button(at(r, 78.0, 78.0, c), "Remove", Action::DropImage, Kind::Plain);
        c.label(rows[1], "Blur", "How soft the picture looks.", c.s(140.0));
        stepper(c, rows[1], &th.look.blur.to_string(), Action::Blur(-2), Action::Blur(2));
        c.label(rows[2], "Dim", "How much it fades into the background color, so text stays easy to read.", c.s(140.0));
        stepper(c, rows[2], &format!("{}%", th.look.dim), Action::Dim(-10), Action::Dim(10));
    } else {
        c.button(at(r, 90.0, 90.0, c), "Choose\u{2026}", Action::PickImage, Kind::Primary);
    }

    let mut hs = vec![50.0];
    hs.extend([44.0; theme::N]);
    hs.extend([176.0, 54.0, 54.0]);
    let rows = f.section(c, "Custom theme", &hs);
    c.label(rows[0], "Base theme", "Anything you don't change comes from here.", c.s(160.0));
    c.dropdown(pick(rows[0], c), BUILTIN[th.custom.base].0, Menu::Base);
    let editing = |x: Field| app.editing == Some(x);
    for (i, (label, var)) in TOKENS.iter().enumerate() {
        let r = rows[i + 1];
        let mid = (r.top + r.bottom) / 2;
        let ink = c.mark(label, &format!("Color {var}"), r.top, false);
        c.text(label, RECT { top: mid - c.s(17.0), bottom: mid, right: r.right - c.s(180.0), ..r }, BOLD, ink, DT_LEFT);
        c.text(var, RECT { top: mid, bottom: mid + c.s(16.0), right: r.right - c.s(180.0), ..r }, MONO, c.c(theme::MUTED), DT_LEFT);
        let base = BUILTIN[th.custom.base].1[i];
        let b = rect(r.right - c.s(132.0), mid - c.s(13.0), c.s(132.0), c.s(26.0));
        c.field(b, &th.custom.over[i], &show_color(base), Field::Color(i), editing(Field::Color(i)));
        let sw = rect(b.left - c.s(34.0), b.top + c.s(2.0), c.s(26.0), c.s(22.0));
        let shown = parse_color(&th.custom.over[i]).unwrap_or(base) | 0xff00_0000;
        c.swatch(sw, shown, false, Action::Swatch(i));
    }
    let r = rows[theme::N + 1];
    let ink = c.mark("Custom CSS", "", r.top, false);
    c.text("Custom CSS", rect(r.left, r.top + c.s(8.0), wd(r), c.s(18.0)), BOLD, ink, DT_LEFT);
    c.text("Variables on top of everything else: the ones above, --radius-md, --font-ui, --font-mono.", rect(r.left, r.top + c.s(26.0), wd(r), c.s(16.0)), SMALL, c.c(theme::MUTED), DT_LEFT);
    c.field(rect(r.left, r.top + c.s(50.0), wd(r), c.s(114.0)), &th.custom.css, ":root[data-theme] {\n  --radius-md: 10px;\n}", Field::Css, editing(Field::Css));

    let r = rows[theme::N + 2];
    let line = |n: i32, w: f32, c: &Canvas, r: RECT| rect(r.right - n, (r.top + r.bottom - c.s(30.0)) / 2, c.s(w), c.s(30.0));
    let own = matches!(th.active, Active::Saved(_));
    let extra = if own { c.s(68.0) } else { 0 };
    c.label(r, "Save", "Saving the same name updates it.", c.s(230.0) + extra);
    c.field(line(c.s(216.0) + extra, 146.0, c, r), &app.theme_name, "Theme name", Field::Name, editing(Field::Name));
    c.button(line(c.s(62.0) + extra, 62.0, c, r), "Save", Action::SaveTheme, Kind::Plain);
    if own {
        c.button(line(c.s(62.0), 62.0, c, r), "Delete", Action::DeleteTheme, Kind::Plain);
    }
    let r = rows[theme::N + 3];
    c.label(r, "Share", "Themes travel as JSON on the clipboard.", c.s(220.0));
    for (i, (t, a)) in [("Copy", Action::CopyTheme), ("Paste", Action::PasteTheme), ("Clear", Action::ClearTheme)].into_iter().enumerate() {
        c.button(line(c.s(62.0) + (2 - i as i32) * c.s(70.0), 62.0, c, r), t, a, Kind::Plain);
    }
}

// ---- Pop-up window: menus and tooltips. Its own window, because live previews draw over the main one.

pub struct Item {
    pub label: String,
    pub action: Action,
    pub checked: bool,
}

pub fn menu_items(app: &App, m: Menu) -> Vec<Item> {
    match m {
        Menu::Clients => {
            let mut v = vec![Item { label: "All clients".into(), action: Action::Select(None), checked: app.selected.is_none() }];
            v.extend(app.instances.iter().map(|i| Item { label: format!("PID {}", i.pid), action: Action::Select(Some(i.pid)), checked: app.selected == Some(i.pid) }));
            if !app.instances.is_empty() {
                let n = if app.selected.is_some() { 1 } else { app.instances.len() };
                let label = if app.kill_armed { format!("Sure? Ends {n}") } else { "Kill selected".into() };
                v.push(Item { label, action: Action::KillSelected, checked: false });
            }
            v
        }
        Menu::Options => {
            let flip = |o: Opt, label: &str| Item { label: label.into(), action: Action::Flip(o), checked: app.settings.is(o) };
            vec![
                flip(Opt::Background, "Start in background"),
                flip(Opt::Previews, "Live previews"),
                flip(Opt::Mute, "Mute in background"),
                Item { label: "Limit to 30 fps".into(), action: Action::Fps(30), checked: app.settings.fps == 30 },
                Item { label: "Limit to 60 fps".into(), action: Action::Fps(60), checked: app.settings.fps == 60 },
                flip(Opt::Rejoin, "Auto-rejoin"),
                flip(Opt::Notify, "Notifications"),
                flip(Opt::Memory, "Memory warning"),
                Item { label: "Recording mode".into(), action: Action::Recording, checked: app.recording() },
                Item { label: "Website Play button".into(), action: Action::PlayButton, checked: app.play_button },
            ]
        }
        Menu::Search if app.found.is_empty() => vec![Item { label: "Nothing found".into(), action: Action::Nothing, checked: false }],
        Menu::Search => app.found.iter().enumerate().map(|(i, e)| Item { label: e.title.clone(), action: Action::Found(i), checked: false }).collect(),
        Menu::Theme => app.themes.choices().into_iter().enumerate().map(|(i, (label, a))| Item { label, action: Action::Theme(i), checked: a == app.themes.active }).collect(),
        Menu::Base => BUILTIN.iter().enumerate().map(|(i, b)| Item { label: b.0.into(), action: Action::Base(i), checked: i == app.themes.custom.base }).collect(),
    }
}

const ITEM: f32 = 32.0;
/// Height of a menu at this scale; Kill has a divider above it.
pub fn menu_height(app: &App, m: Menu) -> i32 {
    let v = menu_items(app, m);
    let kill = v.iter().any(|i| i.action == Action::KillSelected);
    ((v.len() as f32 * ITEM + 8.0 + if kill { 9.0 } else { 0.0 }) * app.scale) as i32
}

pub fn tip_size(app: &App, text: &str) -> (i32, i32) {
    unsafe {
        let dc = GetDC(null_mut());
        let old = SelectObject(dc, app.fonts[SMALL] as _);
        let w: Vec<u16> = text.encode_utf16().collect();
        let mut z = zeroed::<SIZE>();
        GetTextExtentPoint32W(dc, w.as_ptr(), w.len() as i32, &mut z);
        SelectObject(dc, old);
        ReleaseDC(null_mut(), dc);
        (z.cx + (18.0 * app.scale) as i32, (26.0 * app.scale) as i32)
    }
}

/// What a toast looks like: a line of color, a title of up to two lines and up to three lines of text.
pub fn toast(app: &App, title: &str, text: &str, color: u32) -> Buffer {
    const WIDE: f32 = 340.0;
    let s = |v: f32| (v * app.scale) as i32;
    let height = |t: &str, font: usize, most: i32| unsafe {
        if t.is_empty() {
            return 0;
        }
        let dc = GetDC(null_mut());
        let old = SelectObject(dc, app.fonts[font] as _);
        let mut w: Vec<u16> = t.encode_utf16().collect();
        let mut r = rect(0, 0, s(WIDE - 38.0), 0);
        DrawTextW(dc, w.as_mut_ptr(), w.len() as i32, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
        let mut m = zeroed::<TEXTMETRICW>();
        GetTextMetricsW(dc, &mut m);
        SelectObject(dc, old);
        ReleaseDC(null_mut(), dc);
        r.bottom.min(m.tmHeight * most)
    };
    let (head, body) = (height(title, BOLD, 2), height(text, SMALL, 3));
    let between = if body > 0 { s(3.0) } else { 0 };
    let b = Buffer::new(s(WIDE), head + between + body + s(26.0));
    draw(app, &b, &app.theme, None, Back::Plain(app.theme.c[theme::CARD]), |c, r| {
        c.fill(rect(c.s(10.0), c.s(12.0), c.s(4.0), ht(r) - c.s(24.0)), 2.0, color | 0xff00_0000);
        let r = RECT { left: c.s(24.0), right: r.right - c.s(14.0), top: c.s(13.0), bottom: c.s(13.0) + head };
        let how = DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS | DT_EDITCONTROL;
        c.text_flags(title, r, BOLD, c.c(theme::TEXT), how);
        c.text_flags(text, RECT { top: r.bottom + between, bottom: r.bottom + between + body, ..r }, SMALL, c.c(theme::MUTED), how);
    });
    b
}

pub fn paint_popup(app: &mut App, hwnd: HWND, screen: HDC) {
    let (w, h) = client_size(hwnd);
    let b = Buffer::new(w, h);
    app.popup_hits = draw(app, &b, &app.theme, app.popup_hover, Back::Plain(app.theme.c[theme::CARD]), |c, r| {
        let Some(m) = app.menu else {
            c.text(app.tip, r, SMALL, c.c(theme::TEXT), DT_CENTER);
            return;
        };
        let mut y = c.s(4.0);
        for i in menu_items(app, m) {
            let kill = i.action == Action::KillSelected;
            if kill {
                c.fill(rect(c.s(4.0), y + c.s(4.0), wd(r) - c.s(8.0), 1), 0.0, c.c(theme::STRONG));
                y += c.s(9.0);
            }
            let b = rect(c.s(4.0), y, wd(r) - c.s(8.0), c.s(ITEM));
            let armed = kill && app.kill_armed;
            if armed || c.hover == Some(i.action) {
                c.fill(b, c.t.radius * 0.6, c.c(if armed { theme::ACCENT } else { theme::ACTIVE }));
            }
            let (ox, oy) = (b.left + c.s(11.0), (b.top + b.bottom) / 2);
            if i.checked {
                c.polyline(&[(0.0, 0.0), (3.5, 3.5), (10.0, -4.0)], (ox, oy), c.c(theme::ACCENT));
            }
            let ink = c.c(if armed { theme::ON_ACCENT } else { theme::TEXT });
            if kill {
                c.polyline(&[(4.0, -5.0), (0.0, -5.0), (0.0, 5.0), (4.0, 5.0)], (ox, oy), ink);
                c.polyline(&[(4.0, 0.0), (11.0, 0.0)], (ox, oy), ink);
                c.polyline(&[(8.0, -3.0), (11.0, 0.0), (8.0, 3.0)], (ox, oy), ink);
            }
            if m == Menu::Search {
                let r = RECT { left: b.left + c.s(10.0), right: b.right - c.s(10.0), ..b };
                let place = match i.action {
                    Action::Found(n) => app.found.get(n).map_or("", |e| &e.place),
                    _ => "",
                };
                // The title comes first when there isn't room for both.
                let left = (r.left + c.width(&i.label, UI) + c.s(12.0)).min(r.right);
                c.text(&i.label, r, UI, if place.is_empty() { c.c(theme::MUTED) } else { ink }, DT_LEFT);
                if r.right - left > c.s(40.0) {
                    c.text(place, RECT { left, ..r }, SMALL, c.c(theme::MUTED), DT_RIGHT);
                }
            } else {
                c.text(&i.label, RECT { left: b.left + c.s(32.0), right: b.right - c.s(8.0), ..b }, UI, ink, DT_LEFT);
            }
            c.hit(b, i.action);
            y = b.bottom;
        }
    });
    b.show(screen);
    #[cfg(feature = "mock")]
    crate::util::dump("pop.txt", &app.popup_hits);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_focus() {
        for (w, h) in [(40, 30), (41, 33), (4, 4), (3, 50)] {
            let mut px = vec![0x123456; w * h];
            soften(&mut px, w, h, 1.0);
            assert!(px.iter().all(|p| *p == 0x123456), "a plain picture stays as it is");
        }
        let mut px: Vec<u32> = (0..80 * 40).map(|i| if i % 80 < 40 { 0 } else { 0xffffff }).collect();
        soften(&mut px, 80, 40, 1.0);
        let row = &px[20 * 80..21 * 80];
        assert!(row.windows(2).all(|p| p[0] & 255 <= p[1] & 255) && row[0] == 0 && row[79] == 0xffffff && (60..200).contains(&(row[40] & 255)));
    }

    #[test]
    fn blur_keeps_the_panel() {
        let (w, h) = (40, 60);
        let page = vec![0x204060; (w * h) as usize];
        let panel = vec![0xff80_80ffu32; 20 * 30];
        let run = |top, from| {
            let mut o = vec![0; page.len()];
            compose(&mut o, &page, (w, h), &panel, (10, 20, 30), (top, from), 256);
            o
        };
        let o = run(15, 15);
        assert_eq!((o[(20 * w + 15) as usize], o[(14 * w + 15) as usize], o[(20 * w + 5) as usize]), (0x8080ff, 0x204060, 0x204060));
        let o = run(15, 24); // Ten steps: the edges fade over ten rows, the middle stays solid.
        let red = |y: i32| o[(y * w + 15) as usize] >> 16;
        assert!((15..24).all(|y| red(y) < red(y + 1)) && red(30) == 0x80 && red(44) == 0x80 && red(53) < red(45) && red(54) == 0x20, "{:?}", (14..56).map(red).collect::<Vec<_>>());
        run(-20, 70);
        run(59, 200);
    }

    #[test]
    fn dashboard_fits() {
        for ((w, h, k), skin) in [(804, 521, 1.0), (984, 641, 1.0), (1900, 1000, 1.5)].into_iter().flat_map(|s| SKINS.iter().map(move |k| (s, k))) {
            for (logs, bar) in [(false, false), (true, false), (true, true)] {
                for n in 0..=12 {
                    let r = rect(0, 0, w, h);
                    let m = regions(r, k, bar, skin).main;
                    let d = dash(r, n, k, logs, bar, 99, skin);
                    assert_eq!(d.rows.len(), n);
                    assert!(d.rows.iter().flatten().count() + d.step > n.min(d.fit), "{} {n}", skin.name);
                    assert!(n == 0 || d.rows[n - 1].is_some(), "scrolling to the end shows the last one");
                    assert!(d.rows.iter().flatten().all(|c| c.all.right < d.card.right && c.all.bottom < d.card.bottom));
                    assert!(d.card.bottom <= m.bottom && (!logs || ht(d.logs) > (100.0 * k) as i32), "{} {w}x{h} logs {}", skin.name, ht(d.logs));
                }
            }
        }
    }
}
