//! Installing and removing: the exe is its own installer. Per user, so Windows never asks for an administrator.
use crate::{fps, flags, settings::{self, Settings}, theme, ui::gdi, util::{data_dir, local_appdata, wide}};
use std::{
    cell::RefCell, ffi::c_void, fs, mem::{size_of, zeroed}, os::windows::{ffi::{OsStrExt, OsStringExt}, process::CommandExt}, path::{Path, PathBuf},
    process::Command, ptr::{null, null_mut}, sync::Mutex, time::{Duration, Instant},
};
use windows_sys::{core::GUID, Win32::{
    Foundation::*, Graphics::{Dwm::*, Gdi::*, GdiPlus::{FillModeAlternate, FlushIntentionSync, GdipAddPathArc, GdipClosePathFigure, GdipCreateFromHDC, GdipCreatePath, GdipCreatePen1, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath, GdipDeletePen, GdipDrawLine, GdipDrawPath, GdipFillPath, GdipFlush, GdipSetSmoothingMode, GdiplusStartup, GdiplusStartupInput, GpGraphics, SmoothingModeAntiAlias, UnitPixel}}, Storage::FileSystem::*, System::{Com::*, LibraryLoader::GetModuleHandleW, Registry::*, Threading::*},
    UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
}};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const EXE: &str = "LomaStrap.exe";
const OLD: &str = "LomaStrap.old.exe";
const TEMP: &str = "LomaStrap.new.exe";
/// The second name is for when the first is taken by a shortcut that isn't ours.
const LINKS: [&str; 2] = ["LomaStrap.lnk", "LomaStrap (installed).lnk"];
/// Everything LomaStrap writes in its data folder under a fixed name. Not `publisher.bin`: without that key
/// nobody could ever publish an update again. Not the `.restore` notes: those go once Roblox's files are back.
const SETTINGS: [&str; 13] = [
    "settings.txt", "themes.json", "labels.json", "discord.bin", "flags.json", "history.json", "history.json.tmp", "own-fps.txt",
    "configs.json", "configs.json.tmp", "updates.json", "crash.txt", "last-crash.txt",
];
const NOTES: [&str; 2] = ["roblox-settings.restore", "roblox-flags.restore"];

/// Where everything goes, so tests can use a folder of their own.
#[derive(Clone)]
struct Paths {
    program: PathBuf,
    start_menu: PathBuf,
    desktop: PathBuf,
    data: PathBuf,
    /// Uninstall entry, under HKEY_CURRENT_USER.
    key: String,
}

const UNINSTALL: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\";

impl Paths {
    #[cfg(not(feature = "mock"))]
    fn here() -> Result<Self, String> {
        // Asked from Windows: the desktop may have been moved to OneDrive.
        let known = |id: &GUID| unsafe {
            let mut p = null_mut();
            let ok = SHGetKnownFolderPath(id, 0, null_mut(), &mut p) == 0 && !p.is_null();
            let path = ok.then(|| from_wide(std::slice::from_raw_parts(p, (0..).take_while(|i| *p.add(*i) != 0).count())));
            CoTaskMemFree(p as _);
            path.ok_or("Windows didn't say where your desktop and Start menu are.")
        };
        Ok(Self { program: folder(), start_menu: known(&FOLDERID_Programs)?, desktop: known(&FOLDERID_Desktop)?, data: data_dir(), key: format!("{UNINSTALL}LomaStrap") })
    }

    /// Never the real places, even if the test forgot to say where.
    #[cfg(feature = "mock")]
    fn here() -> Result<Self, String> {
        let d = std::env::var_os("LOMA_MOCK_DIR").map(PathBuf::from).ok_or("LOMA_MOCK_DIR isn't set.")?;
        Ok(Self { program: folder(), start_menu: d.join("Start Menu"), desktop: d.join("Desktop"), data: data_dir(), key: format!("{UNINSTALL}LomaStrapMock") })
    }

    fn exe(&self) -> PathBuf {
        self.program.join(EXE)
    }
}

fn folder() -> PathBuf {
    if cfg!(feature = "mock") { data_dir() } else { local_appdata() }.join("Programs").join("LomaStrap")
}

pub fn installed_exe() -> PathBuf {
    folder().join(EXE)
}

fn has_arg(a: &str) -> bool {
    std::env::args_os().skip(1).any(|x| x == a)
}

/// True for the downloaded installer, whatever number the browser put in its name.
pub fn wanted() -> bool {
    std::env::args_os().nth(1).is_some_and(|a| a == "--install")
        || std::env::current_exe().is_ok_and(|p| p.file_name().is_some_and(|n| is_setup(&n.to_string_lossy())))
}

fn is_setup(name: &str) -> bool {
    name.to_lowercase().contains("setup")
}

/// After an update, Windows' app list should show the new version.
pub fn refresh() {
    let (Ok(p), Ok(me)) = (Paths::here(), std::env::current_exe()) else { return };
    if same(&me, &installed_exe()) && reg_text(&p.key, "DisplayVersion").is_some_and(|v| v != VERSION) {
        let _ = register(&p, VERSION);
    }
}

fn from_wide(w: &[u16]) -> PathBuf {
    std::ffi::OsString::from_wide(w).into()
}

fn path_wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn same(a: &Path, b: &Path) -> bool {
    let full = |p: &Path| fs::canonicalize(p).unwrap_or(p.into()).to_string_lossy().trim_start_matches("\\\\?\\").to_lowercase();
    full(a) == full(b)
}

/// Virus scanners hold on to fresh files for a moment.
fn remove(p: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::remove_file(p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) if tries < 10 => tries += 1,
            r => return r,
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

// ---- Versions

fn numbers(v: &str) -> [u64; 4] {
    let mut n = [0; 4];
    for (a, b) in n.iter_mut().zip(v.split('.')) {
        *a = b.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0);
    }
    n
}

fn newer(a: &str, b: &str) -> bool {
    numbers(a) > numbers(b)
}

/// The version stamped into an exe.
fn version_of(exe: &Path) -> Option<String> {
    let name = path_wide(exe);
    unsafe {
        let n = GetFileVersionInfoSizeW(name.as_ptr(), null_mut());
        let mut b = vec![0u8; n as usize];
        let (mut at, mut len) = (null_mut(), 0);
        if n == 0 || GetFileVersionInfoW(name.as_ptr(), 0, n, b.as_mut_ptr() as _) == 0 || VerQueryValueW(b.as_ptr() as _, wide("\\").as_ptr(), &mut at, &mut len) == 0 {
            return None;
        }
        if at.is_null() || (len as usize) < size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        let v = (at as *const VS_FIXEDFILEINFO).read_unaligned();
        Some(format!("{}.{}.{}", v.dwFileVersionMS >> 16, v.dwFileVersionMS & 0xffff, v.dwFileVersionLS >> 16))
    }
}

/// The version installed now, if any.
fn installed(p: &Paths) -> Option<String> {
    p.exe().exists().then(|| version_of(&p.exe()).or_else(|| reg_text(&p.key, "DisplayVersion")).unwrap_or_default())
}

// ---- Registry

fn reg_text(key: &str, name: &str) -> Option<String> {
    let (mut b, mut n) = ([0u16; 2048], 4096u32);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, null_mut(), b.as_mut_ptr() as _, &mut n) };
    (r == 0).then(|| String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]))
}

/// The entry in Windows' list of installed apps.
fn register(p: &Paths, version: &str) -> Result<(), String> {
    let key = wide(&p.key);
    let set = |name: &str, kind: u32, data: *const c_void, n: usize| match unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), wide(name).as_ptr(), kind, data, n as u32) } {
        0 => Ok(()),
        e => Err(format!("Couldn't add LomaStrap to Windows' list of apps (error {e}).")),
    };
    let exe = p.exe().display().to_string();
    for (name, v) in [
        ("DisplayName", "LomaStrap".into()),
        ("DisplayVersion", version.to_string()),
        ("Publisher", "LomaStrap".into()),
        ("DisplayIcon", exe.clone()),
        ("InstallLocation", p.program.display().to_string()),
        ("UninstallString", format!("\"{exe}\" --uninstall")),
        ("QuietUninstallString", format!("\"{exe}\" --uninstall --quiet")),
    ] {
        let v = wide(&v);
        set(name, REG_SZ, v.as_ptr() as _, v.len() * 2)?;
    }
    let kb = fs::metadata(p.exe()).map_or(0, |m| m.len().div_ceil(1024) as u32);
    for (name, v) in [("EstimatedSize", kb), ("NoModify", 1), ("NoRepair", 1)] {
        set(name, REG_DWORD, &v as *const u32 as _, 4)?;
    }
    Ok(())
}

fn unregister(p: &Paths) -> Result<(), String> {
    match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(&p.key).as_ptr()) } {
        0 | ERROR_FILE_NOT_FOUND => Ok(()),
        e => Err(format!("Couldn't take LomaStrap off Windows' list of apps (error {e}).")),
    }
}

// ---- Shortcuts. windows-sys has no COM interfaces, so methods are called by their place in the vtable.

const ISHELLLINK: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const IPERSISTFILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);

type Raw = *mut c_void;
/// The start of IShellLinkW, up to the last method used.
#[repr(C)]
struct LinkTable {
    query: unsafe extern "system" fn(Raw, *const GUID, *mut Raw) -> i32,
    add_ref: usize,
    release: unsafe extern "system" fn(Raw) -> u32,
    get_path: unsafe extern "system" fn(Raw, *mut u16, i32, *mut c_void, u32) -> i32,
    id_list: [usize; 2],
    get_description: usize,
    set_description: unsafe extern "system" fn(Raw, *const u16) -> i32,
    get_folder: usize,
    set_folder: unsafe extern "system" fn(Raw, *const u16) -> i32,
    arguments_hotkey_show: [usize; 6],
    get_icon: usize,
    set_icon: unsafe extern "system" fn(Raw, *const u16, i32) -> i32,
    set_relative: usize,
    resolve: usize,
    set_path: unsafe extern "system" fn(Raw, *const u16) -> i32,
}
#[repr(C)]
struct FileTable {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(Raw) -> u32,
    class_id: usize,
    is_dirty: usize,
    load: unsafe extern "system" fn(Raw, *const u16, u32) -> i32,
    save: unsafe extern "system" fn(Raw, *const u16, i32) -> i32,
}

/// Runs `f` with a fresh shell link and its file half. Errors are HRESULTs.
unsafe fn with_link(f: impl FnOnce(Raw, &LinkTable, Raw, &FileTable) -> i32) -> Result<(), i32> {
    let com = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
    let (mut link, mut file): (Raw, Raw) = (null_mut(), null_mut());
    let mut r = CoCreateInstance(&ShellLink, null_mut(), CLSCTX_INPROC_SERVER, &ISHELLLINK, &mut link);
    if r >= 0 {
        let t = &**(link as *const *const LinkTable);
        r = (t.query)(link, &IPERSISTFILE, &mut file);
        if r >= 0 {
            let ft = &**(file as *const *const FileTable);
            r = f(link, t, file, ft);
            (ft.release)(file);
        }
        (t.release)(link);
    }
    if com >= 0 {
        CoUninitialize();
    }
    if r >= 0 { Ok(()) } else { Err(r) }
}

fn make_link(at: &Path, exe: &Path) -> Result<(), String> {
    let (at_w, exe_w) = (path_wide(at), path_wide(exe));
    let dir = path_wide(exe.parent().unwrap_or(exe));
    let about = wide("Launch Roblox with LomaStrap");
    unsafe {
        with_link(|l, t, f, ft| {
            for r in [(t.set_path)(l, exe_w.as_ptr()), (t.set_folder)(l, dir.as_ptr()), (t.set_description)(l, about.as_ptr()), (t.set_icon)(l, exe_w.as_ptr(), 0)] {
                if r < 0 {
                    return r;
                }
            }
            (ft.save)(f, at_w.as_ptr(), 1)
        })
    }
    .map_err(|e| format!("Couldn't make the shortcut {} (error {e:#x}).", at.display()))
}

/// What a shortcut opens.
fn link_target(at: &Path) -> Option<PathBuf> {
    let (at, mut b) = (path_wide(at), [0u16; 1024]);
    unsafe {
        with_link(|l, t, f, ft| match (ft.load)(f, at.as_ptr(), 0) {
            r if r < 0 => r,
            _ => (t.get_path)(l, b.as_mut_ptr(), b.len() as i32, null_mut(), 0),
        })
    }
    .ok()?;
    let n = b.iter().position(|c| *c == 0).filter(|n| *n > 0)?;
    Some(from_wide(&b[..n]))
}

/// Our shortcuts in a folder: the ones that open the installed copy.
fn our_links<'a>(dir: &'a Path, exe: &'a Path) -> impl Iterator<Item = PathBuf> + 'a {
    LINKS.iter().map(|n| dir.join(n)).filter(|l| l.exists() && link_target(l).is_some_and(|t| same(&t, exe)))
}

// ---- Installing

type Undo = Vec<Box<dyn FnOnce()>>;

/// All or nothing: whatever was done before a failure is taken back.
fn install(p: &Paths, from: &Path, version: &str, desktop: bool) -> Result<(), String> {
    let mut undo: Undo = Vec::new();
    if let Err(e) = install_steps(p, from, version, desktop, &mut undo) {
        while let Some(f) = undo.pop() {
            f();
        }
        return Err(e);
    }
    let _ = remove(&p.program.join(OLD));
    if !desktop {
        our_links(&p.desktop, &p.exe()).for_each(|l| drop(fs::remove_file(l)));
    }
    Ok(())
}

fn install_steps(p: &Paths, from: &Path, version: &str, desktop: bool, undo: &mut Undo) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("Couldn't put LomaStrap in {}: {e}", p.program.display());
    let (exe, temp, old) = (p.exe(), p.program.join(TEMP), p.program.join(OLD));
    let had = installed(p);
    if !same(from, &exe) {
        if !p.program.exists() {
            let d = p.program.clone();
            undo.push(Box::new(move || drop(fs::remove_dir(d))));
        }
        fs::create_dir_all(&p.program).map_err(fail)?;
        let t = temp.clone();
        undo.push(Box::new(move || drop(remove(&t))));
        fs::copy(from, &temp).map_err(fail)?;
        // The "came from the internet" mark comes along; the user already agreed to run this very file.
        let mut mark = temp.clone().into_os_string();
        mark.push(":Zone.Identifier");
        let _ = fs::remove_file(mark);
        if had.is_some() {
            remove(&old).and_then(|_| fs::rename(&exe, &old)).map_err(fail)?;
            let (o, e) = (old.clone(), exe.clone());
            undo.push(Box::new(move || drop(fs::rename(o, e))));
        }
        fs::rename(&temp, &exe).map_err(fail)?;
        let e = exe.clone();
        undo.push(Box::new(move || drop(remove(&e))));
    }
    add_link(&p.start_menu, &exe, undo)?;
    if desktop {
        add_link(&p.desktop, &exe, undo)?;
    }
    let (q, before) = (p.clone(), reg_text(&p.key, "DisplayVersion"));
    undo.push(Box::new(move || drop(before.map_or_else(|| unregister(&q), |v| register(&q, &v)))));
    register(p, version)
}

fn add_link(dir: &Path, exe: &Path, undo: &mut Undo) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Couldn't open {}: {e}", dir.display()))?;
    let at = our_links(dir, exe).next().or_else(|| LINKS.iter().map(|n| dir.join(n)).find(|l| !l.exists()));
    let at = at.ok_or_else(|| format!("There's already another LomaStrap shortcut in {}. Rename it and try again.", dir.display()))?;
    let (was, l) = (fs::read(&at).ok(), at.clone());
    undo.push(Box::new(move || drop(match was {
        Some(b) => fs::write(l, b),
        None => remove(&l),
    })));
    make_link(&at, exe)
}

/// Asks a running LomaStrap to close. Never forces it: it may be holding Roblox's files or hidden clients.
fn close_app(patience: Duration, again: &str) -> Result<(), String> {
    let (class, until) = (wide(crate::CLASS), Instant::now() + patience);
    unsafe {
        loop {
            let h = FindWindowW(class.as_ptr(), null());
            if h.is_null() {
                return Ok(());
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            PostMessageW(h, WM_CLOSE, 0, 0);
            // The window goes first, then it puts Roblox's files back, then it ends.
            let gone = || IsWindow(h) == 0 && (process.is_null() || WaitForSingleObject(process, 0) == WAIT_OBJECT_0);
            while !gone() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
            let done = gone();
            if !process.is_null() {
                CloseHandle(process);
            }
            if !done {
                return Err(format!("LomaStrap is still running, probably because Roblox is open. Right-click its icon next to the clock (it may be behind the ^ arrow), choose \"Exit\" or \"Show all and exit\", then {again}."));
            }
        }
    }
}

// ---- Removing

/// Takes away the program and, if asked, its settings. Gives back a running exe that still has to be deleted.
fn uninstall_files(p: &Paths, me: &Path, with_settings: bool) -> Result<Option<PathBuf>, String> {
    let fail = |f: &Path, e: std::io::Error| format!("Couldn't delete {}: {e}", f.display());
    let exe = p.exe();
    for l in our_links(&p.start_menu, &exe).chain(our_links(&p.desktop, &exe)).collect::<Vec<_>>() {
        remove(&l).map_err(|e| fail(&l, e))?;
    }
    let mut left = None;
    for f in [p.data.join(EXE), p.data.join(OLD), p.program.join(OLD), p.program.join(TEMP), exe.clone()] {
        if !f.exists() {
            continue;
        }
        if same(&f, me) {
            // Windows won't delete a running exe, but it can be moved out of the way.
            let away = std::env::temp_dir().join(format!("LomaStrap-removed-{}.exe", std::process::id()));
            left = Some(if fs::rename(&f, &away).is_ok() { away } else { f });
        } else {
            remove(&f).map_err(|e| fail(&f, e))?;
        }
    }
    unregister(p)?;
    if with_settings {
        delete_settings(&p.data);
    }
    // Both only go if they're empty.
    let _ = fs::remove_dir(&p.program);
    let _ = fs::remove_dir(&p.data);
    Ok(left)
}

/// Only files we made ourselves: Roblox's versions and whatever else is in there stay.
fn delete_settings(data: &Path) {
    for f in SETTINGS {
        let _ = remove(&data.join(f));
    }
    for e in fs::read_dir(data).into_iter().flatten().flatten() {
        if e.file_name().to_str().is_some_and(|n| is_picture(n) || n.starts_with("configs.broken-")) && e.file_type().is_ok_and(|t| t.is_file()) {
            let _ = remove(&e.path());
        }
    }
    // Downloads of the updater.
    let updates = data.join("updates");
    for e in fs::read_dir(&updates).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if n.starts_with("lomastrap") {
            let _ = remove(&e.path());
        }
    }
    let _ = fs::remove_dir(updates);
}

/// Our copy of a background picture: `background-<digits>.<ext>`.
fn is_picture(name: &str) -> bool {
    name.strip_prefix("background-").and_then(|n| n.split_once('.')).is_some_and(|(n, e)| {
        !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && ["jpg", "png", "gif", "bmp", "tmp"].contains(&e)
    })
}

/// Everything but the window. `anyway` goes on even if Roblox's own files can't be put back.
fn uninstall_all(p: &Paths, with_settings: bool, anyway: bool, status: &dyn Fn(&str)) -> Result<Option<PathBuf>, String> {
    // A folder that's someone's current one can't be deleted.
    let _ = std::env::set_current_dir(std::env::temp_dir());
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    status("Closing LomaStrap...");
    close_app(Duration::from_secs(10), "press Uninstall again")?;
    status("Removing LomaStrap...");
    fps::recover();
    flags::recover();
    if !anyway && NOTES.iter().any(|n| p.data.join(n).exists()) {
        return Err("Couldn't put back Roblox's own settings yet. Close Roblox, then press Uninstall again. If that doesn't help, the next press goes on without it.".into());
    }
    let mut s = Settings::load();
    fps::undo_saved(s.fps);
    // The test build shares the real registry, so it leaves the website alone.
    if !cfg!(feature = "mock") && settings::play_button_is_ours() {
        s.set_play_button(false)?;
    }
    settings::forget_start(&p.exe());
    uninstall_files(p, &me, with_settings)
}

/// A hidden command prompt that deletes the exe once we've ended, and the folder if that leaves it empty.
fn delete_later(exe: &Path, folder: &Path) {
    let system = std::env::var_os("SystemRoot").map_or("C:\\Windows".into(), PathBuf::from).join("System32");
    let _ = Command::new(system.join("cmd.exe"))
        // Paths go in as variables, so no character in them can be taken for a command.
        .raw_arg("/d /v:off /c \"for /l %i in (1,1,60) do @if exist \"%GS_EXE%\" (del /f /q \"%GS_EXE%\" >nul 2>&1 & if exist \"%GS_EXE%\" \"%GS_PING%\" -n 2 127.0.0.1 >nul) & rd \"%GS_DIR%\" >nul 2>&1\"")
        .env("GS_EXE", exe).env("GS_DIR", folder).env("GS_PING", system.join("ping.exe"))
        .current_dir(system)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// What stays behind, for the last message.
fn kept(p: &Paths) -> String {
    let mut t = String::from("LomaStrap was removed.");
    if fs::read_dir(p.data.join("Versions")).is_ok_and(|mut d| d.next().is_some()) {
        t += &format!(" The Roblox versions it downloaded are still in {}. You can delete that folder yourself.", p.data.join("Versions").display());
    }
    if p.data.join("publisher.bin").exists() {
        t += " Your publishing key was kept.";
    }
    t
}

// ---- Entry points

/// For --quiet: no window, the result is the exit code.
fn quietly(r: Result<(), String>) {
    if let Err(e) = r {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "{e}");
        std::process::exit(1);
    }
}

pub fn run() {
    if !has_arg("--quiet") {
        return show(Kind::Install);
    }
    quietly((|| {
        let (p, me) = (Paths::here()?, std::env::current_exe().map_err(|e| e.to_string())?);
        if let Some(v) = installed(&p).filter(|v| newer(v, VERSION)) {
            return Err(format!("The newer version {v} is already installed."));
        }
        let desktop = wants_desktop(&p);
        close_app(Duration::from_secs(10), "try again")?;
        install(&p, &me, VERSION, desktop)
    })());
}

pub fn uninstall() {
    if !has_arg("--quiet") {
        return show(Kind::Uninstall);
    }
    quietly((|| {
        let p = Paths::here()?;
        if let Some(exe) = uninstall_all(&p, false, true, &|_| ())? {
            delete_later(&exe, &p.program);
        }
        Ok(())
    })());
}

/// On the first time; later, whatever the user has made of it.
fn wants_desktop(p: &Paths) -> bool {
    !p.exe().exists() || our_links(&p.desktop, &p.exe()).next().is_some()
}

// ---- The window

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Install,
    Uninstall,
}
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Ready,
    Busy,
    Done,
}

const CLASS: &str = if cfg!(feature = "mock") { "LomaStrapMockSetup" } else { "LomaStrapSetup" };
const WM_STATUS: u32 = WM_APP + 1;
const WM_RESULT: u32 = WM_APP + 2;
const CHECK: usize = 100;
const GO: usize = 1; // IDOK
const CANCEL: usize = 2; // IDCANCEL
const SIZE_AT_96: (i32, i32) = (440, 300);
const C: [u32; theme::N] = theme::BUILTIN[0].1;

struct Window {
    hwnd: HWND,
    kind: Kind,
    phase: Phase,
    paths: Paths,
    /// The version installed now.
    has: Option<String>,
    text: String,
    bad: bool,
    checked: bool,
    /// Roblox's files couldn't be put back last time; the next press goes on.
    warned: bool,
    k: f32,
    fonts: [HFONT; 3],
    logo: HICON,
    /// Check, go, cancel.
    buttons: [HWND; 3],
    hover: HWND,
}
thread_local!(static WINDOW: RefCell<Option<Window>> = const { RefCell::new(None) });
/// From the thread that does the work.
static STATUS: Mutex<String> = Mutex::new(String::new());
static RESULT: Mutex<Option<Result<Option<PathBuf>, String>>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Window) -> R) -> Option<R> {
    WINDOW.with(|w| w.try_borrow_mut().ok()?.as_mut().map(f))
}

impl Window {
    fn px(&self, v: i32) -> i32 {
        (v as f32 * self.k).round() as i32
    }

    fn rect(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT { left: self.px(x), top: self.px(y), right: self.px(x + w), bottom: self.px(y + h) }
    }

    fn label(&self, id: usize) -> &'static str {
        match (id, self.kind) {
            (CHECK, Kind::Install) => "Add a desktop shortcut",
            (CHECK, Kind::Uninstall) => "Also delete my settings, themes and history",
            (GO, Kind::Install) => if self.has.is_some() { "Update" } else { "Install" },
            (GO, Kind::Uninstall) => "Uninstall",
            _ => if self.phase == Phase::Done { "Close" } else { "Cancel" },
        }
    }

    fn restyle(&mut self) {
        unsafe {
            let font = |px: f32, w: i32| CreateFontW(-(px * self.k) as i32, 0, 0, 0, w, 0, 0, 0, DEFAULT_CHARSET as _, 0, 0, CLEARTYPE_QUALITY as _, 0, wide("Segoe UI").as_ptr());
            let new = [font(14.0, 400), font(14.0, 600), font(24.0, 600)];
            for f in std::mem::replace(&mut self.fonts, new) {
                DeleteObject(f as _);
            }
            let n = self.px(64);
            DestroyIcon(std::mem::replace(&mut self.logo, LoadImageW(GetModuleHandleW(null()), 2 as _, IMAGE_ICON, n, n, 0)));
        }
    }

    /// Where the check box and the two buttons go.
    fn places(&self) -> [RECT; 3] {
        [self.rect(24, 202, 392, 28), self.rect(216, 248, 96, 32), self.rect(320, 248, 96, 32)]
    }
}

fn shape(g: *mut GpGraphics, r: RECT, radius: f32, fill: Option<u32>, line: Option<(u32, f32)>) {
    unsafe {
        let mut path = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        let e = line.map_or(0.0, |l| l.1 / 2.0);
        let (x, y, w, h) = (r.left as f32 + e, r.top as f32 + e, (r.right - r.left) as f32 - e * 2.0, (r.bottom - r.top) as f32 - e * 2.0);
        let d = (radius * 2.0).max(1.0);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        if let Some(c) = fill {
            let mut b = null_mut();
            GdipCreateSolidFill(c, &mut b);
            GdipFillPath(g, b as _, path);
            GdipDeleteBrush(b as _);
        }
        if let Some((c, w)) = line {
            let mut p = null_mut();
            GdipCreatePen1(c, w, UnitPixel, &mut p);
            GdipDrawPath(g, p, path);
            GdipDeletePen(p);
        }
        GdipDeletePath(path);
    }
}

fn text(dc: HDC, t: &str, mut r: RECT, font: HFONT, c: u32, flags: u32) {
    let w: Vec<u16> = t.encode_utf16().collect();
    if w.is_empty() {
        return; // Windows may read past an empty string.
    }
    unsafe {
        SelectObject(dc, font as _);
        SetBkMode(dc, TRANSPARENT as _);
        SetTextColor(dc, gdi(c));
        DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut r, flags | DT_NOPREFIX);
    }
}

/// Draws off screen first, so nothing flickers.
unsafe fn buffered(dc: HDC, r: RECT, draw: impl FnOnce(HDC, *mut GpGraphics)) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, w, h);
    let old = SelectObject(mem, bmp as _);
    let brush = CreateSolidBrush(gdi(C[theme::APP]));
    FillRect(mem, &RECT { left: 0, top: 0, right: w, bottom: h }, brush);
    DeleteObject(brush as _);
    let mut g = null_mut();
    GdipCreateFromHDC(mem, &mut g);
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    draw(mem, g);
    GdipDeleteGraphics(g);
    BitBlt(dc, r.left, r.top, w, h, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    DeleteObject(bmp as _);
    DeleteDC(mem);
}

fn paint(w: &Window, dc: HDC) {
    let mut r = unsafe { zeroed() };
    unsafe {
        GetClientRect(w.hwnd, &mut r);
        buffered(dc, r, |dc, _| {
            DrawIconEx(dc, w.px(24), w.px(22), w.logo, w.px(64), w.px(64), 0, null_mut(), DI_NORMAL);
            text(dc, "LomaStrap", w.rect(104, 24, 312, 34), w.fonts[2], C[theme::TEXT], DT_SINGLELINE | DT_VCENTER);
            text(dc, &format!("Version {VERSION}"), w.rect(104, 58, 312, 22), w.fonts[0], C[theme::MUTED], DT_SINGLELINE | DT_VCENTER);
            text(dc, &w.text, w.rect(24, 102, 392, 98), w.fonts[0], C[if w.bad { theme::DANGER } else { theme::TEXT }], DT_WORDBREAK | DT_END_ELLIPSIS | DT_EDITCONTROL);
        });
    }
}

fn paint_button(w: &Window, d: &DRAWITEMSTRUCT) {
    let id = d.CtlID as usize;
    let r = RECT { left: 0, top: 0, right: d.rcItem.right - d.rcItem.left, bottom: d.rcItem.bottom - d.rcItem.top };
    let (focus, down, hot) = (d.itemState & ODS_FOCUS != 0 && d.itemState & ODS_NOFOCUSRECT == 0, d.itemState & ODS_SELECTED != 0, w.hover == d.hwndItem);
    let busy = w.phase == Phase::Busy;
    let ink = if busy { C[theme::FAINT] } else { C[theme::TEXT] };
    let tint = if down { Some(C[theme::ACTIVE]) } else if hot && !busy { Some(C[theme::HOVER]) } else { None };
    let k = w.k;
    unsafe {
        buffered(d.hDC, d.rcItem, |dc, g| {
            if id == CHECK {
                let s = w.px(18);
                let y = (r.bottom - s) / 2;
                let b = RECT { left: w.px(2), top: y, right: w.px(2) + s, bottom: y + s };
                let on = w.checked;
                shape(g, b, 4.0 * k, Some(if on && !busy { C[theme::ACCENT] } else { C[theme::INPUT] }), (!on || busy).then_some((C[theme::STRONG], 1.0)));
                if let Some(t) = tint {
                    shape(g, b, 4.0 * k, Some(t), None);
                }
                if on {
                    let mut p = null_mut();
                    GdipCreatePen1(if busy { ink } else { C[theme::ON_ACCENT] }, 2.0 * k, UnitPixel, &mut p);
                    let at = |x: f32, y: f32| (b.left as f32 + x * k, b.top as f32 + y * k);
                    for (a, z) in [(at(4.5, 9.5), at(7.8, 12.8)), (at(7.8, 12.8), at(13.8, 5.8))] {
                        GdipDrawLine(g, p, a.0, a.1, z.0, z.1);
                    }
                    GdipDeletePen(p);
                }
                if focus {
                    shape(g, r, 6.0 * k, None, Some((C[theme::ACCENT], k.max(1.0))));
                }
                GdipFlush(g, FlushIntentionSync);
                text(dc, w.label(id), RECT { left: w.px(30), ..r }, w.fonts[0], ink, DT_SINGLELINE | DT_VCENTER);
                return;
            }
            // The ring sits outside the button, so it shows on the light one too.
            let gap = w.px(3);
            let b = RECT { left: gap, top: gap, right: r.right - gap, bottom: r.bottom - gap };
            let main = id == GO && !busy;
            shape(g, b, 6.0 * k, Some(if main { C[theme::ACCENT] } else { C[theme::INPUT] }), (!main).then_some((C[theme::STRONG], 1.0)));
            if let Some(t) = tint {
                shape(g, b, 6.0 * k, Some(if main { t & 0xff_ffff | 0x40 << 24 } else { t }), None);
            }
            if focus {
                shape(g, r, 8.0 * k, None, Some((C[theme::TEXT], 1.5 * k)));
            }
            GdipFlush(g, FlushIntentionSync);
            text(dc, w.label(id), b, w.fonts[1], if main { C[theme::ON_ACCENT] } else { ink }, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
        });
    }
}

/// Buttons are bigger than they look by the focus ring's room.
fn place_buttons() {
    let Some((buttons, places, gap)) = with(|w| (w.buttons, w.places(), w.px(3))) else { return };
    for (i, (b, r)) in buttons.iter().zip(places).enumerate() {
        let g = if i == 0 { 0 } else { gap };
        unsafe { SetWindowPos(*b, null_mut(), r.left - g, r.top - g, r.right - r.left + g * 2, r.bottom - r.top + g * 2, SWP_NOZORDER | SWP_NOACTIVATE) };
    }
}

fn redraw() {
    // Copied out first: Windows calls back into us.
    let Some((hwnd, buttons, labels)) = with(|w| (w.hwnd, w.buttons, [CHECK, GO, CANCEL].map(|i| w.label(i)))) else { return };
    unsafe {
        for (b, l) in buttons.iter().zip(labels) {
            SetWindowTextW(*b, wide(l).as_ptr()); // Not seen, but screen readers say it.
        }
        RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
}

fn press(id: usize) {
    let Some((hwnd, phase, kind, has)) = with(|w| (w.hwnd, w.phase, w.kind, w.has.clone())) else { return };
    match (id, phase) {
        (_, Phase::Busy) => {}
        (CANCEL, _) | (GO, Phase::Done) => unsafe {
            DestroyWindow(hwnd);
        },
        (CHECK, Phase::Ready) => {
            with(|w| w.checked ^= true);
            redraw();
        }
        (GO, Phase::Ready) => {
            if let Some(v) = has.filter(|v| kind == Kind::Install && newer(v, VERSION)) {
                let ask = format!("You have the newer version {v}. Replace it with the older version {VERSION}?");
                if unsafe { MessageBoxW(hwnd, wide(&ask).as_ptr(), wide("LomaStrap").as_ptr(), MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING) } != IDYES {
                    return;
                }
            }
            let Some((p, checked, warned)) = with(|w| {
                (w.phase, w.bad) = (Phase::Busy, false);
                (w.paths.clone(), w.checked, w.warned)
            }) else { return };
            let to = hwnd as isize;
            std::thread::spawn(move || {
                let status = |t: &str| {
                    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = t.into();
                    unsafe { PostMessageW(to as HWND, WM_STATUS, 0, 0) };
                };
                let r = match kind {
                    Kind::Install => work(&p, checked, &status).map(|_| None),
                    Kind::Uninstall => uninstall_all(&p, checked, warned, &status),
                };
                *RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                unsafe { PostMessageW(to as HWND, WM_RESULT, 0, 0) };
            });
            redraw();
        }
        _ => {}
    }
}

fn work(p: &Paths, desktop: bool, status: &dyn Fn(&str)) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    status("Closing LomaStrap...");
    close_app(Duration::from_secs(10), "try again here")?;
    status("Installing...");
    install(p, &me, VERSION, desktop)
}

/// The work is over: start the app, or say what happened.
fn finished(r: Result<Option<PathBuf>, String>) {
    let Some((hwnd, kind, p)) = with(|w| (w.hwnd, w.kind, w.paths.clone())) else { return };
    let end = |phase: Phase, text: String, bad: bool| {
        with(|w| (w.phase, w.text, w.bad, w.has) = (phase, text, bad, installed(&w.paths)));
        if phase == Phase::Done {
            if let Some(b) = with(|w| w.buttons) {
                unsafe {
                    SetFocus(b[2]);
                    ShowWindow(b[0], SW_HIDE);
                    ShowWindow(b[1], SW_HIDE);
                }
            }
        }
        redraw();
    };
    match (r, kind) {
        (Err(e), _) => {
            let notes = NOTES.iter().any(|n| p.data.join(n).exists());
            with(|w| w.warned = kind == Kind::Uninstall && notes);
            end(Phase::Ready, e, true)
        }
        (Ok(_), Kind::Install) => match Command::new(p.exe()).current_dir(&p.program).spawn() {
            Ok(c) => unsafe {
                AllowSetForegroundWindow(c.id());
                DestroyWindow(hwnd);
            },
            Err(e) => end(Phase::Done, format!("LomaStrap is installed, but it didn't start: {e}. Open it from the Start menu."), true),
        },
        (Ok(left), Kind::Uninstall) => {
            LEFT.with(|l| *l.borrow_mut() = left);
            end(Phase::Done, kept(&p), false)
        }
    }
}
// Our own exe, moved away; deleted when the window closes.
thread_local!(static LEFT: RefCell<Option<PathBuf>> = const { RefCell::new(None) });

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            with(|w| paint(w, dc));
            EndPaint(hwnd, &ps);
        }
        WM_PRINTCLIENT => drop(with(|w| paint(w, wp as HDC))),
        WM_ERASEBKGND => return 1,
        WM_DRAWITEM => {
            with(|w| paint_button(w, &*(lp as *const DRAWITEMSTRUCT)));
            return 1;
        }
        WM_COMMAND if (wp >> 16) as u32 == BN_CLICKED => press(wp & 0xffff),
        WM_STATUS => {
            let t = STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone();
            with(|w| if w.phase == Phase::Busy { w.text = t });
            redraw();
        }
        WM_RESULT => {
            let r = RESULT.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(r) = r {
                finished(r);
            }
        }
        WM_DPICHANGED => {
            with(|w| {
                w.k = (wp & 0xffff) as f32 / 96.0;
                w.restyle();
            });
            let r = &*(lp as *const RECT);
            SetWindowPos(hwnd, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            place_buttons();
            redraw();
        }
        // Halfway through is no place to stop.
        WM_CLOSE => press(CANCEL),
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

fn show(kind: Kind) {
    unsafe {
        let class = wide(CLASS);
        let other = FindWindowW(class.as_ptr(), null());
        if !other.is_null() {
            SetForegroundWindow(other);
            return;
        }
        let paths = match Paths::here() {
            Ok(p) => p,
            Err(e) => {
                MessageBoxW(null_mut(), wide(&e).as_ptr(), wide("LomaStrap").as_ptr(), MB_ICONERROR);
                return;
            }
        };
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, zeroed());
        input.GdiplusVersion = 1;
        GdiplusStartup(&mut token, &input, null_mut());

        let inst = GetModuleHandleW(null());
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = inst;
        wc.hIcon = LoadIconW(inst, 1 as _);
        wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);

        // In the middle of the screen the mouse is on.
        let mut at = zeroed();
        GetCursorPos(&mut at);
        let screen = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
        let mut m: MONITORINFO = zeroed();
        m.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(screen, &mut m);
        let (mut dpi, mut dpi_y) = (96, 96);
        GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let k = dpi as f32 / 96.0;
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let mut r = RECT { left: 0, top: 0, right: (SIZE_AT_96.0 as f32 * k) as i32, bottom: (SIZE_AT_96.1 as f32 * k) as i32 };
        AdjustWindowRectExForDpi(&mut r, style, 0, WS_EX_CONTROLPARENT, dpi);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let title = if kind == Kind::Install { "Install LomaStrap" } else { "Uninstall LomaStrap" };
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT, class.as_ptr(), wide(title).as_ptr(), style,
            (m.rcWork.left + m.rcWork.right - w) / 2, (m.rcWork.top + m.rcWork.bottom - h) / 2, w, h, null_mut(), null_mut(), inst, null(),
        );
        let set = |a: i32, v: u32| DwmSetWindowAttribute(hwnd, a as u32, &v as *const _ as _, 4);
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
        set(DWMWA_CAPTION_COLOR, gdi(C[theme::APP]));
        set(DWMWA_TEXT_COLOR, gdi(C[theme::TEXT]));

        let button = |id: usize| CreateWindowExW(0, wide("BUTTON").as_ptr(), null(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32, 0, 0, 10, 10, hwnd, id as _, inst, null());
        let buttons = [button(CHECK), button(GO), button(CANCEL)];
        let has = installed(&paths);
        let text = match (kind, has.as_deref()) {
            (Kind::Uninstall, _) => "This removes LomaStrap from this computer. Roblox itself stays, and the website's Play button goes back to the app that had it before.".into(),
            (_, None) => "Press Install to put LomaStrap on this computer. It's only for you and doesn't need an administrator.".into(),
            (_, Some("")) => "LomaStrap is already installed. Your settings stay as they are.".into(),
            (_, Some(v)) if newer(v, VERSION) => format!("You already have the newer version {v}. Updating would put this older one in its place."),
            (_, Some(v)) if newer(VERSION, v) => format!("This updates LomaStrap from version {v}. Your settings stay as they are."),
            _ => "This version is already installed. Press Update to put it in place again. Your settings stay as they are.".into(),
        };
        let checked = kind == Kind::Install && wants_desktop(&paths);
        let mut win = Window { hwnd, kind, phase: Phase::Ready, paths, has, text, bad: false, checked, warned: false, k, fonts: [null_mut(); 3], logo: null_mut(), buttons, hover: null_mut() };
        win.restyle();
        let folder = win.paths.program.clone();
        WINDOW.with(|x| *x.borrow_mut() = Some(win));
        place_buttons();
        redraw();
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        // Uninstalling shouldn't be one stray key away.
        SetFocus(buttons[if kind == Kind::Install { 1 } else { 2 }]);

        let mut m = zeroed();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            match m.message {
                WM_KEYDOWN if m.wParam == VK_ESCAPE as usize => {
                    press(CANCEL);
                    continue;
                }
                WM_KEYDOWN if m.wParam == VK_RETURN as usize => {
                    if m.lParam & 1 << 30 == 0 { // Not while it's held down.
                        press(if GetFocus() == buttons[2] { CANCEL } else { GO });
                    }
                    continue;
                }
                WM_MOUSEMOVE | WM_MOUSELEAVE => {
                    let over = if m.message == WM_MOUSEMOVE && buttons.contains(&m.hwnd) { m.hwnd } else { null_mut() };
                    if let Some(was) = with(|w| std::mem::replace(&mut w.hover, over)).filter(|was| *was != over) {
                        for b in [was, over].into_iter().filter(|b| !b.is_null()) {
                            InvalidateRect(b, null(), 0);
                        }
                        if !over.is_null() {
                            TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: over, dwHoverTime: 0 });
                        }
                    }
                }
                _ => {}
            }
            if IsDialogMessageW(hwnd, &m) == 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        if let Some(exe) = LEFT.with(|l| l.borrow_mut().take()) {
            delete_later(&exe, &folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sandbox that cleans up after itself, registry included.
    struct Box_(PathBuf, Paths);
    impl Box_ {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("loma-setup-é-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(d.join("data")).unwrap();
            let p = Paths { program: d.join("Programs\\LomaStrap"), start_menu: d.join("Start"), desktop: d.join("Desk top"), data: d.join("data"), key: format!("Software\\LomaStrapTest-{name}-{}", std::process::id()) };
            Self(d, p)
        }
        fn source(&self, bytes: &str) -> PathBuf {
            let f = self.0.join("LomaStrap-Setup (1).exe");
            fs::write(&f, bytes).unwrap();
            f
        }
    }
    impl Drop for Box_ {
        fn drop(&mut self) {
            let _ = unregister(&self.1);
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn names_and_versions() {
        for n in ["LomaStrap-Setup.exe", "LomaStrap-Setup (1).exe", "lomastrap-SETUP.exe"] {
            assert!(is_setup(n), "{n}");
        }
        assert!(!is_setup("LomaStrap.exe") && !is_setup("LomaStrap-Dev.exe"));
        assert!(newer("0.10.0", "0.9.9") && newer("1.0", "0.9.0") && !newer("0.9.0", "0.9.0") && !newer("0.9", "0.9.0") && !newer("", "0.0.1"));
        for n in ["background-1.jpg", "background-1700.tmp"] {
            assert!(is_picture(n), "{n}");
        }
        for n in ["background-.jpg", "background-mine.jpg", "background-1.exe", "background.jpg", "background-1.jpg.exe"] {
            assert!(!is_picture(n), "{n}");
        }
    }

    #[test]
    fn shortcut_round_trip() {
        let b = Box_::new("link");
        let (exe, at) = (b.source("x"), b.0.join("ünï.lnk"));
        make_link(&at, &exe).unwrap();
        assert!(same(&link_target(&at).unwrap(), &exe));
        fs::write(&at, "junk").unwrap();
        assert_eq!(link_target(&at), None);
        assert_eq!(link_target(&b.0.join("none.lnk")), None);
    }

    #[test]
    fn install_update_remove() {
        let b = Box_::new("all");
        let p = &b.1;
        let from = b.source("one");
        let mark = PathBuf::from(format!("{}:Zone.Identifier", from.display()));
        fs::write(&mark, "[ZoneTransfer]\r\nZoneId=3").unwrap();
        assert_eq!(installed(p), None);
        assert!(wants_desktop(p));
        install(p, &from, "0.9.0", true).unwrap();
        assert_eq!(fs::read(p.exe()).unwrap(), b"one");
        assert!(fs::read(format!("{}:Zone.Identifier", p.exe().display())).is_err(), "our copy isn't marked");
        assert!(fs::read(&mark).is_ok(), "the download keeps its mark");
        assert_eq!(our_links(&p.start_menu, &p.exe()).count() + our_links(&p.desktop, &p.exe()).count(), 2);
        assert_eq!(installed(p).as_deref(), Some("0.9.0"));
        assert_eq!(reg_text(&p.key, "UninstallString").unwrap(), format!("\"{}\" --uninstall", p.exe().display()));

        // Without the desktop box; nothing is left lying around.
        install(p, &b.source("two"), "0.9.1", false).unwrap();
        assert_eq!(fs::read(p.exe()).unwrap(), b"two");
        assert_eq!(fs::read_dir(&p.program).unwrap().count(), 1);
        assert!(!wants_desktop(p) && !p.desktop.join(LINKS[0]).exists());
        assert_eq!(installed(p).as_deref(), Some("0.9.1"));

        // Other people's things, and Roblox's.
        make_link(&p.desktop.join(LINKS[0]), &from).unwrap();
        fs::create_dir_all(p.data.join("Versions\\version-1")).unwrap();
        for f in ["mine.txt", "background-mine.jpg", "publisher.bin", "settings.txt", "background-12.png", EXE, NOTES[0]] {
            fs::write(p.data.join(f), "x").unwrap();
        }
        assert_eq!(uninstall_files(p, Path::new("elsewhere.exe"), false).unwrap(), None);
        assert!(!p.program.exists() && !p.data.join(EXE).exists() && p.data.join("settings.txt").exists());
        assert!(p.desktop.join(LINKS[0]).exists() && !p.start_menu.join(LINKS[0]).exists());
        assert_eq!(reg_text(&p.key, "DisplayName"), None);
        uninstall_files(p, Path::new("elsewhere.exe"), true).unwrap();
        let mut left: Vec<_> = fs::read_dir(&p.data).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["Versions", "background-mine.jpg", "mine.txt", "publisher.bin", NOTES[0]]);
    }

    #[test]
    fn failure_is_undone() {
        let mut b = Box_::new("undo");
        let from = b.source("new");
        // A file where the desktop folder should be: the last shortcut fails.
        fs::write(&b.1.desktop, "").unwrap();
        assert!(install(&b.1, &from, "0.9.1", true).is_err());
        assert!(!b.1.program.exists() && !b.1.start_menu.join(LINKS[0]).exists());
        assert_eq!(reg_text(&b.1.key, "DisplayName"), None);

        // Over an older version, which must come back.
        install(&b.1, &b.source("old"), "0.9.0", false).unwrap();
        assert!(install(&b.1, &b.source("new"), "0.9.1", true).is_err());
        assert_eq!(fs::read(b.1.exe()).unwrap(), b"old");
        assert_eq!(installed(&b.1).as_deref(), Some("0.9.0"));
        assert_eq!(our_links(&b.1.start_menu, &b.1.exe()).count(), 1);
        assert_eq!(fs::read_dir(&b.1.program).unwrap().count(), 1);

        // Someone else's shortcut keeps its name.
        b.1.desktop = b.0.join("Desk 2");
        fs::create_dir_all(&b.1.desktop).unwrap();
        make_link(&b.1.desktop.join(LINKS[0]), &from).unwrap();
        install(&b.1, &from, "0.9.1", true).unwrap();
        assert!(same(&link_target(&b.1.desktop.join(LINKS[0])).unwrap(), &from));
        assert!(b.1.desktop.join(LINKS[1]).exists());
    }

    #[test]
    fn running_exe_is_moved_away() {
        let b = Box_::new("self");
        install(&b.1, &b.source("x"), "0.9.0", false).unwrap();
        let away = uninstall_files(&b.1, &b.1.exe(), false).unwrap().unwrap();
        assert!(away.exists() && !b.1.program.exists());
        fs::remove_file(away).unwrap();
    }
}
