//! Where things live on this machine, and what time it is.
//! Tests and demos override all of it through the environment, so nothing here touches real data then.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The user's home folder, where agents keep their dot-folders. `TTK_HOME` overrides it.
pub fn home() -> PathBuf {
    let os = if cfg!(windows) { env("USERPROFILE").or_else(|| env("HOME")) } else { env("HOME").or_else(|| env("USERPROFILE")) };
    env("TTK_HOME").or(os).unwrap_or_default()
}

/// The folder an agent's own variable names, such as `CODEX_HOME`, or else `rel` inside the home folder.
/// With `TTK_HOME` set the variable is ignored, so tests and the demo never reach the real folder.
pub fn agent_dir(var: &str, rel: &[&str]) -> PathBuf {
    let own = if env("TTK_HOME").is_some() { None } else { env(var) };
    own.unwrap_or_else(|| rel.iter().fold(home(), |p, r| p.join(r)))
}

/// Where editors keep their settings and data: `%APPDATA%` on Windows, `~/Library/Application Support` on
/// macOS, `~/.config` on Linux. With `TTK_HOME` set it is the same place inside that folder, so tests and the
/// demo never reach the real one.
pub fn config_dir() -> PathBuf {
    let own = if env("TTK_HOME").is_some() {
        None
    } else if cfg!(windows) {
        env("APPDATA")
    } else {
        env("XDG_CONFIG_HOME")
    };
    own.filter(|_| !cfg!(target_os = "macos")).unwrap_or_else(|| config_under(&home()))
}

/// The same folder inside a given home folder, as the demo lays it out.
pub fn config_under(home: &std::path::Path) -> PathBuf {
    if cfg!(windows) {
        home.join("AppData").join("Roaming")
    } else if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support")
    } else {
        home.join(".config")
    }
}

/// Where the index, settings and vault are stored. `TTK_DATA` overrides it.
pub fn data_dir() -> PathBuf {
    if let Some(d) = env("TTK_DATA") {
        return d;
    }
    if cfg!(windows) {
        env("LOCALAPPDATA").unwrap_or_else(std::env::temp_dir).join("TranscriptToolkit")
    } else if cfg!(target_os = "macos") {
        home().join("Library").join("Application Support").join("TranscriptToolkit")
    } else {
        env("XDG_DATA_HOME").unwrap_or_else(|| home().join(".local").join("share")).join("transcript-toolkit")
    }
}

/// Now, in unix milliseconds. `TTK_NOW` (milliseconds, or a timestamp like 2026-11-15T12:00:00Z) pins it.
pub fn now_ms() -> i64 {
    if let Ok(v) = std::env::var("TTK_NOW") {
        if let Ok(n) = v.parse::<i64>() {
            return n;
        }
        let t = crate::scan::parse_ts(&v);
        if t != 0 {
            return t;
        }
    }
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}
