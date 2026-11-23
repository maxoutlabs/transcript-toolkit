//! Pi, the coding agent.
//!
//! Store: `~/.pi/agent/sessions/--<project folder>--/<time>_<session id>.jsonl`; `PI_CODING_AGENT_SESSION_DIR`
//! moves the sessions folder. The first line describes the session and names its folder. The entries after
//! it form a tree by `id` and `parentId`: going back to an earlier point starts a new branch and leaves the
//! old one in the file. The chat is the branch the last entry ends, and the rest is kept and marked as
//! rewound. A tool's outcome is a separate `toolResult` message; `records` joins it to the call, so a file
//! version is only taken from a call that succeeded.
//!
//! Written from Pi's documentation of its format (packages/coding-agent/docs/session-format.md and
//! message-types.md) and its tools (src/core/tools). Not yet checked against real Pi logs.

use super::Agent;
use crate::chat::{self, Block, State, B};
use crate::replay::Op;
use crate::scan::{base_name, clean_title, has, lines, Ev, Session, K_LOG};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub static AGENT: Agent = Agent {
    id: "pi",
    name: "Pi",
    product: "Pi",
    home,
    shown: |h| h.to_path_buf(),
    transcripts,
    side_files: |_, _| {},
    sniff: |head| has(head, "\"type\":\"session\"") && has(head, "\"cwd\"") && !has(head, "\"sessionId\""),
    session_id,
    index,
    chat_line,
    talk_line: |_| true,
    ops: |rec, ev| file_ops(rec, ev.blk as usize, &ev.path),
    resume: |s| Some(format!("pi --session {}", session_id(Path::new(&s.file)))),
    records: Some(records),
};

fn home() -> PathBuf {
    crate::paths::agent_dir("PI_CODING_AGENT_SESSION_DIR", &[".pi", "agent", "sessions"])
}

fn transcripts(home: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(home) else { return };
    for e in rd.flatten() {
        let Ok(files) = std::fs::read_dir(e.path()) else { continue };
        for f in files.flatten() {
            let p = f.path();
            if p.extension().is_some_and(|x| x == "jsonl") && p.is_file() {
                out.push(p);
            }
        }
    }
}

/// `2026-11-13T10-00-00-000Z_<id>`: the id comes after the time.
fn session_id(file: &Path) -> String {
    let stem = super::stem_id(file);
    stem.split_once('_').map(|x| x.1.to_string()).unwrap_or(stem)
}

/// The entries after the header, each with the session's folder (`_cwd`), the outcome of its tool calls
/// (`_status`, true when a call succeeded) and, when it is off the chat's last branch, `_superseded`.
fn records(buf: &[u8]) -> Vec<(u64, Value)> {
    let mut out: Vec<(u64, Value)> = Vec::new();
    let mut cwd = String::new();
    let mut ok: HashMap<String, bool> = HashMap::new();
    for (off, l) in lines(buf) {
        let Ok(v) = serde_json::from_slice::<Value>(l) else { continue };
        if v["type"] == "session" {
            cwd = v["cwd"].as_str().unwrap_or("").to_string();
            continue;
        }
        let m = &v["message"];
        if m["role"] == "toolResult" {
            if let Some(id) = m["toolCallId"].as_str() {
                ok.insert(id.to_string(), m["isError"] != true);
            }
        }
        out.push((off, v));
    }
    let parent: HashMap<&str, &str> = out.iter().filter_map(|(_, v)| Some((v["id"].as_str()?, v["parentId"].as_str()?))).collect();
    let mut live: HashSet<String> = HashSet::new();
    let mut at = out.last().and_then(|(_, v)| v["id"].as_str());
    while let Some(id) = at {
        if !live.insert(id.to_string()) {
            break;
        }
        at = parent.get(id).copied();
    }
    for (_, v) in &mut out {
        if v["id"].as_str().is_some_and(|id| !live.contains(id)) {
            v["_superseded"] = Value::Bool(true);
        }
        v["_cwd"] = Value::String(cwd.clone());
        if v["message"]["role"] == "assistant" {
            let st: serde_json::Map<String, Value> =
                calls(v).filter_map(|c| c["id"].as_str()).filter_map(|id| ok.get(id).map(|s| (id.to_string(), Value::Bool(*s)))).collect();
            v["_status"] = Value::Object(st);
        }
    }
    out
}

fn blocks(v: &Value) -> impl Iterator<Item = &Value> {
    v["message"]["content"].as_array().into_iter().flatten()
}

fn calls(v: &Value) -> impl Iterator<Item = &Value> {
    blocks(v).filter(|b| b["type"] == "toolCall")
}

/// The text of a message: a string, or its text blocks.
fn text_of(v: &Value) -> String {
    match &v["message"]["content"] {
        Value::String(s) => s.trim().to_string(),
        _ => blocks(v).filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n").trim().to_string(),
    }
}

fn file_ops(rec: &Value, i: usize, path: &str) -> Vec<Op> {
    let Some(call) = calls(rec).nth(i) else { return vec![] };
    if rec["_status"][call["id"].as_str().unwrap_or("")] != true {
        return vec![];
    }
    let a = &call["arguments"];
    let cwd = rec["_cwd"].as_str().unwrap_or("");
    if a["path"].as_str().and_then(|p| crate::scan::resolve(p, cwd)).is_none_or(|p| !crate::scan::same_file(&p, path)) {
        return vec![];
    }
    match call["name"].as_str().unwrap_or("") {
        "write" => a["content"].as_str().map(|t| vec![Op::Full { text: t.to_string(), label: "Write" }]).unwrap_or_default(),
        "edit" => {
            // One call can make several replacements; older versions took one pair at the top level.
            let pairs: Vec<&Value> = match a["edits"].as_array() {
                Some(e) => e.iter().collect(),
                None => vec![a],
            };
            pairs
                .into_iter()
                .filter_map(|e| Some((e["oldText"].as_str()?.to_string(), e["newText"].as_str()?.to_string())))
                .map(|(old, new)| Op::Edit { old, new, all: false, orig: None, hunks: vec![] })
                .collect()
        }
        _ => vec![],
    }
}

fn index(buf: &[u8], s: &mut Session) {
    let (mut title, mut named, mut cwd) = (String::new(), String::new(), String::new());
    for (off, v) in records(buf) {
        cwd = v["_cwd"].as_str().unwrap_or("").to_string();
        if v["type"] == "session_info" {
            named = v["name"].as_str().unwrap_or("").to_string();
        }
        if v["_superseded"] == true {
            continue;
        }
        let role = v["message"]["role"].as_str().unwrap_or("");
        if title.is_empty() && role == "user" {
            title = text_of(&v);
        }
        if role == "assistant" {
            for (i, call) in calls(&v).enumerate() {
                let Some(path) = call["arguments"]["path"].as_str().and_then(|p| crate::scan::resolve(p, &cwd)) else { continue };
                if !file_ops(&v, i, &path).is_empty() {
                    let ts = v["timestamp"].as_str().map(crate::scan::parse_ts).unwrap_or(s.mtime);
                    s.evs.push(Ev { path, ts, off, len: 0, kind: K_LOG, blk: i as u16, extra: String::new() });
                }
            }
        }
    }
    s.title = clean_title(if named.trim().is_empty() { &title } else { &named });
    if let Some(c) = crate::scan::normalize(&cwd) {
        s.project = base_name(&c);
        s.cwd = c;
    }
}

fn chat_line(v: &Value, st: &mut State, out: &mut Vec<Block>) {
    let m = &v["message"];
    match (v["type"].as_str().unwrap_or(""), m["role"].as_str().unwrap_or("")) {
        ("message", "user") => {
            let t = text_of(v);
            if !t.is_empty() {
                chat::push(out, B::User, t);
            }
        }
        ("message", "assistant") => {
            for b in blocks(v) {
                match b["type"].as_str().unwrap_or("") {
                    "thinking" if !st.lite => {
                        let t = b["thinking"].as_str().unwrap_or("").trim();
                        if !t.is_empty() {
                            chat::push(out, B::Think, t.to_string());
                        }
                    }
                    "text" => {
                        let t = b["text"].as_str().unwrap_or("").trim();
                        if !t.is_empty() {
                            chat::push(out, B::Agent, t.to_string());
                        }
                    }
                    "toolCall" => chat::tool_call(st, out, b["name"].as_str().unwrap_or("tool"), &b["arguments"], b["id"].as_str()),
                    _ => {}
                }
            }
        }
        ("message", "toolResult") if !st.lite => {
            let t = text_of(v);
            if !t.is_empty() {
                chat::call_output(st, out, m["toolCallId"].as_str(), if m["isError"] == true { format!("Error: {t}") } else { t });
            }
        }
        // A command the user ran themselves.
        ("message", "bashExecution") => {
            if let Some(c) = m["command"].as_str() {
                chat::push(out, B::Note, chat::one_line(&format!("Shell: {c}")));
            }
        }
        ("compaction", _) => {
            chat::push(out, B::Compact, "Compacted. The agent continued from a summary of the messages above.".to_string());
            if let Some(s) = v["summary"].as_str().filter(|s| !s.trim().is_empty()) {
                chat::push(out, B::Summary, s.trim().to_string());
            }
        }
        ("branch_summary", _) => {
            if let Some(s) = v["summary"].as_str().filter(|s| !s.trim().is_empty()) {
                chat::push(out, B::Recap, s.trim().to_string());
            }
        }
        ("model_change", _) => {
            if let Some(id) = v["modelId"].as_str() {
                chat::push(out, B::Note, format!("/model {id}"));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(id: &str, parent: Option<&str>, message: Value) -> Value {
        json!({"type": "message", "id": id, "parentId": parent, "timestamp": "2026-11-13T10:00:00.000Z", "message": message})
    }

    fn log(lines: &[Value]) -> Vec<u8> {
        lines.iter().map(|l| l.to_string() + "\n").collect::<String>().into_bytes()
    }

    #[test]
    fn the_chat_is_the_last_branch_and_edits_come_from_calls_that_worked() {
        let b = log(&[
            json!({"type": "session", "version": 3, "id": "s", "timestamp": "2026-11-13T10:00:00.000Z", "cwd": "/w/app"}),
            entry("a", None, json!({"role": "user", "content": "add a station option", "timestamp": 1})),
            entry(
                "b",
                Some("a"),
                json!({"role": "assistant", "content": [
                {"type": "thinking", "thinking": "edit cli.py"},
                {"type": "text", "text": "Adding it."},
                {"type": "toolCall", "id": "t1", "name": "edit", "arguments": {"path": "cli.py", "edits": [{"oldText": "a", "newText": "b"}, {"oldText": "c", "newText": "d"}]}},
                {"type": "toolCall", "id": "t2", "name": "write", "arguments": {"path": "t.py", "content": "x"}}], "timestamp": 2}),
            ),
            entry(
                "c",
                Some("b"),
                json!({"role": "toolResult", "toolCallId": "t1", "toolName": "edit", "content": [{"type": "text", "text": "ok"}], "isError": false, "timestamp": 3}),
            ),
            entry(
                "d",
                Some("c"),
                json!({"role": "toolResult", "toolCallId": "t2", "toolName": "write", "content": [{"type": "text", "text": "no"}], "isError": true, "timestamp": 4}),
            ),
            entry("e", Some("d"), json!({"role": "user", "content": "rename it", "timestamp": 5})),
            entry("f", Some("d"), json!({"role": "user", "content": [{"type": "text", "text": "keep the name"}], "timestamp": 6})),
            json!({"type": "session_info", "id": "g", "parentId": "f", "timestamp": "2026-11-13T10:01:00.000Z", "name": "Station option"}),
        ]);
        let r = records(&b);
        assert!(matches!(file_ops(&r[1].1, 0, "/w/app/cli.py").as_slice(), [Op::Edit { .. }, Op::Edit { new, .. }] if new == "d"));
        assert!(file_ops(&r[1].1, 1, "/w/app/t.py").is_empty());
        let blocks = chat::read(&b, crate::agents::PI, true);
        let k: Vec<(B, &str, u8)> = blocks.iter().map(|x| (x.kind, x.text.as_str(), x.flags)).collect();
        assert_eq!(k[0], (B::User, "add a station option", 0));
        assert!(k.contains(&(B::User, "rename it", chat::SUPERSEDED)));
        assert_eq!(k.last().map(|x| (x.1, x.2)), Some(("keep the name", 0)));
        let mut s = Session { file: "/h/.pi/agent/sessions/--w-app--/2026-11-13T10-00-00-000Z_s.jsonl".into(), ..Default::default() };
        index(&b, &mut s);
        assert_eq!((s.title.as_str(), s.cwd.as_str(), s.evs.len()), ("Station option", "/w/app", 1));
        assert_eq!(session_id(Path::new(&s.file)), "s");
    }
}
