//! `ttk skill`: teaches coding agents to use ttk. `ttk install`: puts ttk where they can find it.
//!
//! A skill is one Markdown file in a folder the agent reads. Its description is all the agent sees until
//! the skill is needed, so it costs almost nothing to have installed. The file is the same for every agent.

use crate::args::Args;
use crate::{out, Done};
use std::fs;
use std::path::{Path, PathBuf};
use ttk_core::{agents, paths};

const NAME: &str = "recall";
const SKILL: &str = include_str!("../skills/recall/SKILL.md");
/// The last line of an installed copy. Only files that end with it are ever replaced or removed.
const MARK: &str = "<!-- Installed by Transcript Toolkit. Remove it with: ttk skill remove -->";

struct Target {
    /// Who reads skills from this folder.
    readers: &'static str,
    /// The agent's own folder. The skill is only installed when it exists.
    needs: Vec<PathBuf>,
    file: PathBuf,
}

fn targets() -> Vec<Target> {
    let home = paths::home();
    let claude = (agents::claude::AGENT.home)();
    vec![
        Target { readers: "Claude Code", file: claude.join("skills").join(NAME).join("SKILL.md"), needs: vec![claude] },
        // The shared Agent Skills folder, which each of these reads.
        Target {
            readers: "Codex, Cursor, Gemini CLI, Copilot CLI, Cline, Qwen Code and Pi",
            file: home.join(".agents").join("skills").join(NAME).join("SKILL.md"),
            needs: [".codex", ".cursor", ".gemini", ".copilot", ".cline", ".qwen", ".pi", ".agents"].iter().map(|d| home.join(d)).collect(),
        },
    ]
}

fn ours(file: &Path) -> bool {
    fs::read_to_string(file).is_ok_and(|t| t.trim_end().ends_with(MARK))
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "ttk.exe"
    } else {
        "ttk"
    }
}

/// Where a shell would find `ttk`, if anywhere.
fn on_path() -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe_name())).find(|p| p.is_file())
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn path_note() -> String {
    match on_path() {
        Some(p) => format!("Agents will run ttk from {}.", p.display()),
        None => "ttk is not on your PATH, so an agent's shell will not find it. Put it there: ttk install".to_string(),
    }
}

fn install_skill(force: bool) -> Done {
    let mut t = String::new();
    let mut wrote = 0;
    for tg in targets() {
        if !tg.needs.iter().any(|d| d.is_dir()) {
            continue;
        }
        if tg.file.exists() && !ours(&tg.file) && !force {
            t.push_str(&format!(
                "Left alone: {} already has a skill called `{NAME}` that ttk did not write. To replace it: ttk skill install --force\n",
                tg.file.display()
            ));
            continue;
        }
        let dir = tg.file.parent().unwrap();
        fs::create_dir_all(dir)
            .and_then(|_| fs::write(&tg.file, format!("{}\n{MARK}\n", SKILL.trim_end())))
            .map_err(|e| format!("Could not write {}: {e}", tg.file.display()))?;
        t.push_str(&format!("Installed for {}: {}\n", tg.readers, tg.file.display()));
        wrote += 1;
    }
    if wrote == 0 && t.is_empty() {
        out("No agent folder was found (~/.claude, ~/.codex, ~/.cursor, ~/.gemini, ~/.copilot, ~/.cline, ~/.qwen, ~/.pi or ~/.agents), so nothing was installed.\nTo see the skill and place it yourself: ttk skill print");
        return Ok(false);
    }
    t.push_str(&format!("\n{}\n", path_note()));
    if wrote > 0 {
        t.push_str("\nIn a new chat, ask in your own words (\"continue what we were doing yesterday\"), or type /recall.\nAgents see the skill's one-paragraph description; the rest is read only when it is used.");
    }
    out(&t);
    Ok(wrote > 0)
}

fn remove_skill() -> Done {
    let mut t = String::new();
    for tg in targets() {
        if !tg.file.exists() {
            continue;
        }
        if !ours(&tg.file) {
            t.push_str(&format!("Left alone: {} was not written by ttk.\n", tg.file.display()));
            continue;
        }
        fs::remove_file(&tg.file).map_err(|e| format!("Could not remove {}: {e}", tg.file.display()))?;
        // The folder is ours too, if nothing else was put in it.
        let _ = fs::remove_dir(tg.file.parent().unwrap());
        t.push_str(&format!("Removed {}\n", tg.file.display()));
    }
    out(if t.is_empty() { "The skill is not installed." } else { &t });
    Ok(true)
}

fn status() -> Done {
    let mut t = String::new();
    let mut any = false;
    for tg in targets() {
        let state = if ours(&tg.file) {
            any = true;
            let current = fs::read_to_string(&tg.file).is_ok_and(|x| x.trim_end().trim_end_matches(MARK).trim_end() == SKILL.trim_end());
            if current {
                "installed"
            } else {
                "installed, from another version of ttk (update it: ttk skill install)"
            }
        } else if tg.file.exists() {
            "a different skill with this name is there"
        } else if tg.needs.iter().any(|d| d.is_dir()) {
            "not installed"
        } else {
            "agent not found on this machine"
        };
        t.push_str(&format!("{:<17} {state}\n                  {}\n", tg.readers, tg.file.display()));
    }
    t.push_str(&format!("\n{}", path_note()));
    if !any {
        t.push_str("\nInstall it: ttk skill install");
    }
    out(&t);
    Ok(any)
}

pub fn run(args: &Args) -> Done {
    match args.pos.first().map(String::as_str).unwrap_or("status") {
        "install" => install_skill(args.has("force")),
        "remove" | "uninstall" => remove_skill(),
        "print" => {
            out(SKILL);
            Ok(true)
        }
        "status" => status(),
        other => Err(format!("Unknown `ttk skill {other}`. Use install, remove, print or status.")),
    }
}

/// Whether a file is a build of this program: it holds the line its help starts with.
fn is_ttk(p: &Path) -> bool {
    let Ok(bytes) = fs::read(p) else { return false };
    let mark = b"ttk: keep, search and reuse the chat logs";
    bytes.windows(mark.len()).any(|w| w == mark)
}

/// `ttk install`: copies this program into a folder on the PATH, so shells and agents can run `ttk`.
pub fn install(args: &Args) -> Done {
    let exe = std::env::current_exe().map_err(|e| format!("Could not find this program's own file: {e}"))?;
    let dir = match args.get("to") {
        Some(d) => PathBuf::from(d),
        // Where a copy already lives, or the folder Claude Code and many other tools install into.
        None => on_path()
            .filter(|p| !same_file(p, &exe))
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| paths::home().join(".local").join("bin")),
    };
    let target = dir.join(exe_name());
    if same_file(&target, &exe) {
        out(&format!("ttk is already installed at {}.", target.display()));
        return Ok(true);
    }
    // An older ttk is replaced; another program that happens to have the name is not.
    if target.exists() && !is_ttk(&target) {
        return Err(format!(
            "{} is another program called ttk, so it was left alone. Choose a folder: ttk install --to <folder>",
            target.display()
        ));
    }
    fs::create_dir_all(&dir)
        .and_then(|_| fs::copy(&exe, &target))
        .map_err(|e| format!("Could not copy ttk to {}: {e}", target.display()))?;
    let mut t = format!("Copied ttk {} to {}", env!("CARGO_PKG_VERSION"), target.display());
    let listed = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| same_file(&d, &dir)));
    if !listed {
        t.push_str(&format!("\n\n{} is not on your PATH yet. Add it, then open a new terminal:", dir.display()));
        if cfg!(windows) {
            t.push_str(&format!("\n  PowerShell:  [Environment]::SetEnvironmentVariable('Path', [Environment]::GetEnvironmentVariable('Path','User') + ';{}', 'User')", dir.display()));
        } else {
            // The file a login shell reads: zsh, the macOS default, does not read ~/.profile.
            let file = if cfg!(target_os = "macos") { "~/.zprofile" } else { "~/.profile" };
            t.push_str(&format!("\n  echo 'export PATH=\"{}:$PATH\"' >> {file}", dir.display()));
        }
    }
    out(&t);
    Ok(true)
}
