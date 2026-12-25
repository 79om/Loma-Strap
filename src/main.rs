#![cfg_attr(not(test), windows_subsystem = "windows")]
#![allow(clippy::missing_safety_doc)]

mod account;
mod audio;
mod backdrop;
mod card;
mod config;
mod console;
mod discord;
mod flags;
mod fps;
mod history;
mod instance;
mod motion;
mod net;
mod news;
mod peek;
#[cfg(feature = "dev")]
mod publish;
mod picker;
mod read;
mod rejoin;
mod report;
mod server;
mod roblox;
mod search;
mod settings;
mod setup;
mod shot;
mod sign;
mod skin;
mod theme;
mod toast;
mod ui;
mod update;
mod util;

use instance::{open_client, windows, Instance, Locks};
use console::{Console, Level};
use rejoin::{judge, Rejoin, Stage, Verdict};
use settings::{Opt, Settings};
use theme::{Theme, Themes};
use std::{
    cell::RefCell, collections::HashMap, mem::{size_of, zeroed}, os::windows::io::IntoRawHandle, os::windows::process::CommandExt, path::PathBuf,
    process::Command, ptr::{null, null_mut}, sync::{mpsc, Mutex}, time::{Duration, Instant, SystemTime},
};
use ui::{Action, Field, Menu, Page};
use util::wide;
use windows_sys::Win32::{
    Foundation::*, Graphics::{Dwm::*, Gdi::*, GdiPlus::{GdiplusStartup, GdiplusStartupInput}}, System::{Com::*, DataExchange::*, LibraryLoader::GetModuleHandleW, Memory::*},
    UI::{Accessibility::HWINEVENTHOOK, Controls::{EM_SETLIMITTEXT, EM_SETSEL, WM_MOUSELEAVE}, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

#[cfg(not(feature = "mock"))]
const CLASS: &str = "LomaStrapWindow";
#[cfg(feature = "mock")]
const CLASS: &str = "LomaStrapMockWindow";

const WM_WORKER: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const WM_SHOWN: u32 = WM_APP + 3;
const WM_REVEAL: u32 = WM_APP + 4;
/// Switches mini mode; moving the window sends messages of its own, so not from inside `with`.
const WM_MINI: u32 = WM_APP + 5;
/// Opens the picture dialog, which runs its own message loop.
const WM_IMAGE: u32 = WM_APP + 6;
/// Next frame of the big preview growing.
const WM_PEEK: u32 = WM_APP + 7;
/// Opens the Options menu on the option that was searched for, once the dashboard is drawn.
const WM_OPTION: u32 = WM_APP + 10;
/// Leave and start again as the new version; wParam 1 stays in the tray.
const WM_AGAIN: u32 = WM_APP + 8;
/// File dialog for the signing key; wParam 1 restores it.
#[cfg(feature = "dev")]
const WM_KEYFILE: u32 = WM_APP + 9;
/// Next frame of toasts moving.
const WM_TOAST: u32 = WM_APP + 11;
/// A toast was clicked; lParam 1 opens the window.
const WM_TOASTED: u32 = WM_APP + 12;
const TICK: usize = 1;
const TIP: usize = 2;
const FOLLOW: usize = 3;
const TOAST: usize = 4;
const LINK_TAG: usize = 0x476F_756C;

/// Messages from worker threads and other LomaStrap processes; drained on the UI thread.
enum Event {
    Progress(f32),
    Launched { pid: u32, handle: usize, background: bool, rejoin: u32, setup: (u32, Option<String>) },
    Failed(String, u32),
    Link(String),
    Name(u64, String),
    Game(u64, String, u64),
    Online(u32, bool),
    Warn(String),
    Servers(u64, Vec<server::Found>),
    /// How posting to Discord went; true for the test message.
    Discord(Result<(), String>, bool),
    /// A screenshot for the clipboard.
    Picture(Vec<u8>),
    /// How a screenshot went, and whether it was for Discord.
    Shot(Result<(), String>, bool),
    /// The name of the server, to copy.
    ServerName(Result<String, String>),
    /// Version and notes of an update that was put in place; true if the user asked.
    Updated(Result<Option<(String, String)>, String>, bool),
    #[cfg(feature = "dev")]
    Publishing(String),
    #[cfg(feature = "dev")]
    Published(Result<String, String>),
    #[cfg(feature = "dev")]
    Counted(Result<publish::Downloads, String>),
}
static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
static WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

fn window() -> HWND {
    WINDOW.load(std::sync::atomic::Ordering::Relaxed) as HWND
}
fn send(e: Event) {
    EVENTS.lock().unwrap().push(e);
    unsafe { PostMessageW(window(), WM_WORKER, 0, 0) };
}

struct Request {
    args: Vec<String>,
    background: bool,
    /// The rejoin this belongs to, or 0.
    rejoin: u32,
    /// Only hands a link to the newest client; not a client of its own.
    link: bool,
    /// Frame rate limit, or 0.
    fps: u32,
    /// FastFlags file for this client, if the user has their own.
    flags: Option<String>,
}

/// A question in front of everything.
pub enum Question {
    /// Restart open clients so a change reaches them?
    Restart { what: &'static str, pids: Vec<u32> },
    /// Use a config someone shared?
    Config(config::Config),
    /// Restart as the new version?
    Update { version: String, notes: String },
    #[cfg(feature = "dev")]
    Publish(String),
}
pub struct Ask {
    pub about: Question,
    /// Set by the first frame, like the color picker's.
    pub shown: Option<Instant>,
}

/// Keeping LomaStrap itself up to date.
pub struct Updates {
    channel: Option<update::Channel>,
    began: Instant,
    /// This version ran long enough to count as working.
    settled: bool,
    next: Instant,
    busy: bool,
    /// Version and notes of the one that starts next time.
    pub ready: Option<(String, String)>,
    /// How the last look went.
    said: String,
}
impl Updates {
    fn new() -> Self {
        Self { channel: update::channel(), began: Instant::now(), settled: false, next: Instant::now() + FIRST_LOOK, busy: false, ready: None, said: String::new() }
    }
    pub fn connected(&self) -> bool {
        self.channel.is_some()
    }
    pub fn status(&self) -> String {
        match &self.ready {
            _ if cfg!(feature = "dev") => "This is the dev version. It publishes updates and doesn't install them itself.".into(),
            _ if !self.connected() => "This copy isn't connected to updates.".into(),
            Some((v, _)) => format!("Version {v} is ready and starts next time."),
            None if self.busy => "Looking for a new version\u{2026}".into(),
            None if self.said.is_empty() => "Looks for a new version every few hours.".into(),
            None => self.said.clone(),
        }
    }
}
/// Only after `SETTLE`: an update replaces the copy we'd go back to.
const FIRST_LOOK: Duration = Duration::from_secs(if cfg!(feature = "mock") { 4 } else { 30 });
const LOOK_AGAIN: Duration = Duration::from_secs(6 * 3600);
const SETTLE: Duration = Duration::from_secs(if cfg!(feature = "mock") { 2 } else { 20 });

/// The Publish page.
#[cfg(feature = "dev")]
pub struct Publishing {
    pub publisher: publish::Publisher,
    pub ready: Result<publish::Ready, String>,
    pub notes: String,
    /// What it's doing right now.
    pub doing: Option<String>,
    /// How often each version was downloaded, once GitHub said so.
    pub downloads: Option<Result<publish::Downloads, String>>,
    counted: Option<Instant>,
}
#[cfg(feature = "dev")]
impl Publishing {
    fn new() -> Self {
        let mut p = Self { publisher: publish::Publisher::load(), ready: Err(String::new()), notes: String::new(), doing: None, downloads: None, counted: None };
        p.look();
        p
    }
    /// Asks GitHub in the background, at most once a minute unless `now`.
    fn count(&mut self, now: bool) {
        if now || self.counted.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            if let Some(c) = self.publisher.counter() {
                self.counted = Some(Instant::now());
                std::thread::spawn(move || send(Event::Counted(c.run())));
            }
        }
    }
    fn look(&mut self) {
        self.ready = publish::ready();
        // Whoever built it can leave the notes next to it.
        if self.notes.trim().is_empty() {
            self.notes = std::env::current_exe().ok().and_then(|e| std::fs::read_to_string(e.with_file_name("publish").join("notes.txt")).ok()).unwrap_or_default().replace("\r\n", "\n").trim().to_string();
        }
    }
}

pub struct App {
    pub updates: Updates,
    pub configs: config::Configs,
    pub config_name: String,
    /// The saved config whose Delete was clicked once.
    pub drop_armed: Option<(usize, Instant)>,
    #[cfg(feature = "dev")]
    pub dev: Publishing,
    pub ask: Option<Ask>,
    /// The page out of focus behind it, its size and when it was drawn.
    pub soft: Option<(Vec<u32>, (i32, i32), Instant)>,
    /// FPS limit and FastFlags the open clients were offered last.
    applied: (u32, Option<String>),
    /// The look just changed.
    pub reskinned: bool,
    hwnd: HWND,
    pub settings: Settings,
    pub instances: Vec<Instance>,
    pub play_button: bool,
    pub at_start: bool,
    problems: report::Problems,
    pub multi_ok: bool,
    pub pending: u32,
    pub progress: Option<f32>,
    /// Status bar message, and whether it reports a problem.
    pub notice: Option<(String, bool)>,
    pub hover: Option<Action>,
    pub hits: ui::Hits,
    pub scale: f32,
    pub page: Page,
    /// Shrunk to a small always-on-top list.
    pub mini: bool,
    /// Where the full window was.
    full: Option<WINDOWPLACEMENT>,
    /// First client shown in the dashboard list.
    pub list_scroll: usize,
    pub settings_scroll: i32,
    /// Where the wheel asked it to go, and when it last moved towards that.
    scroll_goal: i32,
    scrolled: Option<Instant>,
    /// How far the settings page can scroll.
    pub settings_height: i32,
    /// Client the picker points at; `None` is all of them.
    pub selected: Option<u32>,
    pub kill_armed: bool,
    pub console: Console,
    signed_in: account::SignedIn,
    /// Names looked up so far; empty while asking, or if there was no answer.
    names: HashMap<u64, String>,
    /// Name and start place by universe.
    games: HashMap<u64, (String, u64)>,
    pub labels: account::Labels,
    /// Account whose label color is being picked.
    labelling: String,
    pub rejoins: Vec<Rejoin>,
    rejoin_ids: u32,
    /// Recent rejoins, to stop when an account keeps dropping.
    history: Vec<(Instant, u64)>,
    pub user: String,
    pub themes: Themes,
    pub theme: Theme,
    pub fonts: [HFONT; 7],
    /// The icon at sidebar size.
    pub logo: HICON,
    pub theme_name: String,
    pub editing: Option<Field>,
    /// What search can find, read when its box opens, and what it found.
    index: Vec<search::Entry>,
    pub found: Vec<search::Entry>,
    /// Setting the next frame scrolls to.
    pub seek: Option<String>,
    /// The one search went to last, and when: it stands out for a moment.
    went: Option<(String, Instant)>,
    /// Where the mouse was when the results opened; they ignore it until it moves.
    mouse: (i32, i32),
    /// Option to point at once its menu is open.
    option: Option<Action>,
    edit: HWND,
    edit_brush: HBRUSH,
    pub picker: Option<picker::Picker>,
    /// The page just changed: the next frame starts the animation.
    pub turning: bool,
    pub turn: Option<motion::Turn>,
    /// Live pictures can come back.
    pub resume: bool,
    /// The switch flipped last, and when.
    pub moved: Option<(Action, Instant)>,
    /// Menu rolling open: its full place on screen, and since when.
    unroll: Option<(RECT, Instant)>,
    peek: Option<peek::Peek>,
    toasts: RefCell<toast::Toasts>,
    pub sessions: history::History,
    /// Days the playtime chart covers, and what it shows.
    span: i64,
    pub stats: history::Stats,
    stats_for: Option<(i64, usize, usize, u64)>,
    servers: server::Servers,
    pub webhook: discord::Webhook,
    /// A screenshot is on its way, and when the last one was taken.
    shooting: bool,
    shot_at: Option<Instant>,
    /// It's on the clipboard.
    copied: bool,
    /// The server's name is being read.
    naming: bool,
    pub flags: flags::FastFlags,
    pub clear_armed: Option<Instant>,
    pub backdrop: Option<backdrop::Backdrop>,
    /// Background file that couldn't be read.
    pub unreadable: String,
    /// The window's edge is being dragged.
    pub sizing: bool,
    /// `buffer` holds what's on screen.
    pub buffer_shown: bool,
    pub slide: Option<ui::Slide>,
    pub buffer: Option<ui::Buffer>,
    popup: HWND,
    pub menu: Option<Menu>,
    /// Menu that the current mouse press closed, so releasing on its button doesn't reopen it.
    closed: Option<Menu>,
    pub tip: &'static str,
    pub popup_hits: ui::Hits,
    pub popup_hover: Option<Action>,
    /// The manager itself is on screen, so previews are worth compositing.
    visible: bool,
    tracking: bool,
    locks: Locks,
    queue: mpsc::Sender<Request>,
    icon: HICON,
}

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

/// Runs `f` on the app unless a nested message arrived while it was already in use.
fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(f))
}

impl App {
    fn live(&self) -> bool {
        self.visible && !self.mini && self.page == Page::Dashboard && self.settings.is(Opt::Previews) && !self.settings.is(Opt::Streamer)
    }

    pub fn skin(&self) -> &'static skin::Skin {
        &skin::SKINS[self.settings.skin]
    }

    /// Something lies in front of the page.
    pub fn fronted(&self) -> bool {
        self.picker.is_some() || self.ask.is_some()
    }
    pub fn front_shown(&mut self) -> Option<&mut Option<Instant>> {
        self.picker.as_mut().map(|p| &mut p.shown).or(self.ask.as_mut().map(|a| &mut a.shown))
    }

    /// Asks to restart the open clients if they started with something else than what's set now.
    fn offer_restart(&mut self) {
        let now = (self.settings.fps, self.own_flags());
        let old = std::mem::replace(&mut self.applied, now);
        if old == self.applied {
            return;
        }
        let behind: Vec<&Instance> = self.instances.iter().filter(|i| i.setup != self.applied && !i.hwnd.is_null() && self.rejoins.iter().all(|r| r.pid != i.pid)).collect();
        let what = match (behind.iter().any(|i| i.setup.0 != self.applied.0), behind.iter().any(|i| i.setup.1 != self.applied.1)) {
            (false, false) => return,
            (true, false) => "FPS limit",
            (false, true) => "FastFlags",
            _ => "FPS limit and FastFlags",
        };
        let pids: Vec<u32> = behind.iter().map(|i| i.pid).collect();
        if self.visible && !self.mini {
            (self.hover, self.turning) = (None, false);
            self.ask = Some(Ask { about: Question::Restart { what, pids }, shown: None });
        }
    }

    fn setup(&self) -> config::Config {
        config::Config::capture(&self.settings, &self.themes, &self.flags)
    }
    fn copy_config(&mut self, c: &config::Config) {
        if clipboard_set(self.hwnd, &c.code()) { self.done("Config copied. Paste it to anyone with LomaStrap.") } else { self.problem("Couldn't reach the clipboard.") }
    }
    /// Switches everything over to `c`, keeping what was there for Undo.
    fn use_config(&mut self, c: &config::Config, done: &str) {
        let before = self.setup();
        if let Err(e) = c.apply(&mut self.settings, &mut self.themes, &mut self.flags) {
            return self.problem(e);
        }
        self.configs.before = Some(before);
        self.theme_name = if let theme::Active::Saved(n) = &self.themes.active { n.clone() } else { String::new() };
        self.settings.save();
        self.console.trim(self.settings.scrollback);
        self.done(done);
        self.keep_themes();
        for r in [self.flags.save(), self.configs.save()] {
            if let Err(e) = r {
                self.problem(e);
            }
        }
        (self.turning, self.reskinned) = (self.visible && !self.mini, true);
        self.offer_restart();
        self.pace();
    }

    /// Looks for a new version in the background and puts it in place.
    fn look_for_update(&mut self, asked: bool) {
        let Some(c) = self.updates.channel.clone().filter(|_| !self.updates.busy && self.updates.ready.is_none()) else { return };
        self.settle();
        (self.updates.busy, self.updates.next) = (true, Instant::now() + LOOK_AGAIN);
        std::thread::spawn(move || {
            let get = || {
                let Some(m) = update::check(&c)? else { return Ok(None) };
                let file = update::fetch(&c, &m, |_| {})?;
                update::install(&file, &m)?;
                Ok(Some((m.version, m.notes)))
            };
            send(Event::Updated(get(), asked));
        });
    }
    /// Nothing went wrong so far: this version stays.
    fn settle(&mut self) {
        if !std::mem::replace(&mut self.updates.settled, true) {
            update::settled();
            // Only now: the Play button's copy has no older one to go back to.
            settings::refresh_installed();
        }
    }
    fn offer_update(&mut self) {
        if let Some((version, notes)) = self.updates.ready.clone() {
            if self.visible && !self.mini && !self.fronted() && self.editing.is_none() {
                (self.hover, self.turning) = (None, false);
                self.ask = Some(Ask { about: Question::Update { version, notes }, shown: None });
            }
        }
    }
    fn step_updates(&mut self) {
        if self.updates.began.elapsed() > SETTLE {
            self.settle();
        }
        if self.settings.is(Opt::Updates) && Instant::now() > self.updates.next {
            self.look_for_update(false);
        }
        // Nobody is looking and nothing is running: the best moment to change over.
        if self.updates.ready.is_some() && !self.visible && self.idle() {
            unsafe { PostMessageW(self.hwnd, WM_AGAIN, 1, 0) };
        }
    }
    fn idle(&self) -> bool {
        #[cfg(feature = "dev")]
        if self.dev.doing.is_some() {
            return false;
        }
        self.instances.is_empty() && self.pending == 0 && self.rejoins.is_empty()
    }

    fn own_flags(&self) -> Option<String> {
        self.flags.on.then(|| self.flags.json())
    }

    fn flags_changed(&mut self, done: String) {
        match self.flags.save() {
            Ok(()) if done.is_empty() => {}
            Ok(()) => self.done(&done),
            Err(e) => self.problem(e),
        }
    }

    fn next_number(&self) -> u32 {
        (1..).find(|n| self.instances.iter().all(|i| i.number != *n)).unwrap()
    }

    fn launch(&mut self, args: Vec<String>) {
        let from_link = args[0] != "--app";
        // Starting another client now would make Roblox close the one the user is playing.
        if other_open() {
            self.problem(BOTH);
            return;
        }
        if !self.multi_ok && !from_link {
            self.problem("Roblox was opened outside LomaStrap. Close it once, then launch from here.");
            return;
        }
        self.notice = None;
        self.pending += 1;
        let _ = self.queue.send(Request { args, background: self.settings.is(Opt::Background), rejoin: 0, link: false, fps: self.settings.fps, flags: self.own_flags() });
        unsafe { SetTimer(self.hwnd, TICK, 1000, None) };
    }

    fn handle_events(&mut self) {
        let events = std::mem::take(&mut *EVENTS.lock().unwrap());
        for e in events {
            match e {
                Event::Progress(p) => self.progress = Some(p),
                Event::Failed(m, id) => {
                    self.pending = self.pending.saturating_sub(1);
                    self.progress = None;
                    if id > 0 {
                        self.give_up(id, &m);
                    }
                    self.problem(m);
                }
                Event::Launched { pid, handle, background, rejoin, setup } => {
                    self.pending = self.pending.saturating_sub(1);
                    self.progress = None;
                    if let Some(i) = self.instances.iter_mut().find(|i| i.pid == pid) {
                        i.background = background; // The scan found it first.
                        unsafe { CloseHandle(handle as HANDLE) };
                    } else {
                        let n = self.next_number();
                        self.console.note(pid, Level::Opened, format!("PID {pid} opened."));
                        self.instances.push(Instance::new(n, pid, handle as HANDLE, background, Some(on_shown)));
                    }
                    if let Some(i) = self.instances.iter_mut().find(|i| i.pid == pid) {
                        i.setup = setup;
                    }
                    if let Some(r) = self.rejoins.iter_mut().find(|r| r.id == rejoin) {
                        (r.pid, r.open, r.stage) = (pid, false, Stage::Loading(Instant::now()));
                        let (want, name) = (r.number, r.name.clone());
                        let free = self.instances.iter().all(|i| i.pid == pid || i.number != want || !i.alive());
                        if let Some(i) = self.instances.iter_mut().find(|i| i.pid == pid) {
                            i.name = name;
                            if free {
                                i.number = want;
                            }
                        }
                    }
                }
                Event::Link(l) => self.launch(vec![l]),
                Event::Name(id, name) => drop(self.names.insert(id, name)),
                Event::Warn(m) => self.problem(m),
                Event::Servers(place, found) => {
                    let ours: Vec<&str> = self.instances.iter().filter_map(|i| Some(self.console.state(i.pid)?.game.as_ref()?.job.as_str())).collect();
                    self.servers.take(place, found, &ours);
                }
                Event::Discord(Ok(()), true) => self.done("Sent. Check your Discord channel."),
                Event::Discord(Ok(()), false) => {}
                Event::Discord(Err(e), _) => self.problem(e),
                Event::Picture(dib) => self.copied = clipboard_put(self.hwnd, CF_PICTURE, &dib),
                Event::Shot(r, sent) => {
                    self.shooting = false;
                    match r {
                        Ok(()) if sent || self.copied => {
                            let (title, text) = match (sent, self.copied) {
                                (true, true) => ("Screenshot sent and copied", "It's in your Discord channel. Ctrl+V pastes it anywhere else."),
                                (true, false) => ("Screenshot sent", "It's in your Discord channel."),
                                _ => ("Screenshot copied", "Paste it into a chat with Ctrl+V."),
                            };
                            self.done(&format!("{title}."));
                            // The user is looking at Roblox, not at us.
                            self.alert(title, text, theme::OK, false);
                        }
                        Ok(()) => self.no_shot("No screenshot copied", "Another program is using the clipboard. Try again.".into()),
                        Err(e) if self.copied => self.no_shot("Not sent, only copied", e),
                        Err(e) => self.no_shot("No screenshot", e),
                    }
                }
                Event::ServerName(r) => {
                    self.naming = false;
                    match r {
                        Ok(n) if clipboard_set(self.hwnd, &n) => {
                            self.done("Server name copied.");
                            self.alert(&n, "Server name copied. Paste it with Ctrl+V.", theme::OK, false);
                        }
                        Ok(_) => self.no_shot("No name copied", "Another program is using the clipboard. Try again.".into()),
                        Err(e) => self.no_shot("No name copied", e),
                    }
                }
                Event::Updated(r, asked) => {
                    self.updates.busy = false;
                    match r {
                        Ok(Some(new)) => {
                            if self.settings.is(Opt::Notify) && self.settings.is(Opt::Toasts) && !self.visible && !self.idle() {
                                self.toast(&format!("Version {} is ready", new.0), "It starts the next time LomaStrap does.", theme::ACCENT);
                            }
                            self.updates.ready = Some(new);
                            self.offer_update();
                        }
                        Ok(None) => self.updates.said = "You have the newest version.".into(),
                        Err(e) => {
                            self.updates.said = e.clone();
                            if asked {
                                self.problem(e);
                            }
                        }
                    }
                }
                #[cfg(feature = "dev")]
                Event::Publishing(s) => self.dev.doing = self.dev.doing.is_some().then_some(s),
                #[cfg(feature = "dev")]
                Event::Counted(r) => self.dev.downloads = Some(r),
                #[cfg(feature = "dev")]
                Event::Published(r) => {
                    self.dev.doing = None;
                    self.dev.count(true);
                    match r {
                        Ok(_) => self.done("Published. Everyone's copy updates within a few hours."),
                        Err(e) => self.problem(e),
                    }
                }
                Event::Online(id, ok) => {
                    if let Some(r) = self.rejoins.iter_mut().find(|r| r.id == id) {
                        r.offline += !ok as u32;
                        r.stage = if ok { Stage::Ready } else { Stage::Wait(Instant::now() + rejoin::AGAIN) };
                    }
                }
                Event::Game(id, name, root) => drop(self.games.insert(id, (name, root))),
            }
        }
        self.name_clients();
        self.scan();
    }

    /// Matches windows to instances, picks up clients started elsewhere, drops ended ones.
    fn scan(&mut self) {
        self.multi_ok = self.locks.acquire();
        if !self.instances.iter().all(Instance::alive) {
            self.read_logs(); // The last lines say how it ended.
            let (on, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.instances).into_iter().partition(Instance::alive);
            self.instances = on;
            for i in gone {
                let crash = i.crashed();
                let ours = self.rejoins.iter().any(|r| r.pid == i.pid && r.manual);
                self.sessions.end(i.pid, if crash { "Crashed" } else if ours { "Restarted" } else { "Closed" }, crash);
                if self.peek.as_ref().is_some_and(|p| p.pid() == i.pid) {
                    self.peek = None;
                }
                self.console.note(i.pid, Level::Closed, format!("PID {} {}.", i.pid, if crash { "crashed" } else { "closed" }));
                let limit = i.setup.0;
                std::thread::spawn(move || fps::undo_saved(limit));
                // Closing a client yourself before its turn means you're done with it. If it crashed, it still wants to come back.
                self.rejoins.retain(|r| r.pid != i.pid || crash || !matches!(r.stage, Stage::Wait(_) | Stage::Asking | Stage::Ready));
                if crash && self.rejoins.iter().all(|r| r.pid != i.pid) {
                    self.trouble(&i, None);
                }
            }
        }
        if let Some(Ask { about: Question::Restart { pids, .. }, .. }) = &mut self.ask {
            pids.retain(|p| self.instances.iter().any(|i| i.pid == *p));
            if pids.is_empty() {
                self.ask = None;
            }
        }
        if self.selected.is_some_and(|p| self.instances.iter().all(|i| i.pid != p)) {
            self.selected = None;
        }
        for (hwnd, pid) in windows() {
            if !self.instances.iter().any(|i| i.pid == pid) {
                let Some(h) = open_client(pid) else { continue };
                let n = self.next_number();
                self.console.note(pid, Level::Opened, format!("PID {pid} opened."));
                let mut i = Instance::new(n, pid, h, false, Some(on_shown));
                i.setup = (self.settings.fps, self.own_flags()); // Not known; asked about only if that changes from here on.
                self.instances.push(i);
            }
            if let Some(i) = self.instances.iter_mut().find(|i| i.pid == pid) {
                i.attach(hwnd);
            }
        }
        self.apply();
    }

    fn apply(&mut self) {
        let (live, mute) = (self.live(), self.settings.is(Opt::Mute));
        for i in &mut self.instances {
            i.apply(live, mute);
        }
        self.previews();
    }

    fn previews(&mut self) {
        let mut r = unsafe { zeroed() };
        unsafe { GetClientRect(self.hwnd, &mut r) };
        let rows = ui::dash_of(self, r).rows;
        let live = self.live() && !self.fronted() && !self.turning && self.turn.is_none(); // Pictures lie on top of everything we draw.
        for (i, c) in self.instances.iter_mut().zip(rows) {
            i.preview(self.hwnd, c.filter(|_| live).map(|c| c.picture));
        }
    }

    fn tick(&mut self) {
        self.scan();
        self.instances.iter_mut().for_each(Instance::sample);
        let heavy: Vec<usize> = (0..self.instances.len()).filter(|i| self.instances[*i].grew_heavy()).collect();
        if self.settings.is(Opt::Memory) {
            for i in heavy.into_iter().map(|i| &self.instances[i]) {
                let game = self.game_of(i);
                let tip = "Restart it if this keeps growing.";
                self.notify(Opt::TellMemory, &format!("{} ({}) uses {} of memory", self.name_of(i), i.number, i.memory()), &if game.is_empty() { tip.into() } else { format!("{game}\n{tip}") });
            }
        }
        for i in &mut self.instances {
            if i.stop_armed.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
                i.stop_armed = None;
            }
            if i.restart_armed.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) {
                i.restart_armed = None;
            }
        }
        self.follow();
        self.step_rejoins();
        self.check_servers();
        self.step_updates();
        // Slow right down when nobody is looking; new windows still arrive instantly through the hook.
        unsafe { SetTimer(self.hwnd, TICK, if self.visible || !self.rejoins.is_empty() { 1000 } else { 5000 }, None) };
        self.pace();
    }

    fn console_showing(&self) -> bool {
        self.visible && !self.mini && self.page == Page::Dashboard && self.settings.is(Opt::ShowConsole)
    }

    /// Follow the logs closely only while the console is on screen and something runs.
    fn pace(&self) {
        unsafe {
            let reading = self.settings.is(Opt::Output) || self.settings.is(Opt::Errors);
            if reading && self.console_showing() && !self.instances.is_empty() {
                SetTimer(self.hwnd, FOLLOW, 250, None);
            } else {
                KillTimer(self.hwnd, FOLLOW);
            }
        }
    }

    fn read_logs(&mut self) -> bool {
        let clients: Vec<(u32, SystemTime)> = self.instances.iter().map(|i| (i.pid, i.created)).collect();
        let s = &self.settings;
        let o = console::Options { output: s.is(Opt::Output), errors: s.is(Opt::Errors), clear_on_teleport: s.is(Opt::ClearOnTeleport), scrollback: s.scrollback };
        self.console.poll(&clients, &o)
    }

    fn follow(&mut self) -> bool {
        let changed = self.read_logs();
        self.name_clients();
        for i in &self.instances {
            // Once the connection is gone, the code tells how it ended a moment later.
            if let Some(s) = self.console.state(i.pid).filter(|s| s.lost.is_none()) {
                let game = s.game.as_ref().map(|g| (g.job.as_str(), self.games.get(&g.universe).map_or("", |g| &g.0)));
                self.sessions.track(i.pid, &i.name, game);
            }
        }
        for (pid, code) in self.console.dropped() {
            self.sessions.end(pid, &capital(&rejoin::reason(code)), true);
            let Some(at) = self.instances.iter().position(|i| i.pid == pid) else { continue };
            self.console.note(pid, Level::Closed, format!("PID {pid} disconnected: {}.", rejoin::reason(code)));
            let i = self.instances.remove(at);
            self.trouble(&i, Some(code));
            self.instances.insert(at, i);
        }
        changed && self.visible
    }

    /// A client crashed (no code) or lost its server: tell the user, and get it back if that makes sense.
    fn trouble(&mut self, i: &Instance, code: Option<u32>) {
        let state = self.console.state(i.pid).cloned().unwrap_or_default();
        let who = format!("{} ({})", self.name_of(i), i.number);
        let what = code.map_or("crashed".into(), |c| format!("disconnected: {}", rejoin::reason(c)));
        let verdict = code.map_or(Verdict::SameServer, judge);
        self.history.retain(|h| h.0.elapsed() < rejoin::WINDOW);
        let recent = self.history.iter().filter(|h| h.1 == state.user).count();
        let place = self.game_of(i);
        let Some(game) = state.game else {
            return self.notify(Opt::TellDrops, &format!("{who} {what}"), "It wasn't in a game, so there's nothing to rejoin.");
        };
        let next = if !self.settings.is(Opt::Rejoin) {
            "Auto-rejoin is off."
        } else if verdict == Verdict::No {
            "Not rejoining after this one."
        } else if state.user != 0 && state.user != self.signed_in.id {
            "Can't rejoin: Roblox is signed in to a different account now."
        } else if recent >= rejoin::MOST {
            "It keeps dropping, so auto-rejoin stopped trying."
        } else {
            self.rejoin_ids += 1;
            self.history.push((Instant::now(), state.user));
            self.rejoins.push(Rejoin {
                id: self.rejoin_ids, name: i.name.clone(), user: state.user, number: i.number, background: i.background, place: game.place,
                job: if verdict == Verdict::SameServer { game.job } else { String::new() }, universe: game.universe, pid: i.pid, open: code.is_some(),
                retried: false, manual: false, offline: 0, stage: Stage::Wait(Instant::now() + rejoin::PAUSE),
            });
            unsafe { SetTimer(self.hwnd, TICK, 1000, None) };
            "Rejoining\u{2026}"
        };
        self.notify(Opt::TellDrops, &format!("{who} {what}"), &if place.is_empty() { next.to_string() } else { format!("{place}\n{next}") });
    }

    /// Closes a client and brings it back where it was, whatever the auto-rejoin setting.
    fn restart(&mut self, pid: u32) {
        let Some(i) = self.instances.iter().find(|i| i.pid == pid) else { return };
        let state = self.console.state(pid).cloned().unwrap_or_default();
        if state.user != 0 && state.user != self.signed_in.id {
            return self.problem("Can't restart this one: Roblox is signed in to a different account now.");
        }
        self.rejoins.retain(|r| r.pid != pid);
        let game = state.game.unwrap_or_default();
        self.rejoin_ids += 1;
        self.rejoins.push(Rejoin {
            id: self.rejoin_ids, name: i.name.clone(), user: state.user, number: i.number, background: i.background, place: game.place, job: game.job,
            universe: game.universe, pid, open: true, retried: false, manual: true, offline: 0, stage: Stage::Wait(Instant::now()),
        });
        self.step_rejoins();
        unsafe { SetTimer(self.hwnd, TICK, 1000, None) };
    }

    fn step_rejoins(&mut self) {
        if !self.settings.is(Opt::Rejoin) {
            self.rejoins.retain(|r| r.manual);
        }
        let mut all = std::mem::take(&mut self.rejoins);
        let mut failed = Vec::new();
        // One at a time: Roblox gives a link to the newest client, so there must be no doubt which that is.
        let mut busy = all.iter().any(|r| matches!(r.stage, Stage::Closing(_) | Stage::Starting | Stage::Loading(_) | Stage::Joining(_)));
        all.retain_mut(|r| {
            let there = self.instances.iter().position(|i| i.pid == r.pid);
            match r.stage {
                Stage::Wait(due) if Instant::now() < due => {}
                Stage::Wait(_) if r.offline >= rejoin::ASKS => failed.push((r.id, "Roblox couldn't be reached.")),
                Stage::Wait(_) => {
                    r.stage = Stage::Asking;
                    let id = r.id;
                    std::thread::spawn(move || send(Event::Online(id, rejoin::online())));
                }
                Stage::Ready if !self.multi_ok => failed.push((r.id, "Roblox was opened outside LomaStrap.")),
                Stage::Ready if !busy && self.pending == 0 => {
                    busy = true;
                    if let Some(at) = there.filter(|_| r.open) {
                        self.instances[at].stop();
                    }
                    r.stage = Stage::Closing(Instant::now());
                }
                Stage::Closing(t) if r.open && there.is_some() => {
                    if t.elapsed() > Duration::from_secs(20) {
                        failed.push((r.id, "The old client wouldn't close."));
                    }
                }
                Stage::Closing(_) => {
                    r.stage = Stage::Starting;
                    self.pending += 1;
                    let _ = self.queue.send(Request { args: vec!["--app".into()], background: r.background, rejoin: r.id, link: false, fps: self.settings.fps, flags: self.own_flags() });
                }
                Stage::Starting | Stage::Asking | Stage::Ready => {}
                Stage::Loading(t) | Stage::Joining(t) => {
                    let Some(at) = there else {
                        failed.push((r.id, "Roblox closed while loading."));
                        return true;
                    };
                    let state = self.console.state(r.pid);
                    if r.place == 0 && state.is_some() && !self.instances[at].hwnd.is_null() {
                        return false; // It was on the home screen, and there it is again.
                    }
                    if state.is_some_and(|s| s.game.is_some()) {
                        self.console.note(r.pid, Level::Opened, format!("PID {} rejoined.", r.pid));
                        if !r.manual {
                            let i = &self.instances[at];
                            let title = format!("{} ({}) is back in", self.name_of(i), i.number);
                            let game = self.games.get(&r.universe).map_or(String::new(), |g| if self.settings.is(Opt::Streamer) { String::new() } else { g.0.clone() });
                            self.tell_discord(Opt::TellBack, &title, &game, discord::GREEN);
                            if self.settings.is(Opt::Notify) && self.settings.is(Opt::Toasts) {
                                self.toast(&title, &game, theme::OK);
                            }
                        }
                        return false;
                    }
                    let loading = matches!(r.stage, Stage::Loading(_));
                    if loading && t.elapsed() > rejoin::SETTLE * 5 {
                        failed.push((r.id, "Roblox didn't finish loading."));
                    } else if loading && (state.is_none() || self.instances[at].hwnd.is_null() || t.elapsed() < rejoin::SETTLE) || !loading && t.elapsed() < rejoin::JOIN {
                        // Still busy.
                    } else if !loading && r.retried {
                        failed.push((r.id, "The game didn't let it back in."));
                    } else if self.pending > 0 {
                        // The user is opening another client; see how that ends first.
                    } else if self.instances.iter().any(|i| i.pid != r.pid && i.created > self.instances[at].created) {
                        // Roblox gives links to the newest client, and that's now another one.
                        failed.push((r.id, "Another client was opened in the meantime."));
                    } else {
                        if !loading {
                            // That server may be full or gone: go through the game's front door instead.
                            r.retried = true;
                            r.job.clear();
                            r.place = self.games.get(&r.universe).map(|g| g.1).filter(|p| *p > 0).unwrap_or(r.place);
                        }
                        r.stage = Stage::Joining(Instant::now());
                        let _ = self.queue.send(Request { args: vec![r.link()], background: true, rejoin: r.id, link: true, fps: 0, flags: None });
                    }
                }
            }
            true
        });
        all.append(&mut self.rejoins);
        self.rejoins = all;
        for (id, why) in failed {
            self.give_up(id, why);
        }
    }

    fn give_up(&mut self, id: u32, why: &str) {
        if let Some(at) = self.rejoins.iter().position(|r| r.id == id) {
            let r = self.rejoins.remove(at);
            let name = if r.name.is_empty() || self.settings.is(Opt::Streamer) { "Roblox" } else { &r.name };
            self.notify(Opt::TellDrops, &format!("{name} ({}) couldn't {}", r.number, if r.manual { "restart" } else { "rejoin" }), why);
        }
    }

    fn tell_discord(&self, kind: Opt, title: &str, text: &str, color: u32) {
        if self.webhook.set() && self.settings.is(kind) {
            self.webhook.send(title, text, color, |r| send(Event::Discord(r, false)));
        }
    }

    /// Takes the screenshot keys, or gives them back when there's nothing to do for them.
    fn listen(&mut self) {
        let shot = if self.webhook.set() || self.settings.is(Opt::ShotCopy) { self.settings.shot_key } else { 0 };
        // Both given back first, so they can swap.
        shot::listen(self.hwnd, shot::SHOT, 0);
        shot::listen(self.hwnd, shot::NAME, 0);
        for (id, key) in [(shot::SHOT, shot), (shot::NAME, self.settings.name_key)] {
            if !shot::listen(self.hwnd, id, key) {
                self.problem(format!("Another program already uses {}. Pick a different key.", shot::KEYS[key].0));
            }
        }
    }

    /// The key `by` further on, leaving out the one that's used for `other`.
    fn next_key(key: usize, by: i32, other: usize) -> usize {
        let next = |k: usize| (k as i32 + by).rem_euclid(shot::KEYS.len() as i32) as usize;
        let k = next(key);
        if k > 0 && k == other { next(k) } else { k }
    }
    fn picked_key(&mut self) {
        self.settings.save();
        self.notice = None;
        self.listen();
    }

    fn no_shot(&mut self, title: &str, why: String) {
        self.alert(title, &why, theme::DANGER, true);
        self.problem(why);
    }

    /// The client the user is in, or the only one on the desktop.
    fn in_front(&self) -> Result<&Instance, String> {
        let front = unsafe { GetForegroundWindow() };
        let mut open = self.instances.iter().filter(|i| !i.background && !i.hwnd.is_null());
        let one = self.instances.iter().find(|i| !i.hwnd.is_null() && i.hwnd == front).or_else(|| open.next().filter(|_| open.next().is_none()));
        one.ok_or(if self.instances.is_empty() { "Roblox isn't open." } else { "Click into the Roblox client you want first, then press the key." }.into())
    }

    /// Sends a picture of the client in front to Discord, copies it, or both.
    fn shoot(&mut self) {
        let copy = self.settings.is(Opt::ShotCopy);
        if !self.webhook.set() && !copy || self.shooting || self.shot_at.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        let i = match self.in_front() {
            Ok(i) => i,
            Err(e) => return self.no_shot("No screenshot", e),
        };
        let game = self.game_of(i);
        let title = format!("{} ({})", self.name_of(i), i.number);
        let mut text = if game.is_empty() { "Not in a game".to_string() } else { game };
        if let Some(s) = self.server_of(i).first() {
            text += &format!("\n{s}");
        }
        let wanted = self.settings.is(Opt::ShotLink) && !self.settings.is(Opt::Streamer);
        let link = self.console.state(i.pid).filter(|s| wanted && s.lost.is_none()).and_then(|s| s.game.as_ref()).and_then(|g| shot::link(g.place, &g.job));
        let hwnd = i.hwnd as isize;
        let details = self.settings.is(Opt::ShotInfo);
        let take = move || {
            shot::take(hwnd as HWND, details, |px, w, h| {
                if copy {
                    send(Event::Picture(shot::dib(px, w, h)));
                }
            })
        };
        if self.webhook.set() {
            self.webhook.send_picture(&title, &text, link, take, |r| send(Event::Shot(r, true)));
        } else {
            std::thread::spawn(move || send(Event::Shot(take().map(drop), false)));
        }
        (self.shooting, self.shot_at, self.copied) = (true, Some(Instant::now()), false);
    }

    /// Copies the name of the server the client in front is on.
    fn copy_name(&mut self) {
        if self.naming {
            return;
        }
        match self.in_front().map(|i| i.hwnd as isize) {
            Ok(hwnd) => {
                self.naming = true;
                std::thread::spawn(move || send(Event::ServerName(shot::name(hwnd as HWND))));
            }
            Err(e) => self.no_shot("No name copied", e),
        }
    }

    /// Works the playtime chart out again when something in it changed.
    pub fn refresh_stats(&mut self) {
        let now = history::now();
        // Running sessions grow by the minute.
        let key = (self.span, self.sessions.list.len(), self.sessions.open.len(), now / 60);
        if self.page == Page::History && self.stats_for != Some(key) {
            self.stats = self.sessions.stats(self.span, now);
            self.stats_for = Some(key);
        }
    }

    /// Players in a client's server and how long it's been there, longest wording first.
    pub fn server_of(&self, i: &Instance) -> Vec<String> {
        let Some(e) = self.sessions.open.iter().find(|e| e.pid == i.pid) else { return vec![] };
        let time = history::length(history::now().saturating_sub(e.start));
        match self.servers.get(&e.job) {
            Some((n, most)) => vec![format!("{n}/{most} players, {time} in this server"), format!("{n}/{most} players, {time}"), format!("{n}/{most}, {time}"), format!("{n}/{most}")],
            None => vec![format!("{time} in this server"), time],
        }
    }

    /// Asks how full the servers are, if someone's looking and it's time.
    fn check_servers(&mut self) {
        if !self.visible || self.mini || self.page != Page::Dashboard {
            return;
        }
        let places = self.instances.iter().filter_map(|i| self.console.state(i.pid).filter(|s| s.lost.is_none())?.game.as_ref()).map(|g| g.place);
        if let Some((place, emptiest)) = self.servers.due(places) {
            std::thread::spawn(move || send(Event::Servers(place, server::look_up(place, emptiest))));
        }
    }

    /// Something went wrong with a client: tells the user and Discord.
    fn notify(&self, kind: Opt, title: &str, text: &str) {
        self.tell_discord(kind, title, text, if kind == Opt::TellMemory { discord::YELLOW } else { discord::RED });
        #[cfg(feature = "mock")]
        util::note("notes.txt", &format!("{title} | {}", text.replace('\n', " / ")));
        self.alert(title, text, if kind == Opt::TellMemory { theme::WARN } else { theme::DANGER }, true);
    }

    /// Pops up with a sound, as a toast or through Windows. Good news (`bad` is false) isn't worth a Windows notification.
    fn alert(&self, title: &str, text: &str, color: usize, bad: bool) {
        if !self.settings.is(Opt::Notify) {
            return;
        }
        if self.settings.is(Opt::Toasts) {
            self.toast(title, text, color);
        } else if bad {
            self.balloon(title, text);
        }
        if !cfg!(feature = "mock") {
            audio::chime(false);
        }
    }

    fn toast(&self, title: &str, text: &str, color: usize) {
        #[cfg(feature = "mock")]
        util::note("toasts.txt", &format!("{title} | {}", text.replace('\n', " / ")));
        let look = ui::toast(self, title, text, self.theme.c[color]);
        let (back, line) = (self.theme.c[theme::CARD] | 0xff00_0000, self.theme.c[theme::BORDER]);
        // Windows' border is always solid, so a see-through color is blended here.
        let line = ui::gdi(motion::mix(back, line, (line >> 24) as f32 / 255.0) & 0xff_ffff);
        unsafe {
            self.toasts.borrow_mut().add(look, line, self.settings.is(Opt::StreamProof));
            self.move_toasts();
        }
    }
    /// Gets toasts moving, unless they are.
    fn move_toasts(&self) {
        if !std::mem::replace(&mut self.toasts.borrow_mut().moving, true) {
            unsafe { PostMessageW(self.hwnd, WM_TOAST, 0, 0) };
        }
    }

    /// A Windows notification from the tray icon.
    fn balloon(&self, title: &str, text: &str) {
        unsafe {
            let mut d: NOTIFYICONDATAW = zeroed();
            d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            (d.hWnd, d.uID, d.uFlags) = (self.hwnd, 1, NIF_INFO);
            d.dwInfoFlags = NIIF_WARNING | NIIF_NOSOUND; // Ours instead of Windows' own.
            let put = |to: &mut [u16], s: &str| {
                let n = to.len() - 1;
                to.iter_mut().take(n).zip(s.encode_utf16()).for_each(|(a, b)| *a = b);
            };
            put(&mut d.szInfoTitle, title);
            put(&mut d.szInfo, text);
            Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    /// What a client is playing; empty on the home screen.
    pub fn game_of(&self, i: &Instance) -> String {
        let Some(g) = self.console.state(i.pid).and_then(|s| s.game.as_ref()) else { return String::new() };
        let name = self.games.get(&g.universe).map_or("", |g| &g.0);
        if name.is_empty() || self.settings.is(Opt::Streamer) { "In a game".into() } else { name.into() }
    }

    /// Works out whose client each one is. Its own log is certain once it has joined a game; before
    /// that, the best there is is the account Roblox last had signed in.
    fn name_clients(&mut self) {
        if self.instances.is_empty() {
            return;
        }
        self.signed_in.refresh();
        let alone = self.instances.len() == 1;
        for i in &mut self.instances {
            let state = self.console.state(i.pid);
            if let Some(id) = state.and_then(|s| s.game.as_ref()).map(|g| g.universe).filter(|u| *u > 0) {
                self.games.entry(id).or_insert_with(|| {
                    std::thread::spawn(move || {
                        if let Some((n, root)) = account::look_up_game(id) {
                            send(Event::Game(id, n, root));
                        }
                    });
                    Default::default()
                });
            }
            match state.map(|s| s.user).filter(|u| *u > 0) {
                Some(id) if id == self.signed_in.id && !self.signed_in.name.is_empty() => i.name.clone_from(&self.signed_in.name),
                Some(id) => {
                    let name = self.names.entry(id).or_insert_with(|| {
                        std::thread::spawn(move || {
                            if let Some(n) = account::look_up(id) {
                                send(Event::Name(id, n));
                            }
                        });
                        String::new()
                    });
                    i.name.clone_from(name);
                }
                // Signing in elsewhere changes the shared file, so with several clients the first answer stands.
                None if alone || i.name.is_empty() => i.name.clone_from(&self.signed_in.name),
                None => {}
            }
        }
    }

    pub fn name_of<'a>(&self, i: &'a Instance) -> &'a str {
        if i.name.is_empty() || self.settings.is(Opt::Streamer) { "Roblox" } else { &i.name }
    }

    fn problem(&mut self, m: impl Into<String>) {
        let m = m.into();
        self.problems.add(&m);
        self.notice = Some((m, true));
    }

    /// For someone who can fix it: what we are, what's switched on and what went wrong, but not whose it is.
    fn report(&self) -> String {
        let hidden = self.instances.iter().filter(|i| i.background).count();
        let facts = [
            format!("Kind: {}", if cfg!(feature = "dev") { "dev" } else { "normal" }),
            format!("Look: {}, scale {}%", self.skin().name, (self.scale * 100.0) as i32),
            format!("Options on: {}", self.settings.names_on().join(", ")),
            format!("FPS limit: {}, FastFlags: {}", self.settings.fps, if self.flags.on { "on" } else { "off" }),
            format!("Starts with Windows: {}, Play button: {}", self.at_start, self.play_button),
            format!("Clients: {} open, {hidden} in the background", self.instances.len()),
            format!("Updates: {}", self.updates.status()),
        ];
        let mut secrets: Vec<String> = self.instances.iter().map(|i| i.name.clone()).chain(self.names.values().cloned()).chain(self.labels.words()).collect();
        secrets.extend(self.configs.list.iter().map(|c| c.0.clone()));
        report::write(&facts, &self.problems, report::last_crash().as_deref(), &self.user, &secrets)
    }
    /// Where problems go; nothing for a copy that was never published.
    pub fn issues(&self) -> Option<String> {
        #[cfg(feature = "dev")]
        let repo = Some(&self.dev.publisher.repo).filter(|r| !r.is_empty());
        #[cfg(not(feature = "dev"))]
        let repo = self.updates.channel.as_ref().map(|c| &c.repo);
        repo.map(|r| format!("https://github.com/{r}/issues/new"))
    }

    /// Applies the stream-proof option to the window and its popup. The big preview copies it from the window.
    fn stream_proof(&self) -> bool {
        let on = self.settings.is(Opt::StreamProof);
        util::hide_new_windows(on); // File pickers and message boxes too.
        [self.hwnd, self.popup].into_iter().all(|w| util::hide_from_capture(w, on))
    }

    /// Puts the option back if Windows didn't go along.
    fn check_stream_proof(&mut self) {
        if !self.stream_proof() {
            self.settings.flip(Opt::StreamProof);
            self.stream_proof();
            self.problem("Windows wouldn't change whether LomaStrap shows up in recordings.");
        }
    }
    /// Everything that keeps LomaStrap and names out of recordings is on.
    pub fn recording(&self) -> bool {
        self.settings.is(Opt::Streamer) && self.settings.is(Opt::StreamProof)
    }

    fn done(&mut self, m: &str) {
        self.notice = Some((m.into(), false));
    }

    /// Applies the chosen theme everywhere: fonts, title bar, text fields.
    fn restyle(&mut self) {
        let (t, bad) = self.themes.resolve();
        self.theme = t;
        let skin = self.skin();
        // The user's own, from custom CSS, beats the look's.
        if self.theme.radius == theme::UNSET {
            self.theme.radius = skin.radius;
        }
        if self.theme.font.is_empty() {
            self.theme.font = if skin.mono { self.theme.mono.clone() } else { "Segoe UI".into() };
        }
        if !bad.is_empty() {
            self.problem(format!("Custom CSS: couldn't use {}", bad.join(", ")));
        }
        unsafe {
            for f in std::mem::replace(&mut self.fonts, ui::fonts(&self.theme, self.scale)) {
                DeleteObject(f as _);
            }
            DeleteObject(self.edit_brush as _);
            let n = (self.skin().logo() * self.scale) as i32;
            let logo = if is_dark(self.theme.c[theme::SIDEBAR]) { 2 } else { 3 };
            DestroyIcon(std::mem::replace(&mut self.logo, LoadImageW(GetModuleHandleW(null()), logo as _, IMAGE_ICON, n, n, 0)));
            self.edit_brush = CreateSolidBrush(ui::gdi(self.theme.c[theme::INPUT]));
            let c = self.theme.c[theme::CHROME];
            let dark = is_dark(c);
            let set = |w: HWND, a: i32, v: u32| DwmSetWindowAttribute(w, a as u32, &v as *const _ as _, 4);
            set(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
            set(self.hwnd, DWMWA_CAPTION_COLOR, ui::gdi(c));
            set(self.hwnd, DWMWA_TEXT_COLOR, ui::gdi(self.theme.c[theme::TEXT]));
            set(self.popup, DWMWA_BORDER_COLOR, ui::gdi(self.theme.c[theme::FAINT]));
            set(self.popup, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL as u32);
        }
    }

    /// The custom theme changed: use it, remember it.
    fn customised(&mut self) {
        self.themes.active = theme::Active::Custom;
        self.notice = None;
        self.keep_themes();
    }
    fn keep_themes(&mut self) {
        self.restyle();
        if let Err(e) = self.themes.save() {
            self.problem(e);
        }
    }

    fn hide_popup(&mut self) {
        self.menu = None;
        self.kill_armed = false;
        self.popup_hover = None;
        self.unroll = None;
        self.peek = None;
        unsafe {
            KillTimer(self.hwnd, TIP);
            ShowWindow(self.popup, SW_HIDE);
        }
    }

    /// Shows the pop-up under `anchor` (or above it when there's no room).
    fn show_popup(&mut self, anchor: RECT, w: i32, h: i32) {
        unsafe {
            let mut p = POINT { x: anchor.left, y: anchor.bottom + (4.0 * self.scale) as i32 };
            ClientToScreen(self.hwnd, &mut p);
            let mut m: MONITORINFO = zeroed();
            m.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut m);
            let up = p.y + h > m.rcWork.bottom;
            if up {
                p.y -= h + (anchor.bottom - anchor.top) + (8.0 * self.scale) as i32;
            }
            p.x = p.x.min(m.rcWork.right - w);
            let roll = self.menu.is_some() && !up && IsWindowVisible(self.popup) == 0;
            self.unroll = roll.then(|| (RECT { left: p.x, top: p.y, right: p.x + w, bottom: p.y + h }, Instant::now()));
            SetWindowPos(self.popup, HWND_TOP, p.x, p.y, w, if roll { h / 3 } else { h }, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            InvalidateRect(self.popup, null(), 0);
        }
    }

    fn open_menu(&mut self, m: Menu) {
        if self.closed.take() == Some(m) || self.menu == Some(m) {
            self.hide_popup();
            return;
        }
        let Some(anchor) = self.hits.iter().find(|h| h.1 == Action::Menu(m)).map(|h| h.0) else { return };
        self.menu = Some(m);
        self.kill_armed = false;
        self.popup_hover = None;
        let h = ui::menu_height(self, m);
        self.show_popup(anchor, (anchor.right - anchor.left).max((190.0 * self.scale) as i32), h);
    }

    fn go(&mut self, page: Page) {
        self.turning = self.page != page && self.visible && !self.mini;
        self.turn = None;
        let left = self.page == Page::Flags && page != Page::Flags;
        self.page = page;
        if left {
            self.offer_restart();
        }
        (self.settings_scroll, self.scroll_goal, self.scrolled) = (0, 0, None);
        self.console.scroll = 0;
        if page == Page::Settings {
            self.at_start = settings::starts_with_windows(); // Task Manager can change it too.
        }
        #[cfg(feature = "dev")]
        if page == Page::Publish {
            self.dev.count(false);
        }
        self.pace();
    }

    /// Scrolls there at once.
    pub fn jump(&mut self, to: i32) {
        (self.settings_scroll, self.scroll_goal, self.scrolled) = (to, to, None);
    }

    pub fn glow(&self) -> Option<&str> {
        self.went.as_ref().filter(|w| w.1.elapsed() < Duration::from_secs(3)).map(|w| w.0.as_str())
    }

    /// Shows what fits the text in the search box.
    fn search(&mut self, text: &str) {
        self.found = search::find(text, &self.index);
        let anchor = self.hits.iter().find(|h| h.1 == Action::Edit(Field::Search)).map(|h| h.0);
        let Some(anchor) = anchor.filter(|_| !text.trim().is_empty()) else { return self.hide_popup() };
        self.menu = Some(Menu::Search);
        self.mouse = cursor();
        self.popup_hover = (!self.found.is_empty()).then_some(Action::Found(0));
        let w = (380.0 * self.scale) as i32;
        self.show_popup(RECT { left: anchor.right - w, ..anchor }, w, ui::menu_height(self, Menu::Search));
    }
    /// Arrow keys in the search box.
    fn next_found(&mut self, by: i32) {
        if !self.found.is_empty() {
            let now = if let Some(Action::Found(i)) = self.popup_hover { i as i32 } else if by > 0 { -1 } else { 0 };
            self.popup_hover = Some(Action::Found((now + by).rem_euclid(self.found.len() as i32) as usize));
            unsafe { InvalidateRect(self.popup, null(), 0) };
        }
    }
    fn open_found(&mut self, i: usize) {
        let Some(e) = self.found.get(i).cloned() else { return };
        match e.to {
            search::To::Page(p) => self.go(p),
            search::To::Setting(p, title) => {
                if self.page != p {
                    self.go(p);
                }
                self.went = Some((title.clone(), Instant::now()));
                self.seek = Some(title);
            }
            search::To::Client(pid) => self.act(Action::Open(pid)),
            search::To::Option(a) => {
                self.go(Page::Dashboard);
                self.option = Some(a);
                unsafe { PostMessageW(self.hwnd, WM_OPTION, 0, 0) };
            }
        }
    }

    /// Glides the settings page towards where the wheel asked. True until it's there.
    pub fn step_scroll(&mut self) -> bool {
        let left = (self.scroll_goal - self.settings_scroll) as f32;
        if left == 0.0 {
            self.scrolled = None;
            return false;
        }
        let dt = self.scrolled.replace(Instant::now()).map_or(0.004, |t| t.elapsed().as_secs_f32());
        let step = left * (1.0 - (-dt / 0.035).exp());
        self.settings_scroll += if step.abs() < 1.0 { left.signum() as i32 } else { step as i32 };
        true
    }

    fn field_text(&self, f: Field) -> String {
        match f {
            Field::Search => String::new(),
            Field::Color(i) => self.themes.custom.over[i].clone(),
            Field::Css => self.themes.custom.css.replace("\r\n", "\n").replace('\n', "\r\n"),
            Field::Webhook => self.webhook.url().into(),
            Field::Config => self.config_name.clone(),
            #[cfg(feature = "dev")]
            Field::Repo => self.dev.publisher.repo.clone(),
            // Never shown again once it's in.
            #[cfg(feature = "dev")]
            Field::Token => String::new(),
            #[cfg(feature = "dev")]
            Field::Notes => self.dev.notes.replace('\n', "\r\n"),
            Field::Json => self.flags.text().replace("\r\n", "\n").replace('\n', "\r\n"),
            Field::Name => self.theme_name.clone(),
            Field::Label(pid) => self.label_of(pid).map_or(String::new(), |l| l.0.clone()),
            Field::Accent => self.themes.accent.clone(),
            Field::Pick(i) => {
                let c = self.picker.as_ref().map_or(0, |p| p.rgb());
                if i == 0 { format!("#{c:06x}") } else { (c >> (24 - i * 8) & 255).to_string() }
            }
        }
    }

    /// Puts a real text box over a drawn field.
    fn begin_edit(&mut self, f: Field) {
        let Some(r) = self.hits.iter().find(|h| h.1 == Action::Edit(f)).map(|h| h.0) else { return };
        let s = |v: f32| (v * self.scale) as i32;
        let r = if f == Field::Search { RECT { left: r.left + s(20.0), ..r } } else { r };
        if f == Field::Search {
            self.index = ui::searchable(self);
            self.found.clear();
        }
        let css = f.long();
        let (dx, h) = (s(9.0), if css { r.bottom - r.top - s(14.0) } else { s(17.0) });
        if h < s(12.0) {
            return;
        }
        let y = if css { r.top + s(7.0) } else { (r.top + r.bottom - h) / 2 };
        #[cfg(feature = "dev")]
        let secret = f == Field::Token;
        #[cfg(not(feature = "dev"))]
        let secret = false;
        let style = WS_CHILD | WS_VISIBLE | if secret { ES_PASSWORD as u32 } else { 0 } | if css { (ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL) as u32 } else { ES_AUTOHSCROLL as u32 };
        unsafe {
            self.edit = CreateWindowExW(
                0, wide("EDIT").as_ptr(), wide(&self.field_text(f)).as_ptr(), style, r.left + dx, y, r.right - r.left - dx * 2, h,
                self.hwnd, null_mut(), GetModuleHandleW(null()), null(),
            );
            SendMessageW(self.edit, WM_SETFONT, self.fonts[if f.prose() { ui::UI } else { ui::MONO }] as usize, 1);
            SendMessageW(self.edit, EM_SETLIMITTEXT, match f {
                _ if css => 20_000,
                Field::Webhook => 300,
                #[cfg(feature = "dev")]
                Field::Repo | Field::Token => 300,
                _ => 40,
            }, 0);
            SendMessageW(self.edit, EM_SETSEL, 0, -1);
            self.editing = Some(f);
            SetFocus(self.edit);
        }
    }

    fn commit(&mut self, f: Field, text: String) {
        let text = text.replace("\r\n", "\n");
        match f {
            Field::Pick(i) => {
                let Some(p) = &mut self.picker else { return };
                let (t, at) = (text.trim(), 24 - i.max(1) * 8);
                let new = if i > 0 {
                    t.parse::<u32>().ok().map(|v| p.rgb() & !(255 << at) | v.min(255) << at)
                } else {
                    theme::parse_color(t).or_else(|| theme::parse_color(&format!("#{t}"))).map(|c| c & 0xff_ffff)
                };
                // Anything else just goes back to the color as it was.
                if let Some(c) = new.filter(|c| *c != p.rgb()) {
                    p.set(c);
                }
            }
            Field::Label(pid) => {
                if let Some(name) = self.instances.iter().find(|i| i.pid == pid).map(|i| i.name.clone()).filter(|n| !n.is_empty()) {
                    if let Err(e) = self.labels.set(&name, &text, None) {
                        self.problem(e);
                    }
                }
            }
            Field::Name => self.theme_name = theme::clean_name(&text),
            Field::Config => self.config_name = theme::clean_name(&text),
            #[cfg(feature = "dev")]
            Field::Notes => self.dev.notes = text.chars().take(2000).collect::<String>().trim().into(),
            #[cfg(feature = "dev")]
            Field::Repo if text.trim() != self.dev.publisher.repo => {
                let r = self.dev.publisher.set_repo(&text);
                self.notice = r.err().map(|e| (e, true));
            }
            // Clicking in and out again keeps the one that's there.
            #[cfg(feature = "dev")]
            Field::Token if !text.trim().is_empty() => match self.dev.publisher.set_token(&text) {
                Ok(()) => self.done("Token saved, encrypted for your Windows account."),
                Err(e) => self.problem(e),
            },
            Field::Accent if text.trim() != self.themes.accent => {
                if text.trim().is_empty() || theme::parse_color(&text).is_some() {
                    self.set_accent(text.trim().into());
                } else {
                    self.problem(not_a_color(&text));
                }
            }
            Field::Webhook if text.trim() != self.webhook.url() => match self.webhook.change(&text) {
                Ok(()) => {
                    self.notice = None;
                    self.listen();
                }
                Err(e) => self.problem(e),
            },
            Field::Json if text != self.flags.text() => {
                if let Some(skipped) = self.flags.typed(&text) {
                    self.flags_changed(if skipped > 0 { format!("Saved. {skipped} entries weren't FastFlags and were left out.") } else { String::new() });
                }
            }
            Field::Css if text != self.themes.custom.css => {
                self.themes.custom.css = text;
                self.themes.own_accent();
                self.customised();
            }
            Field::Color(i) if text.trim() != self.themes.custom.over[i] => {
                if text.trim().is_empty() || theme::parse_color(&text).is_some() {
                    self.set_color(i, text.trim().into());
                } else {
                    self.problem(not_a_color(&text));
                }
            }
            _ => {}
        }
    }

    pub fn label_of(&self, pid: u32) -> Option<&(String, u32)> {
        self.labels.get(&self.instances.iter().find(|i| i.pid == pid)?.name)
    }

    fn set_color(&mut self, i: usize, c: String) {
        self.themes.custom.over[i] = c;
        if i == theme::ACCENT {
            self.themes.own_accent();
        }
        self.customised();
    }
    /// Follows the mouse over the color square or the hue bar.
    fn drag_color(&mut self, lp: LPARAM) -> bool {
        let Some(p) = &mut self.picker else { return false };
        let Some(area) = p.drag else { return false };
        let Some(r) = self.hits.iter().find(|h| h.1 == Action::Drag(area)).map(|h| h.0) else { return false };
        let part = |v: i32, a: i32, b: i32| (v - a) as f32 / (b - a - 1).max(1) as f32;
        p.point(area, part(lp as i16 as i32, r.left, r.right), part((lp >> 16) as i16 as i32, r.top, r.bottom));
        true
    }
    fn set_accent(&mut self, c: String) {
        self.themes.accent = c;
        self.notice = None;
        self.keep_themes();
    }

    fn act(&mut self, a: Action) {
        if !matches!(a, Action::Menu(_) | Action::KillSelected) {
            self.hide_popup();
        }
        match a {
            Action::Launch => self.launch(vec!["--app".into()]),
            Action::Toggle(pid) => {
                if let Some(i) = self.instances.iter_mut().find(|i| i.pid == pid) {
                    i.background = !i.background;
                }
            }
            Action::Open(pid) => {
                if let Some(i) = self.instances.iter_mut().find(|i| i.pid == pid) {
                    if i.background { i.background = false } else { i.focus() }
                }
            }
            Action::Stop(pid) => {
                if let Some(i) = self.instances.iter_mut().find(|i| i.pid == pid) {
                    if i.stop_armed.take().is_some() { i.stop() } else { i.stop_armed = Some(Instant::now()) }
                }
            }
            Action::Restart(pid) => {
                if let Some(i) = self.instances.iter_mut().find(|i| i.pid == pid) {
                    if i.restart_armed.take().is_some() { self.restart(pid) } else { i.restart_armed = Some(Instant::now()) }
                }
            }
            Action::Mini(on) => unsafe {
                PostMessageW(self.hwnd, WM_MINI, on as usize, 0);
            },
            Action::Hide => unsafe {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            },
            Action::Dismiss => self.notice = None,
            Action::Go(p) => self.go(p),
            Action::Menu(m) => self.open_menu(m),
            Action::Select(p) => {
                self.selected = p;
                self.console.scroll = 0;
            }
            Action::KillSelected if !self.kill_armed => {
                self.kill_armed = true;
                unsafe { InvalidateRect(self.popup, null(), 0) };
            }
            Action::KillSelected => {
                let s = self.selected;
                self.instances.iter_mut().filter(|i| s.is_none_or(|p| p == i.pid)).for_each(Instance::stop);
                self.hide_popup();
            }
            Action::Theme(i) => {
                if let Some((_, t)) = self.themes.choices().into_iter().nth(i) {
                    self.theme_name = if let theme::Active::Saved(n) = &t { n.clone() } else { String::new() };
                    self.themes.choose(t);
                    self.notice = None;
                    self.keep_themes();
                }
            }
            Action::Base(i) => {
                self.themes.custom.base = i;
                self.customised();
            }
            Action::Flip(o) => {
                self.moved = Some((a, Instant::now()));
                let quiet = !self.settings.is(Opt::Output) && !self.settings.is(Opt::Errors);
                self.settings.flip(o);
                if o == Opt::StreamProof {
                    self.check_stream_proof();
                }
                if o == Opt::ShotCopy {
                    self.notice = None;
                    self.listen();
                }
                if quiet && matches!(o, Opt::Output | Opt::Errors) {
                    self.console.restart();
                }
                self.settings.save();
                self.pace();
            }
            Action::Recording => {
                self.moved = Some((a, Instant::now()));
                let on = !self.recording();
                self.settings.set(Opt::Streamer, on);
                self.settings.set(Opt::StreamProof, on);
                self.check_stream_proof();
                self.settings.save();
                self.pace();
            }
            Action::Scrollback(d) => {
                self.settings.scrollback = (self.settings.scrollback as i32 + d).clamp(100, 10_000) as usize;
                self.console.trim(self.settings.scrollback);
                self.settings.save();
            }
            Action::Corner(d) => {
                self.settings.corner = (self.settings.corner as i32 + d).rem_euclid(toast::CORNERS.len() as i32) as usize;
                self.settings.save();
                self.move_toasts();
            }
            Action::TestToast => self.toast("This is a toast", "It tells you when something happens to your clients.", theme::ACCENT),
            Action::ShotKey(d) => {
                self.settings.shot_key = Self::next_key(self.settings.shot_key, d, self.settings.name_key);
                self.picked_key();
            }
            Action::NameKey(d) => {
                self.settings.name_key = Self::next_key(self.settings.name_key, d, self.settings.shot_key);
                self.picked_key();
            }
            Action::Fps(n) => {
                self.settings.fps = if self.settings.fps == n { 0 } else { n };
                self.settings.save();
                self.done(&match self.settings.fps {
                    0 => "Clients you launch next use Roblox's own FPS setting.".into(),
                    n => format!("Clients you launch next run at {n} fps."),
                });
                self.offer_restart();
            }
            Action::PlayButton => {
                self.moved = Some((a, Instant::now()));
                self.notice = self.settings.set_play_button(!self.play_button).err().map(|e| (e, true));
                self.play_button = settings::play_button_is_ours();
            }
            Action::AtStart => {
                self.moved = Some((a, Instant::now()));
                if let Err(e) = settings::start_with_windows(!self.at_start) {
                    self.problem(e);
                }
                self.at_start = settings::starts_with_windows();
            }
            Action::CopyReport => {
                if clipboard_set(self.hwnd, &self.report()) {
                    self.done("Report copied. Paste it wherever you tell us about the problem.");
                } else {
                    self.problem("Couldn't reach the clipboard.");
                }
            }
            Action::OpenIssues => {
                if let Some(url) = self.issues() {
                    #[cfg(feature = "mock")]
                    util::note("opened.txt", &url);
                    #[cfg(not(feature = "mock"))]
                    unsafe {
                        ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(&url).as_ptr(), null(), null(), SW_SHOWNORMAL);
                    }
                }
            }
            Action::Skin(i) => {
                if self.settings.skin != i {
                    self.settings.skin = i;
                    self.settings.save();
                    (self.turning, self.reskinned) = (self.visible, true);
                    self.restyle();
                }
            }
            Action::AskLater => self.ask = None,
            Action::AskRestart => {
                if let Some(Ask { about: Question::Restart { pids, .. }, .. }) = self.ask.take() {
                    pids.into_iter().for_each(|p| self.restart(p));
                }
            }
            Action::AskYes => match self.ask.take().map(|a| a.about) {
                Some(Question::Config(c)) => self.use_config(&c, "Config in use. Undo puts your old setup back."),
                Some(Question::Update { .. }) => unsafe {
                    PostMessageW(self.hwnd, WM_AGAIN, 0, 0);
                },
                #[cfg(feature = "dev")]
                Some(Question::Publish(version)) => self.publish(version),
                _ => {}
            },
            Action::CopyConfig => self.copy_config(&self.setup()),
            Action::PasteConfig => match clipboard_get(self.hwnd).ok_or_else(|| "The clipboard has no text.".to_string()).and_then(|t| config::Config::read(&t)) {
                Ok(c) => {
                    (self.notice, self.hover, self.turning) = (None, None, false);
                    self.ask = Some(Ask { about: Question::Config(c), shown: None });
                }
                Err(e) => self.problem(e),
            },
            Action::UndoConfig => {
                if let Some(c) = self.configs.before.take() {
                    self.use_config(&c, "Your old setup is back. Undo again to switch once more.");
                }
            }
            Action::SaveConfig => {
                let (name, c) = (self.config_name.clone(), self.setup());
                match self.configs.keep(&name, c).and_then(|_| self.configs.save()) {
                    Ok(()) => {
                        self.config_name.clear();
                        self.done("Config saved.");
                    }
                    Err(e) => self.problem(e),
                }
            }
            Action::UseConfig(i) => {
                if let Some((name, c)) = self.configs.list.get(i).cloned() {
                    self.use_config(&c, &format!("\u{201c}{name}\u{201d} is in use."));
                }
            }
            Action::ShareConfig(i) => {
                if let Some((_, c)) = self.configs.list.get(i).cloned() {
                    self.copy_config(&c);
                }
            }
            Action::DropConfig(i) => {
                if self.drop_armed.take().is_some_and(|(n, t)| n == i && t.elapsed() < Duration::from_secs(3)) {
                    self.configs.remove(i);
                    if let Err(e) = self.configs.save() {
                        self.problem(e);
                    }
                } else {
                    self.drop_armed = Some((i, Instant::now()));
                }
            }
            Action::CheckUpdate => {
                if self.updates.ready.is_some() { self.offer_update() } else { self.look_for_update(true) }
            }
            #[cfg(feature = "dev")]
            Action::Dev(d) => self.act_dev(d),
            Action::UseFlags => {
                self.moved = Some((a, Instant::now()));
                let taken = self.flags.flip(roblox::newest_installed().as_deref());
                self.flags_changed(match taken {
                    Some((n, 0)) => format!("Started with the {n} flags Roblox had already."),
                    Some((n, ignored)) => format!("Started with the {n} flags Roblox had already. It ignores {ignored} of them."),
                    None => String::new(),
                });
            }
            Action::Flag(i, by) => {
                if by == 0 {
                    self.moved = Some((a, Instant::now()));
                    self.flags.choose(i, (self.flags.choice(i) != Some(1)) as usize);
                } else {
                    self.flags.step(i, by);
                }
                self.flags_changed(String::new());
            }
            Action::LowFlags => {
                self.flags.low();
                self.flags.draft = None;
                self.flags_changed(String::new());
            }
            Action::ResetFlags => {
                self.flags.set.clear();
                self.flags.draft = None;
                self.flags_changed(String::new());
            }
            Action::CopyFlags => {
                if clipboard_set(self.hwnd, &self.flags.json()) { self.done("FastFlags copied.") } else { self.problem("Couldn't reach the clipboard.") }
            }
            Action::PasteFlags => match clipboard_get(self.hwnd).ok_or_else(|| "The clipboard has no text.".to_string()).and_then(|t| self.flags.paste(&t)) {
                Ok(skipped) => {
                    let n = self.flags.set.len();
                    self.flags_changed(if skipped == 0 { format!("{n} flags pasted.") } else { format!("{n} flags pasted. {skipped} other entries weren't FastFlags.") });
                }
                Err(e) => self.problem(e),
            },
            Action::Span(n) => self.span = n,
            Action::Day(_) => {}
            Action::TestDiscord => self.webhook.send("Alerts work", "This is where LomaStrap will tell you about your clients.", discord::GREEN, |r| send(Event::Discord(r, true))),
            Action::ClearHistory => {
                if self.clear_armed.take().is_some_and(|t| t.elapsed() < Duration::from_secs(3)) { self.sessions.clear() } else { self.clear_armed = Some(Instant::now()) }
            }
            Action::PickImage => unsafe {
                PostMessageW(self.hwnd, WM_IMAGE, 0, 0);
            },
            Action::DropImage => {
                backdrop::forget(&std::mem::take(&mut self.themes.look.file));
                self.keep_themes();
            }
            Action::Blur(d) => {
                self.themes.look.blur = (self.themes.look.blur as i32 + d).clamp(0, 20) as u32;
                self.keep_themes();
            }
            Action::Dim(d) => {
                self.themes.look.dim = (self.themes.look.dim as i32 + d).clamp(0, 90) as u32;
                self.keep_themes();
            }
            Action::ClearConsole => {
                let s = self.selected;
                self.console.lines.retain(|l| s.is_some_and(|p| p != l.pid));
                self.console.scroll = 0;
            }
            Action::CopyConsole => {
                let hide = self.settings.is(Opt::Streamer);
                let t: String = self.console.lines.iter().filter(|l| self.selected.is_none_or(|p| p == l.pid))
                    .map(|l| format!("{} {} {}\r\n", l.time, l.pid, if hide { console::mask(&l.text, &self.user) } else { l.text.clone() })).collect();
                if clipboard_set(self.hwnd, &t) { self.done("Console copied.") } else { self.problem("Couldn't reach the clipboard.") }
            }
            Action::Found(i) => self.open_found(i),
            Action::Edit(f) => self.begin_edit(f),
            Action::Swatch(i) => {
                let c = &self.themes.custom;
                let now = if i == theme::N { self.theme.c[theme::ACCENT] } else { theme::parse_color(&c.over[i]).unwrap_or(theme::BUILTIN[c.base].1[i]) };
                self.hover = None;
                self.picker = Some(picker::Picker::new(i, now));
            }
            Action::LabelColor(pid) => {
                if let Some(l) = self.label_of(pid).cloned() {
                    self.labelling = self.instances.iter().find(|i| i.pid == pid).map(|i| i.name.clone()).unwrap_or_default();
                    self.hover = None;
                    self.picker = Some(picker::Picker::new(ui::LABEL, l.1));
                }
            }
            Action::PickColor(c) => {
                if let Some(p) = &mut self.picker {
                    p.set(c);
                }
            }
            Action::KeepColor => {
                if let Some(p) = &self.picker {
                    let (c, s) = (p.rgb() | 0xff00_0000, &mut self.themes.swatches);
                    s.retain(|x| *x != c);
                    s.push(c);
                    if s.len() > picker::SLOTS {
                        s.remove(0);
                    }
                    if let Err(e) = self.themes.save() {
                        self.problem(e);
                    }
                }
            }
            Action::PickOk => {
                if let Some(p) = self.picker.take().filter(|p| p.color() != p.old) {
                    let c = theme::show_color(p.color());
                    if p.target == ui::LABEL {
                        let name = self.labelling.clone();
                        let text = self.labels.get(&name).map_or(String::new(), |l| l.0.clone());
                        if let Err(e) = self.labels.set(&name, &text, Some(p.color())) {
                            self.problem(e);
                        }
                    } else if p.target == theme::N { self.set_accent(c) } else { self.set_color(p.target, c) }
                }
            }
            Action::PickCancel => self.picker = None,
            Action::Drag(_) | Action::Nothing => {}
            Action::Accent(i) => self.set_accent(theme::show_color(theme::ACCENTS[i])),
            Action::ResetAccent => self.set_accent(String::new()),
            Action::SaveTheme => match self.themes.store(&self.theme_name.clone()) {
                Ok(()) => {
                    self.done("Theme saved.");
                    self.keep_themes();
                }
                Err(e) => self.problem(e),
            },
            Action::DeleteTheme => {
                if let theme::Active::Saved(n) = self.themes.active.clone() {
                    self.themes.saved.retain(|s| s.0 != n);
                    self.customised();
                    self.done("Theme deleted. Its colors are still here as Custom.");
                }
            }
            Action::CopyTheme => {
                if clipboard_set(self.hwnd, &self.themes.copy()) { self.done("Theme copied.") } else { self.problem("Couldn't reach the clipboard.") }
            }
            Action::PasteTheme => match clipboard_get(self.hwnd).ok_or_else(|| "The clipboard has no text.".to_string()).and_then(|t| self.themes.paste(&t)) {
                Ok(name) => {
                    self.theme_name = name;
                    self.customised();
                }
                Err(e) => self.problem(e),
            },
            Action::ClearTheme => {
                self.themes.custom = theme::Custom { base: self.themes.custom.base, ..Default::default() };
                self.customised();
            }
        }
        self.apply();
    }

    #[cfg(feature = "dev")]
    fn act_dev(&mut self, d: ui::Dev) {
        let open = |url: &str| unsafe {
            ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(url).as_ptr(), null(), null(), SW_SHOWNORMAL);
        };
        match d {
            ui::Dev::NewRepo => open("https://github.com/new"),
            ui::Dev::NewToken => open("https://github.com/settings/personal-access-tokens/new"),
            ui::Dev::Backup | ui::Dev::Restore => unsafe {
                PostMessageW(self.hwnd, WM_KEYFILE, (d == ui::Dev::Restore) as usize, 0);
            },
            ui::Dev::Look => {
                self.notice = None;
                self.dev.look();
                self.dev.count(true);
            }
            ui::Dev::Publish => {
                self.dev.look();
                match &self.dev.ready {
                    _ if self.dev.publisher.repo.is_empty() => self.problem("Fill in your GitHub repository first."),
                    _ if !self.dev.publisher.has_token() => self.problem("Paste your GitHub token first."),
                    Ok(r) => {
                        let about = Question::Publish(r.version.clone());
                        (self.notice, self.hover, self.turning) = (None, None, false);
                        self.ask = Some(Ask { about, shown: None });
                    }
                    Err(e) => self.problem(e.clone()),
                }
            }
            ui::Dev::CopyLink => {
                let repo = &self.dev.publisher.repo;
                if repo.is_empty() {
                    self.problem("Fill in your GitHub repository first.");
                } else if clipboard_set(self.hwnd, &format!("https://github.com/{repo}/releases/latest/download/LomaStrap-Setup.exe")) {
                    self.done("Link copied. It works once you've published.");
                } else {
                    self.problem("Couldn't reach the clipboard.");
                }
            }
        }
    }
    #[cfg(feature = "dev")]
    fn publish(&mut self, version: String) {
        match self.dev.publisher.job(&self.dev.notes) {
            Ok(job) => {
                self.dev.doing = Some(format!("Starting with {version}\u{2026}"));
                std::thread::spawn(move || send(Event::Published(job.run(|s| send(Event::Publishing(s.into()))))));
            }
            Err(e) => self.problem(e),
        }
    }

    fn tray(&self, op: u32) {
        unsafe {
            let mut d: NOTIFYICONDATAW = zeroed();
            d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            d.hWnd = self.hwnd;
            d.uID = 1;
            d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            d.uCallbackMessage = WM_TRAY;
            d.hIcon = self.icon;
            for (a, b) in d.szTip.iter_mut().zip(wide("LomaStrap")) {
                *a = b;
            }
            Shell_NotifyIconW(op, &d);
        }
    }
}

fn is_dark(c: u32) -> bool {
    (c >> 16 & 255) * 3 + (c >> 8 & 255) * 6 + (c & 255) < 1280
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

fn not_a_color(t: &str) -> String {
    format!("\u{201c}{}\u{201d} isn't a color. Try #6cc7ff or rgba(140, 200, 255, .5).", t.trim())
}

fn clipboard_set(hwnd: HWND, text: &str) -> bool {
    let b: Vec<u8> = wide(text).into_iter().flat_map(u16::to_le_bytes).collect();
    clipboard_put(hwnd, CF_TEXT16, &b)
}

/// A picture as `shot::dib` makes it.
const CF_PICTURE: u32 = 8;

fn clipboard_put(hwnd: HWND, kind: u32, b: &[u8]) -> bool {
    unsafe {
        // Whoever looks at every change has it open for a moment.
        if !(0..5).any(|n| {
            if n > 0 {
                std::thread::sleep(Duration::from_millis(15));
            }
            OpenClipboard(hwnd) != 0
        }) {
            return false;
        }
        EmptyClipboard();
        let h = GlobalAlloc(GMEM_MOVEABLE, b.len());
        let p = GlobalLock(h) as *mut u8;
        let mut ok = false;
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len());
            GlobalUnlock(h);
            ok = !SetClipboardData(kind, h).is_null();
        }
        CloseClipboard();
        ok
    }
}

fn clipboard_get(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_TEXT16);
        let p = if h.is_null() { null_mut() } else { GlobalLock(h) as *const u16 as *mut u16 };
        let text = (!p.is_null()).then(|| {
            let n = (GlobalSize(h) / 2).min(200_000);
            let s = std::slice::from_raw_parts(p, n);
            let t = String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(n)]);
            GlobalUnlock(h);
            t
        });
        CloseClipboard();
        text
    }
}
/// CF_UNICODETEXT
const CF_TEXT16: u32 = 13;

/// Closes the open text box, keeping what was typed unless cancelled.
fn end_edit(hwnd: HWND, keep: bool) {
    let Some(Some((f, edit))) = with(|a| a.editing.take().map(|f| (f, std::mem::replace(&mut a.edit, null_mut())))) else { return };
    unsafe {
        let mut b = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
        let n = GetWindowTextW(edit, b.as_mut_ptr(), b.len() as i32) as usize;
        DestroyWindow(edit);
        if f == Field::Search {
            with(App::hide_popup);
        } else if keep {
            with(|a| a.commit(f, String::from_utf16_lossy(&b[..n])));
        }
        InvalidateRect(hwnd, null(), 0);
    }
}

fn cursor() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// Keys that steer the search box instead of typing in it.
fn search_key(hwnd: HWND, key: usize) -> bool {
    if with(|a| a.editing == Some(Field::Search)) != Some(true) {
        return false;
    }
    match key as u16 {
        VK_UP => drop(with(|a| a.next_found(-1))),
        VK_DOWN => drop(with(|a| a.next_found(1))),
        VK_RETURN => {
            let to = with(|a| a.popup_hover.filter(|h| matches!(h, Action::Found(_))).or((!a.found.is_empty()).then_some(Action::Found(0)))).flatten();
            if let Some(to) = to {
                end_edit(hwnd, false);
                with(|a| a.act(to));
            }
        }
        _ => return false,
    }
    true
}

/// Fetches/locates Roblox and starts clients one after another, off the UI thread.
fn worker(rx: mpsc::Receiver<Request>) {
    let mut ready: Option<(PathBuf, Instant)> = None;
    // The client that still has to read the FPS limit, when it started, and when its window came up.
    let mut starting: Option<(u32, Instant, Option<Instant>)> = None;
    loop {
        let r = if let Some((pid, since, shown)) = &mut starting {
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(r) => r,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => {
                    if shown.is_none() && windows().iter().any(|w| w.1 == *pid) {
                        *shown = Some(Instant::now());
                    }
                    if shown.is_some_and(|t| t.elapsed() > Duration::from_secs(3)) || since.elapsed() > Duration::from_secs(30) {
                        fps::restore();
                        flags::restore();
                        starting = None;
                    }
                    continue;
                }
            }
        } else {
            let Ok(r) = rx.recv() else { break };
            r
        };
        let last = Mutex::new(-1.0f32);
        let dir = match &ready {
            Some((d, t)) if t.elapsed() < Duration::from_secs(600) && d.join(roblox::EXE).is_file() => Ok(d.clone()),
            _ => roblox::ensure(&|p| {
                let mut l = last.lock().unwrap();
                if p - *l >= 0.01 {
                    *l = p;
                    send(Event::Progress(p));
                }
            }),
        };
        let started = dir.and_then(|d| {
            if r.fps > 0 {
                if let Err(e) = fps::hold(r.fps) {
                    send(Event::Warn(e));
                }
            } else if !r.link {
                fps::restore();
            }
            match &r.flags {
                Some(json) => {
                    if let Err(e) = flags::hold(&d, json) {
                        send(Event::Warn(e));
                    }
                }
                None if !r.link => flags::restore(),
                None => {}
            }
            if !r.link {
                starting = None;
            }
            let c = Command::new(d.join(roblox::EXE)).args(&r.args).current_dir(&d).creation_flags(0).spawn();
            ready = Some((d, Instant::now()));
            c.map_err(|e| format!("Couldn't start Roblox: {e}"))
        });
        match started {
            Ok(_) if r.link => {}
            Ok(c) => {
                let pid = c.id();
                if r.fps > 0 || r.flags.is_some() {
                    starting = Some((pid, Instant::now(), None));
                }
                send(Event::Launched { pid, handle: c.into_raw_handle() as usize, background: r.background, rejoin: r.rejoin, setup: (r.fps, r.flags) });
            }
            Err(e) => {
                // No client is going to read them.
                if !r.link {
                    fps::restore();
                    flags::restore();
                }
                send(Event::Failed(e, r.rejoin));
            }
        }
    }
}

unsafe extern "system" fn on_shown(_: HWINEVENTHOOK, _: u32, _: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW {
        PostMessageW(window(), WM_SHOWN, 0, 0);
    }
}

fn set_visible(hwnd: HWND, on: bool) {
    with(|a| {
        if a.visible != on {
            a.visible = on;
            if !on {
                (a.buffer, a.slide, a.turn, a.turning, a.backdrop, a.peek, a.soft) = (None, None, None, false, None, None, None);
            } else if a.page == Page::News && a.settings.seen != env!("CARGO_PKG_VERSION") {
                a.settings.seen = env!("CARGO_PKG_VERSION").into();
                a.settings.save();
            }
            a.tick();
        }
    });
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

fn reveal(hwnd: HWND) {
    unsafe {
        ShowWindow(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
        SetForegroundWindow(hwnd);
    }
    set_visible(hwnd, true);
}

unsafe fn set_mini(hwnd: HWND, on: bool) {
    end_edit(hwnd, true);
    if with(|a| a.mini) == Some(on) {
        return reveal(hwnd);
    }
    let mut now: WINDOWPLACEMENT = zeroed();
    now.length = size_of::<WINDOWPLACEMENT>() as u32;
    GetWindowPlacement(hwnd, &mut now);
    let full = with(|a| {
        a.hide_popup();
        (a.picker, a.ask, a.hover) = (None, None, None);
        a.mini = on;
        if on { a.full.replace(now) } else { a.full.take() }
    });
    ShowWindow(hwnd, SW_HIDE);
    let corner = if on { DWMWCP_ROUND } else { DWMWCP_DEFAULT };
    DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &corner as *const _ as _, 4);
    SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_CLIPCHILDREN | if on { WS_POPUP } else { WS_OVERLAPPEDWINDOW }) as isize);
    if on {
        fit_mini(hwnd, true);
    } else {
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        if let Some(Some(mut p)) = full {
            if p.showCmd == SW_SHOWMINIMIZED as u32 || p.showCmd == SW_HIDE as u32 {
                p.showCmd = SW_SHOWNORMAL as u32;
            }
            SetWindowPlacement(hwnd, &p);
        }
    }
    reveal(hwnd);
    with(|a| {
        a.apply();
        a.pace();
    });
}

/// Sizes the mini window to its clients and keeps it on a screen.
unsafe fn fit_mini(hwnd: HWND, place: bool) {
    let Some(Some((w, h, at))) = with(|a| a.mini.then(|| (ui::mini_size(a), a.settings.mini_at)).map(|((w, h), at)| (w, h, at))) else { return };
    let mut r: RECT = zeroed();
    GetWindowRect(hwnd, &mut r);
    if !place && (r.right - r.left, r.bottom - r.top) == (w, h) {
        return;
    }
    let near = if place { at.map_or(POINT { x: i32::MAX / 2, y: 0 }, |(x, y)| POINT { x: x + w / 2, y: y + h / 2 }) } else { POINT { x: (r.left + r.right) / 2, y: r.top } };
    let mut m: MONITORINFO = zeroed();
    m.cbSize = size_of::<MONITORINFO>() as u32;
    let screen = if place && at.is_none() { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) } else { MonitorFromPoint(near, MONITOR_DEFAULTTONEAREST) };
    GetMonitorInfoW(screen, &mut m);
    let (work, gap) = (m.rcWork, 16);
    let (x, y) = match (place, at) {
        (true, None) => (work.right - w - gap, work.top + gap), // Notifications cover the bottom corner.
        (true, Some(p)) => p,
        _ => (r.left, r.top),
    };
    let (x, y) = (x.min(work.right - w).max(work.left), y.min(work.bottom - h).max(work.top));
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | if place { SWP_FRAMECHANGED } else { 0 });
}

/// Brings every client back before leaving, so none is stranded out of sight.
fn quit(hwnd: HWND) {
    with(|a| {
        a.instances.iter_mut().for_each(|i| i.background = false);
        a.apply();
        a.settle();
        a.sessions.suspend();
        a.peek = None;
        a.toasts.take();
        a.tray(NIM_DELETE);
    });
    unsafe { DestroyWindow(hwnd) };
}

unsafe fn tray_menu(hwnd: HWND) {
    let Some(items) = with(|a| a.instances.iter().map(|i| (format!("{} ({})", a.name_of(i), i.number), i.pid, i.background)).collect::<Vec<_>>()) else { return };
    let m = CreatePopupMenu();
    let add = |id: usize, s: &str| AppendMenuW(m, MF_STRING, id, wide(s).as_ptr());
    for (k, (n, _, bg)) in items.iter().enumerate() {
        add(100 + k, &format!("{} {n}", if *bg { "Open" } else { "Hide" }));
    }
    if !items.is_empty() {
        AppendMenuW(m, MF_SEPARATOR, 0, null());
    }
    add(1, "Launch Roblox");
    add(2, "Show LomaStrap");
    add(4, "Mini mode");
    let rec = with(|a| a.recording()) == Some(true);
    AppendMenuW(m, MF_STRING | if rec { MF_CHECKED } else { 0 }, 5, wide("Recording mode").as_ptr());
    add(3, if items.is_empty() { "Exit" } else { "Show all and exit" });
    let mut p = zeroed();
    GetCursorPos(&mut p);
    SetForegroundWindow(hwnd);
    let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, null()) as usize;
    DestroyMenu(m);
    match c {
        1 => drop(with(|a| a.act(Action::Launch))),
        2 => {
            if with(|a| a.mini) == Some(true) { set_mini(hwnd, false) } else { reveal(hwnd) }
        }
        4 => set_mini(hwnd, true),
        5 => {
            with(|a| a.act(Action::Recording));
            InvalidateRect(hwnd, null(), 0);
        }
        3 => quit(hwnd),
        c if c >= 100 => drop(with(|a| a.act(Action::Toggle(items[c - 100].1)))),
        _ => {}
    }
}

fn hit(hits: &ui::Hits, lp: LPARAM) -> Option<Action> {
    let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    hits.iter().rev().find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|h| h.1)
}

/// Menus and tooltips.
unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            with(|a| ui::paint_popup(a, hwnd, dc));
            EndPaint(hwnd, &ps);
            // A menu rolls open, one step per screen refresh.
            let step = with(|a| {
                let (r, since) = a.unroll?;
                let t = motion::at(since, motion::MENU);
                if t >= 1.0 {
                    a.unroll = None;
                }
                let h = r.bottom - r.top;
                Some((r, h / 3 + ((h - h / 3) as f32 * t).round() as i32))
            });
            if let Some(Some((r, h))) = step {
                DwmFlush();
                SetWindowPos(hwnd, null_mut(), 0, 0, r.right - r.left, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_ERASEBKGND => return 1,
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_MOUSEMOVE => {
            let changed = with(|a| {
                let mut h = hit(&a.popup_hits, lp);
                if a.menu == Some(Menu::Search) {
                    // Windows also sends this when the list opens under a mouse at rest.
                    if h.is_none() || cursor() == a.mouse {
                        h = a.popup_hover;
                    } else {
                        a.mouse = (i32::MIN, 0);
                    }
                }
                std::mem::replace(&mut a.popup_hover, h) != h
            });
            if changed == Some(true) {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_LBUTTONUP => {
            with(|a| {
                if let Some(x) = hit(&a.popup_hits, lp).filter(|x| *x != Action::Nothing) {
                    a.act(x)
                }
            });
            // The list doesn't take the focus, so the box is still open.
            if with(|a| a.editing == Some(Field::Search) && a.menu.is_none()) == Some(true) {
                end_edit(window(), false);
            }
            InvalidateRect(window(), null(), 0);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let redraw = || {
        InvalidateRect(hwnd, null(), 0);
    };
    match msg {
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let moving = with(|a| ui::paint(a, hwnd, dc)) == Some(true);
            EndPaint(hwnd, &ps);
            if moving {
                DwmFlush(); // One frame per screen refresh.
                redraw();
            } else {
                with(|a| {
                    if std::mem::take(&mut a.resume) {
                        a.previews();
                    }
                });
            }
        }
        WM_ERASEBKGND => return 1,
        WM_TOAST => {
            let state = with(|a| {
                let mut t = a.toasts.borrow_mut();
                t.moving = t.step(a.settings.corner, a.scale);
                (t.moving, t.is_empty())
            });
            match state {
                Some((false, true)) => drop(KillTimer(hwnd, TOAST)),
                // At rest: only looks now and then whether one's time is up.
                Some((false, false)) => drop(SetTimer(hwnd, TOAST, 100, None)),
                // Moving, or the app was busy.
                _ => {
                    DwmFlush();
                    PostMessageW(hwnd, WM_TOAST, 0, 0);
                }
            }
        }
        WM_TIMER if wp == TOAST => drop(with(|a| a.move_toasts())),
        WM_TOASTED => {
            with(|a| {
                a.toasts.borrow_mut().dismiss(wp as HWND);
                a.move_toasts();
            });
            if lp == 1 {
                reveal(hwnd);
            }
        }
        WM_TIMER if wp == FOLLOW => {
            if with(App::follow) == Some(true) {
                redraw();
            }
        }
        WM_TIMER if wp == TIP => {
            KillTimer(hwnd, TIP);
            // Over a client's picture: a big live one next to it.
            let big = with(|a| {
                let Some(Action::Open(pid)) = a.hover.filter(|_| a.menu.is_none() && !a.fronted() && !a.mini) else { return None };
                let i = a.instances.iter().find(|i| i.pid == pid && i.showing())?;
                let mut r = a.hits.iter().rev().find(|x| x.1 == Action::Open(pid))?.0;
                MapWindowPoints(hwnd, null_mut(), &mut r as *mut _ as _, 2);
                Some((i.hwnd, pid, r, a.scale, a.theme.c[theme::PREVIEW], a.theme.c[theme::FAINT]))
            });
            if let Some(Some((client, pid, r, k, back, line))) = big {
                let p = peek::Peek::show(hwnd, client, pid, r, k, back | 0xff00_0000, line);
                with(|a| a.peek = p);
                PostMessageW(hwnd, WM_PEEK, 0, 0);
                return 0;
            }
            with(|a| {
                let Some(h) = a.hover.filter(|_| a.menu.is_none()) else { return };
                let Some(anchor) = a.hits.iter().rev().find(|x| x.1 == h).map(|x| x.0) else { return };
                if let Some(t) = ui::tip(h) {
                    a.tip = t;
                    let (w, h) = ui::tip_size(a, t);
                    a.show_popup(anchor, w, h);
                }
            });
        }
        WM_TIMER => {
            with(App::tick);
            fit_mini(hwnd, false);
            if IsWindowVisible(hwnd) != 0 {
                redraw();
            }
        }
        WM_WORKER => {
            with(App::handle_events);
            fit_mini(hwnd, false);
            redraw();
        }
        WM_SHOWN => {
            with(App::scan);
            fit_mini(hwnd, false);
            redraw();
        }
        WM_REVEAL => reveal(hwnd),
        WM_HOTKEY => {
            with(|a| if wp as i32 == shot::NAME { a.copy_name() } else { a.shoot() });
            redraw();
        }
        WM_MOUSEMOVE if with(|a| a.drag_color(lp)) == Some(true) => redraw(),
        WM_MOUSEMOVE => {
            let changed = with(|a| {
                if !a.tracking {
                    a.tracking = true;
                    TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 });
                }
                let h = hit(&a.hits, lp);
                let changed = std::mem::replace(&mut a.hover, h) != h;
                if changed && a.menu.is_none() {
                    a.hide_popup();
                    if matches!(h, Some(Action::Open(_))) {
                        SetTimer(hwnd, TIP, 250, None);
                    } else if a.settings.is(Opt::Tooltips) && h.is_some_and(|h| ui::tip(h).is_some()) {
                        SetTimer(hwnd, TIP, 500, None);
                    }
                }
                changed
            });
            if changed == Some(true) {
                redraw();
            }
        }
        // The UI test's mouse isn't the real one, which Windows would report as gone at once.
        WM_MOUSELEAVE if cfg!(feature = "mock") => {}
        WM_MOUSELEAVE => {
            with(|a| {
                (a.tracking, a.hover) = (false, None);
                if a.menu.is_none() {
                    a.hide_popup();
                }
            });
            redraw();
        }
        WM_SETCURSOR if lp as u32 & 0xffff == HTCLIENT && with(|a| a.hover.is_some()) == Some(true) => {
            SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            return 1;
        }
        WM_LBUTTONDOWN => {
            SetFocus(hwnd); // Finishes any text box.
            let dragging = with(|a| {
                a.scroll_goal = a.settings_scroll; // Hold still for the click.
                a.closed = a.menu;
                a.hide_popup();
                if let (Some(Action::Drag(area)), Some(p)) = (hit(&a.hits, lp), &mut a.picker) {
                    p.drag = Some(area);
                }
                a.drag_color(lp)
            });
            if dragging == Some(true) {
                SetCapture(hwnd);
                redraw();
            }
        }
        WM_ACTIVATE if wp & 0xffff == 0 => {
            with(App::hide_popup);
        }
        WM_CAPTURECHANGED => {
            with(|a| {
                if let Some(p) = &mut a.picker {
                    p.drag = None;
                }
            });
        }
        WM_KEYDOWN if (wp == VK_ESCAPE as usize || wp == VK_RETURN as usize) && with(|a| a.fronted()) == Some(true) => {
            with(|a| {
                let yes = wp == VK_RETURN as usize;
                let restart = matches!(a.ask, Some(Ask { about: Question::Restart { .. }, .. }));
                a.act(match (a.ask.is_some(), yes) {
                    (true, true) if restart => Action::AskRestart,
                    (true, true) => Action::AskYes,
                    (true, false) => Action::AskLater,
                    (false, true) => Action::PickOk,
                    (false, false) => Action::PickCancel,
                });
            });
            redraw();
        }
        WM_MOUSEWHEEL if with(|a| a.fronted()) == Some(true) => {}
        WM_MOUSEWHEEL => {
            end_edit(hwnd, true);
            let up = (wp >> 16) as i16 as i32;
            with(|a| {
                a.hide_popup();
                let (mut p, mut r) = (POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 }, zeroed());
                ScreenToClient(hwnd, &mut p);
                GetClientRect(hwnd, &mut r);
                let d = ui::dash_of(a, r);
                if a.page != Page::Dashboard {
                    let by = (up as f32 * 0.6 * a.scale) as i32;
                    a.scroll_goal = (a.scroll_goal - by).min(a.settings_height).max(0);
                } else if p.y < d.card.bottom {
                    // Also drops any scroll left over from when there were more clients.
                    a.list_scroll = if up > 0 { d.first.saturating_sub(d.step) } else { d.first + d.step };
                    a.list_scroll = ui::dash_of(a, r).first;
                    a.previews();
                } else {
                    let all = a.console.lines.iter().filter(|l| a.selected.is_none_or(|p| p == l.pid)).count();
                    a.console.scroll = (a.console.scroll as i32 + up / 40).clamp(0, all.saturating_sub(5) as i32) as usize;
                }
            });
            redraw();
        }
        WM_COMMAND if (wp >> 16) as u32 == EN_CHANGE && with(|a| a.editing == Some(Field::Search)) == Some(true) => {
            let mut b = [0u16; 64];
            let n = GetWindowTextW(lp as HWND, b.as_mut_ptr(), b.len() as i32) as usize;
            with(|a| a.search(&String::from_utf16_lossy(&b[..n])));
        }
        WM_OPTION => {
            redraw();
            UpdateWindow(hwnd); // The menu opens under a button that has to be there first.
            with(|a| {
                let o = a.option.take();
                if !a.fronted() {
                    a.closed = None;
                    a.act(Action::Menu(Menu::Options));
                    a.popup_hover = o;
                }
            });
        }
        WM_COMMAND if (wp >> 16) as u32 == EN_KILLFOCUS => end_edit(hwnd, true),
        WM_CTLCOLOREDIT => {
            let brush = with(|a| {
                SetTextColor(wp as HDC, ui::gdi(a.theme.c[theme::TEXT]));
                SetBkColor(wp as HDC, ui::gdi(a.theme.c[theme::INPUT]));
                a.edit_brush
            });
            if let Some(b) = brush {
                return b as LRESULT;
            }
        }
        WM_SETTINGCHANGE => {
            with(|a| {
                if a.themes.active == theme::Active::System {
                    a.restyle();
                }
            });
            redraw();
        }
        WM_LBUTTONUP => {
            end_edit(hwnd, true);
            // Letting go after a drag isn't a click on whatever is under the mouse.
            if with(|a| a.picker.as_mut().is_some_and(|p| p.drag.take().is_some())) == Some(true) {
                ReleaseCapture();
                redraw();
                return 0;
            }
            with(|a| {
                // The second click of a double-click that led to the question isn't an answer to it.
                if a.ask.as_ref().is_some_and(|q| q.shown.is_none_or(|t| t.elapsed() < Duration::from_millis(400))) {
                    return;
                }
                if let Some(x) = hit(&a.hits, lp) {
                    a.act(x)
                }
                a.closed = None;
            });
            redraw();
        }
        // 1-9 opens or hides that instance.
        WM_KEYDOWN if (0x31..=0x39).contains(&wp) && with(|a| a.fronted()) == Some(false) => {
            with(|a| {
                if let Some(pid) = a.instances.iter().find(|i| i.number as usize == wp - 0x30).map(|i| i.pid) {
                    a.act(Action::Toggle(pid));
                }
            });
            redraw();
        }
        WM_SIZE => {
            end_edit(hwnd, true);
            if wp as u32 == SIZE_MINIMIZED {
                set_visible(hwnd, false);
            } else {
                if IsWindowVisible(hwnd) != 0 {
                    set_visible(hwnd, true);
                }
                with(App::previews);
                redraw();
            }
        }
        WM_MINI => set_mini(hwnd, wp != 0),
        WM_AGAIN => {
            AGAIN.store(1 + wp as u32, std::sync::atomic::Ordering::Relaxed);
            quit(hwnd);
        }
        #[cfg(feature = "dev")]
        WM_KEYFILE => {
            let restore = wp == 1;
            if let Some(f) = publish::choose_key(hwnd, !restore) {
                with(|a| {
                    let r = if restore { a.dev.publisher.restore_key(&f) } else { a.dev.publisher.backup_key(&f) };
                    match r {
                        Ok(()) if restore => a.done("Signing key restored."),
                        Ok(()) => a.done("Backup saved. Never share it: whoever has it can send updates to everyone."),
                        Err(e) => a.problem(e),
                    }
                });
                redraw();
            }
        }
        WM_PEEK => {
            if with(|a| a.peek.as_mut().is_some_and(|p| p.step())) == Some(true) {
                DwmFlush();
                PostMessageW(hwnd, WM_PEEK, 0, 0);
            }
        }
        WM_IMAGE => {
            let from = if cfg!(feature = "mock") { Some(util::data_dir().join("test.png")) } else { backdrop::choose(hwnd) };
            if let Some(from) = from {
                with(|a| match backdrop::adopt(&from, &a.themes.look.file) {
                    Ok(f) => {
                        a.themes.look.file = f;
                        a.notice = None;
                        a.keep_themes();
                    }
                    Err(e) => a.problem(e),
                });
                redraw();
            }
        }
        WM_ENTERSIZEMOVE => drop(with(|a| a.sizing = true)),
        WM_ENDSESSION if wp != 0 => drop(with(|a| {
            a.settle();
            a.sessions.suspend();
        })),
        // The mini window has no title bar: anywhere that isn't a button drags it.
        WM_NCHITTEST if with(|a| a.mini) == Some(true) => {
            let mut p = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
            ScreenToClient(hwnd, &mut p);
            let at = (p.y as u16 as u32) << 16 | p.x as u16 as u32;
            return if with(|a| hit(&a.hits, at as LPARAM).is_some()) == Some(true) { HTCLIENT } else { HTCAPTION } as LRESULT;
        }
        WM_EXITSIZEMOVE if with(|a| a.mini) == Some(true) => {
            let mut r: RECT = zeroed();
            GetWindowRect(hwnd, &mut r);
            with(|a| {
                a.sizing = false;
                a.settings.mini_at = Some((r.left, r.top));
                a.settings.save();
            });
        }
        WM_EXITSIZEMOVE => {
            with(|a| a.sizing = false);
            redraw();
        }
        WM_GETMINMAXINFO if with(|a| a.mini) == Some(true) => {}
        WM_GETMINMAXINFO => {
            let k = GetDpiForWindow(hwnd) as f32 / 96.0;
            let m = &mut *(lp as *mut MINMAXINFO);
            m.ptMinTrackSize = POINT { x: (820.0 * k) as i32, y: (560.0 * k) as i32 };
        }
        WM_DPICHANGED => {
            with(|a| {
                a.scale = (wp & 0xffff) as f32 / 96.0;
                a.restyle();
            });
            let r = &*(lp as *const RECT);
            SetWindowPos(hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        WM_COPYDATA => {
            let c = &*(lp as *const COPYDATASTRUCT);
            if c.dwData == LINK_TAG && c.cbData < 32_000 && !c.lpData.is_null() {
                let s = String::from_utf8_lossy(std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize)).into_owned();
                if settings::valid_link(&s) {
                    send(Event::Link(s));
                    return 1;
                }
            }
        }
        WM_TRAY => match lp as u32 {
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => reveal(hwnd),
            WM_RBUTTONUP => tray_menu(hwnd),
            _ => {}
        },
        WM_CLOSE => {
            // Stay in the tray only while there is something to look after.
            if with(|a| a.idle()) == Some(true) {
                quit(hwnd);
            } else {
                ShowWindow(hwnd, SW_HIDE);
                set_visible(hwnd, false);
            }
        }
        WM_DESTROY => PostQuitMessage(0),
        m if m != 0 && m == TASKBAR_CREATED.load(std::sync::atomic::Ordering::Relaxed) => {
            with(|a| a.tray(NIM_ADD)); // Explorer restarted.
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}
/// Start again after leaving: 1 with the window, 2 in the tray.
static AGAIN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// GoulashStrap manages the same Roblox windows: with both open, one hides a client and the other brings it back.
const OTHER: &str = if cfg!(feature = "mock") { "GoulashStrapMockWindow" } else { "GoulashStrapWindow" };
const BOTH: &str = "GoulashStrap is open. Both apps control the same Roblox windows, so only one can be open at a time.";

pub fn other_open() -> bool {
    unsafe { !FindWindowW(wide(OTHER).as_ptr(), null()).is_null() }
}

/// Hands over to a LomaStrap that is already running.
unsafe fn forward(link: Option<&str>) -> bool {
    let h = FindWindowW(wide(CLASS).as_ptr(), null());
    if h.is_null() {
        return false;
    }
    match link {
        Some(l) => {
            let c = COPYDATASTRUCT { dwData: LINK_TAG, cbData: l.len() as u32, lpData: l.as_ptr() as _ };
            SendMessageW(h, WM_COPYDATA, 0, &c as *const _ as LPARAM);
        }
        None => {
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            AllowSetForegroundWindow(pid);
            PostMessageW(h, WM_REVEAL, 0, 0);
        }
    }
    true
}

fn main() {
    if setup::wanted() {
        return setup::run();
    }
    let first = std::env::args().nth(1).unwrap_or_default();
    if first == "--uninstall" {
        return setup::uninstall();
    }
    let link = Some(&first).filter(|a| settings::valid_link(a)).cloned();
    unsafe {
        // Windows starting us isn't the user asking for the window.
        if first == "--tray" && !FindWindowW(wide(CLASS).as_ptr(), null()).is_null() || forward(link.as_deref()) {
            return;
        }
        if other_open() {
            if first != "--tray" {
                let t = format!("{BOTH}\n\nRight-click GoulashStrap's icon by the clock, choose \"Show all and exit\", then open LomaStrap again. Roblox stays open.");
                MessageBoxW(null_mut(), wide(&t).as_ptr(), wide("LomaStrap").as_ptr(), MB_ICONINFORMATION | MB_SETFOREGROUND);
            }
            return;
        }
        report::watch_crashes();
        #[cfg(feature = "mock")]
        if std::env::var_os("LOMA_PANIC").is_some() {
            panic!("a test in {}", std::env::var("USERPROFILE").unwrap_or_default());
        }
        let known = Settings::exist();
        let updated = update::started();
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, zeroed());
        input.GdiplusVersion = 1;
        GdiplusStartup(&mut token, &input, null_mut());

        let inst = GetModuleHandleW(null());
        let icon = LoadIconW(inst, 1 as _);
        let class = wide(CLASS);
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = inst;
        wc.hIcon = icon;
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let k = GetDpiForSystem() as f32 / 96.0;
        let hwnd = CreateWindowExW(
            0, class.as_ptr(), wide("LomaStrap").as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT, CW_USEDEFAULT, (1000.0 * k) as i32, (680.0 * k) as i32, null_mut(), null_mut(), inst, null(),
        );
        WINDOW.store(hwnd as isize, std::sync::atomic::Ordering::Relaxed);
        util::watch_windows();
        TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), std::sync::atomic::Ordering::Relaxed);
        let pop_class = wide("LomaStrapPopup");
        wc.lpfnWndProc = Some(popup_proc);
        wc.lpszClassName = pop_class.as_ptr();
        RegisterClassW(&wc);
        peek::Peek::register_class(inst);
        toast::register_class(inst);
        let popup = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, pop_class.as_ptr(), null(), WS_POPUP, 0, 0, 10, 10, hwnd, null_mut(), inst, null());

        let (queue, rx) = mpsc::channel();
        std::thread::spawn(move || worker(rx));
        let themes = Themes::load();
        let theme = themes.resolve().0;
        let mut app = App {
            updates: Updates::new(), configs: config::Configs::load(), config_name: String::new(), drop_armed: None,
            #[cfg(feature = "dev")]
            dev: Publishing::new(),
            ask: None, soft: None, applied: Default::default(), reskinned: false,
            hwnd, settings: Settings::load(), page: Page::Dashboard, mini: false, full: None, list_scroll: 0, settings_scroll: 0, scroll_goal: 0, scrolled: None, settings_height: 0, selected: None,
            kill_armed: false, console: Console::default(), signed_in: Default::default(), names: HashMap::new(), games: HashMap::new(), labels: account::Labels::load(), labelling: String::new(), rejoins: Vec::new(), rejoin_ids: 0, history: Vec::new(), user: std::env::var("USERNAME").unwrap_or_default(), themes, theme, fonts: [null_mut(); 7], logo: null_mut(),
            index: Vec::new(), found: Vec::new(), seek: None, went: None, mouse: (0, 0), option: None,
            theme_name: String::new(), editing: None, edit: null_mut(), edit_brush: null_mut(), picker: None, turning: false, turn: None, resume: false, moved: None, unroll: None, peek: None, toasts: Default::default(), sessions: history::History::load(), span: 7, stats: Default::default(), stats_for: None, servers: Default::default(), webhook: discord::Webhook::load(), shooting: false, shot_at: None, copied: false, naming: false, flags: flags::FastFlags::load(), clear_armed: None, backdrop: None, unreadable: String::new(), sizing: false, buffer_shown: false, slide: None, buffer: None, popup, menu: None, closed: None, tip: "",
            popup_hits: Vec::new(), popup_hover: None, instances: Vec::new(), play_button: settings::play_button_is_ours(), at_start: false, problems: Default::default(), multi_ok: false, pending: 0,
            progress: None, notice: None, hover: None, hits: Vec::new(), scale: GetDpiForWindow(hwnd) as f32 / 96.0, visible: false,
            tracking: false, locks: Locks::default(), queue, icon,
        };
        if app.settings.is(Opt::StreamProof) && !app.stream_proof() {
            app.notice = Some(("Stream-proof isn't working: LomaStrap can show up in recordings.".into(), true));
        }
        setup::refresh();
        settings::repair_start();
        app.at_start = settings::starts_with_windows();
        const NOW: &str = env!("CARGO_PKG_VERSION");
        if updated.is_some() || known && (app.settings.seen.is_empty() || update::newer(NOW, &app.settings.seen)) {
            app.page = Page::News; // Counts as seen once the window is.
        } else if !known {
            app.settings.seen = NOW.into();
            app.settings.save();
        }
        if let Some(v) = updated {
            app.done(&format!("Updated to version {v}."));
        }
        if report::crashed() {
            app.problem("LomaStrap closed because of an error last time. Settings > Help has a report you can send.");
        }
        app.listen();
        fps::recover();
        flags::recover();
        app.applied = (app.settings.fps, app.own_flags());
        app.restyle();
        app.tray(NIM_ADD);
        APP.with(|a| *a.borrow_mut() = Some(app));
        with(App::tick);
        match link {
            // From the website: go straight to work, no window in the way.
            Some(l) => send(Event::Link(l)),
            None if first == "--tray" => {}
            None => reveal(hwnd),
        }
        let mut m = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            if m.message == WM_KEYDOWN && m.wParam == b'F' as usize && GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_MENU as i32) >= 0 {
                if with(|a| a.editing == Some(Field::Search)) != Some(true) {
                    end_edit(hwnd, true);
                    with(|a| a.act(Action::Edit(Field::Search)));
                    InvalidateRect(hwnd, null(), 0);
                }
                continue;
            }
            if m.message == WM_KEYDOWN && m.hwnd != hwnd {
                if search_key(hwnd, m.wParam) {
                    InvalidateRect(hwnd, null(), 0);
                    continue;
                }
                // Enter keeps a text box's contents (it's a new line in CSS), Escape drops them.
                let css = with(|a| a.editing.is_some_and(Field::long)) == Some(true);
                if m.wParam == VK_ESCAPE as usize || m.wParam == VK_RETURN as usize && !css {
                    end_edit(hwnd, m.wParam == VK_RETURN as usize);
                    continue;
                }
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        APP.with(|a| a.borrow_mut().take());
        fps::restore();
        flags::restore();
        let again = AGAIN.load(std::sync::atomic::Ordering::Relaxed);
        if let (1.., Ok(exe)) = (again, std::env::current_exe()) {
            let _ = Command::new(exe).args((again == 2).then_some("--tray")).spawn();
        }
    }
}
