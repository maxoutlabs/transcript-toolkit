//! Codex (the CLI, the IDE extension and the desktop app share one store).
//!
//! Store: `<home>/sessions/YYYY/MM/DD/rollout-<time>-<session-id>.jsonl`, plus `archived_sessions/`.
//! One JSON record per line, append-only. `<home>` is `~/.codex` unless `CODEX_HOME` is set.
//! File changes are logged as patches, so a file Codex only edited may come back partial.

use super::Agent;
use crate::chat::{self, Block, State, B};
use crate::replay::{parse_hunks, same_path, str_of, Op};
use crate::scan::{base_name, clean_title, has, lines, parse_ts, resolve, walk, Ev, Session, K_LOG};
use serde_json::Value;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

pub static AGENT: Agent = Agent {
    id: "codex",
    name: "Codex",
    product: "Codex",
    home,
    shown: |h| h.join("sessions"),
    transcripts: |h, out| {
        walk(&h.join("sessions"), out, 0);
        walk(&h.join("archived_sessions"), out, 0);
    },
    side_files: |_, _| {},
    sniff: |head| has(head, "\"session_meta\"") || has(head, "\"response_item\"") || has(head, "\"event_msg\""),
    session_id,
    index,
    chat_line,
    talk_line,
    ops: |line, ev| codex_ops(&line["payload"], &ev.path),
    resume,
    records: None,
};

fn home() -> PathBuf {
    crate::paths::agent_dir("CODEX_HOME", &[".codex"])
}

/// Codex names its logs `rollout-<time>-<session id>`, and the id is a UUID.
fn session_id(file: &Path) -> String {
    let stem = super::stem_id(file);
    match stem.len().checked_sub(36).filter(|&i| i > 0 && stem.is_char_boundary(i) && stem.as_bytes()[i + 8] == b'-') {
        Some(i) => stem[i..].to_string(),
        None => stem,
    }
}

/// `codex resume <id>` reopens a session in the folder it was started in.
fn resume(s: &Session) -> Option<String> {
    let id = session_id(Path::new(&s.file));
    (id.len() == 36).then(|| format!("codex resume {id}"))
}

fn index(buf: &[u8], s: &mut Session) {
    let mut last: HashMap<String, u64> = HashMap::new();
    let mut named = false;
    for (off, l) in lines(buf) {
        let change = (has(l, "\"FileChange\"") && has(l, "item_completed")) || has(l, "patch_apply_end");
        let meta = has(l, "\"session_meta\"");
        let user = !named && s.title.is_empty() && has(l, "\"user_message\"");
        let name = has(l, "thread_name_updated");
        if !(change || meta || user || name) {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(l) else { continue };
        let p = &v["payload"];
        if v["type"] == "session_meta" {
            if let Some(c) = p["cwd"].as_str() {
                s.cwd = c.to_string();
                s.project = base_name(c);
            }
            s.sub = p["source"].get("subagent").is_some();
        }
        match p["type"].as_str().unwrap_or("") {
            "user_message" if s.title.is_empty() => s.title = clean_title(p["message"].as_str().unwrap_or("")),
            "thread_name_updated" => {
                if let Some(n) = p["thread_name"].as_str() {
                    s.title = clean_title(n);
                    named = true;
                }
            }
            _ => {}
        }
        let changes = match p["type"].as_str() {
            Some("patch_apply_end") if p["success"] == true => Some(&p["changes"]),
            Some("item_completed") if p["item"]["type"] == "FileChange" && change_ok(&p["item"]["status"]) => Some(&p["item"]["changes"]),
            _ => None,
        };
        let Some(Value::Object(m)) = changes else { continue };
        let ts = v["timestamp"].as_str().map(parse_ts).unwrap_or(s.mtime);
        for (raw, c) in m {
            let Some(path) = resolve(raw, &s.cwd) else { continue };
            // The same change is logged by two different event types; keep one.
            let mut h = std::collections::hash_map::DefaultHasher::new();
            c["type"].as_str().hash(&mut h);
            c["content"].as_str().hash(&mut h);
            c["unified_diff"].as_str().hash(&mut h);
            let h = h.finish();
            if last.get(&path) == Some(&h) {
                continue;
            }
            last.insert(path.clone(), h);
            s.evs.push(Ev { path, ts, off, len: l.len() as u32, kind: K_LOG, blk: 0, extra: String::new() });
        }
    }
}

fn change_ok(v: &Value) -> bool {
    match v.as_str() {
        Some(t) => {
            let t = t.to_ascii_lowercase();
            !(t.contains("fail") || t.contains("declin") || t.contains("progress"))
        }
        None => true,
    }
}

/// What the user typed, without the context the IDE and Codex wrap around it. None if it is all wrapper.
fn typed(t: &str) -> Option<&str> {
    let s = t.trim();
    const INJECTED: [&str; 6] =
        ["<environment_context>", "<user_instructions>", "# AGENTS.md", "<permissions", "<turn_aborted>", "<codex_internal_context"];
    if s.is_empty() || INJECTED.iter().any(|m| s.starts_with(m)) {
        return None;
    }
    // The IDE extension puts the open files first and the request under this heading.
    const REQUEST: &str = "## My request for Codex:";
    if s.starts_with("# Context from my IDE") || s.starts_with("# Files mentioned by the user") {
        return s.find(REQUEST).map(|i| s[i + REQUEST.len()..].trim()).filter(|r| !r.is_empty());
    }
    Some(s)
}

fn chat_line(v: &Value, st: &mut State, out: &mut Vec<Block>) {
    let p = &v["payload"];
    match v["type"].as_str().unwrap_or("") {
        "compacted" => chat::push(out, B::Compact, chat::COMPACT_NOTE.to_string()),
        "event_msg" => match p["type"].as_str().unwrap_or("") {
            // The user went back: the last few turns are no longer part of the conversation.
            "thread_rolled_back" => st.rollbacks.push((out.len(), p["num_turns"].as_u64().unwrap_or(0) as u32)),
            "turn_aborted" => chat::push(out, B::Note, "Interrupted by user".to_string()),
            _ => {}
        },
        "response_item" => match p["type"].as_str().unwrap_or("") {
            "message" => {
                let role = p["role"].as_str().unwrap_or("");
                if role != "user" && role != "assistant" {
                    return;
                }
                let t = p["content"].as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n");
                if role == "user" {
                    if let Some(t) = typed(&t) {
                        chat::push(out, B::User, t.to_string());
                    }
                } else if !t.trim().is_empty() {
                    chat::push(out, B::Agent, t);
                }
            }
            "reasoning" if !st.lite => {
                let t = p["summary"].as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n");
                if !t.trim().is_empty() {
                    chat::push(out, B::Think, t);
                }
            }
            "function_call" | "custom_tool_call" => {
                let name = p["name"].as_str().unwrap_or("tool");
                let raw = p["arguments"].as_str().or(p["input"].as_str()).unwrap_or("");
                let parsed = serde_json::from_str::<Value>(raw).unwrap_or(Value::String(raw.to_string()));
                chat::tool_call(st, out, name, &parsed, p["call_id"].as_str());
            }
            "function_call_output" | "custom_tool_call_output" if !st.lite => {
                let o = &p["output"];
                let t = o.as_str().map(str::to_string).unwrap_or_else(|| chat::result_text(&o["content"]));
                if !t.trim().is_empty() {
                    chat::call_output(st, out, p["call_id"].as_str(), t);
                }
            }
            _ => {}
        },
        _ => {}
    }
}

/// Lines that can hold conversation: messages and tool calls, but not tool output or encrypted reasoning.
fn talk_line(l: &[u8]) -> bool {
    // Compact JSON, as Codex writes it, or with a space after each colon, as a script might write it again.
    let is = |compact: &str, spaced: &str| has(l, compact) || has(l, spaced);
    if is("\"type\":\"response_item\"", "\"type\": \"response_item\"") {
        return !(has(l, "call_output\"") || is("\"type\":\"reasoning\"", "\"type\": \"reasoning\""));
    }
    is("\"type\":\"compacted\"", "\"type\": \"compacted\"") || has(l, "\"thread_rolled_back\"") || has(l, "\"turn_aborted\"")
}

fn codex_ops(p: &Value, path: &str) -> Vec<Op> {
    let changes = if p["type"] == "patch_apply_end" { &p["changes"] } else { &p["item"]["changes"] };
    let Some(m) = changes.as_object() else { return vec![] };
    let cwd_free = m.iter().find(|(k, _)| same_path(k, path)).or_else(|| {
        // Relative keys were resolved against the session folder when indexed: the key must be the end of the
        // path, starting at a folder, so `a.rs` is not taken for `data.rs`.
        let full = path.replace('\\', "/");
        m.iter().find(|(k, _)| {
            let key = k.trim_start_matches("./").replace('\\', "/");
            let at = full.len().saturating_sub(key.len());
            !key.is_empty()
                && at > 0
                && full.is_char_boundary(at)
                && full.as_bytes()[at - 1] == b'/'
                && crate::scan::same_file(&full[at..], &key)
        })
    });
    let Some((_, c)) = cwd_free else { return vec![] };
    match c["type"].as_str().unwrap_or("") {
        "add" => vec![Op::Full { text: str_of(&c["content"]), label: "Create" }],
        "delete" => {
            let mut v = Vec::new();
            if let Some(t) = c["content"].as_str() {
                v.push(Op::Full { text: t.to_string(), label: "Before delete" });
            }
            v.push(Op::Delete);
            v
        }
        _ => {
            let d = c["unified_diff"].as_str().or(c["diff"].as_str()).unwrap_or("");
            vec![Op::Patch { hunks: parse_hunks(d) }]
        }
    }
}
