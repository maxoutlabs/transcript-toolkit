//! `ttk`: the command line for Transcript Toolkit.
//!
//! It is written for two readers. A person gets short, plain listings. A coding agent gets output that is
//! capped to a token budget, has secrets masked, and ends with the exact command to run next, so it can
//! look something up in a past chat without reading a raw log.

mod args;
mod demo;
mod file;
mod show;
mod skill;

use args::Args;
use std::io::Write;
use ttk_core::redact::Redactor;
use ttk_core::scan::{self, Catalog, Session};
use ttk_core::words::{bytes, commas, line, plural};
use ttk_core::{agents, audit, find, handoff, paths, project, search, settings, store, vault, when};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const HELP: &str = "\
ttk: keep, search and reuse the chat logs that coding agents write to this machine.

  ttk                      what is on this machine: chats, sizes, what is about to be deleted
  ttk recent               recent chats that belong to the current folder's project
  ttk find <words>         search what was said in every chat of this project
  ttk show <id>            one chat as a short brief
  ttk export <id>          one chat as Markdown, or as a web page to keep or share
  ttk continue [<id>]      start a new chat from the brief of an earlier one, in any agent
  ttk file <path>          earlier versions of a file that an agent wrote, edited or read
  ttk restore <path>       put a version of a file back on disk
  ttk vault [on|off|sync]  keep a copy of every transcript, so an agent's cleanup cannot remove it
  ttk add <folder>         also read transcripts kept somewhere else, such as a backup (ttk remove undoes it)
  ttk skill install        let your agents use ttk (remove, print, status)
  ttk install              copy ttk into a folder on your PATH (--to <folder> picks the folder)
  ttk doctor               where transcripts were looked for and what was found

Chats
  <id>                     the first characters of a chat's id, `current` (the chat this command
                           runs inside) or `last` (the one before it)
  show <id> --prompts      only what you typed, word for word; --from N starts at turn N
  show <id> --turn N       one exchange in full; add --tools to include tool output
  show <id> --full         the whole conversation; --from N continues from turn N
  show <id> --summary      the summaries the agent wrote when it was compacted
  export <id>              Markdown: what was said, and one line per tool call. --tools adds tool output
                           and reasoning; --no-tools keeps only what was said
  export <id> --html       one web page that opens anywhere, with tool output folded away
  export <id> --out <file> write it to a file instead of printing it; an existing file is never replaced
  continue [<id>]          write the brief to a file and print the prompt that points a new chat at it
  continue --in <agent>    open claude, codex, cursor, gemini or copilot with that prompt (the newest chat if no id is given)

Search
  find a b                 messages that contain both words; \"a b\" in quotes is an exact phrase
  find a --chat <id>       look inside one chat
  --in prompts|replies|tools   limit to what you typed, what the agent said, or the tool calls it made
  --in output              search what tools printed as well (slower: reads the raw logs)

Files
  file <path>              list the versions
  file <path> --v N        print version N
  file <path> --diff A B   what changed between two versions (B defaults to the latest; `disk` is the file now)
  file --deleted           files an agent touched that are no longer on disk
  restore <path>           write the latest version back where the file was; --v N picks a version,
                           --to <path> another place. A file that exists is never overwritten.

Options that work in most places
  --all                    every project, not only the current folder's
  --agent <name>           claude, codex, cursor, antigravity, gemini, copilot, vscode, cline, roo, kilo,
                           qwen or pi
  --since <span>           7d, 12h, 2w, or a date such as 2026-11-01
  --max <n>                how many results to list
  --budget <tokens>        how long the answer may be (0 for no limit)
  --subagents              include the logs of subagents
  --raw                    do not mask secrets
  --dir <folder>           act as if run from this folder

Exit status: 0 when something was found, 1 when nothing was, 2 for a mistake in the command.
";

/// Everything a command needs: the sessions on this machine, the project in scope, and how to print.
pub struct Ctx {
    pub args: Args,
    pub cat: Catalog,
    pub scope: project::Scope,
    pub now: i64,
    red: Option<Redactor>,
}

impl Ctx {
    /// Masks secrets unless `--raw` was given.
    pub fn clean(&self, t: &str) -> String {
        match &self.red {
            Some(r) => r.clean(t).0,
            None => t.to_string(),
        }
    }

    pub fn budget(&self, default: usize) -> usize {
        match self.args.num("budget") {
            Some(0) => usize::MAX / 8,
            Some(n) => n,
            None => default,
        }
    }

    /// Indexes of the sessions a listing or a search should cover, newest first.
    fn picks(&self, everywhere: bool) -> Result<Vec<usize>, String> {
        let agent = match self.args.get("agent") {
            Some(a) => Some(agents::by_id(a).ok_or_else(|| {
                format!("Unknown agent `{a}`. Use one of: {}.", agents::ALL.iter().map(|a| a.id).collect::<Vec<_>>().join(", "))
            })?),
            None => None,
        };
        let since = match self.args.get("since") {
            Some(s) => when::since(s, self.now)
                .ok_or_else(|| format!("Could not read `--since {s}`. Use a span such as 7d, 12h or 2w, or a date such as 2026-11-01."))?,
            None => 0,
        };
        let subs = self.args.has("subagents");
        let mut v: Vec<usize> = (0..self.cat.sessions.len())
            .filter(|&i| {
                let s = &self.cat.sessions[i];
                (subs || !s.sub) && agent.is_none_or(|a| s.agent == a) && s.when() >= since && (everywhere || self.scope.holds(s))
            })
            .collect();
        v.sort_by_key(|&i| std::cmp::Reverse(self.cat.sessions[i].when()));
        Ok(v)
    }

    /// The session this command is running inside, when an agent started it.
    fn current(&self) -> Option<usize> {
        let id = ["CLAUDE_CODE_SESSION_ID", "CLAUDE_SESSION_ID", "CODEX_SESSION_ID"]
            .iter()
            .find_map(|v| std::env::var(v).ok().filter(|x| !x.is_empty()));
        if let Some(id) = id {
            if let Some(i) = self.cat.sessions.iter().position(|s| s.id().eq_ignore_ascii_case(&id)) {
                return Some(i);
            }
        }
        None
    }

    /// Finds the one session an id names: `current`, `last`, a path to a log, or the start of an id.
    pub fn resolve(&self, id: &str) -> Result<usize, String> {
        let s = &self.cat.sessions;
        let in_scope = || self.picks(false).unwrap_or_default();
        match id {
            "current" => {
                return self
                    .current()
                    .or_else(|| in_scope().first().copied())
                    .ok_or_else(|| "No chat was found for this folder.".to_string());
            }
            "last" => {
                let cur = self.current();
                let v = in_scope();
                // Without an agent telling us which chat this is, the newest one is "current".
                let skip = if cur.is_some() { 0 } else { 1 };
                return v
                    .into_iter()
                    .filter(|&i| Some(i) != cur)
                    .nth(skip)
                    .ok_or_else(|| "There is no earlier chat for this folder. See every project: ttk recent --all".to_string());
            }
            _ => {}
        }
        if id.contains(['\\', '/']) || id.ends_with(".jsonl") {
            let want = project::fold(id);
            if let Some(i) = s.iter().position(|x| project::fold(&x.file) == want) {
                return Ok(i);
            }
        }
        let want = id.to_lowercase();
        let hits: Vec<usize> = (0..s.len()).filter(|&i| s[i].id().to_lowercase().starts_with(&want)).collect();
        match hits.len() {
            1 => Ok(hits[0]),
            0 => Err(format!("No chat has an id that starts with `{id}`. List chats: ttk recent --all")),
            _ => {
                let mut msg = format!("{} chats have an id that starts with `{id}`. Use more of it:\n", hits.len());
                for &i in hits.iter().take(8) {
                    msg.push_str(&format!("  {}  {}\n", s[i].id(), self.clean(&line(&s[i].title, 60))));
                }
                Err(msg)
            }
        }
    }

    /// What masks secrets, unless `--raw` was given.
    pub fn redactor(&self) -> Option<&Redactor> {
        self.red.as_ref()
    }

    pub fn short_id(&self, i: usize) -> String {
        self.cat.sessions[i].id().chars().take(8).collect()
    }
}

/// Reads the sessions on this machine. The first run reads every log and can take a while, so it says so.
fn catalog() -> Catalog {
    let started = std::time::Instant::now();
    let said = std::sync::atomic::AtomicBool::new(false);
    let roots = settings::get().roots;
    scan::catalog(&roots, &|done, total| {
        if started.elapsed().as_millis() > 1500 && !said.swap(true, std::sync::atomic::Ordering::Relaxed) {
            eprintln!(
                "ttk: reading {} transcripts ({} so far). This is only slow the first time.",
                commas(total as u64),
                commas(done as u64)
            );
        }
    })
}

fn out(text: &str) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(text.as_bytes());
    if !text.ends_with('\n') {
        let _ = o.write_all(b"\n");
    }
    let _ = o.flush();
}

type Done = Result<bool, String>;

fn cmd_audit(c: &Ctx) -> Done {
    out(&audit::render(&audit::run(&c.cat.sessions, c.now), VERSION));
    Ok(true)
}

fn agent_name(s: &Session) -> &'static str {
    agents::get(s.agent).name
}

fn cmd_recent(c: &Ctx) -> Done {
    let everywhere = c.args.has("all");
    let mut picks = c.picks(everywhere)?;
    let mut text = String::new();
    let mut wide = everywhere;
    if picks.is_empty() && !everywhere {
        picks = c.picks(true)?;
        if picks.is_empty() {
            // Nothing on the machine at all is a different answer from nothing that matches.
            out(if c.cat.sessions.is_empty() {
                "No chats were found on this machine. Where ttk looked: ttk doctor"
            } else {
                "No chats match, in any project."
            });
            return Ok(false);
        }
        text.push_str(&format!("No chats belong to {}. These are the most recent from every project.\n\n", c.scope.root));
        wide = true;
    } else if picks.is_empty() {
        // Nothing on the machine at all is a different answer from nothing that matches.
        out(if c.cat.sessions.is_empty() {
            "No chats were found on this machine. Where ttk looked: ttk doctor"
        } else {
            "No chats match."
        });
        return Ok(false);
    }
    // A session with no typed prompt in it is an empty shell: opened and closed, or only a slash command.
    picks.retain(|&i| c.cat.sessions[i].prompts > 0 || c.args.has("subagents"));
    if picks.is_empty() {
        out("No chats match.");
        return Ok(false);
    }
    let max = c.args.num("max").unwrap_or(8).max(1);
    let total = picks.len();
    if !wide {
        text.push_str(&format!("Chats in {} ({} of {}, newest first)\n\n", c.scope.root, total.min(max), total));
    } else if text.is_empty() {
        text.push_str(&format!("Chats from every project ({} of {}, newest first)\n\n", total.min(max), commas(total as u64)));
    }
    let here = c.current();
    let width = picks.iter().take(max).map(|&i| agent_name(&c.cat.sessions[i]).len()).max().unwrap_or(6);
    for &i in picks.iter().take(max) {
        let s = &c.cat.sessions[i];
        let mut tags = String::new();
        if Some(i) == here {
            tags.push_str("  (this chat)");
        }
        if vault::is_kept(&s.file) {
            tags.push_str("  (kept by the vault; the agent deleted it)");
        }
        let place = if wide && !s.project.is_empty() { format!("  [{}]", line(&s.project, 24)) } else { String::new() };
        text.push_str(&format!(
            "{}  {:<w$}  {:<13}  {:<10}  {}{place}{tags}\n",
            c.short_id(i),
            agent_name(s),
            when::ago(s.when(), c.now),
            plural(s.prompts as u64, "prompt", "prompts"),
            c.clean(&line(&s.title, 70)),
            w = width
        ));
        let last = line(&s.last_prompt, 110);
        if s.prompts > 1 && !last.is_empty() {
            text.push_str(&format!("          last prompt: {}\n", c.clean(&last)));
        }
    }
    text.push_str("\nRead one: ttk show <id>     Search them: ttk find <words>");
    if !wide {
        text.push_str("     Every project: ttk recent --all");
    }
    out(&text);
    Ok(true)
}

/// Hands a chat to a new session. Without `--in` it prints what to say to a new chat; with it, the agent
/// is started on the spot.
fn cmd_continue(c: &Ctx) -> Done {
    let i = c.resolve(c.args.pos.first().map(String::as_str).unwrap_or("current"))?;
    let s = &c.cat.sessions[i];
    let h = handoff::prepare(s, c.budget(ttk_core::brief::DEFAULT_BUDGET), true).map_err(|e| format!("Could not write the brief: {e}"))?;
    let size = format!("about {} tokens", commas((h.brief.len() / 4) as u64));
    let Some(target) = c.args.get("in") else {
        out(&format!(
            "Wrote a brief of \"{}\" ({size}) to\n{}\n\nTo carry on in a new chat, start your agent in the project folder and say:\n\n{}\n\nAn agent that has the recall skill needs only:\n\n{}\n\nOr let ttk start it: ttk continue {} --in claude   (or codex, cursor, gemini, copilot)",
            c.clean(&line(&s.title, 70)),
            h.file.display(),
            h.prompt,
            h.skill_prompt,
            c.short_id(i)
        ));
        return Ok(true);
    };
    let (name, program) = match handoff::target(target) {
        Ok(t) => t,
        Err(could) if could.len() > 1 => {
            return Err(format!("`--in {target}` could be {}. Say which.", could.join(" or ")));
        }
        Err(_) => return Err(format!("Unknown `--in {target}`. Use claude, codex, cursor, gemini or copilot.")),
    };
    if !handoff::on_path(program) {
        return Err(format!("{name} is not installed, or `{program}` is not on your PATH."));
    }
    // The new chat belongs in the folder the old one worked in, when that folder is still there.
    let dir =
        if std::path::Path::new(&s.cwd).is_dir() { std::path::PathBuf::from(&s.cwd) } else { std::env::current_dir().unwrap_or_default() };
    eprintln!("Starting {name} with a brief of \"{}\" ({size}).", c.clean(&line(&s.title, 70)));
    // On Windows the agents are often script shims, which only a shell can start.
    let args = handoff::arguments(program, &h);
    let mut cmd = if cfg!(windows) {
        let mut x = std::process::Command::new("cmd");
        x.args(["/c", program]).args(&args);
        x
    } else {
        let mut x = std::process::Command::new(program);
        x.args(&args);
        x
    };
    let code = cmd.current_dir(dir).status().map_err(|e| format!("Could not start {program}: {e}"))?;
    Ok(code.success())
}

fn kind_name(k: ttk_core::chat::B) -> &'static str {
    use ttk_core::chat::B;
    match k {
        B::User => "you",
        B::Agent => "agent",
        B::Tool => "tool",
        B::Recap => "recap",
        B::Summary => "summary",
        B::Detail => "output",
        _ => "note",
    }
}

fn cmd_find(c: &Ctx) -> Done {
    // The shell takes the quotes off `ttk find "exact phrase"`, so a word with a space in it is put back in
    // quotes: it is one phrase, as the help says.
    let query = c.args.pos.iter().map(|w| if w.contains(char::is_whitespace) && !w.contains('"') { format!("\"{w}\"") } else { w.clone() });
    let query = query.collect::<Vec<_>>().join(" ");
    if find::terms(&query).is_empty() {
        return Err("Say what to look for: ttk find <words>".to_string());
    }
    let scope = match c.args.get("in").unwrap_or("all") {
        "all" => Some(find::In::All),
        "prompts" | "prompt" | "you" => Some(find::In::Prompts),
        "replies" | "reply" | "agent" => Some(find::In::Replies),
        "tools" | "tool" | "calls" => Some(find::In::Tools),
        "output" | "outputs" => None,
        other => return Err(format!("Unknown `--in {other}`. Use prompts, replies, tools or output.")),
    };
    let everywhere = c.args.has("all");
    let sessions = &c.cat.sessions;
    // `--chat <id>` looks inside one chat and lists more of what it finds there.
    let one = match c.args.get("chat") {
        Some(id) => Some(c.resolve(id)?),
        None => None,
    };
    let picks = match one {
        Some(i) => vec![i],
        None => c.picks(everywhere)?,
    };
    let max = c.args.num("max").unwrap_or(8).max(1);
    let per_chat = if one.is_some() { c.args.num("max").unwrap_or(20).max(1) } else { 3 };
    let where_ = match one {
        Some(i) => format!("chat {}", c.short_id(i)),
        None if everywhere => "every project".to_string(),
        None => c.scope.root.clone(),
    };

    // Rows of (session, turn, kind, snippet, matches in that chat), plus how much there was in all.
    type Row<'a> = (usize, u32, &'a str, String, usize);
    let (rows, chats, total, loose): (Vec<Row>, usize, usize, bool) = match scope {
        Some(scope) => {
            let st = store::Store::open(sessions);
            let since = c.args.get("since").and_then(|s| when::since(s, c.now)).unwrap_or(0);
            let f = find::run(sessions, &st, &picks, &find::Query { text: &query, scope, since, per_chat, max_chats: max });
            let kind = |h: &find::Hit| if h.superseded && h.kind == ttk_core::chat::B::User { "you, rewound" } else { kind_name(h.kind) };
            (f.hits.iter().map(|h| (h.session, h.turn, kind(h), h.snippet.clone(), h.of)).collect(), f.chats, f.total, f.loose)
        }
        None => {
            // Tool output is not in the store, so this reads the raw logs of the chats in scope.
            let subset: Vec<Session> = picks.iter().map(|&i| sessions[i].clone()).collect();
            let r =
                search::run(&subset, None, &query, true, &std::sync::atomic::AtomicU32::new(0), 0).ok_or("The search was cancelled.")?;
            let mut per: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
            r.hits.iter().for_each(|h| *per.entry(h.session).or_default() += 1);
            let mut rows = Vec::new();
            let mut shown: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
            for h in &r.hits {
                let n = shown.entry(h.session).or_default();
                *n += 1;
                if *n <= per_chat && shown.len() <= max {
                    rows.push((picks[h.session as usize], h.turn, kind_name(h.kind), h.snippet.clone(), per[&h.session]));
                }
            }
            (rows, r.chats, r.hits.len(), false)
        }
    };
    if rows.is_empty() {
        let mut t = format!("Nothing in {where_} mentions {}.\n", c.clean(&query));
        t.push_str("Try other words for the same thing");
        if !everywhere && one.is_none() {
            t.push_str(", or search every project: add --all");
        }
        if scope.is_some() {
            t.push_str(". To search what tools printed as well: add --in output");
        }
        out(&t);
        return Ok(false);
    }
    let mut text = String::new();
    if loose {
        text.push_str(&format!(
            "No single message has all of those words. These chats in {where_} have them spread over several messages:\n"
        ));
    } else {
        text.push_str(&format!("{} in {} in {where_}\n", plural(total as u64, "match", "matches"), plural(chats as u64, "chat", "chats")));
    }
    // After a chat's matches, say how many more it has and how to see them.
    let more = |text: &mut String, si: usize, listed: usize, of: usize| {
        if of > listed {
            text.push_str(&format!("  ...{} more in this chat: ttk find {} --chat {}\n", of - listed, c.clean(&query), c.short_id(si)));
        }
    };
    let width = rows.iter().map(|r| agent_name(&sessions[r.0]).len()).max().unwrap_or(6);
    let mut last = usize::MAX;
    let mut listed = 0;
    for (i, (si, turn, kind, snip, _)) in rows.iter().enumerate() {
        let s = &sessions[*si];
        if *si != last {
            if i > 0 {
                more(&mut text, last, listed, rows[i - 1].4);
            }
            listed = 0;
            let place = if everywhere && !s.project.is_empty() { format!("  [{}]", line(&s.project, 24)) } else { String::new() };
            text.push_str(&format!(
                "\n{}  {:<w$}  {:<13}  {}{place}\n",
                c.short_id(*si),
                agent_name(s),
                when::ago(s.when(), c.now),
                c.clean(&line(&s.title, 70)),
                w = width
            ));
            last = *si;
        }
        text.push_str(&format!("  turn {turn}, {kind}: {}\n", c.clean(snip)));
        listed += 1;
    }
    if let Some(r) = rows.last() {
        more(&mut text, r.0, listed, r.4);
    }
    let shown = rows.iter().map(|r| r.0).collect::<std::collections::HashSet<_>>().len();
    if chats > shown {
        text.push_str(&format!("\n{} more not shown: add --max {}", plural((chats - shown) as u64, "chat", "chats"), chats.min(40)));
    }
    text.push_str("\nRead around a match: ttk show <id> --turn N");
    out(&text);
    Ok(true)
}

fn cmd_vault(args: &Args, now: i64) -> Done {
    let report = |r: &vault::Report| {
        if r.busy {
            return "Another update of the vault is running (from the app, or a ttk command in the background). Try again in a moment."
                .to_string();
        }
        let mut t = format!("The vault holds {} in {}.", plural(r.kept as u64, "file", "files"), vault::dir().display());
        if r.added > 0 {
            t.push_str(&format!(" {} new.", commas(r.added as u64)));
        }
        if r.bytes_copied > 0 {
            t.push_str(&format!(" {} copied: files an agent is still rewriting, or the vault is on another drive.", bytes(r.bytes_copied)));
        }
        if r.orphan_total() > 0 {
            t.push_str(&format!(
                "\n{} now only in the vault: the agent deleted the original.",
                plural(r.orphan_total() as u64, "transcript is", "transcripts are")
            ));
        }
        if r.failed > 0 {
            t.push_str(&format!(
                "\n{} could not be kept. Check that the vault folder can be written to.",
                plural(r.failed as u64, "file", "files")
            ));
        }
        t
    };
    match args.pos.first().map(String::as_str).unwrap_or("status") {
        "on" => {
            settings::update(|s| s.vault = true);
            let r = vault::sync();
            settings::update(|s| s.last_backup = now);
            out(&format!("The vault is on.\n{}\n\nMost copies are hard links, which use no extra disk space while the original exists and stay when the\nagent deletes it. A file an agent is still rewriting, such as a Cline task, is copied until it settles.\nThe vault is brought up to date in the background whenever ttk is used, at most every 15 minutes, and\nby the app.", report(&r)));
        }
        "off" => {
            settings::update(|s| s.vault = false);
            out(&format!("The vault is off. What it already holds is left in {}.", vault::dir().display()));
        }
        "sync" => {
            let r = vault::sync();
            settings::update(|s| s.last_backup = now);
            if !args.has("quiet") {
                out(&report(&r));
            }
        }
        "status" => {
            if settings::get().vault {
                out(&format!("The vault is on.\n{}", report(&vault::sync())));
            } else {
                out(&format!(
                    "The vault is off. Turn it on: ttk vault on\nClaude Code deletes transcripts after {}.",
                    plural(vault::claude_cleanup_days() as u64, "day", "days")
                ));
            }
        }
        other => return Err(format!("Unknown `ttk vault {other}`. Use on, off, sync or status.")),
    }
    Ok(true)
}

/// A folder as it is stored in the settings: absolute, without Windows' long-path prefix.
fn absolute(p: &str) -> Option<String> {
    let full = std::fs::canonicalize(p).ok()?;
    Some(full.to_string_lossy().trim_start_matches(r"\\?\").to_string())
}

/// `ttk add <folder>`: also read the transcripts in another folder, such as a backup or another machine's home
/// folder. The app's Settings shows the same list, under Sources.
fn cmd_add(args: &Args) -> Done {
    let Some(p) = args.pos.first() else {
        return Err("Say which folder: ttk add <folder>. It can hold any agent's transcripts, such as a backup.".to_string());
    };
    let path = absolute(p).ok_or_else(|| format!("{p} was not found."))?;
    let want = project::fold(&path);
    let mut known = false;
    settings::update(|s| {
        known = s.roots.iter().any(|r| project::fold(r) == want);
        if !known {
            s.roots.push(path.clone());
        }
    });
    if known {
        out(&format!("{path} is read already. To stop: ttk remove {p}"));
        return Ok(true);
    }
    let cat = catalog();
    let under = |f: &str| {
        let f = project::fold(f);
        f == want || f.starts_with(&format!("{want}/"))
    };
    let new = cat.sessions.iter().filter(|s| under(&s.file) && !s.sub).count();
    let copies = cat.copies.iter().filter(|f| under(f)).count();
    let mut said = format!("Added {path}: {} found there", plural(new as u64, "chat", "chats"));
    if copies > 0 {
        said.push_str(&format!(", besides {} of chats that are read already", plural(copies as u64, "copy", "copies")));
    }
    said.push('.');
    if new + copies == 0 {
        said.push_str("\nNothing there is a transcript yet: ttk reads the agents' .jsonl logs, Antigravity's overview.txt and Cline's ui_messages.json.");
    }
    said.push_str(&format!("\nTo stop reading it: ttk remove {p}"));
    out(&said);
    Ok(true)
}

/// `ttk remove <folder>`: stop reading a folder that `ttk add` or the app added. Nothing in it is touched.
fn cmd_remove(args: &Args) -> Done {
    let Some(p) = args.pos.first() else {
        return Err("Say which folder: ttk remove <folder>. `ttk doctor` lists the folders that were added.".to_string());
    };
    // The folder may be gone by now, so the name as given is compared too.
    let want = project::fold(&absolute(p).unwrap_or_else(|| p.clone()));
    let mut gone = None;
    settings::update(|s| {
        if let Some(i) = s.roots.iter().position(|r| project::fold(r) == want) {
            gone = Some(s.roots.remove(i));
        }
    });
    if let Some(r) = gone {
        out(&format!("Removed {r}. Its transcripts are no longer read; nothing in the folder was touched."));
        return Ok(true);
    }
    let roots = settings::get().roots;
    if roots.is_empty() {
        return Err(format!("{p} was never added. No folders have been added."));
    }
    let list: Vec<String> = roots.iter().map(|r| format!("  {r}")).collect();
    Err(format!("{p} was never added. The added folders are:\n{}", list.join("\n")))
}

fn cmd_doctor(c: &Ctx) -> Done {
    if let Some(f) = c.args.get("shape") {
        return file::shape(f);
    }
    let mut t = format!("ttk {VERSION}\nData folder: {}\n\n", paths::data_dir().display());
    let w = agents::ALL.iter().map(|a| a.product.len()).max().unwrap_or(0);
    for (ag, src) in agents::ALL.iter().zip(&c.cat.sources) {
        let state = if src.found { plural(src.sessions as u64, "transcript", "transcripts") } else { "folder not found".to_string() };
        t.push_str(&format!("{:<w$} {:<18} {}\n", ag.product, state, src.root));
    }
    for r in settings::get().roots {
        t.push_str(&format!("{:<w$} {:<18} {r}\n", "Added", ""));
    }
    let st = store::Store::open(&c.cat.sessions);
    let logs: u64 = c.cat.sessions.iter().map(|s| s.size).sum();
    t.push_str(&format!("\n{} of logs; the conversation store is {}.\n", bytes(logs), bytes(st.bytes())));
    t.push_str(&format!("This run read {} and took {} ms.\n", plural(c.cat.read as u64, "changed log", "changed logs"), c.cat.millis));
    let (logs_skipped, files_skipped) = scan::skipped();
    if logs_skipped + files_skipped > 0 {
        let mut what = Vec::new();
        if logs_skipped > 0 {
            what.push(plural(logs_skipped as u64, "log", "logs"));
        }
        if files_skipped > 0 {
            what.push(format!("the history of {}", plural(files_skipped as u64, "file", "files")));
        }
        let verb = if logs_skipped + files_skipped == 1 { "was" } else { "were" };
        t.push_str(&format!(
            "{} could not be read and {verb} skipped. That is a bug in ttk: please report it, with the output of \
             `ttk doctor --shape <file>` for the log. The list is unreadable.txt in the data folder; `ttk doctor --rebuild` \
             tries everything on it again.\n",
            what.join(" and ")
        ));
    }
    t.push_str("\nRebuild the caches from the logs: ttk doctor --rebuild\nDescribe a log's structure without its content, for a bug report: ttk doctor --shape <file>");
    // This output is meant to be pasted into a bug report, so the user name in its folders is masked.
    out(&ttk_core::redact::Redactor::new().clean(&t).0);
    Ok(true)
}

fn run() -> Done {
    // An argument that is not valid Unicode is read with the unreadable parts replaced, rather than ending ttk.
    let args = Args::parse(std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect())?;
    if args.has("version") || args.cmd == "version" {
        out(&format!("ttk {VERSION}"));
        return Ok(true);
    }
    if args.has("help") || args.cmd == "help" {
        out(HELP);
        return Ok(true);
    }
    if args.cmd == "demo" {
        return demo::run(&args);
    }
    // Before reading every log, which can take a while.
    if !args.cmd.is_empty() && !args::is_command(&args.cmd) {
        let words = std::iter::once(args.cmd.as_str()).chain(args.pos.iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
        return Err(format!("Unknown command `{}`. To search past chats: ttk find {words}\nAll commands: ttk help", args.cmd));
    }
    if let Some(d) = args.get("dir") {
        std::env::set_current_dir(d).map_err(|e| format!("Could not use --dir {d}: {e}"))?;
    }
    let now = paths::now_ms();
    match args.cmd.as_str() {
        "vault" => return cmd_vault(&args, now),
        "add" => return cmd_add(&args),
        "remove" => return cmd_remove(&args),
        "skill" => return skill::run(&args),
        "install" => return skill::install(&args),
        _ => {}
    }
    if args.cmd == "doctor" && args.has("rebuild") {
        scan::clear_caches();
    }
    let cat = catalog();
    let red = (!args.has("raw")).then(Redactor::new);
    let c = Ctx { args, cat, scope: project::here(), now, red };
    let done = match c.args.cmd.as_str() {
        "" => cmd_audit(&c),
        "recent" => cmd_recent(&c),
        "find" => cmd_find(&c),
        "show" => show::run(&c),
        "export" => show::export(&c),
        "continue" => cmd_continue(&c),
        "file" => file::run(c, false),
        "restore" => file::run(c, true),
        "doctor" => cmd_doctor(&c),
        other => Err(format!("Unknown command `{other}`. All commands: ttk help")),
    };
    refresh_vault(now);
    done
}

/// Keeps the vault current without making anyone wait. When it is on and has not been updated for a
/// while, a second ttk is started in the background to do it. A log only has to be linked once in its
/// life, so this is enough to catch every chat of anyone who uses ttk now and then.
fn refresh_vault(now: i64) {
    let s = settings::get();
    if !s.vault || now - s.last_backup < 15 * 60_000 || std::env::var_os("TTK_NO_BACKGROUND").is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let mut c = std::process::Command::new(exe);
    c.args(["vault", "sync", "--quiet"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NO_WINDOW: no console appears, and it outlives this process.
        c.creation_flags(0x0000_0008 | 0x0800_0000);
    }
    if c.spawn().is_ok() {
        // Noted now, so a burst of commands starts only one update.
        settings::update(|s| s.last_backup = now);
    }
}

fn main() {
    ttk_core::guard::install();
    let code = match run() {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => {
            eprintln!("{}", e.trim_end());
            2
        }
    };
    std::process::exit(code);
}
