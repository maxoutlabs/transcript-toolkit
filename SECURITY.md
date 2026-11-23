# Security

Transcripts hold whatever went through a coding agent: source code, file contents, commands and their output, and often credentials. This page says exactly what Transcript Toolkit does with them.

## What it reads

- The transcript folders of the agents it supports (see the README's Supported agents table), and any folder added with `ttk add` or **Add folder**.
- Files the agents saved beside their transcripts: tool output, file snapshots, pasted text.
- Files on disk whose paths appear in the transcripts, only to check whether they still exist and to compare them with logged versions.
- Claude Code's `settings.json`, for the `cleanupPeriodDays` value.

## What it writes

- Its own data folder (`%LOCALAPPDATA%\TranscriptToolkit`, `~/Library/Application Support/TranscriptToolkit` or `~/.local/share/transcript-toolkit`): settings, caches, the vault, handoff briefs, and the small scripts the app's Continue button starts an agent with. **The caches, the vault and the briefs contain the text of your conversations**, with secrets masked in briefs only. Protect the folder as you would the transcripts.
- A restored file, only where you ask, and never over an existing file. The same for `ttk export --out`.
- A chat exported or a version saved from the app, where you choose in the Save dialog, which asks before it replaces a file.
- With **Start with Windows** on: one value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
- With `ttk skill install`: one `SKILL.md` under `~/.claude/skills/recall/` and `~/.agents/skills/recall/`, each marked so that `ttk skill remove` deletes only what it wrote.
- With `ttk install`: a copy of `ttk` in a folder of your choice, `~/.local/bin` by default.
- Into an agent's own folder only when you resume a chat that exists only in the vault: the transcript is copied back to where the agent expects it.

## What it sends

Nothing from your transcripts, ever. `ttk` has no networking code.

The app makes one kind of request, and only when you ask for it: **Check now** in Settings, or the weekly check you can turn on there (it is off by default). That request is a `GET https://api.github.com/repos/<owner>/<repo>/releases/latest` with the user agent `TranscriptToolkit/<version>`, and the app reads the version and page address from the answer. All of it is in [`crates/win/src/net.rs`](crates/win/src/net.rs). Opening the release page, if you choose to, happens in your browser.

When `ttk continue` or the app's Continue button starts an agent, that agent sends the brief to its model, as it would anything else you give it.

## Secret masking

`ttk` masks API keys, tokens, passwords, private keys, email addresses and your user name in the chats and file versions it prints or exports, in `ttk doctor`'s report, and in briefs written for other agents. `ttk restore` writes a file back exactly as it was, secrets included. The app masks the same things when **Hide secrets** is on. Detection is by pattern, so it misses secrets with no recognisable shape. Read anything before you share it.

## Reporting a vulnerability

Please report security problems privately, through GitHub's **Report a vulnerability** button on the Security tab of this repository, not in a public issue. Include the version (`ttk --version`) and how to reproduce the problem, and never include real transcripts: `ttk demo` writes made-up ones to reproduce with.
