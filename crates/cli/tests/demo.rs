//! Runs the real `ttk` binary against the made-up transcripts that `ttk demo` writes, and compares what it
//! prints with the files in `tests/golden/`.
//!
//! The clock, the time zone and the home folder are pinned through the environment, so the output is the
//! same on every machine. After an intended change to the output, regenerate the expected files with
//! `TTK_BLESS=1 cargo test` and read the diff before committing it.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

const NOW: &str = "2026-11-15T12:00:00Z";
const EXPORT_CHAT: &str = "3a9e4d17-c8f2-4b6d-a1e3-7f5b2c8d6e33";

struct World {
    root: PathBuf,
}

struct Ran {
    out: String,
    err: String,
    code: i32,
}

impl World {
    fn new() -> World {
        static N: AtomicU32 = AtomicU32::new(0);
        // Cargo's own scratch folder for tests, inside `target/`.
        let root =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("ttk-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&root);
        let w = World { root };
        let made = w.command(&["demo", &w.root.to_string_lossy()], Path::new(env!("CARGO_TARGET_TMPDIR"))).output().expect("ttk runs");
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        w
    }

    fn project(&self) -> PathBuf {
        self.root.join("work").join("tidewatch")
    }

    fn command(&self, args: &[&str], dir: &Path) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_ttk"));
        c.args(args).current_dir(dir);
        c.env("TTK_HOME", self.root.join("home")).env("TTK_DATA", self.root.join("data")).env("TTK_NOW", NOW).env("TTK_TZ_MINUTES", "0");
        // Nothing from the machine running the tests may leak in.
        for v in ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "CLAUDE_CODE_SESSION_ID", "CLAUDE_SESSION_ID", "CODEX_SESSION_ID"] {
            c.env_remove(v);
        }
        c.env("USERNAME", "nobody-here").env("USER", "nobody-here");
        // No background vault update may outlive a test and hold its folder open.
        c.env("TTK_NO_BACKGROUND", "1");
        c
    }

    fn run_with(&self, args: &[&str], env: &[(&str, &str)]) -> Ran {
        let mut c = self.command(args, &self.project());
        for (k, v) in env {
            c.env(k, v);
        }
        let o = c.output().expect("ttk runs");
        Ran { out: self.normal(&o.stdout), err: self.normal(&o.stderr), code: o.status.code().unwrap_or(-1) }
    }

    fn run(&self, args: &[&str]) -> Ran {
        self.run_with(args, &[])
    }

    /// The same text on every system: the temporary folder becomes `<ROOT>` and paths use forward slashes.
    fn normal(&self, bytes: &[u8]) -> String {
        let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
        let root = self.root.to_string_lossy().to_string();
        let mut text = text.replace(&root, "<ROOT>");
        // The folder also appears as the name an agent gives a project's folder: Claude Code turns each
        // symbol into a dash, and Cursor folds runs of them into one and lower-cases a drive letter.
        let claude: String = root.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let mut cursor = String::new();
        for c in root.chars() {
            if c.is_alphanumeric() {
                cursor.push(c);
            } else if !cursor.ends_with('-') {
                cursor.push('-');
            }
        }
        let cursor = cursor.trim_matches('-').to_string();
        let lowered = format!("{}{}", cursor[..1].to_lowercase(), &cursor[1..]);
        for name in [&claude, &cursor, &lowered] {
            text = text.replace(name.as_str(), "<ROOT>");
        }
        mask_sizes(&text.replace('\\', "/"))
    }
}

/// Byte sizes and token counts depend on how long this machine's paths are, because the paths are inside the
/// logs. They are compared as `#`, and so is every number in the audit line that is made of sizes.
/// `tools/check_golden.py` does the same, for checking a build without cargo.
fn mask_sizes(text: &str) -> String {
    const UNITS: [&str; 6] = [" B ", " KB", " MB", " GB", " tokens", " bytes"];
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let all = line.contains(" of logs hold ");
        let mut rest = line;
        while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
            out.push_str(&rest[..at]);
            let len = rest[at..].find(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.')).unwrap_or(rest.len() - at);
            // A full stop or comma at the end belongs to the sentence, not to the number.
            let number = rest[at..at + len].trim_end_matches(['.', ',']);
            let after = &rest[at + number.len()..];
            out.push_str(if all || UNITS.iter().any(|u| after.starts_with(u)) { "#" } else { number });
            rest = after;
        }
        out.push_str(rest);
    }
    out
}

#[test]
fn sizes_are_masked_and_everything_else_is_kept() {
    assert_eq!(mask_sizes("log 17 KB | id 3a9e4d17\n"), "log # KB | id 3a9e4d17\n");
    assert_eq!(mask_sizes("(about 1,594 tokens) to\n"), "(about # tokens) to\n");
    assert_eq!(mask_sizes("Found     7 chats, 46 KB    Codex 1\n"), "Found     7 chats, # KB    Codex 1\n");
    assert_eq!(
        mask_sizes("Signal    53 KB of logs hold 4 KB of conversation (1 part in 14).\n"),
        "Signal    # KB of logs hold # KB of conversation (# part in #).\n"
    );
    assert_eq!(mask_sizes("v2   2026-11-12 12:00  13 lines. turn 3,\n"), "v2   2026-11-12 12:00  13 lines. turn 3,\n");
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn golden(name: &str, got: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join(format!("{name}.txt"));
    if std::env::var_os("TTK_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("{} is missing. Create it with TTK_BLESS=1 cargo test", path.display()))
        .replace("\r\n", "\n");
    assert!(want == got, "`{name}` changed.\n--- expected\n{want}\n--- got\n{got}\n--- If this is intended: TTK_BLESS=1 cargo test");
}

/// Runs a command, checks its exit status and compares its output with the golden file of that name.
fn check(w: &World, name: &str, args: &[&str], code: i32) {
    let r = w.run(args);
    assert_eq!(r.code, code, "ttk {args:?}\nstdout: {}\nstderr: {}", r.out, r.err);
    golden(name, &if code == 2 { r.err } else { r.out });
}

#[test]
fn audit() {
    let w = World::new();
    check(&w, "audit", &[], 0);
    // With the vault on, the same numbers read differently, and the deleted chat is counted as kept.
    let on = w.run(&["vault", "on"]);
    assert_eq!(on.code, 0, "{}", on.err);
    assert!(on.out.contains("The vault is on.") && on.out.contains("1 transcript is now only in the vault"), "{}", on.out);
    check(&w, "audit-vault-on", &[], 0);
}

#[test]
fn recent() {
    let w = World::new();
    check(&w, "recent", &["recent"], 0);
    check(&w, "recent-all", &["recent", "--all", "--max", "20"], 0);
    check(&w, "recent-codex", &["recent", "--agent", "codex"], 0);
    check(&w, "recent-subagents", &["recent", "--subagents", "--since", "4d"], 0);
    // Outside any project, every project's chats are listed, and the message says why.
    let elsewhere = w.normal(&w.command(&["recent"], &std::env::temp_dir()).output().unwrap().stdout);
    assert!(
        elsewhere.starts_with("No chats belong to ")
            && elsewhere.contains("These are the most recent from every project.")
            && elsewhere.contains("[harbor-site]"),
        "{elsewhere}"
    );
}

#[test]
fn find() {
    let w = World::new();
    check(&w, "find-separator", &["find", "separator"], 0);
    check(&w, "find-prompts", &["find", "csv", "export", "--in", "prompts"], 0);
    check(&w, "find-tools", &["find", "pytest", "--in", "tools"], 0);
    check(&w, "find-phrase", &["find", "\"negative heights\""], 0);
    check(&w, "find-output", &["find", "passed", "--in", "output"], 0);
    check(&w, "find-all-projects", &["find", "tides", "--all"], 0);
    check(&w, "find-spread", &["find", "semicolon", "pytest"], 0);
    check(&w, "find-nothing", &["find", "kubernetes"], 1);
    check(&w, "find-in-one-chat", &["find", "separator", "--chat", "3a9e"], 0);
}

#[test]
fn show() {
    let w = World::new();
    check(&w, "show-brief", &["show", "3a9e"], 0);
    check(&w, "show-prompts", &["show", "3a9e", "--prompts"], 0);
    check(&w, "show-turn", &["show", "3a9e", "--turn", "1"], 0);
    check(&w, "show-turn-tools", &["show", "3a9e", "--turn", "1", "--tools"], 0);
    check(&w, "show-full", &["show", "3a9e", "--full"], 0);
    check(&w, "show-full-from", &["show", "3a9e", "--full", "--from", "4", "--budget", "400"], 0);
    check(&w, "show-summary", &["show", "3a9e", "--summary"], 0);
    check(&w, "show-codex", &["show", "5e1f"], 0);
    check(&w, "show-cursor", &["show", "6b8a"], 0);
    check(&w, "show-kept", &["show", "4c7d"], 0);
    // Cline names a task by the time it started; an edit that asked first and was never approved is marked.
    check(&w, "show-cline", &["show", "17938728", "--turn", "1", "--tools"], 0);
    check(&w, "show-roo", &["show", "17934336", "--full"], 0);
    check(&w, "show-qwen", &["show", "e2a7", "--turn", "1", "--tools"], 0);
    check(&w, "show-pi", &["show", "a51c", "--full"], 0);
    check(&w, "show-tight", &["show", "3a9e", "--budget", "450"], 0);
    check(&w, "show-unknown", &["show", "ffff"], 2);
    check(&w, "show-no-such-turn", &["show", "3a9e", "--turn", "40"], 2);
}

#[test]
fn added_folders_are_read_and_copies_of_known_chats_are_listed_once() {
    let w = World::new();
    let backup = w.root.join("backup");
    std::fs::create_dir_all(&backup).unwrap();
    // A backup holding a copy of a chat the agent still has, and a chat that only the backup has.
    let mut logs = Vec::new();
    walk(&w.root.join("home").join(".claude").join("projects"), &mut logs);
    let log = logs.iter().find(|p| p.to_string_lossy().contains(EXPORT_CHAT)).expect("the demo's export chat");
    std::fs::copy(log, backup.join(format!("{EXPORT_CHAT}.jsonl"))).unwrap();
    std::fs::copy(log, backup.join("9f9f9f9f-0000-4000-8000-000000000000.jsonl")).unwrap();
    let dir = backup.to_str().unwrap();

    let added = w.run(&["add", dir]);
    assert_eq!(added.code, 0, "{}", added.err);
    assert!(added.out.contains(": 1 chat found there, besides 1 copy of chats that are read already."), "{}", added.out);
    let all = w.run(&["recent", "--all", "--max", "30"]);
    assert_eq!(all.out.matches(&EXPORT_CHAT[..8]).count(), 1, "{}", all.out);
    assert!(all.out.contains("9f9f9f9f"), "{}", all.out);
    assert!(w.run(&["add", dir]).out.contains("is read already"));

    let removed = w.run(&["remove", dir]);
    assert!(removed.out.starts_with("Removed "), "{}", removed.out);
    assert!(!w.run(&["recent", "--all", "--max", "30"]).out.contains("9f9f9f9f"));
    let again = w.run(&["remove", dir]);
    assert_eq!(again.code, 2);
    assert!(again.err.contains("was never added"), "{}", again.err);
    assert_eq!(w.run(&["add", &format!("{dir}-nowhere")]).code, 2);
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

#[test]
fn export() {
    let w = World::new();
    check(&w, "export", &["export", "3a9e"], 0);
    check(&w, "export-no-tools", &["export", "6d2c", "--no-tools"], 0);
    check(&w, "export-tools", &["export", "6d2c", "--tools"], 0);
    check(&w, "export-html", &["export", "6d2c", "--html"], 0);
    // Written to a file: said how big, never over an existing file, and a page when the name says so.
    let page = w.root.join("chat.html");
    let wrote = w.run(&["export", "2f6b", "--out", page.to_str().unwrap()]);
    assert_eq!(wrote.code, 0, "{}", wrote.err);
    assert!(wrote.out.contains("everything in the log") && wrote.out.contains("1 secret was masked"), "{}", wrote.out);
    let text = std::fs::read_to_string(&page).unwrap();
    assert!(text.starts_with("<!doctype html>") && text.contains("[redacted]") && !text.contains("ghp_"));
    let again = w.run(&["export", "2f6b", "--out", page.to_str().unwrap()]);
    assert_eq!(again.code, 2);
    assert!(again.err.contains("already exists"), "{}", again.err);
    assert_eq!(std::fs::read_to_string(&page).unwrap(), text);
}

#[test]
fn current_and_last() {
    let w = World::new();
    // Started by an agent, `current` is the chat it is running in and `last` the one before.
    let cur = w.run_with(&["show", "current", "--prompts"], &[("CLAUDE_CODE_SESSION_ID", EXPORT_CHAT)]);
    assert!(cur.out.contains("id 3a9e4d17") && cur.out.contains("Add a CSV export"), "{}", cur.out);
    let last = w.run_with(&["show", "last"], &[("CLAUDE_CODE_SESSION_ID", EXPORT_CHAT)]);
    assert!(last.out.contains("id 8e0f2a4b"), "{}", last.out);
    let marked = w.run_with(&["recent"], &[("CLAUDE_CODE_SESSION_ID", EXPORT_CHAT)]);
    assert!(marked.out.contains("Add CSV export to the report command  (this chat)"), "{}", marked.out);
    // Run by a person, the newest chat counts as current.
    assert!(w.run(&["show", "current"]).out.contains("id 3a9e4d17"));
    assert!(w.run(&["show", "last"]).out.contains("id 8e0f2a4b"));
}

#[test]
fn secrets_are_masked_unless_asked_not_to() {
    let w = World::new();
    let masked = w.run(&["show", "2f6b", "--prompts"]);
    assert!(masked.out.contains("use this token: [redacted] (it is read-only)") && !masked.out.contains("ghp_"), "{}", masked.out);
    let raw = w.run(&["show", "2f6b", "--prompts", "--raw"]);
    assert!(raw.out.contains("ghp_R4nd0mLookingT0kenForTheDemo1234567890"), "{}", raw.out);
    let found = w.run(&["find", "token"]);
    assert!(found.out.contains("[redacted]") && !found.out.contains("ghp_"), "{}", found.out);
}

#[test]
fn file() {
    let w = World::new();
    check(&w, "file-list", &["file", "src/tidewatch/export.py"], 0);
    check(&w, "file-short-name", &["file", "report.py"], 0);
    check(&w, "file-version", &["file", "src/tidewatch/export.py", "--v", "1"], 0);
    check(&w, "file-diff", &["file", "src/tidewatch/export.py", "--diff", "1", "3"], 0);
    check(&w, "file-diff-disk", &["file", "src/tidewatch/export.py", "--diff", "3", "disk"], 0);
    check(&w, "file-rebuilt", &["file", "src/tidewatch/schedule.py"], 0);
    check(&w, "file-partial", &["file", "src/tidewatch/units.py", "--v", "1"], 0);
    // From Cline (a refused edit to the README gives no version), Roo Code, Qwen Code (a failed edit gives
    // none) and Pi (the edit on the branch the user left gives none).
    check(&w, "file-cline", &["file", "CHANGELOG.md", "--diff", "1", "2"], 0);
    check(&w, "file-roo", &["file", "docs/cache.md", "--v", "2"], 0);
    check(&w, "file-qwen", &["file", "src/tidewatch/fmt.py"], 0);
    check(&w, "file-pi", &["file", "Makefile", "--v", "2"], 0);
    check(&w, "file-deleted", &["file", "--deleted"], 0);
    check(&w, "file-deleted-all", &["file", "--deleted", "--all"], 0);
    check(&w, "file-unknown", &["file", "nope.py"], 2);
    check(&w, "file-no-such-version", &["file", "README.md", "--v", "9"], 2);
}

#[test]
fn writing_a_version_back_never_overwrites() {
    let w = World::new();
    let target = w.project().join("docs").join("stations.md");
    assert!(!target.exists());
    // With no destination, a file goes back where it was.
    let first = w.run(&["restore", "docs/stations.md"]);
    assert_eq!(first.code, 0, "{}", first.err);
    assert!(std::fs::read_to_string(&target).unwrap().starts_with("# Stations"));
    // The file exists now, so a second restore to the same name goes beside it.
    let again = w.run(&["restore", "docs/stations.md"]);
    assert!(again.out.contains("stations.md.restored-1") && again.out.contains("nothing is ever overwritten"), "{}", again.out);
    assert!(std::fs::read_to_string(&target).unwrap().starts_with("# Stations"));
    assert!(w.project().join("docs").join("stations.md.restored-1").exists());
    // An incomplete version is saved under a name that says so.
    let part = w.run(&["restore", "src/tidewatch/units.py", "--to", "units.py"]);
    assert!(part.out.contains("units.py.partial") && w.project().join("units.py.partial").exists(), "{}", part.out);
    // The chat that only the vault holds can still give its file back.
    let kept = w.run(&["restore", "src/tidewatch/cache.py", "--to", "restored/cache.py"]);
    assert_eq!(kept.code, 0, "{}", kept.err);
    assert!(std::fs::read_to_string(w.project().join("restored").join("cache.py")).unwrap().contains("Remembers station lookups"));
    // An earlier version can be chosen, and `ttk file` itself never writes.
    let old = w.run(&["restore", "src/tidewatch/export.py", "--v", "1", "--to", "export-v1.py"]);
    assert_eq!(old.code, 0, "{}", old.err);
    assert!(std::fs::read_to_string(w.project().join("export-v1.py")).unwrap().contains("separator=\",\""));
    let not_here = w.run(&["file", "src/tidewatch/export.py", "--to", "x.py"]);
    assert!(not_here.code == 2 && not_here.err.contains("ttk restore <path> --v N --to <file>"), "{}", not_here.err);
    assert!(!w.project().join("x.py").exists());
    // A folder given to --to receives the file under its own name.
    std::fs::create_dir_all(w.project().join("into")).unwrap();
    let into = w.run(&["restore", "src/tidewatch/export.py", "--v", "1", "--to", "into"]);
    assert_eq!(into.code, 0, "{}", into.err);
    assert!(std::fs::read_to_string(w.project().join("into").join("export.py")).unwrap().contains("separator=\",\""));
}

#[test]
fn continue_writes_a_brief_and_the_prompt_that_points_at_it() {
    let w = World::new();
    check(&w, "continue", &["continue", "3a9e"], 0);
    let brief = std::fs::read_to_string(w.root.join("data").join("handoff").join("3a9e4d17.md")).unwrap();
    assert!(brief.starts_with("# Add CSV export to the report command") && brief.contains("Use a semicolon as the separator"));
    // With no id, the newest chat of the project is the one to carry on from.
    assert!(w.run(&["continue"]).out.contains("3a9e4d17.md"));
    // A brief that is about to be sent to a model never carries a secret, whatever was asked for.
    let masked = w.run(&["continue", "2f6b", "--raw"]);
    assert_eq!(masked.code, 0, "{}", masked.err);
    assert!(!std::fs::read_to_string(w.root.join("data").join("handoff").join("2f6b1c9e.md")).unwrap().contains("ghp_"));
    check(&w, "continue-unknown-agent", &["continue", "3a9e", "--in", "emacs"], 2);
}

#[test]
fn the_skill_is_installed_only_where_an_agent_lives_and_removed_cleanly() {
    let w = World::new();
    let claude = w.root.join("home").join(".claude").join("skills").join("recall").join("SKILL.md");
    let shared = w.root.join("home").join(".agents").join("skills").join("recall").join("SKILL.md");
    assert_eq!(w.run(&["skill", "status"]).code, 1);
    let done = w.run(&["skill", "install"]);
    assert_eq!(done.code, 0, "{}", done.err);
    let text = std::fs::read_to_string(&claude).unwrap();
    assert!(
        text.starts_with("---\nname: recall\ndescription: ")
            && text.contains("ttk recent")
            && text.trim_end().ends_with("ttk skill remove -->")
    );
    assert_eq!(text, std::fs::read_to_string(&shared).unwrap());
    assert_eq!(w.run(&["skill", "status"]).code, 0);
    // The description is what every agent keeps in context, so it has to stay short.
    let description = text.lines().find(|l| l.starts_with("description: ")).unwrap();
    assert!(description.len() < 700, "{}", description.len());
    // A skill of the same name that someone else wrote is left alone.
    std::fs::write(&shared, "---\nname: recall\ndescription: mine\n---\n").unwrap();
    let kept = w.run(&["skill", "install"]);
    assert!(kept.out.contains("Left alone"), "{}", kept.out);
    assert_eq!(std::fs::read_to_string(&shared).unwrap(), "---\nname: recall\ndescription: mine\n---\n");
    let gone = w.run(&["skill", "remove"]);
    assert!(gone.out.contains("Removed") && gone.out.contains("Left alone"), "{}", gone.out);
    assert!(!claude.exists() && !claude.parent().unwrap().exists() && shared.exists());
    check(&w, "skill-print", &["skill", "print"], 0);
}

#[test]
fn caches_are_reused_and_rebuilt() {
    let w = World::new();
    let first = w.run(&["doctor"]);
    assert!(first.out.contains("This run read 16 changed logs"), "{}", first.out);
    // Each agent's line: its name padded to the longest, then how many transcripts it has. Antigravity has
    // two copies of one conversation and an empty log: one transcript. Kilo Code is not in the demo.
    let line = |name: &str, state: &str| format!("{name:<20} {state:<18} ");
    for (name, state) in [
        ("Claude Code", "5 transcripts"),
        ("Codex", "1 transcript"),
        ("Cursor", "2 transcripts"),
        ("Antigravity", "1 transcript"),
        ("Gemini CLI", "1 transcript"),
        ("Copilot CLI", "1 transcript"),
        ("VS Code Copilot Chat", "1 transcript"),
        ("Cline", "1 transcript"),
        ("Roo Code", "1 transcript"),
        ("Kilo Code", "folder not found"),
        ("Qwen Code", "1 transcript"),
        ("Pi", "1 transcript"),
    ] {
        assert!(first.out.contains(&line(name, state)), "{name}: {}", first.out);
    }
    let second = w.run(&["doctor"]);
    assert!(second.out.contains("This run read 0 changed logs"), "{}", second.out);
    // A log that grows is read again, and only that one.
    let log = w.root.join("home").join(".claude").join("projects");
    let chat = std::fs::read_dir(&log).unwrap().flatten().next().unwrap().path().join(format!("{EXPORT_CHAT}.jsonl"));
    let mut text = std::fs::read_to_string(&chat).unwrap();
    text.push_str("{\"type\":\"user\",\"uuid\":\"late-1\",\"parentUuid\":\"3a9e4d17-0030\",\"timestamp\":\"2026-11-15T11:59:00.000Z\",\"origin\":{\"kind\":\"human\"},\"message\":{\"role\":\"user\",\"content\":\"one more thing: commit it\"}}\n");
    std::fs::write(&chat, text).unwrap();
    assert!(w.run(&["doctor"]).out.contains("This run read 1 changed log "));
    assert!(w.run(&["find", "commit it"]).out.contains("one more thing: commit it"));
    let rebuilt = w.run(&["doctor", "--rebuild"]);
    assert!(rebuilt.out.contains("This run read 16 changed logs"), "{}", rebuilt.out);
}

#[test]
fn a_log_that_a_reader_fails_on_is_skipped_reported_and_not_tried_again() {
    let w = World::new();
    // Make the reader fail on one chat. Everything else must still be there, and the loss must be stated.
    let first = w.run_with(&["doctor"], &[("TTK_TEST_FAIL", &format!("{EXPORT_CHAT}.jsonl"))]);
    assert_eq!(first.code, 0, "{}", first.err);
    assert!(first.out.contains("1 log could not be read and was skipped"), "{}", first.out);
    let listed = w.run(&["recent"]);
    assert!(!listed.out.contains("3a9e4d17") && listed.out.contains("5e1f3a6b") && listed.out.contains("2f6b1c9e"), "{}", listed.out);
    // The failure is remembered: the log is not read again, even though the reader would now succeed.
    let again = w.run(&["doctor"]);
    assert!(again.out.contains("This run read 0 changed logs") && again.out.contains("1 log could not be read"), "{}", again.out);
    let list = std::fs::read_to_string(w.root.join("data").join("unreadable.txt")).unwrap();
    assert_eq!(list.lines().count(), 1, "{list}");
    // A rebuild gives it another chance.
    let rebuilt = w.run(&["doctor", "--rebuild"]);
    assert!(rebuilt.out.contains("This run read 16 changed logs") && !rebuilt.out.contains("could not be read"), "{}", rebuilt.out);
    assert!(w.run(&["recent"]).out.contains("3a9e4d17"));
}

#[test]
fn mistakes_explain_themselves() {
    let w = World::new();
    check(&w, "error-unknown-command", &["undo"], 2);
    check(&w, "error-unknown-option", &["recent", "--verbose"], 2);
    check(&w, "error-bad-since", &["recent", "--since", "soon"], 2);
    check(&w, "error-bad-agent", &["recent", "--agent", "windsurf"], 2);
    // An option that belongs to another command says where it belongs, rather than being ignored.
    let out = w.run(&["file", "src/tidewatch/report.py", "--v", "1", "--out", "old.py"]);
    assert_eq!(out.code, 2);
    assert!(out.err.contains("ttk restore <path> --v N --to <file>"), "{}", out.err);
    check(&w, "help", &["help"], 0);
    let v = w.run(&["--version"]);
    assert!(v.out.starts_with("ttk ") && v.code == 0);
}
