//! Qwen Code.
//!
//! Store: `~/.qwen/projects/<the project's folder, made a name>/chats/<session id>.jsonl`; `QWEN_HOME` replaces
//! `~/.qwen`. Each line is a record with an id and the id of the record before it, so a rewind starts a new
//! branch and leaves the old one in the file: the chat is the branch the last record ends, and the rest is
//! kept and marked as rewound. Messages are in Gemini's format, a list of parts (text, reasoning, a function
//! call). A tool's outcome is a separate `tool_result` record; `records` joins it to the call, so a file
//! version is only taken from a call that succeeded.
//!
//! Written from Qwen Code's source (packages/core/src/services/chatRecordingService.ts, config/storage.ts and
//! tools/). Not yet checked against real Qwen Code logs.

use super::Agent;
use crate::chat::{self, Block, State, B, QUEUED};
use crate::replay::Op;
use crate::scan::{base_name, clean_title, has, lines, normalize, Ev, Session, K_LOG};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub static AGENT: Agent = Agent {
    id: "qwen",
    name: "Qwen",
    product: "Qwen Code",
    home,
    shown: |h| h.join("projects"),
    transcripts,
    side_files: |_, _| {},
    sniff: |head| has(head, "\"parentUuid\"") && has(head, "\"sessionId\"") && (has(head, "\"parts\"") || has(head, "\"systemPayload\"")),
    session_id: super::stem_id,
    index,
    chat_line,
    talk_line: |_| true,
    ops: |rec, ev| file_ops(rec, ev.blk as usize, &ev.path),
    resume: |s| Some(format!("qwen --resume {}", super::stem(s))),
    records: Some(records),
};

fn home() -> PathBuf {
    crate::paths::agent_dir("QWEN_HOME", &[".qwen"])
}

fn transcripts(home: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(home.join("projects")) else { return };
    for e in rd.flatten() {
        let Ok(chats) = std::fs::read_dir(e.path().join("chats")) else { continue };
        for c in chats.flatten() {
            let p = c.path();
            if p.extension().is_some_and(|x| x == "jsonl") && p.is_file() {
                out.push(p);
            }
        }
    }
}

/// The records, with what each tool call came to (`_status`, by call id) and the ones off the chat's last
/// branch marked `_superseded`. A subagent's records are left out.
fn records(buf: &[u8]) -> Vec<(u64, Value)> {
    let mut out: Vec<(u64, Value)> = Vec::new();
    let mut status: HashMap<String, Value> = HashMap::new();
    for (off, l) in lines(buf) {
        let Ok(v) = serde_json::from_slice::<Value>(l) else { continue };
        if v["isSidechain"] == true {
            continue;
        }
        if v["type"] == "tool_result" {
            let r = &v["toolCallResult"];
            if let Some(id) = r["callId"].as_str() {
                status.insert(id.to_string(), r["status"].clone());
            }
        }
        out.push((off, v));
    }
    // The chat is the branch that ends with the last record; a rewind left the others behind.
    let parent: HashMap<&str, &str> = out.iter().filter_map(|(_, v)| Some((v["uuid"].as_str()?, v["parentUuid"].as_str()?))).collect();
    let mut live: HashSet<String> = HashSet::new();
    let mut at = out.last().and_then(|(_, v)| v["uuid"].as_str());
    while let Some(id) = at {
        if !live.insert(id.to_string()) {
            break;
        }
        at = parent.get(id).copied();
    }
    let has_tree = !parent.is_empty();
    for (_, v) in &mut out {
        if has_tree && v["uuid"].as_str().is_some_and(|id| !live.contains(id)) {
            v["_superseded"] = Value::Bool(true);
        }
        if v["type"] == "assistant" {
            let ids: Vec<String> = calls(v).filter_map(|c| c["id"].as_str().map(str::to_string)).collect();
            let mut st = serde_json::Map::new();
            for id in ids {
                if let Some(s) = status.get(&id) {
                    st.insert(id, s.clone());
                }
            }
            v["_status"] = Value::Object(st);
        }
    }
    out
}

fn parts(v: &Value) -> impl Iterator<Item = &Value> {
    v["message"]["parts"].as_array().into_iter().flatten()
}

fn calls(v: &Value) -> impl Iterator<Item = &Value> {
    parts(v).filter_map(|p| p.get("functionCall"))
}

/// The text of a message's parts: the visible ones, or the reasoning when `thought` is true.
fn text_of(v: &Value, thought: bool) -> String {
    parts(v)
        .filter(|p| (p["thought"] == true) == thought)
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("")
        .trim()
        .to_string()
}

fn file_ops(rec: &Value, i: usize, path: &str) -> Vec<Op> {
    let Some(call) = calls(rec).nth(i) else { return vec![] };
    // A call that failed, or has no recorded outcome, may not have changed anything.
    let id = call["id"].as_str().unwrap_or("");
    if rec["_status"][id] != "success" {
        return vec![];
    }
    let a = &call["args"];
    if a["file_path"].as_str().and_then(normalize).is_none_or(|p| !crate::scan::same_file(&p, path)) {
        return vec![];
    }
    let text = |k: &str| a[k].as_str().map(str::to_string);
    match call["name"].as_str().unwrap_or("") {
        "write_file" => text("content").map(|t| vec![Op::Full { text: t, label: "Write" }]).unwrap_or_default(),
        "edit" | "replace" => match (text("old_string"), text("new_string")) {
            (Some(old), Some(new)) if !old.is_empty() => {
                vec![Op::Edit { old, new, all: a["replace_all"] == true, orig: None, hunks: vec![] }]
            }
            // An edit with nothing to replace creates the file.
            (Some(_), Some(new)) => vec![Op::Full { text: new, label: "Create" }],
            _ => vec![],
        },
        _ => vec![],
    }
}

fn index(buf: &[u8], s: &mut Session) {
    let mut title = String::new();
    let mut named = String::new();
    let mut cwd = String::new();
    for (off, v) in records(buf) {
        if cwd.is_empty() {
            cwd = v["cwd"].as_str().unwrap_or("").to_string();
        }
        if v["subtype"] == "custom_title" {
            named = v["systemPayload"]["customTitle"].as_str().unwrap_or("").to_string();
        }
        if v["_superseded"] == true {
            continue;
        }
        if title.is_empty() && v["type"] == "user" && v.get("subtype").is_none() {
            title = prompt_text(&v);
        }
        if v["type"] == "assistant" {
            for (i, call) in calls(&v).enumerate() {
                let Some(path) = call["args"]["file_path"].as_str().and_then(normalize) else { continue };
                if !file_ops(&v, i, &path).is_empty() {
                    let ts = v["timestamp"].as_str().map(crate::scan::parse_ts).unwrap_or(s.mtime);
                    s.evs.push(Ev { path, ts, off, len: 0, kind: K_LOG, blk: i as u16, extra: String::new() });
                }
            }
        }
    }
    s.title = clean_title(if named.trim().is_empty() { &title } else { &named });
    if let Some(c) = normalize(&cwd) {
        s.project = base_name(&c);
        s.cwd = c;
    }
}

/// What the user typed: the text shown for the prompt when the record keeps it, otherwise the message.
fn prompt_text(v: &Value) -> String {
    match v["systemPayload"]["displayText"].as_str() {
        Some(t) if !t.trim().is_empty() => t.trim().to_string(),
        _ => text_of(v, false),
    }
}

fn chat_line(v: &Value, st: &mut State, out: &mut Vec<Block>) {
    let p = &v["systemPayload"];
    match (v["type"].as_str().unwrap_or(""), v["subtype"].as_str()) {
        ("user", None) => {
            let t = prompt_text(v);
            if !t.is_empty() {
                chat::push(out, B::User, t);
            }
        }
        ("user", Some("mid_turn_user_message")) => {
            let t = prompt_text(v);
            if !t.is_empty() {
                chat::push(out, B::User, t);
                if let Some(b) = out.last_mut() {
                    b.flags |= QUEUED;
                }
            }
        }
        ("assistant", _) => {
            if !st.lite {
                let t = text_of(v, true);
                if !t.is_empty() {
                    chat::push(out, B::Think, t);
                }
            }
            let t = text_of(v, false);
            if !t.is_empty() {
                chat::push(out, B::Agent, t);
            }
            for c in calls(v) {
                chat::tool_call(st, out, c["name"].as_str().unwrap_or("tool"), &c["args"], c["id"].as_str());
            }
        }
        ("tool_result", _) if !st.lite => {
            let r = &v["toolCallResult"];
            let shown = r["resultDisplay"]
                .as_str()
                .map(str::to_string)
                .or_else(|| parts(v).find_map(|p| p["functionResponse"]["response"]["output"].as_str().map(str::to_string)));
            let t = match r["error"]["message"].as_str() {
                Some(e) => format!("Error: {e}"),
                None => shown.unwrap_or_default(),
            };
            if !t.trim().is_empty() {
                chat::call_output(st, out, r["callId"].as_str(), t);
            }
        }
        ("system", Some("chat_compression")) => {
            chat::push(out, B::Compact, "Compacted. The agent continued from a summary of the messages above.".to_string());
            // The history the agent went on with: the startup context, then the summary, then what was kept.
            let skip = p["contextPrefixLength"].as_u64().unwrap_or(0) as usize;
            let folders: Vec<u64> = p["directoryContextIndices"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
            let summary = p["compressedHistory"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .skip(skip)
                .find(|(i, c)| c["role"] == "user" && !folders.contains(&(*i as u64)))
                .map(|(_, c)| c["parts"].as_array().into_iter().flatten().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n"))
                .unwrap_or_default();
            if !summary.trim().is_empty() {
                chat::push(out, B::Summary, summary.trim().to_string());
            }
        }
        ("system", Some("slash_command")) if p["phase"] == "invocation" => {
            if let Some(c) = p["rawCommand"].as_str() {
                chat::push(out, B::Note, chat::one_line(c));
            }
        }
        ("system", Some("rewind")) => chat::push(out, B::Note, "Rewound".to_string()),
        ("system", Some("notification")) | ("user", Some("notification")) => {
            if let Some(t) = p["displayText"].as_str().filter(|t| !t.trim().is_empty()) {
                chat::push(out, B::Note, chat::one_line(t));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rec(id: &str, parent: Option<&str>, kind: &str, extra: Value) -> Value {
        let mut v = json!({"uuid": id, "parentUuid": parent, "sessionId": "s", "timestamp": "2026-11-13T10:00:00.000Z", "type": kind, "cwd": "/w/app", "version": "1.0"});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    fn log(lines: &[Value]) -> Vec<u8> {
        lines.iter().map(|l| l.to_string() + "\n").collect::<String>().into_bytes()
    }

    #[test]
    fn the_chat_is_the_last_branch_and_only_successful_calls_give_versions() {
        let b = log(&[
            rec("u1", None, "user", json!({"message": {"role": "user", "parts": [{"text": "add a station option"}]}})),
            rec(
                "a1",
                Some("u1"),
                "assistant",
                json!({"message": {"role": "model", "parts": [
                {"text": "check cli.py", "thought": true},
                {"text": "Adding it."},
                {"functionCall": {"id": "c1", "name": "edit", "args": {"file_path": "/w/app/cli.py", "old_string": "x = 1", "new_string": "x = 2"}}},
                {"functionCall": {"id": "c2", "name": "write_file", "args": {"file_path": "/w/app/t.py", "content": "ok\n"}}}]}}),
            ),
            rec(
                "r1",
                Some("a1"),
                "tool_result",
                json!({"toolCallResult": {"callId": "c1", "status": "success", "resultDisplay": "edited"}}),
            ),
            rec(
                "r2",
                Some("r1"),
                "tool_result",
                json!({"toolCallResult": {"callId": "c2", "status": "error", "error": {"message": "denied"}}}),
            ),
            rec("u2", Some("r2"), "user", json!({"message": {"role": "user", "parts": [{"text": "use --where instead"}]}})),
            // Rewound to before u2: a new prompt hangs from r2.
            rec("s1", Some("r2"), "system", json!({"subtype": "rewind", "systemPayload": {"truncatedCount": 1}})),
            rec(
                "u3",
                Some("s1"),
                "user",
                json!({"message": {"role": "user", "parts": [{"text": "keep --station"}]}, "systemPayload": {"displayText": "keep --station"}}),
            ),
            rec("x1", Some("u3"), "assistant", json!({"isSidechain": true, "message": {"role": "model", "parts": [{"text": "subagent"}]}})),
            rec(
                "c1",
                Some("u3"),
                "system",
                json!({"subtype": "chat_compression", "systemPayload": {"info": {}, "contextPrefixLength": 2, "compressedHistory": [
                {"role": "user", "parts": [{"text": "This is the Qwen Code. Today is..."}]},
                {"role": "model", "parts": [{"text": "Got it."}]},
                {"role": "user", "parts": [{"text": "<state_snapshot>station option added</state_snapshot>"}]},
                {"role": "model", "parts": [{"text": "Got it. Thanks for the additional context!"}]}]}}),
            ),
        ]);
        let r = records(&b);
        assert_eq!(r.len(), 8, "the subagent's record is left out");
        assert!(matches!(file_ops(&r[1].1, 0, "/w/app/cli.py").as_slice(), [Op::Edit { old, .. }] if old == "x = 1"));
        assert!(file_ops(&r[1].1, 1, "/w/app/t.py").is_empty(), "the write failed");
        let blocks = chat::read(&b, crate::agents::QWEN, false);
        let k: Vec<(B, &str, u8)> = blocks.iter().map(|x| (x.kind, x.text.as_str(), x.flags)).collect();
        assert_eq!(k[0], (B::User, "add a station option", 0));
        assert_eq!(k[1], (B::Think, "check cli.py", 0));
        assert_eq!(k[2], (B::Agent, "Adding it.", 0));
        assert!(k.contains(&(B::User, "use --where instead", chat::SUPERSEDED)));
        assert!(k.contains(&(B::User, "keep --station", 0)));
        assert_eq!(k.last().map(|x| (x.0, x.1)), Some((B::Summary, "<state_snapshot>station option added</state_snapshot>")));
        let mut s = Session { file: "/h/.qwen/projects/w-app/chats/s.jsonl".into(), ..Default::default() };
        index(&b, &mut s);
        assert_eq!((s.title.as_str(), s.cwd.as_str(), s.evs.len()), ("add a station option", "/w/app", 1));
    }
}
