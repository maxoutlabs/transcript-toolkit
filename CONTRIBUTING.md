# Contributing

Thanks for looking. This file says how the code is laid out, how to check a change, and how to add support for another agent, which is the most useful thing to contribute.

## Layout

```
crates/core   the library: finding transcripts, reading chats, search, file versions, the vault
crates/cli    ttk, the command line
crates/win    the Windows app (Win32, no UI framework)
```

Inside `crates/core/src`:

| File | What it does |
| --- | --- |
| `agents/` | One file per agent: where its transcripts are and how to read them. Start here. |
| `scan.rs` | Finds transcripts and keeps the caches. `catalog()` is the fast part; `index()` adds the per-file view. |
| `chat.rs` | A chat as plain blocks: prompt, reply, tool call, note, compaction, recap. |
| `store.rs` | The conversation store: what was said, without tool output, so search never reads raw logs. |
| `brief.rs` | Turns a chat into text that fits a token budget. No model is called. |
| `export.rs` | A chat as Markdown or as one self-contained web page. |
| `find.rs`, `search.rs` | Search over the store, and over the raw logs for tool output. |
| `replay.rs` | Rebuilds each version of a file from logged writes, edits and patches. |
| `vault.rs` | Copies of transcripts: hard links, and real copies of files an agent is still rewriting. |
| `redact.rs` | Masks secrets and counts key-shaped strings. |
| `guard.rs` | Records and skips a log that a reader fails on, so a failure never repeats and is never silent. |
| `handoff.rs` | Writes a brief for a new chat to continue from, and words the prompt that points at it. |
| `audit.rs` | What `ttk` on its own reports about the machine. |
| `settings.rs`, `update.rs` | The app's settings file; reading GitHub's answer for the app's update check (the request itself is in `crates/win/src/net.rs`). |
| `project.rs`, `when.rs`, `words.rs`, `paths.rs` | Which chats belong to a folder; dates; numbers and cutting text; where things live. |
| `sort.rs` | The one sort every list uses. A standard sort costs a few kilobytes of the app for each place it is used. |

## Checking a change

```
cargo test --release
```

runs the unit tests and the golden tests. The golden tests run the real `ttk` binary against a made-up set of transcripts (`ttk demo`, written by `crates/cli/src/demo.rs`) and compare what it prints with the files in `crates/cli/tests/golden/`. The clock, the time zone and the home folder are pinned, so the output is the same on every machine.

If you changed the output on purpose:

```
TTK_BLESS=1 cargo test --release
git diff crates/cli/tests/golden
```

and read the diff before committing it. That diff is the review.

To look at the same data by hand:

```
ttk demo target/tmp/demo
```

then set `TTK_HOME` and `TTK_DATA` as it prints. The Windows app honours the same variables, so it can be run without touching your own chats. With `TTK_HOME` set, the agents' own folder variables (`CODEX_HOME`, `CLAUDE_CONFIG_DIR`, `COPILOT_HOME`, `GEMINI_CLI_HOME`, `QWEN_HOME`, `PI_CODING_AGENT_SESSION_DIR`) and `%APPDATA%` are ignored.

Other things worth knowing:

- `cargo check --workspace --target x86_64-unknown-linux-gnu` (and `aarch64-apple-darwin`) type-checks the other platforms from any machine once the targets are installed with `rustup target add`.
- `python3 tools/check_golden.py <path to ttk>` runs the golden tests against a binary that was built somewhere else, without cargo. On Windows, a static Linux build for WSL is `cargo build --release -p transcript-toolkit --target x86_64-unknown-linux-musl` with `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld`.
- Sizes and token counts are masked as `#` in the golden files, because they depend on how long the test machine's paths are. Everything else must match exactly on every system.
- `cargo test --release accuracy -- --ignored --nocapture` rebuilds every file from your own transcripts and compares it with what is on disk. It prints counts only.
- After a change to how logs are read, raise the number in `CACHE_TAG` in `scan.rs`, so existing caches are rebuilt.
- What `ttk` prints must not depend on where it runs. CI runs the tests in folders with long paths, so a rule such as "set out a long value on its own line" that counts the length of an absolute path passes on your machine and fails there. To try it, run `python3 tools/check_golden.py <ttk> <a folder with a path of 150 characters or more>`.

## Adding an agent

Each agent is one file in `crates/core/src/agents/`. `codex.rs` is the shortest to copy. `gemini.rs` shows a log that is an edit history (a later record changes an earlier one), which an agent handles by providing `records`; `copilot.rs` uses `records` to join a tool call's start to its outcome; `qwen.rs` and `pi.rs` read a log whose records form a tree, where going back starts a new branch; `cline.rs` reads one JSON document that the agent writes again whole, and serves three agents that share a format; `antigravity.rs` shows a log that is only a shortened summary.

1. **Find out how the agent stores its chats.** Run one small session in it ("create a file, then edit it") and look at what it wrote. `ttk doctor --shape <file>` prints a log's record kinds and key names without any of its content.
2. **Fill in an `Agent`:**
   - `id`, `name`, `product`: the word for `--agent`, the short name in lists, and the product's full name.
   - `home`, `shown`, `transcripts`: where the logs are. Take the agent's own environment override through `paths::agent_dir`, which ignores it when `TTK_HOME` is set, so the tests and the demo never read real logs.
   - `side_files`: files beside the logs that the vault should keep as well, when a log means little without them.
   - `sniff`: a cheap test that a file is one of its logs.
   - `session_id`: the id shown for a session. `stem_id`, the file name, is right for most agents.
   - `index`: the title, the working folder, and one `Ev` per file the session wrote, edited or deleted.
   - `chat_line`: turn one log line into blocks. Decide carefully what counts as a prompt the user typed; agents put a lot of their own text in the user's seat.
   - `talk_line`: a byte test that lets the reader skip lines that only hold tool output.
   - `ops`: the file operation in a log line, as a `replay::Op` (a full write, an edit, a patch, a delete).
   - `resume`: the command that reopens a session, if the agent has one.
   - `records`: leave it `None` unless the log is not one JSON record per line, or a later record changes an earlier one, or a record needs another to make sense; `gemini.rs` shows how. A record may carry `_ms` (its time), `_superseded` (on a branch the user left) and anything `ops` needs from elsewhere in the log.
3. **Add it to `ALL`** in `agents/mod.rs`.
4. **Add a session to the demo** in `crates/cli/src/demo.rs`, written the way the agent really writes it, and regenerate the golden files. This is the test, and it is also the documentation of the format.
5. **Say what does not work.** If the agent does not log file reads, or has no timestamps, write that at the top of the file, as the existing ones do. Take a file version only from a tool call the log shows succeeded: a refused or failed edit must not become a version. When the log cannot show that (Cursor and Antigravity log no tool results), say so at the top of the file and in the README's table.
6. **List it** in the README's Supported agents table, the CHANGELOG, the skill's description in `crates/cli/skills/recall/SKILL.md`, the `--agent` line of the help in `crates/cli/src/main.rs` and the app's first page in `crates/win/src/ui.rs`, and raise `CACHE_TAG` in `scan.rs` so caches built without it are rebuilt.

If you cannot write the code, a format description helps just as much: open an issue with the output of `ttk doctor --shape` on one of the agent's logs and where the file was.

## Ground rules

- **Read-only towards agents.** Nothing here writes into an agent's folder, except putting a kept transcript back when the user asks to resume it.
- **No network.** The core and `ttk` have no networking code. The app's update check, in `crates/win/src/net.rs`, is the only request either program makes; keep it that way.
- **Restores never overwrite.**
- **Unknown input is skipped, never guessed at.** Formats change; a record that is not understood must not crash anything or produce made-up content.
- **Few dependencies.** The core depends on `memchr` and `serde_json`. Please discuss before adding another.
- **The Windows app stays under 1 MB.** It is released from the `app` profile (`cargo build --profile app -p transcript-toolkit-win`), which leaves out the machinery for carrying on after a failure. `guard.rs` is what makes that safe: read its header before changing how logs are read.
- **Every read of a log goes through `guard::run`**, so a reader that fails costs one log, is recorded and is reported.
- **Plain words.** Messages say what happened and what to do next, in ordinary language. No exclamation marks, no "simply".
- **No real transcripts in the repository**, in tests, screenshots or issues. Use the demo.

## Releasing

1. Set `version` in `Cargo.toml` and in `.claude-plugin/plugin.json`, run `cargo check --workspace` so `Cargo.lock` follows, and give that version's heading in `CHANGELOG.md` the date instead of "unreleased". Commit all four.
2. Push a tag named after it: `git tag v0.3.0 && git push origin v0.3.0`.
3. The release workflow checks that the tag, `Cargo.toml` and `plugin.json` agree and that the CHANGELOG heading has a date, builds for Windows, Linux and macOS, and attaches the files, their checksums and that version's CHANGELOG section to a draft release.
4. Read the draft and press Publish. The app's update check only sees published releases.

The archives are named without the version (`transcript-toolkit-x86_64-pc-windows-msvc.zip`), so the download links in the README and on the site, which point at `releases/latest/download/`, always find the newest release.

The site is `docs/index.html`, served by GitHub Pages from the `docs` folder of `main` (Settings, Pages). Its links point at `maxoutlabs/transcript-toolkit`; on a fork's Pages site a small script points them at the fork instead. After a rename, change them and the `og:` addresses in its head. The repository's social preview (Settings, General) is `docs/images/social.png`.

The screenshots and recordings in `docs/images` show the demo. To make them again, write it with `TTK_NOW=2026-11-15T12:00:00Z ttk demo D:\demo`, so the dates match, and run the scripts in `tools/media` at 125% display scaling, so the sizes match: `screenshots.ps1 -Exe <TranscriptToolkit.exe> -OutDir <folder> -Clicks 3` for the still images, `tour.ps1` for the frames of the app's recording, and `terminal.py <ttk> D:\demo docs/images/terminal.gif` for the terminal's. They send messages only to the app's own windows and never move the mouse. `tour_gif.py <frames> docs/images/tour.gif` makes the app's GIF from those frames. `icon.py` draws the app's icon and writes `crates/win/assets/icon.ico` and the copies the README and the site use. The Python scripts need Pillow.
