//! `ttk file`: the versions of a file that agents wrote, edited or read, and `ttk doctor --shape`.

use crate::{out, Ctx, Done};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use ttk_core::agents;
use ttk_core::project::{fold, Scope};
use ttk_core::replay::{self, Version};
use ttk_core::scan::{self, Disk, Index, Q};
use ttk_core::store::{self, Convo};
use ttk_core::when;
use ttk_core::words::{clip, commas, plural};

/// Finds the file the user means: an exact path first, then anything in the index that ends with what was typed.
fn find_entry(ix: &Index, scope: &Scope, arg: &str) -> Result<usize, String> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let full = if Path::new(arg).is_absolute() { PathBuf::from(arg) } else { cwd.join(arg) };
    let want = fold(&full.to_string_lossy());
    if let Some(i) = ix.entries.iter().position(|e| fold(&e.path) == want) {
        return Ok(i);
    }
    let tail = fold(arg);
    let tail = tail.trim_start_matches("./");
    let mut hits: Vec<usize> = (0..ix.entries.len())
        .filter(|&i| {
            let p = fold(&ix.entries[i].path);
            p.ends_with(tail) && (p.len() == tail.len() || p.as_bytes()[p.len() - tail.len() - 1] == b'/')
        })
        .collect();
    // Prefer files of the current project when a short name matches in several places.
    let here: Vec<usize> = hits.iter().copied().filter(|&i| scope.contains(&ix.entries[i].path)).collect();
    if !here.is_empty() {
        hits = here;
    }
    match hits.len() {
        1 => Ok(hits[0]),
        0 => Err(format!("No agent wrote, edited or read a file called `{arg}` in the transcripts on this machine.\nFiles that are gone from this project: ttk file --deleted")),
        n => {
            let mut m = format!("{n} files match `{arg}`. Use more of the path:\n");
            for &i in hits.iter().take(10) {
                m.push_str(&format!("  {}\n", ix.entries[i].path));
            }
            Err(m)
        }
    }
}

fn same(a: &str, b: &str) -> bool {
    let n = |s: &str| s.replace("\r\n", "\n");
    a == b || n(a).trim_end() == n(b).trim_end()
}

fn on_disk(path: &str) -> Option<String> {
    let m = std::fs::metadata(path).ok()?;
    (m.is_file() && m.len() < 32 * 1024 * 1024).then(|| std::fs::read(path).ok()).flatten().map(|b| String::from_utf8_lossy(&b).to_string())
}

fn lines_of(v: &Version) -> String {
    match &v.text {
        Some(t) => plural(t.lines().count() as u64, "line", "lines"),
        None => "deleted here".to_string(),
    }
}

/// Loads each session's conversation once, to say which turn a version was made in.
struct Turns<'a> {
    ix: &'a Index,
    convos: HashMap<u32, Convo>,
}

impl Turns<'_> {
    fn of(&mut self, v: &Version) -> u32 {
        let ix = self.ix;
        let c = self.convos.entry(v.session).or_insert_with(|| store::load_one(&ix.sessions[v.session as usize]));
        c.msgs.iter().take_while(|m| m.off <= v.off).last().map(|m| m.turn).unwrap_or(0)
    }
}

fn list_deleted(ix: &Index, scope: &Scope, everywhere: bool, max: usize, now: i64, clean: &dyn Fn(&str) -> String) -> Done {
    let mut gone: Vec<&scan::Entry> = ix
        .entries
        .iter()
        .filter(|e| e.disk == Disk::Missing && !e.noise && e.q != Q::None && (everywhere || scope.contains(&e.path)))
        .collect();
    if gone.is_empty() {
        out(if everywhere {
            "No file that an agent touched is missing from disk."
        } else {
            "No file that an agent touched is missing from this project. Every project: ttk file --deleted --all"
        });
        return Ok(false);
    }
    // Three different stories: the file vanished from a folder that is still there; an agent removed it
    // itself; or the whole folder is gone, which usually means the project was moved or deleted.
    let (mut by_agent, rest): (Vec<&scan::Entry>, Vec<&scan::Entry>) = gone.drain(..).partition(|e| e.deleted);
    let (mut lone, mut swept): (Vec<&scan::Entry>, Vec<&scan::Entry>) = rest.into_iter().partition(|e| !e.folder_gone);
    for list in [&mut by_agent, &mut lone, &mut swept] {
        list.sort_by_key(|e| std::cmp::Reverse((e.evs.len(), e.last)));
    }
    let mut t = String::new();
    let show = |title: String, list: &[&scan::Entry], t: &mut String| {
        if list.is_empty() {
            return;
        }
        t.push_str(&title);
        for e in list.iter().take(max) {
            t.push_str(&format!(
                "  {:<13}  {:<10}  {:<13}  {}\n",
                e.q.name(),
                plural(e.evs.len() as u64, "change", "changes"),
                when::ago(e.last, now),
                clean(scope.relative(&e.path))
            ));
        }
        if list.len() > max {
            t.push_str(&format!("  ...and {} more: add --max {}\n", commas((list.len() - max) as u64), list.len()));
        }
    };
    let groups = [
        (format!("{} missing from a folder that still exists:", plural(lone.len() as u64, "file", "files")), &lone),
        (format!("{} that an agent deleted itself:", plural(by_agent.len() as u64, "file", "files")), &by_agent),
        (format!("{} whose folder is gone too (a moved or deleted project):", plural(swept.len() as u64, "file", "files")), &swept),
    ];
    for (title, list) in groups {
        if !list.is_empty() {
            if !t.is_empty() {
                t.push('\n');
            }
            show(format!("{title}\n"), list, &mut t);
        }
    }
    t.push_str("\nSee one: ttk file <path>     Put one back: ttk restore <path>");
    out(&t);
    Ok(true)
}

/// `ttk file` only reads. `ttk restore` is the same lookup followed by writing one version to disk.
pub fn run(c: Ctx, restore: bool) -> Done {
    let Ctx { args, cat, scope, now, red } = c;
    let clean = |t: &str| match &red {
        Some(r) => r.clean(t).0,
        None => t.to_string(),
    };
    let ix = scan::index(cat);
    let (logs_skipped, files_skipped) = scan::skipped();
    if logs_skipped + files_skipped > 0 {
        eprintln!(
            "ttk: {} and {} could not be read and were skipped. That is a bug in ttk; `ttk doctor` says how to report it.",
            ttk_core::words::plural(logs_skipped as u64, "log", "logs"),
            ttk_core::words::plural(files_skipped as u64, "file", "files")
        );
    }
    // Matching the chats first lets the scope learn every spelling of the project folder the logs use.
    for s in &ix.sessions {
        scope.holds(s);
    }
    if args.has("deleted") && !restore {
        return list_deleted(&ix, &scope, args.has("all"), args.num("max").unwrap_or(25).max(1), now, &clean);
    }
    let Some(arg) = args.pos.first() else {
        return Err(if restore {
            "Say which file: ttk restore <path>   (files that are gone: ttk file --deleted)"
        } else {
            "Say which file: ttk file <path>   (or: ttk file --deleted)"
        }
        .to_string());
    };
    let e = &ix.entries[find_entry(&ix, &scope, arg)?];
    let versions = replay::replay(&ix, e);
    if versions.is_empty() {
        if ttk_core::guard::is_listed(&ttk_core::guard::file_key(&e.lower)) {
            return Err(format!(
                "This version of ttk failed while rebuilding {}, so it skips that file. `ttk doctor` says how to report it.",
                e.path
            ));
        }
        return Err(format!("The transcripts mention {} but hold none of its content.", e.path));
    }
    let shown = scope.relative(&e.path).to_string();
    let pick = |n: usize| versions.get(n.wrapping_sub(1)).ok_or_else(|| format!("{shown} has versions 1 to {}.", versions.len()));
    let latest = versions.iter().rposition(|v| v.text.is_some()).map(|i| i + 1);
    let budget = match args.num("budget") {
        Some(0) => usize::MAX / 8,
        Some(n) => n * 4,
        None => 6000 * 4,
    };

    if let Some(a) = args.get("diff") {
        let a: usize = a.parse().map_err(|_| "--diff takes version numbers: ttk file <path> --diff 2 5".to_string())?;
        let old =
            pick(a)?.text.clone().ok_or_else(|| format!("Version {a} is the point where the file was deleted, so it has no content."))?;
        let (new, label) = match args.pos.get(1).map(String::as_str) {
            Some("disk") => (on_disk(&e.path).ok_or_else(|| format!("{} is not on disk.", e.path))?, "the file on disk".to_string()),
            Some(b) => {
                let b: usize = b.parse().map_err(|_| "--diff takes version numbers, or `disk`.".to_string())?;
                (pick(b)?.text.clone().ok_or_else(|| format!("Version {b} has no content."))?.to_string(), format!("v{b}"))
            }
            None => {
                let b = latest.ok_or("No version has content.")?;
                (versions[b - 1].text.clone().unwrap().to_string(), format!("v{b}"))
            }
        };
        let d = replay::diff(&old, &new);
        let mut t = format!("{shown}: v{a} to {label}\n");
        if d.is_empty() {
            t.push_str("No difference.\n");
        }
        for (k, l) in d {
            // Lines that mark where a change starts already carry their own `@@`.
            if k != '@' {
                t.push(k);
            }
            t.push_str(&l);
            t.push('\n');
        }
        out(&clip(&clean(&t), budget));
        return Ok(true);
    }

    let chosen = match args.num("v") {
        Some(n) => Some((n, pick(n)?)),
        None => None,
    };
    if restore {
        // Back to where it was, unless told otherwise. A folder means: into that folder, under the file's name.
        let to = match args.get("to") {
            Some(d) if Path::new(d).is_dir() => {
                let name = e.path.rsplit(['\\', '/']).next().unwrap_or("restored");
                Path::new(d).join(name).to_string_lossy().into_owned()
            }
            Some(t) => t.to_string(),
            None => e.path.clone(),
        };
        let to = to.as_str();
        let (n, v) = match chosen {
            Some(x) => x,
            None => {
                let n = latest.ok_or("No version has content.")?;
                (n, &versions[n - 1])
            }
        };
        let text = v.text.as_ref().ok_or_else(|| format!("Version {n} is the point where the file was deleted, so it has no content."))?;
        // A partial file is saved under a name that says so, and nothing that exists is ever replaced.
        let mut target = PathBuf::from(to);
        if v.q == Q::Partial && !to.ends_with(".partial") {
            target = PathBuf::from(format!("{to}.partial"));
        }
        if let Some(dir) = target.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        }
        let target =
            replay::write_new(target.clone(), text.as_bytes()).map_err(|e| format!("Could not write {}: {e}", target.display()))?;
        let mut t = format!("Wrote v{n} of {shown} ({}, {}) to {}", v.q.name(), lines_of(v), target.display());
        if target.as_path() != Path::new(to) {
            let why = if v.q == Q::Partial {
                "this version is incomplete"
            } else {
                "a file with that name already exists, and nothing is ever overwritten"
            };
            t.push_str(&format!("\nIt has a different name from {to} because {why}."));
        }
        if v.q == Q::Partial {
            t.push_str("\nSome of its content is not in the transcripts. The gaps are marked in the file.");
        }
        out(&t);
        return Ok(true);
    }
    if let Some((n, v)) = chosen {
        let text = v.text.as_ref().ok_or_else(|| format!("Version {n} is the point where the file was deleted, so it has no content."))?;
        let head = format!("{shown}, v{n} of {} ({}, {}, {})\n", versions.len(), v.label, v.q.name(), when::stamp(v.ts));
        out(&format!("{head}{}", clip(&clean(text), budget)));
        return Ok(true);
    }

    // The list.
    let mut t = format!("{}\n", clean(&e.path));
    let disk = on_disk(&e.path);
    let state = match (&disk, latest) {
        (None, _) if e.disk == Disk::Missing => "not on disk".to_string(),
        (None, _) => "not readable from here".to_string(),
        (Some(d), Some(l)) => match versions.iter().rposition(|v| v.text.as_ref().is_some_and(|x| same(x, d))) {
            Some(i) if i + 1 == l => format!("on disk, the same as v{l} (the latest)"),
            Some(i) => format!("on disk, the same as v{}", i + 1),
            None => "on disk, and different from every version here (changed outside the agents, or since)".to_string(),
        },
        (Some(_), None) => "on disk".to_string(),
    };
    t.push_str(&format!("It is {state}.\n\n"));
    let mut turns = Turns { ix: &ix, convos: HashMap::new() };
    let max = args.num("max").unwrap_or(20).max(1);
    let width = versions.iter().rev().take(max).map(|v| agents::get(ix.sessions[v.session as usize].agent).name.len()).max().unwrap_or(6);
    for (i, v) in versions.iter().enumerate().rev().take(max) {
        let s = &ix.sessions[v.session as usize];
        let id: String = s.id().chars().take(8).collect();
        t.push_str(&format!(
            "  v{:<3} {}  {:<w$} {id} turn {:<3} {:<22} {:<13} {}\n",
            i + 1,
            when::stamp(v.ts),
            agents::get(s.agent).name,
            turns.of(v),
            v.label,
            v.q.name(),
            lines_of(v),
            w = width
        ));
    }
    if versions.len() > max {
        t.push_str(&format!("  ...and {} earlier: add --max {}\n", versions.len() - max, versions.len()));
    }
    t.push_str(&format!("\nPrint one: ttk file {arg} --v N     Compare: --diff A B     Put one back: ttk restore {arg} --v N"));
    out(&t);
    Ok(true)
}

/// `ttk doctor --shape <file>`: what a log is made of, without any of what it says. For bug reports
/// about a format ttk does not read well: the output has key names and counts, and no content.
pub fn shape(file: &str) -> Done {
    let buf = std::fs::read(file).map_err(|e| format!("Could not read {file}: {e}"))?;
    fn sig(v: &serde_json::Value, depth: u32) -> String {
        match v {
            serde_json::Value::Object(m) if depth < 2 => {
                let keys: Vec<String> = m
                    .iter()
                    .map(
                        |(k, x)| {
                            if depth == 0 && (x.is_object() || x.is_array()) {
                                format!("{k}:{}", sig(x, depth + 1))
                            } else {
                                k.clone()
                            }
                        },
                    )
                    .collect();
                format!("{{{}}}", keys.join(","))
            }
            serde_json::Value::Object(_) => "{..}".to_string(),
            serde_json::Value::Array(a) => format!("[{}]", a.first().map(|x| sig(x, depth + 1)).unwrap_or_default()),
            serde_json::Value::String(_) => "str".to_string(),
            serde_json::Value::Number(_) => "num".to_string(),
            serde_json::Value::Bool(_) => "bool".to_string(),
            serde_json::Value::Null => "null".to_string(),
        }
    }
    let mut kinds: BTreeMap<String, (usize, u64, String)> = BTreeMap::new();
    let (mut lines, mut bad) = (0usize, 0usize);
    for l in buf.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
        lines += 1;
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(l) else {
            bad += 1;
            continue;
        };
        let tag = |v: &serde_json::Value| {
            ["type", "role", "subtype"].iter().filter_map(|k| v[k].as_str().map(|s| format!("{k}={s}"))).collect::<Vec<_>>().join(" ")
        };
        let mut name = tag(&v);
        for inner in ["payload", "attachment", "message"] {
            let t = tag(&v[inner]);
            if !t.is_empty() {
                name.push_str(&format!(" / {inner}: {t}"));
            }
        }
        let e = kinds.entry(name).or_insert_with(|| (0, 0, sig(&v, 0)));
        e.0 += 1;
        e.1 += l.len() as u64;
    }
    let guess = agents::sniff(&buf).map(|a| agents::get(a).product).unwrap_or("not recognised");
    let mut t = format!(
        "{lines} lines, {bad} not JSON, {} bytes. Read as: {guess}.\nRecord kinds (count, bytes, keys of the first one seen):\n",
        commas(buf.len() as u64)
    );
    let mut rows: Vec<_> = kinds.into_iter().collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1 .1));
    for (name, (n, size, keys)) in rows.into_iter().take(60) {
        let keys: String = keys.chars().take(300).collect();
        t.push_str(&format!("{n:>7} {size:>11}  {}\n                     {keys}\n", if name.is_empty() { "(no type)" } else { &name }));
    }
    out(&t);
    Ok(true)
}
