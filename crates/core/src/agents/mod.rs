//! One module per coding agent. Each says where that agent keeps its transcripts and how to read them.
//!
//! To add an agent, copy the module that is closest to it, fill in the functions, and add it to `ALL`.
//! Nothing else in the code names a specific agent, apart from the few places that say so.

use crate::chat::{Block, State};
use crate::replay::Op;
use crate::scan::{Ev, Session};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub mod antigravity;
pub mod claude;
pub mod cline;
pub mod codex;
pub mod copilot;
pub mod cursor;
pub mod gemini;
pub mod pi;
pub mod qwen;
pub mod vscode;

pub struct Agent {
    /// Short stable id: the vault subfolder, and the name used in settings and on the command line.
    pub id: &'static str,
    /// Short name for list columns.
    pub name: &'static str,
    /// Full product name for sentences.
    pub product: &'static str,
    /// The folder this agent keeps its data in, honouring the agent's own environment override.
    pub home: fn() -> PathBuf,
    /// The folder under `home` that is shown to the user as the source.
    pub shown: fn(home: &Path) -> PathBuf,
    /// Lists every transcript under `home`.
    pub transcripts: fn(home: &Path, out: &mut Vec<PathBuf>),
    /// Lists files that transcripts refer to and the vault should keep too, such as saved tool output.
    pub side_files: fn(home: &Path, out: &mut Vec<PathBuf>),
    /// True if the first bytes of a file look like one of this agent's transcripts.
    pub sniff: fn(head: &[u8]) -> bool,
    /// The id the agent itself gives the session in this log file.
    pub session_id: fn(file: &Path) -> String,
    /// Fills in the title, working folder and file events of a session from its raw log.
    pub index: fn(buf: &[u8], s: &mut Session),
    /// Turns one parsed log line into chat blocks.
    pub chat_line: fn(v: &Value, st: &mut State, out: &mut Vec<Block>),
    /// Cheap test on the raw line: can it hold conversation? Lets a reader skip tool output without parsing it.
    pub talk_line: fn(line: &[u8]) -> bool,
    /// The file operations recorded in the log line that `ev` points at.
    pub ops: fn(line: &Value, ev: &Ev) -> Vec<Op>,
    /// The shell command that reopens this session in the agent, if it has one.
    pub resume: fn(s: &Session) -> Option<String>,
    /// For a log that is an edit history, where a later record can change or remove an earlier one: the
    /// records as they finally stand, each with the byte offset it was first written at. A record the
    /// history removed is kept, with `"_superseded": true`. None for logs that are read line by line.
    pub records: Option<Records>,
}

/// Settles a log that is an edit history: the records as they finally stand, each with its offset.
pub type Records = fn(buf: &[u8]) -> Vec<(u64, Value)>;

pub const CLAUDE: u8 = 0;
pub const CODEX: u8 = 1;
pub const CURSOR: u8 = 2;
pub const ANTIGRAVITY: u8 = 3;
pub const GEMINI: u8 = 4;
pub const COPILOT: u8 = 5;
pub const VSCODE: u8 = 6;
pub const CLINE: u8 = 7;
pub const ROO: u8 = 8;
pub const KILO: u8 = 9;
pub const QWEN: u8 = 10;
pub const PI: u8 = 11;

/// How many agents there are. The Windows app sizes its per-agent controls by it.
pub const COUNT: usize = 12;

pub static ALL: [&Agent; COUNT] = [
    &claude::AGENT,
    &codex::AGENT,
    &cursor::AGENT,
    &antigravity::AGENT,
    &gemini::AGENT,
    &copilot::AGENT,
    &vscode::AGENT,
    &cline::CLINE,
    &cline::ROO,
    &cline::KILO,
    &qwen::AGENT,
    &pi::AGENT,
];

/// Order in which agents are tried when a file of unknown origin is added. Strictest test first: Gemini CLI's,
/// Copilot CLI's and Qwen Code's logs also have a `sessionId`, which is all Claude Code's test looks for.
const SNIFF_ORDER: [u8; COUNT] = [CODEX, GEMINI, COPILOT, VSCODE, CLINE, ROO, KILO, QWEN, PI, CLAUDE, ANTIGRAVITY, CURSOR];

pub fn count() -> usize {
    ALL.len()
}

pub fn get(i: u8) -> &'static Agent {
    ALL[(i as usize).min(ALL.len() - 1)]
}

pub fn by_id(id: &str) -> Option<u8> {
    ALL.iter().position(|a| a.id.eq_ignore_ascii_case(id) || a.name.eq_ignore_ascii_case(id)).map(|i| i as u8)
}

pub fn sniff(buf: &[u8]) -> Option<u8> {
    let head = &buf[..buf.len().min(65536)];
    SNIFF_ORDER.iter().copied().find(|&a| (get(a).sniff)(head))
}

/// The longest short name, for lining up columns.
pub fn name_width() -> usize {
    ALL.iter().map(|a| a.name.len()).max().unwrap_or(0)
}

/// Whether a log is a subagent's: it sits in a folder called `subagents`. Not merely a path that has the word
/// somewhere in it, such as a project called `subagents-lab`.
pub fn in_subagents_folder(file: &str) -> bool {
    Path::new(file).parent().and_then(Path::file_name).is_some_and(|n| n == "subagents")
}

/// The file name without its extension: the session id for most agents.
pub fn stem_id(file: &Path) -> String {
    file.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default()
}

/// The file name without its extension: the session id for most agents.
pub fn stem(s: &Session) -> String {
    stem_id(Path::new(&s.file))
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_agent_has_a_distinct_id_and_name() {
        let mut ids: Vec<&str> = super::ALL.iter().map(|a| a.id).collect();
        let mut names: Vec<&str> = super::ALL.iter().map(|a| a.name).collect();
        ids.sort_unstable();
        ids.dedup();
        names.sort_unstable();
        names.dedup();
        assert_eq!((ids.len(), names.len()), (super::COUNT, super::COUNT));
        let mut order: Vec<u8> = super::SNIFF_ORDER.to_vec();
        order.sort_unstable();
        assert_eq!(order, (0..super::COUNT as u8).collect::<Vec<_>>(), "every agent is in the sniff order once");
    }

    #[test]
    fn a_subagent_log_is_one_in_a_subagents_folder() {
        assert!(super::in_subagents_folder("/h/.claude/projects/p/abc/subagents/agent-1.jsonl"));
        assert!(!super::in_subagents_folder("/h/.claude/projects/-w-subagents-lab/abc.jsonl"));
        assert!(!super::in_subagents_folder("/home/subagents/.claude/projects/p/abc.jsonl"));
    }
}
