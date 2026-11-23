//! Handing a chat to a new session, in the same agent or another one.
//!
//! Resuming reloads a whole conversation into the agent's context. A handoff starts a fresh chat instead
//! and gives it a brief: a few thousand tokens that say what was asked, how each exchange ended and where
//! things stand. The brief is written to a file in the data folder and the new chat is pointed at it,
//! which works with any agent that can read a file, whether or not it knows about ttk.

use crate::agents;
use crate::brief::{self, View};
use crate::paths::data_dir;
use crate::project;
use crate::redact::Redactor;
use crate::scan::Session;
use crate::store;
use std::path::PathBuf;

pub struct Handoff {
    /// The brief, as written to `file`.
    pub brief: String,
    pub file: PathBuf,
    /// What to say to a new chat in any agent. It has no quotes or shell characters, apart from the path.
    pub prompt: String,
    /// The same request for an agent that has the recall skill: it reads the chat through ttk itself.
    pub skill_prompt: String,
}

/// The first eight characters of a session's id, as used in every listing.
pub fn short_id(s: &Session) -> String {
    s.id().chars().take(8).collect()
}

const ASK: &str = "Tell me in a few lines where that chat left off, then wait for my instructions. Do not change anything yet.";

/// Writes the brief of a chat to the data folder and words the prompt that points a new chat at it.
/// Secrets are always masked: the brief is about to be sent to a model.
pub fn prepare(s: &Session, budget: usize, ttk_available: bool) -> std::io::Result<Handoff> {
    let convo = store::load_one(s);
    // The id comes from a log (a file name, or a field inside it). It goes into a file name and into the
    // prompt given to a terminal, so only letters, digits, dashes and underscores are kept.
    let id: String = short_id(s).chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let red = Redactor::new();
    let scope = project::at(std::path::Path::new(&s.cwd));
    let clean = |t: &str| red.clean(t).0;
    let rel = |p: &str| scope.relative(p).to_string();
    let v = View { s, c: &convo, id: &id, clean: &clean, rel: &rel };
    let mut text = brief::brief(&v, budget);
    if !ttk_available {
        // Without ttk the follow-up commands in the brief would only mislead.
        if let Some(at) = text.rfind("\nMore: ttk show ") {
            text.truncate(at + 1);
        }
    }
    let dir = data_dir().join("handoff");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{id}.md"));
    std::fs::write(&file, &text)?;
    let mut prompt = format!(
        "Read the file {}. It is a brief of an earlier {} chat about the project in this folder. {ASK}",
        file.display(),
        agents::get(s.agent).product
    );
    if ttk_available {
        prompt.push_str(&format!(" To read more of that chat, run ttk show {id} --turn N."));
    }
    let skill_prompt = format!("/recall Continue chat {id}. {ASK}");
    Ok(Handoff { brief: text, file, prompt, skill_prompt })
}

/// Whether a command is safe to give a terminal as it is: letters, digits, spaces and `-_.` only. A resume
/// command holds a chat's id, which comes from a log, and a log can name its file anything.
pub fn plain_command(cmd: &str) -> bool {
    !cmd.trim().is_empty() && cmd.chars().all(|c| c.is_ascii_alphanumeric() || " -_.".contains(c))
}

/// The agents a chat can be handed to: (name for menus, program to start). `arguments` says how each is
/// started with the prompt, in an interactive session.
pub const TARGETS: [(&str, &str); 5] =
    [("Claude Code", "claude"), ("Codex", "codex"), ("Cursor", "cursor-agent"), ("Gemini CLI", "gemini"), ("Copilot CLI", "copilot")];

/// The agent a name given by the user means: its program or the first word of its name (`claude`, `cursor`,
/// `cursor-agent`), or the start of exactly one of those. Err lists the agents the start could mean.
pub fn target(want: &str) -> Result<(&'static str, &'static str), Vec<&'static str>> {
    let want = want.trim().to_lowercase();
    let keys = |(name, program): &(&'static str, &'static str)| {
        [program.to_string(), name.split(' ').next().unwrap_or(name).to_lowercase(), name.to_lowercase()]
    };
    if let Some(t) = TARGETS.iter().find(|t| keys(t).contains(&want)) {
        return Ok(*t);
    }
    let hits: Vec<&(&str, &str)> = TARGETS.iter().filter(|t| !want.is_empty() && keys(t).iter().any(|k| k.starts_with(&want))).collect();
    match hits.as_slice() {
        [one] => Ok(**one),
        _ => Err(hits.iter().map(|t| t.1).collect()),
    }
}

/// True if a shell would find `program` on the PATH.
pub fn on_path(program: &str) -> bool {
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat", ".ps1"] } else { &[""] };
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| exts.iter().any(|e| d.join(format!("{program}{e}")).is_file())))
}

/// Where Claude Code looks for the recall skill.
pub fn claude_skill_file() -> PathBuf {
    (agents::claude::AGENT.home)().join("skills").join("recall").join("SKILL.md")
}

/// The arguments that open `program` on this handoff without the user being asked for anything.
///
/// Claude Code asks before it reads a file outside the project. With the recall skill installed it does
/// not need the file at all; without it, the folder that holds the brief is added to what it may read.
pub fn arguments(program: &str, h: &Handoff) -> Vec<String> {
    let dir = h.file.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
    let prompt = h.prompt.clone();
    match program {
        "claude" if claude_skill_file().is_file() && on_path("ttk") => vec![h.skill_prompt.clone()],
        // These read only inside the folders they are given, and the brief is in the data folder. Gemini CLI
        // and Copilot CLI also need `-i` to open an interactive session with a prompt.
        "claude" => vec!["--add-dir".to_string(), dir, prompt],
        "gemini" => vec!["--include-directories".to_string(), dir, "-i".to_string(), prompt],
        "copilot" => vec!["--add-dir".to_string(), dir, "-i".to_string(), prompt],
        _ => vec![prompt],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_programs_on_the_path() {
        // Cargo itself is always on the PATH while the tests run.
        assert!(on_path("cargo"));
        assert!(!on_path("no-such-program-ttk-test"));
    }

    #[test]
    fn an_agent_is_named_exactly_or_by_a_start_that_fits_one() {
        assert_eq!(target("claude").map(|t| t.1), Ok("claude"));
        assert_eq!(target("Cursor").map(|t| t.1), Ok("cursor-agent"));
        assert_eq!(target("cursor-agent").map(|t| t.1), Ok("cursor-agent"));
        assert_eq!(target("gem").map(|t| t.1), Ok("gemini"));
        assert_eq!(target("copilot cli").map(|t| t.1), Ok("copilot"));
        assert_eq!(target("c"), Err(vec!["claude", "codex", "cursor-agent", "copilot"]), "a start that fits several");
        assert_eq!(target("co"), Err(vec!["codex", "copilot"]));
        assert_eq!(target("emacs"), Err(vec![]));
    }

    #[test]
    fn only_plain_commands_go_to_a_terminal() {
        assert!(plain_command("claude --resume 3a9e4d17-c8f2-4b6d-a1e3-7f5b2c8d6e33"));
        assert!(plain_command("pi --session a51c0e3f"));
        for bad in ["claude --resume x&calc", "codex resume a|b", "qwen --resume a;b", "x %PATH%", "a\"b", "", "  "] {
            assert!(!plain_command(bad), "{bad}");
        }
    }

    #[test]
    fn other_agents_get_the_plain_prompt() {
        let h = Handoff {
            brief: String::new(),
            file: PathBuf::from("/data/handoff/abc.md"),
            prompt: "Read the file.".into(),
            skill_prompt: "/recall x".into(),
        };
        assert_eq!(arguments("codex", &h), vec!["Read the file."]);
        assert_eq!(arguments("gemini", &h), vec!["--include-directories", "/data/handoff", "-i", "Read the file."]);
        assert_eq!(arguments("copilot", &h), vec!["--add-dir", "/data/handoff", "-i", "Read the file."]);
        let claude = arguments("claude", &h);
        assert!(claude == vec!["/recall x"] || claude == vec!["--add-dir", "/data/handoff", "Read the file."], "{claude:?}");
    }
}
