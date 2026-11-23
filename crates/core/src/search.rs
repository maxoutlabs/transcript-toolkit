//! Full-text search over every chat. Raw bytes are prefiltered first, so only logs that can match get parsed.

use crate::chat::{self, B};
use crate::scan::{par, Session};
use memchr::memmem;
use std::sync::atomic::{AtomicU32, Ordering};

pub struct Hit {
    pub session: u32,
    /// The matching block in the chat's full read, or `BY_TURN` when only the turn is known.
    pub block: u32,
    /// Which exchange the match is in, counting prompts from 1.
    pub turn: u32,
    pub kind: B,
    /// When the message was written, if the log says.
    pub ts: i64,
    pub flags: u8,
    pub snippet: String,
}

/// A match found in the conversation store knows its turn but not its place in the full read: it is the
/// prompt that starts that turn.
pub const BY_TURN: u32 = u32::MAX;

/// Where a match is among the blocks of its chat's full read.
pub fn locate(h: &Hit, blocks: &[chat::Block]) -> Option<u32> {
    if h.block != BY_TURN {
        return Some(h.block);
    }
    let n = h.turn.checked_sub(1)? as usize;
    blocks.iter().enumerate().filter(|(_, b)| b.kind == B::User).nth(n).map(|(i, _)| i as u32)
}

pub struct Results {
    pub hits: Vec<Hit>,
    pub chats: usize,
    pub capped: bool,
    pub millis: u128,
}

const MAX_HITS: usize = 5000;
const PER_CHAT: usize = 200;

/// Splits a query into lowercase terms. Text in double quotes stays together as one phrase.
pub fn terms(q: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = q.trim();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('"') {
            let end = r.find('"').unwrap_or(r.len());
            if !r[..end].trim().is_empty() {
                out.push(r[..end].to_lowercase());
            }
            rest = r.get(end + 1..).unwrap_or("").trim_start();
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            out.push(rest[..end].to_lowercase());
            rest = rest[end..].trim_start();
        }
    }
    out
}

fn snippet(text: &str, lower: &str, term: &str) -> String {
    let at = lower.find(term).unwrap_or(0);
    // Byte offsets in `lower` may drift from `text` for some non-ASCII letters, so stay on char boundaries.
    let mut a = at.saturating_sub(50).min(text.len());
    while !text.is_char_boundary(a) {
        a -= 1;
    }
    let mut z = (at + term.len() + 110).min(text.len());
    while !text.is_char_boundary(z) {
        z += 1;
    }
    let mut s: String = text[a..z].chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if a > 0 {
        s.insert_str(0, "...");
    }
    if z < text.len() {
        s.push_str("...");
    }
    s
}

/// Searches all chats, or with `only` the chats it marks. `gen` lets a newer search cancel this one.
pub fn run(sessions: &[Session], only: Option<&[bool]>, query: &str, tools: bool, gen: &AtomicU32, mine: u32) -> Option<Results> {
    let started = std::time::Instant::now();
    let t = terms(query);
    if t.is_empty() {
        return Some(Results { hits: Vec::new(), chats: 0, capped: false, millis: 0 });
    }
    // Terms with quotes, backslashes or non-ASCII may be escaped in the raw JSON, so they skip the prefilter.
    let raw: Vec<Vec<u8>> = t.iter().filter(|x| x.is_ascii() && !x.contains(['"', '\\'])).map(|x| x.as_bytes().to_vec()).collect();
    let per = par(sessions.len(), |i| {
        if gen.load(Ordering::Relaxed) != mine {
            return Vec::new();
        }
        if !wanted(only, i) {
            return Vec::new();
        }
        let s = &sessions[i];
        if !raw.is_empty() {
            let Ok(mut buf) = std::fs::read(&s.file) else { return Vec::new() };
            buf.make_ascii_lowercase();
            if !raw.iter().all(|r| memmem::find(&buf, r).is_some()) {
                return Vec::new();
            }
        }
        let mut hits = Vec::new();
        let mut turn = 0;
        for (bi, b) in chat::load(s).iter().enumerate() {
            turn += u32::from(b.kind == B::User);
            if b.kind == B::Detail && !tools {
                continue;
            }
            let lower = b.text.to_lowercase();
            if t.iter().all(|x| lower.contains(x.as_str())) {
                hits.push(Hit {
                    session: i as u32,
                    block: bi as u32,
                    turn,
                    kind: b.kind,
                    ts: b.ts,
                    flags: b.flags,
                    snippet: snippet(&b.text, &lower, &t[0]),
                });
                if hits.len() >= PER_CHAT {
                    break;
                }
            }
        }
        hits
    });
    if gen.load(Ordering::Relaxed) != mine {
        return None;
    }
    let mut order: Vec<usize> = (0..per.len()).filter(|&i| !per[i].is_empty()).collect();
    crate::sort::by_key(&mut order, |&i| std::cmp::Reverse(sessions[i].mtime));
    let chats = order.len();
    let mut hits = Vec::new();
    let mut capped = false;
    let mut per = per;
    for i in order {
        for h in std::mem::take(&mut per[i]) {
            if hits.len() >= MAX_HITS {
                capped = true;
                break;
            }
            hits.push(h);
        }
    }
    Some(Results { hits, chats, capped, millis: started.elapsed().as_millis() })
}

const MAX_PROMPTS: usize = 50_000;

fn wanted(only: Option<&[bool]>, i: usize) -> bool {
    only.is_none_or(|o| o.get(i).copied().unwrap_or(false))
}

/// Every prompt the user typed that holds all the words of `query`, or every prompt when it has none, newest
/// first, in all chats or with `only` the chats it marks. Reads the conversation store rather than the logs,
/// so it is quick over thousands of chats.
pub fn prompts(sessions: &[Session], only: Option<&[bool]>, query: &str, gen: &AtomicU32, mine: u32) -> Option<Results> {
    let started = std::time::Instant::now();
    let t = terms(query);
    let first = t.first().map(String::as_str).unwrap_or("");
    let store = crate::store::Store::open(sessions);
    if gen.load(Ordering::Relaxed) != mine {
        return None;
    }
    let per = par(sessions.len(), |i| {
        let s = &sessions[i];
        if s.sub || !wanted(only, i) {
            return Vec::new();
        }
        let c = crate::store::convo(&store, s);
        let mut hits = Vec::new();
        for m in c.msgs.iter().filter(|m| m.kind == B::User) {
            let text = c.text(m);
            let lower = text.to_lowercase();
            if t.iter().all(|x| lower.contains(x.as_str())) {
                let ts = if m.ts > 0 { m.ts } else { s.mtime };
                let snippet = snippet(text, &lower, first);
                hits.push(Hit { session: i as u32, block: BY_TURN, turn: m.turn, kind: B::User, ts, flags: m.flags, snippet });
            }
        }
        hits
    });
    if gen.load(Ordering::Relaxed) != mine {
        return None;
    }
    let chats = per.iter().filter(|h| !h.is_empty()).count();
    let mut hits: Vec<Hit> = per.into_iter().flatten().collect();
    crate::sort::by_key(&mut hits, |h| std::cmp::Reverse(h.ts));
    let capped = hits.len() > MAX_PROMPTS;
    hits.truncate(MAX_PROMPTS);
    Some(Results { hits, chats, capped, millis: started.elapsed().as_millis() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Block;

    /// Lists every prompt on this machine and checks each can be found in its chat's full read, the way the
    /// app's preview finds it. Prints numbers only: `cargo test --release every_prompt -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn every_prompt_on_this_machine_is_found_in_its_chat() {
        let cat = crate::scan::catalog(&[], &|_, _| {});
        let gen = AtomicU32::new(1);
        let all = prompts(&cat.sessions, None, "", &gen, 1).unwrap();
        let some = prompts(&cat.sessions, None, "test", &gen, 1).unwrap();
        println!(
            "{} prompts in {} chats in {} ms; {} with \"test\" in {} ms",
            all.hits.len(),
            all.chats,
            all.millis,
            some.hits.len(),
            some.millis
        );
        let (mut found, mut same, mut checked) = (0, 0, 0);
        for h in all.hits.iter().step_by((all.hits.len() / 400).max(1)) {
            let blocks = chat::load(&cat.sessions[h.session as usize]);
            checked += 1;
            if let Some(bi) = locate(h, &blocks) {
                found += 1;
                let full = &blocks[bi as usize].text;
                let start: String = h.snippet.trim_end_matches("...").chars().take(40).collect();
                if full.split_whitespace().collect::<Vec<_>>().join(" ").starts_with(start.trim()) {
                    same += 1;
                }
            }
        }
        println!("{checked} sampled: {found} located, {same} with the same text at the start");
    }

    #[test]
    fn a_prompt_from_the_store_is_found_by_its_turn() {
        let b = |kind: B| Block { kind, text: String::new(), off: 0, ts: 0, flags: 0, call: crate::chat::NO_CALL };
        let blocks = vec![b(B::Note), b(B::User), b(B::Agent), b(B::Tool), b(B::User), b(B::Agent)];
        let hit = |block: u32, turn: u32| Hit { session: 0, block, turn, kind: B::User, ts: 0, flags: 0, snippet: String::new() };
        assert_eq!(locate(&hit(BY_TURN, 1), &blocks), Some(1));
        assert_eq!(locate(&hit(BY_TURN, 2), &blocks), Some(4));
        assert_eq!(locate(&hit(BY_TURN, 3), &blocks), None);
        assert_eq!(locate(&hit(BY_TURN, 0), &blocks), None);
        assert_eq!(locate(&hit(5, 2), &blocks), Some(5));
    }

    #[test]
    fn quoted_phrases_stay_together() {
        assert_eq!(super::terms(r#"fix "the parser" Now"#), vec!["fix", "the parser", "now"]);
        assert_eq!(super::terms("  "), Vec::<String>::new());
    }
}
