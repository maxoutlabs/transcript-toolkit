//! Command-line parsing, by hand: there are a dozen flags and no reason to pull in a library for them.

use std::collections::HashMap;

const COMMANDS: [&str; 16] = [
    "recent", "find", "show", "export", "continue", "file", "restore", "vault", "add", "remove", "skill", "install", "doctor", "demo",
    "help", "version",
];
const WITH_VALUE: [&str; 14] = ["max", "agent", "since", "in", "turn", "from", "budget", "v", "diff", "to", "dir", "shape", "chat", "out"];
const SWITCHES: [&str; 16] = [
    "all",
    "subagents",
    "raw",
    "help",
    "version",
    "brief",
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

/// How many words, besides options, a command takes.
fn max_words(cmd: &str) -> usize {
    match cmd {
        "find" | "help" | "" => usize::MAX,
        // The file, and for --diff the version to compare with.
        "file" => 2,
        "recent" | "install" | "doctor" | "version" => 0,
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
        while let Some(arg) = it.next() {
            let name = match arg.as_str() {
                "-h" | "-?" => "help".to_string(),
                "-V" => "version".to_string(),
                s if s.starts_with("--") && s.len() > 2 => s[2..].to_string(),
                _ => {
                    if !seen_word && COMMANDS.contains(&arg.as_str()) {
                        a.cmd = arg;
                    } else if !seen_word {
                        // Not a command: main reports it, with a hint.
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
        // A word a command does not take is a mistake, not something to ignore.
        if let Some(extra) = a.pos.get(max_words(&a.cmd)) {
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
    }
}
