//! Antigravity (Google's agent IDE).
//!
//! Store: `~/.gemini/antigravity/brain/<conversation id>/.system_generated/logs/overview.txt`, one JSON record
//! per step: who acted (`USER_EXPLICIT` for the person, `MODEL` for the agent), the kind of step, when, its
//! text, and the tool calls the agent made. The IDE may keep a second copy of each conversation under
//! `~/.gemini/antigravity-ide`; one copy is read.
//!
//! This log is a summary that Antigravity writes beside its own store, and it is all of the conversation
//! that can be read: the full conversations, in `conversations/*.pb`, are encrypted. The summary cuts
//! messages at about 1,000 characters and each tool argument at 256, marking each cut with
//! `<truncated N bytes>`, and it has no tool results. So chats can be read and searched with their cuts
//! labelled, and a file can only be rebuilt from writes and edits short enough to have been logged whole.
//!
//! Tool arguments are stored as JSON text inside a string: the path `d:\x` appears as `"\"d:\\x\""`.

use super::Agent;
use crate::chat::{self, Block, State, B, SHORTENED};
use crate::replay::Op;
use crate::scan::{base_name, clean_title, common_dir, has, lines, normalize, parse_ts, Ev, Session, K_LOG};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub static AGENT: Agent = Agent {
    id: "antigravity",
    name: "Antigravity",
    product: "Antigravity",
    home: || crate::paths::home().join(".gemini"),
    shown: |h| h.join("antigravity"),
    transcripts,
    side_files: |_, _| {},
    sniff: |head| has(head, "\"step_index\"") && has(head, "\"source\"") && has(head, "\"created_at\""),
    session_id,
    index,
    chat_line,
    talk_line: |_| true,
    ops: |line, ev| {
        let call = &line["tool_calls"][ev.blk as usize];
        file_ops(call["name"].as_str().unwrap_or(""), &call["args"])
    },
    resume: |_| None,
    records: None,
};

/// The folders Antigravity keeps conversations in. A folder with any other name, such as a backup someone
/// made, is read only when it is added in the app.
const ROOTS: [&str; 3] = ["antigravity", "antigravity-ide", "antigravity-cli"];

fn transcripts(home: &Path, out: &mut Vec<PathBuf>) {
    // The same conversation can be in more than one folder. Keep the longest copy of each.
    let mut best: HashMap<String, (u64, PathBuf)> = HashMap::new();
    for root in ROOTS {
        let Ok(rd) = std::fs::read_dir(home.join(root).join("brain")) else { continue };
        for e in rd.flatten() {
            let log = e.path().join(".system_generated").join("logs").join("overview.txt");
            let Ok(m) = std::fs::metadata(&log) else { continue };
            if m.len() == 0 {
                continue;
            }
            let id = e.file_name().to_string_lossy().to_string();
            if best.get(&id).is_none_or(|(len, _)| m.len() > *len) {
                best.insert(id, (m.len(), log));
            }
        }
    }
    let mut found: Vec<PathBuf> = best.into_values().map(|(_, p)| p).collect();
    crate::sort::by(&mut found, |a, b| a.cmp(b));
    out.extend(found);
}

/// Every log is called `overview.txt`; the conversation's id is the name of its folder in `brain`.
fn session_id(file: &Path) -> String {
    file.ancestors().nth(3).and_then(Path::file_name).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| super::stem_id(file))
}

const MARK: &str = "<truncated ";

/// The text without the mark Antigravity adds where it cut it, and whether it was cut.
fn uncut(t: &str) -> (&str, bool) {
    match t.rfind(MARK) {
        Some(at) if t[at..].trim_end().ends_with("bytes>") => (t[..at].trim_end_matches('\n'), true),
        _ => (t, false),
    }
}

/// What the user typed: the text inside `<USER_REQUEST>`, without the context Antigravity adds after it.
fn request(t: &str) -> (String, bool) {
    let (t, cut) = uncut(t);
    let Some(a) = t.find("<USER_REQUEST>") else { return (t.trim().to_string(), cut) };
    let body = &t[a + "<USER_REQUEST>".len()..];
    match body.find("</USER_REQUEST>") {
        Some(z) => (body[..z].trim().to_string(), false),
        // The cut came before the end of the request, so the request itself is incomplete.
        None => (body.trim().to_string(), true),
    }
}

/// Reads the inside of a JSON string literal that may have been cut off: the escapes are decoded as far as
/// the text goes.
fn partial_string(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut chars = t.strip_prefix('"').unwrap_or(t).chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('b') => out.push('\u{8}'),
                Some('f') => out.push('\u{c}'),
                Some('u') => {
                    let hex: String = chars.by_ref().take(4).collect();
                    match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        Some(ch) => out.push(ch),
                        // Half of a surrogate pair, or the cut fell inside the escape.
                        None => out.push('\u{fffd}'),
                    }
                }
                Some(other) => out.push(other),
                None => break,
            },
            c => out.push(c),
        }
    }
    out
}

/// A tool argument, decoded from the JSON text it is stored as. The flag is true if the log cut it short.
fn text_arg(v: &Value) -> Option<(String, bool)> {
    let raw = v.as_str()?;
    let (body, cut) = uncut(raw);
    if !cut {
        if let Ok(Value::String(s)) = serde_json::from_str::<Value>(body) {
            return Some((s, false));
        }
    }
    if body.starts_with('"') {
        return Some((partial_string(body), cut || serde_json::from_str::<Value>(body).is_err()));
    }
    Some((body.to_string(), cut))
}

/// Every argument decoded, for showing a tool call. A value the log cut short says so.
fn decoded(args: &Value) -> Value {
    let Some(m) = args.as_object() else { return args.clone() };
    let mut out = Map::new();
    for (k, v) in m {
        let value = match v.as_str() {
            Some(s) if !s.starts_with('"') => serde_json::from_str::<Value>(s).unwrap_or_else(|_| v.clone()),
            Some(_) => match text_arg(v) {
                Some((s, true)) => Value::String(format!("{s} ...(cut short in Antigravity's log)")),
                Some((s, false)) => Value::String(s),
                None => v.clone(),
            },
            None => v.clone(),
        };
        out.insert(k.clone(), value);
    }
    Value::Object(out)
}

fn flag(v: &Value) -> bool {
    v.as_str().is_some_and(|s| s.trim() == "true") || v.as_bool() == Some(true)
}

/// The change a tool call made to a file, when the log holds all of it. Nothing when any part was cut:
/// applying half an edit would invent a version of the file that never existed.
fn file_ops(name: &str, args: &Value) -> Vec<Op> {
    let whole = |k: &str| text_arg(&args[k]).filter(|(_, cut)| !cut).map(|(s, _)| s);
    match name {
        "write_to_file" => whole("CodeContent").map(|text| vec![Op::Full { text, label: "Write" }]).unwrap_or_default(),
        "replace_file_content" => match (whole("TargetContent"), whole("ReplacementContent")) {
            (Some(old), Some(new)) => vec![Op::Edit { old, new, all: flag(&args["AllowMultiple"]), orig: None, hunks: vec![] }],
            _ => vec![],
        },
        "multi_replace_file_content" => {
            let Some(raw) = args["ReplacementChunks"].as_str() else { return vec![] };
            let Ok(Value::Array(chunks)) = serde_json::from_str::<Value>(raw) else { return vec![] };
            let mut ops = Vec::new();
            for c in &chunks {
                let text = |k: &str| match &c[k] {
                    Value::String(s) if s.starts_with('"') => text_arg(&c[k]).filter(|(_, cut)| !cut).map(|(s, _)| s),
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                };
                let (Some(old), Some(new)) = (text("TargetContent"), text("ReplacementContent")) else { return vec![] };
                ops.push(Op::Edit { old, new, all: flag(&c["AllowMultiple"]), orig: None, hunks: vec![] });
            }
            ops
        }
        _ => vec![],
    }
}

fn index(buf: &[u8], s: &mut Session) {
    let mut cwd = String::new();
    let mut touched: Vec<String> = Vec::new();
    for (off, l) in lines(buf) {
        if !(has(l, "\"USER_INPUT\"") || has(l, "\"tool_calls\"")) {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(l) else { continue };
        if s.title.is_empty() && v["type"] == "USER_INPUT" {
            s.title = clean_title(&request(v["content"].as_str().unwrap_or("")).0);
        }
        let ts = v["created_at"].as_str().map(parse_ts).unwrap_or(s.mtime);
        for (i, call) in v["tool_calls"].as_array().into_iter().flatten().enumerate() {
            let (name, args) = (call["name"].as_str().unwrap_or(""), &call["args"]);
            if cwd.is_empty() && name == "run_command" {
                if let Some((c, false)) = text_arg(&args["Cwd"]) {
                    cwd = c;
                }
            }
            let Some((target, false)) = text_arg(&args["TargetFile"]) else { continue };
            let Some(path) = normalize(&target) else { continue };
            // Antigravity's own notes (task lists, plans) live in its folder and are not project files.
            if flag(&args["IsArtifact"]) {
                continue;
            }
            touched.push(path.clone());
            if !file_ops(name, args).is_empty() {
                s.evs.push(Ev { path, ts, off, len: l.len() as u32, kind: K_LOG, blk: i as u16, extra: String::new() });
            }
        }
    }
    // The log does not say which folder the conversation was about. The folder its commands ran in is the
    // best clue, then the folder that holds every file it changed.
    if cwd.is_empty() {
        crate::sort::by(&mut touched, |a, b| a.cmp(b));
        touched.dedup();
        let refs: Vec<&str> = touched.iter().map(String::as_str).collect();
        cwd = match refs.len() {
            0 => String::new(),
            1 => Path::new(refs[0]).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default(),
            _ => common_dir(&refs).unwrap_or_default(),
        };
    }
    if let Some(c) = normalize(&cwd) {
        // `d:\work\` and `d:\work` are the same folder; keep the separator only for a drive's root.
        let c = if c.len() > 3 { c.trim_end_matches(['\\', '/']).to_string() } else { c };
        s.project = base_name(&c);
        s.cwd = c;
    }
}

fn flagged(out: &mut [Block], from: usize, cut: bool) {
    if cut {
        for b in &mut out[from..] {
            b.flags |= SHORTENED;
        }
    }
}

fn chat_line(v: &Value, st: &mut State, out: &mut Vec<Block>) {
    let content = v["content"].as_str().unwrap_or("");
    let before = out.len();
    match (v["source"].as_str().unwrap_or(""), v["type"].as_str().unwrap_or("")) {
        (_, "USER_INPUT") => {
            let (text, cut) = request(content);
            if !text.is_empty() {
                chat::push(out, B::User, text);
                flagged(out, before, cut);
            }
        }
        ("MODEL", _) => {
            let (text, cut) = uncut(content);
            if !text.trim().is_empty() {
                chat::push(out, B::Agent, text.trim().to_string());
                flagged(out, before, cut);
            }
            for call in v["tool_calls"].as_array().into_iter().flatten() {
                chat::tool(st, out, call["name"].as_str().unwrap_or("tool"), &decoded(&call["args"]));
            }
        }
        // Something the person did in the editor that Antigravity passed on to the agent: opening a file,
        // running a command. The first line after the preamble says what it was.
        ("USER_EXPLICIT", _) => {
            let (text, _) = uncut(content);
            let action = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("The USER performed")).unwrap_or("");
            if !action.is_empty() {
                chat::push(out, B::Note, format!("In the editor: {}", chat::one_line(action)));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_text_is_recognised_and_decoded_as_far_as_it_goes() {
        assert_eq!(uncut("abc\n<truncated 120 bytes>"), ("abc", true));
        assert_eq!(uncut("a <truncated thought>"), ("a <truncated thought>", false));
        assert_eq!(text_arg(&Value::String("\"d:\\\\work\\\\a.py\"".into())), Some(("d:\\work\\a.py".into(), false)));
        assert_eq!(text_arg(&Value::String("\"line one\\nline tw\n<truncated 9 bytes>".into())), Some(("line one\nline tw".into(), true)));
        assert_eq!(text_arg(&Value::String("true".into())), Some(("true".into(), false)));
        assert_eq!(partial_string("\"caf\\u00e9 \\\"x\\\"\""), "café \"x\"");
    }

    #[test]
    fn the_request_is_taken_out_of_its_wrapper() {
        let t = "<USER_REQUEST>\nfix the parser\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nopen files\n</ADDITIONAL_METADATA>";
        assert_eq!(request(t), ("fix the parser".to_string(), false));
        assert_eq!(request("<USER_REQUEST>\na long ask that was c\n<truncated 400 bytes>"), ("a long ask that was c".to_string(), true));
    }

    #[test]
    fn only_whole_changes_become_file_operations() {
        let args = serde_json::json!({"TargetFile": "\"d:\\\\w\\\\a.py\"", "CodeContent": "\"print(1)\\n\"", "Overwrite": "true"});
        assert!(matches!(file_ops("write_to_file", &args).as_slice(), [Op::Full { .. }]));
        let cut = serde_json::json!({"TargetFile": "\"d:\\\\w\\\\a.py\"", "CodeContent": "\"print(1)\\nprint(\n<truncated 900 bytes>"});
        assert!(file_ops("write_to_file", &cut).is_empty());
        let chunks =
            serde_json::json!({"ReplacementChunks": "[{\"TargetContent\":\"a\",\"ReplacementContent\":\"b\",\"AllowMultiple\":false}]"});
        assert!(matches!(file_ops("multi_replace_file_content", &chunks).as_slice(), [Op::Edit { .. }]));
    }

    #[test]
    fn the_session_id_is_the_conversation_folder() {
        let p = Path::new("/h/.gemini/antigravity/brain/1f2e3d4c-0000-4000-8000-000000000001/.system_generated/logs/overview.txt");
        assert_eq!(session_id(p), "1f2e3d4c-0000-4000-8000-000000000001");
    }
}
