# Changelog

Each release's section is copied into its release notes, so it is written for people using the tools.

## 0.3.0 - unreleased

The first public release.

### The `ttk` command

- `ttk` on its own reports what is on the machine: chats per agent and their size, the oldest chat, what Claude Code will delete within a week, how much of the logs is conversation, compactions, and key-shaped strings left in the logs.
- `ttk recent`, `ttk find`, `ttk show`: list, search and read chats, scoped to the project of the current folder (`--all` for every project). Output fits a token budget, masks secrets and ends with the command to run next.
- `ttk show` prints a brief built without calling a model, or the prompts word for word (`--prompts`), one exchange (`--turn N`, with `--tools` for tool output), the whole chat (`--full`) or the compaction summaries (`--summary`).
- `ttk export` writes a chat as Markdown, or as one web page that opens in any browser and fetches nothing. It can hold the conversation, the conversation and one line per tool call, or everything with tool output folded away. It masks secrets and never writes over a file.
- `ttk continue` hands a chat to a new session in Claude Code, Codex, Cursor, Gemini CLI or Copilot CLI through a brief.
- `ttk file` lists, prints and compares the versions of a file that agents wrote, edited or read; `ttk file --deleted` lists files that are gone; `ttk restore` writes a version back without ever overwriting a file.
- `ttk vault` keeps a copy of every transcript and the files it refers to, as hard links. A JSON, YAML or Markdown file that changed in the last 30 days, which an agent may write again whole, is a real copy instead, renewed when it changes, with the old copy kept beside it when the new content does not carry on from it; it becomes a link once it settles. While the vault is on, a `ttk` command that reads the chats updates it in the background at most every 15 minutes. One update runs at a time.
- `ttk skill install` lets Claude Code, Codex, Cursor, Gemini CLI, Copilot CLI, Cline, Qwen Code and Pi use `ttk` (the `recall` skill).
- `ttk add` and `ttk remove` choose extra folders to read, such as a backup; the app's Sources list is the same list. A chat that is also in the agent's own folder is listed once.
- `ttk demo` writes a made-up set of transcripts to try everything on.
- A mistake in a command is reported, not ignored: an option the command does not use, a word too many, an option with one dash. `ttk find "two words"` looks for the phrase.

### The Windows app

- Tabs for Chats, Files, Recover, Search and Settings, in a window under 1 MB with no installer.
- One **Project** box for every tab, and a grid of chats per day above the chat list: clicking a day lists that day's chats. The status bar's counts and vault state open the tab they are about.
- The first page shows the same account as `ttk`: how many chats, how old, what Claude Code is about to delete, how much of the logs is conversation (also as a bar), and key-shaped strings left in them. The vault choice is beneath it.
- Continue a chat in a new session from the Chats tab.
- Search can look at your own prompts only. With no words it lists every prompt you typed, in every agent, newest first. Copy puts the whole message on the clipboard.
- Export offers the same choices as `ttk export`, each with its size in tokens, and says when a file it wrote contains key-shaped strings.
- Code in prompts and replies is shown in a second colour, tool lines name files relative to the project, and the chat list has more room for titles. A strip beside the scrollbar marks prompts, compactions and search matches, and a click on it goes there. Double-clicking a tool call shows what that one call returned.
- Recover separates files that vanished from a folder that still exists from files whose whole project folder is gone.
- Prompts that were rewound or typed while the agent was working are labelled.
- Settings can check GitHub for a newer version, when you click **Check now** or weekly if you turn that on. It is off by default and is the only network request either program makes.

### Agents

- Claude Code, Codex and Cursor (agent transcripts). Prompts typed while the agent was working, rewinds, rollbacks, recaps, slash commands and background-task notices are read correctly.
- Antigravity, from the summary log it leaves readable. Text that log cut short is labelled as such.
- VS Code Copilot Chat: the log of changes VS Code keeps for each chat, and the single JSON file older versions wrote, in VS Code, Insiders and VSCodium. Chats only: VS Code logs edits as ranges of text, so it gives no file versions. Checked on real chats.
- Copilot CLI, from the event log in `~/.copilot/session-state`, including the logs that versions before 1.0 wrote, which current versions no longer open. A file version is only taken from a tool call that succeeded. Written from Copilot CLI's published event schema and tested on made-up sessions; not yet checked against real Copilot CLI logs.
- Gemini CLI, including its edit records (rewritten messages, results added later, rewinds) and the older one-document sessions. Written from Gemini CLI's source and tested on made-up sessions; not yet checked against real Gemini CLI logs.
- Cline, Roo Code and Kilo Code, in VS Code, Insiders, VSCodium, Cursor and Windsurf. For Kilo Code, the tasks its versions before 7 left; Kilo Code 7 keeps chats in a database that is not read. A file version is only taken from an edit the log shows ran; an edit that asked for approval and is not marked as approved is labelled so in the chat. `ttk add` finds their task folders too. Written from their source and tested on made-up sessions; not yet checked against real logs.
- Qwen Code: the chat on the branch the user ended on, with branches they went back from kept and marked. A file version is only taken from a tool call that succeeded. Written from Qwen Code's source and tested on made-up sessions; not yet checked against real logs.
- Pi: the same, from Pi's documented session format, with Pi's summary of a branch the user left. Not yet checked against real logs.

### Platforms

- Windows: used on real transcripts.
- Linux: passes the full test suite against the demo transcripts. Not yet used on real Linux transcripts.
- macOS: builds. Not yet run.
