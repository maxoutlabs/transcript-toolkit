# <img src="docs/images/logo.svg" width="32" height="32" alt=""> Transcript Toolkit

Keeps, searches and reuses the chat logs that coding agents write to your disk: Claude Code, Codex, Cursor, Gemini CLI, Copilot CLI, VS Code's Copilot Chat, Cline, Roo Code, Kilo Code, Qwen Code, Pi and Antigravity. One command, `ttk`, for you and for your agents, and a Windows app under 1 MB.

![The Chats tab of the Windows app. A prompt the user rewound is shown in grey, another is labelled as typed while the agent was working, and a magenta line marks where the chat was compacted, followed by the summary the agent continued from. Above the chat list, a grid of chats per day; beside the scrollbar, a mark for each prompt and the compaction.](docs/images/chats.png)

<sub>Every screenshot and example here shows the made-up project that `ttk demo` writes.</sub>

## What is in those logs

Coding agents keep a log of every chat on your disk. Four things about those logs are worth knowing:

- **They are mostly not conversation.** Most of a log is tool output and bookkeeping: whole files the agent read, test runs, directory listings. The prompts and replies are a small part of it, which is why the logs are hard to read and slow to search as they are.
- **Compaction hides, but does not delete.** When a chat grows too long, the agent carries on from a summary, but every earlier message stays in the log.
- **They are not kept.** Claude Code deletes a transcript after 30 days unless you change `cleanupPeriodDays`, and a reinstall or a cleanup can take any agent's.
- **They hold secrets in plain text.** A key that an agent read from a `.env` file, or that a command printed, stays in the log.

`ttk` with no arguments measures all of this on your own machine. On the made-up chats that `ttk demo` writes, it prints:

```
$ ttk
Transcript Toolkit 0.3.0   (reads this machine only; nothing is sent anywhere)

Found     15 chats, 87 KB    Claude Code 4, Codex 1, Cursor 2, Antigravity 1, Gemini CLI 1, Copilot CLI 1, VS Code Copilot Chat 1, Cline 1, Roo Code 1, Qwen Code 1, Pi 1   (+1 subagent log)
Oldest    Claude Code 27 days, Codex 2 days, Cursor 8 days, Antigravity 1 day, Gemini CLI 4 days, Copilot CLI 1 day, VS Code Copilot Chat 6 days, Cline 10 days, Roo Code 15 days, Qwen Code 20 days, Pi 34 days
At risk   1 Claude Code chat will be deleted within 7 days (Claude Code deletes transcripts after 30 days).
Vault     off. It still holds 1 chat that the agent has since deleted.
Signal    87 KB of logs hold 7 KB of conversation (1 part in 12). The rest is tool output and bookkeeping.
Compacted 2 compactions in 2 chats. The messages from before are still in the logs.
Secrets   1 key-shaped string in 1 log, in plain text. ttk masks them in what it prints.

Next      ttk vault on            keep every transcript (mostly hard links, no extra disk space)
          ttk recent              chats that belong to this folder
          ttk find "words"        search what was said in every chat
          ttk help                everything else
```

## Install

Download the file for your system and unpack it: [Windows](../../releases/latest/download/transcript-toolkit-x86_64-pc-windows-msvc.zip), [Linux x86-64](../../releases/latest/download/transcript-toolkit-x86_64-unknown-linux-musl.tar.gz), [Linux ARM](../../releases/latest/download/transcript-toolkit-aarch64-unknown-linux-musl.tar.gz), [macOS Apple silicon](../../releases/latest/download/transcript-toolkit-aarch64-apple-darwin.tar.gz), [macOS Intel](../../releases/latest/download/transcript-toolkit-x86_64-apple-darwin.tar.gz), or see the [latest release](../../releases/latest). It holds `ttk`, and on Windows also `TranscriptToolkit.exe`. Neither needs installing. Then:

```
ttk install          # copy ttk to ~/.local/bin, or to another folder with --to
ttk skill install    # let your agents use it (see below)
ttk vault on         # keep a copy of every transcript from now on
```

`SHA256SUMS.txt` beside the downloads has the checksums. The Windows files are not signed yet, so SmartScreen may ask before the first run.

## For your agent

`ttk skill install` adds a skill called `recall`: for Claude Code in `~/.claude/skills`, and for Codex, Cursor, Gemini CLI, Copilot CLI, Cline, Qwen Code and Pi in `~/.agents/skills`, which they all read. It tells the agent which `ttk` command answers what. In a new chat you can then say "continue the CSV export work from last week", "what did we decide about the separator?" or "get back report.py as it was before Tuesday", and the agent looks it up:

```
$ ttk show 3a9e
# Add CSV export to the report command
Claude Code | /tmp/demo/work/tidewatch | 2026-11-12 to 2026-11-15 | 4 prompts (+1 rewound), 1 compaction | log 15 KB | id 3a9e4d17
Files it touched (2): src/tidewatch/report.py x3, src/tidewatch/export.py x2

## Turn 1, you, 2026-11-12 12:00
Add a CSV export to the report command. Keep the plain table as the default.
Agent (4 tool calls: Bash 1, Edit 1, Read 1, Write 1):
Added the export. `render(tides, as_csv=True)` returns CSV from the new `src/tidewatch/export.py`; the plain table is still the default. The four existing tests pass.

## Turn 3, you, 2026-11-12 12:26
Use a semicolon as the separator instead. Our spreadsheet import expects that.
Agent (1 tool call: Edit 1) wrote no reply.

## Turn 4, you, 2026-11-12 12:27 (typed while the agent was working)
also make sure the header row is always written
Agent:
The separator is now a semicolon by default, and callers can still pass another one. The header row is always written first; that was already the case and I left it alone.

-- Compacted here. The agent went on from its own summary: ttk show 3a9e4d17 --summary
...
```

That is a brief: the prompts as typed, how each exchange ended, the tools used, and the summaries and recaps the agent wrote itself. No model is called to make it. The prompt you went back on and retyped (turn 2) is left out of a brief, and labelled everywhere else.

To carry a chat on in a new session of any agent, `ttk continue <id> --in codex` (or `claude`, `cursor`, `gemini`, `copilot`) writes a brief and starts the agent with it. The app's **Continue...** button does the same.

## For you, in the terminal

![A recording of ttk in a terminal on the made-up chats: the account of what is on the machine, a search for the word separator, one exchange of a chat, the versions of report.py, and a deleted file written back.](docs/images/terminal.gif)

```
ttk                      what is on this machine: chats, sizes, what is about to be deleted
ttk recent               recent chats that belong to the current folder's project
ttk find <words>         search what was said in every chat of this project
ttk show <id>            one chat as a short brief
ttk export <id>          one chat as Markdown, or as a web page to keep or share
ttk file <path>          earlier versions of a file that an agent wrote, edited or read
ttk restore <path>       put a version of a file back on disk
ttk vault [on|off|sync]  keep a copy of every transcript
ttk add <folder>         also read transcripts kept elsewhere, such as a backup
ttk doctor               where transcripts were looked for and what was found
ttk help                 every option
```

| To do this | Run |
| --- | --- |
| Pick up an earlier chat | `ttk recent`, then `ttk show <id>` |
| See exactly what you typed, including before a compaction | `ttk show current --prompts` |
| Read one exchange in full, with tool output | `ttk show <id> --turn 3 --tools` |
| Find where something was decided | `ttk find separator`, add `--all` for every project |
| Search what tools printed | `ttk find "6 passed" --in output` |
| Get back an earlier version of a file | `ttk file src/app.py`, then `ttk restore src/app.py --v 2 --to old-app.py` |
| List files that are gone | `ttk file --deleted` |
| Keep or share a chat | `ttk export <id> --out chat.md`, or `--html` for one page that opens in any browser |

`<id>` is the start of a chat's id, `current` (the chat the command runs inside) or `last`. Output is plain text, kept to a token budget (`--budget`), with secrets masked unless you pass `--raw`, and it ends with the command to run next.

To try everything without touching your own chats, `ttk demo ./ttk-demo` writes a small made-up project with a chat from every supported agent, and prints the two environment variables that point `ttk` and the app at it.

## For you, in the Windows app

![A recording of the app on the made-up chats: the first page with its account of what is on the PC, then Chats stepping prompt by prompt through a chat to where it was compacted, a day chosen in the grid of chats per day, a file's versions in Files, a missing file in Recover, and every prompt typed in Search.](docs/images/tour.gif)

![The Recover tab. A file that is gone from a folder that still exists is selected, labelled exact, and its last version is shown below with buttons to restore it to its original place or another folder.](docs/images/recover.png)

| Tab | |
| --- | --- |
| **Chats** | Every chat in full, with compaction points, rewound prompts and code marked. Jump between prompts, resume a chat in a terminal, continue it in another agent, export it as Markdown or a web page. Double-click a tool call to see what it returned. A strip beside the scrollbar marks each prompt, compaction and search match; click it to go there. A grid of chats per day sits above the list; click a day to list its chats. |
| **Files** | Every logged version of a file, from every agent. Compare a version with the one before or with the file on disk, and open the chat that made it. |
| **Recover** | Files an agent wrote or read that are gone from disk, starting with those whose folder still exists. Restore them where they were or to another folder. |
| **Search** | The text of every chat. **Only my prompts** with no words lists every prompt you typed, in every agent, newest first. |
| **Settings** | The vault, starting with Windows, extra folders to read, and an optional check for a new version. |

The **Project** box beside the tabs limits Chats, Files, Recover and Search to one project; choosing a project in Recover's list does the same. The status bar's counts open the tab they count, and its vault state opens Settings. The first page shows the account `ttk` prints, with a bar of how much of the logs is conversation.

A restored file is labelled by how complete its log is: **exact** (the whole file is in the log), **reconstructed** (logged edits applied to a known version), or **partial** (some of it is missing, so it is saved with a `.partial` extension).

![The Search tab with Only my prompts ticked and no words: every prompt from every agent, newest first, with a prompt that was rewound labelled as such.](docs/images/search.png)

## The vault

With the vault on, every transcript is kept in the data folder, along with the files a transcript points at: saved tool output, subagent details, file snapshots, pasted text and each agent's session metadata.

- Copies are hard links: while the original exists, both names share the same data on disk, so the vault adds next to nothing. When the agent deletes the original, the vault's link keeps the data, and from then on it takes the file's size. On another drive, plain copies are used instead.
- A hard link follows a change made to the file in place. That is harmless for logs, which only grow, but some agents write a file again whole: Cline, Roo Code and Kilo Code their task files, for one. So a JSON, YAML or Markdown file that changed in the last 30 days is a real copy instead, renewed when it changes. When the new content does not carry on from the old (it got shorter, or was rewritten), the old copy is kept beside it as `<name>.earlier-1`. Once such a file has gone 30 days without a change it becomes a link again. These copies take disk space while they last.
- For logs and settled files, the vault protects against deletion, not against something rewriting them.
- A chat that exists only in the vault is marked as kept. Its files can still be restored, and Resume copies it back first.
- `ttk` updates the vault in the background at most every 15 minutes while you use it. In the app, **Start with Windows** keeps it current from the notification area.

The vault is off until you turn it on. If Claude Code's 30-day deletion is all you want to stop, raising `cleanupPeriodDays` in its settings is simpler; the vault also covers the other agents, reinstalls, and a cleanup that runs anyway.

## Supported agents

| Agent | Chats | File versions | Resume | Location |
| --- | --- | --- | --- | --- |
| Claude Code | Everything | From writes, edits, reads and file snapshots | `claude --resume` | `~/.claude/projects` (`CLAUDE_CONFIG_DIR`) |
| Codex | Everything | From patches. Codex reads files through the shell, so a file it only edited may come back partial | `codex resume` | `~/.codex/sessions` (`CODEX_HOME`) |
| Cursor | Prompts, replies and tool calls, but no tool output | From writes, edits and patches. Cursor does not log reads, so a file it only edited may come back partial. It logs no tool results either, so an edit you rejected shows as a version too | | `~/.cursor/projects/*/agent-transcripts` |
| Gemini CLI | Everything | From writes, edits and whole reads | `gemini --resume` | `~/.gemini/tmp/*/chats` (`GEMINI_CLI_HOME`) |
| Copilot CLI | Everything except what a rewind removed: Copilot CLI deletes those events from its log. Includes logs from versions before 1.0, which current versions no longer open | From creates, edits, patches and whole reads | `copilot --resume` | `~/.copilot/session-state` (`COPILOT_HOME`) |
| VS Code Copilot Chat | Prompts, replies, reasoning and one line per tool call, including chats from versions that wrote one JSON file per chat | None: edits are logged as ranges of text, not whole files | | `Code/User/workspaceStorage` in `%APPDATA%`, `~/Library/Application Support` or `~/.config`; Insiders and VSCodium too |
| Cline, Roo Code, Kilo Code | Prompts, replies, reasoning, commands with their output, and one line per tool call. Kilo Code 7 keeps its chats in a database and is not read; the tasks its earlier versions left are | From writes, edits and patches that ran. An edit that asked for approval counts only when the log shows it approved, which older Cline versions do not record; such an edit is marked in the chat | | `Code/User/globalStorage/<extension>/tasks` in `%APPDATA%`, `~/Library/Application Support` or `~/.config`; Insiders, VSCodium, Cursor and Windsurf too |
| Qwen Code | Everything except subagents' messages. A branch the user went back from is kept and marked | From writes and edits that succeeded | `qwen --resume` | `~/.qwen/projects/*/chats` (`QWEN_HOME`) |
| Pi | Everything. A branch the user left is kept and marked, with Pi's summary of it | From writes and edits that succeeded | `pi --session` | `~/.pi/agent/sessions` (`PI_CODING_AGENT_SESSION_DIR`) |
| Antigravity | Prompts, replies and tool calls, cut short by its own log | Only from writes short enough to be logged whole. It logs no tool results, so a write you rejected shows as a version too | | `~/.gemini/antigravity/brain` |

Claude Code, Codex, Cursor, Antigravity and VS Code Copilot Chat have been read from real logs. Gemini CLI, Copilot CLI, Cline, Roo Code, Kilo Code, Qwen Code and Pi are read as their published source and documentation describe, and tested on made-up sessions; they have not met real logs yet.

Not read yet: Windsurf, OpenCode, Factory Droid, Kiro and others. [CONTRIBUTING](CONTRIBUTING.md) describes how to add one.

Antigravity keeps its full conversations encrypted. What it leaves readable is a summary log that cuts messages at about 1,000 characters and tool arguments at 256. Cut text is labelled wherever it is shown.

To read another location, such as a backup or a WSL home folder, run `ttk add <folder>`, or click **Add folder** in the app or drop a folder or `.jsonl` file on its window. The agent is told apart by the file's contents. A chat that is also in the agent's own folder is listed once.

## Compared with

These read the same logs. Facts are from each project's own README, November 2026.

| | Transcript Toolkit | [deja-vu](https://github.com/vshulcz/deja-vu) | [cass](https://github.com/Dicklesworthstone/coding_agent_session_search) | [Claude Code History Viewer](https://github.com/jhlee0409/claude-code-history-viewer) | [claude-mem](https://github.com/thedotmack/claude-mem) |
| --- | --- | --- | --- | --- | --- |
| What it is | Command, and a Windows app | Command with a search screen, MCP server and hooks | Terminal UI and command | Desktop app and web server | Plugin that records sessions and adds summaries to new ones |
| Agents | 12 | 48 | 30+ | 31 | Several, through hooks |
| Calls a model | No | No | No; optional local model for semantic search | No | Yes |
| Keeps chats an agent deletes | Every transcript, as hard links where it can | Holds sessions an agent purged | Not described | Full backup of Claude Code on request | Keeps its summaries, not transcripts |
| Gives files back | Every version an agent wrote, edited or read, labelled by how complete it is | Code an agent overwrote, from its edits | Not described | Recent edits | No |
| Brings context to an agent | A skill the agent uses when asked | MCP, a skill, and hooks that add context unasked | Output made for agents to read | No | Adds summaries to every new session |

Where they are better: deja-vu reads four times as many agents and can bring earlier context into a session without being asked. cass has semantic search and a full terminal UI. Claude Code History Viewer runs on macOS and Linux as well and shows usage and cost. claude-mem writes summaries with a model and adds them on its own.

What this one does differently: it rebuilds whole files from the logs and says how complete each version is, its Windows app is a single 1 MB program with no installer and no runtime, and its vault keeps every transcript as hard links, which add next to nothing to disk use while the originals exist.

## Limitations

- Only files that an agent wrote or read can be restored, and only as completely as its log allows (see Supported agents).
- A file is listed as missing if nothing is at its original path. It may have been moved or renamed.
- If a file changed outside the agent, the latest logged version may be older than the file on disk. `ttk file` says when the two differ.
- The vault has only the transcripts that existed when it was last updated.
- Most log formats are undocumented, and all of them change. A record this version does not understand is skipped, not guessed at.
- `ttk` has been used on real transcripts on Windows only. On Linux and macOS it passes the same tests against the demo transcripts, in CI and (for Linux) in WSL with Ubuntu 24.04, but it has not met real agent logs there yet. The app is for Windows only.

## Privacy and safety

- Transcripts are opened read-only, and nothing from them is sent anywhere. `ttk` has no networking code. The app asks GitHub for the latest release only when you click **Check now** or turn on the weekly check ([details](SECURITY.md#what-it-sends)).
- A restore never overwrites a file that exists, and neither does `ttk export --out`. The app's Save dialogs ask first.
- `ttk` masks API keys, tokens, passwords, private keys, email addresses and your user name in the chats, file versions and briefs it prints or exports, and in `ttk doctor`'s report. The app does the same with **Hide secrets**. `ttk restore` writes a file back exactly as it was. Detection is by pattern; read anything before you share it.
- **Start with Windows** adds a single value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` and removes it when turned off.

Settings, caches and the vault are kept in one data folder: `%LOCALAPPDATA%\TranscriptToolkit` on Windows, `~/Library/Application Support/TranscriptToolkit` on macOS, `~/.local/share/transcript-toolkit` on Linux. The caches hold the text of your conversations, so treat the folder like the transcripts themselves. Delete it to reset everything.

## If something could not be read

When a reader fails on a log, that log is skipped, written to `unreadable.txt` in the data folder, and not tried again by the same version, so one bad file cannot stop the app from starting. `ttk doctor` and the app's status bar say how many were skipped.

That is a bug here, not in your files. To report it without sharing what the log says, run `ttk doctor --shape <file>` on it: the output has record kinds, key names and sizes, and none of the content. `ttk doctor --rebuild` tries everything again.

## Keyboard shortcuts in the app

| Key | Action |
| --- | --- |
| `Ctrl+1` to `Ctrl+5` | Switch tabs |
| `Ctrl+Shift+F` | Search |
| `Ctrl+L` | Filter the list |
| `Ctrl+F`, `Enter`, `F3` | Find in the text pane (`Shift` to search backwards) |
| `Alt+Up`, `Alt+Down` | Previous or next prompt |
| `Ctrl+S` | Save a version or export a chat |
| `Ctrl+A`, `Ctrl+C` | Select all, copy |
| `Enter` | Open the selected item |
| `F5` | Rescan |

Lists also have right-click menus. `TranscriptToolkit.exe --backup` updates the vault and exits without opening a window.

## Building

Building needs Rust 1.82 or later, and on Windows the Visual Studio C++ build tools.

```
cargo build --release
cargo test --release
```

This writes `target/release/ttk` and, on Windows, `target/release/TranscriptToolkit.exe`. The released app is built smaller, with `cargo build --profile app -p transcript-toolkit-win`. [CONTRIBUTING.md](CONTRIBUTING.md) explains how the code is laid out, how the tests work, and how to add an agent.

## License

MIT
