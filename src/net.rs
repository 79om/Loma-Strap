//! Minimal blocking HTTPS GET over WinHTTP (system TLS and proxy, no extra crates).
use crate::util::wide;
use std::{ffi::c_void, ptr::{null, null_mut}};
use windows_sys::Win32::{Foundation::GetLastError, Networking::WinHttp::*};

struct H(*mut c_void);
impl H {
    fn new(p: *mut c_void, what: &str) -> Result<H, String> {
        if p.is_null() { Err(err(what)) } else { Ok(H(p)) }
    }
}
impl Drop for H {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}
fn err(what: &str) -> String {
    format!("{what} failed (network error {})", unsafe { GetLastError() })
}

pub fn get(host: &str, path: &str, size_hint: usize, on_bytes: impl FnMut(usize)) -> Result<Vec<u8>, String> {
    get_up_to(host, path, size_hint, usize::MAX, on_bytes)
}

/// Gives up as soon as the answer is longer than `most` bytes.
pub fn get_up_to(host: &str, path: &str, size_hint: usize, most: usize, mut on_bytes: impl FnMut(usize)) -> Result<Vec<u8>, String> {
    unsafe {
        let s = H::new(WinHttpOpen(wide("LomaStrap").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0), "Opening HTTP")?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 15_000, 30_000);
        let c = H::new(WinHttpConnect(s.0, wide(host).as_ptr(), 443, 0), "Connecting")?;
        let r = H::new(
            WinHttpOpenRequest(c.0, wide("GET").as_ptr(), wide(path).as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE),
            "Request",
        )?;
        if WinHttpSendRequest(r.0, null(), 0, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(r.0, null_mut()) == 0 {
            return Err(err(host));
        }
        let (mut status, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(), &mut status as *mut _ as _, &mut len, null_mut());
        if status != 200 {
            return Err(format!("{host} answered HTTP {status}"));
        }
        const CHUNK: usize = 256 * 1024;
        let mut out: Vec<u8> = Vec::with_capacity(size_hint + CHUNK);
        loop {
            out.reserve(CHUNK);
            let mut n = 0u32;
            // Read straight into the spare capacity: no intermediate buffer.
            if WinHttpReadData(r.0, out.as_mut_ptr().add(out.len()) as _, CHUNK as u32, &mut n) == 0 {
                return Err(err("Download"));
            }
            if n == 0 {
                return Ok(out);
            }
            out.set_len(out.len() + n as usize);
            if out.len() > most {
                return Err(format!("{host} sent more than expected"));
            }
            on_bytes(n as usize);
        }
    }
}

/// Sends a body of type `kind`; returns the status and the answer.
pub fn post(host: &str, path: &str, kind: &str, body: &[u8]) -> Result<(u32, String), String> {
    unsafe {
        let s = H::new(WinHttpOpen(wide("LomaStrap").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0), "Opening HTTP")?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 15_000, 15_000);
        let c = H::new(WinHttpConnect(s.0, wide(host).as_ptr(), 443, 0), "Connecting")?;
        let r = H::new(WinHttpOpenRequest(c.0, wide("POST").as_ptr(), wide(path).as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE), "Request")?;
        let head = wide(&format!("Content-Type: {kind}"));
        let n = body.len() as u32;
        if WinHttpSendRequest(r.0, head.as_ptr(), head.len() as u32 - 1, body.as_ptr() as _, n, n, 0) == 0 || WinHttpReceiveResponse(r.0, null_mut()) == 0 {
            return Err(err(host));
        }
        let (mut status, mut len) = (0u32, 4u32);
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(), &mut status as *mut _ as _, &mut len, null_mut());
        let (mut b, mut got) = (vec![0u8; 4096], 0u32);
        WinHttpReadData(r.0, b.as_mut_ptr() as _, 4096, &mut got);
        b.truncate(got as usize);
        Ok((status, String::from_utf8_lossy(&b).into_owned()))
    }
}

/// Any request, for GitHub: returns the status and the answer whatever the status is.
/// Redirects aren't followed, because the headers can hold a token meant for this host only.
#[cfg(feature = "dev")]
#[cfg_attr(feature = "mock", allow(dead_code))]
pub fn request(method: &str, host: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<(u32, Vec<u8>), String> {
    const CHUNK: usize = 256 * 1024;
    const MOST: usize = 16 << 20;
    // A line break in a header would start another one.
    let odd = |s: &str| s.chars().any(|c| c.is_control());
    if odd(method) || odd(host) || odd(path) || path.contains(' ') || headers.iter().any(|(k, v)| odd(k) || odd(v)) {
        return Err("The request had characters in it that can't be sent.".into());
    }
    let size = u32::try_from(body.len()).map_err(|_| "That's too big to send.")?;
    unsafe {
        let s = H::new(WinHttpOpen(wide("LomaStrap").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0), "Opening HTTP")?;
        // GitHub takes a while to answer after a big upload.
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 60_000, 90_000);
        let c = H::new(WinHttpConnect(s.0, wide(host).as_ptr(), 443, 0), "Connecting")?;
        let r = H::new(WinHttpOpenRequest(c.0, wide(method).as_ptr(), wide(path).as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE), "Request")?;
        let off = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES;
        if WinHttpSetOption(r.0, WINHTTP_OPTION_DISABLE_FEATURE, &off as *const u32 as _, 4) == 0 {
            return Err(err("Turning off redirects"));
        }
        let head = wide(&headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect::<String>());
        let (head_at, head_len) = if headers.is_empty() { (null(), 0) } else { (head.as_ptr(), head.len() as u32 - 1) };
        if WinHttpSendRequest(r.0, head_at, head_len, null(), 0, size, 0) == 0 {
            return Err(err(host));
        }
        // In pieces, so the time limit is for each piece and not the whole upload.
        for part in body.chunks(CHUNK) {
            let (mut at, mut n) = (0, 0u32);
            while at < part.len() {
                if WinHttpWriteData(r.0, part.as_ptr().add(at) as _, (part.len() - at) as u32, &mut n) == 0 || n == 0 {
                    return Err(err("Upload"));
                }
                at += n as usize;
            }
        }
        if WinHttpReceiveResponse(r.0, null_mut()) == 0 {
            return Err(err(host));
        }
        let (mut status, mut len) = (0u32, 4u32);
        if WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(), &mut status as *mut _ as _, &mut len, null_mut()) == 0 {
            return Err(err(host));
        }
        let mut out: Vec<u8> = Vec::new();
        loop {
            out.reserve(CHUNK);
            let mut n = 0u32;
            if WinHttpReadData(r.0, out.as_mut_ptr().add(out.len()) as _, CHUNK as u32, &mut n) == 0 {
                return Err(err("Download"));
            }
            if n == 0 {
                return Ok((status, out));
            }
            out.set_len(out.len() + n as usize);
            if out.len() > MOST {
                return Err(format!("{host} sent back far too much"));
            }
        }
    }
}

#[cfg(all(test, feature = "dev"))]
mod tests {
    #[test]
    fn no_smuggled_headers() {
        assert!(super::request("GET", "api.github.com", "/", &[("A", "b\r\nC: d")], b"").is_err());
        assert!(super::request("GET", "api.github.com", "/ HTTP/1.1", &[], b"").is_err());
    }

    /// Goes online, without signing in: a renamed repo answers with a redirect, which has to come back as it is.
    #[test]
    #[ignore]
    fn online() {
        let (status, body) = super::request("GET", "api.github.com", "/repos/facebook/osquery", &[("Accept", "application/vnd.github+json"), ("X-GitHub-Api-Version", "2026-03-10")], b"").unwrap();
        println!("{status} {}", String::from_utf8_lossy(&body));
        assert_eq!(status, 301);
        assert!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["url"].is_string());
    }
}
