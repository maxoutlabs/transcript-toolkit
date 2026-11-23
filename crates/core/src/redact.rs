//! Hides secrets and personal details so a transcript can be shared. Plain scanning, no regex engine.

const MARK: &str = "[redacted]";

/// Token prefixes used by well-known services, with the minimum length of what follows.
const PREFIXES: [(&str, usize); 24] = [
    ("sk-ant-", 20),
    ("sk-proj-", 20),
    ("sk-", 20),
    ("ghp_", 30),
    ("gho_", 30),
    ("ghu_", 30),
    ("ghs_", 30),
    ("ghr_", 30),
    ("github_pat_", 30),
    ("glpat-", 16),
    ("xoxb-", 16),
    ("xoxp-", 16),
    ("xapp-", 16),
    ("AKIA", 16),
    ("ASIA", 16),
    ("AIza", 30),
    ("hf_", 30),
    ("npm_", 30),
    ("pypi-", 30),
    ("sk_live_", 16),
    ("sk_test_", 16),
    ("rk_live_", 16),
    ("whsec_", 20),
    ("SG.", 30),
];

/// Prefixes that also begin ordinary names (`sk-learn`, `hf_xet-1.2.0.whl`, the SSH key type
/// `sk-ssh-ed25519`), so what follows has to look generated before it is treated as a key.
const AMBIGUOUS: [&str; 5] = ["sk-", "hf_", "npm_", "pypi-", "SG."];

/// True if the text has a run of 16 or more letters and digits with both kinds in it. Generated keys do;
/// words joined by dashes and version numbers do not.
fn random_run(body: &str) -> bool {
    body.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|r| r.len() >= 16 && r.bytes().any(|b| b.is_ascii_digit()) && r.bytes().any(|b| b.is_ascii_alphabetic()))
}

const KEY_WORDS: [&str; 9] = ["password", "passwd", "secret", "token", "api_key", "apikey", "api-key", "access_key", "private_key"];

fn tok(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

pub struct Redactor {
    home_names: Vec<String>,
}

impl Default for Redactor {
    fn default() -> Self {
        Self::new()
    }
}

impl Redactor {
    pub fn new() -> Redactor {
        let mut home_names = Vec::new();
        let home = crate::paths::home().to_string_lossy().to_string();
        if let Some(user) = home.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next() {
            if user.len() >= 2 {
                home_names.push(user.to_string());
            }
        }
        for var in ["USERNAME", "USER"] {
            if let Ok(u) = std::env::var(var) {
                if u.len() >= 2 && !home_names.contains(&u) {
                    home_names.push(u);
                }
            }
        }
        Redactor { home_names: with_short_forms(home_names) }
    }

    /// Returns the cleaned text and how many things were hidden.
    pub fn clean(&self, s: &str) -> (String, usize) {
        let mut n = 0;
        // Each pass acts only where its own marker is, so a text without the marker skips it. Tool output
        // can be hundreds of megabytes, and most of it has none.
        let has = |t: &str, p: &str| memchr::memmem::find(t.as_bytes(), p.as_bytes()).is_some();
        let mut t = if has(s, "-----BEGIN ") { private_keys(s, &mut n) } else { s.to_string() };
        if PREFIXES.iter().any(|(p, _)| has(&t, p)) || has(&t, "eyJ") || has(&t, "earer ") {
            t = tokens(&t, &mut n);
        }
        let lower = t.to_ascii_lowercase();
        if KEY_WORDS.iter().any(|k| has(&lower, k)) {
            t = assignments(&t, &lower, &mut n);
        }
        if has(&t, "://") {
            t = url_passwords(&t, &mut n);
        }
        if has(&t, "@") {
            t = emails(&t, &mut n);
        }
        for u in &self.home_names {
            for (from, to) in [
                (format!("\\Users\\{u}"), "\\Users\\<you>"),
                (format!("/Users/{u}"), "/Users/<you>"),
                (format!("/home/{u}"), "/home/<you>"),
                (format!("/c/Users/{u}"), "/c/Users/<you>"),
            ] {
                let c = t.matches(&from).count();
                if c > 0 {
                    n += c;
                    t = t.replace(&from, to);
                }
            }
        }
        (t, n)
    }
}

/// Windows also writes a long or spaced user name in its short form: `JOHNSM~1` for `John Smith`.
fn with_short_forms(mut names: Vec<String>) -> Vec<String> {
    for u in names.clone() {
        let short: String = u.chars().filter(|c| !c.is_whitespace() && *c != '.').take(6).collect::<String>().to_uppercase();
        if (u.chars().count() > 8 || u.contains([' ', '.'])) && short.len() >= 2 {
            for d in 1..=9 {
                let s = format!("{short}~{d}");
                if !names.contains(&s) {
                    names.push(s);
                }
            }
        }
    }
    names
}

/// Counts the distinct key-shaped strings in the raw bytes of a log: service tokens with a known prefix,
/// signed web tokens and private key blocks. It is a count for the audit, stricter than what gets hidden,
/// so it reports strings that look like real keys rather than every word that starts with `sk-`.
pub fn count_secrets(raw: &[u8]) -> u32 {
    use memchr::memmem;
    let tok = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-';
    let starts_word = |at: usize| at == 0 || !(tok(raw[at - 1]) || raw[at - 1] == b'.');
    let body_end = |from: usize| {
        let mut z = from;
        while z < raw.len() && z - from < 600 && (tok(raw[z]) || raw[z] == b'.') {
            z += 1;
        }
        z
    };
    let mut found: std::collections::HashSet<&[u8]> = std::collections::HashSet::new();
    for (p, min) in PREFIXES {
        // AWS access key ids are identifiers, not secrets: the secret half has no prefix to find it by.
        if p == "AKIA" || p == "ASIA" {
            continue;
        }
        for at in memmem::find_iter(raw, p.as_bytes()) {
            if !starts_word(at) {
                continue;
            }
            let z = body_end(at + p.len());
            let body = std::str::from_utf8(&raw[at + p.len()..z]).unwrap_or("");
            if body.len() >= min && body.len() < 500 && random_run(body) {
                found.insert(&raw[at..z]);
            }
        }
    }
    for at in memmem::find_iter(raw, b"eyJ") {
        if starts_word(at) {
            let z = body_end(at);
            let t = &raw[at..z];
            if t.len() >= 40 && t.len() < 500 && t.iter().filter(|&&c| c == b'.').count() == 2 {
                found.insert(t);
            }
        }
    }
    for at in memmem::find_iter(raw, b"-----BEGIN ") {
        let head = &raw[at..(at + 60).min(raw.len())];
        if memmem::find(head, b"PRIVATE KEY").is_some() {
            found.insert(&raw[at..(at + 120).min(raw.len())]);
        }
    }
    found.len() as u32
}

fn private_keys(s: &str, n: &mut usize) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find("-----BEGIN ") {
        let head_end =
            rest[a..].find("-----\n").or_else(|| rest[a..].find("-----\r\n")).or_else(|| rest[a + 11..].find("-----").map(|i| i + 11));
        let is_key = rest[a..].lines().next().is_some_and(|l| l.contains("PRIVATE KEY"));
        match (is_key, head_end, rest[a..].find("-----END ")) {
            (true, Some(_), Some(e)) => {
                let tail = rest[a + e + 9..].find("-----").map(|i| a + e + 9 + i + 5).unwrap_or(rest.len());
                out.push_str(&rest[..a]);
                out.push_str("[redacted private key]");
                *n += 1;
                rest = &rest[tail..];
            }
            // No END line: the key was cut off, by a terminal or a log that shortened it. Mask the header and
            // every line after it that could be part of the key.
            (true, _, None) => {
                let body = a + rest[a..].find('\n').map(|i| i + 1).unwrap_or(rest.len() - a);
                let mut end = body;
                for line in rest[body..].split_inclusive('\n') {
                    let t = line.trim();
                    let base64 = !t.is_empty() && t.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='));
                    if !(base64 || t.starts_with("Proc-Type:") || t.starts_with("DEK-Info:")) {
                        break;
                    }
                    end += line.len();
                }
                out.push_str(&rest[..a]);
                out.push_str("[redacted private key]\n");
                *n += 1;
                rest = &rest[end..];
            }
            _ => {
                out.push_str(&rest[..a + 11]);
                rest = &rest[a + 11..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn tokens(s: &str, n: &mut usize) -> String {
    let mut out = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    let mut start_ok = true;
    while i < s.len() {
        if start_ok {
            let rest = &s[i..];
            let mut hit = None;
            for (p, min) in PREFIXES {
                if let Some(after) = rest.strip_prefix(p) {
                    // Every character counted here is ASCII, so the count is also a byte length.
                    let body = after.chars().take_while(|&c| tok(c) || c == '.').count();
                    if body >= min && (!AMBIGUOUS.contains(&p) || random_run(&after[..body])) {
                        hit = Some(p.len() + body);
                        break;
                    }
                }
            }
            if hit.is_none() && rest.starts_with("eyJ") {
                let len = rest.chars().take_while(|&c| tok(c) || c == '.').count();
                if len >= 40 && rest[..len].matches('.').count() == 2 {
                    hit = Some(len);
                }
            }
            if hit.is_none() && (rest.starts_with("Bearer ") || rest.starts_with("bearer ")) {
                let len = rest[7..].chars().take_while(|&c| tok(c) || c == '.' || c == '/' || c == '+' || c == '=').count();
                if len >= 16 {
                    out.push_str(&rest[..7]);
                    out.push_str(MARK);
                    *n += 1;
                    i += 7 + len;
                    start_ok = false;
                    continue;
                }
            }
            if let Some(len) = hit {
                out.push_str(MARK);
                *n += 1;
                i += len;
                start_ok = false;
                continue;
            }
        }
        let c = s[i..].chars().next().unwrap();
        out.push(c);
        start_ok = !tok(c) && b[i] != b'.';
        i += c.len_utf8();
    }
    out
}

/// `password = "hunter22"`, `API_KEY: abc123...`, `"token": "..."`: hides the value if it looks like a literal.
fn assignments(s: &str, lower: &str, n: &mut usize) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    let mut i = 0;
    // Where each keyword next occurs, found again only once the scan has passed it.
    let mut next: Vec<Option<usize>> = KEY_WORDS.iter().map(|k| lower.find(k)).collect();
    while i < s.len() {
        for (slot, k) in next.iter_mut().zip(KEY_WORDS) {
            if slot.is_some_and(|p| p < i) {
                *slot = lower[i..].find(k).map(|p| p + i);
            }
        }
        let Some(k) = next.iter().zip(KEY_WORDS).filter_map(|(p, k)| p.map(|p| (p, k.len()))).min() else { break };
        let (at, klen) = k;
        let mut j = at + klen;
        // Allow the rest of an identifier, like PASSWORD_PROD or secretKey.
        while j < s.len() && (s.as_bytes()[j].is_ascii_alphanumeric() || s.as_bytes()[j] == b'_') {
            j += 1;
        }
        let mut v = j;
        let bs = s.as_bytes();
        if v < s.len() && (bs[v] == b'"' || bs[v] == b'\'') {
            v += 1;
        }
        while v < s.len() && bs[v] == b' ' {
            v += 1;
        }
        if v < s.len() && (bs[v] == b'=' || bs[v] == b':') {
            v += 1;
            while v < s.len() && bs[v] == b' ' {
                v += 1;
            }
            let quote = if v < s.len() && (bs[v] == b'"' || bs[v] == b'\'') { Some(bs[v]) } else { None };
            let vs = v + usize::from(quote.is_some());
            let mut ve = vs;
            while ve < s.len() {
                let c = bs[ve];
                let stop = match quote {
                    Some(q) => c == q || c == b'\n',
                    None => c.is_ascii_whitespace() || c == b',' || c == b';' || c == b'"' || c == b'\'' || c == b'}' || c == b')',
                };
                if stop {
                    break;
                }
                ve += 1;
            }
            let val = &s[vs..ve];
            let literal = val.len() >= 6
                && !val.contains(['(', ' ', '{', '['])
                && !val.starts_with('$')
                && !val.starts_with("process.")
                && !val.starts_with("os.")
                && !val.starts_with("env")
                && val != MARK
                && (quote.is_some() || val.chars().any(|c| c.is_ascii_digit()));
            if literal {
                out.push_str(&s[last..vs]);
                out.push_str(MARK);
                *n += 1;
                last = ve;
                i = ve;
                continue;
            }
        }
        i = j.max(at + 1);
    }
    out.push_str(&s[last..]);
    out
}

fn url_passwords(s: &str, n: &mut usize) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find("://") {
        let after = &rest[p + 3..];
        let end = after.find(|c: char| c.is_whitespace() || c == '/' || c == '"' || c == '\'').unwrap_or(after.len());
        let auth = &after[..end];
        match (auth.find(':'), auth.rfind('@')) {
            (Some(c), Some(at)) if c < at && at - c > 1 => {
                out.push_str(&rest[..p + 3 + c + 1]);
                out.push_str(MARK);
                *n += 1;
                rest = &rest[p + 3 + at..];
            }
            _ => {
                out.push_str(&rest[..p + 3]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn emails(s: &str, n: &mut usize) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    let local = |c: u8| c.is_ascii_alphanumeric() || b"._%+-".contains(&c);
    let domain = |c: u8| c.is_ascii_alphanumeric() || c == b'-' || c == b'.';
    for (at, _) in s.match_indices('@') {
        if at < last {
            continue;
        }
        let mut a = at;
        while a > last && local(b[a - 1]) {
            a -= 1;
        }
        let mut z = at + 1;
        while z < b.len() && domain(b[z]) {
            z += 1;
        }
        while z > at + 1 && b[z - 1] == b'.' {
            z -= 1;
        }
        let dom = &s[at + 1..z];
        let tld = dom.rsplit('.').next().unwrap_or("");
        // `git@github.com:owner/repo` is a remote, not an address, and masking it breaks the command it is in.
        if &s[a..at] == "git" {
            continue;
        }
        if a < at && dom.contains('.') && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()) && !dom.starts_with('.') {
            out.push_str(&s[last..a]);
            out.push_str("[email]");
            *n += 1;
            last = z;
        }
    }
    out.push_str(&s[last..]);
    out
}

#[cfg(test)]
mod tests {
    /// The assignment pass exactly as it was before keywords were remembered, the reference for the test below.
    fn old_assignments(s: &str, n: &mut usize) -> String {
        let lower = s.to_ascii_lowercase();
        let mut out = String::with_capacity(s.len());
        let mut last = 0;
        let mut i = 0;
        while i < s.len() {
            let Some(k) = KEY_WORDS.iter().filter_map(|k| lower[i..].find(k).map(|p| (i + p, k.len()))).min() else { break };
            let (at, klen) = k;
            let mut j = at + klen;
            // Allow the rest of an identifier, like PASSWORD_PROD or secretKey.
            while j < s.len() && (s.as_bytes()[j].is_ascii_alphanumeric() || s.as_bytes()[j] == b'_') {
                j += 1;
            }
            let mut v = j;
            let bs = s.as_bytes();
            if v < s.len() && (bs[v] == b'"' || bs[v] == b'\'') {
                v += 1;
            }
            while v < s.len() && bs[v] == b' ' {
                v += 1;
            }
            if v < s.len() && (bs[v] == b'=' || bs[v] == b':') {
                v += 1;
                while v < s.len() && bs[v] == b' ' {
                    v += 1;
                }
                let quote = if v < s.len() && (bs[v] == b'"' || bs[v] == b'\'') { Some(bs[v]) } else { None };
                let vs = v + usize::from(quote.is_some());
                let mut ve = vs;
                while ve < s.len() {
                    let c = bs[ve];
                    let stop = match quote {
                        Some(q) => c == q || c == b'\n',
                        None => c.is_ascii_whitespace() || c == b',' || c == b';' || c == b'"' || c == b'\'' || c == b'}' || c == b')',
                    };
                    if stop {
                        break;
                    }
                    ve += 1;
                }
                let val = &s[vs..ve];
                let literal = val.len() >= 6
                    && !val.contains(['(', ' ', '{', '['])
                    && !val.starts_with('$')
                    && !val.starts_with("process.")
                    && !val.starts_with("os.")
                    && !val.starts_with("env")
                    && val != MARK
                    && (quote.is_some() || val.chars().any(|c| c.is_ascii_digit()));
                if literal {
                    out.push_str(&s[last..vs]);
                    out.push_str(MARK);
                    *n += 1;
                    last = ve;
                    i = ve;
                    continue;
                }
            }
            i = j.max(at + 1);
        }
        out.push_str(&s[last..]);
        out
    }

    /// The masking as it was before passes were skipped: every pass, always.
    fn every_pass(r: &Redactor, s: &str) -> (String, usize) {
        let mut n = 0;
        let mut t = private_keys(s, &mut n);
        t = tokens(&t, &mut n);
        t = old_assignments(&t, &mut n);
        t = url_passwords(&t, &mut n);
        t = emails(&t, &mut n);
        for u in &r.home_names {
            for (from, to) in [
                (format!("\\Users\\{u}"), "\\Users\\<you>"),
                (format!("/Users/{u}"), "/Users/<you>"),
                (format!("/home/{u}"), "/home/<you>"),
                (format!("/c/Users/{u}"), "/c/Users/<you>"),
            ] {
                let c = t.matches(&from).count();
                if c > 0 {
                    n += c;
                    t = t.replace(&from, to);
                }
            }
        }
        (t, n)
    }

    /// Masks every block of every chat on this machine both ways and counts differences. Prints numbers
    /// only: `cargo test --release masks_the_same -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn masks_the_same_as_every_pass_on_this_machine() {
        let cat = crate::scan::catalog(&[], &|_, _| {});
        let r = Redactor::new();
        let (mut blocks, mut bytes, mut hidden, mut differ) = (0usize, 0usize, 0usize, 0usize);
        let (mut fast_ms, mut full_ms) = (0u128, 0u128);
        for s in &cat.sessions {
            for b in crate::chat::load(s) {
                blocks += 1;
                bytes += b.text.len();
                let t0 = std::time::Instant::now();
                let fast = r.clean(&b.text);
                fast_ms += t0.elapsed().as_millis();
                let t1 = std::time::Instant::now();
                let full = every_pass(&r, &b.text);
                full_ms += t1.elapsed().as_millis();
                hidden += fast.1;
                if fast != full {
                    differ += 1;
                }
            }
        }
        println!("{blocks} blocks, {} MB: {hidden} hidden, {differ} differ; {fast_ms} ms now, {full_ms} ms with every pass", bytes >> 20);
        assert_eq!(differ, 0);
    }

    use super::*;

    fn r(s: &str) -> String {
        Redactor { home_names: vec!["alice".into()] }.clean(s).0
    }

    #[test]
    fn hides_the_short_form_of_a_long_user_name() {
        let red = Redactor { home_names: with_short_forms(vec!["Alice Liddell".into()]) };
        assert_eq!(red.clean(r"C:\Users\ALICEL~1\AppData\x").0, r"C:\Users\<you>\AppData\x");
        assert_eq!(red.clean(r"C:\Users\Alice Liddell\x").0, r"C:\Users\<you>\x");
        assert_eq!(with_short_forms(vec!["bob".into()]), vec!["bob".to_string()], "a short name has no other form");
    }

    #[test]
    fn hides_known_tokens() {
        assert_eq!(r("key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123 end"), "key [redacted] end");
        assert_eq!(r("ghp_abcdefghijklmnopqrstuvwxyz0123456789"), "[redacted]");
        assert_eq!(r("Authorization: Bearer abcdefghijklmnop1234"), "Authorization: Bearer [redacted]");
        assert_eq!(r("AKIAIOSFODNN7EXAMPLE"), "[redacted]");
        assert_eq!(r("a task-runner and sk-short"), "a task-runner and sk-short");
        assert_eq!(r("key type sk-ssh-ed25519@openssh.com-cert-v01"), "key type sk-ssh-ed25519@openssh.com-cert-v01");
        assert_eq!(r("pip install hf_xet-1.2.0-cp37-abi3-win_amd64.whl"), "pip install hf_xet-1.2.0-cp37-abi3-win_amd64.whl");
        assert_eq!(r("hf_abcdefghijklmnopqrstuvwxyz01234567"), "[redacted]");
    }

    #[test]
    fn hides_assigned_literals_but_not_code() {
        assert_eq!(r("PASSWORD=hunter2025"), "PASSWORD=[redacted]");
        assert_eq!(r(r#""api_key": "abcdef123456""#), r#""api_key": "[redacted]""#);
        assert_eq!(r("let token = tokens.next();"), "let token = tokens.next();");
        assert_eq!(r("secret = os.environ['X']"), "secret = os.environ['X']");
    }

    #[test]
    fn hides_urls_emails_keys_and_home() {
        assert_eq!(r("postgres://bob:pa55w0rd@db.local/x"), "postgres://bob:[redacted]@db.local/x");
        assert_eq!(r("mail me at bob.smith@example.com."), "mail me at [email].");
        assert_eq!(r("C:\\Users\\alice\\proj"), "C:\\Users\\<you>\\proj");
        assert_eq!(r("x\n-----BEGIN RSA PRIVATE KEY-----\nMIIB\n-----END RSA PRIVATE KEY-----\ny"), "x\n[redacted private key]\ny");
        // Cut off before its END line: the key is masked, and what follows it is kept.
        assert_eq!(
            r("x\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\nBG5vbmUAAAAEbm9uZQ==\n\nthen I ran it"),
            "x\n[redacted private key]\n\nthen I ran it"
        );
        assert_eq!(r("see https://example.com/a@b"), "see https://example.com/a@b");
        assert_eq!(r("git clone git@github.com:owner/repo.git"), "git clone git@github.com:owner/repo.git");
    }

    #[test]
    fn counts_distinct_key_shaped_strings() {
        let log = br#"{"a":"sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123","b":"sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123"}
{"c":"ghp_abcdefghijklmnopqrstuvwxyz0123456789 and a task-runner and sk-learn-is-not-a-key-at-all"}
{"d":"-----BEGIN OPENSSH PRIVATE KEY-----
b3Bl
-----END OPENSSH PRIVATE KEY-----"}
{"e":"eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U"}"#;
        assert_eq!(count_secrets(log), 4);
        // Names that only start like keys: an SSH key type, a wheel file, an AWS key id on its own.
        assert_eq!(count_secrets(b"sk-ssh-ed25519@openssh.com hf_xet-1.2.0-cp37-abi3-win_amd64.whl AKIAIOSFODNN7EXAMPLE"), 0);
        assert_eq!(count_secrets(b"nothing to see"), 0);
    }
}
