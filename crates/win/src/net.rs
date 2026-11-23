//! The only network request Transcript Toolkit makes: asking GitHub for the latest release, when the user
//! clicks Check now or has turned on the weekly check. It runs on a background thread. Nothing else in
//! either program opens a connection.

use std::ptr::{null, null_mut};
use ttk_core::update::{self, Release};
use windows_sys::Win32::Networking::WinHttp::*;

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Closes a WinHTTP handle when it goes out of scope.
struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle came from WinHttpOpen, WinHttpConnect or WinHttpOpenRequest and is closed once.
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

/// Asks `api.github.com` for the latest release of `repo` (`owner/name`).
pub fn latest_release(repo: &str) -> Result<Release, String> {
    let fail = |what: &str| Err(format!("{what} (Windows error {}).", std::io::Error::last_os_error().raw_os_error().unwrap_or(0)));
    // SAFETY: plain WinHTTP calls; every string passed is NUL-terminated UTF-16 that outlives the call, and
    // every handle is checked before use and closed by `Handle`.
    unsafe {
        let agent = w(&format!("TranscriptToolkit/{}", env!("CARGO_PKG_VERSION")));
        let session = Handle(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0));
        if session.0.is_null() {
            return fail("Could not start a web request");
        }
        // Give up after a few seconds rather than hang: an answer that slow is not worth waiting for.
        WinHttpSetTimeouts(session.0, 5_000, 5_000, 5_000, 10_000);
        let host = w("api.github.com");
        let conn = Handle(WinHttpConnect(session.0, host.as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if conn.0.is_null() {
            return fail("Could not reach GitHub");
        }
        let (verb, path) = (w("GET"), w(&update::request_path(repo)));
        let req = Handle(WinHttpOpenRequest(conn.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), WINHTTP_FLAG_SECURE));
        if req.0.is_null() {
            return fail("Could not prepare the request");
        }
        let headers = w("Accept: application/vnd.github+json\r\n");
        if WinHttpSendRequest(req.0, headers.as_ptr(), u32::MAX, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(req.0, null_mut()) == 0 {
            return fail("Could not reach GitHub");
        }
        let mut status: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut status as *mut u32 as *mut _,
            &mut size,
            null_mut(),
        );
        let mut body = Vec::new();
        // Each read has its own time limit; this one is for the whole answer, so a server sending a byte at a
        // time cannot keep the check going for ever.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            if std::time::Instant::now() > deadline {
                return Err("GitHub took too long to answer.".to_string());
            }
            let mut available: u32 = 0;
            if WinHttpQueryDataAvailable(req.0, &mut available) == 0 || available == 0 {
                break;
            }
            // In pieces, so the size check below comes before any large allocation.
            let available = available.min(64 * 1024);
            let start = body.len();
            body.resize(start + available as usize, 0);
            let mut read: u32 = 0;
            if WinHttpReadData(req.0, body[start..].as_mut_ptr() as *mut _, available, &mut read) == 0 {
                return fail("The answer was cut off");
            }
            body.truncate(start + read as usize);
            // A release description is a few kilobytes; anything far larger is not the answer expected.
            if body.len() > 1 << 20 {
                return Err("GitHub's answer was unexpectedly large.".to_string());
            }
        }
        match status {
            200 => update::read_answer(&String::from_utf8_lossy(&body)).ok_or_else(|| "GitHub's answer could not be read.".to_string()),
            404 => Err("No release has been published yet.".to_string()),
            403 | 429 => Err("GitHub is limiting requests from this network. Try again later.".to_string()),
            other => Err(format!("GitHub answered with status {other}.")),
        }
    }
}

#[cfg(test)]
mod tests {
    /// Makes a real request, so it only runs when asked: `cargo test -p transcript-toolkit-win -- --ignored`.
    #[test]
    #[ignore]
    fn asks_github_for_a_real_release() {
        let r = super::latest_release("BurntSushi/ripgrep").expect("an answer from GitHub");
        assert!(!r.version.is_empty() && r.page.starts_with("https://github.com/BurntSushi/ripgrep/releases/"), "{} {}", r.version, r.page);
        let missing = super::latest_release("rust-lang/this-repository-does-not-exist-ttk").err().unwrap_or_default();
        assert!(missing.contains("No release") || missing.contains("status"), "{missing}");
    }
}
