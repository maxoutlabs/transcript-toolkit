//! Claude Code.
//!
//! Store: `<config>/projects/<encoded-cwd>/<session-id>.jsonl`, one JSON record per line, append-only.
//! Subagents log to `<session-id>/subagents/agent-*.jsonl`, and large tool output is saved beside the log in
//! `<session-id>/tool-results/`. Copies of files taken before an edit go to `<config>/file-history/`.
//! `<config>` is `~/.claude` unless `CLAUDE_CONFIG_DIR` is set.
//!
//! Claude Code deletes all of this once it is older than `cleanupPeriodDays` (30 by default).

use super::Agent;
use crate::chat::{self, Block, State, B, QUEUED};
use crate::replay::{classify, str_of, Hunk, Op};
use crate::scan::{base_name, clean_title, has, lines, parse_ts, resolve, text_of, walk, walk_all, Ev, Session, K_BACKUP, K_LOG};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub static AGENT: Agent = Agent {
    id: "claude",
    name: "Claude",
    product: "Claude Code",
    home,
    shown: |h| h.join("projects"),
    transcripts: |h, out| walk(&h.join("projects"), out, 0),
    side_files,
    sniff: |head| has(head, "\"parentUuid\"") || has(head, "\"sessionId\""),
    session_id: super::stem_id,
    index,
    chat_line,
    talk_line,
    ops: |line, _| claude_ops(&line["toolUseResult"]),
    resume: |s| Some(format!("claude --resume {}", super::stem(s))),
    records: None,
};

fn home() -> PathBuf {
    crate::paths::agent_dir("CLAUDE_CONFIG_DIR", &[".claude"])
}

/// Everything a transcript points at: saved tool output and subagent details inside each session folder,
/// file snapshots, and pasted text. The agent's memory notes are not transcripts and are left alone.
fn side_files(home: &Path, out: &mut Vec<PathBuf>) {
    let projects = home.join("projects");
    let mut all = Vec::new();
    walk_all(&projects, &mut all, 0);
    out.extend(all.into_iter().filter(|p| {
        let rel: Vec<_> = p.strip_prefix(&projects).map(|r| r.components().collect()).unwrap_or_default();
        let jsonl = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jsonl"));
        // <project>/<session>/... only: files directly in a project folder, and its memory folder, are skipped.
        rel.len() >= 3 && !jsonl && rel[1].as_os_str() != "memory"
    }));
    walk_all(&home.join("file-history"), out, 0);
    walk_all(&home.join("paste-cache"), out, 0);
}

/// A single file or folder name: no separator, drive or parent folder in it.
fn plain_name(n: &str) -> bool {
    !n.is_empty() && n != "." && n != ".." && !n.contains(['/', '\\', ':', '\0'])
}

fn index(buf: &[u8], s: &mut Session) {
    let root = {
        let p = Path::new(&s.file);
        p.ancestors().find(|a| a.file_name().is_some_and(|n| n == "projects")).and_then(|a| a.parent()).map(Path::to_path_buf)
    };
    let stem = Path::new(&s.file).file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    s.sub = crate::agents::in_subagents_folder(&s.file);
    let mut rank = 0;
    let mut seen = HashSet::new();
    for (off, l) in lines(buf) {
        let result = has(l, "\"toolUseResult\"") && has(l, "\"filePath\"");
        let hist = has(l, "file-history-");
        let titled = has(l, "ai-title") || has(l, "custom-title");
        let first_user = rank == 0 && has(l, "\"user\"");
        let need_cwd = s.cwd.is_empty() && has(l, "\"cwd\"");
        if !(result || hist || titled || first_user || need_cwd) {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(l) else { continue };
        if s.cwd.is_empty() {
            if let Some(c) = v["cwd"].as_str() {
                s.cwd = c.to_string();
                s.project = base_name(c);
            }
        }
        let ty = v["type"].as_str().unwrap_or("");
        match ty {
            "custom-title" => {
                if let Some(t) = v["customTitle"].as_str() {
                    s.title = clean_title(t);
                    rank = 3;
                }
            }
            "ai-title" if rank < 3 => {
                let t = v.as_object().and_then(|o| o.iter().find(|(k, x)| k.to_lowercase().contains("title") && x.is_string()));
                if let Some((_, x)) = t {
                    s.title = clean_title(x.as_str().unwrap_or(""));
                    rank = 2;
                }
            }
            "user" if rank == 0 && v["isMeta"] != true && v["isCompactSummary"] != true => {
                let t = text_of(&v["message"]["content"]);
                let t = t.trim();
                if !t.is_empty() && !t.starts_with('<') {
                    s.title = clean_title(t);
                    rank = 1;
                }
            }
            _ => {}
        }
        let r = &v["toolUseResult"];
        if result && r.is_object() {
            let is_read = r["type"] == "text";
            let path = if is_read { r["file"]["filePath"].as_str() } else { r["filePath"].as_str() };
            let usable = is_read || r["content"].is_string() || r["oldString"].is_string();
            if let (Some(p), true) = (path, usable) {
                if let Some(path) = resolve(p, &s.cwd) {
                    let ts = v["timestamp"].as_str().map(parse_ts).unwrap_or(s.mtime);
                    s.evs.push(Ev { path, ts, off, len: l.len() as u32, kind: K_LOG, blk: 0, extra: String::new() });
                }
            }
        }
        if hist && (ty == "file-history-snapshot" || ty == "file-history-delta") {
            let Some(root) = &root else { continue };
            let sid = v["sessionId"].as_str().unwrap_or(&stem).to_string();
            let mut add = |raw: &str, b: &Value, s: &mut Session| {
                let Some(name) = b["backupFileName"].as_str() else { return };
                // Both come from the log: only plain names, so a log cannot point at a file anywhere else.
                if !plain_name(name) || !plain_name(&sid) {
                    return;
                }
                let Some(path) = resolve(raw, &s.cwd) else { return };
                if !seen.insert((path.clone(), name.to_string())) {
                    return;
                }
                let rel = Path::new("file-history").join(&sid).join(name);
                let blob = [root.clone(), home(), crate::vault::dir().join(AGENT.id)].iter().map(|r| r.join(&rel)).find(|b| b.is_file());
                if let Some(blob) = blob {
                    let ts = b["backupTime"].as_str().map(parse_ts).unwrap_or(s.mtime);
                    s.evs.push(Ev { path, ts, off, len: 0, kind: K_BACKUP, blk: 0, extra: blob.to_string_lossy().to_string() });
                }
            };
            if ty == "file-history-delta" {
                if let Some(p) = v["trackingPath"].as_str() {
                    add(p, &v["backup"], s);
                }
            } else if let Some(m) = v["snapshot"]["trackedFileBackups"].as_object() {
                for (p, b) in m {
                    add(p, b, s);
                }
            }
        }
    }
}

/// The text between `<name>` and `</name>`, if both are there.
fn tag<'a>(t: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let a = t.find(&open)? + open.len();
    let z = t[a..].find(&format!("</{name}>"))? + a;
    Some(t[a..z].trim())
}

/// Text that arrives in the user's seat. Only some of it was typed by the user: the rest is
/// command output, notices about background tasks and other things Claude Code adds itself.
fn user_text(v: &Value, t: &str, st: &mut State, out: &mut Vec<Block>) {
    let mut s = t.trim();
    if let Some(rest) = s.strip_prefix("<local-command-caveat>") {
        s = rest.split_once("</local-command-caveat>").map(|x| x.1).unwrap_or("").trim();
    }
    if s.is_empty() || s.starts_with("Caveat: The messages below were generated by the user while running local commands") {
        return;
    }
    const SKIPPED: [&str; 6] =
        ["<local-command-stdout>", "<local-command-stderr>", "<bash-stdout>", "<bash-stderr>", "<fork-boilerplate>", "<system-reminder>"];
    if SKIPPED.iter().any(|m| s.starts_with(m)) {
        return;
    }
    if s.starts_with("<task-notification>") {
        let what = tag(s, "summary").or_else(|| tag(s, "status")).unwrap_or("finished");
        chat::push(out, B::Note, format!("Background task: {}", chat::one_line(what)));
        return;
    }
    if s.starts_with("<command-name>") {
        let name = tag(s, "command-name").unwrap_or("");
        let args = tag(s, "command-args").unwrap_or("");
        chat::push(out, B::Note, chat::one_line(format!("{name} {args}").trim()));
        return;
    }
    if s.starts_with("<bash-input>") {
        chat::push(out, B::Note, format!("! {}", chat::one_line(tag(s, "bash-input").unwrap_or(""))));
        return;
    }
    if s.starts_with("[Request interrupted by user") {
        chat::push(out, B::Note, "Interrupted by user".to_string());
        return;
    }
    // Newer logs say who a message came from. Anything not typed by a person is shown as a note.
    if v["origin"]["kind"].as_str().is_some_and(|k| k != "human") {
        chat::push(out, B::Note, chat::one_line(s));
        return;
    }
    // A prompt with no parent opens the chat. A second one like it means the user went back to the very start.
    st.parents.push((out.len(), v["parentUuid"].as_str().unwrap_or("").to_string()));
    chat::push(out, B::User, s.to_string());
}

fn chat_line(v: &Value, st: &mut State, out: &mut Vec<Block>) {
    // A resumed chat can repeat records it already wrote; show each once.
    if let Some(u) = v["uuid"].as_str() {
        if !st.seen.insert(u.to_string()) {
            return;
        }
    }
    let ty = v["type"].as_str().unwrap_or("");
    match ty {
        "system" => match v["subtype"].as_str().unwrap_or("") {
            "compact_boundary" => chat::push(out, B::Compact, chat::COMPACT_NOTE.to_string()),
            // A short status note Claude writes when the user has been away.
            "away_summary" => {
                let t = v["content"].as_str().unwrap_or("").trim();
                if !t.is_empty() {
                    chat::push(out, B::Recap, t.to_string());
                }
            }
            _ => {}
        },
        // A prompt typed while the agent was still working is logged as an attachment, not as a user message.
        "attachment" => {
            let a = &v["attachment"];
            if a["type"] == "queued_command" && a["commandMode"] == "prompt" {
                let t = chat::result_text(&a["prompt"]);
                if !t.trim().is_empty() {
                    chat::push(out, B::User, t.trim().to_string());
                    out.last_mut().unwrap().flags |= QUEUED;
                }
            }
        }
        _ => {}
    }
    if (ty != "user" && ty != "assistant") || v["isMeta"] == true {
        return;
    }
    let content = &v["message"]["content"];
    if v["isCompactSummary"] == true {
        chat::push(out, B::Summary, chat::result_text(content));
        return;
    }
    let user = ty == "user";
    if let Some(s) = content.as_str() {
        if user {
            user_text(v, s, st, out);
        } else if !s.trim().is_empty() {
            chat::push(out, B::Agent, s.to_string());
        }
        return;
    }
    for b in content.as_array().into_iter().flatten() {
        match b["type"].as_str().unwrap_or("") {
            "text" => {
                let t = b["text"].as_str().unwrap_or("");
                if user {
                    user_text(v, t, st, out);
                } else if v["isApiErrorMessage"] == true {
                    chat::push(out, B::Note, chat::one_line(t));
                } else if !t.trim().is_empty() {
                    chat::push(out, B::Agent, t.to_string());
                }
            }
            "thinking" if !st.lite => {
                let t = b["thinking"].as_str().unwrap_or("");
                if !t.trim().is_empty() {
                    chat::push(out, B::Think, t.to_string());
                }
            }
            "tool_use" => chat::tool_call(st, out, b["name"].as_str().unwrap_or("tool"), &b["input"], b["id"].as_str()),
            "tool_result" if !st.lite => {
                let t = chat::result_text(&b["content"]);
                if !t.trim().is_empty() {
                    chat::call_output(st, out, b["tool_use_id"].as_str(), t);
                }
            }
            _ => {}
        }
    }
}

/// Lines that can hold conversation. Tool results are most of a log by size and are skipped unparsed.
fn talk_line(l: &[u8]) -> bool {
    // Claude Code writes compact JSON. A log written again with a space after each colon, by a backup or
    // conversion script, must not lose its prompts, so both forms count.
    let is = |compact: &str, spaced: &str| has(l, compact) || has(l, spaced);
    if is("\"type\":\"assistant\"", "\"type\": \"assistant\"")
        || is("\"type\":\"system\"", "\"type\": \"system\"")
        || has(l, "\"queued_command\"")
    {
        return true;
    }
    is("\"type\":\"user\"", "\"type\": \"user\"") && !has(l, "\"tool_use_id\"")
}

fn claude_ops(r: &Value) -> Vec<Op> {
    if r["type"] == "text" {
        let f = &r["file"];
        let (start, num, total) = (
            f["startLine"].as_u64().unwrap_or(1) as usize,
            f["numLines"].as_u64().unwrap_or(0) as usize,
            f["totalLines"].as_u64().unwrap_or(0) as usize,
        );
        let text = str_of(&f["content"]);
        return if start <= 1 && num >= total { vec![Op::Full { text, label: "Read" }] } else { vec![Op::Slice { text, start, total }] };
    }
    if r["content"].is_string() && (r["type"] == "create" || r["type"] == "update") {
        return vec![Op::Full { text: str_of(&r["content"]), label: "Write" }];
    }
    if r["oldString"].is_string() {
        let hunks = r["structuredPatch"].as_array().map(|a| a.iter().map(structured_hunk).collect()).unwrap_or_default();
        return vec![Op::Edit {
            old: str_of(&r["oldString"]),
            new: str_of(&r["newString"]),
            all: r["replaceAll"] == true,
            orig: r["originalFile"].as_str().map(str::to_string),
            hunks,
        }];
    }
    vec![]
}

fn structured_hunk(h: &Value) -> Hunk {
    let mut out = Hunk { hint: h["oldStart"].as_u64().map(|n| n as usize), anchor: None, old: vec![], new: vec![] };
    for l in h["lines"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        classify(l, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_name_from_a_log_cannot_leave_the_backup_folder() {
        assert!(plain_name("3f2a9c@v2") && plain_name("0123abcd-uuid"));
        for bad in ["", ".", "..", "../x", "a/b", r"a\b", r"C:\Windows\win.ini", "/etc/passwd", "C:x"] {
            assert!(!plain_name(bad), "{bad}");
        }
    }
}
