//! Search over the conversation store: what was said and which tools were called, not what tools printed.
//! It reads a few megabytes instead of the raw logs, so it answers in milliseconds.

use crate::chat::B;
use crate::scan::{par, Session};
use crate::store::{Convo, Store};
use memchr::memmem;

/// Which messages a search looks at.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum In {
    /// Prompts, replies, tool-call lines, recaps and summaries.
    All,
    Prompts,
    Replies,
    /// The one-line records of tool calls: commands run, files edited.
    Tools,
}

pub struct Hit {
    pub session: usize,
    pub turn: u32,
    pub kind: B,
    pub ts: i64,
    pub superseded: bool,
    pub snippet: String,
    /// How many messages matched in this chat, of which only the best few are returned.
    pub of: usize,
    score: i32,
}

pub struct Found {
    /// Best matches first within each chat; chats newest first.
    pub hits: Vec<Hit>,
    pub chats: usize,
    /// Matching messages in all, before the per-chat and overall limits.
    pub total: usize,
    /// True when no single message held every word, so chats that hold them all across messages are shown.
    pub loose: bool,
}

/// Splits a query into lower-case terms. Text in double quotes stays together as one phrase.
pub fn terms(q: &str) -> Vec<String> {
    crate::search::terms(q)
}

fn wanted(kind: B, scope: In) -> bool {
    match scope {
        In::All => true,
        In::Prompts => kind == B::User,
        In::Replies => matches!(kind, B::Agent | B::Recap | B::Summary),
        In::Tools => kind == B::Tool,
    }
}

fn weight(kind: B) -> i32 {
    match kind {
        B::User => 40,
        B::Agent => 30,
        B::Recap | B::Summary => 20,
        B::Tool => 15,
        _ => 5,
    }
}

/// A window of text around the first place a term appears, on one line.
pub fn snippet(text: &str, lower: &str, terms: &[String], width: usize) -> String {
    let at = terms.iter().filter_map(|t| lower.find(t.as_str())).min().unwrap_or(0);
    // Lower-casing can change byte lengths for a few letters, so stay on character boundaries of `text`.
    let mut a = at.saturating_sub(width / 3).min(text.len());
    while !text.is_char_boundary(a) {
        a -= 1;
    }
    let mut z = (a + width).min(text.len());
    while !text.is_char_boundary(z) {
        z += 1;
    }
    let mut s = text[a..z].split_whitespace().collect::<Vec<_>>().join(" ");
    if a > 0 {
        s.insert_str(0, "...");
    }
    if z < text.len() {
        s.push_str("...");
    }
    s
}

fn search_one(si: usize, c: &Convo, terms: &[String], scope: In, since: i64) -> (Vec<Hit>, Vec<Hit>) {
    // One pass over the whole conversation rules most chats out without looking at single messages.
    let all = c.all_text().to_lowercase();
    if !terms.iter().all(|t| memmem::find(all.as_bytes(), t.as_bytes()).is_some()) {
        return (Vec::new(), Vec::new());
    }
    let (mut strict, mut loose) = (Vec::new(), Vec::new());
    for m in &c.msgs {
        if !wanted(m.kind, scope) || (since > 0 && m.ts > 0 && m.ts < since) {
            continue;
        }
        let text = c.text(m);
        let lower = text.to_lowercase();
        let got = terms.iter().filter(|t| lower.contains(t.as_str())).count();
        if got == 0 {
            continue;
        }
        let score = weight(m.kind) + got as i32 * 10 - if m.superseded() { 25 } else { 0 };
        let hit = Hit {
            session: si,
            turn: m.turn,
            kind: m.kind,
            ts: m.ts,
            superseded: m.superseded(),
            snippet: snippet(text, &lower, terms, 170),
            of: 0,
            score,
        };
        if got == terms.len() {
            strict.push(hit);
        } else {
            loose.push(hit);
        }
    }
    (strict, loose)
}

/// What to look for, where, and how much of it to return.
pub struct Query<'a> {
    /// Words; text in double quotes is one phrase.
    pub text: &'a str,
    pub scope: In,
    /// Leave out messages older than this, in unix milliseconds. Zero for no limit.
    pub since: i64,
    /// The best matches to keep from each chat.
    pub per_chat: usize,
    /// The chats to return, newest first.
    pub max_chats: usize,
}

/// Searches the chats in `picks` (indexes into `sessions`). Every term must appear in the same message;
/// if no message has them all, chats that hold them all between several messages are returned instead.
pub fn run(sessions: &[Session], store: &Store, picks: &[usize], q: &Query) -> Found {
    let (scope, since, per_chat, max_chats) = (q.scope, q.since, q.per_chat, q.max_chats);
    let t = terms(q.text);
    if t.is_empty() {
        return Found { hits: Vec::new(), chats: 0, total: 0, loose: false };
    }
    let found = par(picks.len(), |i| {
        let si = picks[i];
        let c = crate::store::convo(store, &sessions[si]);
        search_one(si, &c, &t, scope, since)
    });
    let any_strict = found.iter().any(|(s, _)| !s.is_empty());
    let mut per: Vec<Vec<Hit>> = found.into_iter().map(|(s, l)| if any_strict { s } else { l }).filter(|h| !h.is_empty()).collect();
    let recency = |si: usize| {
        let s = &sessions[si];
        if s.ended > 0 {
            s.ended
        } else {
            s.mtime
        }
    };
    crate::sort::by_key(&mut per, |h| std::cmp::Reverse(recency(h[0].session)));
    let chats = per.len();
    let total = per.iter().map(Vec::len).sum();
    let mut hits = Vec::new();
    for mut h in per.into_iter().take(max_chats) {
        // Best first, and for equal scores the later message: it is more likely to hold the outcome.
        crate::sort::by_key(&mut h, |x| (std::cmp::Reverse(x.score), std::cmp::Reverse(x.turn)));
        let of = h.len();
        h.truncate(per_chat);
        h.iter_mut().for_each(|x| x.of = of);
        crate::sort::by_key(&mut h, |x| x.turn);
        hits.extend(h);
    }
    Found { hits, chats, total, loose: !any_strict }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Block;

    fn convo(parts: &[(B, &str)]) -> Convo {
        let blocks: Vec<Block> = parts
            .iter()
            .map(|(k, t)| Block { kind: *k, text: t.to_string(), off: 0, ts: 0, flags: 0, call: crate::chat::NO_CALL })
            .collect();
        Convo::from_blocks(&blocks)
    }

    #[test]
    fn every_term_in_one_message_beats_terms_spread_out() {
        let c = convo(&[
            (B::User, "add a CSV export"),
            (B::Agent, "The export writes CSV with a header row."),
            (B::Tool, "Bash: pytest -k export"),
        ]);
        let t = terms("csv export");
        let (strict, loose) = search_one(0, &c, &t, In::All, 0);
        assert_eq!(strict.len(), 2);
        assert_eq!(loose.len(), 1);
        assert_eq!(strict[0].turn, 1);
        let (strict, _) = search_one(0, &c, &terms("pytest"), In::Tools, 0);
        assert_eq!(strict.len(), 1);
        let (strict, _) = search_one(0, &c, &terms("pytest"), In::Prompts, 0);
        assert!(strict.is_empty());
    }

    #[test]
    fn snippets_stay_on_one_line_and_mark_what_was_left_out() {
        let text = format!("{}\nthe needle is here\n{}", "x ".repeat(200), "y ".repeat(200));
        let s = snippet(&text, &text.to_lowercase(), &terms("needle"), 60);
        assert!(s.starts_with("...") && s.ends_with("...") && s.contains("needle") && !s.contains('\n'));
    }
}
