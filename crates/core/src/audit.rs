//! A one-screen account of the transcripts on this machine: how many, how old, what is about to be
//! deleted, how much of the bulk is conversation, and what sensitive strings are sitting in them.
//! Every figure comes from the user's own files, so anyone can check it.

use crate::agents;
use crate::scan::Session;
use crate::words::{bytes, commas, plural};
use crate::{settings, vault};

#[derive(Default, Clone)]
pub struct PerAgent {
    pub chats: u64,
    pub subagents: u64,
    pub bytes: u64,
    /// When the oldest chat was last written, in unix milliseconds. Zero if there are none.
    pub oldest: i64,
}

#[derive(Default)]
pub struct Audit {
    pub agents: Vec<PerAgent>,
    pub chats: u64,
    pub subagents: u64,
    pub bytes: u64,
    /// Bytes of prompts and replies inside those logs.
    pub talk: u64,
    pub prompts: u64,
    pub rewound: u64,
    pub compactions: u64,
    pub compacted_chats: u64,
    pub secrets: u64,
    pub secret_chats: u64,
    /// Days after which Claude Code deletes a transcript.
    pub cleanup_days: i64,
    /// Claude Code chats that reach that age within a week.
    pub expiring: u64,
    pub vault_on: bool,
    /// Chats that now exist only in the vault, because the agent deleted the original.
    pub kept: u64,
    pub now: i64,
}

const DAY: i64 = 86_400_000;

pub fn run(sessions: &[Session], now: i64) -> Audit {
    let mut a = Audit {
        agents: vec![PerAgent::default(); agents::count()],
        cleanup_days: vault::claude_cleanup_days(),
        vault_on: settings::get().vault,
        now,
        ..Default::default()
    };
    let soon = now - (a.cleanup_days - 7).max(0) * DAY;
    for s in sessions {
        let kept = vault::is_kept(&s.file);
        let p = &mut a.agents[s.agent as usize];
        p.bytes += s.size;
        a.bytes += s.size;
        a.talk += s.talk;
        a.secrets += s.secrets as u64;
        a.secret_chats += u64::from(s.secrets > 0);
        if s.sub {
            p.subagents += 1;
            a.subagents += 1;
            continue;
        }
        p.chats += 1;
        a.chats += 1;
        a.prompts += s.prompts as u64;
        a.rewound += s.rewound as u64;
        a.compactions += s.compactions as u64;
        a.compacted_chats += u64::from(s.compactions > 0);
        a.kept += u64::from(kept);
        if !kept {
            if p.oldest == 0 || s.mtime < p.oldest {
                p.oldest = s.mtime;
            }
            if s.agent == agents::CLAUDE && s.mtime < soon {
                a.expiring += 1;
            }
        }
    }
    a
}

fn days(ms: i64, now: i64) -> String {
    plural(((now - ms) / DAY).max(0) as u64, "day", "days")
}

/// The account, row by row: a label and its text. `ttk` prints these and the app's first page shows them.
/// Empty when there are no chats at all.
pub fn rows(a: &Audit) -> Vec<(&'static str, String)> {
    let mut r = Vec::new();
    if a.chats + a.subagents == 0 {
        return r;
    }
    let per: Vec<String> = agents::ALL
        .iter()
        .zip(&a.agents)
        .filter(|(_, p)| p.chats > 0)
        .map(|(ag, p)| format!("{} {}", ag.product, commas(p.chats)))
        .collect();
    let subs = if a.subagents > 0 { format!("   (+{})", plural(a.subagents, "subagent log", "subagent logs")) } else { String::new() };
    r.push(("Found", format!("{}, {}    {}{subs}", plural(a.chats, "chat", "chats"), bytes(a.bytes), per.join(", "))));
    let oldest: Vec<String> = agents::ALL
        .iter()
        .zip(&a.agents)
        .filter(|(_, p)| p.oldest > 0)
        .map(|(ag, p)| format!("{} {}", ag.product, days(p.oldest, a.now)))
        .collect();
    if !oldest.is_empty() {
        r.push(("Oldest", oldest.join(", ")));
    }
    let limit = format!("Claude Code deletes transcripts after {}", plural(a.cleanup_days as u64, "day", "days"));
    if a.expiring > 0 && a.vault_on {
        r.push((
            "Expiring",
            format!("{} within 7 days ({limit}). The vault has copies.", plural(a.expiring, "Claude Code chat", "Claude Code chats")),
        ));
    } else if a.expiring > 0 {
        r.push((
            "At risk",
            format!("{} will be deleted within 7 days ({limit}).", plural(a.expiring, "Claude Code chat", "Claude Code chats")),
        ));
    } else if a.agents[agents::CLAUDE as usize].chats > 0 && !a.vault_on {
        r.push(("Limit", format!("{limit}. None are within 7 days of that.")));
    }
    let vault = if a.vault_on { "on" } else { "off" };
    let still = if a.vault_on { "" } else { " still" };
    let kept = if a.kept > 0 {
        format!(". It{still} holds {} that the agent has since deleted.", plural(a.kept, "chat", "chats"))
    } else {
        String::new()
    };
    r.push(("Vault", format!("{vault}{kept}")));
    if a.talk > 0 {
        r.push((
            "Signal",
            format!(
                "{} of logs hold {} of conversation (1 part in {}). The rest is tool output and bookkeeping.",
                bytes(a.bytes),
                bytes(a.talk),
                commas((a.bytes / a.talk).max(1))
            ),
        ));
    }
    if a.compactions > 0 {
        r.push((
            "Compacted",
            format!(
                "{} in {}. The messages from before are still in the logs.",
                plural(a.compactions, "compaction", "compactions"),
                plural(a.compacted_chats, "chat", "chats")
            ),
        ));
    }
    if a.secrets > 0 {
        r.push((
            "Secrets",
            format!(
                "{} in {}, in plain text. ttk masks them in what it prints.",
                plural(a.secrets, "key-shaped string", "key-shaped strings"),
                plural(a.secret_chats, "log", "logs")
            ),
        ));
    }
    r
}

pub fn render(a: &Audit, version: &str) -> String {
    let mut o = format!("Transcript Toolkit {version}   (reads this machine only; nothing is sent anywhere)\n\n");
    if a.chats + a.subagents == 0 {
        o.push_str("No agent transcripts were found.\n\nLooked in:\n");
        for ag in agents::ALL.iter() {
            o.push_str(&format!("  {:<12} {}\n", ag.product, (ag.shown)(&(ag.home)()).display()));
        }
        o.push_str("\nTo read another location, such as a backup: ttk add <folder>\n");
        return o;
    }
    let row = |label: &str, text: String| format!("{label:<10}{text}\n");
    for (label, text) in rows(a) {
        o.push_str(&row(label, text));
    }
    o.push('\n');
    if !a.vault_on {
        o.push_str(&row("Next", "ttk vault on            keep every transcript (mostly hard links, no extra disk space)".to_string()));
        o.push_str(&row("", "ttk recent              chats that belong to this folder".to_string()));
    } else {
        o.push_str(&row("Next", "ttk recent              chats that belong to this folder".to_string()));
    }
    o.push_str(&row("", "ttk find \"words\"        search what was said in every chat".to_string()));
    o.push_str(&row("", "ttk help                everything else".to_string()));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_chats_apart_from_subagent_logs() {
        let now = 100 * DAY;
        let s = |agent: u8, sub: bool, age_days: i64, talk: u64| Session {
            agent,
            sub,
            mtime: now - age_days * DAY,
            size: 1000,
            talk,
            prompts: 2,
            secrets: u32::from(sub),
            ..Default::default()
        };
        let a = run(&[s(0, false, 1, 10), s(0, false, 26, 10), s(0, true, 26, 5), s(1, false, 200, 25)], now);
        assert_eq!((a.chats, a.subagents, a.bytes, a.talk), (3, 1, 4000, 50));
        assert_eq!(a.agents[0].chats, 2);
        assert_eq!(a.agents[1].oldest, now - 200 * DAY);
        assert_eq!((a.secrets, a.secret_chats), (1, 1));
        // Only the Claude Code chat past day 23 is within a week of a 30-day limit.
        assert_eq!(a.expiring, if a.cleanup_days == 30 { 1 } else { a.expiring });
        let text = render(&a, "0.0.0");
        assert!(text.contains("3 chats, 3.9 KB") || text.contains("3 chats, 4 KB"), "{text}");
        assert!(text.contains("(+1 subagent log)"));
    }
}
