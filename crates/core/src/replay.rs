//! Rebuilds each version of a file by replaying its logged events in order.

use crate::scan::{normalize, Entry, Ev, Index, Session, K_BACKUP, Q};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub struct Version {
    pub ts: i64,
    pub session: u32,
    pub off: u64,
    pub label: &'static str,
    pub q: Q,
    pub text: Option<Arc<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hunk {
    pub hint: Option<usize>,
    pub anchor: Option<String>,
    pub old: Vec<String>,
    pub new: Vec<String>,
}

/// One recorded change to a file, in the terms the replay understands. Agent modules produce these.
pub enum Op {
    Full { text: String, label: &'static str },
    Edit { old: String, new: String, all: bool, orig: Option<String>, hunks: Vec<Hunk> },
    Patch { hunks: Vec<Hunk> },
    Delete,
    Slice { text: String, start: usize, total: usize },
}

fn read_raw(s: &Session, ev: &Ev) -> Option<Vec<u8>> {
    let mut f = File::open(&s.file).ok()?;
    f.seek(SeekFrom::Start(ev.off)).ok()?;
    let mut b = vec![0; ev.len as usize];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

pub(crate) fn str_of(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn ops_for(s: &Session, ev: &Ev) -> Vec<Op> {
    if ev.kind == K_BACKUP {
        return match std::fs::read(&ev.extra).ok().and_then(|b| String::from_utf8(b).ok()) {
            Some(text) => vec![Op::Full { text, label: "Backup" }],
            None => vec![],
        };
    }
    let agent = crate::agents::get(s.agent);
    if let Some(records) = agent.records {
        // An edit history: the record as it finally stands, which may differ from the line at that offset.
        let settled = settled_records(s, records);
        return settled.iter().find(|(off, _)| *off == ev.off).map(|(_, v)| (agent.ops)(v, ev)).unwrap_or_default();
    }
    let Some(raw) = read_raw(s, ev) else { return vec![] };
    let Ok(v) = serde_json::from_slice::<Value>(&raw) else { return vec![] };
    (agent.ops)(&v, ev)
}

type Settled = Arc<Vec<(u64, Value)>>;

std::thread_local! {
    /// The last log settled on this thread. A file's events are replayed one after another, and many come
    /// from the same log, so this saves settling the same history again for each one.
    static SETTLED: std::cell::RefCell<Option<(String, u64, i64, Settled)>> = const { std::cell::RefCell::new(None) };
}

fn settled_records(s: &Session, records: crate::agents::Records) -> Settled {
    let hit = SETTLED.with(|c| {
        c.borrow().as_ref().filter(|(f, size, mtime, _)| *f == s.file && *size == s.size && *mtime == s.mtime).map(|x| x.3.clone())
    });
    if let Some(v) = hit {
        return v;
    }
    let v: Settled = Arc::new(std::fs::read(&s.file).map(|buf| records(&buf)).unwrap_or_default());
    SETTLED.with(|c| *c.borrow_mut() = Some((s.file.clone(), s.size, s.mtime, v.clone())));
    v
}

pub(crate) fn classify(l: &str, h: &mut Hunk) {
    let l = l.strip_suffix('\r').unwrap_or(l);
    match l.as_bytes().first() {
        Some(b'+') => h.new.push(l[1..].to_string()),
        Some(b'-') => h.old.push(l[1..].to_string()),
        Some(b' ') => {
            h.old.push(l[1..].to_string());
            h.new.push(l[1..].to_string());
        }
        Some(b'\\') => {}
        None => {
            h.old.push(String::new());
            h.new.push(String::new());
        }
        _ => {}
    }
}

/// Parses unified diffs and apply-patch bodies into hunks.
pub fn parse_hunks(body: &str) -> Vec<Hunk> {
    let mut out: Vec<Hunk> = Vec::new();
    let mut open = false;
    let mut lines: Vec<&str> = body.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    for l in lines {
        // File headers and git's own lines carry no change. Inside a hunk, a line that starts like one is content.
        if l.starts_with("diff --git") || (!open && (l.starts_with("--- ") || l.starts_with("+++ ") || l.starts_with("index "))) {
            continue;
        }
        if l.starts_with("*** End of File") {
            continue;
        }
        if l.starts_with("@@") {
            let mut h = Hunk { hint: None, anchor: None, old: vec![], new: vec![] };
            let rest = l.trim_start_matches('@').trim();
            if let Some(tail) = l.strip_prefix("@@ -") {
                h.hint = tail.split([',', ' ']).next().and_then(|n| n.parse().ok());
            } else if !rest.is_empty() {
                h.anchor = Some(rest.trim_end_matches('@').trim().to_string());
            }
            out.push(h);
            open = true;
            continue;
        }
        if out.is_empty() {
            out.push(Hunk { hint: None, anchor: None, old: vec![], new: vec![] });
            open = true;
        }
        classify(l, out.last_mut().unwrap());
    }
    out.retain(|h| !h.old.is_empty() || !h.new.is_empty());
    out
}

pub(crate) fn add_body(body: &str) -> String {
    let mut t = String::new();
    for l in body.split('\n') {
        if let Some(r) = l.strip_prefix('+') {
            t.push_str(r.strip_suffix('\r').unwrap_or(r));
            t.push('\n');
        }
    }
    t
}

pub(crate) fn same_path(raw: &str, path: &str) -> bool {
    normalize(raw).is_some_and(|p| crate::scan::same_file(&p, path))
}

/// Applies a string replacement, tolerating CRLF differences between the log and the file.
pub fn apply_edit(base: &str, old: &str, new: &str, all: bool) -> Option<String> {
    if old.is_empty() {
        return None;
    }
    let run = |o: &str, n: &str| -> Option<String> {
        let count = base.matches(o).count();
        if count == 0 || (count > 1 && !all) {
            return None;
        }
        Some(if all { base.replace(o, n) } else { base.replacen(o, n, 1) })
    };
    if let Some(r) = run(old, new) {
        return Some(r);
    }
    if base.contains("\r\n") && !old.contains('\r') {
        return run(&old.replace('\n', "\r\n"), &new.replace('\n', "\r\n"));
    }
    if !base.contains('\r') && old.contains('\r') {
        return run(&old.replace("\r\n", "\n"), &new.replace("\r\n", "\n"));
    }
    None
}

/// Applies diff hunks by matching their old lines, using line numbers only to pick between duplicates.
pub fn apply_hunks(base: &str, hunks: &[Hunk]) -> Option<String> {
    let eol = if base.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = base.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect();
    let mut cursor = 0usize;
    let mut drift = 0isize;
    for h in hunks {
        if let Some(a) = &h.anchor {
            if let Some(i) = (cursor..lines.len()).find(|&i| lines[i].trim() == a.trim()) {
                cursor = i;
            }
        }
        let at = if h.old.is_empty() {
            match h.hint {
                Some(n) => ((n as isize + drift).max(0) as usize).min(lines.len()),
                None => lines.len().saturating_sub(usize::from(lines.last().is_some_and(|l| l.is_empty()))),
            }
        } else {
            let fits = |i: usize| i + h.old.len() <= lines.len() && lines[i..i + h.old.len()] == h.old[..];
            let matches: Vec<usize> = (cursor..lines.len()).filter(|&i| fits(i)).collect();
            match h.hint {
                Some(n) => {
                    let want = (n as isize - 1 + drift).max(0) as usize;
                    *matches.iter().min_by_key(|&&i| i.abs_diff(want))?
                }
                None => *matches.first()?,
            }
        };
        lines.splice(at..at + h.old.len(), h.new.iter().cloned());
        cursor = at + h.new.len();
        drift += h.new.len() as isize - h.old.len() as isize;
    }
    Some(lines.join(eol))
}

fn same_text(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let n = |s: &str| s.replace("\r\n", "\n");
    n(a).trim_end() == n(b).trim_end()
}

#[derive(Default)]
struct Stitch {
    parts: BTreeMap<usize, String>,
    total: usize,
}

impl Stitch {
    fn add(&mut self, text: &str, start: usize, total: usize) {
        self.total = self.total.max(total);
        for (i, l) in text.split('\n').enumerate() {
            self.parts.insert(start.max(1) + i, l.strip_suffix('\r').unwrap_or(l).to_string());
        }
    }
    fn render(&self) -> (String, bool) {
        let mut out = String::new();
        let mut next = 1;
        let mut gaps = false;
        for (&n, l) in &self.parts {
            if n > next {
                gaps = true;
                out.push_str(&format!("[... lines {}-{} are not in the transcript ...]\n", next, n - 1));
            }
            out.push_str(l);
            out.push('\n');
            next = n + 1;
        }
        if self.total >= next {
            gaps = true;
            out.push_str(&format!("[... lines {}-{} are not in the transcript ...]\n", next, self.total));
        }
        (out, !gaps)
    }
}

/// Every version of a file that the logs hold, oldest first. A file the rebuild failed on before is skipped,
/// and a failure now costs only this file (see `guard`).
pub fn replay(ix: &Index, e: &Entry) -> Vec<Version> {
    crate::guard::run(crate::guard::file_key(&e.lower), || rebuild(ix, e)).unwrap_or_default()
}

fn rebuild(ix: &Index, e: &Entry) -> Vec<Version> {
    let mut out: Vec<Version> = Vec::new();
    let mut cur: Option<Arc<String>> = None;
    let mut q = Q::None;
    let mut fragment = false;
    let mut stitch = Stitch::default();

    for &(si, ei) in &e.evs {
        let s = &ix.sessions[si as usize];
        let ev = &s.evs[ei as usize];
        for op in ops_for(s, ev) {
            let mut push = |text: Option<Arc<String>>, q: Q, label: &'static str| {
                out.push(Version { ts: ev.ts, session: si, off: ev.off, label, q, text });
            };
            match op {
                Op::Full { text, label } => {
                    fragment = false;
                    match &cur {
                        Some(c) if same_text(c, &text) => {
                            q = Q::Exact;
                            if let Some(last) = out.iter_mut().rev().find(|v| v.text.is_some()) {
                                last.q = Q::Exact;
                            }
                        }
                        _ => {
                            let t = Arc::new(text);
                            cur = Some(t.clone());
                            q = Q::Exact;
                            push(Some(t), q, label);
                        }
                    }
                }
                Op::Edit { old, new, all, orig, hunks } => {
                    if let Some(o) = orig {
                        if let Some(r) = apply_edit(&o, &old, &new, all).or_else(|| apply_hunks(&o, &hunks)) {
                            // The log recorded the file before the edit, so this result is certain.
                            let t = Arc::new(r);
                            fragment = false;
                            cur = Some(t.clone());
                            q = Q::Exact;
                            push(Some(t), q, "Edit");
                            continue;
                        }
                    }
                    match cur.clone().filter(|_| !fragment) {
                        Some(c) => {
                            let r =
                                apply_edit(&c, &old, &new, all).or_else(|| if hunks.is_empty() { None } else { apply_hunks(&c, &hunks) });
                            match r {
                                Some(r) => {
                                    let t = Arc::new(r);
                                    cur = Some(t.clone());
                                    q = q.max(Q::Replayed);
                                    push(Some(t), q, "Edit");
                                }
                                None => {
                                    q = Q::Partial;
                                    push(Some(c), q, "Edit (did not apply)");
                                }
                            }
                        }
                        None => {
                            let mut t = cur.as_deref().cloned().unwrap_or_default();
                            match apply_edit(&t, &old, &new, all) {
                                Some(r) => t = r,
                                None => {
                                    if !t.is_empty() {
                                        t.push_str("\n[... gap ...]\n");
                                    }
                                    t.push_str(&new);
                                }
                            }
                            let t = Arc::new(t);
                            fragment = true;
                            cur = Some(t.clone());
                            q = Q::Partial;
                            push(Some(t), q, "Edit (fragment)");
                        }
                    }
                }
                Op::Patch { hunks } => match cur.clone().filter(|_| !fragment) {
                    Some(c) => match apply_hunks(&c, &hunks) {
                        Some(r) => {
                            let t = Arc::new(r);
                            cur = Some(t.clone());
                            q = q.max(Q::Replayed);
                            push(Some(t), q, "Patch");
                        }
                        None => {
                            q = Q::Partial;
                            push(Some(c), q, "Patch (did not apply)");
                        }
                    },
                    None => {
                        let mut t = cur.as_deref().cloned().unwrap_or_default();
                        for h in &hunks {
                            if !t.is_empty() {
                                t.push_str("[... gap ...]\n");
                            }
                            for l in &h.new {
                                t.push_str(l);
                                t.push('\n');
                            }
                        }
                        let t = Arc::new(t);
                        fragment = true;
                        cur = Some(t.clone());
                        q = Q::Partial;
                        push(Some(t), q, "Patch (fragment)");
                    }
                },
                Op::Delete => {
                    push(None, q, "Delete");
                }
                Op::Slice { text, start, total } => {
                    if q == Q::Exact || q == Q::Replayed {
                        continue;
                    }
                    stitch.add(&text, start, total);
                    let (t, whole) = stitch.render();
                    let t = Arc::new(t);
                    fragment = !whole;
                    cur = Some(t.clone());
                    q = if whole { Q::Replayed } else { Q::Partial };
                    push(Some(t), q, "Read (part)");
                }
            }
        }
    }
    out
}

/// The best version's quality, and whether the file ends deleted. The caller guards it.
pub fn summary(ix: &Index, e: &Entry) -> (Q, bool) {
    let v = rebuild(ix, e);
    let q = v.iter().rev().find(|x| x.text.is_some()).map(|x| x.q).unwrap_or(Q::None);
    (q, v.last().is_some_and(|x| x.text.is_none()))
}

pub fn latest(v: &[Version]) -> Option<(&Arc<String>, Q)> {
    v.iter().rev().find_map(|x| x.text.as_ref().map(|t| (t, x.q)))
}

/// Maps an original path to a location inside `root`. Refuses anything that could escape it.
pub fn target_for(root: &Path, original: &str) -> Option<PathBuf> {
    let mut out = root.to_path_buf();
    let mut any = false;
    for part in original.split(['\\', '/']).filter(|p| !p.is_empty()) {
        let clean: String = part.chars().filter(|c| !matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*') && !c.is_control()).collect();
        let clean = clean.trim_end_matches(['.', ' ']).to_string();
        if clean.is_empty() || part == ".." || part == "." {
            return None;
        }
        out.push(clean);
        any = true;
    }
    if !any || out.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    Some(out)
}

/// Returns a path that doesn't exist yet, so a restore can never overwrite anything.
pub fn unique(p: PathBuf) -> PathBuf {
    if !p.exists() {
        return p;
    }
    for n in 1.. {
        let mut name = p.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".restored-{n}"));
        let c = p.with_file_name(name);
        if !c.exists() {
            return c;
        }
    }
    unreachable!()
}

/// Writes `bytes` to `p`, or to the first free name `unique` gives, creating the file only if nothing is
/// there at that moment, so a file that appears in between is not replaced either. Returns where it went.
pub fn write_new(p: PathBuf, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    for _ in 0..1000 {
        let target = unique(p.clone());
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(mut f) => {
                f.write_all(bytes)?;
                return Ok(target);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free name"))
}

/// Diffs two texts line by line. Returns (kind, line), where kind is ' ', '+', '-' or '@'.
pub fn diff(a: &str, b: &str) -> Vec<(char, String)> {
    let al: Vec<&str> = a.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let bl: Vec<&str> = b.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let mut pre = 0;
    while pre < al.len() && pre < bl.len() && al[pre] == bl[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < al.len() - pre && suf < bl.len() - pre && al[al.len() - 1 - suf] == bl[bl.len() - 1 - suf] {
        suf += 1;
    }
    let (am, bm) = (&al[pre..al.len() - suf], &bl[pre..bl.len() - suf]);
    let mut script: Vec<(char, &str)> = al[..pre].iter().map(|l| (' ', *l)).collect();
    script.extend(myers(am, bm));
    script.extend(al[al.len() - suf..].iter().map(|l| (' ', *l)));

    const CONTEXT: usize = 3;
    let mut keep = vec![false; script.len()];
    for (i, (k, _)) in script.iter().enumerate() {
        if *k != ' ' {
            for slot in keep.iter_mut().take((i + CONTEXT + 1).min(script.len())).skip(i.saturating_sub(CONTEXT)) {
                *slot = true;
            }
        }
    }
    let mut out = Vec::new();
    let mut gap = true;
    let (mut x, mut y) = (1usize, 1usize);
    for (i, (k, l)) in script.iter().enumerate() {
        if keep[i] {
            if gap {
                out.push(('@', format!("@@ line {x} -> {y} @@")));
            }
            out.push((*k, l.to_string()));
            gap = false;
        } else {
            gap = true;
        }
        match k {
            ' ' => {
                x += 1;
                y += 1;
            }
            '-' => x += 1,
            _ => y += 1,
        }
    }
    out
}

fn myers<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<(char, &'a str)> {
    let replace_all = || a.iter().map(|l| ('-', *l)).chain(b.iter().map(|l| ('+', *l))).collect::<Vec<_>>();
    let (n, m) = (a.len() as isize, b.len() as isize);
    let limit = (n + m).min(3000);
    if n == 0 || m == 0 || n + m > 40_000 {
        return replace_all();
    }
    let off = limit + 1;
    let mut v = vec![0isize; (2 * off + 2) as usize];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    for d in 0..=limit {
        trace.push(v[(off - d - 1).max(0) as usize..=((off + d + 1) as usize).min(v.len() - 1)].to_vec());
        let mut k = -d;
        while k <= d {
            let i = (k + off) as usize;
            let mut x = if k == -d || (k != d && v[i - 1] < v[i + 1]) { v[i + 1] } else { v[i - 1] + 1 };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[i] = x;
            if x >= n && y >= m {
                return backtrack(a, b, &trace, off, d);
            }
            k += 2;
        }
    }
    replace_all()
}

fn backtrack<'a>(a: &[&'a str], b: &[&'a str], trace: &[Vec<isize>], off: isize, end: isize) -> Vec<(char, &'a str)> {
    let (mut x, mut y) = (a.len() as isize, b.len() as isize);
    let mut rev = Vec::new();
    for d in (0..=end).rev() {
        let snap = &trace[d as usize];
        let base = (off - d - 1).max(0);
        let at = |k: isize| snap[((k + off) - base) as usize];
        let k = x - y;
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) { k + 1 } else { k - 1 };
        let prev_x = at(prev_k);
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            rev.push((' ', a[x as usize]));
        }
        if d > 0 {
            if x == prev_x {
                y -= 1;
                rev.push(('+', b[y as usize]));
            } else {
                x -= 1;
                rev.push(('-', a[x as usize]));
            }
        }
        x = prev_x.max(0).min(x);
        y = prev_y.max(0).min(y);
    }
    rev.reverse();
    rev
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Disk;

    #[test]
    fn edit_handles_crlf_and_uniqueness() {
        assert_eq!(apply_edit("a\r\nb\r\nc", "a\nb", "x\ny", false).unwrap(), "x\r\ny\r\nc");
        assert!(apply_edit("aa", "a", "b", false).is_none());
        assert_eq!(apply_edit("aa", "a", "b", true).unwrap(), "bb");
        assert!(apply_edit("abc", "", "x", false).is_none());
    }

    #[test]
    fn unified_diff_applies() {
        let h = parse_hunks("--- a\n+++ b\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n");
        assert_eq!(apply_hunks("one\ntwo\nthree\n", &h).unwrap(), "one\nTWO\nthree\n");
    }

    #[test]
    fn apply_patch_format_with_anchor() {
        let h = parse_hunks("@@ def b():\n x = 1\n-y = 2\n+y = 3\n");
        let base = "def a():\nx = 1\ny = 2\ndef b():\nx = 1\ny = 2\n";
        assert_eq!(apply_hunks(base, &h).unwrap(), "def a():\nx = 1\ny = 2\ndef b():\nx = 1\ny = 3\n");
    }

    #[test]
    fn mismatched_hunk_fails_instead_of_guessing() {
        let h = parse_hunks("@@ -1,1 +1,1 @@\n-missing\n+new\n");
        assert!(apply_hunks("one\n", &h).is_none());
    }

    #[test]
    fn diff_reports_changes() {
        let d = diff("a\nb\nc\n", "a\nx\nc\n");
        assert!(d.contains(&('-', "b".to_string())));
        assert!(d.contains(&('+', "x".to_string())));
        assert!(diff("same\n", "same\n").iter().all(|(k, _)| *k != '+' && *k != '-'));
    }

    #[test]
    fn diff_handles_disjoint_and_empty() {
        assert_eq!(diff("", "a\n").iter().filter(|(k, _)| *k == '+').count(), 1);
        let d = diff("p\nq\nr\ns\n", "w\nq\nz\ns\ny\n");
        let rebuilt: Vec<&str> = d.iter().filter(|(k, _)| *k == ' ' || *k == '+').map(|(_, l)| l.as_str()).collect();
        assert_eq!(rebuilt, vec!["w", "q", "z", "s", "y", ""]);
    }

    #[test]
    fn restore_paths_cannot_escape() {
        let r = Path::new("C:\\out");
        // Built with this system's separator, so the test holds on every system.
        assert_eq!(target_for(r, "D:\\a\\b.txt").unwrap(), r.join("D").join("a").join("b.txt"));
        assert_eq!(target_for(r, "/home/me/a/b.txt").unwrap(), r.join("home").join("me").join("a").join("b.txt"));
        assert!(target_for(r, "D:\\a\\..\\..\\evil.txt").is_none());
        assert!(target_for(r, "/etc/../x").is_none());
    }

    #[test]
    fn restore_never_reuses_an_existing_path() {
        let dir = std::env::temp_dir().join(format!("ttk-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.txt");
        assert_eq!(unique(p.clone()), p);
        std::fs::write(&p, "keep").unwrap();
        let next = unique(p.clone());
        assert_eq!(next, dir.join("a.txt.restored-1"));
        std::fs::write(&next, "new").unwrap();
        assert_eq!(unique(p.clone()), dir.join("a.txt.restored-2"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "keep");
        // Writing never replaces either.
        let third = write_new(p.clone(), b"third").unwrap();
        assert!(third != p && third != next);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "keep");
        std::fs::remove_file(&third).unwrap();
        std::fs::remove_file(&next).unwrap();
        std::fs::remove_file(&p).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn stitch_reports_gaps() {
        let mut s = Stitch::default();
        s.add("a\nb", 1, 4);
        assert!(!s.render().1);
        s.add("c\nd", 3, 4);
        assert!(s.render().1);
    }

    /// Run with: cargo test --release accuracy -- --ignored --nocapture
    /// Compares rebuilt files with the real files still on disk. Prints counts only.
    #[test]
    #[ignore]
    fn accuracy() {
        let ix = crate::scan::scan(&[], &|_, _| {});
        println!("scan {} ms, {} sessions, {} paths", ix.millis, ix.sessions.len(), ix.entries.len());
        let mut per: BTreeMap<(u8, &'static str), (u32, u32)> = BTreeMap::new();
        let mut missing: BTreeMap<(u8, &'static str), u32> = BTreeMap::new();
        for e in &ix.entries {
            if e.disk == Disk::Missing && !e.noise {
                *missing.entry((e.agent, e.q.name())).or_default() += 1;
            }
            if e.disk != Disk::Present || e.noise {
                continue;
            }
            let v = replay(&ix, e);
            let Some((t, q)) = latest(&v) else { continue };
            let Ok(disk) = std::fs::read(&e.path) else { continue };
            let Ok(disk) = String::from_utf8(disk) else { continue };
            let slot = per.entry((e.agent, q.name())).or_default();
            slot.1 += 1;
            if same_text(t, &disk) {
                slot.0 += 1;
            }
        }
        println!("still on disk, rebuilt == disk (agent, quality): matched/total");
        for ((a, q), (ok, n)) in &per {
            println!("  {} {q}: {ok}/{n}", crate::agents::get(*a).name);
        }
        println!("missing from disk, excluding temp and agent folders:");
        for ((a, q), n) in &missing {
            println!("  {} {q}: {n}", crate::agents::get(*a).name);
        }
    }
}
