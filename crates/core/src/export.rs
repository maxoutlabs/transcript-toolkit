//! A chat written out for people to read, share or keep: Markdown, or one HTML page that opens in any
//! browser with nothing beside it. The page fetches nothing (no scripts, fonts or images) and looks like
//! the app: a grey window around a black chat panel in the 16 colours of an old PC.
//!
//! Works from the full read of a log (`chat::load`), so tool output and reasoning can be included.

use crate::agents;
use crate::chat::{Block, B, QUEUED, SHORTENED, SUPERSEDED};
use crate::redact::Redactor;
use crate::scan::Session;
use crate::when;
use crate::words::{commas, plural, tokens};

/// How much of a chat to include.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    /// What was said: prompts, replies, notes, and the summaries written when the context was compacted.
    Talk,
    /// That, and one line for each tool call.
    Calls,
    /// Everything the log holds, with tool input and output and the agent's reasoning.
    All,
}

impl Level {
    pub const EACH: [Level; 3] = [Level::Talk, Level::Calls, Level::All];

    /// For menus and the line at the top of an export.
    pub fn describe(self) -> &'static str {
        match self {
            Level::Talk => "the conversation",
            Level::Calls => "the conversation and one line per tool call",
            Level::All => "everything in the log, with tool output and reasoning",
        }
    }

    fn shows(self, b: &Block) -> bool {
        match b.kind {
            B::Tool => self != Level::Talk,
            B::Detail | B::Think => self == Level::All,
            _ => true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Markdown,
    Html,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Markdown => "md",
            Format::Html => "html",
        }
    }
}

/// A finished export, and how many secrets were masked in it.
pub struct Export {
    pub text: String,
    pub hidden: usize,
}

impl Export {
    /// About how many tokens it is, for whoever pastes it into a model.
    pub fn tokens(&self) -> usize {
        tokens(self.text.len())
    }
}

/// One thing to write, in reading order. Both formats are written from the same list.
enum Item {
    /// A change of speaker. `you` is the user; a prompt's time and flags come with it.
    Head {
        you: bool,
        ts: i64,
        flags: u8,
    },
    Text {
        you: bool,
        text: String,
        flags: u8,
    },
    Call(String),
    Output(String),
    Thinking(String),
    Compacted(String),
    Summary(String),
    Recap(String),
    Note(String),
}

/// What the header says about the chat.
struct Meta {
    title: String,
    line: String,
    footer: String,
    product: &'static str,
    /// The chat's folder, taken off paths in the labels of folded blocks.
    cwd: String,
}

/// About how many tokens a Markdown export at this level would be, without writing it.
pub fn estimate(s: &Session, blocks: &[Block], level: Level) -> usize {
    // The header, and what Markdown adds around each kind of block: headings, list marks, fences, quotes.
    let around = |b: &Block| match b.kind {
        B::User => 40,
        B::Agent | B::Compact => 14,
        B::Detail => 12,
        B::Think | B::Recap => 24,
        B::Summary => 50,
        B::Tool | B::Note => 6,
    };
    // Tool lines lose the chat's folder from their paths.
    let len = |b: &Block| match b.kind {
        B::Tool if !s.cwd.is_empty() => b.text.len().saturating_sub(b.text.matches(s.cwd.as_str()).count() * (s.cwd.len() + 1)),
        _ => b.text.len(),
    };
    tokens(160 + blocks.iter().filter(|b| level.shows(b)).map(|b| len(b) + around(b)).sum::<usize>())
}

/// Writes a chat. `id` is the short id shown in its header; `red` masks secrets when given.
pub fn write(s: &Session, id: &str, blocks: &[Block], level: Level, format: Format, red: Option<&Redactor>, now: i64) -> Export {
    let mut hidden = 0;
    let mut clean = |t: &str| -> String {
        match red {
            Some(r) => {
                let (out, n) = r.clean(t);
                hidden += n;
                out
            }
            None => t.to_string(),
        }
    };
    let product = agents::get(s.agent).product;
    let place = clean(if s.cwd.is_empty() { &s.project } else { &s.cwd });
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
    let title = clean(if s.title.trim().is_empty() { "Untitled chat" } else { &s.title });
    let meta = Meta {
        title,
        line: [product, &place, &span, &counts, &format!("id {id}")].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" | "),
        footer: format!("Exported {} by Transcript Toolkit {}: {}.", when::day(now), env!("CARGO_PKG_VERSION"), level.describe()),
        product,
        cwd: s.cwd.clone(),
    };
    let mut items = Vec::new();
    let mut speaker: Option<bool> = None;
    for b in blocks.iter().filter(|b| level.shows(b)) {
        let you = b.kind == B::User;
        let talks = matches!(b.kind, B::User | B::Agent | B::Think | B::Tool | B::Detail);
        // A heading at each change of speaker, and at every prompt.
        if talks && (you || speaker != Some(false)) {
            items.push(Item::Head { you, ts: if you { b.ts } else { 0 }, flags: b.flags });
            speaker = Some(you);
        }
        let text = if b.kind == B::Tool { clean(&crate::chat::tool_line(&b.text, &s.cwd)) } else { clean(&b.text) };
        items.push(match b.kind {
            B::User | B::Agent => Item::Text { you, text, flags: b.flags },
            B::Tool => Item::Call(text),
            B::Detail => Item::Output(text),
            B::Think => Item::Thinking(text),
            B::Compact => Item::Compacted(text),
            B::Summary => Item::Summary(text),
            B::Recap => Item::Recap(text),
            B::Note => Item::Note(text),
        });
    }
    let text = match format {
        Format::Markdown => markdown(&meta, &items),
        Format::Html => html(&meta, &items),
    };
    Export { text, hidden }
}

const REWOUND: &str = "You went back and retyped this, so the agent did not continue from it.";
const QUEUED_NOTE: &str = "typed while the agent was working";

fn cut_note(product: &str) -> String {
    format!("...(cut short in {product}'s own log)")
}

// ---------------------------------------------------------------- Markdown

/// A fence longer than any run of backticks in the text, so the text cannot close it.
fn fence(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    "`".repeat((longest + 1).max(3))
}

fn quoted(label: &str, text: &str) -> String {
    let body: Vec<String> = text.trim_end().lines().map(|l| if l.trim().is_empty() { ">".to_string() } else { format!("> {l}") }).collect();
    format!("> **{label}**\n>\n{}\n\n", body.join("\n"))
}

fn markdown(m: &Meta, items: &[Item]) -> String {
    let mut o = format!("# {}\n\n{}\n\n*{}*\n\n", m.title, m.line, m.footer);
    let mut was_rewound = false;
    let mut listing = false;
    for it in items {
        let call = matches!(it, Item::Call(_));
        if listing && !call {
            o.push('\n');
        }
        listing = call;
        match it {
            Item::Head { you, ts, flags } => {
                let rewound = flags & SUPERSEDED != 0;
                let mut h = if *you { "You".to_string() } else { "Agent".to_string() };
                if *you && *ts > 0 {
                    h.push_str(&format!(", {}", when::stamp(*ts)));
                }
                if rewound {
                    h.push_str(" (rewound)");
                } else if *you && flags & QUEUED != 0 {
                    h.push_str(&format!(" ({QUEUED_NOTE})"));
                }
                o.push_str(&format!("## {h}\n\n"));
                if rewound && *you && !was_rewound {
                    o.push_str(&format!("*{REWOUND}*\n\n"));
                }
                was_rewound = rewound;
            }
            Item::Text { text, flags, .. } => {
                o.push_str(text.trim_end());
                if flags & SHORTENED != 0 {
                    o.push(' ');
                    o.push_str(&cut_note(m.product));
                }
                o.push_str("\n\n");
            }
            Item::Call(text) => {
                let f = if text.contains('`') { "`` " } else { "`" };
                let close = if f == "`` " { " ``" } else { "`" };
                o.push_str(&format!("- {f}{}{close}\n", text.replace('\n', " ")));
            }
            Item::Output(text) => {
                let f = fence(text);
                o.push_str(&format!("{f}\n{}\n{f}\n\n", text.trim_end()));
            }
            Item::Thinking(text) => o.push_str(&quoted("Thinking", text)),
            Item::Compacted(text) => o.push_str(&format!("---\n\n*{}*\n\n---\n\n", text.trim())),
            Item::Summary(text) => o.push_str(&quoted("Summary the agent continued from", text)),
            Item::Recap(text) => o.push_str(&quoted("Recap", text)),
            Item::Note(text) => o.push_str(&format!("*{}*\n\n", text.trim())),
        }
    }
    if listing {
        o.push('\n');
    }
    o
}

// ---------------------------------------------------------------- HTML

fn esc(t: &str) -> String {
    let mut o = String::with_capacity(t.len() + t.len() / 16);
    for c in t.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

/// Text with the lines inside code fences marked, so they show in a second colour.
fn with_code(t: &str) -> String {
    let mut o = String::new();
    let mut inside = false;
    for (i, line) in t.trim_end().split('\n').enumerate() {
        if i > 0 {
            o.push('\n');
        }
        let fence = line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~");
        if inside || fence {
            o.push_str(&format!("<span class=\"code\">{}</span>", esc(line)));
        } else {
            o.push_str(&esc(line));
        }
        if fence {
            inside = !inside;
        }
    }
    o
}

/// One line that fits, once the chat's folder is taken off its paths: shown as it is rather than folded.
fn short(t: &str, cwd: &str) -> bool {
    let t = t.trim();
    !t.contains('\n') && (t.chars().count() <= 90 || crate::chat::tool_line(t, cwd).chars().count() <= 90)
}

/// The first line of a long text, for the label of a folded block.
fn label_of(t: &str, cwd: &str) -> String {
    // Only the label's own lines lose the chat's folder: what is folded away can be long.
    let mut lines = t.lines().map(str::trim).filter(|l| !l.is_empty());
    let mut first = crate::chat::tool_line(lines.next().unwrap_or(""), cwd);
    // `content:` alone says little: the start of the value says more.
    if first.ends_with(':') && !first.contains(' ') {
        if let Some(next) = lines.next() {
            first = format!("{first} {}", crate::chat::tool_line(next, cwd));
        }
    }
    let mut l: String = first.chars().take(90).collect();
    if first.chars().count() > 90 {
        l.push_str("...");
    }
    let n = t.trim_end().lines().count();
    if n > 1 {
        l.push_str(&format!("  ({} lines)", commas(n as u64)));
    }
    l
}

const STYLE: &str = r#"
:root { color-scheme: light; }
* { box-sizing: border-box; }
body { margin: 0; padding: 24px 12px; background: #008080; font: 13px/1.4 Tahoma, Verdana, "Segoe UI", sans-serif; color: #000; }
.window { max-width: 1000px; margin: 0 auto; background: #c0c0c0; padding: 3px;
  border: 2px solid; border-color: #dfdfdf #000 #000 #dfdfdf; box-shadow: inset 1px 1px #fff, inset -1px -1px #808080; }
.title { background: linear-gradient(90deg, #000080, #1084d0); color: #fff; font-weight: bold; padding: 3px 6px;
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.meta { padding: 6px 6px 5px; overflow-wrap: anywhere; }
.chat { background: #000; color: #c0c0c0; margin: 0 2px; padding: 10px 14px 14px;
  border: 2px solid; border-color: #808080 #fff #fff #808080;
  font: 13px/1.45 Consolas, "Cascadia Mono", "DejaVu Sans Mono", Menlo, monospace; overflow-wrap: anywhere; }
.chat p, .chat pre { margin: 0 0 8px; white-space: pre-wrap; }
.who { margin: 16px 0 4px; }
.chat > .who:first-child { margin-top: 2px; }
.you { color: #ffff55; }
.agent { color: #fff; }
.call { color: #55ffff; }
.code { color: #55ff55; }
.dim, .dim .you, .dim .agent, .dim .call, .dim .code { color: #808080; }
.out, .think { color: #808080; margin: 0 0 6px 2ch; }
.out summary, .think summary { cursor: pointer; }
.out pre { margin: 2px 0 6px; white-space: pre-wrap; font: inherit; color: #c0c0c0; }
.think p { margin: 2px 0 6px; }
.note { color: #808080; }
.compact { color: #ff55ff; margin: 14px 0; }
.summary { color: #808080; margin: 0 0 10px; }
.summary b { color: #ff55ff; font-weight: normal; }
.status { margin: 3px 2px 0; padding: 2px 6px; border: 1px solid; border-color: #808080 #fff #fff #808080; overflow-wrap: anywhere; }
@media (max-width: 600px) { body { padding: 0; } .chat { padding: 8px; font-size: 12px; } }
@media print { body { background: #fff; padding: 0; } .window { border: 0; box-shadow: none; }
  .chat { background: #fff; color: #000; border: 1px solid #888; } .you { color: #000; font-weight: bold; } .agent { color: #000; }
  .call, .code { color: #005f5f; } .compact, .summary b { color: #800080; } details { display: block; } }
"#;

fn html(m: &Meta, items: &[Item]) -> String {
    let mut o = String::new();
    o.push_str("<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
    o.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    o.push_str("<meta name=\"generator\" content=\"Transcript Toolkit\">\n");
    o.push_str(&format!("<title>{}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n", esc(&m.title)));
    o.push_str(&format!("<div class=\"window\">\n<div class=\"title\">{} - Transcript Toolkit</div>\n", esc(&m.title)));
    o.push_str(&format!("<div class=\"meta\">{}</div>\n<main class=\"chat\">", esc(&m.line)));
    // Everything from a rewound prompt to the next live one is greyed, as in the app.
    let mut dim = false;
    let mut first = true;
    for it in items {
        if let Item::Head { you: true, flags, .. } = it {
            let rewound = flags & SUPERSEDED != 0;
            if rewound != dim {
                o.push_str(if rewound { "<div class=\"dim\">" } else { "</div>" });
                dim = rewound;
            }
        }
        match it {
            Item::Head { you, ts, flags } => {
                let mut h = if *you { "You".to_string() } else { "Agent".to_string() };
                if *you && *ts > 0 {
                    h.push_str(&format!(" \u{b7} {}", when::stamp(*ts)));
                }
                if flags & SUPERSEDED != 0 {
                    h.push_str(" (rewound)");
                } else if *you && flags & QUEUED != 0 {
                    h.push_str(&format!(" ({QUEUED_NOTE})"));
                }
                let class = if *you { "you" } else { "agent" };
                let lead = if first { "" } else { "\n" };
                o.push_str(&format!("{lead}<div class=\"who {class}\">\u{2500}\u{2500} {} \u{2500}\u{2500}</div>", esc(&h)));
                if flags & SUPERSEDED != 0 && *you {
                    o.push_str(&format!("<p class=\"note\">{REWOUND}</p>"));
                }
            }
            Item::Text { you, text, flags } => {
                let class = if *you { "you" } else { "agent" };
                let cut = if flags & SHORTENED != 0 {
                    format!(" <span class=\"note\">{}</span>", esc(&cut_note(m.product)))
                } else {
                    String::new()
                };
                o.push_str(&format!("<p class=\"{class}\">{}{cut}</p>", with_code(text)));
            }
            Item::Call(text) => o.push_str(&format!("<p class=\"call\">&gt; {}</p>", esc(text.trim_end()))),
            Item::Output(text) if short(text, &m.cwd) => o.push_str(&format!("<p class=\"out\">{}</p>", esc(text.trim()))),
            Item::Output(text) => o.push_str(&format!(
                "<details class=\"out\"><summary>{}</summary><pre>{}</pre></details>",
                esc(&label_of(text, &m.cwd)),
                esc(text.trim_end())
            )),
            Item::Thinking(text) if short(text, &m.cwd) => o.push_str(&format!("<p class=\"think\">(thinking) {}</p>", esc(text.trim()))),
            Item::Thinking(text) => o.push_str(&format!(
                "<details class=\"think\"><summary>Thinking: {}</summary><p>{}</p></details>",
                esc(&label_of(text, &m.cwd)),
                esc(text.trim_end())
            )),
            Item::Compacted(text) => o.push_str(&format!("<p class=\"compact\">\u{2550}\u{2550} {}</p>", esc(text.trim()))),
            Item::Summary(text) => {
                o.push_str(&format!("<p class=\"summary\"><b>Summary the agent continued from:</b>\n{}</p>", esc(text.trim_end())))
            }
            Item::Recap(text) => o.push_str(&format!("<p class=\"summary\"><b>Recap:</b>\n{}</p>", esc(text.trim_end()))),
            Item::Note(text) => o.push_str(&format!("<p class=\"note\">- {}</p>", esc(text.trim()))),
        }
        first = false;
    }
    if dim {
        o.push_str("</div>");
    }
    if items.is_empty() {
        o.push_str("<p class=\"note\">(no messages)</p>");
    }
    o.push_str(&format!("</main>\n<div class=\"status\">{}</div>\n</div>\n</body>\n</html>\n", esc(&m.footer)));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(kind: B, text: &str, flags: u8) -> Block {
        Block { kind, text: text.to_string(), off: 0, ts: 0, flags, call: crate::chat::NO_CALL }
    }

    fn sample() -> (Session, Vec<Block>) {
        let blocks = vec![
            block(B::User, "add a csv export to the report command", 0),
            block(B::Think, "read report.py first", 0),
            block(B::Tool, "Read: src/report.py", 0),
            block(B::Detail, "def report(rows):\n    ...", 0),
            block(B::Agent, "Done. The export is in:\n```python\nwrite_csv(rows)\n```", 0),
            block(B::User, "use tabs <now>", SUPERSEDED),
            block(B::Agent, "Switching to tabs.", SUPERSEDED),
            block(B::User, "use semicolons", 0),
            block(B::Agent, "Semicolons it is.", SHORTENED),
            block(B::Compact, "Context compacted", 0),
            block(B::Summary, "The export works.", 0),
        ];
        let s = Session { title: "CSV <export>".into(), cwd: "/work/tidewatch".into(), prompts: 2, rewound: 1, ..Default::default() };
        (s, blocks)
    }

    #[test]
    fn each_level_includes_more_and_markdown_keeps_the_labels() {
        let (s, b) = sample();
        let talk = write(&s, "abcd1234", &b, Level::Talk, Format::Markdown, None, 0).text;
        let calls = write(&s, "abcd1234", &b, Level::Calls, Format::Markdown, None, 0).text;
        let all = write(&s, "abcd1234", &b, Level::All, Format::Markdown, None, 0).text;
        assert!(!talk.contains("Read: src/report.py") && calls.contains("- `Read: src/report.py`\n\n") && all.contains("def report(rows)"));
        assert!(!calls.contains("read report.py first") && all.contains("> **Thinking**"));
        assert!(talk.len() < calls.len() && calls.len() < all.len());
        assert!(talk.starts_with("# CSV <export>\n\nClaude Code | /work/tidewatch |"));
        assert!(talk.contains("## You (rewound)\n\n*You went back and retyped this"));
        assert!(talk.contains("## Agent (rewound)"));
        assert!(talk.contains("Semicolons it is. ...(cut short in Claude Code's own log)"));
        assert!(talk.contains("> **Summary the agent continued from**"));
        // One heading per change of speaker, not one per block.
        assert_eq!(all.matches("## Agent\n").count(), 2);
    }

    #[test]
    fn html_is_escaped_complete_and_folds_long_output() {
        let (s, b) = sample();
        let page = write(&s, "abcd1234", &b, Level::All, Format::Html, None, 0).text;
        assert!(page.starts_with("<!doctype html>") && page.ends_with("</html>\n"));
        assert!(page.contains("<title>CSV &lt;export&gt;</title>") && page.contains("use tabs &lt;now&gt;"));
        assert!(!page.contains("<script") && !page.contains("http"));
        assert!(page.contains("<details class=\"out\"><summary>def report(rows):  (2 lines)</summary>"));
        // A label names files relative to the chat's folder; what it folds away is left as logged.
        let (_, mut b2) = sample();
        b2[3].text = "file_path: /work/tidewatch/src/report.py\nmore".into();
        let page2 = write(&s, "abcd1234", &b2, Level::All, Format::Html, None, 0).text;
        assert!(page2.contains("<summary>file_path: src/report.py  (2 lines)</summary><pre>file_path: /work/tidewatch/src/report.py"));
        assert!(page.contains("<p class=\"think\">(thinking) read report.py first</p>"));
        assert_eq!(label_of("content:\nimport os\nprint(1)", ""), "content: import os  (3 lines)");
        assert!(page.contains("<span class=\"code\">write_csv(rows)</span>"));
        // The rewound part is greyed and closed again before the next live prompt.
        let dim = page.find("<div class=\"dim\">").unwrap();
        assert!(page[dim..].find("</div>").unwrap() < page[dim..].find("use semicolons").unwrap());
        assert_eq!(page.matches("<div").count(), page.matches("</div>").count());
    }

    #[test]
    fn secrets_are_masked_and_counted() {
        let (s, mut b) = sample();
        b[0].text = "deploy with key sk-ant-api03-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789abcdefgh".into();
        let e = write(&s, "abcd1234", &b, Level::Talk, Format::Markdown, Some(&Redactor::new()), 0);
        assert_eq!(e.hidden, 1);
        assert!(!e.text.contains("AbCdEfGhIjKl"));
    }

    #[test]
    fn the_estimate_is_close_to_the_real_size() {
        let (s, b) = sample();
        for level in Level::EACH {
            let real = write(&s, "abcd1234", &b, level, Format::Markdown, None, 0).tokens();
            let guess = estimate(&s, &b, level);
            assert!(real.abs_diff(guess) <= 40.max(real / 5), "{level:?}: estimated {guess}, wrote {real}");
        }
    }

    /// Compares the estimate with the real size on this machine's chats, and times the exports. Prints
    /// numbers only: `cargo test --release estimates_hold -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn estimates_hold_on_real_chats() {
        let cat = crate::scan::catalog(&[], &|_, _| {});
        let red = Redactor::new();
        let (mut n, mut worst, mut slowest, mut biggest) = (0, 0.0f64, 0u128, 0usize);
        let mut off = [0usize; 3];
        for s in cat.sessions.iter().filter(|s| !s.sub) {
            let blocks = crate::chat::load(s);
            if blocks.is_empty() {
                continue;
            }
            n += 1;
            for (i, level) in Level::EACH.into_iter().enumerate() {
                let started = std::time::Instant::now();
                let e = write(s, "x", &blocks, level, Format::Markdown, Some(&red), 0);
                slowest = slowest.max(started.elapsed().as_millis());
                biggest = biggest.max(e.text.len());
                let (real, guess) = (e.tokens() as f64, estimate(s, &blocks, level) as f64);
                let miss = (real - guess).abs() / real.max(1.0);
                worst = worst.max(miss);
                if miss > 0.2 {
                    off[i] += 1;
                    if real > 2000.0 {
                        println!("  {level:?}: estimated {guess}, wrote {real}");
                    }
                }
            }
            let page = write(s, "x", &blocks, Level::All, Format::Html, Some(&red), 0).text;
            assert!(
                page.ends_with(
                    "</html>
"
                ) && page.matches("<div").count() == page.matches("</div>").count()
            );
        }
        println!("{n} chats; estimates more than 20% off (talk, calls, all): {off:?}; worst {:.0}%", worst * 100.0);
        println!("slowest export {slowest} ms; largest Markdown {} KB", biggest / 1024);
    }

    #[test]
    fn a_fence_is_longer_than_the_backticks_inside() {
        assert_eq!(fence("plain"), "```");
        assert_eq!(fence("has ```` four"), "`````");
    }
}
