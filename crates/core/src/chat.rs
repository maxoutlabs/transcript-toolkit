//! Reads one whole session into plain blocks. Nothing here depends on compaction state,
//! so everything before a compaction shows up too.

use crate::agents;
use crate::scan::{lines, parse_ts, Session};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum B {
    /// A prompt the user typed.
    User = 0,
    /// Text the agent wrote to the user.
    Agent = 1,
    /// The agent's reasoning, where the log has it.
    Think = 2,
    /// One line naming a tool call: `Bash: cargo test`.
    Tool = 3,
    /// The full input or output of a tool call.
    Detail = 4,
    /// The point where the agent's context was compacted.
    Compact = 5,
    /// The summary the agent continued from after a compaction.
    Summary = 6,
    /// A short status note the agent wrote for a user who had been away.
    Recap = 7,
    /// Something that happened but was not said: a slash command, an interruption, a background task ending.
    Note = 8,
}

impl B {
    pub fn from(v: u8) -> Option<B> {
        Some(match v {
            0 => B::User,
            1 => B::Agent,
            2 => B::Think,
            3 => B::Tool,
            4 => B::Detail,
            5 => B::Compact,
            6 => B::Summary,
            7 => B::Recap,
            8 => B::Note,
            _ => return None,
        })
    }
}

/// The user went back and retyped, or rolled the chat back: the agent did not continue from this block.
pub const SUPERSEDED: u8 = 1;
/// A prompt typed while the agent was still working.
pub const QUEUED: u8 = 2;
/// The text was shortened when it was stored.
pub const CUT: u8 = 4;
/// The agent's own log keeps only the start of this text. Unlike `CUT`, the rest exists nowhere on disk.
pub const SHORTENED: u8 = 8;

#[derive(Clone)]
pub struct Block {
    pub kind: B,
    pub text: String,
    /// Byte offset of the log line this came from, to line it up with file events.
    pub off: u64,
    /// When the log line was written, in unix milliseconds. Zero when the log has no timestamps.
    pub ts: i64,
    pub flags: u8,
    /// For a call's output: the block of the call it answers, when the log names the call. Calls made
    /// together are logged before any of their results, so the block before an output is not always its call.
    pub call: u32,
}

/// `Block::call` when the log does not say which call an output answers.
pub const NO_CALL: u32 = u32::MAX;

/// What a reader carries from line to line.
#[derive(Default)]
pub struct State {
    /// Where each call is in the blocks, by the id the log gives it.
    pub calls: HashMap<String, u32>,
    /// Skip tool output and reasoning. This is how the conversation store is built.
    pub lite: bool,
    /// Record ids already shown, for logs that repeat records.
    pub seen: HashSet<String>,
    /// For each typed prompt: its block index and the id of the message it replied to. Two prompts that
    /// reply to the same message mean the user went back and retyped.
    pub parents: Vec<(usize, String)>,
    /// (block index, turns): at this point the last few turns were rolled back.
    pub rollbacks: Vec<(usize, u32)>,
}

pub const COMPACT_NOTE: &str = "Compacted. The agent continued from a summary of the messages above.";

pub fn push(out: &mut Vec<Block>, kind: B, text: String) {
    out.push(Block { kind, text, off: 0, ts: 0, flags: 0, call: NO_CALL });
}

/// A tool call that the log gives an id, so that its output can be matched to it later.
pub fn tool_call(st: &mut State, out: &mut Vec<Block>, name: &str, input: &Value, id: Option<&str>) {
    let at = out.len() as u32;
    tool(st, out, name, input);
    if let Some(id) = id.filter(|i| !i.is_empty()) {
        st.calls.insert(id.to_string(), at);
    }
}

/// The output of the call with this id.
pub fn call_output(st: &State, out: &mut Vec<Block>, id: Option<&str>, text: String) {
    push(out, B::Detail, text);
    if let (Some(b), Some(&at)) = (out.last_mut(), id.and_then(|i| st.calls.get(i))) {
        b.call = at;
    }
}

/// For each block, the call it is part of: a call itself, its input and its output. A block of output that
/// does not name its call belongs to the last call before it. NO_CALL for everything else.
pub fn calls_of(blocks: &[Block]) -> Vec<u32> {
    let mut last = NO_CALL;
    let mut out = Vec::with_capacity(blocks.len());
    for (i, b) in blocks.iter().enumerate() {
        out.push(match b.kind {
            B::Tool => {
                last = i as u32;
                last
            }
            // Only a call that comes before it: anything else is a log that names the wrong thing.
            B::Detail if b.call != NO_CALL && (b.call as usize) < i && blocks[b.call as usize].kind == B::Tool => b.call,
            B::Detail => last,
            B::User => {
                last = NO_CALL;
                NO_CALL
            }
            _ => NO_CALL,
        });
    }
    out
}

fn pick_arg(input: &Value) -> String {
    for k in [
        "command",
        "cmd",
        "CommandLine",
        "file_path",
        "path",
        "TargetFile",
        "AbsolutePath",
        "DirectoryPath",
        "target_notebook",
        "pattern",
        "glob_pattern",
        "url",
        "Url",
        "query",
        "Query",
        "search_term",
        "description",
        "prompt",
        "Prompt",
        "Task",
    ] {
        if let Some(s) = input[k].as_str() {
            return s.to_string();
        }
    }
    match input {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

pub fn one_line(s: &str) -> String {
    // Long enough that a path in a deep folder survives until the chat's folder is taken off it for showing.
    const MAX: usize = 400;
    let t = s.trim().lines().next().unwrap_or("").trim();
    let mut out: String = t.chars().take(MAX).collect();
    if t.chars().count() > MAX || s.trim().lines().count() > 1 {
        out.push_str(" ...");
    }
    out
}

/// A tool call's input, written to be read: one `name: value` line per argument, with a long or
/// multi-line text (a file being written, a patch) set out below its name instead of being escaped onto
/// one line as JSON would have it.
fn detail_of(input: &Value) -> String {
    match input {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Object(m) => {
            let mut out = String::new();
            for (k, v) in m {
                match v {
                    // A value of several lines starts on a line of its own. One of a single line stays beside its
                    // name however long it is, so a long path reads the same as a short one.
                    Value::String(s) if s.contains('\n') => out.push_str(&format!("{k}:\n{}\n", s.trim_end())),
                    Value::String(s) => out.push_str(&format!("{k}: {s}\n")),
                    other => out.push_str(&format!("{k}: {other}\n")),
                }
            }
            out.truncate(out.trim_end().len());
            out
        }
        v => serde_json::to_string_pretty(v).unwrap_or_default(),
    }
}

/// A tool call: one line naming it, then its full input unless the reader asked for conversation only.
pub fn tool(st: &State, out: &mut Vec<Block>, name: &str, input: &Value) {
    push(out, B::Tool, format!("{name}: {}", one_line(&pick_arg(input))));
    if !st.lite {
        let d = detail_of(input);
        if !d.trim().is_empty() {
            push(out, B::Detail, d);
        }
    }
}

/// The text of a message body that is either a string or a list of text and image parts.
pub fn result_text(c: &Value) -> String {
    match c {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|b| match b["type"].as_str() {
                Some("image") => "[image]".to_string(),
                _ => b["text"].as_str().map(str::to_string).unwrap_or_default(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Marks what the agent did not continue from, once the whole log has been read.
fn mark_superseded(out: &mut [Block], st: &State) {
    let mut last: HashMap<&str, usize> = HashMap::new();
    for (at, parent) in &st.parents {
        if let Some(&prev) = last.get(parent.as_str()) {
            for b in &mut out[prev..*at] {
                b.flags |= SUPERSEDED;
            }
        }
        last.insert(parent, *at);
    }
    for &(at, turns) in &st.rollbacks {
        let at = at.min(out.len());
        let mut left = turns;
        let mut start = at;
        for i in (0..at).rev() {
            if left == 0 {
                break;
            }
            if out[i].kind == B::User && out[i].flags & SUPERSEDED == 0 {
                start = i;
                left -= 1;
            }
        }
        for b in &mut out[start..at] {
            b.flags |= SUPERSEDED;
        }
    }
}

/// Reads a raw log into blocks. With `lite`, tool output and reasoning are left out and the lines that
/// hold them are not even parsed, which is what makes building the conversation store fast.
pub fn read(buf: &[u8], agent: u8, lite: bool) -> Vec<Block> {
    let a = agents::get(agent);
    let mut st = State { lite, ..Default::default() };
    let mut out = Vec::new();
    // Not every record carries a time. A block without one takes the time of the block before it.
    let mut last_ts = 0i64;
    match a.records {
        Some(records) => {
            for (off, v) in records(buf) {
                take(a, off, &v, &mut st, &mut out, &mut last_ts);
            }
        }
        None => {
            for (off, l) in lines(buf) {
                if l.is_empty() || (lite && !(a.talk_line)(l)) {
                    continue;
                }
                let Ok(v) = serde_json::from_slice::<Value>(l) else { continue };
                take(a, off, &v, &mut st, &mut out, &mut last_ts);
            }
        }
    }
    mark_superseded(&mut out, &st);
    out
}

/// Reads one record into blocks and gives them its place in the log and its time.
fn take(a: &agents::Agent, off: u64, v: &Value, st: &mut State, out: &mut Vec<Block>, last_ts: &mut i64) {
    let before = out.len();
    (a.chat_line)(v, st, out);
    if out.len() == before {
        return;
    }
    // A records hook gives a time kept as a number of milliseconds as `_ms`.
    let ts = v["timestamp"].as_str().or(v["created_at"].as_str()).map(parse_ts).or_else(|| v["_ms"].as_i64()).unwrap_or(0);
    let gone = v["_superseded"] == true;
    for b in &mut out[before..] {
        b.off = off;
        if b.ts == 0 {
            b.ts = if ts > 0 { ts } else { *last_ts };
        }
        *last_ts = b.ts.max(*last_ts);
        if gone {
            b.flags |= SUPERSEDED;
        }
    }
}

/// The whole chat, with tool details and reasoning.
pub fn load(s: &Session) -> Vec<Block> {
    match std::fs::read(&s.file) {
        Ok(buf) => crate::guard::run(crate::guard::log_key(&s.file, s.size, s.mtime), || read(&buf, s.agent, false)).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// A tool line with the chat's own folder taken off its paths, `Read: src/app.py`: shorter, and it does not
/// spell out the user's folders.
pub fn tool_line(text: &str, cwd: &str) -> String {
    if cwd.is_empty() {
        return text.to_string();
    }
    // Windows paths ignore case, and agents differ in how they write a drive letter; other paths do not.
    let windows = cwd.contains('\\') || cwd.as_bytes().get(1) == Some(&b':');
    let fold = |s: &str| if windows { s.to_ascii_lowercase() } else { s.to_string() };
    let (hay, want) = (fold(text), fold(cwd));
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(i) = hay[at..].find(&want).map(|i| i + at) {
        let end = i + want.len();
        // Only where the folder is followed by a separator, so `/w/app2` is not taken for `/w/app`.
        if hay[end..].starts_with(['\\', '/']) {
            out.push_str(&text[at..i]);
            at = end + 1;
        } else {
            out.push_str(&text[at..end]);
            at = end;
        }
    }
    out.push_str(&text[at..]);
    out
}

pub fn visible(b: &Block, details: bool, thinking: bool) -> bool {
    match b.kind {
        B::Detail => details,
        B::Think => thinking,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_of_calls_made_together_goes_to_the_call_it_answers() {
        let mut st = State::default();
        let mut out = Vec::new();
        push(&mut out, B::User, "look at both".into());
        tool_call(&mut st, &mut out, "Read", &serde_json::json!({"file_path": "a.rs"}), Some("t1"));
        tool_call(&mut st, &mut out, "Read", &serde_json::json!({"file_path": "b.rs"}), Some("t2"));
        // The results come back together, after both calls, and in the other order.
        call_output(&st, &mut out, Some("t2"), "fn b() {}".into());
        call_output(&st, &mut out, Some("t1"), "fn a() {}".into());
        // A reader that names no call: the output goes with the call just before it.
        push(&mut out, B::Tool, "Bash: ls".into());
        push(&mut out, B::Detail, "a.rs b.rs".into());
        let of = calls_of(&out);
        // Each call is followed by a block of its input.
        assert_eq!(of, vec![NO_CALL, 1, 1, 3, 3, 3, 1, 7, 7]);
        // A log that names a call that is not one is not believed.
        out[6].call = 0;
        assert_eq!(calls_of(&out)[6], 3);
    }

    fn kinds(blocks: &[Block]) -> Vec<(B, u8, &str)> {
        blocks.iter().map(|b| (b.kind, b.flags, b.text.as_str())).collect()
    }

    #[test]
    fn a_log_written_with_spaces_after_colons_keeps_its_prompts() {
        let claude = "{\"type\": \"user\", \"uuid\": \"u1\", \"message\": {\"role\": \"user\", \"content\": \"add a csv export\"}}\n";
        let lite = read(claude.as_bytes(), agents::CLAUDE, true);
        assert_eq!(kinds(&lite), vec![(B::User, 0, "add a csv export")]);
        let codex = "{\"type\": \"response_item\", \"payload\": {\"type\": \"message\", \"role\": \"user\", \"content\": [{\"type\": \"input_text\", \"text\": \"add tests\"}]}}\n";
        assert!(kinds(&read(codex.as_bytes(), agents::CODEX, true)).contains(&(B::User, 0, "add tests")));
    }

    #[test]
    fn tool_lines_lose_the_chat_folder() {
        assert_eq!(tool_line("Read: /w/app/src/a.py", "/w/app"), "Read: src/a.py");
        assert_eq!(tool_line(r"Edit: D:\w\app\src\a.py", r"D:\w\app"), r"Edit: src\a.py");
        // Another folder that merely starts the same way is left alone.
        assert_eq!(tool_line("Read: /w/app2/a.py", "/w/app"), "Read: /w/app2/a.py");
        assert_eq!(tool_line("Bash: ls", ""), "Bash: ls");
        // A drive letter written in another case is the same folder; on Linux, case matters.
        assert_eq!(tool_line(r"view_file: d:\w\app\a.py", r"D:\w\app"), "view_file: a.py");
        assert_eq!(tool_line("Read: /W/app/a.py", "/w/app"), "Read: /W/app/a.py");
        assert_eq!(tool_line("cp /w/app/a /w/app/b", "/w/app"), "cp a b");
    }

    #[test]
    fn claude_prompts_notes_and_queued_messages() {
        let log = concat!(
            r#"{"type":"user","uuid":"u1","parentUuid":"p0","origin":{"kind":"human"},"timestamp":"2026-11-01T10:00:00.000Z","message":{"role":"user","content":"add a csv export"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"content":[{"type":"thinking","thinking":"hm"},{"type":"text","text":"On it."},{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}"#,
            "\n",
            r#"{"type":"user","uuid":"r1","parentUuid":"a1","message":{"content":[{"tool_use_id":"t1","type":"tool_result","content":"a.txt"}]}}"#,
            "\n",
            r#"{"type":"attachment","uuid":"q1","parentUuid":"r1","attachment":{"type":"queued_command","commandMode":"prompt","prompt":"also add tests"}}"#,
            "\n",
            r#"{"type":"user","uuid":"n1","parentUuid":"q1","message":{"content":"<task-notification><summary>build finished</summary></task-notification>"}}"#,
            "\n",
            r#"{"type":"user","uuid":"c1","parentUuid":"n1","message":{"content":"<command-name>/compact</command-name><command-args></command-args>"}}"#,
            "\n",
            r#"{"type":"user","uuid":"m1","parentUuid":"c1","isMeta":true,"message":{"content":"<local-command-caveat>x</local-command-caveat>"}}"#,
            "\n",
            r#"{"type":"system","uuid":"s1","subtype":"away_summary","content":"Export is half done."}"#,
            "\n",
        );
        let full = read(log.as_bytes(), agents::CLAUDE, false);
        let k = kinds(&full);
        assert_eq!(k[0], (B::User, 0, "add a csv export"));
        assert_eq!(k[1].0, B::Think);
        assert_eq!(k[2], (B::Agent, 0, "On it."));
        assert_eq!(k[3], (B::Tool, 0, "Bash: ls"));
        assert_eq!(k[4].0, B::Detail);
        assert_eq!(k[5], (B::Detail, 0, "a.txt"));
        assert_eq!(k[6], (B::User, QUEUED, "also add tests"));
        assert_eq!(k[7], (B::Note, 0, "Background task: build finished"));
        assert_eq!(k[8], (B::Note, 0, "/compact"));
        assert_eq!(k[9], (B::Recap, 0, "Export is half done."));
        assert_eq!(k.len(), 10);
        assert_eq!(full[0].ts, parse_ts("2026-11-01T10:00:00.000Z"));

        // The conversation-only read gives the same blocks minus reasoning and tool detail.
        let lite = read(log.as_bytes(), agents::CLAUDE, true);
        let want: Vec<_> = k.iter().filter(|x| x.0 != B::Think && x.0 != B::Detail).cloned().collect();
        assert_eq!(kinds(&lite), want);
    }

    #[test]
    fn a_retyped_opening_prompt_is_marked_superseded() {
        // Neither prompt has a parent: the user went back to the start of the chat and sent it again.
        let log = concat!(
            r#"{"type":"user","uuid":"u1","parentUuid":null,"message":{"content":"look at the repo"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"content":[{"type":"text","text":"Looking."}]}}"#,
            "\n",
            r#"{"type":"user","uuid":"u2","parentUuid":null,"message":{"content":"look at the repo, slowly"}}"#,
            "\n",
        );
        let b = read(log.as_bytes(), agents::CLAUDE, true);
        assert_eq!(b.iter().map(|x| x.flags & SUPERSEDED).collect::<Vec<_>>(), vec![1, 1, 0]);
    }

    #[test]
    fn retyped_prompts_are_marked_superseded() {
        let log = concat!(
            r#"{"type":"user","uuid":"u1","parentUuid":"root","message":{"content":"first try"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"a1","parentUuid":"u1","message":{"content":[{"type":"text","text":"working"}]}}"#,
            "\n",
            r#"{"type":"user","uuid":"u2","parentUuid":"root","message":{"content":"second try"}}"#,
            "\n",
            r#"{"type":"assistant","uuid":"a2","parentUuid":"u2","message":{"content":[{"type":"text","text":"done"}]}}"#,
            "\n",
        );
        let b = read(log.as_bytes(), agents::CLAUDE, true);
        assert_eq!(b.iter().map(|x| x.flags & SUPERSEDED).collect::<Vec<_>>(), vec![1, 1, 0, 0]);
    }

    #[test]
    fn codex_wrappers_and_rollbacks() {
        let log = concat!(
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"text":"<environment_context>x</environment_context>"}]}}"#,
            "\n",
            r##"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"text":"# Context from my IDE setup:\n\n## Active file: a.py\n\n## My request for Codex:\nfix the parser"}]}}"##,
            "\n",
            r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"text":"Fixed."}]}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"text":"now break it"}]}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"function_call_output","output":"big"}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"thread_rolled_back","num_turns":1}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"text":"add a test"}]}}"#,
            "\n",
        );
        let b = read(log.as_bytes(), agents::CODEX, true);
        assert_eq!(
            kinds(&b),
            vec![
                (B::User, 0, "fix the parser"),
                (B::Agent, 0, "Fixed."),
                (B::User, SUPERSEDED, "now break it"),
                (B::User, 0, "add a test")
            ]
        );
    }
}
