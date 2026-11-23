//! Turns a stored conversation into text that fits a budget.
//!
//! Nothing here calls a model. A brief is assembled from what the log already holds: the prompts as typed,
//! the last thing the agent said in each exchange, a tally of the tools it used, and the recaps and
//! compaction summaries the agent wrote itself. When the budget is tight, older exchanges shrink first.

use crate::agents;
use crate::chat::{Block, B, QUEUED, SHORTENED, SUPERSEDED};
use crate::scan::Session;
use crate::store::{Convo, Msg};
use crate::when;
use crate::words::{bytes, clip, commas, ends, head, line, plural, tidy, tokens};

/// The size of a brief when nothing else is asked for, in tokens: room for every prompt and how each
/// exchange ended in most chats, with detail left to `ttk show <id> --turn N`. `tools/brief_eval.py` measures
/// how much of a chat a brief keeps, on your own chats.
pub const DEFAULT_BUDGET: usize = 5000;

pub struct View<'a> {
    pub s: &'a Session,
    pub c: &'a Convo,
    /// The short id to print in follow-up commands.
    pub id: &'a str,
    /// Hides secrets, or passes text through.
    pub clean: &'a dyn Fn(&str) -> String,
    /// Writes a path relative to the project where it can.
    pub rel: &'a dyn Fn(&str) -> String,
}

/// One exchange: a prompt and everything up to the next prompt.
pub struct Turn<'a> {
    pub n: u32,
    pub msgs: &'a [Msg],
}

impl Turn<'_> {
    pub fn prompt(&self) -> Option<&Msg> {
        self.msgs.iter().find(|m| m.kind == B::User)
    }
    pub fn superseded(&self) -> bool {
        self.prompt().is_some_and(|m| m.superseded())
    }
    fn last_reply(&self) -> Option<&Msg> {
        self.msgs.iter().rev().find(|m| m.kind == B::Agent)
    }
}

pub fn turns(c: &Convo) -> Vec<Turn<'_>> {
    let mut out = Vec::new();
    let mut a = 0;
    for i in 1..=c.msgs.len() {
        if i == c.msgs.len() || c.msgs[i].turn != c.msgs[a].turn {
            out.push(Turn { n: c.msgs[a].turn, msgs: &c.msgs[a..i] });
            a = i;
        }
    }
    out
}

/// `14 tool calls: Bash 6, Edit 4, Read 3, 1 other`
fn tool_tally(v: &View, t: &Turn) -> String {
    let mut names: Vec<(String, u32)> = Vec::new();
    for m in t.msgs.iter().filter(|m| m.kind == B::Tool) {
        let name = v.c.text(m).split(':').next().unwrap_or("tool").trim().to_string();
        match names.iter_mut().find(|(n, _)| *n == name) {
            Some(e) => e.1 += 1,
            None => names.push((name, 1)),
        }
    }
    let total: u32 = names.iter().map(|x| x.1).sum();
    if total == 0 {
        return String::new();
    }
    crate::sort::by(&mut names, |a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let shown: Vec<String> = names.iter().take(4).map(|(n, c)| format!("{n} {c}")).collect();
    let rest: u32 = names.iter().skip(4).map(|x| x.1).sum();
    let mut s = format!("{}: {}", plural(total as u64, "tool call", "tool calls"), shown.join(", "));
    if rest > 0 {
        s.push_str(&format!(", {rest} other"));
    }
    s
}

fn flags_note(flags: u8) -> &'static str {
    if flags & SUPERSEDED != 0 {
        " (rewound: you went back and retyped, so the agent did not continue from this)"
    } else if flags & QUEUED != 0 {
        " (typed while the agent was working)"
    } else {
        ""
    }
}

fn dated(ts: i64) -> String {
    if ts > 0 {
        format!(", {}", when::stamp(ts))
    } else {
        String::new()
    }
}

/// What to add after a message that the agent's own log cut short. The rest of it is not on disk anywhere.
fn short_note(v: &View, flags: u8) -> String {
    if flags & SHORTENED != 0 {
        format!(" ...(cut short in {}'s own log)", agents::get(v.s.agent).product)
    } else {
        String::new()
    }
}

fn header(v: &View) -> String {
    let s = v.s;
    let place = if s.cwd.is_empty() { s.project.clone() } else { s.cwd.clone() };
    let span = if s.started > 0 && when::day(s.started) != when::day(s.ended) {
        format!("{} to {}", when::day(s.started), when::day(s.ended))
    } else {
        when::day(if s.ended > 0 { s.ended } else { s.mtime })
    };
    let mut counts = plural(s.prompts as u64, "prompt", "prompts");
    if s.rewound > 0 {
        counts.push_str(&format!(" (+{} rewound)", s.rewound));
    }
    if s.compactions > 0 {
        counts.push_str(&format!(", {}", plural(s.compactions as u64, "compaction", "compactions")));
    }
    let kind = if s.sub { " subagent" } else { "" };
    let place = if place.is_empty() { String::new() } else { format!(" | {}", (v.clean)(&place)) };
    format!(
        "# {}\n{}{kind}{place} | {span} | {counts} | log {} | id {}\n",
        (v.clean)(&s.title),
        agents::get(s.agent).product,
        bytes(s.size),
        v.id
    )
}

/// The files this chat changed, most-edited first, on one line.
fn files_line(v: &View) -> String {
    let mut paths: Vec<(&str, u32)> = Vec::new();
    for e in &v.s.evs {
        if crate::scan::scratch(&e.path.to_lowercase(), &v.s.cwd) {
            continue;
        }
        match paths.iter_mut().find(|(p, _)| p.eq_ignore_ascii_case(&e.path)) {
            Some(x) => x.1 += 1,
            None => paths.push((&e.path, 1)),
        }
    }
    if paths.is_empty() {
        return String::new();
    }
    crate::sort::by_key(&mut paths, |p| std::cmp::Reverse(p.1));
    let shown: Vec<String> = paths.iter().take(12).map(|(p, n)| if *n > 1 { format!("{} x{n}", (v.rel)(p)) } else { (v.rel)(p) }).collect();
    let more = if paths.len() > 12 { format!(" (+{} more)", paths.len() - 12) } else { String::new() };
    format!("Files it touched ({}): {}{more}\n", paths.len(), (v.clean)(&shown.join(", ")))
}

/// What the agent said on its way to the reply, one line each, within `room` characters. In a long turn
/// these lines are where it says what it found, what failed and what it tried next.
fn trail(v: &View, t: &Turn, room: usize) -> String {
    let last = t.msgs.iter().rposition(|m| m.kind == B::Agent);
    let mut lines: Vec<String> = Vec::new();
    let mut used = 0;
    // The latest lines first, so a tight budget keeps the ones nearest the outcome.
    for (i, m) in t.msgs.iter().enumerate().rev() {
        if m.kind != B::Agent || Some(i) == last {
            continue;
        }
        let l = line(&(v.clean)(v.c.text(m)), 190);
        if l.is_empty() {
            continue;
        }
        if used + l.len() + 3 > room {
            break;
        }
        used += l.len() + 3;
        lines.push(l);
    }
    if lines.is_empty() {
        return String::new();
    }
    lines.reverse();
    format!("- {}\n", lines.join("\n- "))
}

fn brief_turn(v: &View, t: &Turn, room: usize, trail_room: usize, out: &mut String) {
    let Some(p) = t.prompt() else { return };
    out.push_str(&format!("\n## Turn {}, you{}{}\n", t.n, dated(p.ts), flags_note(p.flags)));
    let prompt = head(&(v.clean)(v.c.text(p)), room * 45 / 100);
    out.push_str(&prompt);
    out.push_str(&short_note(v, p.flags));
    out.push('\n');
    let tally = tool_tally(v, t);
    let who = if tally.is_empty() { "Agent".to_string() } else { format!("Agent ({tally})") };
    let said = if trail_room > 0 { trail(v, t, trail_room) } else { String::new() };
    match t.last_reply() {
        Some(r) => {
            if said.is_empty() {
                out.push_str(&format!("{who}:\n"));
            } else {
                out.push_str(&format!("{who}, along the way:\n{said}Its reply:\n"));
            }
            out.push_str(&ends(&(v.clean)(v.c.text(r)), room.saturating_sub(prompt.len())));
            out.push_str(&short_note(v, r.flags));
            out.push('\n');
        }
        None if !tally.is_empty() => out.push_str(&format!("{who} wrote no reply.\n")),
        None => out.push_str("(no reply)\n"),
    }
    if t.msgs.iter().any(|m| m.kind == B::Compact) {
        out.push_str(&format!("\n-- Compacted here. The agent went on from its own summary: ttk show {} --summary\n", v.id));
    }
}

/// One pass over the turns. `trail_room` and `summary_room` are what a second pass may spend on the lines
/// the agent wrote mid-turn and on its last compaction summary. Returns the text and how many turns it shows.
fn render_brief(v: &View, live: &[&Turn], max: usize, trail_room: usize, summary_room: usize) -> (String, usize) {
    let mut out = header(v);
    // The budget covers what follows the header. The header is a few dozen tokens whatever the budget, and
    // leaving it out of the sums means a chat gets the same brief wherever its project folder is.
    let head_len = out.len();
    out.push_str(&files_line(v));
    let recap = v.c.msgs.iter().rev().find(|m| m.kind == B::Recap);
    let room = max.saturating_sub(out.len() - head_len + 260 + if recap.is_some() { 700 } else { 0 });
    let earlier = live.len() - 1;
    // Each turn costs about this much for its heading and the line that tallies the tools.
    const FRAME: usize = 130;
    // The last exchange says where things stand, so it gets the largest share.
    let last_room = if earlier == 0 { room } else { (room * 35 / 100).max(500) }.saturating_sub(FRAME);
    let each = room.saturating_sub(last_room + FRAME).checked_div(earlier).unwrap_or(0).saturating_sub(FRAME);
    // With too many exchanges to give each a useful share, keep the first and the most recent ones.
    let keep = if each >= 200 { earlier } else { (room.saturating_sub(last_room + FRAME) / (240 + FRAME)).max(2).min(earlier) };
    let each = if each >= 200 { each.min(3600) } else { 240 };
    let mut shown = 0;
    for (i, t) in live.iter().enumerate() {
        if i == earlier {
            brief_turn(v, t, last_room, trail_room, &mut out);
            shown += 1;
        } else if keep == earlier || i == 0 || i > earlier - keep {
            brief_turn(v, t, each, trail_room, &mut out);
            shown += 1;
        } else if i == 1 {
            let (a, z) = (live[1].n, live[earlier - keep].n);
            let which = if a == z { format!("turn {a} is") } else { format!("turns {a} to {z} are") };
            out.push_str(&format!("\n... {which} left out to fit. List every prompt: ttk show {} --prompts\n", v.id));
        }
    }
    if summary_room > 0 {
        if let Some(m) = v.c.msgs.iter().rev().find(|m| m.kind == B::Summary) {
            out.push_str(&format!(
                "\n## Summary the agent wrote when it was compacted, after turn {}\n{}\n",
                m.turn,
                ends(&(v.clean)(v.c.text(m)), summary_room)
            ));
        }
    }
    if let Some(r) = recap {
        out.push_str(&format!("\n## Recap the agent wrote{}\n{}\n", dated(r.ts), head(&(v.clean)(v.c.text(r)), 640)));
    }
    out.push_str(&format!("\nMore: ttk show {0} --turn N (one exchange in full) | --prompts | --full\n", v.id));
    (out, shown)
}

/// The whole chat in a few thousand tokens: every prompt, the outcome of each exchange, and where it ended.
pub fn brief(v: &View, budget: usize) -> String {
    let max = budget.max(400) * 4;
    let all = turns(v.c);
    let live: Vec<&Turn> = all.iter().filter(|t| t.n > 0 && !t.superseded()).collect();
    if live.is_empty() {
        return format!("{}{}\n(no prompts in this chat)\n", header(v), files_line(v));
    }
    // First the outline: each prompt and how its exchange ended. A chat rarely fills the budget with that,
    // so what is left over is spent on what the outline lacks: what the agent said mid-turn, and the
    // summary it wrote for itself at the last compaction.
    let (outline, shown) = render_brief(v, &live, max, 0, 0);
    let spare = max.saturating_sub(outline.len() - header(v).len());
    if spare < 600 {
        return outline;
    }
    let has_summary = v.c.msgs.iter().any(|m| m.kind == B::Summary);
    let summary_room = if has_summary { (spare * 35 / 100).min(3600) } else { 0 };
    let trail_room = ((spare - summary_room).saturating_sub(120) / shown.max(1)).min(2400);
    render_brief(v, &live, max, trail_room, summary_room).0
}

/// Every prompt the user typed, word for word.
/// The prompts as typed. When they do not all fit the budget, the first one, which usually sets the task,
/// and the latest ones are shown, and the rest are named. `from` starts at a turn and goes on in order.
pub fn prompts(v: &View, from: u32, budget: usize) -> String {
    let max = budget.max(400) * 4;
    let all: Vec<&Msg> = v.c.msgs.iter().filter(|m| m.kind == B::User).collect();
    let mut out = header(v);
    let Some(last) = all.last().map(|m| m.turn) else {
        out.push_str("\n(no prompts in this chat)\n");
        return out;
    };
    let ps: Vec<&Msg> = all.into_iter().filter(|m| m.turn >= from).collect();
    if ps.is_empty() {
        out.push_str(&format!("\nThis chat's prompts are in turns 1 to {last}.\n"));
        return out;
    }
    let total: usize = ps.iter().map(|m| v.c.text(m).len()).sum();
    let each = if total + ps.len() * 60 <= max { usize::MAX } else { (max / ps.len()).saturating_sub(60).max(240) };
    let parts: Vec<String> = ps
        .iter()
        .map(|m| {
            let t = (v.clean)(v.c.text(m));
            let mut p = format!("\n[{}]{}{}\n", m.turn, dated(m.ts).replacen(", ", " ", 1), flags_note(m.flags));
            p.push_str(&if each == usize::MAX { tidy(&t) } else { head(&t, each) });
            if m.cut() {
                p.push_str(" ...(longer in the log)");
            }
            p.push_str(&short_note(v, m.flags));
            p.push('\n');
            p
        })
        .collect();
    if parts.iter().map(String::len).sum::<usize>() <= max {
        parts.iter().for_each(|p| out.push_str(p));
        return out;
    }
    let tokens = commas(budget as u64);
    if from > 1 {
        // Paging forward: in order, as far as the budget reaches.
        let mut used = 0;
        for (p, m) in parts.iter().zip(&ps) {
            if used > 0 && used + p.len() > max {
                out.push_str(&format!(
                    "\nStopped before turn {} of {last} to stay within about {tokens} tokens. Go on: ttk show {} --prompts --from {}\n",
                    m.turn, v.id, m.turn
                ));
                return out;
            }
            used += p.len();
            out.push_str(p);
        }
        return out;
    }
    // The first prompt, then as many of the latest as fit after it.
    let mut room = max.saturating_sub(parts[0].len());
    let mut tail = 0;
    for p in parts[1..].iter().rev() {
        if p.len() > room {
            break;
        }
        room -= p.len();
        tail += 1;
    }
    let gap = &ps[1..ps.len() - tail];
    out.push_str(&parts[0]);
    if let (Some(a), Some(b)) = (gap.first(), gap.last()) {
        out.push_str(&format!(
            "\n[... {} left out, turns {} to {}, to stay within about {tokens} tokens. Read them: ttk show {} --prompts --from {}]\n",
            plural(gap.len() as u64, "prompt", "prompts"),
            a.turn,
            b.turn,
            v.id,
            a.turn
        ));
    }
    parts[ps.len() - tail..].iter().for_each(|p| out.push_str(p));
    out
}

/// One thing that happened in a turn, from the store or from the raw log.
struct Item {
    kind: B,
    flags: u8,
    ts: i64,
    text: String,
}

fn render_items(v: &View, items: &[Item], text_cap: usize, run_cap: usize, detail_cap: usize, out: &mut String) {
    let mut run = 0usize;
    let mut skipped = 0usize;
    let flush = |skipped: &mut usize, out: &mut String| {
        if *skipped > 0 {
            out.push_str(&format!("> ...{} more\n", plural(*skipped as u64, "tool call", "tool calls")));
            *skipped = 0;
        }
    };
    for it in items {
        if it.kind != B::Tool && it.kind != B::Detail {
            flush(&mut skipped, out);
            run = 0;
        }
        let text = (v.clean)(&it.text);
        match it.kind {
            B::User => out.push_str(&format!(
                "\n## You{}{}\n{}{}\n",
                dated(it.ts),
                flags_note(it.flags),
                head(&text, text_cap.saturating_mul(2)),
                short_note(v, it.flags)
            )),
            B::Agent => out.push_str(&format!("\n{}{}\n", ends(&text, text_cap), short_note(v, it.flags))),
            B::Tool => {
                run += 1;
                if run <= run_cap {
                    out.push_str(&format!("> {text}\n"));
                } else {
                    skipped += 1;
                }
            }
            B::Detail if run <= run_cap => {
                let d = clip(text.trim_end(), detail_cap);
                out.push_str("  | ");
                out.push_str(&d.replace('\n', "\n  | "));
                out.push('\n');
            }
            B::Detail | B::Think => {}
            B::Note => out.push_str(&format!("- {text}\n")),
            B::Compact => out.push_str(&format!("\n-- {text}\n")),
            B::Summary => out.push_str(&format!("\n## Summary the agent continued from\n{}\n", ends(&text, text_cap.saturating_mul(2)))),
            B::Recap => out.push_str(&format!("\n## Recap the agent wrote{}\n{}\n", dated(it.ts), head(&text, text_cap))),
        }
    }
    flush(&mut skipped, out);
}

fn items_of(v: &View, t: &Turn) -> Vec<Item> {
    t.msgs.iter().map(|m| Item { kind: m.kind, flags: m.flags, ts: m.ts, text: v.c.text(m).to_string() }).collect()
}

/// The blocks of turn `n` from a full read of the log, tool input and output included.
fn items_from_blocks(blocks: &[Block], n: u32) -> Vec<Item> {
    let mut turn = 0;
    let mut out = Vec::new();
    for b in blocks {
        if b.kind == B::User {
            turn += 1;
        }
        if turn == n && b.kind != B::Think {
            out.push(Item { kind: b.kind, flags: b.flags, ts: b.ts, text: b.text.clone() });
        }
    }
    out
}

/// One exchange in full. With `detail`, the blocks from a full read of the log, tool output is included.
pub fn turn(v: &View, n: u32, budget: usize, detail: Option<&[Block]>) -> Result<String, String> {
    let max = budget.max(400) * 4;
    let all = turns(v.c);
    let last = all.last().map(|t| t.n).unwrap_or(0);
    let Some(t) = all.iter().find(|t| t.n == n) else {
        return Err(format!("This chat has turns 1 to {last}. List them: ttk show {} --prompts", v.id));
    };
    let items = match detail {
        Some(blocks) => items_from_blocks(blocks, n),
        None => items_of(v, t),
    };
    let mut out = format!("{}Turn {n} of {last}\n", header(v));
    // First try everything; if that is too long, give each text an even share and fold long runs of tool calls.
    let mut body = String::new();
    render_items(v, &items, usize::MAX / 4, usize::MAX, 2400, &mut body);
    if body.len() > max {
        let texts = items.iter().filter(|i| matches!(i.kind, B::User | B::Agent | B::Summary)).count().max(1);
        body.clear();
        render_items(v, &items, (max * 7 / 10 / texts).max(500), 12, 600, &mut body);
        body.push_str(&format!("\nShortened to fit. For all of it: ttk show {} --turn {n} --budget 0\n", v.id));
    }
    out.push_str(&body);
    if detail.is_none() && t.msgs.iter().any(|m| m.kind == B::Tool) {
        out.push_str(&format!("\nTool output is left out. To include it: ttk show {} --turn {n} --tools\n", v.id));
    }
    Ok(out)
}

/// The conversation from turn `from` on, as far as the budget reaches.
pub fn full(v: &View, from: u32, budget: usize) -> String {
    let max = budget.max(400) * 4;
    let all = turns(v.c);
    let last = all.last().map(|t| t.n).unwrap_or(0);
    let mut out = header(v);
    let head_len = out.len();
    let mut shown = 0;
    for t in all.iter().filter(|t| t.n >= from) {
        let mut body = String::new();
        render_items(v, &items_of(v, t), 2400, 8, 0, &mut body);
        if shown > 0 && out.len() - head_len + body.len() > max {
            out.push_str(&format!(
                "\nStopped before turn {} of {last} to stay within about {} tokens. Go on: ttk show {} --full --from {}\n",
                t.n,
                commas(budget as u64),
                v.id,
                t.n
            ));
            return out;
        }
        if t.n > 0 {
            out.push_str(&format!("\n--- turn {} ---", t.n));
        }
        out.push_str(&body);
        shown += 1;
    }
    if shown == 0 {
        out.push_str(&format!("\nThis chat has turns 1 to {last}.\n"));
    }
    out
}

/// The summaries the agent wrote when its context was compacted.
pub fn summaries(v: &View, budget: usize) -> String {
    let max = budget.max(400) * 4;
    let sums: Vec<&Msg> = v.c.msgs.iter().filter(|m| m.kind == B::Summary).collect();
    let mut out = header(v);
    if sums.is_empty() {
        out.push_str(if v.s.compactions > 0 {
            "\nThis chat was compacted, but the log does not hold the summary text.\n"
        } else {
            "\nThis chat was never compacted.\n"
        });
        return out;
    }
    let each = max / sums.len();
    for m in sums {
        out.push_str(&format!("\n## Summary written after turn {}{}\n{}\n", m.turn, dated(m.ts), ends(&(v.clean)(v.c.text(m)), each)));
    }
    out
}

/// How many tokens a text is, roughly, for the line that tells the reader what they are about to spend.
pub fn cost(text: &str) -> usize {
    tokens(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(kind: B, text: &str, flags: u8) -> Block {
        Block { kind, text: text.to_string(), off: 0, ts: 0, flags, call: crate::chat::NO_CALL }
    }

    fn sample() -> (Session, Convo) {
        let blocks = vec![
            block(B::User, "add a csv export to the report command", 0),
            block(B::Tool, "Read: src/report.py", 0),
            block(B::Tool, "Edit: src/report.py", 0),
            block(B::Agent, "Reading the report code first.", 0),
            block(B::Tool, "Bash: pytest", 0),
            block(B::Agent, "The export is in and the tests pass.", 0),
            block(B::User, "use tabs", SUPERSEDED),
            block(B::Agent, "Switching to tabs.", SUPERSEDED),
            block(B::User, "use semicolons as the separator", 0),
            block(B::Agent, "Done: the separator is now a semicolon.", 0),
            block(B::Recap, "Export works; separator is a semicolon.", 0),
        ];
        let c = Convo::from_blocks(&blocks);
        let st = c.stats();
        let s = Session {
            title: "CSV export".into(),
            cwd: "/work/tidewatch".into(),
            prompts: st.prompts,
            rewound: st.rewound,
            size: 2048,
            ..Default::default()
        };
        (s, c)
    }

    fn view<'a>(s: &'a Session, c: &'a Convo) -> View<'a> {
        View { s, c, id: "abcd1234", clean: &|t| t.to_string(), rel: &|p| p.to_string() }
    }

    #[test]
    fn a_brief_has_each_live_prompt_and_its_outcome_but_not_rewound_turns() {
        let (s, c) = sample();
        let b = brief(&view(&s, &c), 3000);
        assert!(b.contains("# CSV export"));
        assert!(b.contains("2 prompts (+1 rewound)"));
        // There is budget to spare, so what the agent said on the way to its reply is included too.
        assert!(b.contains("## Turn 1, you\nadd a csv export to the report command\nAgent (3 tool calls: Bash 1, Edit 1, Read 1), along the way:\n- Reading the report code first.\nIts reply:\nThe export is in and the tests pass."));
        assert!(!b.contains("use tabs"));
        assert!(b.contains("## Turn 3, you\nuse semicolons as the separator\nAgent:\nDone: the separator is now a semicolon."));
        assert!(b.contains("## Recap the agent wrote\nExport works; separator is a semicolon."));
    }

    #[test]
    fn spare_budget_goes_to_the_last_compaction_summary() {
        let blocks = vec![
            block(B::User, "start the work", 0),
            block(B::Agent, "Started.", 0),
            block(B::Compact, "compacted", 0),
            block(B::Summary, "The user wants a parser. Decision: recursive descent, no generator.", 0),
            block(B::User, "carry on", 0),
            block(B::Agent, "Carried on.", 0),
        ];
        let c = Convo::from_blocks(&blocks);
        let s = Session { title: "parser".into(), prompts: 2, compactions: 1, ..Default::default() };
        let b = brief(&view(&s, &c), 3000);
        assert!(b.contains("## Summary the agent wrote when it was compacted, after turn 1\nThe user wants a parser. Decision: recursive descent, no generator."), "{b}");
        // With no room to spare, the outline alone is returned.
        assert!(!brief(&view(&s, &c), 100).contains("Decision: recursive descent") || brief(&view(&s, &c), 100).len() < 1700);
    }

    #[test]
    fn a_tight_budget_keeps_the_first_and_latest_turns() {
        let mut blocks = Vec::new();
        for i in 1..=60 {
            blocks.push(block(B::User, &format!("prompt number {i} {}", "word ".repeat(40)), 0));
            blocks.push(block(B::Agent, &format!("reply number {i} {}", "text ".repeat(80)), 0));
        }
        let c = Convo::from_blocks(&blocks);
        let s = Session { title: "long".into(), prompts: 60, ..Default::default() };
        let b = brief(&view(&s, &c), 1500);
        assert!(b.len() <= 1500 * 4 * 115 / 100, "{}", b.len());
        assert!(b.contains("prompt number 1 ") && b.contains("prompt number 60 ") && b.contains("are left out to fit"));
        assert!(!b.contains("prompt number 30 "));
    }

    #[test]
    fn prompts_and_turns_show_rewound_text_with_a_label() {
        let (s, c) = sample();
        let p = prompts(&view(&s, &c), 1, 3000);
        assert!(p.contains("[2] (rewound"));
        assert!(p.contains("use tabs"));
        let t = turn(&view(&s, &c), 1, 3000, None).unwrap();
        assert!(t.contains("Turn 1 of 3") && t.contains("> Read: src/report.py") && t.contains("Reading the report code first."));
        assert!(turn(&view(&s, &c), 9, 3000, None).is_err());
        let f = full(&view(&s, &c), 1, 3000);
        assert!(f.contains("--- turn 3 ---") && f.contains("Done: the separator"));
    }
}
