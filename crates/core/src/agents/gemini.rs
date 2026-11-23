//! Gemini CLI.
//!
//! Store: `~/.gemini/tmp/<project>/chats/session-<time>-<short id>.jsonl`, with subagent chats in a folder
//! named after their parent session. `<project>` is a short name chosen per project folder (a hash in older
//! versions), and the folder's `.project_root` file holds the project's path. `GEMINI_CLI_HOME` moves the
//! whole `.gemini` folder. Older versions wrote one JSON document per session, `session-*.json`.
//!
//! The log is an edit history. The first record describes the session; each message record has an id, and
//! writing an id again replaces that message. `$patch` amends messages (a tool's result arrives this way),
//! removes or reorders them; `$rewindTo` drops a message and everything after it; `$set` can replace them
//! all. `records` settles the history the way Gemini CLI itself loads it, but keeps what was dropped and
//! marks it, so a rewound turn is shown the way rewinds are shown for other agents.
//!
//! Written from Gemini CLI's source (packages/core/src/services/chatRecordingService.ts and
//! chatRecordingTypes.ts, version 0.68), not yet checked against real Gemini CLI logs.

use super::Agent;
use crate::chat::{self, Block, State, B};
use crate::replay::Op;
use crate::scan::{base_name, clean_title, common_dir, has, lines, normalize, parse_ts, Ev, Session, K_LOG};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub static AGENT: Agent = Agent {
    id: "gemini",
    name: "Gemini",
    product: "Gemini CLI",
    home,
    shown: |h| h.join("tmp"),
    transcripts,
    side_files,
    sniff: |head| has(head, "\"projectHash\"") && has(head, "\"sessionId\""),
    session_id,
    index,
    chat_line,
    talk_line: |_| true,
    ops: |rec, ev| {
        let call = &rec["toolCalls"][ev.blk as usize];
        // The call must be about the file asked for, whatever record it is found in.
        let about = call["args"]["file_path"].as_str().and_then(normalize).is_some_and(|p| crate::scan::same_file(&p, &ev.path));
        if about {
            file_ops(call)
        } else {
            vec![]
        }
    },
    resume,
    records: Some(records),
};

fn home() -> PathBuf {
    crate::paths::agent_dir("GEMINI_CLI_HOME", &[]).join(".gemini")
}

fn is_log(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    name.ends_with(".jsonl") || (name.starts_with("session-") && name.ends_with(".json"))
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() && depth < 4 => collect(&p, out, depth + 1),
            Ok(t) if t.is_file() && is_log(&p) => out.push(p),
            _ => {}
        }
    }
}

fn transcripts(home: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(home.join("tmp")) else { return };
    for e in rd.flatten() {
        collect(&e.path().join("chats"), out, 0);
    }
}

/// The marker naming each project's folder, so a chat kept by the vault still knows where it belongs.
fn side_files(home: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(home.join("tmp")) else { return };
    for e in rd.flatten() {
        let marker = e.path().join(".project_root");
        if marker.is_file() {
            out.push(marker);
        }
    }
}

/// `session-2026-11-14T09-00-8e0f2a4b` ends with the first eight characters of the session's id. A
/// subagent's log is named after its whole id.
fn session_id(file: &Path) -> String {
    let stem = super::stem_id(file);
    match stem.strip_prefix("session-") {
        Some(rest) => rest.rsplit('-').next().unwrap_or(rest).to_string(),
        None => stem,
    }
}

/// `gemini --resume` takes the session's whole id, which the log's first record holds.
fn resume(s: &Session) -> Option<String> {
    let mut head = vec![0; 4096];
    let n = std::fs::File::open(&s.file).ok().and_then(|mut f| std::io::Read::read(&mut f, &mut head).ok())?;
    let text = String::from_utf8_lossy(&head[..n]);
    let at = text.find("\"sessionId\"")? + "\"sessionId\"".len();
    let id: String = text[at..]
        .trim_start_matches([' ', ':', '"'])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    (!id.is_empty()).then(|| format!("gemini --resume {id}"))
}

/// The messages of a session as they finally stand, in order, each at the offset it was first written.
fn records(buf: &[u8]) -> Vec<(u64, Value)> {
    // Older versions wrote the whole session as one JSON document.
    let trimmed = buf.iter().position(|b| !b.is_ascii_whitespace()).map(|i| &buf[i..]).unwrap_or(&[]);
    if trimmed.first() == Some(&b'{') {
        if let Ok(doc) = serde_json::from_slice::<Value>(buf) {
            if let Some(messages) = doc["messages"].as_array() {
                return messages.iter().enumerate().map(|(i, m)| (i as u64, m.clone())).collect();
            }
        }
    }
    // Each message: where it was first written, the record as it stands, and whether it still counts.
    let mut order: Vec<String> = Vec::new();
    let mut msgs: HashMap<String, (u64, Value, bool)> = HashMap::new();
    let live = |order: &Vec<String>, msgs: &HashMap<String, (u64, Value, bool)>| -> Vec<String> {
        order.iter().filter(|id| msgs.get(*id).is_some_and(|m| m.2)).cloned().collect()
    };
    for (off, l) in lines(buf) {
        let Ok(v) = serde_json::from_slice::<Value>(l) else { continue };
        if let Some(target) = v["$rewindTo"].as_str() {
            // The message rewound to, and everything after it, are no longer part of the conversation.
            let now = live(&order, &msgs);
            let from = now.iter().position(|id| id == target).unwrap_or(0);
            for id in &now[from..] {
                if let Some(m) = msgs.get_mut(id) {
                    m.2 = false;
                }
            }
        } else if let Some(p) = v["$patch"].as_object() {
            let mut apply = |patch: &Value| {
                let Some(m) = patch["id"].as_str().and_then(|id| msgs.get_mut(id)) else { return };
                if let Some(c) = patch.get("content") {
                    m.1["content"] = c.clone();
                }
                for tp in patch["toolCalls"].as_array().into_iter().flatten() {
                    let calls = m.1["toolCalls"].as_array_mut();
                    if let Some(tc) = calls.and_then(|cs| cs.iter_mut().find(|c| c["id"] == tp["id"])) {
                        if let Some(r) = tp.get("result") {
                            tc["result"] = r.clone();
                        }
                    }
                }
            };
            apply(&Value::Object(p.clone()));
            for u in p.get("updates").and_then(Value::as_array).into_iter().flatten() {
                apply(u);
            }
            for id in p.get("removeIds").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if let Some(m) = msgs.get_mut(id) {
                    m.2 = false;
                }
            }
            // Listed messages move to the end in the order given; the rest keep their places before them.
            if let Some(ids) = p.get("orderIds").and_then(Value::as_array) {
                let moved: Vec<String> =
                    ids.iter().filter_map(Value::as_str).filter(|id| msgs.contains_key(*id)).map(str::to_string).collect();
                order.retain(|id| !moved.contains(id));
                order.extend(moved);
            }
        } else if let Some(set) = v["$set"].as_object() {
            // A whole new list of messages replaces the old one.
            if let Some(list) = set.get("messages").and_then(Value::as_array) {
                for m in msgs.values_mut() {
                    m.2 = false;
                }
                // Each message gets a place of its own: the record's offset and its position in the list,
                // which stays below the next record's offset.
                for (i, m) in list.iter().enumerate() {
                    if let Some(id) = m["id"].as_str() {
                        order.retain(|x| x != id);
                        order.push(id.to_string());
                        msgs.insert(id.to_string(), (off + i as u64, m.clone(), true));
                    }
                }
            }
        } else if let Some(id) = v["id"].as_str() {
            match msgs.get_mut(id) {
                // Written again: the message is replaced where it stands.
                Some(m) if m.2 => m.1 = v,
                _ => {
                    order.retain(|x| x != id);
                    order.push(id.to_string());
                    msgs.insert(id.to_string(), (off, v, true));
                }
            }
        }
    }
    order
        .iter()
        .filter_map(|id| msgs.remove(id))
        .map(|(off, mut v, alive)| {
            if !alive {
                v["_superseded"] = Value::Bool(true);
            }
            (off, v)
        })
        .collect()
}

/// The text of a message body: a string, one part, or a list of parts, of which the text ones are kept.
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().map(text_of).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n"),
        Value::Object(_) => v["text"].as_str().unwrap_or("").to_string(),
        _ => String::new(),
    }
}

/// What a tool call returned, as text: Gemini CLI wraps it in a function response.
fn result_text(r: &Value) -> String {
    let one = |p: &Value| -> String {
        let resp = &p["functionResponse"]["response"];
        match (resp["output"].as_str(), resp["error"].as_str()) {
            (Some(o), _) => o.to_string(),
            (None, Some(e)) => e.to_string(),
            _ => p["text"].as_str().unwrap_or("").to_string(),
        }
    };
    match r {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().map(one).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n"),
        Value::Object(_) => one(r),
        _ => String::new(),
    }
}

/// Context Gemini CLI appends to what a file read returned.
const CONTEXT_MARK: &str = "\n\n--- Newly Discovered Project Context ---\n";
const CUT_HEAD: &str = "IMPORTANT: The file content has been truncated.";
const CUT_BODY: &str = "--- FILE CONTENT (truncated) ---\n";

fn file_ops(call: &Value) -> Vec<Op> {
    // A call that failed or was cancelled changed nothing.
    if call["status"].as_str().is_some_and(|s| s != "success") {
        return vec![];
    }
    let a = &call["args"];
    let text = |k: &str| a[k].as_str().map(str::to_string);
    match call["name"].as_str().unwrap_or("") {
        "write_file" => text("content").map(|t| vec![Op::Full { text: t, label: "Write" }]).unwrap_or_default(),
        "replace" => match (text("old_string"), text("new_string")) {
            (Some(old), Some(new)) => vec![Op::Edit { old, new, all: a["allow_multiple"] == true, orig: None, hunks: vec![] }],
            _ => vec![],
        },
        "read_file" => {
            let out = result_text(&call["result"]);
            let out = out.split(CONTEXT_MARK).next().unwrap_or("");
            if out.trim_start().starts_with(CUT_HEAD) {
                // `Status: Showing lines 1-200 of 950 total lines.`, then the lines themselves.
                let status = out.lines().find(|l| l.starts_with("Status: Showing lines ")).unwrap_or("");
                let nums: Vec<usize> = status.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
                let body = out.split_once(CUT_BODY).map(|x| x.1).unwrap_or("");
                match nums.as_slice() {
                    [start, _, total, ..] => vec![Op::Slice { text: body.to_string(), start: *start, total: *total }],
                    _ => vec![],
                }
            } else if a.get("start_line").is_none() && a.get("end_line").is_none() && call["result"].is_array() {
                vec![Op::Full { text: out.to_string(), label: "Read" }]
            } else {
                vec![]
            }
        }
        _ => vec![],
    }
}

fn index(buf: &[u8], s: &mut Session) {
    // The first record describes the session.
    let first = lines(buf).next().and_then(|(_, l)| serde_json::from_slice::<Value>(l).ok()).unwrap_or(Value::Null);
    s.sub = first["kind"] == "subagent"
        || s.file.replace('\\', "/").contains("/chats/") && !super::stem_id(Path::new(&s.file)).starts_with("session-");
    let mut paths: Vec<String> = Vec::new();
    let mut summary = String::new();
    for (_, l) in lines(buf) {
        if has(l, "\"$set\"") && has(l, "\"summary\"") {
            if let Ok(v) = serde_json::from_slice::<Value>(l) {
                summary = v["$set"]["summary"].as_str().unwrap_or(&summary).to_string();
            }
        }
    }
    for (off, v) in records(buf) {
        if v["_superseded"] == true {
            continue;
        }
        if s.title.is_empty() && v["type"] == "user" {
            let t = text_of(if v.get("displayContent").is_some() { &v["displayContent"] } else { &v["content"] });
            if !ignored(t.trim()) {
                s.title = clean_title(&t);
            }
        }
        for (i, call) in v["toolCalls"].as_array().into_iter().flatten().enumerate() {
            let Some(path) = call["args"]["file_path"].as_str().and_then(normalize) else { continue };
            paths.push(path.clone());
            if file_ops(call).is_empty() {
                continue;
            }
            let ts = call["timestamp"].as_str().or(v["timestamp"].as_str()).map(parse_ts).unwrap_or(s.mtime);
            s.evs.push(Ev { path, ts, off, len: 0, kind: K_LOG, blk: i as u16, extra: String::new() });
        }
    }
    if !summary.trim().is_empty() {
        s.title = clean_title(&summary);
    }
    // The project's folder: from the marker beside the chats, then the session's own list of folders,
    // then the folder that holds every file it touched.
    let marker = Path::new(&s.file)
        .ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "chats"))
        .and_then(Path::parent)
        .map(|p| p.join(".project_root"));
    let mut cwd = marker.and_then(|m| std::fs::read_to_string(m).ok()).map(|t| t.trim().to_string()).unwrap_or_default();
    if cwd.is_empty() {
        cwd = first["directories"][0].as_str().unwrap_or("").to_string();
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
    // On Windows the marker holds the path in lower case; the folder itself knows its real spelling.
    let real = std::fs::canonicalize(&cwd).ok().map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string());
    if let Some(c) = normalize(real.as_deref().unwrap_or(&cwd)) {
        s.project = base_name(&c);
        s.cwd = c;
    }
}

/// What Gemini CLI itself does not count as a prompt: slash commands, help, and context it adds.
fn ignored(t: &str) -> bool {
    t.is_empty() || t.starts_with('?') || t.starts_with("<session_context>") || t.starts_with("<hook_context>")
}

fn chat_line(v: &Value, st: &mut State, out: &mut Vec<Block>) {
    match v["type"].as_str().unwrap_or("") {
        "user" => {
            // What the person typed, before Gemini CLI added the contents of files they mentioned.
            let t = text_of(if v.get("displayContent").is_some() { &v["displayContent"] } else { &v["content"] });
            let t = t.trim();
            if t.starts_with('/') {
                chat::push(out, B::Note, chat::one_line(t));
            } else if !ignored(t) {
                chat::push(out, B::User, t.to_string());
            }
        }
        "gemini" => {
            if !st.lite {
                for th in v["thoughts"].as_array().into_iter().flatten() {
                    let (subject, body) = (th["subject"].as_str().unwrap_or(""), th["description"].as_str().unwrap_or(""));
                    let t = if subject.is_empty() { body.to_string() } else { format!("{subject}: {body}") };
                    if !t.trim().is_empty() {
                        chat::push(out, B::Think, t);
                    }
                }
            }
            let t = text_of(&v["content"]);
            if !t.trim().is_empty() {
                chat::push(out, B::Agent, t.trim().to_string());
            }
            for call in v["toolCalls"].as_array().into_iter().flatten() {
                chat::tool(st, out, call["name"].as_str().unwrap_or("tool"), &call["args"]);
                if !st.lite {
                    let r = result_text(&call["result"]);
                    if !r.trim().is_empty() {
                        chat::push(out, B::Detail, r);
                    }
                }
            }
        }
        "info" | "warning" | "error" => {
            let t = text_of(&v["content"]);
            if !t.trim().is_empty() {
                chat::push(out, B::Note, chat::one_line(&t));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(lines: &[Value]) -> Vec<u8> {
        lines.iter().map(|l| l.to_string() + "\n").collect::<String>().into_bytes()
    }

    #[test]
    fn the_history_settles_like_gemini_cli_loads_it_but_keeps_what_was_dropped() {
        let b = log(&[
            serde_json::json!({"sessionId": "s1", "projectHash": "h", "startTime": "2026-11-14T09:00:00.000Z"}),
            serde_json::json!({"id": "u1", "type": "user", "timestamp": "2026-11-14T09:00:00.000Z", "content": [{"text": "first"}]}),
            serde_json::json!({"id": "g1", "type": "gemini", "timestamp": "2026-11-14T09:00:05.000Z", "content": "partial", "toolCalls": [{"id": "t1", "name": "read_file", "args": {"file_path": "/w/a.py"}, "status": "success"}]}),
            serde_json::json!({"id": "g1", "type": "gemini", "timestamp": "2026-11-14T09:00:06.000Z", "content": "complete reply", "toolCalls": [{"id": "t1", "name": "read_file", "args": {"file_path": "/w/a.py"}, "status": "success"}]}),
            serde_json::json!({"$patch": {"id": "g1", "toolCalls": [{"id": "t1", "result": [{"functionResponse": {"id": "t1", "name": "read_file", "response": {"output": "print(1)\n"}}}]}]}}),
            serde_json::json!({"id": "u2", "type": "user", "content": "second try"}),
            serde_json::json!({"$rewindTo": "u2"}),
            serde_json::json!({"id": "u3", "type": "user", "content": "third"}),
        ]);
        let r = records(&b);
        let ids: Vec<(&str, bool)> = r.iter().map(|(_, v)| (v["id"].as_str().unwrap(), v["_superseded"] == true)).collect();
        assert_eq!(ids, vec![("u1", false), ("g1", false), ("u2", true), ("u3", false)]);
        // Written twice: replaced where it stood, with the result the patch added.
        assert_eq!(r[1].1["content"], "complete reply");
        assert!(matches!(file_ops(&r[1].1["toolCalls"][0]).as_slice(), [Op::Full { text, .. }] if text == "print(1)\n"));
        let blocks = crate::chat::read(&b, crate::agents::GEMINI, true);
        let texts: Vec<(B, &str, u8)> = blocks.iter().map(|x| (x.kind, x.text.as_str(), x.flags)).collect();
        assert_eq!(texts[0], (B::User, "first", 0));
        assert_eq!(texts[1], (B::Agent, "complete reply", 0));
        assert_eq!(texts[3], (B::User, "second try", crate::chat::SUPERSEDED));
        assert_eq!(texts[4], (B::User, "third", 0));
    }

    #[test]
    fn older_sessions_are_one_document() {
        let doc = br#"{"sessionId":"s","projectHash":"h","messages":[{"id":"a","type":"user","content":"hello"},{"id":"b","type":"gemini","content":"hi"}]}"#;
        assert_eq!(records(doc).len(), 2);
        let pretty = serde_json::to_vec_pretty(&serde_json::from_slice::<Value>(doc).unwrap()).unwrap();
        assert_eq!(records(&pretty).len(), 2);
    }

    #[test]
    fn reads_that_were_cut_become_slices() {
        let out = "\nIMPORTANT: The file content has been truncated.\nStatus: Showing lines 1-2 of 9 total lines.\nAction: ...\n\n--- FILE CONTENT (truncated) ---\na\nb";
        let call = serde_json::json!({"name": "read_file", "status": "success", "args": {"file_path": "/w/a"}, "result": [{"functionResponse": {"response": {"output": out}}}]});
        assert!(matches!(file_ops(&call).as_slice(), [Op::Slice { start: 1, total: 9, .. }]));
        let failed = serde_json::json!({"name": "write_file", "status": "error", "args": {"file_path": "/w/a", "content": "x"}});
        assert!(file_ops(&failed).is_empty());
    }

    #[test]
    fn ids_come_from_the_file_name() {
        assert_eq!(session_id(Path::new("/h/.gemini/tmp/p/chats/session-2026-11-14T09-00-8e0f2a4b.jsonl")), "8e0f2a4b");
        assert_eq!(session_id(Path::new("/h/.gemini/tmp/p/chats/session-2026-11-14T09-00-2-8e0f2a4b.jsonl")), "8e0f2a4b");
        assert_eq!(session_id(Path::new("/h/.gemini/tmp/p/chats/8e0f2a4b-1234/aaaa-bbbb.jsonl")), "aaaa-bbbb");
    }
}
