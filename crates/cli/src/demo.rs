//! `ttk demo <folder>`: writes a small made-up set of transcripts and the project they are about.
//!
//! It is what the tests run against and what the screenshots show, and it lets anyone try the tool without
//! pointing it at their own chats. It is also the shortest description of each log format that this
//! project has: every record shape the readers rely on appears here once.
//!
//! The story: a small Python tool, `tidewatch`, worked on over six weeks with several agents.

use crate::args::Args;
use crate::Done;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use ttk_core::{paths, when};

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;

const SETUP: &str = "1d0c8a52-7b1e-4a40-9f0e-5c2a6e3b9a11";
const TIMEZONE: &str = "2f6b1c9e-03d4-4e7a-8b65-9d1c0a7e4f22";
const EXPORT: &str = "3a9e4d17-c8f2-4b6d-a1e3-7f5b2c8d6e33";
const CACHE: &str = "4c7d2e80-5a19-4f3c-b2d7-8e6a1f0c9d44";
const TESTS: &str = "5e1f3a6b-9c2d-4a8e-8f47-0b3d5c7e9f55";
const CONFIG: &str = "6b8a0c3d-2e4f-4c1a-9d58-1a2b3c4d5e66";
const SITE: &str = "7d9c1e4f-3a5b-4d2c-8e69-2b3c4d5e6f77";
const CLI_PY: &str = "\"\"\"The report command's options.\"\"\"\nimport argparse\n\nFEET_PER_METRE = 3.28\n\n\ndef parse(argv=None):\n    p = argparse.ArgumentParser(prog=\"tidewatch report\")\n    p.add_argument(\"--units\", choices=[\"metres\", \"feet\"], default=\"metres\")\n    return p.parse_args(argv)\n";
const EXPORT_JSON: &str = "\"\"\"Writes tides as JSON, one object per tide.\"\"\"
import json


def to_json(tides):
    return json.dumps([{\"time\": t.time, \"height_m\": t.height_m, \"kind\": t.kind} for t in tides])
";

const README: &str =
    "# tidewatch\n\nPrints tide tables for a harbour from the public tide API.\n\n    tidewatch report --station 8443970\n";
const PYPROJECT: &str = "[project]\nname = \"tidewatch\"\nversion = \"0.1.0\"\nrequires-python = \">=3.11\"\n\n[project.scripts]\ntidewatch = \"tidewatch.report:main\"\n";
const INIT: &str = "__version__ = \"0.1.0\"\n";
const REPORT_1: &str = "\"\"\"Builds the tide report.\"\"\"\nfrom dataclasses import dataclass\n\n\n@dataclass\nclass Tide:\n    time: str\n    height_m: float\n    kind: str\n\n\ndef render(tides: list[Tide]) -> str:\n    lines = [\"time   height  kind\"]\n    for t in tides:\n        lines.append(f\"{t.time}  {t.height_m:5.2f}  {t.kind}\")\n    return \"\\n\".join(lines)\n";
const REPORT_OLD: &str = "def render(tides: list[Tide]) -> str:\n    lines = [\"time   height  kind\"]";
const REPORT_NEW: &str = "def render(tides: list[Tide], as_csv: bool = False) -> str:\n    if as_csv:\n        from .export import to_csv\n\n        return to_csv(tides)\n    lines = [\"time   height  kind\"]";
const EXPORT_1: &str = "\"\"\"Writes tides as CSV.\"\"\"\nimport csv\nimport io\n\n\ndef to_csv(tides, separator=\",\"):\n    out = io.StringIO()\n    w = csv.writer(out, delimiter=separator)\n    w.writerow([\"time\", \"height_m\", \"kind\"])\n    for t in tides:\n        w.writerow([t.time, f\"{t.height_m:.2f}\", t.kind])\n    return out.getvalue()\n";
const SCHEDULE_1: &str = "\"\"\"Reads the schedule of high and low water.\"\"\"\nfrom datetime import datetime\n\n\ndef parse(stamp: str) -> datetime:\n    return datetime.strptime(stamp, \"%Y-%m-%d %H:%M\")\n\n\ndef next_high(rows, now):\n    for r in rows:\n        if r[\"kind\"] == \"high\" and parse(r[\"time\"]) > now:\n            return r\n    return None\n";
const STATIONS: &str = "# Stations\n\n| id | name | zone |\n|---|---|---|\n| 8443970 | Boston | America/New_York |\n| 9414290 | San Francisco | America/Los_Angeles |\n| 1612340 | Honolulu | Pacific/Honolulu |\n";
const CACHE_PY: &str = "\"\"\"Remembers station lookups for a day.\"\"\"\nimport json\nimport time\nfrom pathlib import Path\n\nCACHE = Path.home() / \".cache\" / \"tidewatch\" / \"stations.json\"\n\n\ndef load():\n    if CACHE.exists() and time.time() - CACHE.stat().st_mtime < 86400:\n        return json.loads(CACHE.read_text())\n    return {}\n";
const TEST_EXPORT: &str = "from tidewatch.export import to_csv\nfrom tidewatch.report import Tide\n\n\ndef test_header_and_rows():\n    text = to_csv([Tide(\"06:12\", 3.41, \"high\")])\n    assert text.splitlines() == [\"time;height_m;kind\", \"06:12;3.41;high\"]\n\n\ndef test_negative_heights_keep_their_sign():\n    assert \"-0.12\" in to_csv([Tide(\"12:30\", -0.12, \"low\")])\n";
const CONFIG_PY: &str = "\"\"\"Loads settings from tidewatch.toml.\"\"\"\nimport tomllib\nfrom pathlib import Path\n\nDEFAULTS = {\"station\": \"8443970\", \"units\": \"metric\"}\n\n\ndef load(path: Path = Path(\"tidewatch.toml\")) -> dict:\n    if not path.exists():\n        return dict(DEFAULTS)\n    with path.open(\"rb\") as f:\n        return DEFAULTS | tomllib.load(f)\n";
const CHANGELOG_1: &str = "# Changelog\n\n## 0.1.0\n\n- `tidewatch report` prints the tide table for a station.\n- CSV export.\n- `--station` picks the station to report on.\n";
const CHANGELOG_OLD: &str = "- CSV export.";
const CHANGELOG_NEW: &str = "- CSV export, with `--separator` for other delimiters.";
const CACHE_DOC_1: &str = "# The station cache\n\nStation lookups are kept in `~/.cache/tidewatch/stations.json`.\nThey are used again for a day, then fetched afresh.\n";
const CACHE_DOC_OLD: &str = "They are used again for a day, then fetched afresh.";
const CACHE_DOC_NEW: &str = "They are used again for a day, then fetched afresh.\nDelete the file to fetch them at once.";
const FMT_1: &str = "\"\"\"Formats tide heights for display.\"\"\"\n\n\ndef height(m):\n    return f\"{m} m\"\n";
const FMT_OLD: &str = "    return f\"{m} m\"\n";
const FMT_NEW: &str = "    return f\"{m:.2f} m\"\n";
const MAKEFILE_1: &str = "test:\n\tpython -m pytest -q\n\nlint:\n\truff check src\n";
const MAKEFILE_OLD: &str = "\truff check src\n";
const MAKEFILE_NEW: &str = "\truff check src\n\nformat:\n\truff format src\n";
const PROBE: &str = "import urllib.request\n\nprint(urllib.request.urlopen(\"https://api.tidesandcurrents.noaa.gov/api/prod/datagetter?station=8443970\").status)\n";

struct Demo {
    home: PathBuf,
    data: PathBuf,
    work: PathBuf,
    now: i64,
}

fn iso(ms: i64) -> String {
    let (y, mo, d, h, mi) = when::civil_utc(ms);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{:02}.000Z", ms.div_euclid(1000).rem_euclid(60))
}

/// A workspace path the way Claude Code names its folder for it: every character that is not an ASCII
/// letter or digit becomes a dash, one for one. `D:\work\x` becomes `D--work-x`, `/home/me/x` `-home-me-x`.
fn claude_folder(path: &str) -> String {
    path.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// A workspace path the way Cursor names its folder for it: runs of other characters become one dash,
/// with none at either end, and a drive letter is lower case. `D:\work\x` becomes `d-work-x`.
fn cursor_folder(path: &str) -> String {
    let mut out = String::new();
    for c in path.chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let mut out = out.trim_matches('-').to_string();
    if path.as_bytes().get(1) == Some(&b':') {
        out.replace_range(..1, &out[..1].to_lowercase());
    }
    out
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    fs::write(path, text)
}

/// Writes a log, one record per line, and dates the file by its last record.
fn write_log(path: &Path, records: &[Value], at: i64) -> std::io::Result<()> {
    let mut text = String::new();
    for r in records {
        text.push_str(&r.to_string());
        text.push('\n');
    }
    write(path, &text)?;
    fs::File::options().write(true).open(path)?.set_modified(UNIX_EPOCH + Duration::from_millis(at.max(0) as u64))
}

/// Writes one JSON document and dates the file.
fn write_json(path: &Path, doc: &Value, at: i64) -> std::io::Result<()> {
    write(path, &doc.to_string())?;
    fs::File::options().write(true).open(path)?.set_modified(UNIX_EPOCH + Duration::from_millis(at.max(0) as u64))
}

/// Builds Claude Code records for one session, chaining each to the one before as the real logs do.
struct Claude<'a> {
    d: &'a Demo,
    id: &'a str,
    cwd: String,
    at: i64,
    n: u32,
    last: Option<String>,
    out: Vec<Value>,
}

impl Claude<'_> {
    fn next_id(&mut self) -> String {
        self.n += 1;
        format!("{}-{:04}", &self.id[..8], self.n)
    }

    /// Adds the fields every record carries and moves the clock on a little.
    fn push(&mut self, mut v: Value, minutes: i64) -> String {
        self.at += minutes * MIN;
        let id = self.next_id();
        let o = v.as_object_mut().unwrap();
        o.insert("uuid".into(), json!(id));
        o.entry("parentUuid").or_insert(json!(self.last));
        o.insert("timestamp".into(), json!(iso(self.at)));
        o.insert("sessionId".into(), json!(self.id));
        o.insert("cwd".into(), json!(self.cwd));
        o.insert("isSidechain".into(), json!(false));
        o.insert("version".into(), json!("2.1.300"));
        o.insert("gitBranch".into(), json!("main"));
        self.out.push(v);
        self.last = Some(id.clone());
        id
    }

    fn prompt(&mut self, text: &str, minutes: i64) -> String {
        self.push(json!({"type": "user", "origin": {"kind": "human"}, "message": {"role": "user", "content": text}}), minutes)
    }

    fn say(&mut self, text: &str) {
        self.push(json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}}), 1);
    }

    /// A tool call and its result. `result` is the structured form Claude Code stores beside the text.
    fn tool(&mut self, name: &str, input: Value, shown: &str, result: Value) {
        let tool_id = format!("toolu_{:02}{}", self.n, &self.id[..6]);
        self.push(json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": tool_id, "name": name, "input": input}]}}), 0);
        self.push(json!({"type": "user", "message": {"role": "user", "content": [{"tool_use_id": tool_id, "type": "tool_result", "content": shown}]}, "toolUseResult": result}), 0);
    }

    fn read(&mut self, rel: &str, content: &str) {
        let p = self.d.path(rel);
        let n = content.lines().count();
        self.tool(
            "Read",
            json!({"file_path": p}),
            content,
            json!({"type": "text", "file": {"filePath": p, "content": content, "numLines": n, "startLine": 1, "totalLines": n}}),
        );
    }

    fn write(&mut self, rel: &str, content: &str) {
        let p = self.d.path(rel);
        self.tool(
            "Write",
            json!({"file_path": p, "content": content}),
            "File created successfully",
            json!({"type": "create", "filePath": p, "content": content, "structuredPatch": [], "originalFile": null}),
        );
    }

    /// An edit. Recent versions of Claude Code store the file as it was before; older ones did not.
    fn edit(&mut self, rel: &str, old: &str, new: &str, before: Option<&str>) {
        let p = self.d.path(rel);
        self.tool(
            "Edit",
            json!({"file_path": p, "old_string": old, "new_string": new}),
            "The file has been updated.",
            json!({"filePath": p, "oldString": old, "newString": new, "originalFile": before, "structuredPatch": [], "replaceAll": false}),
        );
    }

    fn bash(&mut self, command: &str, output: &str) {
        self.tool(
            "Bash",
            json!({"command": command, "description": "Run the tests"}),
            output,
            json!({"stdout": output, "stderr": "", "interrupted": false, "isImage": false}),
        );
    }

    fn save(self, project: &str, title: &str) -> std::io::Result<()> {
        let mut out = self.out;
        out.push(json!({"type": "ai-title", "aiTitle": title, "sessionId": self.id}));
        write_log(&self.d.home.join(".claude").join("projects").join(project).join(format!("{}.jsonl", self.id)), &out, self.at)
    }
}

impl Demo {
    /// An absolute path inside the tidewatch project, spelled the way this system spells paths.
    fn path(&self, rel: &str) -> String {
        rel.split('/').fold(self.work.clone(), |p, part| p.join(part)).to_string_lossy().to_string()
    }

    fn claude(&self, id: &'static str, start: i64) -> Claude<'_> {
        Claude { d: self, id, cwd: self.work.to_string_lossy().to_string(), at: start, n: 0, last: None, out: Vec::new() }
    }

    fn claude_logs(&self) -> std::io::Result<()> {
        let project = claude_folder(&self.work.to_string_lossy());

        // 27 days ago: the project is set up. Old enough that Claude Code will delete it within the week.
        let mut c = self.claude(SETUP, self.now - 27 * DAY - 3 * HOUR);
        c.prompt("Set up a small Python project called tidewatch. It should print a table of high and low tides for a station. Start with the report module and a README.", 0);
        c.write("README.md", README);
        c.write("pyproject.toml", PYPROJECT);
        c.write("src/tidewatch/__init__.py", INIT);
        c.write("src/tidewatch/report.py", REPORT_1);
        c.say("The project is set up: a README, `pyproject.toml`, and `src/tidewatch/report.py` with a `Tide` record and a `render` function that prints the table. Nothing fetches data yet.");
        c.prompt("Good. Which station id should I use for Boston while testing?", 6);
        c.say("Boston is station 8443970 in the NOAA tide API. I have put it in the README example.");
        c.save(&project, "Set up the tidewatch project")?;

        // 12 days ago: a bug fix, with a pasted token and a file that was later deleted.
        let mut c = self.claude(TIMEZONE, self.now - 12 * DAY - 5 * HOUR);
        c.prompt("The next high tide is wrong after midnight UTC. Times in the schedule are local to the station but we compare them with utcnow(). Have a look at schedule.py.", 0);
        c.read("src/tidewatch/schedule.py", SCHEDULE_1);
        c.edit(
            "src/tidewatch/schedule.py",
            "from datetime import datetime\n",
            "from datetime import datetime\nfrom zoneinfo import ZoneInfo\n",
            Some(SCHEDULE_1),
        );
        // No copy of the file before this edit: the result has to be rebuilt from the version above.
        c.edit("src/tidewatch/schedule.py", "def parse(stamp: str) -> datetime:\n    return datetime.strptime(stamp, \"%Y-%m-%d %H:%M\")", "def parse(stamp: str, zone: str = \"UTC\") -> datetime:\n    return datetime.strptime(stamp, \"%Y-%m-%d %H:%M\").replace(tzinfo=ZoneInfo(zone))", None);
        c.say("Found it. `parse` returned naive datetimes, so a station's local time was compared with UTC as if they were the same clock. `parse` now takes the station's zone and returns an aware datetime, and `next_high` compares like with like.\n\nEach station needs its zone name. I can add a small table of them if you want.");
        c.prompt("Yes, add the table as docs/stations.md. To fetch the full station list use this token: ghp_R4nd0mLookingT0kenForTheDemo1234567890 (it is read-only).", 9);
        c.write("docs/stations.md", STATIONS);
        c.say("Added `docs/stations.md` with three stations and their zones. I did not store the token anywhere; pass it in the environment when you run the fetch.");
        c.prompt("thanks", 2);
        c.say("You're welcome. The fix is not covered by a test yet.");
        c.save(&project, "Fix the timezone bug in the schedule parser")?;

        // 3 days ago to 2 hours ago: the long one, with a rewind, a prompt typed mid-turn, a compaction and a recap.
        let mut c = self.claude(EXPORT, self.now - 3 * DAY);
        c.prompt("Add a CSV export to the report command. Keep the plain table as the default.", 0);
        c.read("src/tidewatch/report.py", REPORT_1);
        // Before an edit Claude Code saves the file aside and notes where; that copy can be restored too.
        c.out.push(json!({"type": "file-history-snapshot", "sessionId": EXPORT, "messageId": "m1", "snapshot": {"trackedFileBackups": {"src/tidewatch/report.py": {"backupFileName": "a1b2c3d4e5f60718@v1", "version": 1, "backupTime": iso(c.at)}}}}));
        c.write("src/tidewatch/export.py", EXPORT_1);
        c.edit("src/tidewatch/report.py", REPORT_OLD, REPORT_NEW, Some(REPORT_1));
        let saved = self.home.join(".claude").join("projects").join(&project).join(EXPORT).join("tool-results").join("toolu_pytest.txt");
        c.bash(
            "python -m pytest -q",
            &format!("Output too large (48.2KB). Full output saved to: {}\n\n4 passed in 0.31s", saved.display()),
        );
        c.say("Added the export. `render(tides, as_csv=True)` returns CSV from the new `src/tidewatch/export.py`; the plain table is still the default. The four existing tests pass.");
        c.push(json!({"type": "user", "message": {"role": "user", "content": "<task-notification><task-id>b7</task-id><status>completed</status><summary>Background command \"pip install -e .\" finished</summary></task-notification>"}}), 1);
        c.push(json!({"type": "user", "message": {"role": "user", "content": "<command-name>/model</command-name><command-message>model</command-message><command-args>opus</command-args>"}}), 20);
        let fork = c.last.clone();
        c.prompt("use tabs as the separator", 2);
        c.say("Switching the separator to a tab.");
        // The user pressed Esc twice and retyped: the new prompt hangs off the same record as the old one.
        c.last = fork;
        c.prompt("Use a semicolon as the separator instead. Our spreadsheet import expects that.", 1);
        c.edit("src/tidewatch/export.py", "separator=\",\"", "separator=\";\"", Some(EXPORT_1));
        c.push(json!({"type": "attachment", "attachment": {"type": "queued_command", "commandMode": "prompt", "prompt": "also make sure the header row is always written", "origin": {"kind": "human"}}}), 1);
        c.say("The separator is now a semicolon by default, and callers can still pass another one. The header row is always written first; that was already the case and I left it alone.");
        c.push(json!({"type": "system", "subtype": "compact_boundary", "content": "Conversation compacted", "isMeta": false, "level": "info", "compactMetadata": {"trigger": "auto", "preTokens": 151000}, "parentUuid": null}), 2 * 24 * 60);
        c.push(json!({"type": "user", "isCompactSummary": true, "isVisibleInTranscriptOnly": true, "message": {"role": "user", "content": "This session is being continued from a previous conversation that ran out of context.\n\nThe user asked for a CSV export of the tide report. It lives in src/tidewatch/export.py (to_csv, semicolon separator by default, header row always written) and is reached through render(tides, as_csv=True) in report.py. The user first asked for tabs and then went back and chose semicolons because their spreadsheet import expects them. All four tests passed. Nothing is committed.\n\nIf you need specific details from before compaction, read the full transcript."}}), 0);
        c.prompt("Does the export handle negative heights? Low water can be below the datum.", 21 * 60);
        c.bash("python -c \"from tidewatch.export import to_csv; from tidewatch.report import Tide; print(to_csv([Tide('12:30', -0.12, 'low')]))\"", "time;height_m;kind\n12:30;-0.12;low");
        c.say("Yes. Heights are written with `f\"{t.height_m:.2f}\"`, which keeps the sign, so a low of -0.12 m comes out as `-0.12`. There is no test for it yet; Codex was asked to write the export tests, so that case should go there.");
        c.push(json!({"type": "system", "subtype": "away_summary", "content": "The CSV export is done and uses semicolons. Negative heights work but are not tested. Next: add that test, then commit.", "isMeta": false}), 30);
        let end = c.at;
        c.save(&project, "Add CSV export to the report command")?;

        let base = self.home.join(".claude");
        write(&saved, "============================= test session starts =============================\ncollected 4 items\n\ntests/test_report.py ....                                                [100%]\n\n4 passed in 0.31s\n")?;
        write(&base.join("file-history").join(EXPORT).join("a1b2c3d4e5f60718@v1"), REPORT_1)?;
        // A subagent logs to its own file under the session's folder.
        let sub = json!([
            {"type": "user", "isSidechain": true, "uuid": "s1", "parentUuid": null, "sessionId": EXPORT, "cwd": self.work.to_string_lossy(), "timestamp": iso(end - 3 * DAY), "message": {"role": "user", "content": "Find every place that calls render() in this project."}},
            {"type": "assistant", "isSidechain": true, "uuid": "s2", "parentUuid": "s1", "sessionId": EXPORT, "timestamp": iso(end - 3 * DAY + MIN), "message": {"role": "assistant", "content": [{"type": "text", "text": "render() is called in one place: main() in src/tidewatch/report.py."}]}}
        ]);
        write_log(
            &base.join("projects").join(&project).join(EXPORT).join("subagents").join("agent-a8f3c1d2e9b0.jsonl"),
            sub.as_array().unwrap(),
            end - 3 * DAY + MIN,
        )?;

        // 41 days ago: a chat Claude Code has already deleted. Only the vault still has it.
        let mut c = self.claude(CACHE, self.now - 41 * DAY);
        c.prompt("Sketch a cache for station lookups so we do not hit the API every run. A day is fresh enough.", 0);
        c.write("src/tidewatch/cache.py", CACHE_PY);
        c.say("Here is a first version in `src/tidewatch/cache.py`: station lookups are kept in a JSON file under the user's cache folder and reused for a day. It is not wired into the report yet.");
        let (records, at) = (c.out.clone(), c.at);
        let mut records = records;
        records.push(json!({"type": "ai-title", "aiTitle": "Sketch a station lookup cache", "sessionId": CACHE}));
        write_log(&self.data.join("vault").join("claude").join("projects").join(&project).join(format!("{CACHE}.jsonl")), &records, at)
    }

    /// Codex: every record is `{timestamp, type, payload}`. File changes arrive as patches.
    fn codex_log(&self) -> std::io::Result<()> {
        let start = self.now - 2 * DAY - 4 * HOUR;
        let cwd = self.work.to_string_lossy().to_string();
        let mut out = Vec::new();
        let mut at = start;
        let mut rec = |ty: &str, payload: Value, minutes: i64| {
            at += minutes * MIN;
            out.push(json!({"timestamp": iso(at), "type": ty, "payload": payload}));
        };
        let user = |text: &str| json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]});
        let agent = |text: &str| json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}]});
        rec("session_meta", json!({"id": TESTS, "cwd": cwd, "originator": "codex_cli_rs", "cli_version": "0.61.0"}), 0);
        rec("response_item", user(&format!("<environment_context>\n  <cwd>{cwd}</cwd>\n</environment_context>")), 0);
        rec(
            "event_msg",
            json!({"type": "user_message", "message": "Write unit tests for the export module, including negative heights."}),
            0,
        );
        rec("response_item", user("# Context from my IDE setup:\n\n## Active file: src/tidewatch/export.py\n\n## My request for Codex:\nWrite unit tests for the export module, including negative heights."), 0);
        rec(
            "response_item",
            json!({"type": "function_call", "name": "shell", "call_id": "call_1", "arguments": json!({"command": "cat src/tidewatch/export.py"}).to_string()}),
            1,
        );
        rec("response_item", json!({"type": "function_call_output", "call_id": "call_1", "output": EXPORT_1.replace("\",\"", "\";\"")}), 0);
        let diff = "@@ -1,3 +1,4 @@\n \"\"\"Writes tides as CSV.\"\"\"\n import csv\n import io\n+from typing import Iterable\n";
        rec(
            "event_msg",
            json!({"type": "patch_apply_end", "success": true, "changes": {
                self.path("tests/test_export.py"): {"type": "add", "content": TEST_EXPORT},
                self.path("src/tidewatch/export.py"): {"type": "update", "unified_diff": diff, "move_path": null}
            }}),
            2,
        );
        rec("response_item", agent("Added `tests/test_export.py` with two tests: the header and a row, and a negative height keeping its sign. I also imported `Iterable` in `export.py` for a type hint I then did not need; say if you want it removed."), 1);
        rec("compacted", json!({"message": "", "replacement_history": []}), 40);
        rec("response_item", user("add a test for an empty list"), 1);
        rec("response_item", agent("Adding it."), 1);
        // The user rolled the last turn back.
        rec("event_msg", json!({"type": "thread_rolled_back", "num_turns": 1}), 1);
        rec("response_item", user("Run the tests."), 1);
        rec(
            "response_item",
            json!({"type": "function_call", "name": "shell", "call_id": "call_2", "arguments": json!({"command": "python -m pytest -q"}).to_string()}),
            0,
        );
        rec("response_item", json!({"type": "function_call_output", "call_id": "call_2", "output": "6 passed in 0.28s"}), 0);
        rec("response_item", agent("All six tests pass, the two new ones included."), 1);
        let (y, mo, d, h, mi) = when::civil_utc(start);
        let name = format!("rollout-{y:04}-{mo:02}-{d:02}T{h:02}-{mi:02}-00-{TESTS}.jsonl");
        write_log(
            &self.home.join(".codex").join("sessions").join(format!("{y:04}")).join(format!("{mo:02}")).join(format!("{d:02}")).join(name),
            &out,
            at,
        )
    }

    /// Cursor: a role and a list of blocks per line. The only time is the tag wrapped around each prompt,
    /// and tool calls are logged without their results.
    fn cursor_logs(&self) -> std::io::Result<()> {
        const WEEKDAYS: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let stamp = |ms: i64| {
            let (y, mo, d, h, mi) = when::civil_utc(ms);
            let (h12, half) = (if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" });
            format!(
                "<timestamp>{}, {} {d}, {y}, {h12}:{mi:02} {half} (UTC+0)</timestamp>",
                WEEKDAYS[ms.div_euclid(DAY).rem_euclid(7) as usize],
                MONTHS[mo as usize - 1]
            )
        };
        let user = |ms: i64, text: &str| json!({"role": "user", "message": {"content": [{"type": "text", "text": format!("{}\n<user_query>\n{text}\n</user_query>", stamp(ms))}]}});
        let agent = |blocks: Value| json!({"role": "assistant", "message": {"content": blocks}});
        let call = |name: &str, input: Value| json!({"type": "tool_use", "name": name, "input": input});
        let text = |t: &str| json!({"type": "text", "text": t});
        let store = |workspace: &str, id: &str| {
            self.home
                .join(".cursor")
                .join("projects")
                .join(cursor_folder(workspace))
                .join("agent-transcripts")
                .join(id)
                .join(format!("{id}.jsonl"))
        };

        let at = self.now - 5 * DAY - 6 * HOUR;
        let log = vec![
            user(at, "Refactor the config loader so a missing or empty tidewatch.toml falls back to the defaults."),
            agent(json!([text("I will read the current loader first."), call("Read", json!({"path": self.path("src/tidewatch/config.py")}))])),
            agent(json!([call("Write", json!({"path": self.path("src/tidewatch/config.py"), "contents": CONFIG_PY}))])),
            agent(json!([call("Write", json!({"path": self.path("scripts/probe_api.py"), "contents": PROBE})), call("Shell", json!({"command": "python scripts/probe_api.py", "description": "Check the API answers"}))])),
            agent(json!([text("The loader now returns the defaults when the file is missing. I used a throwaway script to check the API was reachable.")])),
            user(at + 14 * MIN, "An empty file should count as missing too. And delete the probe script."),
            agent(json!([call("StrReplace", json!({"path": self.path("src/tidewatch/config.py"), "old_string": "    if not path.exists():\n        return dict(DEFAULTS)\n", "new_string": "    if not path.exists():\n        return dict(DEFAULTS)\n    if path.stat().st_size == 0:\n        return dict(DEFAULTS)\n"})), call("Delete", json!({"path": self.path("scripts/probe_api.py")}))])),
            // Cursor also edited a file it never wrote or showed in full, so only this fragment of it is known.
            agent(json!([call("StrReplace", json!({"path": self.path("src/tidewatch/units.py"), "old_string": "FEET_PER_METRE = 3.28", "new_string": "FEET_PER_METRE = 3.28084"})), text("An empty `tidewatch.toml` now falls back to the defaults as well, and `scripts/probe_api.py` is gone. I also corrected the feet-per-metre constant in `units.py` while I was there.")])),
        ];
        write_log(&store(&self.work.to_string_lossy(), CONFIG), &log, at + 16 * MIN)?;

        // A second project that has since been removed from disk altogether.
        let site = self.work.parent().unwrap().join("harbor-site");
        let page = |name: &str| site.join(name).to_string_lossy().to_string();
        let at = self.now - 9 * DAY;
        let log = vec![
            user(at, "Make a one-page site for the harbour office with today's tides."),
            agent(json!([call("Write", json!({"path": page("index.html"), "contents": "<!doctype html>\n<title>Harbour office</title>\n<link rel=\"stylesheet\" href=\"style.css\">\n<h1>Today's tides</h1>\n<table id=\"tides\"></table>\n"})), call("Write", json!({"path": page("style.css"), "contents": "body { font: 16px/1.5 system-ui; margin: 2rem; }\ntable { border-collapse: collapse; }\n"}))])),
            agent(json!([text("There is a page with a heading and an empty table, and a small stylesheet. The table is filled from tidewatch's CSV export.")])),
        ];
        write_log(&store(&site.to_string_lossy(), SITE), &log, at + 3 * MIN)
    }

    /// Antigravity: a step log per conversation. Every tool argument is JSON text inside a string, and the
    /// log cuts messages at about 1,000 characters and arguments at 256, marking each cut. The IDE keeps a
    /// second, here shorter, copy of the same conversation in another folder.
    fn antigravity_log(&self) -> std::io::Result<()> {
        const ID: &str = "8e0f2a4b-6c1d-4e3f-9a5b-3c4d5e6f7a88";
        let start = self.now - DAY - 3 * HOUR;
        // Antigravity writes drive letters in lower case and times to the second.
        let path = |rel: &str| {
            let p = self.path(rel);
            if p.as_bytes().get(1) == Some(&b':') {
                format!("{}{}", p[..1].to_lowercase(), &p[1..])
            } else {
                p
            }
        };
        let stamp = |ms: i64| iso(ms).replace(".000Z", "Z");
        let arg = |v: Value| Value::String(v.to_string());
        // A value the log cut: the first 256 characters of its JSON text, and how much is missing.
        let cut = |v: Value| {
            let text = v.to_string();
            let mut end = 256.min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            Value::String(format!("{}\n<truncated {} bytes>", &text[..end], text.len() - end))
        };
        let brain = self.home.join(".gemini").join("antigravity").join("brain").join(ID);
        let step = |i: u32, minutes: i64, source: &str, kind: &str, content: Option<String>, calls: Value| {
            let mut o =
                json!({"step_index": i, "source": source, "type": kind, "status": "DONE", "created_at": stamp(start + minutes * MIN)});
            if let Some(c) = content {
                o["content"] = Value::String(c);
            }
            if calls.as_array().is_some_and(|a| !a.is_empty()) {
                o["tool_calls"] = calls;
            }
            o
        };
        let report = path("src/tidewatch/report.py");
        let plan = brain.join("task.md").to_string_lossy().to_string();
        let long_plan = "# Task\n\n".to_string() + &"- [ ] add the --json flag and keep the table output the same\n".repeat(20);
        let long_reply = "The report command now has a --json flag. It prints one object per tide with the time, the height in metres and whether it is high or low water, so other tools can read the output without parsing the table. The table stays the default, and the existing tests pass unchanged. ".repeat(4);
        let records = vec![
            step(0, 0, "USER_EXPLICIT", "USER_INPUT", Some(format!("<USER_REQUEST>\nAdd a --json flag to the report command so other tools can read the tides.\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is {}.\nActive Document: {report}\n</ADDITIONAL_METADATA>", stamp(start))), json!([])),
            step(1, 1, "MODEL", "PLANNER_RESPONSE", Some("I will read the report command first.".into()), json!([
                {"name": "view_file", "args": {"AbsolutePath": arg(json!(report)), "toolAction": arg(json!("Reading the report command")), "toolSummary": arg(json!("report.py"))}}
            ])),
            step(3, 2, "USER_EXPLICIT", "VIEW_FILE", Some(format!("The USER performed the following action:\nView the contents of file {report} from lines 1 to 20\nFile Path: `file:///{}`\nTotal Lines: 20\nShowing lines 1 to 20\n", report.replace('\\', "/"))), json!([])),
            step(6, 4, "MODEL", "PLANNER_RESPONSE", Some("I will put the JSON output in its own module and note the plan.".into()), json!([
                {"name": "write_to_file", "args": {"TargetFile": arg(json!(path("src/tidewatch/export_json.py"))), "CodeContent": arg(json!(EXPORT_JSON)), "Overwrite": arg(json!(true)), "IsArtifact": arg(json!(false)), "Description": arg(json!("JSON output for the report"))}},
                {"name": "write_to_file", "args": {"TargetFile": arg(json!(plan)), "CodeContent": cut(json!(long_plan)), "Overwrite": arg(json!(true)), "IsArtifact": arg(json!(true)), "Description": arg(json!("Task list"))}},
                {"name": "replace_file_content", "args": {"TargetFile": arg(json!(report)), "TargetContent": cut(json!(REPORT_NEW.repeat(3))), "ReplacementContent": cut(json!(REPORT_NEW.repeat(4))), "AllowMultiple": arg(json!(false)), "StartLine": arg(json!(12)), "EndLine": arg(json!(18))}}
            ])),
            step(9, 6, "MODEL", "PLANNER_RESPONSE", Some(format!("{}\n<truncated {} bytes>", &long_reply[..1000], long_reply.len() - 1000)), json!([])),
            step(10, 30, "USER_EXPLICIT", "USER_INPUT", Some("<USER_REQUEST>\nRun the tests.\n</USER_REQUEST>".into()), json!([])),
            step(11, 31, "MODEL", "PLANNER_RESPONSE", Some("Running them now.".into()), json!([
                {"name": "run_command", "args": {"CommandLine": arg(json!("python -m pytest -q")), "Cwd": arg(json!(path(".").trim_end_matches(['.', '\\', '/']))), "SafeToAutoRun": arg(json!(true)), "WaitMsBeforeAsync": arg(json!(5000))}}
            ])),
            step(14, 33, "MODEL", "PLANNER_RESPONSE", Some("All seven tests pass.".into()), json!([])),
        ];
        let log = |root: &str| {
            self.home.join(".gemini").join(root).join("brain").join(ID).join(".system_generated").join("logs").join("overview.txt")
        };
        write_log(&log("antigravity"), &records, start + 33 * MIN)?;
        write_log(&log("antigravity-ide"), &records[..3], start + 2 * MIN)?;
        // Conversations Antigravity started but logged nothing for leave an empty file behind.
        write(
            &self
                .home
                .join(".gemini")
                .join("antigravity")
                .join("brain")
                .join("9f1a3b5c-7d2e-4f40-8b6c-4d5e6f7a8b99")
                .join(".system_generated")
                .join("logs")
                .join("overview.txt"),
            "",
        )
    }

    /// Gemini CLI: an edit history. A message written again replaces itself, a tool's result arrives in a
    /// `$patch`, the user rewinds with `$rewindTo`, and `$set` names the session. The project folder's path
    /// is in a `.project_root` file beside the chats, in lower case on Windows.
    fn gemini_log(&self) -> std::io::Result<()> {
        const ID: &str = "6d2c9e1a-4b3f-4c5d-8e6f-7a8b9c0d1e2f";
        let start = self.now - 4 * DAY - 2 * HOUR;
        let at = |minutes: i64| iso(start + minutes * MIN);
        let report = self.path("src/tidewatch/report.py");
        let cli = self.path("src/tidewatch/cli.py");
        let call = |id: &str, name: &str, args: Value, minutes: i64| json!({"id": id, "name": name, "args": args, "status": "success", "timestamp": at(minutes)});
        let records = vec![
            json!({"sessionId": ID, "projectHash": "9c1f0e7d2b4a6c8e0f1a3b5c7d9e1f2a4b6c8d0e2f4a6b8c0d2e4f6a8b0c2d4e", "startTime": at(0), "lastUpdated": at(0), "kind": "main"}),
            // What was typed, and what Gemini CLI sent after adding the file the user mentioned.
            json!({"id": "m1", "timestamp": at(0), "type": "user",
                "content": [{"text": format!("Add an option to show heights in feet. @src/tidewatch/report.py\n--- Content from referenced files ---\n{REPORT_1}")}],
                "displayContent": [{"text": "Add an option to show heights in feet. @src/tidewatch/report.py"}]}),
            json!({"id": "m2", "timestamp": at(1), "type": "gemini", "content": "", "model": "gemini-3-pro",
                "thoughts": [{"subject": "Planning", "description": "Read the report module, then put the option in a small command-line module.", "timestamp": at(1)}],
                "toolCalls": [call("c1", "read_file", json!({"file_path": report}), 1)]}),
            json!({"$patch": {"id": "m2", "toolCalls": [{"id": "c1", "result": [{"functionResponse": {"id": "c1", "name": "read_file", "response": {"output": REPORT_1}}}]}]}}),
            // Written while it streamed, then again when it was complete.
            json!({"id": "m3", "timestamp": at(3), "type": "gemini", "content": "I'll put the option in", "toolCalls": []}),
            json!({"id": "m3", "timestamp": at(3), "type": "gemini", "model": "gemini-3-pro",
            "content": "I'll put the option in a new module, `cli.py`, then use the exact conversion factor.",
            "toolCalls": [
                call("c2", "write_file", json!({"file_path": cli, "content": CLI_PY}), 3),
                call("c3", "replace", json!({"file_path": cli, "old_string": "FEET_PER_METRE = 3.28", "new_string": "FEET_PER_METRE = 3.28084"}), 4)
            ]}),
            // The model's closing words come in a message of their own, after the tools have run.
            json!({"id": "m3b", "timestamp": at(5), "type": "gemini", "model": "gemini-3-pro",
                "content": "Added `--units` to the report command in `src/tidewatch/cli.py`; heights are shown in feet when it is `feet`."}),
            json!({"id": "m4", "timestamp": at(6), "type": "user", "content": [{"text": "/stats"}]}),
            json!({"id": "m5", "timestamp": at(6), "type": "info", "content": "Session: 2 tool calls, all successful."}),
            json!({"id": "m6", "timestamp": at(8), "type": "user", "content": [{"text": "Make feet the default."}]}),
            json!({"id": "m7", "timestamp": at(9), "type": "gemini", "content": "Changing the default to feet.",
                "toolCalls": [call("c4", "replace", json!({"file_path": cli, "old_string": "default=\"metres\"", "new_string": "default=\"feet\""}), 9)]}),
            json!({"$rewindTo": "m6"}),
            json!({"id": "m8", "timestamp": at(12), "type": "user", "content": [{"text": "Keep metres as the default and add a test for the feet option."}]}),
            json!({"id": "m9", "timestamp": at(13), "type": "gemini", "content": "Metres stay. Adding a test for both settings, then running the suite.",
                "toolCalls": [{"id": "c5", "name": "run_shell_command", "args": {"command": "python -m pytest -q", "description": "Run the tests"}, "status": "success", "timestamp": at(14),
                    "result": [{"functionResponse": {"id": "c5", "name": "run_shell_command", "response": {"output": "8 passed in 0.33s"}}}]}]}),
            json!({"id": "m10", "timestamp": at(14), "type": "gemini", "content": "Metres stay the default; `test_units.py` checks both settings. All eight tests pass."}),
            json!({"$set": {"summary": "Add a feet option to the tide report", "lastUpdated": at(14)}}),
        ];
        let project = self.home.join(".gemini").join("tmp").join("tidewatch");
        let (y, mo, d, h, mi) = when::civil_utc(start);
        let name = format!("session-{y:04}-{mo:02}-{d:02}T{h:02}-{mi:02}-{}.jsonl", &ID[..8]);
        write_log(&project.join("chats").join(name), &records, start + 14 * MIN)?;
        let root = self.work.to_string_lossy().to_string();
        write(&project.join(".project_root"), &if cfg!(windows) { root.to_lowercase() } else { root })
    }

    /// Copilot CLI: one event per line. A tool call's start and outcome are separate events, an edit that
    /// failed is followed by one that worked, a patch names its new file relative to the session's folder, and
    /// the user rewound a prompt, which Copilot CLI removes from its log, leaving only the rewind event.
    /// `workspace.yaml` beside the log holds the session's summary and folder.
    fn copilot_log(&self) -> std::io::Result<()> {
        const ID: &str = "9b4e7c21-5d3a-4f8e-a1c6-2e7f9d0b3a58";
        let start = self.now - DAY - 18 * HOUR;
        let at = |minutes: i64| iso(start + minutes * MIN);
        let cli = self.path("src/tidewatch/cli.py");
        let work = self.work.to_string_lossy().to_string();
        let before = CLI_PY.replace("FEET_PER_METRE = 3.28\n", "FEET_PER_METRE = 3.28084\n");
        // What `view` returns: every line numbered, the last one empty when the file ends with a newline.
        let numbered: Vec<String> = before.split('\n').enumerate().map(|(i, l)| format!("{}. {l}", i + 1)).collect();
        let units = "    p.add_argument(\"--units\", choices=[\"metres\", \"feet\"], default=\"metres\")\n";
        let station = "    p.add_argument(\"--station\", default=\"harbour\", help=\"the station to report on\")\n";
        let patch = "*** Begin Patch\n*** Add File: tests/test_station.py\n+from tidewatch.cli import parse\n+\n+\n+def test_station_defaults_to_harbour():\n+    assert parse([]).station == \"harbour\"\n+\n+\n+def test_station_can_be_chosen():\n+    assert parse([\"--station\", \"pier\"]).station == \"pier\"\n*** End Patch\n";
        let mut n = 0;
        let mut prev = Value::Null;
        let mut records = Vec::new();
        let mut event = |kind: &str, minutes: i64, data: Value| {
            n += 1;
            let id = format!("{n:08x}-7c1d-4e2f-9a3b-5c6d7e8f9a0b");
            records.push(json!({"id": id, "timestamp": at(minutes), "parentId": prev, "type": kind, "data": data}));
            prev = Value::String(id);
        };
        event(
            "session.start",
            0,
            json!({"sessionId": ID, "version": 1, "producer": "copilot-agent", "copilotVersion": "1.0.60", "startTime": at(0),
            "selectedModel": "claude-sonnet-4.5", "context": {"cwd": work, "gitRoot": work, "repository": "harbour/tidewatch", "hostType": "github", "branch": "main"}}),
        );
        event(
            "user.message",
            0,
            json!({"content": "Add a --station option to the report command, so it can report on a station other than the default.",
            "transformedContent": format!("<current_datetime>{}</current_datetime>\n\nAdd a --station option to the report command, so it can report on a station other than the default.", at(0)),
            "attachments": [], "agentMode": "interactive"}),
        );
        event("assistant.turn_start", 0, json!({"turnId": "0"}));
        event(
            "assistant.reasoning",
            1,
            json!({"reasoningId": "r1", "content": "The report command's options are parsed in cli.py. Read it before changing it."}),
        );
        event(
            "assistant.message",
            1,
            json!({"messageId": "m1", "model": "claude-sonnet-4.5", "content": "I'll look at how the report command reads its options.",
            "reasoningText": "The report command's options are parsed in cli.py. Read it before changing it.",
            "toolRequests": [{"toolCallId": "call_1", "name": "view", "arguments": {"path": cli}}]}),
        );
        event("tool.execution_start", 1, json!({"toolCallId": "call_1", "toolName": "view", "arguments": {"path": cli}}));
        event("tool.execution_complete", 1, json!({"toolCallId": "call_1", "success": true, "result": {"content": numbered.join("\n")}}));
        // The first edit names text that is not in the file, so it changes nothing.
        event(
            "assistant.message",
            2,
            json!({"messageId": "m2", "content": "", "toolRequests": [{"toolCallId": "call_2", "name": "edit"}]}),
        );
        event(
            "tool.execution_start",
            2,
            json!({"toolCallId": "call_2", "toolName": "edit",
            "arguments": {"path": cli, "old_str": "    p.add_argument('--units')\n", "new_str": "    p.add_argument('--units')\n    p.add_argument('--station')\n"}}),
        );
        event(
            "tool.execution_complete",
            2,
            json!({"toolCallId": "call_2", "success": false,
            "error": {"message": format!("No match found: old_str not found in {cli}; no changes made"), "code": "failure"}}),
        );
        event(
            "assistant.message",
            3,
            json!({"messageId": "m3", "content": "", "toolRequests": [{"toolCallId": "call_3", "name": "edit"}]}),
        );
        event(
            "tool.execution_start",
            3,
            json!({"toolCallId": "call_3", "toolName": "edit", "arguments": {"path": cli, "old_str": units, "new_str": format!("{units}{station}")}}),
        );
        event(
            "tool.execution_complete",
            3,
            json!({"toolCallId": "call_3", "success": true, "result": {"content": format!("File {cli} updated with changes.")}}),
        );
        event(
            "assistant.message",
            4,
            json!({"messageId": "m4", "content": "Now a test for it.", "toolRequests": [{"toolCallId": "call_4", "name": "apply_patch"}]}),
        );
        event("tool.execution_start", 4, json!({"toolCallId": "call_4", "toolName": "apply_patch", "arguments": patch}));
        event("tool.execution_complete", 4, json!({"toolCallId": "call_4", "success": true, "result": {"content": "Done!"}}));
        event(
            "tool.execution_start",
            5,
            json!({"toolCallId": "call_5", "toolName": "bash", "arguments": {"command": "python -m pytest -q", "description": "Run the tests"}}),
        );
        event("tool.execution_complete", 6, json!({"toolCallId": "call_5", "success": true, "result": {"content": "10 passed in 0.38s"}}));
        event(
            "assistant.message",
            6,
            json!({"messageId": "m5", "model": "claude-sonnet-4.5",
            "content": "Added `--station` to the report command (default `harbour`), with two tests in `tests/test_station.py`. All ten tests pass."}),
        );
        event("assistant.turn_end", 6, json!({"turnId": "0"}));
        event("session.title_changed", 6, json!({"title": "Add a station option to the report command"}));
        // The user asked for a rename, then rewound it. Copilot CLI took those events out of its log.
        event("session.snapshot_rewind", 9, json!({"upToEventId": "00000017-7c1d-4e2f-9a3b-5c6d7e8f9a0b", "eventsRemoved": 4}));
        event("user.message", 10, json!({"content": "What does the default station mean?", "agentMode": "interactive"}));
        event(
            "assistant.message",
            10,
            json!({"messageId": "m6", "content": "`harbour` is the tide station at the harbour office, which the report has always used."}),
        );
        event(
            "session.shutdown",
            11,
            json!({"shutdownType": "routine", "totalApiDurationMs": 41000, "sessionStartTime": start,
            "codeChanges": {"linesAdded": 10, "linesRemoved": 0, "filesModified": [cli]}, "modelMetrics": {}}),
        );
        let dir = self.home.join(".copilot").join("session-state").join(ID);
        write_log(&dir.join("events.jsonl"), &records, start + 11 * MIN)?;
        let yaml = format!(
            "id: {ID}\ncwd: {work}\nrepository: harbour/tidewatch\nbranch: main\nsummary: Add a --station option to the report\nsummary_count: 1\ncreated_at: {}\nupdated_at: {}\n",
            at(0),
            at(11)
        );
        write(&dir.join("workspace.yaml"), &yaml)
    }

    /// Chat in VS Code: a log of changes to one session object. The first line is the whole session; later
    /// lines append requests and response parts, set values and delete them. `workspace.json` beside the
    /// workspace's `chatSessions` folder names the project's folder, as a URI.
    fn vscode_log(&self) -> std::io::Result<()> {
        const ID: &str = "c4f1a8d2-6b3e-4f0a-9c5d-7e8f9a0b1c2d";
        let start = self.now - 6 * DAY - 3 * HOUR;
        let ms = |minutes: i64| start + minutes * MIN;
        let work = self.work.to_string_lossy().replace('\\', "/");
        // VS Code writes a Windows drive in lower case with its colon escaped.
        let uri_of = |p: &str| match p.split_once(":/") {
            Some((drive, rest)) if drive.len() == 1 => format!("file:///{}%3A/{rest}", drive.to_lowercase()),
            _ => format!("file://{p}"),
        };
        let report = uri_of(&format!("{work}/src/tidewatch/report.py"));
        let records = vec![
            json!({"kind": 0, "v": {"version": 3, "creationDate": ms(0), "initialLocation": "panel", "responderUsername": "GitHub Copilot",
                "sessionId": ID, "hasPendingEdits": false, "requests": [], "pendingRequests": [],
                "inputState": {"attachments": [], "mode": {"id": "agent", "kind": "agent"}, "inputText": "", "selections": []}}}),
            json!({"kind": 2, "k": ["requests"], "v": [{"requestId": "request_1", "timestamp": ms(0), "modelId": "copilot/gpt-5",
                "message": {"text": "How does render() decide between the table and CSV? Is there a test for the CSV branch?", "parts": []},
                "variableData": {"variables": []}, "response": []}]}),
            json!({"kind": 2, "k": ["requests", 0, "response"], "v": [
                {"kind": "thinking", "value": ["The answer is in report.py; read it before saying anything."]},
                {"kind": "prepareToolInvocation", "toolName": "copilot_readFile"},
                {"kind": "toolInvocationSerialized", "toolId": "copilot_readFile", "toolCallId": "call_1", "isComplete": true, "isConfirmed": true,
                 "invocationMessage": {"value": format!("Reading [](${report})")}, "pastTenseMessage": {"value": format!("Read [](${report})")}}]}),
            json!({"kind": 2, "k": ["requests", 0, "response"], "v": [
                {"value": "`render(tides, as_csv=True)` hands the rows to `to_csv` in "},
                {"kind": "inlineReference", "inlineReference": {"$mid": 1, "scheme": "file", "path": format!("/{work}/src/tidewatch/export.py").replace("//", "/")}},
                {"value": "; otherwise it builds the plain table. Let me check the tests."},
                {"kind": "toolInvocationSerialized", "toolId": "run_in_terminal", "toolCallId": "call_2", "isComplete": true, "isConfirmed": true,
                 "invocationMessage": {"value": ""}, "toolSpecificData": {"kind": "terminal", "language": "sh", "commandLine": {"original": "python -m pytest -q -k csv"}}},
                {"value": "Yes: `tests/test_export.py` covers the CSV branch, including negative heights. Both tests pass."}]}),
            json!({"kind": 1, "k": ["requests", 0, "responseTimestamp"], "v": ms(2)}),
            json!({"kind": 1, "k": ["requests", 0, "modelState"], "v": {"value": 1, "completedAt": ms(2)}}),
            json!({"kind": 1, "k": ["customTitle"], "v": "How render() picks CSV or a table"}),
            json!({"kind": 2, "k": ["requests"], "v": [{"requestId": "request_2", "timestamp": ms(5),
                "message": {"text": "Add a JSON branch the same way.", "parts": []}, "variableData": {"variables": []},
                "response": [{"value": "Starting with "}]}]}),
            // The user stopped the second reply after its first words.
            json!({"kind": 1, "k": ["requests", 1, "modelState"], "v": {"value": 2, "completedAt": ms(5)}}),
            json!({"kind": 3, "k": ["inputState", "selections"]}),
        ];
        let ws =
            paths::config_under(&self.home).join("Code").join("User").join("workspaceStorage").join("5d41402abc4b2a76b9719d911017c592");
        write_log(&ws.join("chatSessions").join(format!("{ID}.jsonl")), &records, ms(5))?;
        write(&ws.join("workspace.json"), &format!("{{\n  \"folder\": \"{}\"\n}}", uri_of(&work)))
    }

    /// Cline: the extension's task folder, with the chat as one JSON list of messages, rewritten as the task
    /// goes on. A tool message carries JSON with the file's path relative to the task's folder; a write has the
    /// whole file, an edit SEARCH/REPLACE blocks. The edit to the README asked first and was refused, which the
    /// log shows only by its staying a question. The list of tasks names the task's folder.
    fn cline_log(&self) -> std::io::Result<()> {
        let start = self.now - 10 * DAY - 2 * HOUR;
        let id = start.to_string();
        let ms = |minutes: i64| start + minutes * MIN;
        let tool = |kind: &str, minutes: i64, t: Value| json!({"ts": ms(minutes), "type": kind, kind: "tool", "text": t.to_string()});
        let search = |old: &str, new: &str| format!("------- SEARCH\n{old}\n=======\n{new}\n+++++++ REPLACE");
        let task = "Start a CHANGELOG.md with what 0.1.0 has: the report command, CSV export and the station option.";
        let messages = json!([
            {"ts": ms(0), "type": "say", "say": "task", "text": task},
            {"ts": ms(0), "type": "say", "say": "api_req_started", "text": "{\"tokensIn\":5120,\"tokensOut\":310}"},
            {"ts": ms(1), "type": "say", "say": "reasoning", "text": "The README names the commands; the CSV option is in export.py."},
            {"ts": ms(1), "type": "say", "say": "text", "text": "Reading the README first."},
            tool("say", 1, json!({"tool": "readFile", "path": "README.md", "content": self.path("README.md")})),
            tool("say", 2, json!({"tool": "newFileCreated", "path": "CHANGELOG.md", "content": CHANGELOG_1})),
            tool("ask", 3, json!({"tool": "editedExistingFile", "path": "README.md", "content": search("Prints tide tables for a harbour from the public tide API.", "Prints tide tables for a harbour from the public tide API. See CHANGELOG.md for what changed.")})),
            {"ts": ms(4), "type": "say", "say": "user_feedback", "text": "Leave the README alone. Mention the separator option in the changelog."},
            {"ts": ms(4), "type": "say", "say": "api_req_started", "text": "{\"tokensIn\":6400,\"tokensOut\":120}"},
            tool("say", 5, json!({"tool": "editedExistingFile", "path": "CHANGELOG.md", "content": search(CHANGELOG_OLD, CHANGELOG_NEW)})),
            {"ts": ms(6), "type": "say", "say": "command", "text": "python -m pytest -q"},
            {"ts": ms(6), "type": "say", "say": "command_output", "text": "10 passed in 0.41s"},
            {"ts": ms(7), "type": "say", "say": "completion_result", "text": "Started CHANGELOG.md with the three things in 0.1.0, including the separator option. The README is unchanged."}
        ]);
        let ext = paths::config_under(&self.home).join("Code").join("User").join("globalStorage").join("saoudrizwan.claude-dev");
        write_json(&ext.join("tasks").join(&id).join("ui_messages.json"), &messages, ms(7))?;
        let list = json!([{"id": id, "ts": ms(7), "task": task, "tokensIn": 11520, "tokensOut": 430, "totalCost": 0.04, "cwdOnTaskInitialization": self.work.to_string_lossy()}]);
        write_json(&ext.join("state").join("taskHistory.json"), &list, ms(7))
    }

    /// Roo Code: Cline's layout under its own extension folder. The task is the first plain message, every
    /// tool asks first and is marked once answered yes, and an edit is a SEARCH/REPLACE block in the older
    /// markers with a line hint. The task's folder is only in the details sent with the first request.
    fn roo_log(&self) -> std::io::Result<()> {
        let start = self.now - 15 * DAY - 4 * HOUR;
        let id = format!("{start}");
        let ms = |minutes: i64| start + minutes * MIN;
        let ask =
            |minutes: i64, t: Value| json!({"ts": ms(minutes), "type": "ask", "ask": "tool", "text": t.to_string(), "isAnswered": true});
        let task = "Write docs/cache.md: how the station cache works and when it runs out.";
        let messages = json!([
            {"ts": ms(0), "type": "say", "say": "text", "text": task},
            {"ts": ms(0), "type": "say", "say": "api_req_started", "text": "{\"apiProtocol\":\"anthropic\",\"tokensIn\":4800}"},
            ask(1, json!({"tool": "readFile", "path": "src/tidewatch/cache.py", "isOutsideWorkspace": false, "content": self.path("src/tidewatch/cache.py")})),
            {"ts": ms(2), "type": "say", "say": "text", "text": "Lookups are kept for a day in `~/.cache/tidewatch/stations.json`. Writing the page."},
            ask(2, json!({"tool": "newFileCreated", "path": "docs/cache.md", "content": CACHE_DOC_1, "isOutsideWorkspace": false})),
            {"ts": ms(3), "type": "say", "say": "api_req_started", "text": "{\"apiProtocol\":\"anthropic\",\"tokensIn\":5300}"},
            ask(4, json!({"tool": "appliedDiff", "path": "docs/cache.md", "diff": format!("<<<<<<< SEARCH\n:start_line:4\n-------\n{CACHE_DOC_OLD}\n=======\n{CACHE_DOC_NEW}\n>>>>>>> REPLACE")})),
            {"ts": ms(5), "type": "say", "say": "completion_result", "text": "Wrote docs/cache.md: where lookups are kept, for how long, and how to clear them."},
            {"ts": ms(5), "type": "ask", "ask": "completion_result", "text": ""}
        ]);
        let work = self.work.to_string_lossy().replace('\\', "/");
        let api = json!([{"role": "user", "content": [
            {"type": "text", "text": format!("<task>\n{task}\n</task>")},
            {"type": "text", "text": format!("<environment_details>\n# Current Workspace Directory ({work}) Files\nREADME.md\nsrc/\n</environment_details>")}
        ]}]);
        let dir = paths::config_under(&self.home)
            .join("Code")
            .join("User")
            .join("globalStorage")
            .join("rooveterinaryinc.roo-cline")
            .join("tasks")
            .join(&id);
        write_json(&dir.join("api_conversation_history.json"), &api, ms(5))?;
        write_json(&dir.join("ui_messages.json"), &messages, ms(5))
    }

    /// Qwen Code: one record per line, each naming the one before it. A tool's outcome is a record of its own,
    /// and the second edit failed. `custom_title` names the session.
    fn qwen_log(&self) -> std::io::Result<()> {
        const ID: &str = "e2a7c4b9-1f3d-4e6a-8b5c-9d0e1f2a3b4c";
        let start = self.now - 20 * DAY - 7 * HOUR;
        let cwd = self.work.to_string_lossy().to_string();
        let fmt = self.path("src/tidewatch/fmt.py");
        let mut out: Vec<Value> = Vec::new();
        let mut push = |kind: &str, minutes: i64, extra: Value| {
            let parent = out.last().map(|v: &Value| v["uuid"].clone()).unwrap_or(Value::Null);
            let mut v = json!({"uuid": format!("q{}", out.len() + 1), "parentUuid": parent, "sessionId": ID, "timestamp": iso(start + minutes * MIN),
                "type": kind, "cwd": cwd, "version": "0.9.0"});
            for (k, x) in extra.as_object().into_iter().flatten() {
                v[k] = x.clone();
            }
            out.push(v);
        };
        let call = |id: &str, name: &str, args: Value| json!({"functionCall": {"id": id, "name": name, "args": args}});
        let result = |id: &str, ok: Option<&str>, err: Option<&str>| match err {
            None => json!({"toolCallResult": {"callId": id, "status": "success", "resultDisplay": ok}}),
            Some(e) => json!({"toolCallResult": {"callId": id, "status": "error", "error": {"message": e}}}),
        };
        push(
            "user",
            0,
            json!({"message": {"role": "user", "parts": [{"text": "Add a small module, fmt.py, that formats a tide height for display."}]}}),
        );
        push(
            "assistant",
            1,
            json!({"model": "qwen3-coder-plus", "message": {"role": "model", "parts": [
            {"text": "One function is enough; the table prints heights itself.", "thought": true},
            {"text": "Creating `src/tidewatch/fmt.py`."},
            call("call_1", "write_file", json!({"file_path": fmt, "content": FMT_1}))]}}),
        );
        push("tool_result", 1, result("call_1", Some("Created src/tidewatch/fmt.py"), None));
        push(
            "assistant",
            2,
            json!({"message": {"role": "model", "parts": [
            {"text": "Two decimal places, as the table uses."},
            call("call_2", "edit", json!({"file_path": fmt, "old_string": FMT_OLD, "new_string": FMT_NEW}))]}}),
        );
        push("tool_result", 2, result("call_2", Some("Edited src/tidewatch/fmt.py"), None));
        push(
            "assistant",
            3,
            json!({"message": {"role": "model", "parts": [
            call("call_3", "edit", json!({"file_path": fmt, "old_string": "def depth(m):", "new_string": "def depth(m):\n    return f\"{m:.1f} m\""}))]}}),
        );
        push("tool_result", 3, result("call_3", None, Some("Failed to edit, could not find the string to replace.")));
        push(
            "assistant",
            4,
            json!({"message": {"role": "model", "parts": [{"text": "`fmt.py` has `height()`, which prints two decimal places. There is no `depth()` to change, so I left that alone."}]}}),
        );
        push("system", 4, json!({"subtype": "custom_title", "systemPayload": {"customTitle": "Add fmt.py for showing heights"}}));
        let file = self.home.join(".qwen").join("projects").join(claude_folder(&cwd)).join("chats").join(format!("{ID}.jsonl"));
        write_log(&file, &out, start + 4 * MIN)
    }

    /// Pi: a header line naming the session's folder, then entries that form a tree. The user went back to an
    /// earlier point, which left the flake8 branch in the file with a summary of it, and named the session.
    fn pi_log(&self) -> std::io::Result<()> {
        const ID: &str = "a51c0e3f-7b2d-4c9a-9e18-6f4d2b7a0c95";
        let start = self.now - 34 * DAY - 5 * HOUR;
        let at = |minutes: i64| iso(start + minutes * MIN);
        let cwd = self.work.to_string_lossy().to_string();
        let entry = |id: &str, parent: Option<&str>, minutes: i64, message: Value| json!({"type": "message", "id": id, "parentId": parent, "timestamp": at(minutes), "message": message});
        let ok = |call: &str, tool: &str, text: &str| json!({"role": "toolResult", "toolCallId": call, "toolName": tool, "content": [{"type": "text", "text": text}], "isError": false, "timestamp": 0});
        let records = vec![
            json!({"type": "session", "version": 3, "id": ID, "timestamp": at(0), "cwd": cwd}),
            entry("e1", None, 0, json!({"role": "user", "content": "Add a Makefile with test and lint targets.", "timestamp": 0})),
            entry(
                "e2",
                Some("e1"),
                1,
                json!({"role": "assistant", "content": [
                {"type": "thinking", "thinking": "pytest for tests, ruff for lint, as in the CI notes."},
                {"type": "text", "text": "Adding a Makefile."},
                {"type": "toolCall", "id": "toolu_1", "name": "write", "arguments": {"path": "Makefile", "content": MAKEFILE_1}}],
                "provider": "anthropic", "model": "claude-sonnet-4-5", "stopReason": "toolUse", "timestamp": 0}),
            ),
            entry("e3", Some("e2"), 1, ok("toolu_1", "write", "Successfully wrote to Makefile")),
            entry("e4", Some("e3"), 3, json!({"role": "user", "content": "Use flake8 for lint.", "timestamp": 0})),
            entry(
                "e5",
                Some("e4"),
                3,
                json!({"role": "assistant", "content": [
                {"type": "toolCall", "id": "toolu_2", "name": "edit", "arguments": {"path": "Makefile", "edits": [{"oldText": "\truff check src", "newText": "\tflake8 src"}]}}],
                "stopReason": "toolUse", "timestamp": 0}),
            ),
            entry("e6", Some("e5"), 3, ok("toolu_2", "edit", "Successfully replaced 1 block in Makefile")),
            // Back to before the flake8 request, with a summary of the branch left behind.
            json!({"type": "branch_summary", "id": "e7", "parentId": "e3", "timestamp": at(5), "fromId": "e6", "summary": "Tried flake8 for the lint target, then went back to ruff."}),
            entry(
                "e8",
                Some("e7"),
                5,
                json!({"role": "user", "content": [{"type": "text", "text": "Keep ruff, and add a format target."}], "timestamp": 0}),
            ),
            entry(
                "e9",
                Some("e8"),
                6,
                json!({"role": "assistant", "content": [
                {"type": "toolCall", "id": "toolu_3", "name": "edit", "arguments": {"path": "Makefile", "edits": [{"oldText": MAKEFILE_OLD, "newText": MAKEFILE_NEW}]}}],
                "stopReason": "toolUse", "timestamp": 0}),
            ),
            entry("e10", Some("e9"), 6, ok("toolu_3", "edit", "Successfully replaced 1 block in Makefile")),
            entry(
                "e11",
                Some("e10"),
                7,
                json!({"role": "assistant", "content": [{"type": "text", "text": "The Makefile has test, lint and format targets; lint stays on ruff."}], "stopReason": "stop", "timestamp": 0}),
            ),
            json!({"type": "session_info", "id": "e12", "parentId": "e11", "timestamp": at(7), "name": "Makefile with test, lint and format"}),
        ];
        let folder = format!("--{}--", cwd.trim_start_matches(['/', '\\']).replace(['/', '\\', ':'], "-"));
        let (y, mo, d, h, mi) = when::civil_utc(start);
        let name = format!("{y:04}-{mo:02}-{d:02}T{h:02}-{mi:02}-00-000Z_{ID}.jsonl");
        write_log(&self.home.join(".pi").join("agent").join("sessions").join(folder).join(name), &records, start + 7 * MIN)
    }

    /// The project folder as it is today: most files as the agents left them, one changed by hand since,
    /// and a few gone.
    fn project(&self) -> std::io::Result<()> {
        let put = |rel: &str, text: &str| write(Path::new(&self.path(rel)), text);
        put("README.md", README)?;
        put("pyproject.toml", PYPROJECT)?;
        put("src/tidewatch/__init__.py", INIT)?;
        put("src/tidewatch/report.py", &REPORT_1.replace(REPORT_OLD, REPORT_NEW))?;
        put(
            "src/tidewatch/export.py",
            &format!(
                "# Reviewed by hand on Friday.\n{}",
                EXPORT_1.replace("\",\"", "\";\"").replace("import io\n", "import io\nfrom typing import Iterable\n")
            ),
        )?;
        put("src/tidewatch/schedule.py", &SCHEDULE_1.replace("from datetime import datetime\n", "from datetime import datetime\nfrom zoneinfo import ZoneInfo\n").replace("def parse(stamp: str) -> datetime:\n    return datetime.strptime(stamp, \"%Y-%m-%d %H:%M\")", "def parse(stamp: str, zone: str = \"UTC\") -> datetime:\n    return datetime.strptime(stamp, \"%Y-%m-%d %H:%M\").replace(tzinfo=ZoneInfo(zone))"))?;
        put("src/tidewatch/config.py", &CONFIG_PY.replace("    if not path.exists():\n        return dict(DEFAULTS)\n", "    if not path.exists():\n        return dict(DEFAULTS)\n    if path.stat().st_size == 0:\n        return dict(DEFAULTS)\n"))?;
        put("tests/test_export.py", TEST_EXPORT)?;
        put("src/tidewatch/export_json.py", EXPORT_JSON)?;
        // As Gemini CLI left it, with the option Copilot CLI added.
        let cli = CLI_PY.replace("FEET_PER_METRE = 3.28\n", "FEET_PER_METRE = 3.28084\n");
        let units = "    p.add_argument(\"--units\", choices=[\"metres\", \"feet\"], default=\"metres\")\n";
        put(
            "src/tidewatch/cli.py",
            &cli.replace(
                units,
                &format!("{units}    p.add_argument(\"--station\", default=\"harbour\", help=\"the station to report on\")\n"),
            ),
        )?;
        put("tests/test_station.py", "from tidewatch.cli import parse\n\n\ndef test_station_defaults_to_harbour():\n    assert parse([]).station == \"harbour\"\n\n\ndef test_station_can_be_chosen():\n    assert parse([\"--station\", \"pier\"]).station == \"pier\"\n")?;
        put("docs/usage.md", "# Usage\n\nSee the README.\n")?;
        put("CHANGELOG.md", &CHANGELOG_1.replace(CHANGELOG_OLD, CHANGELOG_NEW))?;
        put("docs/cache.md", &CACHE_DOC_1.replace(CACHE_DOC_OLD, CACHE_DOC_NEW))?;
        put("src/tidewatch/fmt.py", &FMT_1.replace(FMT_OLD, FMT_NEW))?;
        put("Makefile", &MAKEFILE_1.replace(MAKEFILE_OLD, MAKEFILE_NEW))?;
        // Enough of a repository for the folder to count as one project.
        fs::create_dir_all(self.work.join(".git"))?;
        write(&self.work.join(".git").join("HEAD"), "ref: refs/heads/main\n")
    }
}

pub fn run(args: &Args) -> Done {
    let Some(dir) = args.pos.first() else {
        return Err("Say where to write the demo: ttk demo <folder>".to_string());
    };
    let root = std::path::absolute(dir).map_err(|e| format!("Could not use {dir}: {e}"))?;
    if root.exists() && fs::read_dir(&root).map(|mut d| d.next().is_some()).unwrap_or(true) && !args.has("force") {
        return Err(format!("{} already has files in it. Choose an empty or new folder, or add --force.", root.display()));
    }
    let d = Demo { home: root.join("home"), data: root.join("data"), work: root.join("work").join("tidewatch"), now: paths::now_ms() };
    let made = d
        .claude_logs()
        .and_then(|_| d.codex_log())
        .and_then(|_| d.cursor_logs())
        .and_then(|_| d.antigravity_log())
        .and_then(|_| d.gemini_log())
        .and_then(|_| d.copilot_log())
        .and_then(|_| d.vscode_log())
        .and_then(|_| d.cline_log())
        .and_then(|_| d.roo_log())
        .and_then(|_| d.qwen_log())
        .and_then(|_| d.pi_log())
        .and_then(|_| d.project());
    made.map_err(|e| format!("Could not write the demo to {}: {e}", root.display()))?;
    let (home, data, work) = (d.home.display(), d.data.display(), d.work.display());
    crate::out(&format!(
        "Wrote a made-up set of transcripts to {}\n\nTo try ttk on it, without touching your own chats:\n\n  PowerShell   $env:TTK_HOME=\"{home}\"; $env:TTK_DATA=\"{data}\"; cd \"{work}\"; ttk\n  sh           export TTK_HOME=\"{home}\" TTK_DATA=\"{data}\"; cd \"{work}\"; ttk\n\nThe Windows app reads the same two variables.",
        root.display()
    ));
    Ok(true)
}
