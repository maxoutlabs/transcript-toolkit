//! Finds agent transcripts and builds a small index that points at file events inside them.
//! The index stores byte offsets only, so file contents stay on disk until they are needed.

use crate::agents;
use crate::store::{self, Convo};
use memchr::memmem;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

pub use crate::agents::{CLAUDE, CODEX, CURSOR};

/// A file event whose content is in the log line it points at, read by the session's agent module.
pub const K_LOG: u8 = 1;
/// A file event whose content is a whole file saved elsewhere on disk, at `Ev::extra`.
pub const K_BACKUP: u8 = 2;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Q {
    Exact = 0,
    Replayed = 1,
    Partial = 2,
    None = 3,
}

impl Q {
    pub fn name(self) -> &'static str {
        match self {
            Q::Exact => "exact",
            Q::Replayed => "reconstructed",
            Q::Partial => "partial",
            Q::None => "-",
        }
    }
    fn from(v: u8) -> Q {
        match v {
            0 => Q::Exact,
            1 => Q::Replayed,
            2 => Q::Partial,
            _ => Q::None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Disk {
    Present,
    Missing,
    Unknown,
}

impl Session {
    /// The id the agent itself uses for this session.
    pub fn id(&self) -> String {
        (agents::get(self.agent).session_id)(Path::new(&self.file))
    }

    /// When the chat was last active: the time of its last message, or the file's time if the log has none.
    pub fn when(&self) -> i64 {
        if self.ended > 0 {
            self.ended
        } else {
            self.mtime
        }
    }
}

#[derive(Clone)]
pub struct Ev {
    pub path: String,
    pub ts: i64,
    pub off: u64,
    pub len: u32,
    pub kind: u8,
    pub blk: u16,
    pub extra: String,
}

#[derive(Clone, Default)]
pub struct Session {
    pub file: String,
    pub size: u64,
    pub mtime: i64,
    pub agent: u8,
    pub title: String,
    pub cwd: String,
    pub project: String,
    pub sub: bool,
    pub evs: Vec<Ev>,
    /// Typed prompts the agent continued from, and prompts the user went back on.
    pub prompts: u32,
    pub rewound: u32,
    pub compactions: u32,
    /// Tool calls the agent made.
    pub tools: u32,
    /// First and last message times in unix milliseconds. Zero when the log has no timestamps.
    pub started: i64,
    pub ended: i64,
    /// The start of the most recent prompt.
    pub last_prompt: String,
    /// Bytes of prompts and replies: the conversation, as opposed to the size of the log.
    pub talk: u64,
    /// Key-shaped strings found anywhere in the log.
    pub secrets: u32,
}

pub struct Entry {
    pub path: String,
    pub proj: u32,
    pub lower: String,
    pub name: usize,
    pub evs: Vec<(u32, u32)>,
    pub last: i64,
    pub agent: u8,
    pub q: Q,
    pub deleted: bool,
    pub disk: Disk,
    pub noise: bool,
    /// Missing, and the folder it was in is gone too: it went with a project that was moved or deleted.
    pub folder_gone: bool,
}

#[derive(Default, Clone)]
pub struct Source {
    pub root: String,
    pub sessions: usize,
    pub found: bool,
}

pub struct Project {
    pub root: String,
    pub name: String,
}

/// Every session found on this machine, without the per-file work. Listing and searching chats needs no
/// more than this, and it is quick: only logs that are new or have changed since last time are read.
pub struct Catalog {
    pub sessions: Vec<Session>,
    pub sources: Vec<Source>,
    pub millis: u128,
    /// How many logs had to be read this time.
    pub read: usize,
    /// Logs in added folders that are copies of chats already read, such as a backup's. They are left out.
    pub copies: Vec<String>,
}

/// The catalog plus every file the sessions touched, with its versions' quality and whether it is on disk.
pub struct Index {
    pub sessions: Vec<Session>,
    pub projects: Vec<Project>,
    pub entries: Vec<Entry>,
    pub sources: Vec<Source>,
    pub millis: u128,
}

pub use crate::paths::{data_dir as app_dir, home};

/// Whether a path's file system ignores the case of names: Windows paths always do, and on Windows and macOS
/// every path does. Linux tells `Makefile` from `makefile`.
fn ignores_case(p: &str) -> bool {
    cfg!(any(windows, target_os = "macos")) || p.as_bytes().get(1) == Some(&b':') || p.contains('\\')
}

/// Whether two paths, as `normalize` writes them, name the same file.
pub fn same_file(a: &str, b: &str) -> bool {
    if ignores_case(a) || ignores_case(b) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// The key a path is listed under: one key for every spelling of the same file.
pub fn path_key(p: &str) -> String {
    if ignores_case(p) {
        p.to_ascii_lowercase()
    } else {
        p.to_string()
    }
}

/// Turns any path spelling found in a log into one canonical form, or None if it isn't usable.
pub fn normalize(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 500 || s.contains(['\n', '\r', '\0']) {
        return None;
    }
    let b = s.as_bytes();
    let mut t = s.to_string();
    if b.len() > 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        t = s[1..].to_string();
    }
    let tb = t.as_bytes();
    if tb.len() > 2 && tb[0].is_ascii_alphabetic() && tb[1] == b':' && (tb[2] == b'\\' || tb[2] == b'/') {
        let up = tb[0].to_ascii_uppercase() as char;
        let rest = t[1..].replace('/', "\\");
        if rest[2..].contains(['<', '>', '"', '|', '?', '*', ':']) {
            return None;
        }
        return Some(format!("{up}{rest}"));
    }
    if t.starts_with("\\\\") || t.starts_with("//") {
        return Some(t.replace('/', "\\"));
    }
    if t.starts_with('/') {
        return Some(t);
    }
    None
}

pub(crate) fn resolve(raw: &str, cwd: &str) -> Option<String> {
    if let Some(p) = normalize(raw) {
        return Some(p);
    }
    if cwd.is_empty() || raw.contains(['\n', '\r']) {
        return None;
    }
    let sep = if cwd.contains('\\') { '\\' } else { '/' };
    normalize(&format!("{}{}{}", cwd.trim_end_matches(['\\', '/']), sep, raw.replace(['/', '\\'], &sep.to_string())))
}

/// True for a file that is nobody's work: something in a temp folder, an agent's own folder or
/// `node_modules`. A file inside the folder the chat was started in is never scratch, wherever that folder is.
pub(crate) fn scratch(lower: &str, cwd: &str) -> bool {
    is_noise(lower) && (cwd.is_empty() || !lower.starts_with(&cwd.to_lowercase()))
}

fn is_noise(lower: &str) -> bool {
    // Temp folders, the agents' own folders, and installed packages, on Windows and on Linux and macOS.
    const N: [&str; 15] = [
        "\\appdata\\local\\temp\\",
        "\\.claude\\",
        "\\.codex\\",
        "\\.cursor\\",
        "\\.gemini\\",
        "\\.copilot\\",
        "\\node_modules\\",
        "/tmp/",
        "/var/folders/",
        "/.claude/",
        "/.codex/",
        "/.cursor/",
        "/.copilot/",
        "/.gemini/",
        "/node_modules/",
    ];
    N.iter().any(|n| lower.contains(n))
}

/// Parses `2026-10-02T12:34:56.789Z` into unix milliseconds.
pub fn parse_ts(s: &str) -> i64 {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[10] != b'T' {
        return 0;
    }
    let n = |a: usize, z: usize| s.get(a..z).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
    let (y, m, d) = (n(0, 4), n(5, 7), n(8, 10));
    let mut ms = 0;
    if b.len() > 20 && b[19] == b'.' {
        let digits: String = s[20..].chars().take_while(|c| c.is_ascii_digit()).take(3).collect();
        ms = format!("{digits:0<3}").parse::<i64>().unwrap_or(0);
    }
    days_from_civil(y, m, d) * 86_400_000 + (n(11, 13) * 3600 + n(14, 16) * 60 + n(17, 19)) * 1000 + ms
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

pub(crate) fn lines(buf: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    let mut p = 0usize;
    std::iter::from_fn(move || {
        if p >= buf.len() {
            return None;
        }
        let start = p;
        let end = memchr::memchr(b'\n', &buf[p..]).map(|i| p + i).unwrap_or(buf.len());
        p = end + 1;
        let mut e = end;
        if e > start && buf[e - 1] == b'\r' {
            e -= 1;
        }
        Some((start as u64, &buf[start..e]))
    })
}

pub(crate) fn has(hay: &[u8], needle: &str) -> bool {
    memmem::find(hay, needle.as_bytes()).is_some()
}

pub(crate) fn clean_title(t: &str) -> String {
    let first = t.trim().lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    first.chars().take(140).collect()
}

pub(crate) fn base_name(p: &str) -> String {
    p.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("").to_string()
}

pub(crate) fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => {
            a.iter().filter(|b| b["type"] != "tool_result").filter_map(|b| b["text"].as_str().or(b.as_str())).collect::<Vec<_>>().join("\n")
        }
        _ => String::new(),
    }
}

/// Lists `(path, hunk text)` for each file section in an apply-patch style body.
pub fn patch_sections(body: &str) -> Vec<(char, String, String)> {
    let mut out: Vec<(char, String, String)> = Vec::new();
    for line in body.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let head = [("*** Add File: ", 'A'), ("*** Update File: ", 'U'), ("*** Delete File: ", 'D')]
            .iter()
            .find_map(|(p, k)| line.strip_prefix(p).map(|r| (*k, r.trim().to_string())));
        if let Some((k, p)) = head {
            out.push((k, p, String::new()));
        } else if line.starts_with("*** Begin Patch") || line.starts_with("*** End Patch") {
            continue;
        } else if let Some(last) = out.last_mut() {
            last.2.push_str(line);
            last.2.push('\n');
        }
    }
    out
}

/// Every file under `dir` that could be a transcript: `.jsonl` files, the step logs Antigravity names
/// `overview.txt`, and the chats Cline, Roo Code and Kilo Code name `ui_messages.json`. What each one is, is
/// decided later by its content.
pub(crate) fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(t) = e.file_type() else { continue };
        let p = e.path();
        if t.is_dir() && depth < 12 {
            walk(&p, out, depth + 1);
        } else if t.is_file()
            && (p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jsonl"))
                || p.file_name().is_some_and(|n| n == "overview.txt" || n == "ui_messages.json"))
        {
            out.push(p);
        }
    }
}

/// Every file under `dir`, whatever its type.
pub(crate) fn walk_all(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() && depth < 12 {
            walk_all(&e.path(), out, depth + 1);
        } else if t.is_file() {
            out.push(e.path());
        }
    }
}

/// Where each agent keeps its data, in the order of `agents::ALL`.
pub fn agent_homes() -> Vec<PathBuf> {
    agents::ALL.iter().map(|a| (a.home)()).collect()
}

/// Finds every transcript. Environment overrides are honoured, and extra folders are auto-detected by content.
/// Copies kept in the vault are used only when the agent has deleted the original.
fn discover(extra: &[String], src: &mut Vec<Source>) -> Vec<(PathBuf, Option<u8>)> {
    let homes = agent_homes();
    let mut out = Vec::new();
    let mut found = Vec::new();
    for (i, a) in agents::ALL.iter().enumerate() {
        let shown = (a.shown)(&homes[i]);
        src.push(Source { root: shown.to_string_lossy().to_string(), sessions: 0, found: shown.is_dir() });
        (a.transcripts)(&homes[i], &mut found);
        out.extend(found.drain(..).map(|p| (p, Some(i as u8))));
    }
    let vault = crate::vault::dir();
    for (i, a) in agents::ALL.iter().enumerate() {
        let vroot = vault.join(a.id);
        (a.transcripts)(&vroot, &mut found);
        for p in found.drain(..) {
            let live = p.strip_prefix(&vroot).map(|r| homes[i].join(r));
            if live.is_ok_and(|l| !l.exists()) {
                out.push((p, Some(i as u8)));
            }
        }
    }
    for r in extra {
        let p = Path::new(r);
        if p.is_file() {
            out.push((p.to_path_buf(), None));
        } else {
            walk(p, &mut found, 0);
            out.extend(found.drain(..).map(|p| (p, None)));
        }
    }
    let mut seen = HashSet::new();
    out.retain(|(p, _)| seen.insert(path_key(&p.to_string_lossy())));
    out
}

fn stat(p: &Path) -> Option<(u64, i64)> {
    let m = fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as i64;
    Some((m.len(), t))
}

fn threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 12)
}

/// Runs `f` for each index in 0..n across worker threads and collects the results in order.
pub fn par<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let slots: Mutex<Vec<Option<T>>> = Mutex::new((0..n).map(|_| None).collect());
    std::thread::scope(|sc| {
        for _ in 0..threads() {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                let v = f(i);
                slots.lock().unwrap()[i] = Some(v);
            });
        }
    });
    slots.into_inner().unwrap().into_iter().map(|x| x.unwrap()).collect()
}

fn check_disk(entries: &mut [Entry]) {
    let mut drives: HashMap<u8, bool> = HashMap::new();
    for e in entries.iter() {
        let b = e.path.as_bytes();
        if b.len() > 2 && b[1] == b':' {
            drives.entry(b[0]).or_insert_with(|| Path::new(&format!("{}:\\", b[0] as char)).exists());
        }
    }
    // A path can only be looked up if it is written the way this system writes paths: a log copied from
    // another machine, or a drive that is not plugged in, tells us nothing about what is on disk.
    let local = |path: &str| {
        let b = path.as_bytes();
        if cfg!(windows) {
            b.len() > 2 && b[1] == b':' && drives.get(&b[0]) == Some(&true)
        } else {
            b.first() == Some(&b'/')
        }
    };
    let states = par(entries.len(), |i| {
        if !local(&entries[i].path) {
            return Disk::Unknown;
        }
        match fs::symlink_metadata(&entries[i].path) {
            Ok(_) => Disk::Present,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Disk::Missing,
            Err(_) => Disk::Unknown,
        }
    });
    for (e, s) in entries.iter_mut().zip(states) {
        e.disk = s;
    }
    // A file that is gone along with its whole folder went with a project that was moved or deleted. A file
    // missing from a folder that is still there was removed on its own, which is the case to show first.
    let mut dirs: Vec<&str> =
        entries.iter().filter(|e| e.disk == Disk::Missing).map(|e| e.path[..e.name].trim_end_matches(['\\', '/'])).collect();
    crate::sort::by(&mut dirs, |a, b| a.cmp(b));
    dirs.dedup();
    let there = par(dirs.len(), |i| Path::new(dirs[i]).is_dir());
    let gone: HashSet<&str> = dirs.iter().zip(there).filter(|(_, ok)| !ok).map(|(d, _)| *d).collect();
    let flags: Vec<bool> =
        entries.iter().map(|e| e.disk == Disk::Missing && gone.contains(e.path[..e.name].trim_end_matches(['\\', '/']))).collect();
    for (e, f) in entries.iter_mut().zip(flags) {
        e.folder_gone = f;
    }
}

/// How many logs and how many files were skipped in this run because a reader failed on them.
pub fn skipped() -> (usize, usize) {
    crate::guard::skipped()
}

fn parse_file(path: &Path, hint: Option<u8>, size: u64, mtime: i64) -> Option<(Session, Convo)> {
    let buf = fs::read(path).ok()?;
    let agent = hint.or_else(|| agents::sniff(&buf))?;
    // A way for the tests to make a reader fail on a chosen log, to check that only that log is lost.
    if std::env::var("TTK_TEST_FAIL").is_ok_and(|m| !m.is_empty() && path.to_string_lossy().contains(&m)) {
        panic!("TTK_TEST_FAIL");
    }
    let mut s = Session { file: path.to_string_lossy().to_string(), size, mtime, agent, ..Default::default() };
    (agents::get(agent).index)(&buf, &mut s);
    let convo = Convo::from_blocks(&crate::chat::read(&buf, agent, true));
    let st = convo.stats();
    if s.title.is_empty() {
        s.title = if st.last_prompt.is_empty() { "(no prompt)".to_string() } else { clean_title(&st.last_prompt) };
    }
    (s.prompts, s.rewound, s.compactions, s.tools) = (st.prompts, st.rewound, st.compactions, st.tools);
    (s.started, s.ended, s.last_prompt, s.talk) = (st.started, st.ended, st.last_prompt, st.talk);
    s.secrets = crate::redact::count_secrets(&buf);
    Some((s, convo))
}

/// Finds every session and brings the session cache and the conversation store up to date.
pub fn catalog(extra: &[String], progress: &(dyn Fn(usize, usize) + Sync)) -> Catalog {
    let started = std::time::Instant::now();
    let mut sources: Vec<Source> = Vec::new();
    let files = discover(extra, &mut sources);
    let mut cached = load_sessions();
    let had = cached.len();
    let done = AtomicUsize::new(0);
    let total = files.len();
    let parsed = par(total, |i| {
        let (p, hint) = &files[i];
        let (size, mtime) = stat(p)?;
        let key = p.to_string_lossy().to_string();
        let r = match cached.get(&key).filter(|s| s.size == size && s.mtime == mtime) {
            Some(s) => Some((s.clone(), None)),
            None => crate::guard::run(crate::guard::log_key(&key, size, mtime), || parse_file(p, *hint, size, mtime))
                .flatten()
                .map(|(s, c)| (s, Some(c))),
        };
        let n = done.fetch_add(1, Ordering::Relaxed);
        if n % 8 == 0 {
            progress(n, total);
        }
        r
    });
    cached.clear();
    let mut sessions: Vec<Session> = Vec::with_capacity(parsed.len());
    // Whether each log came from an agent's own folder or the vault, rather than from an added folder.
    let mut own: Vec<bool> = Vec::with_capacity(parsed.len());
    let mut fresh = Vec::new();
    for ((_, hint), r) in files.iter().zip(parsed) {
        let Some((s, convo)) = r else { continue };
        if let Some(convo) = convo {
            fresh.push(store::Entry { file: s.file.clone(), size: s.size, mtime: s.mtime, convo });
        }
        own.push(hint.is_some());
        sessions.push(s);
    }
    let read = fresh.len();
    // Cached sessions that were not found again have been deleted, so the store has entries to drop.
    let gone = had > sessions.len() - read;
    if read > 0 || gone {
        store::update(fresh, &sessions, gone);
        let _ = save_sessions(&sessions);
    }
    // An added folder often holds copies of chats the agent still has, a backup for instance. The agent's own
    // file is used; of several copies of a chat that only added folders have, the largest. The copies stay in
    // the cache above, so they are not read again next time.
    let mut seen: HashSet<(u8, String)> = sessions.iter().zip(&own).filter(|x| *x.1).map(|(s, _)| (s.agent, s.id())).collect();
    let mut order: Vec<usize> = (0..sessions.len()).filter(|&i| !own[i]).collect();
    crate::sort::by_key(&mut order, |&i| std::cmp::Reverse(sessions[i].size));
    let copy: HashSet<usize> = order.into_iter().filter(|&i| !seen.insert((sessions[i].agent, sessions[i].id()))).collect();
    let mut copies = Vec::new();
    let mut i = 0;
    sessions.retain(|s| {
        i += 1;
        if copy.contains(&(i - 1)) {
            copies.push(s.file.clone());
            return false;
        }
        true
    });
    for s in &sessions {
        sources[s.agent as usize].sessions += 1;
    }
    Catalog { sessions, sources, millis: started.elapsed().as_millis(), read, copies }
}

/// Adds the per-file view to a catalog: every file the sessions touched, how completely each can be rebuilt,
/// and whether it is still on disk.
pub fn index(cat: Catalog) -> Index {
    let started = std::time::Instant::now();
    let Catalog { sessions, sources, millis, .. } = cat;
    let q_cache = load_files();

    let mut map: HashMap<String, usize> = HashMap::new();
    let mut entries: Vec<Entry> = Vec::new();
    for (si, s) in sessions.iter().enumerate() {
        for (ei, ev) in s.evs.iter().enumerate() {
            let lower = ev.path.to_lowercase();
            let n = *map.entry(path_key(&ev.path)).or_insert_with(|| {
                let name = ev.path.rfind(['\\', '/']).map(|i| i + 1).unwrap_or(0);
                let noise = scratch(&lower, &s.cwd);
                entries.push(Entry {
                    path: ev.path.clone(),
                    proj: 0,
                    lower,
                    name,
                    evs: Vec::new(),
                    last: 0,
                    agent: s.agent,
                    q: Q::None,
                    deleted: false,
                    disk: Disk::Unknown,
                    noise,
                    folder_gone: false,
                });
                entries.len() - 1
            });
            entries[n].evs.push((si as u32, ei as u32));
        }
    }
    for e in entries.iter_mut() {
        crate::sort::by_key(&mut e.evs, |&(s, i)| {
            let ev = &sessions[s as usize].evs[i as usize];
            (ev.ts, s, ev.off, ev.blk, i)
        });
        let &(s, i) = e.evs.last().unwrap();
        e.last = sessions[s as usize].evs[i as usize].ts;
        e.agent = sessions[s as usize].agent;
    }
    let mut ix = Index { sessions, projects: Vec::new(), entries, sources, millis: 0 };

    // Replay every changed file once so each row shows its real quality, not a guess.
    let replayed = AtomicUsize::new(0);
    let qs = {
        let view = &ix;
        par(view.entries.len(), |i| {
            let e = &view.entries[i];
            if let Some(&(n, last, q, del)) = q_cache.get(&e.lower) {
                if n == e.evs.len() as u32 && last == e.last {
                    return (Q::from(q), del);
                }
            }
            replayed.fetch_add(1, Ordering::Relaxed);
            crate::guard::run(crate::guard::file_key(&e.lower), || crate::replay::summary(view, e)).unwrap_or((Q::None, false))
        })
    };
    for (e, (q, del)) in ix.entries.iter_mut().zip(qs) {
        e.q = q;
        e.deleted = del;
    }
    check_disk(&mut ix.entries);
    if replayed.load(Ordering::Relaxed) > 0 || q_cache.len() != ix.entries.len() {
        let _ = save_files(&ix);
    }
    group_projects(&mut ix);
    ix.millis = millis + started.elapsed().as_millis();
    ix
}

/// The full scan the window uses: the catalog and the per-file index.
pub fn scan(extra: &[String], progress: &(dyn Fn(usize, usize) + Sync)) -> Index {
    index(catalog(extra, progress))
}

fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Folders too general to be a project on their own, such as a drive root or the home folder.
fn broad(dir: &str, home: &str) -> bool {
    let t = dir.trim_end_matches(is_sep);
    if t.len() <= 2 {
        return true;
    }
    let h = home.trim_end_matches(is_sep);
    let under = |n: &str| format!("{h}\\{n}");
    t == h
        || ["desktop", "documents", "downloads", "onedrive", "source", "source\\repos", "projects", "repos", "code", "dev", "src", "github"]
            .iter()
            .any(|n| t == under(n))
        || ["/home", "/users", "/mnt", "/root", "/tmp"].contains(&t)
        || (t.starts_with("/home/") || t.starts_with("/users/") || t.starts_with("/mnt/")) && t.matches('/').count() == 2
}

/// The deepest folder that holds every one of `paths`.
pub(crate) fn common_dir(paths: &[&str]) -> Option<String> {
    let first = paths.first()?.to_ascii_lowercase();
    let mut end = first.rfind(is_sep)?;
    for p in &paths[1..] {
        let p = p.to_ascii_lowercase();
        while !(p.len() > end && p.as_bytes()[end] == first.as_bytes()[end] && p[..end] == first[..end]) {
            end = first[..end].rfind(is_sep)?;
        }
    }
    Some(paths[0][..end].to_string())
}

/// Puts every file under the project it belongs to: the deepest folder an agent worked in that holds it,
/// or else the first folder below a general one like the home folder.
fn group_projects(ix: &mut Index) {
    let home = home().to_string_lossy().to_ascii_lowercase();
    let mut roots: HashSet<String> = HashSet::new();
    // Cursor logs have no working folder, so name those chats after the folder their files share.
    let mut named: Vec<(usize, String)> = Vec::new();
    for (si, s) in ix.sessions.iter().enumerate() {
        let dir = match normalize(&s.cwd) {
            Some(c) => Some(c),
            None if s.cwd.is_empty() => {
                let mut ps: Vec<&str> = s.evs.iter().map(|e| e.path.as_str()).collect();
                crate::sort::by(&mut ps, |a, b| a.cmp(b));
                ps.dedup();
                if ps.len() >= 2 {
                    common_dir(&ps)
                } else {
                    None
                }
            }
            None => None,
        };
        if let Some(d) = dir {
            if s.cwd.is_empty() {
                named.push((si, base_name(&d)));
            }
            let d = d.trim_end_matches(is_sep).to_ascii_lowercase();
            if !broad(&d, &home) {
                roots.insert(d);
            }
        }
    }
    for (si, n) in named {
        if !n.is_empty() {
            ix.sessions[si].project = n;
        }
    }
    let mut roots: Vec<String> = roots.into_iter().collect();
    crate::sort::by_key(&mut roots, |r| std::cmp::Reverse(r.len()));
    let mut ids: HashMap<String, u32> = HashMap::new();
    let mut projects: Vec<Project> = Vec::new();
    for e in ix.entries.iter_mut() {
        let lower_s = e.path.to_ascii_lowercase();
        let lower = lower_s.as_str();
        let dir_end = e.name.saturating_sub(1);
        let known = roots.iter().find(|r| lower.len() > r.len() && lower.starts_with(r.as_str()) && lower[r.len()..].starts_with(is_sep));
        let end = match known {
            Some(r) => r.len(),
            None => {
                let mut end = dir_end;
                for (i, c) in lower[..dir_end].char_indices() {
                    if is_sep(c) && i > 0 && !broad(&lower[..i], &home) {
                        end = i;
                        break;
                    }
                }
                end
            }
        };
        let root = e.path.get(..end).unwrap_or(&e.path);
        let id = *ids.entry(root.to_lowercase()).or_insert_with(|| {
            let name = base_name(root);
            projects.push(Project { root: root.to_string(), name: if name.is_empty() { root.to_string() } else { name } });
            projects.len() as u32 - 1
        });
        e.proj = id;
    }
    let mut count: HashMap<String, usize> = HashMap::new();
    for p in &projects {
        *count.entry(p.name.to_lowercase()).or_default() += 1;
    }
    for p in projects.iter_mut() {
        if count[&p.name.to_lowercase()] > 1 {
            let parent = Path::new(&p.root).parent().map(|x| base_name(&x.to_string_lossy())).unwrap_or_default();
            if !parent.is_empty() {
                p.name = format!("{} ({parent})", p.name);
            }
        }
    }
    ix.projects = projects;
}

// Hand-written binary caches keep startup near-instant without a database or serde derive.
// `sessions.bin` holds what the catalog needs, `files.bin` the per-file quality. Both are rebuilt if unreadable.
const SESSIONS_MAGIC: &[u8; 4] = b"TTS3";
const FILES_MAGIC: &[u8; 4] = b"TTF3";
/// Written into each cache. A cache from another version, or from before a change to how logs are read,
/// is thrown away and rebuilt, so an upgrade can never show stale results. Raise the number after such a change.
const CACHE_TAG: &str = concat!(env!("CARGO_PKG_VERSION"), "/6");

fn w_u32(o: &mut Vec<u8>, v: u32) {
    o.extend_from_slice(&v.to_le_bytes());
}
fn w_u64(o: &mut Vec<u8>, v: u64) {
    o.extend_from_slice(&v.to_le_bytes());
}
fn w_s(o: &mut Vec<u8>, s: &str) {
    w_u32(o, s.len() as u32);
    o.extend_from_slice(s.as_bytes());
}

struct R<'a>(&'a [u8], usize);
impl R<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.0.get(self.1..self.1.checked_add(n)?)?;
        self.1 += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    }
    fn s(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        Some(String::from_utf8_lossy(self.take(n)?).to_string())
    }
}

/// Writes a cache file through a temp file of its own, so two processes saving at once cannot mix their bytes.
fn write_cache(name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let dir = app_dir();
    fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    fs::File::create(&tmp)?.write_all(bytes)?;
    fs::rename(&tmp, dir.join(name)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

fn save_sessions(sessions: &[Session]) -> std::io::Result<()> {
    let mut o = Vec::with_capacity(1 << 20);
    o.extend_from_slice(SESSIONS_MAGIC);
    w_s(&mut o, CACHE_TAG);
    w_u32(&mut o, sessions.len() as u32);
    for s in sessions {
        w_s(&mut o, &s.file);
        w_u64(&mut o, s.size);
        w_u64(&mut o, s.mtime as u64);
        o.push(s.agent);
        o.push(s.sub as u8);
        w_s(&mut o, &s.title);
        w_s(&mut o, &s.cwd);
        w_s(&mut o, &s.project);
        for v in [s.prompts, s.rewound, s.compactions, s.tools, s.secrets] {
            w_u32(&mut o, v);
        }
        for v in [s.started as u64, s.ended as u64, s.talk] {
            w_u64(&mut o, v);
        }
        w_s(&mut o, &s.last_prompt);
        w_u32(&mut o, s.evs.len() as u32);
        for e in &s.evs {
            w_s(&mut o, &e.path);
            w_u64(&mut o, e.ts as u64);
            w_u64(&mut o, e.off);
            w_u32(&mut o, e.len);
            o.push(e.kind);
            o.extend_from_slice(&e.blk.to_le_bytes());
            w_s(&mut o, &e.extra);
        }
    }
    // The single cache file that versions before 0.3 wrote.
    let _ = fs::remove_file(app_dir().join("index.bin"));
    write_cache("sessions.bin", &o)
}

fn load_sessions() -> HashMap<String, Session> {
    fn read() -> Option<HashMap<String, Session>> {
        let mut raw = Vec::new();
        fs::File::open(app_dir().join("sessions.bin")).ok()?.read_to_end(&mut raw).ok()?;
        let mut r = R(&raw, 0);
        if r.take(4)? != SESSIONS_MAGIC || r.s()? != CACHE_TAG {
            return None;
        }
        let n = r.u32()?;
        // A count is only trusted as far as the bytes left could hold, so a damaged file cannot ask for gigabytes.
        let mut map = HashMap::with_capacity((n as usize).min(raw.len() / 64));
        for _ in 0..n {
            let mut s = Session { file: r.s()?, size: r.u64()?, mtime: r.u64()? as i64, agent: r.u8()?, ..Default::default() };
            if s.agent as usize >= agents::count() {
                return None;
            }
            s.sub = r.u8()? != 0;
            s.title = r.s()?;
            s.cwd = r.s()?;
            s.project = r.s()?;
            (s.prompts, s.rewound, s.compactions, s.tools, s.secrets) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?, r.u32()?);
            (s.started, s.ended, s.talk) = (r.u64()? as i64, r.u64()? as i64, r.u64()?);
            s.last_prompt = r.s()?;
            let c = r.u32()?;
            s.evs.reserve(c as usize);
            for _ in 0..c {
                let path = r.s()?;
                let (ts, off, len, kind) = (r.u64()? as i64, r.u64()?, r.u32()?, r.u8()?);
                let blk = u16::from_le_bytes(r.take(2)?.try_into().ok()?);
                s.evs.push(Ev { path, ts, off, len, kind, blk, extra: r.s()? });
            }
            map.insert(s.file.clone(), s);
        }
        Some(map)
    }
    read().unwrap_or_default()
}

fn save_files(ix: &Index) -> std::io::Result<()> {
    let mut o = Vec::with_capacity(1 << 20);
    o.extend_from_slice(FILES_MAGIC);
    w_s(&mut o, CACHE_TAG);
    w_u32(&mut o, ix.entries.len() as u32);
    for e in &ix.entries {
        w_s(&mut o, &e.lower);
        w_u32(&mut o, e.evs.len() as u32);
        w_u64(&mut o, e.last as u64);
        o.push(e.q as u8);
        o.push(e.deleted as u8);
    }
    write_cache("files.bin", &o)
}

type QCache = HashMap<String, (u32, i64, u8, bool)>;

fn load_files() -> QCache {
    fn read() -> Option<QCache> {
        let mut raw = Vec::new();
        fs::File::open(app_dir().join("files.bin")).ok()?.read_to_end(&mut raw).ok()?;
        let mut r = R(&raw, 0);
        if r.take(4)? != FILES_MAGIC || r.s()? != CACHE_TAG {
            return None;
        }
        let n = r.u32()?;
        let mut q = HashMap::with_capacity((n as usize).min(raw.len() / 20));
        for _ in 0..n {
            let k = r.s()?;
            let v = (r.u32()?, r.u64()? as i64, r.u8()?, r.u8()? != 0);
            q.insert(k, v);
        }
        Some(q)
    }
    read().unwrap_or_default()
}

/// Deletes the caches. Everything is rebuilt from the logs on the next scan.
pub fn clear_caches() {
    for f in ["sessions.bin", "files.bin", "index.bin"] {
        let _ = fs::remove_file(app_dir().join(f));
    }
    store::clear();
    // A rebuild is also a second chance for anything that could not be read before.
    crate::guard::clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_counts_only_where_the_file_system_counts_it() {
        assert!(same_file(r"C:\w\app\Makefile", r"c:\W\APP\makefile"), "Windows paths ignore case everywhere");
        assert_eq!(path_key(r"C:\W\A.py"), r"c:\w\a.py");
        let unix = same_file("/w/app/Makefile", "/w/app/makefile");
        assert_eq!(unix, cfg!(any(windows, target_os = "macos")), "Linux tells them apart");
        assert!(same_file("/w/app/a.py", "/w/app/a.py"));
    }
}
