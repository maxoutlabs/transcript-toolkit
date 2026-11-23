//! Command-line parsing, by hand: there are a dozen flags and no reason to pull in a library for them.

use std::collections::HashMap;

const COMMANDS: [&str; 16] = [
    "recent", "find", "show", "export", "continue", "file", "restore", "vault", "add", "remove", "skill", "install", "doctor", "demo",
    "help", "version",
];
const WITH_VALUE: [&str; 14] = ["max", "agent", "since", "in", "turn", "from", "budget", "v", "diff", "to", "dir", "shape", "chat", "out"];
const SWITCHES: [&str; 15] = [
    "all",
    "subagents",
    "raw",
    "help",
    "version",
    "prompts",
    "full",
    "summary",
    "tools",
    "no-tools",
    "html",
    "deleted",
    "rebuild",
    "force",
    "quiet",
];

/// Whether a word is one of ttk's commands.
pub fn is_command(word: &str) -> bool {
    COMMANDS.contains(&word)
}

/// Options any command accepts.
const EVERYWHERE: [&str; 4] = ["help", "version", "dir", "raw"];

/// The options each command reads. One it does not read is reported, rather than silently doing nothing.
fn options_of(cmd: &str) -> &'static [&'static str] {
    // `agent`, `since` and `subagents` also choose among the chats that `current` and `last` are found in.
    match cmd {
        "recent" => &["all", "max", "agent", "since", "subagents"],
        "find" => &["in", "all", "chat", "max", "agent", "since", "subagents"],
        "show" => &["prompts", "from", "turn", "tools", "full", "summary", "budget", "agent", "since", "subagents"],
        "export" => &["out", "html", "tools", "no-tools", "agent", "since", "subagents"],
        "continue" => &["in", "budget", "agent", "since", "subagents"],
        "file" => &["deleted", "all", "max", "budget", "diff", "v"],
        "restore" => &["v", "to"],
        "vault" => &["quiet"],
        "skill" | "demo" => &["force"],
        "install" => &["to"],
        "doctor" => &["shape", "rebuild"],
        _ => &[],
    }
}

/// How many words, besides options, a command takes.
fn max_words(cmd: &str) -> usize {
    match cmd {
        "find" | "help" => usize::MAX,
        // The file, and for --diff the version to compare with.
        "file" => 2,
        "" | "recent" | "install" | "doctor" | "version" => 0,
        _ => 1,
    }
}

pub struct Args {
    /// The command word, or empty when there is none.
    pub cmd: String,
    /// Everything that is not the command or a flag, in order.
    pub pos: Vec<String>,
    flags: HashMap<String, String>,
}

impl Args {
    pub fn parse(argv: Vec<String>) -> Result<Args, String> {
        let mut a = Args { cmd: String::new(), pos: Vec::new(), flags: HashMap::new() };
        let mut it = argv.into_iter();
        let mut seen_word = false;
        // After `--`, everything is a word, even one that starts with a dash.
        let mut words_only = false;
        while let Some(arg) = it.next() {
            let name = match arg.as_str() {
                _ if words_only => {
                    if !seen_word {
                        a.cmd = arg;
                        seen_word = true;
                    } else if !arg.trim().is_empty() {
                        a.pos.push(arg);
                    }
                    continue;
                }
                "--" => {
                    words_only = true;
                    continue;
                }
                "-h" | "-?" => "help".to_string(),
                "-V" => "version".to_string(),
                // `--out=my notes.md` is an option; `"-- a phrase"` is a word.
                s if s.starts_with("--") && s.len() > 2 && !s[2..].split('=').next().unwrap_or("").contains(char::is_whitespace) => {
                    s[2..].to_string()
                }
                // `-x`: one dash where two were meant. A word with a space in it is a phrase, not an option.
                s if s.len() > 1 && s.starts_with('-') && !s.contains(char::is_whitespace) => {
                    return Err(format!("Unknown option {s}. Options start with two dashes, such as --all. See: ttk help"));
                }
                _ => {
                    if !seen_word && arg.trim().is_empty() {
                        // `ttk "" find x`: an empty word is no word, so the next one is the command.
                        continue;
                    } else if !seen_word {
                        // A word that is not a command is reported by main, with a hint.
                        a.cmd = arg;
                    } else if !arg.trim().is_empty() {
                        // An empty word, such as `ttk show ""`, counts as no word: the command says what it needs.
                        a.pos.push(arg);
                    }
                    seen_word = true;
                    continue;
                }
            };
            let (name, inline) = match name.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (name, None),
            };
            if WITH_VALUE.contains(&name.as_str()) {
                let v = inline.or_else(|| it.next()).filter(|v| !v.trim().is_empty());
                let v = v.ok_or_else(|| format!("--{name} needs a value. See: ttk help"))?;
                a.flags.insert(name, v);
            } else if SWITCHES.contains(&name.as_str()) {
                a.flags.insert(name, "1".to_string());
            } else if name == "json" {
                return Err("--json is not available yet. The plain output is stable enough to read line by line.".to_string());
            } else {
                return Err(format!("Unknown option --{name}. See: ttk help"));
            }
        }
        for n in ["max", "turn", "from", "budget", "v"] {
            if let Some(v) = a.flags.get(n) {
                if v.parse::<usize>().is_err() {
                    return Err(format!("--{n} needs a whole number, not `{v}`."));
                }
            }
        }
        if a.flags.get("max").is_some_and(|v| v.parse::<usize>() == Ok(0)) {
            return Err("--max needs a number of 1 or more. To list everything, give a large one.".to_string());
        }
        // An option a command does not read, too. `help` and `version` ignore everything.
        if a.cmd.is_empty() || (is_command(&a.cmd) && a.cmd != "help" && a.cmd != "version") {
            let mut unused: Vec<&String> =
                a.flags.keys().filter(|f| !EVERYWHERE.contains(&f.as_str()) && !options_of(&a.cmd).contains(&f.as_str())).collect();
            unused.sort();
            if let Some(f) = unused.first() {
                let restore = "To write a version of a file somewhere: ttk restore <path> --v N --to <file>";
                if f.as_str() == "out" {
                    return Err(format!("--out works with `ttk export`. {restore}"));
                }
                if f.as_str() == "to" && a.cmd == "file" {
                    return Err(format!("`ttk file` only shows versions; it never writes. {restore}"));
                }
                let what = if a.cmd.is_empty() { "`ttk` on its own".to_string() } else { format!("`ttk {}`", a.cmd) };
                return Err(format!("{what} does not use --{f}. See: ttk help"));
            }
        }
        if a.cmd == "file" && a.pos.len() == 2 && !a.flags.contains_key("diff") {
            return Err(format!(
                "`ttk file` takes one path, not `{}` as well. To compare two versions: ttk file <path> --diff A B",
                a.pos[1]
            ));
        }
        // A word a command does not take is a mistake, not something to ignore. A command that does not exist
        // is reported by main, with all its words.
        if let Some(extra) = a.pos.get(max_words(&a.cmd)).filter(|_| is_command(&a.cmd) || a.cmd.is_empty()) {
            return Err(match a.cmd.as_str() {
                "recent" => format!("`ttk recent` takes no words. To search past chats: ttk find {}", a.pos.join(" ")),
                cmd => format!("`ttk {cmd}` does not take `{extra}`. See: ttk help"),
            });
        }
        Ok(a)
    }

    pub fn has(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }

    pub fn num(&self, name: &str) -> Option<usize> {
        self.get(name).and_then(|v| v.parse().ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Result<Args, String> {
        Args::parse(s.split_whitespace().map(str::to_string).collect())
    }

    #[test]
    fn reads_commands_words_and_flags_in_any_order() {
        let a = parse("find csv export --all --max 3 --in=prompts").unwrap();
        assert_eq!((a.cmd.as_str(), a.pos.join(" ")), ("find", "csv export".to_string()));
        assert!(a.has("all") && a.num("max") == Some(3) && a.get("in") == Some("prompts"));
        let a = parse("--all recent").unwrap();
        assert_eq!(a.cmd, "recent");
        assert_eq!(parse("").unwrap().cmd, "");
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(parse("recent --bogus").is_err());
        assert!(parse("show x --turn two").is_err());
        assert!(parse("recent --max").is_err());
    }

    #[test]
    fn empty_words_and_values_and_extra_words_are_caught() {
        assert!(parse("show").is_ok_and(|a| a.pos.is_empty()));
        let a = Args::parse(vec!["show".into(), "".into()]).unwrap();
        assert!(a.pos.is_empty(), "an empty word counts as none");
        assert!(Args::parse(vec!["export".into(), "x".into(), "--out".into(), " ".into()]).is_err());
        assert!(parse("recent --max 0").is_err());
        assert!(parse("recent --max 1").is_ok());
        assert!(parse("recent extra words").err().is_some_and(|e| e.contains("ttk find extra words")));
        assert!(parse("show 3a9e 3a9e").is_err());
        assert!(parse("file report.py 2 --diff 1").is_ok());
        assert!(parse("find many words are fine").is_ok());
        assert!(parse("file report.py 2").err().is_some_and(|e| e.contains("--diff A B")), "a second path needs --diff");
    }

    #[test]
    fn options_and_words_are_told_apart() {
        let v = |w: &[&str]| Args::parse(w.iter().map(|s| s.to_string()).collect());
        assert!(v(&["find", "-x"]).err().is_some_and(|e| e.contains("two dashes")), "one dash is a slip, not a word");
        assert!(v(&["find", "-- not an option"]).is_ok_and(|a| a.pos == ["-- not an option"]), "a phrase is a word");
        assert!(v(&["find", "--", "-x", "--all"]).is_ok_and(|a| a.pos == ["-x", "--all"] && !a.has("all")), "after -- only words");
        assert!(v(&["", "find", "x"]).is_ok_and(|a| a.cmd == "find" && a.pos == ["x"]), "an empty first word is no word");
        assert!(v(&["frobnicate", "a", "b", "c"]).is_ok_and(|a| a.cmd == "frobnicate"), "main reports an unknown command");
        assert!(parse("recent --brief").is_err(), "an option no command reads is unknown");
    }

    #[test]
    fn an_option_a_command_does_not_read_is_reported() {
        assert!(parse("recent --turn 3").err().is_some_and(|e| e.contains("`ttk recent` does not use --turn")));
        assert!(parse("--agent codex").err().is_some_and(|e| e.contains("`ttk` on its own")));
        assert!(parse("file a.py --to b.py").err().is_some_and(|e| e.contains("ttk restore")));
        assert!(parse("recent --out x.md").err().is_some_and(|e| e.contains("works with `ttk export`")));
        assert!(parse("show 3a9e --turn 2 --tools --raw --dir x").is_ok());
        assert!(parse("help --all").is_ok());
        let spaced = Args::parse(vec!["export".into(), "x".into(), "--out=my notes.md".into()]).unwrap();
        assert_eq!(spaced.get("out"), Some("my notes.md"));
    }
}
