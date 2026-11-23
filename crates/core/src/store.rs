//! The conversation store: for every session, only what was said.
//!
//! A raw transcript is mostly tool output and bookkeeping; the prompts and replies are a small part of it.
//! This cache keeps that small part (prompts, replies, one line per tool call, recaps, compaction
//! summaries) so listing, searching and summarising chats never has to read the raw logs.
//!
//! It is a cache and nothing more: it is rebuilt from the logs, an entry is dropped when its log is gone, and
//! deleting the folder loses nothing. Sessions are spread over a fixed number of small files so that a chat
//! in progress only rewrites the one file it lives in.

use crate::chat::{Block, B, CUT, QUEUED, SHORTENED, SUPERSEDED};
use crate::paths::data_dir;
use crate::scan::{par, Session};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

const SHARDS: usize = 64;
const MAGIC: &[u8; 4] = b"TTX1";
/// Longest text kept for one message. Longer ones (a pasted log, say) are cut and flagged; the raw log has the rest.
const MAX_TEXT: usize = 32 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Msg {
    pub kind: B,
    pub flags: u8,
    /// Which exchange this belongs to. Turn N starts at the Nth prompt; anything before the first is turn 0.
    pub turn: u32,
    pub ts: i64,
    /// Byte offset of the log line it came from.
    pub off: u64,
    start: u32,
    end: u32,
}

impl Msg {
    pub fn superseded(&self) -> bool {
        self.flags & SUPERSEDED != 0
    }
    pub fn queued(&self) -> bool {
        self.flags & QUEUED != 0
    }
    pub fn cut(&self) -> bool {
        self.flags & CUT != 0
    }
    /// The agent's own log keeps only the start of this message.
    pub fn shortened(&self) -> bool {
        self.flags & SHORTENED != 0
    }
}

/// One session's conversation: the messages in order, and their text in one buffer.
#[derive(Clone, Default)]
pub struct Convo {
    pub msgs: Vec<Msg>,
    text: String,
}

/// What a session's conversation adds up to. Kept in the session index so lists need not open the store.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Stats {
    pub prompts: u32,
    pub rewound: u32,
    pub compactions: u32,
    pub tools: u32,
    pub started: i64,
    pub ended: i64,
    pub last_prompt: String,
    pub talk: u64,
}

fn cut_at(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut z = max;
    while !s.is_char_boundary(z) {
        z -= 1;
    }
    &s[..z]
}

impl Convo {
    /// Keeps the conversational blocks and numbers the turns. Tool detail and reasoning are not stored.
    pub fn from_blocks(blocks: &[Block]) -> Convo {
        let mut c = Convo::default();
        let mut turn = 0u32;
        for b in blocks {
            if matches!(b.kind, B::Detail | B::Think) {
                continue;
            }
            if b.kind == B::User {
                turn += 1;
            }
            let t = cut_at(&b.text, MAX_TEXT);
            let start = c.text.len() as u32;
            c.text.push_str(t);
            let flags = b.flags | if t.len() < b.text.len() { CUT } else { 0 };
            c.msgs.push(Msg { kind: b.kind, flags, turn, ts: b.ts, off: b.off, start, end: c.text.len() as u32 });
        }
        c
    }

    pub fn text(&self, m: &Msg) -> &str {
        &self.text[m.start as usize..m.end as usize]
    }

    /// All the text end to end, for a quick "can this session match at all" test.
    pub fn all_text(&self) -> &str {
        &self.text
    }

    pub fn turns(&self) -> u32 {
        self.msgs.last().map(|m| m.turn).unwrap_or(0)
    }

    pub fn stats(&self) -> Stats {
        let mut s = Stats::default();
        for m in &self.msgs {
            if m.ts > 0 {
                if s.started == 0 || m.ts < s.started {
                    s.started = m.ts;
                }
                s.ended = s.ended.max(m.ts);
            }
            match m.kind {
                B::User if m.superseded() => s.rewound += 1,
                B::User => {
                    s.prompts += 1;
                    s.last_prompt = cut_at(self.text(m).trim(), 240).to_string();
                }
                B::Compact => s.compactions += 1,
                B::Tool => s.tools += 1,
                _ => {}
            }
            if matches!(m.kind, B::User | B::Agent) {
                s.talk += (m.end - m.start) as u64;
            }
        }
        s
    }
}

pub struct Entry {
    pub file: String,
    pub size: u64,
    pub mtime: i64,
    pub convo: Convo,
}

fn dir() -> PathBuf {
    data_dir().join("talk")
}

fn key(file: &str) -> String {
    file.to_lowercase()
}

/// A stable hash, so a session always lands in the same file whatever the Rust version.
fn shard_of(file: &str) -> usize {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key(file).bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (h % SHARDS as u64) as usize
}

fn shard_path(i: usize) -> PathBuf {
    dir().join(format!("{i:02}.bin"))
}

struct R<'a>(&'a [u8], usize);
impl R<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.0.get(self.1..self.1.checked_add(n)?)?;
        self.1 += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
    }
    fn s(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
}

fn parse_shard(raw: &[u8]) -> Option<Vec<Entry>> {
    let mut r = R(raw, 0);
    if r.take(4)? != MAGIC {
        return None;
    }
    let n = r.u32()?;
    // Counts are only trusted as far as the bytes left could hold, so a damaged file cannot ask for gigabytes.
    let mut out = Vec::with_capacity((n as usize).min(raw.len() / 32));
    for _ in 0..n {
        let (file, size, mtime) = (r.s()?, r.u64()?, r.u64()? as i64);
        let count = r.u32()?;
        let mut msgs = Vec::with_capacity((count as usize).min(raw.len() / 30));
        for _ in 0..count {
            let (kind, flags, turn, ts, off, start, end) =
                (B::from(r.u8()?)?, r.u8()?, r.u32()?, r.u64()? as i64, r.u64()?, r.u32()?, r.u32()?);
            msgs.push(Msg { kind, flags, turn, ts, off, start, end });
        }
        let text = r.s()?;
        // A damaged file must not be able to make `text()` slice out of range.
        if msgs.iter().any(|m| {
            m.start > m.end
                || m.end as usize > text.len()
                || !text.is_char_boundary(m.start as usize)
                || !text.is_char_boundary(m.end as usize)
        }) {
            return None;
        }
        out.push(Entry { file, size, mtime, convo: Convo { msgs, text } });
    }
    Some(out)
}

fn read_shard(i: usize) -> Vec<Entry> {
    fs::read(shard_path(i)).ok().and_then(|raw| parse_shard(&raw)).unwrap_or_default()
}

fn write_shard(i: usize, entries: &[Entry]) -> std::io::Result<()> {
    let mut o =
        Vec::with_capacity(entries.iter().map(|e| e.convo.text.len() + e.convo.msgs.len() * 30 + e.file.len() + 32).sum::<usize>() + 8);
    o.extend_from_slice(MAGIC);
    o.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for e in entries {
        o.extend_from_slice(&(e.file.len() as u32).to_le_bytes());
        o.extend_from_slice(e.file.as_bytes());
        o.extend_from_slice(&e.size.to_le_bytes());
        o.extend_from_slice(&(e.mtime as u64).to_le_bytes());
        o.extend_from_slice(&(e.convo.msgs.len() as u32).to_le_bytes());
        for m in &e.convo.msgs {
            o.push(m.kind as u8);
            o.push(m.flags);
            o.extend_from_slice(&m.turn.to_le_bytes());
            o.extend_from_slice(&(m.ts as u64).to_le_bytes());
            o.extend_from_slice(&m.off.to_le_bytes());
            o.extend_from_slice(&m.start.to_le_bytes());
            o.extend_from_slice(&m.end.to_le_bytes());
        }
        o.extend_from_slice(&(e.convo.text.len() as u32).to_le_bytes());
        o.extend_from_slice(e.convo.text.as_bytes());
    }
    let d = dir();
    fs::create_dir_all(&d)?;
    let tmp = d.join(format!("{i:02}.{}.tmp", std::process::id()));
    fs::write(&tmp, &o)?;
    fs::rename(&tmp, shard_path(i)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Puts freshly read conversations into the store and drops entries whose log no longer exists.
/// Only the files that hold a changed session are rewritten, unless `sweep` asks for all of them.
pub fn update(fresh: Vec<Entry>, live: &[Session], sweep: bool) {
    let live: HashSet<String> = live.iter().map(|s| key(&s.file)).collect();
    let mut by_shard: HashMap<usize, Vec<Entry>> = HashMap::new();
    for e in fresh {
        by_shard.entry(shard_of(&e.file)).or_default().push(e);
    }
    let touched: Vec<usize> = if sweep { (0..SHARDS).collect() } else { by_shard.keys().copied().collect() };
    let work: Vec<(usize, Vec<Entry>)> = touched.into_iter().map(|i| (i, by_shard.remove(&i).unwrap_or_default())).collect();
    let work = std::sync::Mutex::new(work.into_iter().map(Some).collect::<Vec<_>>());
    let n = work.lock().unwrap().len();
    par(n, |j| {
        let Some((i, new)) = work.lock().unwrap()[j].take() else { return };
        let replaced: HashSet<String> = new.iter().map(|e| key(&e.file)).collect();
        let old = read_shard(i);
        let before = old.len();
        let mut all: Vec<Entry> = old.into_iter().filter(|e| live.contains(&key(&e.file)) && !replaced.contains(&key(&e.file))).collect();
        if new.is_empty() && all.len() == before {
            return;
        }
        all.extend(new);
        let _ = write_shard(i, &all);
    });
}

/// The whole store in memory. About 1% of the size of the logs it was built from.
pub struct Store {
    shards: Vec<Vec<Entry>>,
    at: HashMap<String, (u16, u32)>,
}

impl Store {
    /// Opens the store for these sessions. Any that are missing (a damaged file, a write that lost a race)
    /// are read from their logs now and written back, so every session can be looked up afterwards.
    pub fn open(sessions: &[Session]) -> Store {
        let mut st = Store::load();
        let missing: Vec<usize> = (0..sessions.len()).filter(|&i| st.get(&sessions[i]).is_none()).collect();
        if !missing.is_empty() {
            let read = par(missing.len(), |j| {
                let s = &sessions[missing[j]];
                Entry { file: s.file.clone(), size: s.size, mtime: s.mtime, convo: read_log(s) }
            });
            update(read, sessions, false);
            st = Store::load();
        }
        st
    }

    fn load() -> Store {
        let shards = par(SHARDS, read_shard);
        let mut at = HashMap::new();
        for (i, sh) in shards.iter().enumerate() {
            for (j, e) in sh.iter().enumerate() {
                at.insert(key(&e.file), (i as u16, j as u32));
            }
        }
        Store { shards, at }
    }

    /// The stored conversation for a session, if the store has it for exactly this version of the log.
    pub fn get(&self, s: &Session) -> Option<&Convo> {
        let &(i, j) = self.at.get(&key(&s.file))?;
        let e = &self.shards[i as usize][j as usize];
        (e.size == s.size && e.mtime == s.mtime).then_some(&e.convo)
    }

    pub fn bytes(&self) -> u64 {
        self.shards.iter().flatten().map(|e| e.convo.text.len() as u64).sum()
    }
}

/// Reads one session's conversation straight from its log. The fallback when the store has no entry.
pub fn read_log(s: &Session) -> Convo {
    match fs::read(&s.file) {
        Ok(buf) => crate::guard::run(crate::guard::log_key(&s.file, s.size, s.mtime), || {
            Convo::from_blocks(&crate::chat::read(&buf, s.agent, true))
        })
        .unwrap_or_default(),
        Err(_) => Convo::default(),
    }
}

/// One session's conversation from the store, or from the log if the store does not have it.
pub fn convo<'a>(store: &'a Store, s: &Session) -> std::borrow::Cow<'a, Convo> {
    match store.get(s) {
        Some(c) => std::borrow::Cow::Borrowed(c),
        None => std::borrow::Cow::Owned(read_log(s)),
    }
}

/// One session's conversation, reading only the store file it lives in. Falls back to the log itself.
pub fn load_one(s: &Session) -> Convo {
    let k = key(&s.file);
    let hit = read_shard(shard_of(&s.file)).into_iter().find(|e| key(&e.file) == k && e.size == s.size && e.mtime == s.mtime);
    hit.map(|e| e.convo).unwrap_or_else(|| read_log(s))
}

/// Deletes the store. It is rebuilt on the next scan.
pub fn clear() {
    let _ = fs::remove_dir_all(dir());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_shard_with_huge_counts_reads_as_nothing() {
        let mut raw = MAGIC.to_vec();
        raw.extend_from_slice(&u32::MAX.to_le_bytes());
        raw.extend_from_slice(&[0xff; 64]);
        assert!(parse_shard(&raw).is_none());
    }
    use crate::chat;

    fn block(kind: B, text: &str, flags: u8) -> Block {
        Block { kind, text: text.to_string(), off: 7, ts: 1000, flags, call: crate::chat::NO_CALL }
    }

    #[test]
    fn turns_are_numbered_and_detail_is_left_out() {
        let blocks = vec![
            block(B::Note, "/model", 0),
            block(B::User, "first", SUPERSEDED),
            block(B::Agent, "reply one", SUPERSEDED),
            block(B::User, "second", 0),
            block(B::Think, "hidden", 0),
            block(B::Tool, "Bash: ls", 0),
            block(B::Detail, "lots of output", 0),
            block(B::Agent, "done", 0),
            block(B::Compact, chat::COMPACT_NOTE, 0),
        ];
        let c = Convo::from_blocks(&blocks);
        let got: Vec<(B, u32, &str)> = c.msgs.iter().map(|m| (m.kind, m.turn, c.text(m))).collect();
        assert_eq!(got[0], (B::Note, 0, "/model"));
        assert_eq!(got[1], (B::User, 1, "first"));
        assert_eq!(got[3], (B::User, 2, "second"));
        assert_eq!(got[4], (B::Tool, 2, "Bash: ls"));
        assert_eq!(got[5], (B::Agent, 2, "done"));
        assert_eq!(got.len(), 7);
        let s = c.stats();
        assert_eq!((s.prompts, s.rewound, s.compactions, s.tools), (1, 1, 1, 1));
        assert_eq!(s.last_prompt, "second");
        assert_eq!(s.talk, "first".len() as u64 + "reply one".len() as u64 + "second".len() as u64 + "done".len() as u64);
    }

    #[test]
    fn long_text_is_cut_on_a_character_boundary() {
        let long = "é".repeat(MAX_TEXT);
        let c = Convo::from_blocks(&[block(B::User, &long, 0)]);
        assert!(c.msgs[0].cut());
        assert!(c.text(&c.msgs[0]).len() <= MAX_TEXT);
        assert!(c.text(&c.msgs[0]).chars().all(|ch| ch == 'é'));
    }
}
