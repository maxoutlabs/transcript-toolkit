//! Cursor (agent transcripts written by the editor and by `cursor-agent`).
//!
//! Store: `~/.cursor/projects/<encoded-folder>/agent-transcripts/<chat-id>/<chat-id>.jsonl`, with subagents
//! in a `subagents/` folder beside it. One JSON record per line: a role and a list of text and tool-call blocks.
//! The log has no timestamps, no working folder and no tool results, so files Cursor only read cannot be
//! restored, and the project is worked out from the folder name and the files a chat touched.
//! Older editor chats live in a SQLite database (`state.vscdb`) that is not read yet.

use super::Agent;
use crate::chat::{self, Block, State, B};
use crate::replay::{add_body, parse_hunks, same_path, str_of, Op};
use crate::scan::{base_name, clean_title, has, lines, normalize, parse_ts, patch_sections, text_of, walk, Ev, Session, K_LOG};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub static AGENT: Agent = Agent {
    id: "cursor",
    name: "Cursor",
    product: "Cursor",
    home: || crate::paths::home().join(".cursor").join("projects"),
    shown: |h| h.to_path_buf(),
    transcripts,
    side_files: |_, _| {},
    // The loosest test of the three, so it is tried last.
    sniff: |head| has(head, "\"role\"") && has(head, "\"message\""),
    session_id: super::stem_id,
    index,
    chat_line,
    talk_line: |_| true,
    ops: |line, ev| cursor_ops(&line["message"]["content"][ev.blk as usize], &ev.path),
    resume: |_| None,
    records: None,
};

fn transcripts(home: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(home) {
        for e in rd.flatten() {
            walk(&e.path().join("agent-transcripts"), out, 0);
        }
    }
}

fn index(buf: &[u8], s: &mut Session) {
    s.sub = crate::agents::in_subagents_folder(&s.file);
    let p = Path::new(&s.file);
    if let Some(a) = p.ancestors().find(|a| a.file_name().is_some_and(|n| n == "agent-transcripts")) {
        s.project = a.parent().map(|x| base_name(&x.to_string_lossy())).unwrap_or_default();
    }
    let mut now = 0i64;
    for (off, l) in lines(buf) {
        let tool = has(l, "\"tool_use\"")
            && (has(l, "\"name\":\"Write\"")
                || has(l, "\"name\":\"StrReplace\"")
                || has(l, "\"name\":\"Delete\"")
                || has(l, "\"name\":\"ApplyPatch\""));
        let user = has(l, "\"role\":\"user\"");
        if !(tool || user) {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(l) else { continue };
        if v["role"] == "user" {
            let t = text_of(&v["message"]["content"]);
            now = Some(stamp(&t)).filter(|&at| at > 0).unwrap_or(now);
            if s.title.is_empty() {
                s.title = clean_title(&user_text(&t));
            }
        }
        let Some(a) = v["message"]["content"].as_array() else { continue };
        for (i, b) in a.iter().enumerate() {
            if b["type"] != "tool_use" {
                continue;
            }
            let name = b["name"].as_str().unwrap_or("");
            let push = |raw: &str, s: &mut Session| {
                if let Some(path) = normalize(raw) {
                    // The log only dates prompts, so a change is dated by the prompt it followed.
                    let ts = if now > 0 { now } else { s.mtime };
                    s.evs.push(Ev { path, ts, off, len: l.len() as u32, kind: K_LOG, blk: i as u16, extra: String::new() });
                }
            };
            match name {
                "Write" | "StrReplace" | "Delete" => {
                    if let Some(p) = b["input"]["path"].as_str() {
                        push(p, s);
                    }
                }
                "ApplyPatch" => {
                    let body = b["input"].as_str().or(b["input"]["patch"].as_str()).unwrap_or("");
                    for (_, p, _) in patch_sections(body) {
                        push(&p, s);
                    }
                }
                _ => {}
            }
        }
    }
    // Cursor names the folder after the workspace path with its separators flattened to dashes. One of the
    // folders above a file this chat touched flattens to the same name, and that one is the workspace.
    let want = squash(&s.project);
    let found = s.evs.iter().take(60).find_map(|e| above(&e.path).find(|a| squash(a) == want).map(str::to_string));
    if let Some(root) = found {
        s.project = base_name(&root);
        s.cwd = root;
    }
}

/// A path reduced to its letters and digits, so two spellings of one folder compare equal.
pub fn squash(p: &str) -> String {
    p.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Each folder above a path, nearest first.
fn above(path: &str) -> impl Iterator<Item = &str> {
    let mut end = path.len();
    std::iter::from_fn(move || {
        end = path[..end].rfind(['\\', '/'])?;
        Some(&path[..end])
    })
}

/// What the user typed. Cursor wraps it in `<user_query>` and puts a timestamp, attached files and lists of
/// tools around it; a message with none of the user's words in it comes back empty.
pub fn user_text(t: &str) -> String {
    if let (Some(a), Some(z)) = (t.find("<user_query>"), t.rfind("</user_query>")) {
        if z > a {
            return t[a + 12..z].trim().to_string();
        }
    }
    let mut s = t.trim();
    if let Some(rest) = s.strip_prefix("<timestamp>") {
        s = rest.split_once("</timestamp>").map(|x| x.1).unwrap_or("").trim();
    }
    const ADDED: [&str; 11] = [
        "<available_subagent_types>",
        "<dynamic_tools>",
        "<mcp_meta_tools>",
        "<mcp_server_catalog>",
        "<manually_attached_skills>",
        "<cursor_commands>",
        "<browser_context>",
        "<external_links>",
        "<image_files>",
        "<uploaded_documents>",
        "<system_reminder>",
    ];
    if ADDED.iter().any(|m| s.starts_with(m)) {
        return String::new();
    }
    s.to_string()
}

/// The time in a prompt's `<timestamp>Thursday, Nov 12, 2026, 7:12 AM (UTC+5:30)</timestamp>` tag, as unix
/// milliseconds. Zero if there is no tag or it is written some other way.
pub fn stamp(t: &str) -> i64 {
    fn parse(s: &str) -> Option<i64> {
        // Weekday, Mon D, YYYY, H:MM AM (UTC+H:MM)
        let mut parts = s.split(", ");
        let (_, md, year, rest) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        let (mon, day) = md.split_once(' ')?;
        const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
        let month = MONTHS.iter().position(|m| mon.to_ascii_lowercase().starts_with(m))? as i64 + 1;
        let (clock, zone) = rest.split_once(" (UTC").map(|(c, z)| (c, z.trim_end_matches(')'))).unwrap_or((rest, ""));
        let (hm, half) = clock.trim().split_once(' ').unwrap_or((clock.trim(), ""));
        let (h, m) = hm.split_once(':')?;
        let (mut h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
        match half.to_ascii_uppercase().as_str() {
            "PM" if h < 12 => h += 12,
            "AM" if h == 12 => h = 0,
            _ => {}
        }
        let offset = if zone.is_empty() {
            0
        } else {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            // A zone that does not start with a plain sign is not read, rather than cut inside a character.
            let body = zone.strip_prefix(['+', '-'])?;
            let (zh, zm) = body.split_once(':').unwrap_or((body, "0"));
            sign * (zh.parse::<i64>().ok()? * 60 + zm.parse::<i64>().ok()?)
        };
        let iso = format!("{:04}-{month:02}-{:02}T{h:02}:{m:02}:00", year.trim().parse::<i64>().ok()?, day.trim().parse::<i64>().ok()?);
        Some(parse_ts(&iso) - offset * 60_000)
    }
    let Some(a) = t.find("<timestamp>") else { return 0 };
    let Some(z) = t[a..].find("</timestamp>") else { return 0 };
    parse(t[a + 11..a + z].trim()).unwrap_or(0)
}

fn chat_line(v: &Value, st: &mut State, out: &mut Vec<Block>) {
    let role = v["role"].as_str().unwrap_or("");
    let Some(a) = v["message"]["content"].as_array() else { return };
    for b in a {
        match b["type"].as_str().unwrap_or("") {
            "text" => {
                let t = b["text"].as_str().unwrap_or("");
                let t = if role == "user" { user_text(t) } else { t.trim().to_string() };
                if !t.is_empty() {
                    chat::push(out, if role == "user" { B::User } else { B::Agent }, t);
                    if role == "user" {
                        out.last_mut().unwrap().ts = stamp(b["text"].as_str().unwrap_or(""));
                    }
                }
            }
            "tool_use" => chat::tool(st, out, b["name"].as_str().unwrap_or("tool"), &b["input"]),
            _ => {}
        }
    }
}

fn cursor_ops(b: &Value, path: &str) -> Vec<Op> {
    let i = &b["input"];
    match b["name"].as_str().unwrap_or("") {
        "Write" => vec![Op::Full { text: str_of(&i["contents"]), label: "Write" }],
        "StrReplace" => vec![Op::Edit {
            old: str_of(&i["old_string"]),
            new: str_of(&i["new_string"]),
            all: i["replace_all"] == true,
            orig: None,
            hunks: vec![],
        }],
        "Delete" => vec![Op::Delete],
        "ApplyPatch" => {
            let body = i.as_str().or(i["patch"].as_str()).unwrap_or("");
            patch_sections(body)
                .into_iter()
                .filter(|(_, p, _)| same_path(p, path))
                .map(|(k, _, h)| match k {
                    'A' => Op::Full { text: add_body(&h), label: "Create" },
                    'D' => Op::Delete,
                    _ => Op::Patch { hunks: parse_hunks(&h) },
                })
                .collect()
        }
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_prompt_and_its_time_out_of_the_wrapper() {
        let t = "<timestamp>Thursday, Nov 12, 2026, 7:12 AM (UTC+5:30)</timestamp>
<user_query>
fix the loader
</user_query>";
        assert_eq!(user_text(t), "fix the loader");
        assert_eq!(stamp(t), parse_ts("2026-11-12T01:42:00Z"));
        assert_eq!(stamp("<timestamp>Sunday, Jan 3, 2027, 12:05 PM (UTC-8)</timestamp>"), parse_ts("2027-01-03T20:05:00Z"));
        assert_eq!(stamp("no tag here"), 0);
        // A message that is only the timestamp, or only a list of tools Cursor added, has no prompt in it.
        assert_eq!(user_text("<timestamp>Thursday, Nov 12, 2026, 7:12 AM (UTC+5:30)</timestamp>"), "");
        assert_eq!(user_text("<dynamic_tools>a</dynamic_tools>"), "");
        assert_eq!(user_text("plain words"), "plain words");
    }

    #[test]
    fn the_workspace_is_the_folder_whose_name_flattens_to_the_store_folder() {
        assert_eq!(squash("d-work-tide-watch"), squash(r"D:\work\tide-watch"));
        assert_eq!(above(r"D:\a\b\c.py").collect::<Vec<_>>(), vec![r"D:\a\b", r"D:\a", "D:"]);
        assert_eq!(above("/home/me/x/c.py").collect::<Vec<_>>(), vec!["/home/me/x", "/home/me", "/home", ""]);
    }
}
