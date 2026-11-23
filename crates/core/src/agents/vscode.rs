//! Chat in VS Code (GitHub Copilot and the other agents in its chat view).
//!
//! Store: `<VS Code user folder>/workspaceStorage/<workspace>/chatSessions/<session id>.jsonl`, with chats
//! opened outside a workspace in `globalStorage/emptyWindowChatSessions`. The user folder is `%APPDATA%\Code\User`
//! on Windows, `~/Library/Application Support/Code/User` on macOS and `~/.config/Code/User` on Linux; Insiders
//! and VSCodium are read too. `workspace.json` beside `chatSessions` names the workspace's folder.
//!
//! The `.jsonl` file is a log of changes to one object, the session: the first line is the whole session
//! (`kind` 0), and each later line sets a value at a key path (1), appends to an array, cutting it first if
//! `i` is given (2), or deletes a key (3). Now and then VS Code writes the file again as one first line.
//! Versions before that wrote the session as one JSON document, `<session id>.json`, which is read too.
//!
//! What can be read: prompts, replies, the agent's reasoning, and one line per tool call. File edits are
//! logged as ranges of text rather than whole files, so this agent gives no file versions.
//!
//! Written from VS Code's source (src/vs/workbench/contrib/chat/common/model/objectMutationLog.ts,
//! chatSessionOperationLog.ts and chatSessionStore.ts), and checked against real chats in both formats.

use super::Agent;
use crate::chat::{self, Block, State, B};
use crate::scan::{base_name, clean_title, has, lines, normalize, Session};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub static AGENT: Agent = Agent {
    id: "vscode",
    name: "VS Code",
    product: "VS Code Copilot Chat",
    home: crate::paths::config_dir,
    shown: |h| h.join("Code").join("User").join("workspaceStorage"),
    transcripts,
    side_files,
    sniff: |head| has(head, "\"responderUsername\"") && has(head, "\"requests\""),
    session_id: super::stem_id,
    index,
    chat_line,
    talk_line: |_| true,
    ops: |_, _| vec![],
    resume: |_| None,
    records: Some(records),
};

/// The editors whose chats are read, by the name of their folder in the user's config folder.
const EDITORS: [&str; 3] = ["Code", "Code - Insiders", "VSCodium"];

fn chat_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "jsonl" || x == "json") && p.is_file() {
            out.push(p);
        }
    }
}

fn transcripts(home: &Path, out: &mut Vec<PathBuf>) {
    let mut found = Vec::new();
    for ed in EDITORS {
        let user = home.join(ed).join("User");
        if let Ok(rd) = std::fs::read_dir(user.join("workspaceStorage")) {
            for e in rd.flatten() {
                chat_files(&e.path().join("chatSessions"), &mut found);
            }
        }
        chat_files(&user.join("globalStorage").join("emptyWindowChatSessions"), &mut found);
    }
    // When a workspace moves, VS Code copies its chats to the new place and keeps the originals: the same
    // session is then in two folders. The one written last is used.
    let stamp = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    crate::sort::by(&mut found, |a, b| super::stem_id(a).cmp(&super::stem_id(b)).then(stamp(b).cmp(&stamp(a))));
    found.dedup_by(|a, b| super::stem_id(a) == super::stem_id(b));
    out.extend(found);
}

/// `workspace.json`, which names the folder a workspace's chats belong to.
fn side_files(home: &Path, out: &mut Vec<PathBuf>) {
    for ed in EDITORS {
        let Ok(rd) = std::fs::read_dir(home.join(ed).join("User").join("workspaceStorage")) else { continue };
        for e in rd.flatten() {
            let w = e.path().join("workspace.json");
            if e.path().join("chatSessions").is_dir() && w.is_file() {
                out.push(w);
            }
        }
    }
}

// ---------------------------------------------------------------- replaying the log

/// The value at a key path, if every step of it exists.
fn walk<'a>(mut cur: &'a mut Value, path: &[Value]) -> Option<&'a mut Value> {
    for p in path {
        cur = match p {
            Value::String(k) => cur.as_object_mut()?.get_mut(k.as_str())?,
            Value::Number(n) => cur.as_array_mut()?.get_mut(usize::try_from(n.as_u64()?).ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

/// Sets the value at `path`, or removes it when `v` is None, as VS Code's log does.
fn set(state: &mut Value, path: &[Value], v: Option<Value>) {
    let Some((last, parents)) = path.split_last() else {
        if let Some(v) = v {
            *state = v;
        }
        return;
    };
    let Some(parent) = walk(state, parents) else { return };
    match (parent, last) {
        (Value::Object(m), Value::String(k)) => match v {
            Some(v) => {
                m.insert(k.clone(), v);
            }
            None => {
                m.remove(k);
            }
        },
        (Value::Array(a), Value::Number(n)) => {
            let i = n.as_u64().and_then(|i| usize::try_from(i).ok()).unwrap_or(usize::MAX);
            match v {
                Some(v) if i < a.len() => a[i] = v,
                Some(v) if i == a.len() => a.push(v),
                None if i < a.len() => a[i] = Value::Null,
                _ => {}
            }
        }
        _ => {}
    }
}

fn is_requests(path: &[Value]) -> bool {
    path.len() == 1 && path[0] == "requests"
}

/// The session as it finally stands, and the offset of the line that first wrote each of its requests.
fn settle(buf: &[u8]) -> (Value, Vec<u64>) {
    // Older versions wrote the whole session as one document.
    if let Ok(doc) = serde_json::from_slice::<Value>(buf) {
        if doc.get("requests").is_some() {
            let n = doc["requests"].as_array().map_or(0, Vec::len);
            return (doc, (0..n as u64).collect());
        }
    }
    let mut state = Value::Null;
    let mut offs: Vec<u64> = Vec::new();
    let count = |s: &Value| s["requests"].as_array().map_or(0, Vec::len);
    for (off, l) in lines(buf) {
        let Ok(e) = serde_json::from_slice::<Value>(l) else { continue };
        let empty = Vec::new();
        let k = e["k"].as_array().unwrap_or(&empty);
        match e["kind"].as_u64() {
            Some(0) => {
                state = e["v"].clone();
                offs = vec![off; count(&state)];
            }
            Some(1) | Some(3) if state.is_object() => {
                // A set without a value is how an undefined value is written: the same as a delete.
                let v = if e["kind"] == 3 { None } else { e.get("v").cloned() };
                set(&mut state, k, v);
                if is_requests(k) {
                    offs = vec![off; count(&state)];
                }
            }
            Some(2) if state.is_object() => {
                let cut = e["i"].as_u64().and_then(|i| usize::try_from(i).ok());
                if let Some(a) = walk(&mut state, k).and_then(Value::as_array_mut) {
                    if let Some(i) = cut {
                        a.truncate(i);
                    }
                    a.extend(e["v"].as_array().into_iter().flatten().cloned());
                }
                if is_requests(k) {
                    if let Some(i) = cut {
                        offs.truncate(i);
                    }
                    offs.resize(count(&state), off);
                }
            }
            _ => {}
        }
    }
    (state, offs)
}

/// One record per request, as it finally stands, at the offset where it was first written. The time of a
/// request is a number of milliseconds, which the chat reader takes from `_ms`.
fn records(buf: &[u8]) -> Vec<(u64, Value)> {
    let (state, offs) = settle(buf);
    let Some(reqs) = state["requests"].as_array() else { return vec![] };
    reqs.iter()
        .enumerate()
        .map(|(i, r)| {
            let mut r = r.clone();
            if let Some(ms) = r["timestamp"].as_i64() {
                r["_ms"] = Value::from(ms);
            }
            (offs.get(i).copied().unwrap_or(0), r)
        })
        .collect()
}

// ---------------------------------------------------------------- reading a request

/// A path from a URI as VS Code stores it: a string, or an object with `external` or `path`.
fn uri_path(v: &Value) -> Option<String> {
    let raw = v.as_str().or(v["external"].as_str()).or(v["fsPath"].as_str()).or(v["path"].as_str())?;
    // `notebook.ipynb#3-1` names a cell; the file is what matters here.
    let raw = raw.split(['#', '?']).next().unwrap_or(raw);
    let s = raw.strip_prefix("file://").unwrap_or(raw);
    if s.contains("://") {
        return None;
    }
    normalize(&percent_decode(s))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Text from a string or a markdown object, with links written as their text, or a file's name when the
/// text is empty: `Read [](file:///d%3A/w/a.py)` becomes `Read a.py`.
fn plain(v: &Value) -> String {
    let md = v.as_str().or(v["value"].as_str()).unwrap_or("");
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(open) = rest.find('[') {
        let close = rest[open..].find("](").map(|c| open + c);
        let end = close.and_then(|c| rest[c..].find(')').map(|e| c + e));
        let (Some(c), Some(e)) = (close, end) else { break };
        out.push_str(&rest[..open]);
        let label = &rest[open + 1..c];
        let target = &rest[c + 2..e];
        if label.trim().is_empty() {
            let path = uri_path(&Value::String(target.to_string())).unwrap_or_else(|| target.to_string());
            out.push_str(&base_name(&path));
        } else {
            out.push_str(label);
        }
        rest = &rest[e + 1..];
    }
    out.push_str(rest);
    out.trim().to_string()
}

/// The text of a `thinking` part: one string, or several.
fn thought(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// The command a terminal tool call ran, as finally run: edited by the tool or by the user, or as written.
fn command_of(part: &Value) -> Option<String> {
    let t = &part["toolSpecificData"];
    if t["kind"] != "terminal" {
        return None;
    }
    let c = &t["commandLine"];
    c["userEdited"].as_str().or(c["toolEdited"].as_str()).or(c["original"].as_str()).or(t["command"].as_str()).map(str::to_string)
}

/// What a tool call took and gave back, where VS Code kept it.
fn tool_detail(part: &Value) -> String {
    let d = &part["resultDetails"];
    let mut t = String::new();
    if let Some(i) = d["input"].as_str() {
        t.push_str(i);
    }
    for o in d["output"].as_array().into_iter().flatten() {
        if let Some(v) = o["value"].as_str() {
            if !t.is_empty() {
                t.push('\n');
            }
            t.push_str(v);
        }
    }
    if let Some(e) = part["resultError"].as_str().or(part["resultError"]["message"].as_str()) {
        if !t.is_empty() {
            t.push('\n');
        }
        t.push_str(&format!("Error: {e}"));
    }
    t
}

fn chat_line(v: &Value, st: &mut State, out: &mut Vec<Block>) {
    if v["hiddenFromTranscript"] == true {
        return;
    }
    let text = v["message"]["text"].as_str().unwrap_or("").trim();
    if !text.is_empty() && v["requestHiddenFromTranscript"] != true {
        if v["isSystemInitiated"] == true {
            let label = v["systemInitiatedLabel"].as_str().unwrap_or("Started by VS Code");
            chat::push(out, B::Note, chat::one_line(&format!("{label}: {text}")));
        } else {
            chat::push(out, B::User, text.to_string());
        }
    }
    // A reply arrives in pieces of markdown, with file references between them; they are one message.
    let mut said = String::new();
    let flush = |said: &mut String, out: &mut Vec<Block>| {
        if !said.trim().is_empty() {
            chat::push(out, B::Agent, said.trim().to_string());
        }
        said.clear();
    };
    for part in v["response"].as_array().into_iter().flatten() {
        match part["kind"].as_str() {
            None => said.push_str(part["value"].as_str().unwrap_or("")),
            Some("markdownContent") => said.push_str(part["content"]["value"].as_str().unwrap_or("")),
            Some("inlineReference") => {
                let r = &part["inlineReference"];
                let name = part["name"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| uri_path(r).or_else(|| uri_path(&r["uri"])).map(|p| base_name(&p)));
                said.push_str(&format!("`{}`", name.unwrap_or_default()));
            }
            Some("thinking") => {
                flush(&mut said, out);
                if !st.lite {
                    let t = thought(&part["value"]);
                    if !t.trim().is_empty() {
                        chat::push(out, B::Think, t.trim().to_string());
                    }
                }
            }
            Some("toolInvocationSerialized") => {
                flush(&mut said, out);
                let name = part["toolId"].as_str().unwrap_or("tool");
                // A terminal call's message is often empty: the command is the useful part.
                let msg = command_of(part).unwrap_or_else(|| {
                    plain(if part["pastTenseMessage"].is_null() { &part["invocationMessage"] } else { &part["pastTenseMessage"] })
                });
                chat::push(out, B::Tool, chat::one_line(&format!("{name}: {msg}")));
                if !st.lite {
                    let d = tool_detail(part);
                    if !d.trim().is_empty() {
                        chat::push(out, B::Detail, d);
                    }
                }
            }
            Some("textEditGroup") | Some("notebookEditGroup") => {
                flush(&mut said, out);
                // The edit an editing tool made is logged after it: the tool's line already names the file.
                let path = uri_path(&part["uri"]).unwrap_or_default();
                let named = out.last().is_some_and(|b| b.kind == B::Tool && b.text.contains(&base_name(&path)));
                if !named {
                    chat::push(out, B::Tool, format!("edit: {path}"));
                }
            }
            Some("warning") => {
                flush(&mut said, out);
                let t = plain(&part["content"]);
                if !t.is_empty() {
                    chat::push(out, B::Note, chat::one_line(&t));
                }
            }
            // Marks inside a code block or after one belong to the text around them.
            Some("codeblockUri") | Some("codeCitation") => {}
            // Anything else (a step being prepared, an undo point, a confirmation) falls between two pieces
            // of the reply, which are then two messages rather than one run together.
            _ => flush(&mut said, out),
        }
    }
    flush(&mut said, out);
    if v["modelState"]["value"] == 2 || v["isCanceled"] == true {
        // ResponseModelState.Cancelled
        chat::push(out, B::Note, "Interrupted by user".to_string());
    }
}

fn index(buf: &[u8], s: &mut Session) {
    let (state, _) = settle(buf);
    let first = state["requests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["hiddenFromTranscript"] != true && r["isSystemInitiated"] != true)
        .find_map(|r| r["message"]["text"].as_str().map(str::trim).filter(|t| !t.is_empty()));
    let title = state["customTitle"].as_str().filter(|t| !t.trim().is_empty()).or(first).unwrap_or("");
    s.title = clean_title(title);
    // The folder: the session's own, then the workspace's.
    let mut cwd = uri_path(&state["workingDirectory"]);
    if cwd.is_none() {
        let ws = Path::new(&s.file).parent().and_then(Path::parent).map(|d| d.join("workspace.json"));
        let doc = ws.and_then(|w| std::fs::read(w).ok()).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
        cwd = uri_path(&doc["folder"]).or_else(|| {
            // A multi-root workspace file: its own folder stands for it.
            uri_path(&doc["workspace"]).and_then(|w| Path::new(&w).parent().map(|p| p.to_string_lossy().to_string()))
        });
    }
    if let Some(c) = cwd.and_then(|c| normalize(&c)) {
        s.project = base_name(&c);
        s.cwd = c;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn log(lines: &[Value]) -> Vec<u8> {
        lines.iter().map(|l| l.to_string() + "\n").collect::<String>().into_bytes()
    }

    fn request(id: &str, text: &str, ms: i64) -> Value {
        json!({"requestId": id, "timestamp": ms, "message": {"text": text, "parts": []}, "response": []})
    }

    #[test]
    fn the_log_replays_as_vs_code_reads_it() {
        let b = log(&[
            json!({"kind": 0, "v": {"version": 3, "responderUsername": "GitHub Copilot", "sessionId": "s", "requests": [], "customTitle": null}}),
            json!({"kind": 2, "k": ["requests"], "v": [request("r1", "add a station option", 1_763_000_000_000)]}),
            json!({"kind": 2, "k": ["requests", 0, "response"], "v": [{"value": "Reading "}, {"kind": "inlineReference", "inlineReference": "file:///w/app/cli.py"}, {"value": " first."}]}),
            json!({"kind": 2, "k": ["requests", 0, "response"], "v": [
                {"kind": "prepareToolInvocation", "toolName": "copilot_readFile"},
                {"kind": "toolInvocationSerialized", "toolId": "copilot_readFile", "toolCallId": "t1", "isComplete": true,
                 "invocationMessage": {"value": "Reading [](file:///w/app/cli.py)"}, "pastTenseMessage": {"value": "Read [](file:///w/app/cli.py), lines 1 to 20"},
                 "resultDetails": {"input": "{\"filePath\": \"/w/app/cli.py\"}", "output": [{"type": "text", "value": "import argparse"}]}},
                {"value": "Done: `--station` is added."}]}),
            json!({"kind": 2, "k": ["requests"], "v": [request("r2", "rename it to --where", 1_763_000_060_000)]}),
            // The user undid the second request: the array is cut back to one, then a new one is added.
            json!({"kind": 2, "k": ["requests"], "i": 1, "v": [request("r3", "keep --station; add a test", 1_763_000_120_000)]}),
            json!({"kind": 1, "k": ["customTitle"], "v": "Station option"}),
            json!({"kind": 1, "k": ["requests", 1, "response"], "v": [{"kind": "thinking", "value": ["Tests live in tests/."]}, {"value": "Added `test_station.py`."}]}),
            json!({"kind": 3, "k": ["inputState"]}),
        ]);
        let r = records(&b);
        assert_eq!(r.len(), 2);
        assert_eq!(r[1].1["message"]["text"], "keep --station; add a test");
        let blocks = chat::read(&b, crate::agents::VSCODE, false);
        let k: Vec<(B, &str)> = blocks.iter().map(|x| (x.kind, x.text.as_str())).collect();
        assert_eq!(k[0], (B::User, "add a station option"));
        assert_eq!(k[1], (B::Agent, "Reading `cli.py` first."));
        assert_eq!(k[2], (B::Tool, "copilot_readFile: Read cli.py, lines 1 to 20"));
        assert_eq!(k[3].0, B::Detail);
        assert_eq!(k[4], (B::Agent, "Done: `--station` is added."));
        assert_eq!(k[5], (B::User, "keep --station; add a test"));
        assert_eq!(k[6], (B::Think, "Tests live in tests/."));
        assert_eq!(blocks[0].ts, 1_763_000_000_000);
        let mut s = Session { file: "/x/chatSessions/s.jsonl".into(), ..Default::default() };
        index(&b, &mut s);
        assert_eq!(s.title, "Station option");
    }

    #[test]
    fn an_older_session_is_one_document() {
        let doc = json!({"version": 3, "responderUsername": "GitHub Copilot", "requests": [request("r1", "hello", 5)], "workingDirectory": "file:///w/app"});
        let b = serde_json::to_vec_pretty(&doc).unwrap();
        assert_eq!(records(&b).len(), 1);
        let mut s = Session { file: "/x/chatSessions/s.json".into(), ..Default::default() };
        index(&b, &mut s);
        assert_eq!((s.title.as_str(), s.cwd.as_str(), s.project.as_str()), ("hello", "/w/app", "app"));
    }

    #[test]
    fn uris_and_links_become_paths_and_names() {
        assert_eq!(uri_path(&json!("file:///d%3A/opensource/my%20app")), normalize("d:/opensource/my app"));
        assert_eq!(uri_path(&json!({"scheme": "file", "path": "/w/app/a.py"})), Some("/w/app/a.py".to_string()));
        assert_eq!(uri_path(&json!("vscode-remote://ssh/w")), None);
        assert_eq!(
            plain(&json!({"value": "Edited [](file:///w/a.py) and [the readme](file:///w/README.md)"})),
            "Edited a.py and the readme"
        );
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(uri_path(&json!("file:///w/nb.ipynb#3-1")), Some("/w/nb.ipynb".to_string()));
        let term =
            json!({"toolSpecificData": {"kind": "terminal", "commandLine": {"original": "pytest", "toolEdited": "python -m pytest -q"}}});
        assert_eq!(command_of(&term).as_deref(), Some("python -m pytest -q"));
        assert_eq!(command_of(&json!({"toolSpecificData": {"kind": "terminal", "command": "ls"}})).as_deref(), Some("ls"));
    }
}
