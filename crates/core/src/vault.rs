//! The vault keeps a copy of every transcript so an agent's own cleanup can't take it away.
//!
//! Files are kept as hard links where possible: a second name for the same file. A link costs no disk space,
//! stays in step while the agent appends to a log, and survives when the agent deletes the original. On
//! another drive it is a plain copy.
//!
//! A link also follows a change made in place. That is harmless for a log that only grows, and for files
//! written once, but some agents write a file again whole, Cline's JSON task files for one, and a link would
//! lose whatever such a rewrite removed. So a file of a kind that agents rewrite (JSON, YAML, Markdown) and
//! that changed in the last 30 days is copied, and copied again when it changes. One that has not changed
//! for longer is taken to be finished and is linked, which keeps old chats from costing disk space. For
//! appended logs and finished files, the vault protects against deletion, not against something rewriting
//! them.

use crate::agents;
use crate::paths::data_dir;
use crate::settings;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub fn default_dir() -> PathBuf {
    data_dir().join("vault")
}

pub fn dir() -> PathBuf {
    let s = settings::get();
    if s.vault_dir.is_empty() {
        default_dir()
    } else {
        PathBuf::from(s.vault_dir)
    }
}

#[derive(Default, Debug, Clone)]
pub struct Report {
    /// Another update of the vault was running, so this one did nothing.
    pub busy: bool,
    pub added: usize,
    pub kept: usize,
    pub failed: usize,
    /// Kept transcripts whose original the agent has deleted, per agent.
    pub orphans: Vec<usize>,
    pub bytes_copied: u64,
}

impl Report {
    pub fn orphan_total(&self) -> usize {
        self.orphans.iter().sum()
    }
}

/// Whether agents write this kind of file again whole, in place: JSON documents, YAML and Markdown.
fn rewritten(p: &Path) -> bool {
    p.extension().is_some_and(|x| ["json", "yaml", "yml", "md"].iter().any(|e| x.eq_ignore_ascii_case(e)))
}

/// Days without a change after which a rewritten file is taken to be finished.
const SETTLED_DAYS: i64 = 30;

/// Whether to keep `src` as a copy rather than a link: a rewritten file that changed recently, which its
/// agent may write again.
fn copy_it(src: &Path) -> bool {
    if !rewritten(src) {
        return false;
    }
    let changed = fs::metadata(src).map(|m| stamp(&m).1 as i64).unwrap_or(0);
    crate::paths::now_ms() - changed < SETTLED_DAYS * 24 * 3600 * 1000
}

/// Makes `dst`, which matches `src`, a link to it or a copy of it, by writing the new one beside it and
/// moving it into place. Does nothing to a kept file that differs from its original.
fn replace(src: &Path, dst: &Path, link: bool) -> bool {
    match (fs::metadata(src), fs::metadata(dst)) {
        (Ok(s), Ok(d)) if stamp(&s) == stamp(&d) => {}
        _ => return false,
    }
    let mut tmp = dst.as_os_str().to_os_string();
    tmp.push(".ttk-copy");
    let tmp = PathBuf::from(tmp);
    let _ = fs::remove_file(&tmp);
    if keep(src, &tmp, link).is_some() && fs::rename(&tmp, dst).is_ok() {
        return true;
    }
    let _ = fs::remove_file(&tmp);
    false
}

/// The kept files that are copies of a file still being rewritten, listed in `copies.txt` in the vault, so
/// each can become a link again once its original has settled.
struct Copies {
    root: PathBuf,
    set: std::collections::BTreeSet<String>,
    changed: bool,
}

impl Copies {
    fn load(root: &Path) -> Copies {
        let set =
            fs::read_to_string(root.join("copies.txt")).unwrap_or_default().lines().map(str::to_string).filter(|l| !l.is_empty()).collect();
        Copies { root: root.to_path_buf(), set, changed: false }
    }

    fn save(&self) {
        if self.changed && self.root.is_dir() {
            // Through a file of this process's own, so ttk and the app saving at once cannot mix their lines.
            let text: String = self.set.iter().map(|l| format!("{l}\n")).collect();
            let tmp = self.root.join(format!("copies.{}.tmp", std::process::id()));
            if fs::write(&tmp, text).is_err() || fs::rename(&tmp, self.root.join("copies.txt")).is_err() {
                let _ = fs::remove_file(&tmp);
            }
        }
    }

    fn key(&self, dst: &Path) -> Option<String> {
        dst.strip_prefix(&self.root).ok().map(|r| r.to_string_lossy().replace('\\', "/"))
    }

    fn mark(&mut self, key: String, copy: bool) {
        self.changed |= if copy { self.set.insert(key) } else { self.set.remove(&key) };
    }
}

/// Keeps one file, and moves it between a copy and a link as its original starts or stops changing.
fn keep_file(src: &Path, dst: &Path, r: &mut Report, copies: &mut Copies) {
    let wrote = keep_one(src, dst, r);
    let Some(key) = copies.key(dst) else { return };
    let listed = copies.set.contains(&key);
    if copy_it(src) {
        // Just copied, or a link to a file that has started changing again.
        if wrote || listed || replace(src, dst, false) {
            copies.mark(key, true);
        }
    } else if listed && (wrote || replace(src, dst, true)) {
        copies.mark(key, false);
    }
}

/// The vault's format. Before 3, files that agents rewrite in place were linked like everything else.
const FORMAT: &str = "3";

/// Links every file that agents rewrite in a vault of an earlier format back to its original, once, where
/// the two still match, and forgets which were copies. The next update copies the ones still changing.
/// `original` gives a kept file's original.
fn upgrade(vault: &Path, original: impl Fn(&Path) -> Option<PathBuf>) {
    let mark = vault.join("format");
    if !vault.is_dir() || fs::read_to_string(&mark).is_ok_and(|t| t.trim() == FORMAT) {
        return;
    }
    let mut files = Vec::new();
    crate::scan::walk_all(vault, &mut files, 0);
    for f in files.iter().filter(|f| rewritten(f)) {
        if let Some(live) = original(f) {
            replace(&live, f, true);
        }
    }
    let _ = fs::remove_file(vault.join("copies.txt"));
    let _ = fs::write(&mark, format!("{FORMAT}\n"));
}

fn stamp(m: &fs::Metadata) -> (u64, u128) {
    (m.len(), m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis()).unwrap_or(0))
}

/// Brings one kept file up to date, and says whether it wrote it.
fn keep_one(src: &Path, dst: &Path, r: &mut Report) -> bool {
    let Ok(sm) = fs::metadata(src) else { return false };
    let Ok(dm) = fs::metadata(dst) else {
        match dst.parent().filter(|p| fs::create_dir_all(p).is_ok()).and_then(|_| keep(src, dst, !copy_it(src))) {
            Some(copied) => {
                r.added += 1;
                r.kept += 1;
                r.bytes_copied += copied;
                return true;
            }
            None => r.failed += 1,
        }
        return false;
    };
    // A link always has its original's size and time, so a match means it is the same file or an equal copy.
    // A copy is given its original's time when it is made, so a rewrite shows as a different time or size.
    if stamp(&sm) == stamp(&dm) {
        r.kept += 1;
        return false;
    }
    // They differ: this is a plain copy that fell behind, or the agent replaced the original with a new file.
    let old = dst.with_extension("ttk-old");
    if fs::rename(dst, &old).is_err() {
        r.failed += 1;
        return false;
    }
    match keep(src, dst, !copy_it(src)) {
        Some(copied) => {
            // The new file does not carry on from what the vault had: it was replaced, cut back or rewritten.
            // Keep the old copy beside it, so nothing the vault held is lost.
            if !continues(&old, dst) {
                let mut n = 1;
                let prev = loop {
                    let mut name = dst.file_name().unwrap_or_default().to_os_string();
                    name.push(format!(".earlier-{n}"));
                    let p = dst.with_file_name(name);
                    if !p.exists() {
                        break p;
                    }
                    n += 1;
                };
                let _ = fs::rename(&old, prev);
            } else {
                let _ = fs::remove_file(&old);
            }
            r.kept += 1;
            r.bytes_copied += copied;
            true
        }
        None => {
            let _ = fs::rename(&old, dst);
            r.failed += 1;
            false
        }
    }
}

/// Whether the file at `new` carries on from the one at `old`: it holds everything `old` held, in the same
/// place, apart from a closing bracket or two that a JSON document ends with before more is added. Files up
/// to 16 MB are compared in full; beyond that the first and last megabyte of the old one.
fn continues(old: &Path, new: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let (Ok(o), Ok(n)) = (fs::File::open(old), fs::File::open(new)) else { return false };
    let (Ok(om), Ok(nm)) = (o.metadata(), n.metadata()) else { return false };
    if om.len() > nm.len() {
        return false;
    }
    // How much of the old file's end to leave out: trailing space and the brackets that close a document.
    let read_at = |mut f: &fs::File, at: u64, len: usize| -> Option<Vec<u8>> {
        let mut b = vec![0; len];
        f.seek(SeekFrom::Start(at)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    let tail_len = om.len().min(64) as usize;
    let Some(tail) = read_at(&o, om.len() - tail_len as u64, tail_len) else { return false };
    let closing = tail.iter().rev().take_while(|c| c.is_ascii_whitespace() || matches!(c, b']' | b'}')).count() as u64;
    let end = om.len() - closing;
    const WHOLE: u64 = 16 << 20;
    const PART: u64 = 1 << 20;
    let spans: Vec<(u64, u64)> = if end <= WHOLE { vec![(0, end)] } else { vec![(0, PART), (end - PART, end)] };
    spans.into_iter().all(|(a, z)| {
        let len = (z - a) as usize;
        matches!((read_at(&o, a, len), read_at(&n, a, len)), (Some(x), Some(y)) if x == y)
    })
}

/// Held while the vault is updated, so two updates (the app's and a `ttk` command's) never work on the same
/// files at once. One left behind by a process that ended is taken over after ten minutes.
struct Lock(PathBuf);

impl Lock {
    fn take(vault: &Path) -> Option<Lock> {
        let p = vault.join(".lock");
        fs::create_dir_all(vault).ok()?;
        for _ in 0..2 {
            match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
                Ok(_) => return Some(Lock(p)),
                Err(_) => {
                    let age = fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
                    if age.is_some_and(|a| a.as_secs() > 600) {
                        let _ = fs::remove_file(&p);
                    } else {
                        return None;
                    }
                }
            }
        }
        None
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Brings the vault up to date. Never deletes anything already kept.
pub fn sync() -> Report {
    let vault = dir();
    let Some(_lock) = Lock::take(&vault) else {
        return Report { busy: true, orphans: vec![0; agents::count()], ..Default::default() };
    };
    upgrade(&vault, |f| origin(f).map(|(_, live)| live));
    let mut copies = Copies::load(&vault);
    let on = settings::get().agents;
    let mut r = Report { orphans: vec![0; agents::count()], ..Default::default() };
    for (i, a) in agents::ALL.iter().enumerate() {
        if !on.get(i).copied().unwrap_or(true) {
            continue;
        }
        let home = (a.home)();
        let vroot = vault.join(a.id);
        let mut logs = Vec::new();
        (a.transcripts)(&home, &mut logs);
        for f in &logs {
            if let Ok(rel) = f.strip_prefix(&home) {
                keep_file(f, &vroot.join(rel), &mut r, &mut copies);
            }
        }
        let mut side = Vec::new();
        (a.side_files)(&home, &mut side);
        for f in &side {
            if let Ok(rel) = f.strip_prefix(&home) {
                keep_file(f, &vroot.join(rel), &mut r, &mut copies);
            }
        }
        let mut kept = Vec::new();
        (a.transcripts)(&vroot, &mut kept);
        r.orphans[i] = kept.iter().filter(|k| k.strip_prefix(&vroot).is_ok_and(|rel| !home.join(rel).exists())).count();
    }
    copies.save();
    // Everything this version wrote is in the current format.
    if vault.is_dir() && !vault.join("format").exists() {
        let _ = fs::write(vault.join("format"), format!("{FORMAT}\n"));
    }
    r
}

/// Links `dst` to `src` when `link` is true and the two are on one drive, or else copies it. Returns the
/// bytes that had to be copied (0 for a link).
///
/// A copy is written to a new file of this process's own and then moved into place. Copying straight onto
/// `dst` would, if `dst` had meanwhile become a link to `src`, empty the agent's own file.
fn keep(src: &Path, dst: &Path, link: bool) -> Option<u64> {
    if link && fs::hard_link(src, dst).is_ok() {
        return Some(0);
    }
    let mut tmp = dst.as_os_str().to_os_string();
    tmp.push(format!(".{}.ttk-tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let _ = fs::remove_file(&tmp);
    let copied = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut out| std::io::copy(&mut fs::File::open(src)?, &mut out).map(|n| (n, out)));
    let Ok((n, out)) = copied else {
        let _ = fs::remove_file(&tmp);
        return None;
    };
    // Give the copy its original's time, so the next update can tell it is still current.
    if let Ok(t) = fs::metadata(src).and_then(|m| m.modified()) {
        let _ = out.set_modified(t);
    }
    drop(out);
    if fs::rename(&tmp, dst).is_err() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    Some(n)
}

/// The agent a kept file belongs to, and where its original was.
fn origin(vault_file: &Path) -> Option<(u8, PathBuf)> {
    let vault = dir();
    agents::ALL
        .iter()
        .enumerate()
        .find_map(|(i, a)| vault_file.strip_prefix(vault.join(a.id)).ok().map(|rel| (i as u8, (a.home)().join(rel))))
}

/// Puts a kept transcript back where its agent expects it, so the agent can resume it. Never overwrites.
pub fn put_back(vault_file: &Path) -> Option<PathBuf> {
    let (_, live) = origin(vault_file)?;
    if live.exists() {
        return Some(live);
    }
    fs::create_dir_all(live.parent()?).ok()?;
    // Created only if nothing is there yet, so an agent writing the same file meanwhile wins.
    let mut out = fs::OpenOptions::new().write(true).create_new(true).open(&live).ok()?;
    std::io::copy(&mut fs::File::open(vault_file).ok()?, &mut out).ok()?;
    Some(live)
}

pub fn is_kept(file: &str) -> bool {
    let v = dir().to_string_lossy().to_lowercase();
    !v.is_empty() && file.to_lowercase().starts_with(&v)
}

/// Days after which Claude Code deletes chats, from its user settings. Its default is 30.
pub fn claude_cleanup_days() -> i64 {
    let p = (agents::claude::AGENT.home)().join("settings.json");
    let v = fs::read(p).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    v.and_then(|v| v["cleanupPeriodDays"].as_i64()).filter(|&d| d > 0).unwrap_or(30)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ttk-vault-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn hard_links_survive_deleting_the_original() {
        let d = temp("link");
        let (a, b) = (d.join("a.jsonl"), d.join("b.jsonl"));
        fs::write(&a, "one\n").unwrap();
        assert_eq!(keep(&a, &b, true), Some(0));
        use std::io::Write;
        fs::OpenOptions::new().append(true).open(&a).unwrap().write_all(b"two\n").unwrap();
        fs::remove_file(&a).unwrap();
        assert_eq!(fs::read_to_string(&b).unwrap(), "one\ntwo\n");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_replaced_original_is_kept_alongside_the_earlier_one() {
        let d = temp("replace");
        let (src, dst) = (d.join("live").join("s.jsonl"), d.join("vault").join("s.jsonl"));
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        fs::write(&src, "a long first version\n").unwrap();
        let mut r = Report::default();
        keep_one(&src, &dst, &mut r);
        assert_eq!((r.added, r.kept), (1, 1));
        keep_one(&src, &dst, &mut r);
        assert_eq!((r.added, r.kept), (1, 2));
        // The agent deletes the log and writes a new, shorter file under the same name.
        fs::remove_file(&src).unwrap();
        fs::write(&src, "short\n").unwrap();
        keep_one(&src, &dst, &mut r);
        assert_eq!(fs::read_to_string(&dst).unwrap(), "short\n");
        assert_eq!(fs::read_to_string(d.join("vault").join("s.jsonl.earlier-1")).unwrap(), "a long first version\n");
        assert_eq!(r.failed, 0);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_that_grows_replaces_its_copy_and_one_that_was_rewritten_is_kept_too() {
        let d = temp("grow");
        let (src, dst) = (d.join("live").join("task.json"), d.join("vault").join("task.json"));
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        fs::write(&src, "[{\"a\":1}]").unwrap();
        let mut r = Report::default();
        keep_one(&src, &dst, &mut r);
        // More messages: the old copy is part of the new one, so it is not kept twice.
        fs::write(&src, "[{\"a\":1},{\"b\":2}]").unwrap();
        keep_one(&src, &dst, &mut r);
        assert!(!d.join("vault").join("task.json.earlier-1").exists());
        // Cut back and then made longer than before, as a checkpoint restore and more work do.
        fs::write(&src, "[{\"c\":3},{\"d\":4},{\"e\":5}]").unwrap();
        keep_one(&src, &dst, &mut r);
        assert_eq!(fs::read_to_string(d.join("vault").join("task.json.earlier-1")).unwrap(), "[{\"a\":1},{\"b\":2}]");
        assert_eq!(fs::read_to_string(&dst).unwrap(), "[{\"c\":3},{\"d\":4},{\"e\":5}]");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_second_update_at_the_same_time_waits_its_turn() {
        let d = temp("lock");
        let first = Lock::take(&d).expect("the first update takes the lock");
        assert!(Lock::take(&d).is_none(), "a second one does not");
        drop(first);
        assert!(Lock::take(&d).is_some(), "and can once the first is done");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_copy_onto_a_link_to_the_original_never_touches_the_original() {
        let d = temp("onto");
        let (src, dst) = (d.join("a.json"), d.join("b.json"));
        fs::write(&src, "[1,2,3]").unwrap();
        fs::hard_link(&src, &dst).unwrap();
        // What a second update does when the first has just linked the file.
        assert_eq!(keep(&src, &dst, false), Some(7));
        assert_eq!(fs::read_to_string(&src).unwrap(), "[1,2,3]");
        assert_eq!(fs::read_to_string(&dst).unwrap(), "[1,2,3]");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_rewritten_in_place_is_copied_and_what_it_lost_is_kept() {
        let d = temp("rewrite");
        let (src, dst) = (d.join("live").join("ui_messages.json"), d.join("vault").join("ui_messages.json"));
        fs::create_dir_all(src.parent().unwrap()).unwrap();
        fs::write(&src, "[1,2,3]").unwrap();
        let mut r = Report::default();
        keep_one(&src, &dst, &mut r);
        assert_eq!((r.added, r.bytes_copied), (1, 7));
        // Rewritten in place and shorter: the vault keeps what it had until the next update, which keeps both.
        fs::write(&src, "[1]").unwrap();
        assert_eq!(fs::read_to_string(&dst).unwrap(), "[1,2,3]");
        keep_one(&src, &dst, &mut r);
        assert_eq!(fs::read_to_string(&dst).unwrap(), "[1]");
        assert_eq!(fs::read_to_string(d.join("vault").join("ui_messages.json.earlier-1")).unwrap(), "[1,2,3]");
        assert_eq!(r.failed, 0);
        let _ = fs::remove_dir_all(&d);
    }

    /// Dates a file `days` before now.
    fn age(p: &Path, days: i64) {
        let t = UNIX_EPOCH + std::time::Duration::from_millis((crate::paths::now_ms() - days * 24 * 3600 * 1000) as u64);
        fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap();
    }

    /// Whether a file has been rewritten in place since the vault kept it, which shows that it is a link.
    fn follows(live: &Path, kept: &Path) -> bool {
        let before = fs::read(kept).unwrap();
        let mut moved = before.clone();
        moved.push(b' ');
        let t = fs::metadata(live).unwrap().modified().unwrap();
        fs::write(live, &moved).unwrap();
        let follows = fs::read(kept).unwrap() == moved;
        // Put it back as it was, time included.
        fs::write(live, &before).unwrap();
        fs::File::options().write(true).open(live).unwrap().set_modified(t).unwrap();
        follows
    }

    #[test]
    fn a_file_is_copied_while_it_changes_and_linked_once_it_settles() {
        let d = temp("settle");
        let (live, vault) = (d.join("live"), d.join("vault"));
        fs::create_dir_all(&live).unwrap();
        fs::create_dir_all(&vault).unwrap();
        let mut copies = Copies::load(&vault);
        let mut r = Report::default();
        let (src, dst) = (live.join("task.json"), vault.join("task.json"));
        let (log, kept_log) = (live.join("log.jsonl"), vault.join("log.jsonl"));
        fs::write(&src, "[1,2]").unwrap();
        fs::write(&log, "1\n").unwrap();
        keep_file(&src, &dst, &mut r, &mut copies);
        keep_file(&log, &kept_log, &mut r, &mut copies);
        assert_eq!(r.bytes_copied, 5, "only the file that is rewritten is copied");
        assert!(!follows(&src, &dst) && follows(&log, &kept_log));
        assert!(copies.set.contains("task.json"));
        // A month later it has not changed: it becomes a link.
        age(&src, 60);
        age(&dst, 60);
        keep_file(&src, &dst, &mut r, &mut copies);
        assert!(follows(&src, &dst) && copies.set.is_empty());
        // The agent writes it again: a copy once more.
        fs::write(&src, "[1,2,3]").unwrap();
        keep_file(&src, &dst, &mut r, &mut copies);
        assert!(!follows(&src, &dst) && copies.set.contains("task.json"));
        copies.save();
        assert_eq!(fs::read_to_string(vault.join("copies.txt")).unwrap(), "task.json\n");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn an_older_vault_is_linked_again_where_the_files_still_match() {
        let d = temp("upgrade");
        let (live, vault) = (d.join("live"), d.join("vault"));
        fs::create_dir_all(&live).unwrap();
        fs::create_dir_all(&vault).unwrap();
        for name in ["a.json", "b.jsonl", "changed.json"] {
            fs::write(live.join(name), "[1,2]").unwrap();
            age(&live.join(name), 60);
            keep(&live.join(name), &vault.join(name), false).unwrap();
        }
        // The original changed after the vault copied it: the vault's copy is all that is left of the old one.
        fs::write(live.join("changed.json"), "[]").unwrap();
        upgrade(&vault, |f| f.strip_prefix(&vault).ok().map(|rel| live.join(rel)));
        assert_eq!(fs::read_to_string(vault.join("format")).unwrap().trim(), FORMAT);
        assert!(follows(&live.join("a.json"), &vault.join("a.json")));
        assert!(!follows(&live.join("b.jsonl"), &vault.join("b.jsonl")), "logs are left alone");
        assert_eq!(fs::read_to_string(vault.join("changed.json")).unwrap(), "[1,2]");
        let _ = fs::remove_dir_all(&d);
    }
}
