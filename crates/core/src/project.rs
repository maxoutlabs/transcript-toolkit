//! Which chats belong to the folder you are standing in.
//!
//! "This project" is the git repository around the current folder, or the folder itself when there is none.
//! A chat belongs to it if the agent was started in that folder or below it, or in a folder above where
//! you are now (as long as that folder is a real project, not your home folder or a drive).

use crate::paths::home;
use crate::scan::Session;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

/// One comparable spelling of a path: forward slashes, no trailing slash, and lower case where the
/// file system ignores case. Only ASCII letters change case, which keeps every byte where it was.
pub fn fold(p: &str) -> String {
    let mut t = p.trim().replace('\\', "/");
    // The long-path prefix Windows adds when it resolves a path.
    if let Some(rest) = t.strip_prefix("//?/") {
        t = rest.to_string();
    }
    while t.len() > 1 && t.ends_with('/') {
        t.pop();
    }
    if cfg!(any(windows, target_os = "macos")) {
        t.make_ascii_lowercase();
    }
    t
}

/// The path as the file system itself spells it, folded. A folder reached through a link, or written with a
/// Windows short name such as `PROGRA~1`, has more than one spelling; this is the one they all resolve to.
fn real(p: &str) -> Option<String> {
    std::fs::canonicalize(p).ok().map(|c| fold(&c.to_string_lossy()))
}

fn under(path: &str, root: &str) -> bool {
    path == root || (path.len() > root.len() && path.starts_with(root) && path.as_bytes()[root.len()] == b'/')
}

fn base(folded: &str) -> &str {
    folded.rsplit('/').next().unwrap_or(folded)
}

/// Folders too general to be a project: a drive, the home folder, and the usual places projects are kept in.
pub fn broad(folded: &str) -> bool {
    let h = fold(&home().to_string_lossy());
    // A drive (`d:`), the root, a top-level folder such as `/opt`, or the home folder itself.
    let depth = folded.matches('/').count();
    if depth < 1 || folded == "/" || (folded.starts_with('/') && depth == 1) || folded == h {
        return true;
    }
    const SHELVES: [&str; 12] =
        ["desktop", "documents", "downloads", "onedrive", "source", "source/repos", "projects", "repos", "code", "dev", "src", "github"];
    if !h.is_empty() && SHELVES.iter().any(|n| folded == format!("{h}/{n}")) {
        return true;
    }
    // `/home/me`, `/Users/me`, `/mnt/c`: one level below a folder that only holds other people's homes or drives.
    ["/home/", "/users/", "/mnt/"].iter().any(|p| folded.to_lowercase().starts_with(p) && depth == 2)
}

/// A name with everything but letters and digits turned into single dashes, the way Cursor names its folders.
fn dashed(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// A project folder and the folder inside it that the user is in, each in one spelling.
struct Place {
    root: String,
    cwd: String,
}

impl Place {
    fn holds(&self, c: &str) -> bool {
        if broad(&self.root) {
            return c == self.root;
        }
        under(c, &self.root) || (under(&self.cwd, c) && !broad(c))
    }
}

pub struct Scope {
    /// The project folder, as the user would write it.
    pub root: String,
    /// As given by the system, and as the file system resolves it. Usually the same.
    typed: Place,
    resolved: Option<Place>,
    seen: RefCell<HashMap<String, Option<String>>>,
    /// Other spellings of the project folder that turned up in logs, learned as chats are matched.
    aliases: RefCell<Vec<String>>,
}

/// The project around `dir`.
pub fn at(dir: &Path) -> Scope {
    let cwd = dir.to_string_lossy().to_string();
    let git = dir.ancestors().find(|a| a.join(".git").exists()).map(|a| a.to_string_lossy().to_string());
    let root = git.filter(|g| !broad(&fold(g))).unwrap_or_else(|| cwd.clone());
    let typed = Place { root: fold(&root), cwd: fold(&cwd) };
    let resolved = match (real(&root), real(&cwd)) {
        (Some(r), Some(c)) if r != typed.root || c != typed.cwd => Some(Place { root: r, cwd: c }),
        _ => None,
    };
    Scope { root, typed, resolved, seen: RefCell::new(HashMap::new()), aliases: RefCell::new(Vec::new()) }
}

/// The project around the current folder.
pub fn here() -> Scope {
    at(&std::env::current_dir().unwrap_or_default())
}

impl Scope {
    pub fn holds(&self, s: &Session) -> bool {
        let c = fold(&s.cwd);
        if c.is_empty() {
            // No working folder in the log (a Cursor chat that changed no files): only its folder name is known.
            let name = dashed(&s.project);
            let fits = |root: &str| {
                let want = dashed(root);
                !want.is_empty() && (name == want || name.starts_with(&format!("{want}-")))
            };
            return fits(&self.typed.root) || self.resolved.as_ref().is_some_and(|p| fits(&p.root));
        }
        if self.typed.holds(&c) || self.resolved.as_ref().is_some_and(|p| p.holds(&c)) {
            return true;
        }
        // The log may spell the folder another way: through a link, or with a Windows short name. Resolving a
        // path costs a system call, so only try for folders that share a name with this project.
        let names = [base(&self.typed.root), base(&self.typed.cwd)];
        let related = names.iter().any(|n| !n.is_empty() && (c.contains(n) || self.typed.cwd.contains(base(&c))));
        if !related {
            return false;
        }
        let r = self.seen.borrow_mut().entry(c.clone()).or_insert_with(|| real(&s.cwd)).clone();
        let Some(r) = r.filter(|r| *r != c) else { return false };
        let place = [Some(&self.typed), self.resolved.as_ref()].into_iter().flatten().find(|p| p.holds(&r));
        if let Some(p) = place {
            // Remember how this log spells the project folder, so the files it names can be recognised too.
            if let Some(tail) = r.strip_prefix(p.root.as_str()) {
                if let Some(alias) = c.strip_suffix(tail) {
                    let mut known = self.aliases.borrow_mut();
                    if !known.iter().any(|a| a == alias) {
                        known.push(alias.to_string());
                    }
                }
            }
        }
        place.is_some()
    }

    fn roots(&self) -> Vec<String> {
        let mut v = vec![self.typed.root.clone()];
        v.extend(self.resolved.as_ref().map(|p| p.root.clone()));
        v.extend(self.aliases.borrow().iter().cloned());
        v
    }

    /// A path inside the project, written relative to it. Other paths come back unchanged.
    pub fn relative<'a>(&self, path: &'a str) -> &'a str {
        let f = fold(path);
        // Folding trimmed or shortened the path: its offsets no longer match, so leave it whole.
        if f.len() != path.len() {
            return path;
        }
        for root in self.roots() {
            if under(&f, &root) && f.len() > root.len() {
                // `fold` only changes separators and case, so byte offsets still line up.
                return path.get(root.len() + 1..).unwrap_or(path);
            }
        }
        path
    }

    /// True if the path is inside this project.
    pub fn contains(&self, path: &str) -> bool {
        let f = fold(path);
        self.roots().iter().any(|r| under(&f, r))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(cwd: &str, project: &str) -> Session {
        Session { cwd: cwd.to_string(), project: project.to_string(), ..Default::default() }
    }

    fn scope(root: &str, cwd: &str) -> Scope {
        Scope {
            root: root.to_string(),
            typed: Place { root: fold(root), cwd: fold(cwd) },
            resolved: None,
            seen: RefCell::new(HashMap::new()),
            aliases: RefCell::new(Vec::new()),
        }
    }

    #[test]
    fn chats_started_in_or_below_the_project_belong_to_it() {
        let sc = scope("/work/tidewatch", "/work/tidewatch/src");
        assert!(sc.holds(&session("/work/tidewatch", "")));
        assert!(sc.holds(&session("/work/tidewatch/docs", "")));
        assert!(!sc.holds(&session("/work/tidewatch-old", "")));
        assert!(!sc.holds(&session("/work/other", "")));
    }

    #[test]
    fn a_chat_started_above_counts_unless_that_folder_is_too_general() {
        let sc = scope("/work/mono/app/api", "/work/mono/app/api");
        assert!(sc.holds(&session("/work/mono/app", "")));
        assert!(!sc.holds(&session("/work", "")));
    }

    #[test]
    fn cursor_chats_without_files_match_on_the_folder_name() {
        let sc = scope("/work/tide-watch", "/work/tide-watch");
        assert!(sc.holds(&session("", "work-tide-watch")));
        assert!(sc.holds(&session("", "work-tide-watch-web")));
        assert!(!sc.holds(&session("", "work-tide")));
    }

    #[test]
    fn paths_fold_to_one_spelling() {
        assert_eq!(fold("a\\b\\"), "a/b");
        assert_eq!(fold("\\\\?\\C:\\x"), fold("C:\\x"));
        assert_eq!(dashed("D:\\My Work\\tide_watch"), "d-my-work-tide-watch");
        assert_eq!(scope("/w/p", "/w/p").relative("/w/p/src/a.rs"), "src/a.rs");
        assert_eq!(scope("/w/p", "/w/p").relative("/elsewhere/a.rs"), "/elsewhere/a.rs");
        assert!(scope("/w/p", "/w/p").contains("/w/p/a") && !scope("/w/p", "/w/p").contains("/w/pp/a"));
    }

    #[test]
    fn a_folder_reached_by_another_spelling_is_the_same_project() {
        // The scope resolves to the real folder; a log that names it through `.` segments must still match.
        let dir = std::env::temp_dir().join(format!("ttk-scope-{}", std::process::id()));
        let inner = dir.join("proj");
        std::fs::create_dir_all(&inner).unwrap();
        let sc = at(&inner);
        let odd = dir.join(".").join("proj").to_string_lossy().to_string();
        assert!(sc.holds(&session(&odd, "")) || fold(&odd) == fold(&inner.to_string_lossy()));
        assert!(sc.holds(&session(&inner.to_string_lossy(), "")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
