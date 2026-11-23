//! Cline, and the two extensions built from it, Roo Code and Kilo Code.
//!
//! Store: the extension's global storage in a VS Code-style editor, `<editor>/User/globalStorage/<extension>/
//! tasks/<task id>/`, with `ui_messages.json` (what the chat shows), `api_conversation_history.json` (what was
//! sent to the model) and `task_metadata.json`. Each is one JSON document, written again whole as the task
//! goes on. The folder each task started in is in Cline's `state/taskHistory.json`, or in Roo Code's and Kilo
//! Code's `history_item.json` in the task's folder and `tasks/_index.json`. Kilo Code 7 moved to a database of
//! its own and is not read; this reads the tasks its earlier versions left.
//!
//! `ui_messages.json` is the log read here: a list of messages, each `say` (something that happened) or `ask`
//! (a question to the user, including a request to approve a tool), with a time in milliseconds. A tool
//! message holds JSON naming the tool, the file and, for writes and edits, the new content or SEARCH/REPLACE
//! blocks. An `ask` may have been refused, and the log does not say so, so only edits that ran without
//! asking (`say`) become file versions. Reads carry no content.
//!
//! Written from Cline's source (apps/vscode/src/shared/ExtensionMessage.ts, src/core/storage/disk.ts and
//! src/sdk/message-translator.ts), Roo Code's (packages/types/src/message.ts, src/core/task/Task.ts) and the
//! reader of old tasks in Kilo Code's (packages/kilo-vscode/src/legacy-migration). Not yet checked against
//! real logs.

use super::Agent;
use crate::chat::{self, Block, State, B};
use crate::replay::{add_body, parse_hunks, Op};
use crate::scan::{base_name, clean_title, has, normalize, patch_sections, Ev, Session, K_LOG};
use serde_json::Value;
use std::path::{Path, PathBuf};

macro_rules! fork {
    ($name:ident, $id:literal, $label:literal, $ext:literal) => {
        pub static $name: Agent = Agent {
            id: $id,
            name: $label,
            product: $label,
            home: crate::paths::config_dir,
            shown: |h| h.join("Code").join("User").join("globalStorage").join($ext),
            transcripts: |h, out| transcripts(h, $ext, out),
            side_files: |h, out| side_files(h, $ext, out),
            sniff: |head| head.first() == Some(&b'[') && has(head, "\"say\"") && has(head, "\"ts\""),
            session_id: |f| f.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            index,
            chat_line,
            talk_line: |_| true,
            ops: |rec, ev| file_ops(rec, &ev.path),
            resume: |_| None,
            records: Some(records),
        };
    };
}

fork!(CLINE, "cline", "Cline", "saoudrizwan.claude-dev");
fork!(ROO, "roo", "Roo Code", "rooveterinaryinc.roo-cline");
fork!(KILO, "kilo", "Kilo Code", "kilocode.kilo-code");

/// The editors an extension may be installed in, by their folder in the user's config folder.
const EDITORS: [&str; 5] = ["Code", "Code - Insiders", "VSCodium", "Cursor", "Windsurf"];

fn storage(home: &Path, ext: &str) -> Vec<PathBuf> {
    EDITORS.iter().map(|ed| home.join(ed).join("User").join("globalStorage").join(ext)).filter(|d| d.is_dir()).collect()
}

fn transcripts(home: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for dir in storage(home, ext) {
        let Ok(rd) = std::fs::read_dir(dir.join("tasks")) else { continue };
        for e in rd.flatten() {
            let ui = e.path().join("ui_messages.json");
            if ui.is_file() {
                out.push(ui);
            }
        }
    }
}

/// What the task holds besides its chat, and the lists of tasks with their folders.
fn side_files(home: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for dir in storage(home, ext) {
        for list in [dir.join("state").join("taskHistory.json"), dir.join("tasks").join("_index.json")] {
            if list.is_file() {
                out.push(list);
            }
        }
        let Ok(rd) = std::fs::read_dir(dir.join("tasks")) else { continue };
        for e in rd.flatten() {
            for name in ["api_conversation_history.json", "task_metadata.json", "history_item.json"] {
                let p = e.path().join(name);
                if p.is_file() {
                    out.push(p);
                }
            }
        }
    }
}

/// The messages, each at its position in the list, with its time as `_ms`. A message still being written
/// when the log was saved is left out. A tool message gets `_ran`: true when the tool certainly ran as
/// logged. That is when it did not need asking, or the question was answered yes (Roo Code marks that; Cline
/// turns an approved question into a plain message), and no error or change by the user followed before the
/// next tool or request.
fn records(buf: &[u8]) -> Vec<(u64, Value)> {
    let Ok(Value::Array(msgs)) = serde_json::from_slice::<Value>(buf) else { return vec![] };
    let mut out: Vec<(u64, Value)> = msgs
        .into_iter()
        .enumerate()
        .filter(|(_, m)| m["partial"] != true)
        .map(|(i, mut m)| {
            if let Some(ts) = m["ts"].as_i64() {
                m["_ms"] = Value::from(ts);
            }
            (i as u64, m)
        })
        .collect();
    // Roo Code, Kilo Code and older Cline versions log the task as a plain first message.
    if let Some((_, first)) = out.first_mut() {
        if kind(first) == ("say", "text") {
            first["say"] = Value::from("task");
        }
    }
    for i in 0..out.len() {
        let ran = {
            let m = &out[i].1;
            let (ty, k) = kind(m);
            if k != "tool" {
                continue;
            }
            let yes = ty == "say" || m["isAnswered"] == true;
            let spoiled = out[i + 1..]
                .iter()
                .map(|(_, n)| kind(n).1)
                .take_while(|k| *k != "tool" && *k != "api_req_started")
                .any(|k| matches!(k, "error" | "diff_error" | "user_feedback_diff"));
            yes && !spoiled
        };
        out[i].1["_ran"] = Value::Bool(ran);
    }
    out
}

/// The JSON a message carries in its text, as for tools and questions.
fn inner(m: &Value) -> Value {
    m["text"].as_str().and_then(|t| serde_json::from_str::<Value>(t).ok()).unwrap_or(Value::Null)
}

fn kind(m: &Value) -> (&str, &str) {
    (m["type"].as_str().unwrap_or(""), m["say"].as_str().or(m["ask"].as_str()).unwrap_or(""))
}

/// The SEARCH/REPLACE blocks of an edit: Cline's `------- SEARCH` / `=======` / `+++++++ REPLACE`, and the
/// older `<<<<<<< SEARCH` / `>>>>>>> REPLACE` that Roo Code still writes, with its `:start_line:` lines.
fn search_replace(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut part: Option<(Vec<&str>, Option<Vec<&str>>)> = None;
    for line in text.split('\n') {
        let l = line.strip_suffix('\r').unwrap_or(line);
        let t = l.trim();
        if t.ends_with("SEARCH") && (t.starts_with("-------") || t.starts_with("<<<<<<<")) {
            part = Some((Vec::new(), None));
        } else if t == "=======" && part.as_ref().is_some_and(|p| p.1.is_none()) {
            if let Some(p) = part.as_mut() {
                p.1 = Some(Vec::new());
            }
        } else if t.ends_with("REPLACE") && (t.starts_with("+++++++") || t.starts_with(">>>>>>>")) {
            if let Some((old, Some(new))) = part.take() {
                out.push((old.join("\n"), new.join("\n")));
            }
        } else if let Some((old, new)) = part.as_mut() {
            match new {
                Some(n) => n.push(l),
                // Roo Code's position hints, which are not part of the text.
                None if old.is_empty() && (t.starts_with(":start_line:") || t.starts_with(":end_line:")) => {}
                None if old.is_empty() && t == "-------" => {}
                None => old.push(l),
            }
        }
    }
    out
}

/// Whether a tool's path, which is usually relative to the task's folder, names the file at `path`.
fn names(raw: &str, path: &str) -> bool {
    let raw = raw.trim();
    if raw.is_empty() {
        return false;
    }
    if let Some(full) = normalize(raw) {
        return crate::scan::same_file(&full, path);
    }
    let fold = |p: &str| p.replace('\\', "/").trim_start_matches("./").to_ascii_lowercase();
    let (raw, path) = (fold(raw), fold(path));
    path.ends_with(&format!("/{raw}"))
}

/// The patch a file tool carries, in the apply-patch format, if it carries one.
fn patch_of(t: &Value) -> Option<&str> {
    [&t["content"], &t["diff"]].into_iter().filter_map(Value::as_str).find(|x| x.contains("*** Begin Patch"))
}

/// The files a tool message changes, as written in it: the files its patch names, or its path.
fn targets(t: &Value) -> Vec<String> {
    match patch_of(t) {
        Some(p) => patch_sections(p).into_iter().map(|(_, f, _)| f).collect(),
        None => t["path"].as_str().map(str::to_string).into_iter().collect(),
    }
}

fn file_ops(rec: &Value, path: &str) -> Vec<Op> {
    if rec["_ran"] != true {
        return vec![];
    }
    let t = inner(rec);
    let tool = t["tool"].as_str().unwrap_or("");
    if !matches!(tool, "newFileCreated" | "editedExistingFile" | "appliedDiff" | "fileDeleted") {
        return vec![];
    }
    // A patch names its files, and one may change several.
    if let Some(p) = patch_of(&t) {
        return patch_sections(p)
            .into_iter()
            .filter(|(_, f, _)| names(f, path))
            .take(1)
            .map(|(k, _, body)| match k {
                'A' => Op::Full { text: add_body(&body), label: "Create" },
                'D' => Op::Delete,
                _ => Op::Patch { hunks: parse_hunks(&body) },
            })
            .collect();
    }
    if !names(t["path"].as_str().unwrap_or(""), path) {
        return vec![];
    }
    let content = t["content"].as_str().unwrap_or("");
    match tool {
        "newFileCreated" if !content.is_empty() => vec![Op::Full { text: content.to_string(), label: "Write" }],
        "fileDeleted" => vec![Op::Delete],
        "editedExistingFile" | "appliedDiff" => {
            // SEARCH/REPLACE blocks in either field; or, from Roo Code's whole-file writes, a unified diff.
            for text in [content, t["diff"].as_str().unwrap_or("")] {
                let blocks = search_replace(text);
                if !blocks.is_empty() {
                    return blocks.into_iter().map(|(old, new)| Op::Edit { old, new, all: false, orig: None, hunks: vec![] }).collect();
                }
            }
            let diff = t["diff"].as_str().unwrap_or("");
            if diff.starts_with("@@") || diff.contains("\n@@") {
                let hunks = parse_hunks(diff);
                if !hunks.is_empty() {
                    return vec![Op::Patch { hunks }];
                }
            }
            vec![]
        }
        _ => vec![],
    }
}

/// What the extension's own lists say about a task: Roo Code and Kilo Code keep it in the task's
/// `history_item.json` and in `tasks/_index.json`, Cline in `state/taskHistory.json`.
fn listed(file: &Path) -> Option<Value> {
    let task = file.parent()?;
    let id = task.file_name()?.to_string_lossy().to_string();
    let read = |p: PathBuf| std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    if let Some(v) = read(task.join("history_item.json")).filter(Value::is_object) {
        return Some(v);
    }
    let tasks = task.parent()?;
    let index = read(tasks.join("_index.json"));
    let cline = read(tasks.parent()?.join("state").join("taskHistory.json"));
    let lists = [index.as_ref().map(|v| &v["entries"]), cline.as_ref()];
    let found =
        lists.into_iter().flatten().filter_map(Value::as_array).flatten().find(|it| it["id"].as_str() == Some(id.as_str())).cloned();
    found
}

/// The folder a task started in: from the extension's lists, or from the details sent to the model with
/// the first prompt.
fn task_folder(file: &Path, item: Option<&Value>) -> Option<String> {
    if let Some(c) = item.and_then(|it| it["workspace"].as_str().or(it["cwdOnTaskInitialization"].as_str())).and_then(normalize) {
        return Some(c);
    }
    // Cline writes "Working", Roo Code and Kilo Code "Workspace".
    let api = std::fs::read(file.parent()?.join("api_conversation_history.json")).ok()?;
    let head = String::from_utf8_lossy(&api[..api.len().min(256 * 1024)]).into_owned();
    let (at, mark) =
        ["# Current Working Directory (", "# Current Workspace Directory ("].iter().find_map(|m| head.find(m).map(|i| (i, *m)))?;
    let at = at + mark.len();
    let end = head[at..].find(") ")?;
    normalize(head[at..at + end].trim())
}

fn index(buf: &[u8], s: &mut Session) {
    let item = listed(Path::new(&s.file));
    let cwd = task_folder(Path::new(&s.file), item.as_ref()).unwrap_or_default();
    // A subtask that Roo Code or Kilo Code started from another task is that task's helper.
    s.sub = item.as_ref().is_some_and(|it| it["parentTaskId"].as_str().is_some_and(|p| !p.is_empty()));
    let mut title = String::new();
    for (off, m) in records(buf) {
        match kind(&m) {
            ("say", "task") if title.is_empty() => title = m["text"].as_str().unwrap_or("").to_string(),
            (_, "tool") if m["_ran"] == true => {
                for raw in targets(&inner(&m)) {
                    let Some(path) = crate::scan::resolve(&raw, &cwd) else { continue };
                    if !file_ops(&m, &path).is_empty() {
                        let ts = m["_ms"].as_i64().unwrap_or(s.mtime);
                        s.evs.push(Ev { path, ts, off, len: 0, kind: K_LOG, blk: 0, extra: String::new() });
                    }
                }
            }
            _ => {}
        }
    }
    s.title = clean_title(&title);
    if !cwd.is_empty() {
        s.project = base_name(&cwd);
        s.cwd = cwd;
    }
}

/// A short name for a file tool, for the tool line.
fn tool_name(tool: &str) -> &str {
    match tool {
        "editedExistingFile" | "appliedDiff" => "edit",
        "newFileCreated" => "write",
        "fileDeleted" => "delete",
        "readFile" => "read",
        "listFilesTopLevel" | "listFilesRecursive" => "list",
        "listCodeDefinitionNames" => "definitions",
        "searchFiles" => "search",
        "webFetch" => "fetch",
        "webSearch" => "web search",
        other => other,
    }
}

fn chat_line(m: &Value, st: &mut State, out: &mut Vec<Block>) {
    let text = m["text"].as_str().unwrap_or("").trim();
    match kind(m) {
        ("say", "task") | ("say", "user_feedback") if !text.is_empty() => chat::push(out, B::User, text.to_string()),
        ("say", "text") | ("say", "completion_result") if !text.is_empty() => chat::push(out, B::Agent, text.to_string()),
        ("say", "reasoning") if !st.lite && !text.is_empty() => chat::push(out, B::Think, text.to_string()),
        // A question to the user is what the agent said at that point.
        ("ask", "followup") | ("ask", "plan_mode_respond") | ("ask", "act_mode_respond") => {
            let j = inner(m);
            let said = j["question"].as_str().or(j["response"].as_str()).unwrap_or(text).trim();
            if !said.is_empty() {
                chat::push(out, B::Agent, said.to_string());
            }
        }
        (_, "command") if !text.is_empty() => chat::push(out, B::Tool, chat::one_line(&format!("command: {text}"))),
        (_, "command_output") if !st.lite && !text.is_empty() => chat::push(out, B::Detail, text.to_string()),
        (_, "tool") => {
            let t = inner(m);
            let tool = t["tool"].as_str().unwrap_or("tool");
            let name = tool_name(tool);
            let what = match patch_of(&t) {
                Some(_) if t["path"].as_str().unwrap_or("").is_empty() => targets(&t).join(", "),
                _ => t["path"].as_str().or(t["regex"].as_str()).unwrap_or("").to_string(),
            };
            // A change that asked first and was never marked as approved may have been refused.
            let changes = matches!(tool, "newFileCreated" | "editedExistingFile" | "appliedDiff" | "fileDeleted");
            let unsure =
                if changes && m["type"] == "ask" && m["isAnswered"] != true { " (asked first; not shown as approved)" } else { "" };
            chat::push(out, B::Tool, chat::one_line(&format!("{name}: {what}{unsure}")));
            if !st.lite {
                let d = t["content"].as_str().or(t["diff"].as_str()).unwrap_or("");
                if !d.trim().is_empty() && name != "read" {
                    chat::push(out, B::Detail, d.to_string());
                }
            }
        }
        (_, "use_mcp_server") => {
            let t = inner(m);
            let what =
                format!("{}.{}", t["serverName"].as_str().unwrap_or("mcp"), t["toolName"].as_str().or(t["uri"].as_str()).unwrap_or(""));
            chat::push(out, B::Tool, chat::one_line(&format!("mcp: {what}")));
        }
        ("say", "error") | ("say", "diff_error") if !text.is_empty() => chat::push(out, B::Note, chat::one_line(&format!("Error: {text}"))),
        ("say", "info") if !text.is_empty() => chat::push(out, B::Note, chat::one_line(text)),
        ("say", "compaction") | ("say", "condense_context") => {
            chat::push(out, B::Compact, "Compacted. The agent continued from a summary of the messages above.".to_string());
            if let Some(s) = m["contextCondense"]["summary"].as_str().filter(|s| !s.trim().is_empty()) {
                chat::push(out, B::Summary, s.trim().to_string());
            }
        }
        ("say", "sliding_window_truncation") => chat::push(out, B::Note, "Older messages were dropped to fit the context".to_string()),
        ("say", "subtask_result") if !text.is_empty() => chat::push(out, B::Note, chat::one_line(&format!("Subtask result: {text}"))),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool(kind: &str, t: Value, ts: i64) -> Value {
        json!({"ts": ts, "type": kind, kind: "tool", "text": t.to_string()})
    }

    #[test]
    fn messages_read_as_a_chat_and_only_edits_that_ran_give_versions() {
        let msgs = json!([
            {"ts": 1_000, "type": "say", "say": "task", "text": "add a station option"},
            {"ts": 1_100, "type": "say", "say": "api_req_started", "text": "{\"request\":\"...\"}"},
            {"ts": 1_200, "type": "say", "say": "reasoning", "text": "cli.py first"},
            {"ts": 1_300, "type": "say", "say": "text", "text": "Reading the options module."},
            tool("say", json!({"tool": "readFile", "path": "src/cli.py", "content": "/w/app/src/cli.py"}), 1_400),
            tool("ask", json!({"tool": "editedExistingFile", "path": "src/cli.py", "content": "------- SEARCH\nx = 1\n=======\nx = 2\n+++++++ REPLACE"}), 1_500),
            tool("say", json!({"tool": "editedExistingFile", "path": "src/cli.py", "content": "------- SEARCH\na\n=======\nb\n+++++++ REPLACE\n------- SEARCH\nc\n=======\nd\n+++++++ REPLACE"}), 1_600),
            tool("say", json!({"tool": "newFileCreated", "path": "tests/t.py", "content": "def test(): pass\n"}), 1_700),
            {"ts": 1_800, "type": "say", "say": "command", "text": "pytest -q"},
            {"ts": 1_900, "type": "say", "say": "command_output", "text": "1 passed"},
            {"ts": 2_000, "type": "say", "say": "completion_result", "text": "Added the option and a test."},
            {"ts": 2_100, "type": "say", "say": "user_feedback", "text": "thanks"},
            {"ts": 2_200, "type": "say", "say": "text", "text": "Still typ", "partial": true}
        ]);
        let b = serde_json::to_vec(&msgs).unwrap();
        let blocks = chat::read(&b, crate::agents::CLINE, false);
        let k: Vec<(B, &str)> = blocks.iter().map(|x| (x.kind, x.text.as_str())).collect();
        assert_eq!(k[0], (B::User, "add a station option"));
        assert_eq!(k[1], (B::Think, "cli.py first"));
        assert_eq!(k[2], (B::Agent, "Reading the options module."));
        assert_eq!(k[3], (B::Tool, "read: src/cli.py"));
        assert_eq!(k[4], (B::Tool, "edit: src/cli.py (asked first; not shown as approved)"));
        assert!(k.contains(&(B::Tool, "command: pytest -q")) && k.contains(&(B::Agent, "Added the option and a test.")));
        assert_eq!(k.last(), Some(&(B::User, "thanks")));
        assert_eq!(blocks[0].ts, 1_000);
        let r = records(&b);
        assert!(file_ops(&r[5].1, "/w/app/src/cli.py").is_empty(), "an edit that asked first may have been refused");
        assert!(
            matches!(file_ops(&r[6].1, "/w/app/src/cli.py").as_slice(), [Op::Edit { old, .. }, Op::Edit { new, .. }] if old == "a" && new == "d")
        );
        assert!(file_ops(&r[6].1, "/w/app/src/other_cli.py").is_empty());
        assert!(matches!(file_ops(&r[7].1, "/w/app/tests/t.py").as_slice(), [Op::Full { .. }]));
    }

    #[test]
    fn roo_code_answered_questions_errors_diffs_and_patches() {
        let edit = |p: &str| json!({"tool": "appliedDiff", "path": p, "diff": "<<<<<<< SEARCH\n:start_line:1\n-------\nx = 1\n=======\nx = 2\n>>>>>>> REPLACE"});
        let msgs = json!([
            {"ts": 1_000, "type": "say", "say": "text", "text": "add a station option"},
            json!({"ts": 1_100, "type": "ask", "ask": "tool", "isAnswered": true, "text": edit("a.py").to_string()}),
            json!({"ts": 1_200, "type": "ask", "ask": "tool", "isAnswered": true, "text": edit("b.py").to_string()}),
            {"ts": 1_300, "type": "say", "say": "error", "text": "Error applying the diff"},
            {"ts": 1_400, "type": "say", "say": "api_req_started", "text": "{}"},
            json!({"ts": 1_500, "type": "ask", "ask": "tool", "isAnswered": true, "text": json!({"tool": "editedExistingFile", "path": "c.py", "diff": "@@ -1,2 +1,2 @@\n keep\n-old\n+new\n"}).to_string()}),
            tool("say", json!({"tool": "editedExistingFile", "path": "", "content": "*** Begin Patch\n*** Update File: d.py\n@@\n-p\n+q\n*** Add File: e.py\n+hello\n*** End Patch"}), 1_600),
            {"ts": 1_700, "type": "say", "say": "condense_context", "contextCondense": {"cost": 0, "prevContextTokens": 9, "newContextTokens": 1, "summary": "Added the option."}}
        ]);
        let b = serde_json::to_vec(&msgs).unwrap();
        let r = records(&b);
        assert_eq!(r[0].1["say"], "task", "the first plain message is the task");
        assert!(matches!(file_ops(&r[1].1, "/w/app/a.py").as_slice(), [Op::Edit { old, new, .. }] if old == "x = 1" && new == "x = 2"));
        assert!(file_ops(&r[2].1, "/w/app/b.py").is_empty(), "an error followed it");
        assert!(matches!(file_ops(&r[5].1, "/w/app/c.py").as_slice(), [Op::Patch { hunks }] if hunks.len() == 1));
        assert!(matches!(file_ops(&r[6].1, "/w/app/d.py").as_slice(), [Op::Patch { .. }]));
        assert!(matches!(file_ops(&r[6].1, "/w/app/e.py").as_slice(), [Op::Full { text, .. }] if text == "hello\n"));
        let k: Vec<(B, String)> = chat::read(&b, crate::agents::ROO, false).into_iter().map(|x| (x.kind, x.text)).collect();
        assert_eq!(k[0], (B::User, "add a station option".to_string()));
        assert!(k.contains(&(B::Summary, "Added the option.".to_string())));

        // The folder comes from the details sent with the first request when the task list has none.
        let dir = std::env::temp_dir().join(format!("ttk-roo-{}", std::process::id()));
        let task = dir.join("tasks").join("1700000000000");
        std::fs::create_dir_all(&task).unwrap();
        let api = json!([{"role": "user", "content": [{"type": "text", "text": "<environment_details>\n# Current Workspace Directory (/w/app) Files\na.py\n</environment_details>"}]}]);
        std::fs::write(task.join("api_conversation_history.json"), api.to_string()).unwrap();
        std::fs::write(task.join("ui_messages.json"), &b).unwrap();
        let mut s = Session { file: task.join("ui_messages.json").to_string_lossy().to_string(), ..Default::default() };
        index(&b, &mut s);
        assert_eq!((s.title.as_str(), s.cwd.as_str(), s.project.as_str(), s.sub), ("add a station option", "/w/app", "app", false));
        let files: Vec<&str> = s.evs.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(files, ["/w/app/a.py", "/w/app/c.py", "/w/app/d.py", "/w/app/e.py"]);
        // A subtask names its folder and the task that started it.
        std::fs::write(
            task.join("history_item.json"),
            json!({"id": "1700000000000", "workspace": "/w/other", "parentTaskId": "1699999999999"}).to_string(),
        )
        .unwrap();
        index(&b, &mut s);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((s.cwd.as_str(), s.sub), ("/w/other", true));
    }

    #[test]
    fn the_older_markers_and_roo_codes_position_hints() {
        let roo = "<<<<<<< SEARCH\n:start_line:3\n-------\n    x = 1\n=======\n    x = 2\n>>>>>>> REPLACE";
        assert_eq!(search_replace(roo), vec![("    x = 1".to_string(), "    x = 2".to_string())]);
        assert_eq!(search_replace("no blocks here"), vec![]);
    }
}
