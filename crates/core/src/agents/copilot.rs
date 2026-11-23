//! GitHub Copilot CLI.
//!
//! Store: `~/.copilot/session-state/<session id>/events.jsonl`, beside `workspace.yaml`, which holds the
//! session's folder, repository, branch and name. `COPILOT_HOME` replaces `~/.copilot`. Versions before 1.0
//! wrote the same events to `session-state/<session id>.jsonl`; current versions skip those files, so this is
//! the one way left to read them.
//!
//! The log is a list of events. A tool call's start and its outcome are separate events, and `records` joins
//! them, so a file version is only taken from a call that succeeded. A rewind rewrites the log without the
//! events after the point rewound to, so those are gone from disk (a hard link in the vault follows the
//! rewrite); only a `session.snapshot_rewind` event is left, shown as a note. A subagent's own messages and
//! tool calls carry the id of the call that started it and are left out of the conversation, but the files
//! they changed still count.
//!
//! Written from Copilot CLI's published event schema (schemas/session-events.schema.json) and its tool
//! definitions, version 1.0.60. Not yet checked against real Copilot CLI logs.

use super::Agent;
use crate::chat::{self, Block, State, B};
use crate::replay::{add_body, parse_hunks, Op};
use crate::scan::{base_name, clean_title, common_dir, has, lines, normalize, parse_ts, patch_sections, Ev, Session, K_LOG};
use crate::words::plural;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub static AGENT: Agent = Agent {
    id: "copilot",
    name: "Copilot",
    product: "Copilot CLI",
    home,
    shown: |h| h.join("session-state"),
    transcripts,
    side_files,
    sniff: |head| has(head, "\"session.start\"") && has(head, "\"copilotVersion\""),
    session_id,
    index,
    chat_line,
    talk_line: |_| true,
    ops: |rec, ev| file_ops(rec, &ev.path),
    resume,
    records: Some(records),
};

fn home() -> PathBuf {
    crate::paths::agent_dir("COPILOT_HOME", &[".copilot"])
}

fn transcripts(home: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(home.join("session-state")) else { return };
    for e in rd.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => {
                let log = p.join("events.jsonl");
                if log.is_file() {
                    out.push(log);
                }
            }
            // Written by versions before 1.0.
            Ok(t) if t.is_file() && p.extension().is_some_and(|x| x == "jsonl") => out.push(p),
            _ => {}
        }
    }
}

/// What the CLI keeps beside each log: the session's name and folder, and its plan.
fn side_files(home: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(home.join("session-state")) else { return };
    for e in rd.flatten() {
        for name in ["workspace.yaml", "plan.md"] {
            let p = e.path().join(name);
            if p.is_file() {
                out.push(p);
            }
        }
    }
}

/// A session's folder is named after its id; a log from before 1.0 is.
fn session_id(file: &Path) -> String {
    if file.file_name().is_some_and(|n| n == "events.jsonl") {
        file.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
    } else {
        super::stem_id(file)
    }
}

/// `copilot --resume` takes the session's id. Current versions cannot open logs from before 1.0.
fn resume(s: &Session) -> Option<String> {
    let f = Path::new(&s.file);
    f.file_name().is_some_and(|n| n == "events.jsonl").then(|| format!("copilot --resume {}", session_id(f)))
}

/// The events as they finally stand: each tool call's outcome joined to its start (as `_result`), with the
/// session's folder at that point (as `_cwd`); an assistant message written more than once kept once, where
/// it was first written; events that were never meant to be kept left out.
fn records(buf: &[u8]) -> Vec<(u64, Value)> {
    let mut out: Vec<(u64, Value)> = Vec::new();
    let mut calls: HashMap<String, usize> = HashMap::new();
    let mut messages: HashMap<String, usize> = HashMap::new();
    let mut cwd = String::new();
    let mut reasoned = false;
    for (off, l) in lines(buf) {
        let Ok(mut v) = serde_json::from_slice::<Value>(l) else { continue };
        if v["ephemeral"] == true {
            continue;
        }
        let kind = v["type"].as_str().unwrap_or("").to_string();
        match kind.as_str() {
            "session.start" | "session.resume" => {
                if let Some(c) = v["data"]["context"]["cwd"].as_str() {
                    cwd = c.to_string();
                }
            }
            "assistant.reasoning" => reasoned = true,
            "assistant.message" => {
                // Reasoning that had an event of its own is not shown a second time.
                if std::mem::take(&mut reasoned) {
                    if let Some(d) = v["data"].as_object_mut() {
                        d.remove("reasoningText");
                    }
                }
                if let Some(id) = v["data"]["messageId"].as_str().map(str::to_string) {
                    if let Some(&i) = messages.get(&id) {
                        out[i].1 = v;
                        continue;
                    }
                    messages.insert(id, out.len());
                }
            }
            "tool.execution_start" => {
                if let Some(id) = v["data"]["toolCallId"].as_str() {
                    calls.insert(id.to_string(), out.len());
                }
                v["_cwd"] = Value::String(cwd.clone());
            }
            "tool.execution_complete" => {
                let start = v["data"]["toolCallId"].as_str().and_then(|id| calls.get(id)).copied();
                if let Some(i) = start {
                    out[i].1["_result"] = v["data"].take();
                    continue;
                }
            }
            "session.snapshot_rewind" => {
                // Current versions remove what was rewound before writing this event. Anything of it still here
                // is kept and marked, as a rewind is in other agents.
                let to = v["data"]["upToEventId"].as_str().map(str::to_string);
                if let Some(at) = to.and_then(|id| out.iter().position(|(_, r)| r["id"].as_str() == Some(id.as_str()))) {
                    for r in &mut out[at..] {
                        r.1["_superseded"] = Value::Bool(true);
                    }
                }
            }
            _ => {}
        }
        out.push((off, v));
    }
    out
}

/// A path as the tool call meant it: absolute, or relative to the session's folder.
fn resolve(p: &str, cwd: &str) -> Option<String> {
    let p = p.trim();
    let p = p.strip_prefix("./").or_else(|| p.strip_prefix(".\\")).unwrap_or(p);
    crate::scan::resolve(p, cwd)
}

/// The text of an `apply_patch` call. It takes the patch itself rather than named arguments.
fn patch_text(rec: &Value) -> Option<&str> {
    let d = &rec["data"];
    if d["toolName"] != "apply_patch" {
        return None;
    }
    let a = &d["arguments"];
    a.as_str().or(a["input"].as_str()).or(a["patch"].as_str())
}

/// The files a tool call names, as absolute paths.
fn touched(rec: &Value) -> Vec<String> {
    let cwd = rec["_cwd"].as_str().unwrap_or("");
    match patch_text(rec) {
        Some(t) => patch_sections(t).iter().filter_map(|(_, p, _)| resolve(p, cwd)).collect(),
        None => rec["data"]["arguments"]["path"].as_str().and_then(|p| resolve(p, cwd)).into_iter().collect(),
    }
}

/// A whole file, from what `view` returned: every line numbered from 1, with nothing cut. A read that was
/// cut, by the tool or on its way to the model, is not a whole file and gives no version.
fn whole_read(r: &Value) -> Option<String> {
    let out = r["result"]["content"].as_str()?;
    if out.contains("[Output truncated.") || out.contains(" too long - dropped ") {
        return None;
    }
    let mut text = Vec::new();
    for (i, line) in out.split('\n').enumerate() {
        let n = format!("{}.", i + 1);
        // An empty line is `N. `; the last one is how a file that ends with a newline comes out.
        let rest = line.strip_prefix(n.as_str()).and_then(|r| if r.is_empty() { Some(r) } else { r.strip_prefix(' ') })?;
        text.push(rest);
    }
    Some(text.join("\n"))
}

fn file_ops(rec: &Value, path: &str) -> Vec<Op> {
    // A call that failed, or has no recorded outcome, may not have changed anything.
    if rec["_result"]["success"] != true {
        return vec![];
    }
    let d = &rec["data"];
    let a = &d["arguments"];
    if let Some(patch) = patch_text(rec) {
        let cwd = rec["_cwd"].as_str().unwrap_or("");
        for (kind, p, body) in patch_sections(patch) {
            if resolve(&p, cwd).is_some_and(|r| crate::scan::same_file(&r, path)) {
                return match kind {
                    'A' => vec![Op::Full { text: add_body(&body), label: "Create" }],
                    'D' => vec![Op::Delete],
                    _ => vec![Op::Patch { hunks: parse_hunks(&body) }],
                };
            }
        }
        return vec![];
    }
    let text = |k: &str| a[k].as_str().map(str::to_string);
    let name = d["toolName"].as_str().unwrap_or("");
    // The older editor tool takes a command, and does what the tool of that name does.
    let command = if name == "str_replace_editor" { a["command"].as_str().unwrap_or("") } else { name };
    match command {
        "create" => text("file_text").map(|t| vec![Op::Full { text: t, label: "Create" }]).unwrap_or_default(),
        "edit" | "str_replace" => match (text("old_str").filter(|o| !o.is_empty()), text("new_str")) {
            (Some(old), Some(new)) => vec![Op::Edit { old, new, all: false, orig: None, hunks: vec![] }],
            // With nothing to replace, an edit succeeds only on an empty file, which it fills.
            (None, Some(new)) => vec![Op::Full { text: new, label: "Edit" }],
            _ => vec![],
        },
        "view" if a.get("view_range").is_none_or(Value::is_null) => {
            whole_read(&rec["_result"]).map(|t| vec![Op::Full { text: t, label: "Read" }]).unwrap_or_default()
        }
        _ => vec![],
    }
}

/// The fields of `workspace.yaml` that matter here. It is written by a YAML library without line folding,
/// so each is one `key: value` line; the value may be quoted.
fn workspace(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        if line.starts_with([' ', '\t', '#', '-']) {
            continue;
        }
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.trim();
        let v = if v.starts_with('"') {
            serde_json::from_str::<String>(v).unwrap_or_else(|_| v.trim_matches('"').to_string())
        } else if let Some(inner) = v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
            inner.replace("''", "'")
        } else {
            v.to_string()
        };
        out.insert(k.trim().to_string(), v);
    }
    out
}

fn index(buf: &[u8], s: &mut Session) {
    let mut paths: Vec<String> = Vec::new();
    let (mut first_prompt, mut titled, mut cwd) = (String::new(), String::new(), String::new());
    for (off, v) in records(buf) {
        let d = &v["data"];
        let gone = v["_superseded"] == true;
        match v["type"].as_str().unwrap_or("") {
            "session.start" | "session.resume" if cwd.is_empty() => cwd = d["context"]["cwd"].as_str().unwrap_or("").to_string(),
            "session.title_changed" => titled = d["title"].as_str().unwrap_or("").to_string(),
            "user.message" if first_prompt.is_empty() && !gone && typed(d) => {
                first_prompt = d["content"].as_str().unwrap_or("").trim().to_string();
            }
            "tool.execution_start" => {
                for path in touched(&v) {
                    paths.push(path.clone());
                    if gone || file_ops(&v, &path).is_empty() {
                        continue;
                    }
                    let ts = v["timestamp"].as_str().map(parse_ts).unwrap_or(s.mtime);
                    s.evs.push(Ev { path, ts, off, len: 0, kind: K_LOG, blk: 0, extra: String::new() });
                }
            }
            _ => {}
        }
    }
    // A name the user gave the session, then its summary, then the title Copilot CLI chose, then the prompt.
    let meta = Path::new(&s.file)
        .file_name()
        .filter(|n| *n == "events.jsonl")
        .and_then(|_| std::fs::read_to_string(Path::new(&s.file).with_file_name("workspace.yaml")).ok())
        .map(|t| workspace(&t))
        .unwrap_or_default();
    let pick = |k: &str| meta.get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let title = pick("name").or_else(|| pick("summary")).unwrap_or(if titled.trim().is_empty() { first_prompt } else { titled });
    s.title = clean_title(&title);
    // The folder: from the session's start, then its workspace file, then the folder holding what it touched.
    if cwd.is_empty() {
        cwd = pick("cwd").unwrap_or_default();
    }
    if cwd.is_empty() && !paths.is_empty() {
        crate::sort::by(&mut paths, |a, b| a.cmp(b));
        paths.dedup();
        let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
        cwd = if refs.len() == 1 {
            Path::new(refs[0]).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
        } else {
            common_dir(&refs).unwrap_or_default()
        };
    }
    if let Some(c) = normalize(&cwd) {
        s.project = base_name(&c);
        s.cwd = c;
    }
}

/// Whether a user message is something the user typed, rather than one added for them by a skill or by
/// autopilot, or a shell command typed after `!`.
fn typed(d: &Value) -> bool {
    d["isAutopilotContinuation"] != true && d["source"].as_str().is_none_or(str::is_empty) && d["agentMode"] != "shell"
}

fn push_text(out: &mut Vec<Block>, kind: B, t: Option<&str>) {
    if let Some(t) = t.map(str::trim).filter(|t| !t.is_empty()) {
        chat::push(out, kind, t.to_string());
    }
}

fn chat_line(v: &Value, st: &mut State, out: &mut Vec<Block>) {
    let d = &v["data"];
    // A subagent's own messages and tool calls belong to the call that started it.
    if d["parentToolCallId"].as_str().is_some_and(|p| !p.is_empty()) {
        return;
    }
    match v["type"].as_str().unwrap_or("") {
        "user.message" => {
            let t = d["content"].as_str().unwrap_or("").trim();
            if t.is_empty() {
            } else if d["agentMode"] == "shell" {
                chat::push(out, B::Note, format!("Shell: {}", chat::one_line(t)));
            } else if d["isAutopilotContinuation"] == true {
                chat::push(out, B::Note, "Autopilot continued".to_string());
            } else if let Some(src) = d["source"].as_str().filter(|s| !s.is_empty()) {
                chat::push(out, B::Note, format!("Added by {src}: {}", chat::one_line(t)));
            } else if t.starts_with('/') {
                chat::push(out, B::Note, chat::one_line(t));
            } else {
                chat::push(out, B::User, t.to_string());
            }
        }
        "assistant.reasoning" if !st.lite => push_text(out, B::Think, d["content"].as_str()),
        "assistant.message" => {
            if !st.lite {
                push_text(out, B::Think, d["reasoningText"].as_str());
            }
            push_text(out, B::Agent, d["content"].as_str());
        }
        "tool.execution_start" => {
            let name = d["toolName"].as_str().unwrap_or("tool");
            match patch_text(v) {
                Some(p) => {
                    let files: Vec<String> = patch_sections(p).into_iter().map(|(_, f, _)| f).collect();
                    chat::push(out, B::Tool, format!("{name}: {}", files.join(", ")));
                    if !st.lite {
                        chat::push(out, B::Detail, p.trim_end().to_string());
                    }
                }
                None => chat::tool(st, out, name, &d["arguments"]),
            }
            if !st.lite {
                let r = &v["_result"];
                let said = r["result"]["detailedContent"].as_str().or(r["result"]["content"].as_str()).map(str::to_string);
                let said = said.or_else(|| r["error"]["message"].as_str().map(|e| format!("Error: {e}")));
                push_text(out, B::Detail, said.as_deref());
            }
        }
        "session.compaction_complete" if d["success"] == true => {
            chat::push(out, B::Compact, "Compacted. The agent continued from a summary of the messages above.".to_string());
            push_text(out, B::Summary, d["summaryContent"].as_str());
        }
        "session.truncation" => {
            let n = d["messagesRemovedDuringTruncation"].as_u64().unwrap_or(0);
            chat::push(
                out,
                B::Note,
                format!(
                    "Context full: the agent stopped seeing its {} (still in this log)",
                    plural(n, "oldest message", "oldest messages")
                ),
            );
        }
        "session.snapshot_rewind" => {
            let n = d["eventsRemoved"].as_u64().unwrap_or(0);
            chat::push(
                out,
                B::Note,
                format!("Rewound here: Copilot CLI removed the {} that followed from its log", plural(n, "event", "events")),
            );
        }
        "abort" => chat::push(out, B::Note, "Interrupted by user".to_string()),
        "session.error" => push_text(out, B::Note, d["message"].as_str().map(|m| format!("Error: {}", chat::one_line(m))).as_deref()),
        "session.warning" => push_text(out, B::Note, d["message"].as_str().map(|m| format!("Warning: {}", chat::one_line(m))).as_deref()),
        "system.notification" => {
            let k = &d["kind"];
            let what = k["description"].as_str().unwrap_or("").trim();
            let line = match k["type"].as_str().unwrap_or("") {
                "agent_completed" => {
                    Some(format!("Background task: {what} {}", if k["status"] == "failed" { "failed" } else { "finished" }))
                }
                "shell_completed" | "shell_detached_completed" => Some(format!("Background command finished: {what}")),
                _ => None,
            };
            if let Some(l) = line {
                chat::push(out, B::Note, chat::one_line(&l));
            }
        }
        "session.task_complete" => push_text(out, B::Recap, d["summary"].as_str()),
        "session.model_change" => push_text(out, B::Note, d["newModel"].as_str().map(|m| format!("/model {m}")).as_deref()),
        "command.execute" => push_text(out, B::Note, d["command"].as_str().map(chat::one_line).as_deref()),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn log(lines: &[Value]) -> Vec<u8> {
        lines.iter().map(|l| l.to_string() + "\n").collect::<String>().into_bytes()
    }

    fn ev(id: &str, kind: &str, data: Value) -> Value {
        json!({"id": id, "timestamp": "2026-11-13T18:00:00.000Z", "parentId": null, "type": kind, "data": data})
    }

    #[test]
    fn a_tool_call_is_joined_to_its_outcome_and_only_a_success_gives_a_version() {
        let b = log(&[
            ev("e1", "session.start", json!({"sessionId": "s", "copilotVersion": "1.0.60", "context": {"cwd": "/w/app"}})),
            ev("e2", "user.message", json!({"content": "add a station option"})),
            ev("e3", "assistant.message", json!({"messageId": "m1", "content": "Reading", "reasoningText": "think"})),
            ev(
                "e4",
                "tool.execution_start",
                json!({"toolCallId": "t1", "toolName": "edit", "arguments": {"path": "/w/app/cli.py", "old_str": "a", "new_str": "b"}}),
            ),
            ev("e5", "tool.execution_complete", json!({"toolCallId": "t1", "success": false, "error": {"message": "No match found"}})),
            ev(
                "e6",
                "tool.execution_start",
                json!({"toolCallId": "t2", "toolName": "edit", "arguments": {"path": "/w/app/cli.py", "old_str": "x", "new_str": "y"}}),
            ),
            ev("e7", "tool.execution_complete", json!({"toolCallId": "t2", "success": true, "result": {"content": "File updated."}})),
            json!({"id": "e8", "type": "assistant.message_delta", "ephemeral": true, "data": {"deltaContent": "x"}}),
        ]);
        let r = records(&b);
        assert_eq!(r.len(), 5, "the outcomes are joined and the passing event is left out");
        assert_eq!(r[3].1["_result"]["success"], false);
        assert!(file_ops(&r[3].1, "/w/app/cli.py").is_empty());
        assert!(
            matches!(file_ops(&r[4].1, "/w/app/cli.py").as_slice(), [Op::Edit { old, new, all: false, .. }] if old == "x" && new == "y")
        );
        let blocks = chat::read(&b, crate::agents::COPILOT, false);
        let kinds: Vec<(B, &str)> = blocks.iter().map(|x| (x.kind, x.text.as_str())).collect();
        assert_eq!(kinds[0], (B::User, "add a station option"));
        assert_eq!(kinds[1], (B::Think, "think"));
        assert_eq!(kinds[2], (B::Agent, "Reading"));
        assert!(kinds.contains(&(B::Detail, "Error: No match found")), "{kinds:?}");
    }

    #[test]
    fn a_patch_names_files_relative_to_the_session_folder() {
        let patch = "*** Begin Patch\n*** Add File: tests/test_a.py\n+def test():\n+    pass\n*** Update File: src/a.py\n@@\n-old\n+new\n*** End Patch\n";
        let b = log(&[
            ev("e1", "session.start", json!({"sessionId": "s", "copilotVersion": "1.0.60", "context": {"cwd": "/w/app"}})),
            ev("e2", "tool.execution_start", json!({"toolCallId": "t1", "toolName": "apply_patch", "arguments": patch})),
            ev("e3", "tool.execution_complete", json!({"toolCallId": "t1", "success": true, "result": {"content": "Done"}})),
        ]);
        let r = records(&b);
        let call = &r[1].1;
        assert_eq!(touched(call), vec!["/w/app/tests/test_a.py".to_string(), "/w/app/src/a.py".to_string()]);
        assert!(
            matches!(file_ops(call, "/w/app/tests/test_a.py").as_slice(), [Op::Full { text, .. }] if text == "def test():\n    pass\n")
        );
        assert!(matches!(file_ops(call, "/w/app/src/a.py").as_slice(), [Op::Patch { .. }]));
        let lite = chat::read(&b, crate::agents::COPILOT, true);
        assert_eq!(lite[0].text, "apply_patch: tests/test_a.py, src/a.py");
    }

    #[test]
    fn a_read_is_a_whole_file_only_when_nothing_was_cut() {
        let ok = |content: &str| whole_read(&json!({"result": {"content": content}}));
        assert_eq!(ok("1. import os\n2. \n3. print(1)\n4. "), Some("import os\n\nprint(1)\n".to_string()));
        assert_eq!(ok("1. one line"), Some("one line".to_string()));
        assert_eq!(ok("1. a\n3. c"), None);
        assert_eq!(ok("1. a\n<output too long - dropped 40 lines from the middle>\n42. z"), None);
        assert_eq!(ok("1. a\n2. b\n\n[Output truncated. Use view_range=[3, ...] to continue reading.]"), None);
        assert_eq!(ok("File too large to read at once (2.1 MB)."), None);
    }

    #[test]
    fn a_rewind_marks_what_is_still_there_and_messages_written_twice_are_kept_once() {
        let b = log(&[
            ev("e1", "user.message", json!({"content": "first"})),
            ev("e2", "assistant.message", json!({"messageId": "m1", "content": "par"})),
            ev("e3", "assistant.message", json!({"messageId": "m1", "content": "partial, then whole"})),
            ev("e4", "user.message", json!({"content": "second"})),
            ev("e5", "session.snapshot_rewind", json!({"upToEventId": "e4", "eventsRemoved": 1})),
            ev("e6", "user.message", json!({"content": "third"})),
        ]);
        let blocks = chat::read(&b, crate::agents::COPILOT, true);
        let k: Vec<(B, &str, u8)> = blocks.iter().map(|x| (x.kind, x.text.as_str(), x.flags)).collect();
        assert_eq!(k[1], (B::Agent, "partial, then whole", 0));
        assert_eq!(k[2], (B::User, "second", chat::SUPERSEDED));
        assert_eq!(k[3].0, B::Note);
        assert_eq!(k[4], (B::User, "third", 0));
    }

    #[test]
    fn messages_the_user_did_not_type_are_notes() {
        let b = log(&[
            ev("e1", "user.message", json!({"content": "continue", "isAutopilotContinuation": true})),
            ev("e2", "user.message", json!({"content": "Use the pdf skill", "source": "skill-pdf"})),
            ev("e3", "user.message", json!({"content": "git status", "agentMode": "shell"})),
        ]);
        assert!(chat::read(&b, crate::agents::COPILOT, true).iter().all(|x| x.kind == B::Note));
    }

    #[test]
    fn ids_titles_and_workspace_fields() {
        assert_eq!(session_id(Path::new("/h/.copilot/session-state/9b4e7c21-aaaa/events.jsonl")), "9b4e7c21-aaaa");
        assert_eq!(session_id(Path::new("/h/.copilot/session-state/1f2e3d4c-bbbb.jsonl")), "1f2e3d4c-bbbb");
        let w = workspace("id: x\ncwd: /w/app\nsummary: \"Fix: the parser\"\nname: 'It''s mine'\nbranch: main\n");
        assert_eq!((w["cwd"].as_str(), w["summary"].as_str(), w["name"].as_str()), ("/w/app", "Fix: the parser", "It's mine"));
    }
}
