//! What happens when a reader trips over a log it does not understand.
//!
//! Log formats are undocumented and change, so a reader can meet something that makes it fail outright.
//! That must never cost more than the one log or file involved, and it must never be silent:
//!
//! - every read of outside data runs under `run`, which notes what is being read;
//! - if the reader fails, the item is written to `unreadable.txt` in the data folder and counted;
//! - an item on that list is not tried again by this version, so a failure cannot repeat on every start.
//!
//! The command line is built so that a failure only abandons the item in hand. The Windows app is built
//! smaller, without that ability: there a failure ends the program, and the list is what makes the next
//! start work. Either way `ttk doctor` and the app say how many items were skipped.

use crate::paths::data_dir;
use std::cell::RefCell;
use std::collections::HashSet;
use std::io::Write;
use std::sync::{Mutex, OnceLock};

/// Bound to this version: a newer version gets to try everything again.
const TAG: &str = env!("CARGO_PKG_VERSION");

thread_local! {
    /// The list key of what this thread is reading right now.
    static CURRENT: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The items skipped in this run, each once however often it is asked for.
static SKIPPED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn list_path() -> std::path::PathBuf {
    data_dir().join("unreadable.txt")
}

fn listed() -> &'static Mutex<HashSet<String>> {
    static LIST: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    LIST.get_or_init(|| {
        let text = std::fs::read_to_string(list_path()).unwrap_or_default();
        Mutex::new(text.lines().filter(|l| l.starts_with(TAG) && l[TAG.len()..].starts_with('\t')).map(str::to_string).collect())
    })
}

/// The key for a transcript. Its size and time are part of it, so a log that has grown is tried again.
pub fn log_key(path: &str, size: u64, mtime: i64) -> String {
    format!("{TAG}\tlog\t{path}\t{size}\t{mtime}")
}

/// The key for a file being rebuilt from the logs.
pub fn file_key(path: &str) -> String {
    format!("{TAG}\tfile\t{path}")
}

fn count(key: &str) {
    if let Ok(mut s) = SKIPPED.lock() {
        s.get_or_insert_with(HashSet::new).insert(key.to_string());
    }
}

fn record(key: &str) {
    if let Ok(mut set) = listed().lock() {
        if !set.insert(key.to_string()) {
            return;
        }
    }
    // The unit tests exercise the logic only; the file is covered by the tests that run the real binary.
    if cfg!(test) {
        return;
    }
    let _ = std::fs::create_dir_all(data_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(list_path()) {
        let _ = writeln!(f, "{key}");
    }
}

/// Writes down what was being read when a reader failed. Call once at start. The note is made from the
/// failure hook, so it happens whether or not the program can carry on afterwards.
pub fn install() {
    let earlier = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let key = CURRENT.with(|c| c.borrow().clone());
        match key {
            // A failed reader is expected to be survivable, so it is noted quietly.
            Some(k) => record(&k),
            None => earlier(info),
        }
    }));
}

/// Runs a reader on one outside item. Returns None, and counts the item as skipped, if the reader failed
/// on it now or is known to have failed on it before.
pub fn run<T>(key: String, f: impl FnOnce() -> T) -> Option<T> {
    if listed().lock().is_ok_and(|s| s.contains(&key)) {
        count(&key);
        return None;
    }
    CURRENT.with(|c| *c.borrow_mut() = Some(key.clone()));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok();
    CURRENT.with(|c| *c.borrow_mut() = None);
    if r.is_none() {
        record(&key);
        count(&key);
    }
    r
}

/// How many logs and how many files were skipped in this run. Anything above zero is a bug in this
/// program worth reporting: a format has something in it that this version does not handle.
pub fn skipped() -> (usize, usize) {
    let s = SKIPPED.lock().map(|s| s.clone().unwrap_or_default()).unwrap_or_default();
    let files = s.iter().filter(|k| k.split('\t').nth(1) == Some("file")).count();
    (s.len() - files, files)
}

/// Whether an item is on the list of items this version failed on, and so is skipped.
pub fn is_listed(key: &str) -> bool {
    listed().lock().is_ok_and(|s| s.contains(key))
}

/// Forgets the list, so everything is tried again.
pub fn clear() {
    let _ = std::fs::remove_file(list_path());
    if let Ok(mut set) = listed().lock() {
        set.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_reader_costs_one_item_and_is_counted() {
        let before = skipped();
        // A key no real run could produce, so the list on this machine is not involved.
        let key = file_key("guard-test-only://never-a-real-path");
        assert_eq!(run(key.clone(), || 7), Some(7));
        let quiet = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let failed: Option<i32> = run(key.clone(), || panic!("a reader met something unexpected"));
        std::panic::set_hook(quiet);
        assert_eq!(failed, None);
        assert_eq!(skipped().1, before.1 + 1);
        // Known to fail: not tried again, and still counted once.
        assert_eq!(run(key.clone(), || 7), None);
        assert_eq!(skipped().1, before.1 + 1);
        if let Ok(mut set) = listed().lock() {
            set.remove(&key);
        }
    }
}
