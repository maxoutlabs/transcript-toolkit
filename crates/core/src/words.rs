//! Small helpers for writing numbers and cutting text the same way everywhere.

/// `1,234,567`
pub fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `1 chat`, `3 chats`
pub fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", commas(n), if n == 1 { one } else { many })
}

/// `412 KB`, `18.1 MB`, `1.29 GB`
pub fn bytes(n: u64) -> String {
    const KB: u64 = 1024;
    if n < KB {
        format!("{n} B")
    } else if n < KB * KB {
        format!("{} KB", decimal(n, KB, 0))
    } else if n < KB * KB * KB {
        format!("{} MB", decimal(n, KB * KB, 1))
    } else {
        format!("{} GB", decimal(n, KB * KB * KB, 2))
    }
}

/// `1.2` for 1,234 milliseconds: seconds to one decimal place.
pub fn seconds(ms: u128) -> String {
    decimal(ms.min(u64::MAX as u128) as u64, 1000, 1)
}

/// `n / d` to `places` decimal places, rounded half up. Integer arithmetic, so the float printer is not
/// linked into the Windows app, which saves 10 KB of it.
fn decimal(n: u64, d: u64, places: u32) -> String {
    let scale = 10u128.pow(places);
    let v = (n as u128 * scale * 2 + d as u128) / (2 * d as u128);
    match places {
        0 => v.to_string(),
        p => format!("{}.{:0w$}", v / scale, v % scale, w = p as usize),
    }
}

/// Rough size in tokens: about four characters each.
pub fn tokens(chars: usize) -> usize {
    chars.div_ceil(4)
}

fn floor(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Trims, and squeezes runs of blank lines down to one.
pub fn tidy(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut blank = 0;
    for l in t.trim().lines() {
        let l = l.trim_end();
        if l.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(l);
        out.push('\n');
    }
    out.truncate(out.trim_end().len());
    out
}

/// Keeps the start of a text and says how much was left out.
pub fn head(t: &str, max: usize) -> String {
    let t = tidy(t);
    if t.len() <= max.max(40) + 40 {
        return t;
    }
    let z = floor(&t, max.max(40));
    format!("{} ...(+{} characters)", t[..z].trim_end(), commas((t.len() - z) as u64))
}

/// Keeps the start and the end of a text. A reply usually opens with its point and closes with what is
/// left to do, so the middle is the part to drop.
pub fn ends(t: &str, max: usize) -> String {
    let t = tidy(t);
    let max = max.max(80);
    if t.len() <= max + 60 {
        return t;
    }
    let a = floor(&t, max * 6 / 10);
    let z = ceil(&t, t.len() - max * 4 / 10);
    format!("{}\n...({} characters left out)...\n{}", t[..a].trim_end(), commas((z - a) as u64), t[z..].trim_start())
}

/// Cuts a text to about `max` bytes by dropping its middle, and changes nothing else. For file content,
/// diffs and tool output, where a missing blank line or trailing space would misreport what was there.
pub fn clip(t: &str, max: usize) -> String {
    let max = max.max(80);
    if t.len() <= max + 60 {
        return t.to_string();
    }
    let a = floor(t, max * 6 / 10);
    let z = ceil(t, t.len() - max * 4 / 10);
    // Cut on line ends where there is one nearby, so no line is shown half.
    let a = t[..a].rfind('\n').map(|i| i + 1).filter(|&i| i > a / 2).unwrap_or(a);
    let z = t[z..].find('\n').map(|i| z + i + 1).filter(|&i| i < z + (t.len() - z) / 2).unwrap_or(z);
    format!("{}...({} characters left out)...\n{}", &t[..a], commas((z - a) as u64), &t[z..])
}

/// The first line of a text, cut to `max` characters.
pub fn line(t: &str, max: usize) -> String {
    let first = t.trim().lines().next().unwrap_or("").trim();
    let mut out: String = first.chars().take(max).collect();
    if first.chars().count() > max || t.trim().lines().count() > 1 {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_naturally() {
        assert_eq!(commas(0), "0");
        assert_eq!(commas(1234567), "1,234,567");
        assert_eq!(plural(1, "chat", "chats"), "1 chat");
        assert_eq!(plural(2500, "chat", "chats"), "2,500 chats");
        assert_eq!(bytes(900), "900 B");
        assert_eq!(bytes(18_972_000), "18.1 MB");
        assert_eq!(bytes(2_000_000_000), "1.86 GB");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(1024), "1 KB");
        assert_eq!(bytes(1535), "1 KB");
        assert_eq!(bytes(1536), "2 KB");
        assert_eq!(bytes(1024 * 1024 - 1), "1024 KB");
        assert_eq!(bytes(1024 * 1024 * 1024), "1.00 GB");
        assert_eq!(seconds(0), "0.0");
        assert_eq!(seconds(1_234), "1.2");
        assert_eq!(seconds(1_250), "1.3");
        assert_eq!(seconds(99_960), "100.0");
    }

    #[test]
    fn cuts_keep_what_matters_and_say_what_is_gone() {
        let long = format!("START {} END", "middle ".repeat(400));
        let h = head(&long, 100);
        assert!(h.starts_with("START") && h.contains("characters)") && h.len() < 160);
        let e = ends(&long, 200);
        assert!(e.starts_with("START") && e.ends_with("END") && e.contains("left out"));
        assert_eq!(head("short", 100), "short");
        assert_eq!(ends("short", 100), "short");
        assert_eq!(tidy("a\n\n\n\nb  \n"), "a\n\nb");
        assert_eq!(line("first\nsecond", 80), "first...");
        // `clip` keeps blank lines and spacing exactly, and cuts between lines.
        assert_eq!(clip("a\n\n\nb  \n", 100), "a\n\n\nb  \n");
        let code = (1..=200).map(|i| format!("line {i}\n")).collect::<String>();
        let c = clip(&code, 300);
        assert!(c.starts_with("line 1\nline 2\n") && c.ends_with("line 200\n") && c.contains("characters left out)...\nline "));
        assert!(c.lines().all(|l| l.starts_with("line ") || l.starts_with("...(")), "{c}");
        assert!(head(&"é".repeat(500), 101).is_char_boundary(0));
    }
}
