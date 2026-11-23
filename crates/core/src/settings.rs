//! Every user choice, kept as plain `key=value` lines in `settings.txt` in the data folder.

use crate::agents;
use crate::paths::data_dir;
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Clone)]
pub struct Settings {
    pub intro_seen: bool,
    pub vault: bool,
    pub vault_dir: String,
    /// Whether the vault keeps each agent's transcripts, in the order of `agents::ALL`.
    pub agents: Vec<bool>,
    pub interval_min: u32,
    pub autostart: bool,
    pub tray_close: bool,
    pub notify: bool,
    pub redact: bool,
    pub noise: bool,
    pub roots: Vec<String>,
    pub win: Option<(i32, i32, i32, i32)>,
    pub maximized: bool,
    pub tab: usize,
    /// How many kept transcripts had lost their original at the last backup, to notice new deletions.
    pub orphans: usize,
    pub last_backup: i64,
    /// Ask GitHub once a week whether a newer version has been published. Off unless the user turns it on.
    pub update_check: bool,
    /// When the app last asked, in unix milliseconds.
    pub last_update_check: i64,
    /// Lines this version does not understand. They are written back unchanged, so settings saved by a
    /// newer version survive a downgrade.
    pub unknown: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            intro_seen: false,
            vault: false,
            vault_dir: String::new(),
            agents: vec![true; agents::count()],
            interval_min: 15,
            autostart: false,
            tray_close: false,
            notify: true,
            redact: false,
            noise: false,
            roots: Vec::new(),
            win: None,
            maximized: false,
            tab: 1,
            orphans: 0,
            last_backup: 0,
            update_check: false,
            last_update_check: 0,
            unknown: Vec::new(),
        }
    }
}

pub const INTERVALS: [u32; 5] = [5, 15, 60, 360, 1440];

static CURRENT: Mutex<Option<(Settings, Option<std::time::SystemTime>)>> = Mutex::new(None);

fn path() -> PathBuf {
    data_dir().join("settings.txt")
}

fn parse(t: &str) -> Settings {
    let mut s = Settings::default();
    for l in t.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        let on = v == "1";
        match k {
            "intro" => s.intro_seen = on,
            "vault" => s.vault = on,
            "vault_dir" => s.vault_dir = v.to_string(),
            // Written by versions before 0.3: one digit each for Claude Code, Codex and Cursor.
            "agents" => {
                for (i, c) in v.chars().take(s.agents.len()).enumerate() {
                    s.agents[i] = c == '1';
                }
            }
            "interval" => s.interval_min = v.parse().unwrap_or(15).max(1),
            "autostart" => s.autostart = on,
            "tray_close" => s.tray_close = on,
            "notify" => s.notify = on,
            "redact" => s.redact = on,
            "noise" => s.noise = on,
            "root" => s.roots.push(v.to_string()),
            "win" => {
                let n: Vec<i32> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                if n.len() == 4 {
                    s.win = Some((n[0], n[1], n[2], n[3]));
                }
            }
            "max" => s.maximized = on,
            "tab" => s.tab = v.parse().unwrap_or(1),
            "orphans" => s.orphans = v.parse().unwrap_or(0),
            "last_backup" => s.last_backup = v.parse().unwrap_or(0),
            "update_check" => s.update_check = on,
            "last_update_check" => s.last_update_check = v.parse().unwrap_or(0),
            _ => match k.strip_prefix("agent.").and_then(agents::by_id) {
                Some(a) => s.agents[a as usize] = on,
                None => s.unknown.push(l.to_string()),
            },
        }
    }
    s
}

fn render(s: &Settings) -> String {
    let b = |x: bool| if x { "1" } else { "0" };
    let mut t = format!(
        "intro={}\nvault={}\nvault_dir={}\ninterval={}\nautostart={}\ntray_close={}\nnotify={}\nredact={}\nnoise={}\nmax={}\ntab={}\norphans={}\nlast_backup={}\n",
        b(s.intro_seen),
        b(s.vault),
        s.vault_dir,
        s.interval_min,
        b(s.autostart),
        b(s.tray_close),
        b(s.notify),
        b(s.redact),
        b(s.noise),
        b(s.maximized),
        s.tab,
        s.orphans,
        s.last_backup
    );
    t.push_str(&format!("update_check={}\nlast_update_check={}\n", b(s.update_check), s.last_update_check));
    for (i, a) in agents::ALL.iter().enumerate() {
        t.push_str(&format!("agent.{}={}\n", a.id, b(s.agents.get(i).copied().unwrap_or(true))));
    }
    if let Some((x, y, w, h)) = s.win {
        t.push_str(&format!("win={x},{y},{w},{h}\n"));
    }
    for r in &s.roots {
        t.push_str(&format!("root={r}\n"));
    }
    for u in &s.unknown {
        t.push_str(u);
        t.push('\n');
    }
    t
}

/// When the settings file was last written, to notice a change made by another process.
fn stamp() -> Option<std::time::SystemTime> {
    std::fs::metadata(path()).and_then(|m| m.modified()).ok()
}

/// The current settings. They are read from disk again whenever the file has changed, so a choice made with
/// `ttk` while the app runs is seen by the app, and is not undone by its next save.
pub fn get() -> Settings {
    let now = stamp();
    let mut g = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    match &*g {
        Some((s, at)) if *at == now => s.clone(),
        _ => {
            let s = parse(&std::fs::read_to_string(path()).unwrap_or_default());
            *g = Some((s.clone(), now));
            s
        }
    }
}

/// Changes settings and saves them right away. The change is made to what is on disk at that moment.
pub fn update(f: impl FnOnce(&mut Settings)) -> Settings {
    let mut s = get();
    f(&mut s);
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    // A per-process temp name, so the window and the command line can both save without colliding.
    let tmp = dir.join(format!("settings.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, render(&s)).is_ok() && std::fs::rename(&tmp, path()).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some((s.clone(), stamp()));
    s
}

#[cfg(test)]
mod tests {
    use crate::agents;

    #[test]
    fn round_trips() {
        let mut on = vec![true; agents::COUNT];
        on[agents::CODEX as usize] = false;
        let s = super::Settings {
            vault: true,
            agents: on.clone(),
            roots: vec!["D:\\backup".into()],
            win: Some((1, 2, 900, 600)),
            update_check: true,
            last_update_check: 1_763_000_000_000,
            ..Default::default()
        };
        let back = super::parse(&super::render(&s));
        assert!(back.vault);
        assert!(back.update_check);
        assert_eq!(back.last_update_check, 1_763_000_000_000);
        assert_eq!(back.agents, on);
        assert_eq!(back.roots, s.roots);
        assert_eq!(back.win, s.win);
    }

    #[test]
    fn reads_old_files_and_keeps_unknown_lines() {
        // Versions before 0.3 wrote one digit each for Claude Code, Codex and Cursor. Agents added since are on.
        let s = super::parse("vault=1\nagents=101\nfuture_option=7\n");
        let mut want = vec![true; agents::COUNT];
        want[agents::CODEX as usize] = false;
        assert_eq!(s.agents, want);
        assert_eq!(s.unknown, vec!["future_option=7"]);
        assert!(super::render(&s).contains("future_option=7\n"));
    }
}
