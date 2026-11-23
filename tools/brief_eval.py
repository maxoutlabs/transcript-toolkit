"""Checks how much of a chat survives in its brief, and how well an agent does when it can look further.

For each chat: take a few whole exchanges spread across it, have a model write factual questions that the
excerpts answer, then have a smaller model answer them, and a third call judge the answers.

Usage: brief_eval.py <budget|agent> [chat ids...]
  <budget>  answer from the brief alone, at that token budget
  agent     answer the way the skill is meant to be used: read the brief, then open turns with ttk

For example, after picking some chats with several exchanges (`ttk recent --all --agent claude`):
  python tools/brief_eval.py 3000 <id> <id> ...
  python tools/brief_eval.py agent <id> <id> ...

It needs `ttk` and `claude` on the PATH. It calls `claude -p`, so it spends a little of your Claude usage
(about a dollar for eight chats the first time, a few cents after that), and the chats' content goes to the
model, as it would when an agent reads a brief. Questions are cached per chat in a folder outside the
repository (they hold text from your chats), so runs can be compared. It runs from this folder so the helper
sessions are not filed under the project being worked on.
"""
import json, os, re, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
BUDGET = sys.argv[1] if len(sys.argv) > 1 else "3000"
IDS = sys.argv[2:]
if not IDS:
    sys.exit("Give the ids of some of your own chats: ttk recent --all --agent claude")
ENV = {k: v for k, v in os.environ.items() if k not in ("CLAUDE_CODE_SESSION_ID",)}
CLAUDE = shutil.which("claude") or "claude"
CACHE = os.path.join(tempfile.gettempdir(), "ttk-brief-eval")
os.makedirs(CACHE, exist_ok=True)


def ttk(*args):
    r = subprocess.run(["ttk", *args], capture_output=True, text=True, encoding="utf-8", errors="replace", cwd=HERE, env=ENV)
    return r.stdout


def run_claude(model, prompt, extra=()):
    """One headless call. The prompt goes in on stdin, so nothing has to survive a shell's quoting."""
    r = subprocess.run([CLAUDE, "-p", "--model", model, "--output-format", "json", *extra], input=prompt, capture_output=True, text=True, encoding="utf-8", errors="replace", cwd=HERE, env=ENV)
    try:
        o = json.loads(r.stdout)
    except Exception:
        return {}
    if isinstance(o, list):
        o = next((x for x in reversed(o) if isinstance(x, dict) and x.get("type") == "result"), {})
    return o


def as_list(o):
    m = re.search(r"\[.*\]", o.get("result") or "", re.S)
    try:
        return json.loads(m.group(0)) if m else None
    except Exception:
        return None


def ask(model, instruction, material):
    o = run_claude(model, instruction + "\n\n----\n\n" + material, ("--max-turns", "1"))
    return as_list(o), float(o.get("total_cost_usd") or 0)


total = {"correct": 0, "partial": 0, "missing": 0, "wrong": 0}
cost = 0.0
misses = []
for cid in IDS:
    head = ttk("show", cid, "--prompts", "--budget", "200").splitlines()
    turns = sorted({int(m.group(1)) for l in head for m in [re.match(r"\[(\d+)\]", l)] if m and "rewound" not in l})
    if len(turns) < 2:
        print(f"{cid}: too short, skipped")
        continue
    qfile = os.path.join(CACHE, cid + ".json")
    if os.path.exists(qfile):
        qs = json.load(open(qfile, encoding="utf-8"))
    else:
        # Up to six exchanges, evenly spread, always including the first and the last.
        n = min(6, len(turns))
        picks = sorted({turns[round(i * (len(turns) - 1) / (n - 1))] for i in range(n)})
        excerpts = "\n\n".join(f"=== TURN {t} ===\n" + ttk("show", cid, "--turn", str(t), "--budget", "2200") for t in picks)
        qs, c = ask("sonnet", "Below are whole exchanges from one coding-agent chat. Write 5 questions that someone picking this work up again would need answered: decisions made and why, the state things were left in, what was tried and did not work, specific names or numbers, what comes next. Each answer must be a short fact stated in the excerpts, and the questions should come from different turns. Reply with only a JSON list: [{\"q\": \"...\", \"a\": \"...\", \"turn\": N}]", excerpts)
        cost += c
        if not qs:
            print(f"{cid}: could not write questions")
            continue
        json.dump(qs, open(qfile, "w", encoding="utf-8"), indent=1)
    numbered = "\n".join(f"{i + 1}. {q['q']}" for i, q in enumerate(qs))
    if BUDGET == "agent":
        o = run_claude("haiku", f"Answer these questions about an earlier chat on this machine, chat id {cid}. Look things up with ttk: `ttk show {cid}` prints a brief, `ttk show {cid} --turn N` prints one exchange in full, and `ttk find <words> --chat {cid}` searches inside the chat. Open turns until you can answer. When done, reply with only a JSON list of answer strings, one per question, in order. If something is truly not in the chat, answer: not in chat.\n\nQuestions:\n{numbered}",
                       ("--max-turns", "16", "--allowedTools", "Bash(ttk show:*)", "Bash(ttk find:*)"))
        answers, c = as_list(o), float(o.get("total_cost_usd") or 0)
        note = f"agent used {o.get('num_turns')} turns, ${c:.3f}"
    else:
        brief = ttk("show", cid, "--budget", BUDGET)
        answers, c = ask("haiku", "Answer each question using only the brief below the line. If the brief does not contain the answer, answer exactly: not in brief. Reply with only a JSON list of strings, one per question, in order.\n\nQuestions:\n" + numbered, brief)
        note = f"brief {len(brief) // 4} tokens"
    cost += c
    if not answers or len(answers) != len(qs):
        print(f"{cid}: could not answer ({note})")
        continue
    verdicts, c = ask("haiku", "For each item below the line, compare the given answer with the reference answer. Reply with only a JSON list with one word per item: \"correct\" (same fact), \"partial\" (part of it), \"missing\" (says it is not there), or \"wrong\".", json.dumps([{"question": q["q"], "reference": q["a"], "given": a} for q, a in zip(qs, answers)], indent=1))
    cost += c
    if not verdicts or len(verdicts) != len(qs):
        print(f"{cid}: could not judge")
        continue
    row = []
    for q, a, v in zip(qs, answers, verdicts):
        v = v if v in total else "wrong"
        total[v] += 1
        row.append(f"t{q.get('turn')}:{v}")
        if v != "correct":
            misses.append((cid, q.get("turn"), max(turns), v))
    print(f"{cid}: {note}, {len(turns)} live turns (last {max(turns)}) -> " + " ".join(row), flush=True)

n = sum(total.values())
print(f"\n{BUDGET}: {n} questions | " + " | ".join(f"{k} {v} ({100 * v // max(n, 1)}%)" for k, v in total.items()) + f" | cost ${cost:.2f}")
where = {"first": 0, "middle": 0, "last": 0}
for cid, t, last, v in misses:
    where["last" if t == last else "first" if t == 1 else "middle"] += 1
print("misses by where the fact was:", where)
