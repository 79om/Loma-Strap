//! Finds the current Roblox build, reusing an existing install or downloading it from Roblox's CDN.
use crate::{net, util::{data_dir, local_appdata}};
use std::{
    fs, path::{Component, Path, PathBuf},
    sync::{atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}, Mutex},
    time::SystemTime,
};
use windows_sys::Win32::Security::Cryptography::{BCryptHash, BCRYPT_MD5_ALG_HANDLE};

#[cfg(not(feature = "mock"))]
pub const EXE: &str = "RobloxPlayerBeta.exe";
#[cfg(feature = "mock")]
pub const EXE: &str = "MockRobloxClient.exe";

const CDN: &str = "setup.rbxcdn.com";
const APP_SETTINGS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<Settings>\r\n\t<ContentFolder>content</ContentFolder>\r\n\t<BaseUrl>http://www.roblox.com</BaseUrl>\r\n</Settings>\r\n";

pub fn latest_version() -> Result<String, String> {
    let body = net::get("clientsettingscdn.roblox.com", "/v2/client-version/WindowsPlayer", 256, |_| {})?;
    parse_version(&String::from_utf8_lossy(&body)).ok_or_else(|| "Roblox sent an unexpected version reply".into())
}

fn parse_version(json: &str) -> Option<String> {
    let rest = json.split("\"clientVersionUpload\"").nth(1)?;
    let v = rest.split('"').nth(1)?;
    // This becomes a folder name and URL part, so accept only the known shape.
    let hash = v.strip_prefix("version-")?;
    (!hash.is_empty() && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| v.to_string())
}

fn complete(dir: &Path) -> bool {
    dir.join(EXE).is_file() && dir.join("AppSettings.xml").is_file()
}

fn roots() -> Vec<PathBuf> {
    let mut v = vec![data_dir().join("Versions")];
    if !cfg!(feature = "mock") {
        let l = local_appdata();
        v.extend(["Fishstrap", "Bloxstrap", "Roblox"].map(|n| l.join(n).join("Versions")));
    }
    v
}

fn find(version: &str) -> Option<PathBuf> {
    roots().into_iter().map(|r| r.join(version)).find(|d| complete(d))
}

pub fn newest_installed() -> Option<PathBuf> {
    roots()
        .iter()
        .filter_map(|r| fs::read_dir(r).ok())
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| complete(p))
        .max_by_key(|p| fs::metadata(p.join(EXE)).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH))
}

/// Folder holding a ready-to-run client.
pub fn ensure(progress: &(dyn Fn(f32) + Sync)) -> Result<PathBuf, String> {
    if cfg!(feature = "mock") {
        return newest_installed().ok_or_else(|| "mock client missing".into());
    }
    let version = match latest_version() {
        Ok(v) => v,
        // Offline or CDN trouble: the newest local copy is the best we can do.
        Err(e) => return newest_installed().ok_or(e),
    };
    if let Some(d) = find(&version) {
        return Ok(d);
    }
    let root = data_dir().join("Versions");
    let dir = install(&version, &root, progress)?;
    remove_old(&root, &version);
    Ok(dir)
}

fn remove_old(root: &Path, keep: &str) {
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == keep || !(name.starts_with("version-") || name.starts_with("old-")) {
            continue;
        }
        // Windows refuses to rename a folder whose exe is running, so live versions are left alone.
        let trash = root.join(format!("old-{}", name.trim_start_matches("old-")));
        if e.path() == trash || fs::rename(e.path(), &trash).is_ok() {
            let _ = fs::remove_dir_all(trash);
        }
    }
}

/// Destination inside the version folder. `None` = not needed to run the player.
fn dest(pkg: &str) -> Result<Option<&'static str>, String> {
    Ok(Some(match pkg {
        "RobloxApp.zip" | "WebView2.zip" => "",
        "shaders.zip" => "shaders",
        "ssl.zip" => "ssl",
        "content-avatar.zip" => "content/avatar",
        "content-configs.zip" => "content/configs",
        "content-fonts.zip" => "content/fonts",
        "content-sky.zip" => "content/sky",
        "content-sounds.zip" => "content/sounds",
        "content-textures2.zip" => "content/textures",
        "content-models.zip" => "content/models",
        "content-textures3.zip" => "PlatformContent/pc/textures",
        "content-terrain.zip" => "PlatformContent/pc/terrain",
        "content-platform-fonts.zip" => "PlatformContent/pc/fonts",
        "content-platform-dictionaries.zip" => "PlatformContent/pc/shared_compression_dictionaries",
        "extracontent-luapackages.zip" => "ExtraContent/LuaPackages",
        "extracontent-translations.zip" => "ExtraContent/translations",
        "extracontent-models.zip" => "ExtraContent/models",
        "extracontent-textures.zip" => "ExtraContent/textures",
        "extracontent-places.zip" => "ExtraContent/places",
        "WebView2RuntimeInstaller.zip" => return Ok(None),
        p if !p.ends_with(".zip") => return Ok(None),
        p => return Err(format!("Roblox added a new package ({p}). Update with the official launcher once, then retry.")),
    }))
}

struct Pkg { name: String, md5: String, size: usize, dest: &'static str }

fn parse_manifest(text: &str) -> Result<Vec<Pkg>, String> {
    let mut l = text.lines().map(str::trim).filter(|s| !s.is_empty());
    if l.next() != Some("v0") {
        return Err("Unknown Roblox package manifest format".into());
    }
    let mut out = Vec::new();
    while let Some(name) = l.next() {
        let (Some(md5), Some(size), Some(_)) = (l.next(), l.next().and_then(|s| s.parse().ok()), l.next()) else {
            return Err("Roblox package manifest is cut short".into());
        };
        if let Some(dest) = dest(name)? {
            out.push(Pkg { name: name.into(), md5: md5.into(), size, dest });
        }
    }
    // Biggest first keeps the parallel download busy until the end.
    out.sort_by_key(|p| std::cmp::Reverse(p.size));
    Ok(out)
}

pub fn install(version: &str, root: &Path, progress: &(dyn Fn(f32) + Sync)) -> Result<PathBuf, String> {
    let io = |e: std::io::Error| format!("Writing Roblox files: {e}");
    let manifest = net::get(CDN, &format!("/{version}-rbxPkgManifest.txt"), 4096, |_| {})?;
    let pkgs = parse_manifest(&String::from_utf8_lossy(&manifest))?;
    let total: usize = pkgs.iter().map(|p| p.size).sum::<usize>().max(1);
    let tmp = root.join(format!("tmp-{version}"));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(io)?;

    let (next, done, stop) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicBool::new(false));
    let failure = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                while !stop.load(Relaxed) {
                    let Some(p) = pkgs.get(next.fetch_add(1, Relaxed)) else { break };
                    let r = net::get(CDN, &format!("/{version}-{}", p.name), p.size, |n| {
                        progress((done.fetch_add(n, Relaxed) + n) as f32 / total as f32)
                    })
                    .and_then(|data| {
                        if !md5_hex(&data).eq_ignore_ascii_case(&p.md5) {
                            return Err(format!("{} was damaged in transit", p.name));
                        }
                        unzip(&data, &tmp.join(p.dest)).map_err(|e| format!("{}: {e}", p.name))
                    });
                    if let Err(e) = r {
                        stop.store(true, Relaxed);
                        failure.lock().unwrap().get_or_insert(e);
                    }
                }
            });
        }
    });
    if let Some(e) = failure.into_inner().unwrap() {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    fs::write(tmp.join("AppSettings.xml"), APP_SETTINGS).map_err(io)?;
    let dir = root.join(version);
    let _ = fs::remove_dir_all(&dir);
    // The final name only ever appears once every file is in place.
    fs::rename(&tmp, &dir).map_err(io)?;
    Ok(dir)
}

fn md5_hex(data: &[u8]) -> String {
    let mut h = [0u8; 16];
    unsafe { BCryptHash(BCRYPT_MD5_ALG_HANDLE, std::ptr::null(), 0, data.as_ptr(), data.len() as u32, h.as_mut_ptr(), 16) };
    h.iter().map(|b| format!("{b:02x}")).collect()
}

fn unzip(z: &[u8], out: &Path) -> Result<(), String> {
    let bad = || "bad zip".to_string();
    let u16_ = |o: usize| z.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or_else(bad);
    let u32_ = |o: usize| z.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(bad);
    let floor = z.len().saturating_sub(22 + 65535);
    let end = (floor..=z.len().saturating_sub(22)).rev().find(|&i| z[i..].starts_with(b"PK\x05\x06")).ok_or_else(bad)?;
    let (count, mut p) = (u16_(end + 10)?, u32_(end + 16)?);
    for _ in 0..count {
        if u32_(p)? != 0x0201_4b50 {
            return Err(bad());
        }
        let (method, csize, usize_) = (u16_(p + 10)?, u32_(p + 20)?, u32_(p + 24)?);
        let (nlen, xlen, clen, local) = (u16_(p + 28)?, u16_(p + 30)?, u16_(p + 32)?, u32_(p + 42)?);
        let name = String::from_utf8_lossy(z.get(p + 46..p + 46 + nlen).ok_or_else(bad)?).replace('\\', "/");
        p += 46 + nlen + xlen + clen;
        let name = name.trim_start_matches('/');
        let rel = Path::new(name);
        if !rel.components().all(|c| matches!(c, Component::Normal(_))) || name.contains(':') {
            return Err(format!("unsafe path {name}"));
        }
        let path = out.join(rel);
        if name.is_empty() || name.ends_with('/') {
            fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            continue;
        }
        let start = local + 30 + u16_(local + 26)? + u16_(local + 28)?;
        let raw = z.get(start..start + csize).ok_or_else(bad)?;
        if let Some(d) = path.parent() {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let inflated;
        let bytes = match method {
            0 => raw,
            8 => {
                inflated = miniz_oxide::inflate::decompress_to_vec_with_limit(raw, usize_).map_err(|e| e.to_string())?;
                &inflated[..]
            }
            m => return Err(format!("unsupported compression {m}")),
        };
        if bytes.len() != usize_ {
            return Err(bad());
        }
        fs::write(&path, bytes).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parsing_rejects_paths() {
        assert_eq!(parse_version(r#"{"version":"0.1","clientVersionUpload":"version-c1f9","x":""}"#).as_deref(), Some("version-c1f9"));
        assert_eq!(parse_version(r#"{"clientVersionUpload":"version-..\\..\\x"}"#), None);
        assert_eq!(parse_version("{}"), None);
    }

    #[test]
    fn manifest() {
        let m = parse_manifest("v0\r\nssl.zip\r\nab\r\n5\r\n9\r\nRobloxApp.zip\r\ncd\r\n50\r\n90\r\nX.exe\r\nef\r\n1\r\n1\r\n").unwrap();
        assert_eq!(m.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["RobloxApp.zip", "ssl.zip"]);
        assert!(parse_manifest("v0\nssl.zip\nab\n").is_err());
        assert!(parse_manifest("v0\nmystery.zip\nab\n1\n1\n").is_err());
    }

    #[test]
    fn md5() {
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
    }

    /// Real download from Roblox's CDN into LOMA_TEST_DIR: cargo test --release -- --ignored
    #[test]
    #[ignore]
    fn real_install() {
        let root = PathBuf::from(std::env::var("LOMA_TEST_DIR").unwrap());
        let t = std::time::Instant::now();
        let d = install(&latest_version().unwrap(), &root, &|_| {}).unwrap();
        println!("installed {} in {:?}", d.display(), t.elapsed());
        assert!(complete(&d));
    }
}
