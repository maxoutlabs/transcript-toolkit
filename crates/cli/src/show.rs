//! `ttk show`: one chat, as a brief or in one of the fuller forms.

use crate::{out, Ctx, Done};
use std::io::Write;
use ttk_core::brief::{self, View};
use ttk_core::export::{self, Format, Level};
use ttk_core::words::{bytes, commas, plural};
use ttk_core::{chat, store, vault};

/// A turn number as the brief takes it. A number past the last turn stays past it, instead of wrapping round
/// to a small one.
fn turn_number(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

pub fn run(c: &Ctx) -> Done {
    let Some(id) = c.args.pos.first() else {
        return Err("Say which chat: ttk show <id>   (or `current`, or `last`). List chats: ttk recent".to_string());
    };
    let i = c.resolve(id)?;
    let s = &c.cat.sessions[i];
    let convo = store::load_one(s);
    let short = c.short_id(i);
    let clean = |t: &str| c.clean(t);
    let rel = |p: &str| c.scope.relative(p).to_string();
    let v = View { s, c: &convo, id: &short, clean: &clean, rel: &rel };

    let mut text = if c.args.has("prompts") {
        brief::prompts(&v, turn_number(c.args.num("from").unwrap_or(1)), c.budget(6000))
    } else if let Some(n) = c.args.num("turn") {
        let blocks = c.args.has("tools").then(|| chat::load(s));
        brief::turn(&v, turn_number(n), c.budget(6000), blocks.as_deref())?
    } else if c.args.has("full") {
        brief::full(&v, turn_number(c.args.num("from").unwrap_or(1)), c.budget(8000))
    } else if c.args.has("summary") {
        brief::summaries(&v, c.budget(8000))
    } else {
        brief::brief(&v, c.budget(brief::DEFAULT_BUDGET))
    };
    if vault::is_kept(&s.file) {
        text.push_str("\nThe agent has deleted this chat. This is the copy kept by the vault.\n");
    }
    out(&text);
    Ok(true)
}

/// `ttk export`: a chat as Markdown, or as one web page.
pub fn export(c: &Ctx) -> Done {
    let Some(id) = c.args.pos.first() else {
        return Err("Say which chat: ttk export <id>   (or `current`, or `last`). List chats: ttk recent".to_string());
    };
    let i = c.resolve(id)?;
    let s = &c.cat.sessions[i];
    let target = c.args.get("out");
    let named_html = target.is_some_and(|t| {
        let t = t.to_lowercase();
        t.ends_with(".html") || t.ends_with(".htm")
    });
    let format = if c.args.has("html") || named_html { Format::Html } else { Format::Markdown };
    // A page folds tool output away, so it costs the reader nothing to include it.
    let level = if c.args.has("no-tools") {
        Level::Talk
    } else if c.args.has("tools") || format == Format::Html {
        Level::All
    } else {
        Level::Calls
    };
    let e = export::write(s, &c.short_id(i), &chat::load(s), level, format, c.redactor(), c.now);
    let Some(path) = target else {
        out(&e.text);
        return Ok(true);
    };
    // Like a restore, an export never replaces a file that is already there.
    if std::path::Path::new(path).exists() {
        return Err(format!("{path} already exists. Choose another name, or delete it first."));
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut f| f.write_all(e.text.as_bytes()))
        .map_err(|err| format!("Could not write {path}: {err}"))?;
    let mut said = format!("Wrote {} to {path}: {}", bytes(e.text.len() as u64), level.describe());
    if format == Format::Markdown {
        said.push_str(&format!(", about {} tokens", commas(e.tokens() as u64)));
    }
    said.push('.');
    if e.hidden > 0 {
        said.push_str(&format!("\n{} masked. --raw keeps them.", plural(e.hidden as u64, "secret was", "secrets were")));
    }
    if vault::is_kept(&s.file) {
        said.push_str("\nThe agent has deleted this chat. This is the copy kept by the vault.");
    }
    out(&said);
    Ok(true)
}
