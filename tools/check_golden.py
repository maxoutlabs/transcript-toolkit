"""Runs the golden tests against an already built ttk, without cargo.

For checking a binary on a system where the project is not built: a Linux build made on another machine,
say. It reads the commands and expected outputs from crates/cli/tests, makes a demo with the given
binary, and compares. Only the `check(...)` comparisons are run; plain commands between them are run for
their effects, and the tests' other assertions are skipped. The output is normalised the same way the
Rust tests do it (`World::normal` and `mask_sizes` in crates/cli/tests/demo.rs).

Usage: python3 tools/check_golden.py <path to ttk> [scratch folder]
"""
import os, re, shutil, subprocess, sys, tempfile

# Golden files hold box-drawing characters, which a Windows console would otherwise fail to print.
sys.stdout.reconfigure(encoding="utf-8", errors="replace")

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TTK = os.path.abspath(sys.argv[1])
SCRATCH = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else tempfile.mkdtemp(prefix="ttk-golden-")
TESTS = open(os.path.join(REPO, "crates", "cli", "tests", "demo.rs"), encoding="utf-8").read()
GOLDEN = os.path.join(REPO, "crates", "cli", "tests", "golden")
UNITS = (" B ", " KB", " MB", " GB", " tokens", " bytes")


def env_for(root):
    e = {k: v for k, v in os.environ.items() if k not in ("CLAUDE_CONFIG_DIR", "CODEX_HOME", "CLAUDE_CODE_SESSION_ID", "CLAUDE_SESSION_ID", "CODEX_SESSION_ID")}
    e.update(TTK_HOME=os.path.join(root, "home"), TTK_DATA=os.path.join(root, "data"), TTK_NOW="2026-11-15T12:00:00Z", TTK_TZ_MINUTES="0", USERNAME="nobody-here", USER="nobody-here", TTK_NO_BACKGROUND="1")
    return e


def mask_sizes(text):
    out = []
    for line in text.splitlines(keepends=True):
        whole = " of logs hold " in line
        def repl(m):
            number = m.group(0).rstrip(".,")
            after = line[m.start() + len(number):]
            return ("#" if whole or after.startswith(UNITS) else number) + m.group(0)[len(number):]
        out.append(re.sub(r"[0-9][0-9.,]*", repl, line))
    return "".join(out)


def normal(root, text):
    text = text.replace("\r\n", "\n").replace(root, "<ROOT>")
    claude = re.sub(r"[^0-9A-Za-z]", "-", root)
    cursor = re.sub(r"[^0-9A-Za-z]+", "-", root).strip("-")
    for name in (claude, cursor, cursor[:1].lower() + cursor[1:]):
        text = text.replace(name, "<ROOT>")
    return mask_sizes(text.replace("\\", "/"))


def run(root, args):
    r = subprocess.run([TTK, *args], cwd=os.path.join(root, "work", "tidewatch"), env=env_for(root), capture_output=True)
    return r.returncode, normal(root, r.stdout.decode("utf-8", "replace")), normal(root, r.stderr.decode("utf-8", "replace"))


def args_of(text):
    return [a.encode().decode("unicode_escape") for a in re.findall(r'"((?:[^"\\]|\\.)*)"', text)]


passed = failed = 0
for n, body in enumerate(re.split(r"#\[test\]\s*fn ", TESTS)[1:]):
    name = body.split("(")[0]
    if "check(&w" not in body:
        continue
    root = os.path.join(SCRATCH, f"world-{n}")
    shutil.rmtree(root, ignore_errors=True)
    made = subprocess.run([TTK, "demo", root], env=env_for(root), capture_output=True)
    if made.returncode != 0:
        sys.exit(f"ttk demo failed: {made.stderr.decode()}")
    for line in body.splitlines():
        m = re.search(r'check\(&w, "([^"]+)", &\[(.*)\], (\d)\);', line)
        if m:
            code, out, err = run(root, args_of(m.group(2)))
            want = open(os.path.join(GOLDEN, m.group(1) + ".txt"), encoding="utf-8").read().replace("\r\n", "\n")
            got = err if m.group(3) == "2" else out
            if code == int(m.group(3)) and got == want:
                passed += 1
            else:
                failed += 1
                print(f"FAILED {name}: {m.group(1)} (exit {code}, wanted {m.group(3)})")
                at = next((i for i, (a, b) in enumerate(zip(want, got)) if a != b), min(len(want), len(got)))
                line = want.count("\n", 0, at) + 1
                print(f"   first difference on line {line}, character {at}:")
                print(f"   want: {want[max(0, at - 60):at + 60]!r}\n   got:  {got[max(0, at - 60):at + 60]!r}")
            continue
        m = re.search(r'w\.run\(&\[(.*?)\]\)', line)
        if m and "format!" not in line:
            run(root, args_of(m.group(1)))
print(f"{passed} passed, {failed} failed  ({TTK})")
sys.exit(1 if failed else 0)
