"""Renders a terminal recording of real ttk commands on the demo in D:\\demo as a GIF.
Usage: python term.py <ttk> <demo folder> <out.gif>"""
import os, subprocess, sys, textwrap
from PIL import Image, ImageDraw, ImageFont

ttk, demo, out = sys.argv[1], sys.argv[2], sys.argv[3]
env = dict(os.environ, TTK_HOME=os.path.join(demo, "home"), TTK_DATA=os.path.join(demo, "data-term"), TTK_NOW="2026-11-15T12:00:00Z",
           TTK_TZ_MINUTES="0", TTK_NO_BACKGROUND="1", USERNAME="you", USER="you")
for v in ("CLAUDE_CONFIG_DIR", "CODEX_HOME"):
    env.pop(v, None)
cwd = os.path.join(demo, "work", "tidewatch")
for f in ("stations.md",):
    p = os.path.join(cwd, "docs", f)
    if os.path.exists(p):
        os.remove(p)

COMMANDS = [
    ["ttk"],
    ["ttk", "find", "separator"],
    ["ttk", "show", "3a9e", "--turn", "3"],
    ["ttk", "file", "report.py"],
    ["ttk", "restore", "docs/stations.md"],
]
COLS, ROWS = 112, 30
font = ImageFont.truetype("C:/Windows/Fonts/consola.ttf", 15)
bold = ImageFont.truetype("C:/Windows/Fonts/consolab.ttf", 15)
cw = font.getbbox("M")[2]
ch = 19
pad = 14
W, H = pad * 2 + cw * COLS, pad * 2 + ch * ROWS + 26
BG, FG, DIM, GREEN, WHITE = (12, 12, 12), (204, 204, 204), (118, 118, 118), (22, 198, 12), (242, 242, 242)


def run(cmd):
    r = subprocess.run([ttk] + cmd[1:], cwd=cwd, env=env, capture_output=True, text=True, encoding="utf-8")
    return (r.stdout + r.stderr).rstrip("\n").replace(demo, "D:\\demo")


def wrap(text):
    lines = []
    for l in text.split("\n"):
        lines.extend(textwrap.wrap(l, COLS, drop_whitespace=False, replace_whitespace=False) or [""])
    return lines


def frame(lines):
    im = Image.new("RGB", (W, H), BG)
    d = ImageDraw.Draw(im)
    # A plain title bar, so it reads as a terminal window.
    d.rectangle([0, 0, W, 26], fill=(32, 32, 32))
    d.text((pad, 5), "Terminal - D:\\demo\\work\\tidewatch", font=font, fill=DIM)
    for i, (kind, t) in enumerate(lines[-ROWS:]):
        y = 26 + pad + i * ch
        if kind == "cmd":
            d.text((pad, y), "$ ", font=bold, fill=GREEN)
            d.text((pad + 2 * cw, y), t, font=bold, fill=WHITE)
        else:
            d.text((pad, y), t, font=font, fill=FG)
    return im


screen, frames, hold = [], [], []
for cmd in COMMANDS:
    typed = " ".join(cmd)
    # The first command is shown already run, so the first frame, which is all some viewers show, says something.
    if cmd is not COMMANDS[0]:
        for k in range(4, len(typed) + 1, 4):
            frames.append(frame(screen + [("cmd", typed[:k])]))
            hold.append(70)
    screen.append(("cmd", typed))
    if cmd is not COMMANDS[0]:
        frames.append(frame(screen))
        hold.append(400)
    for l in wrap(run(cmd)):
        screen.append(("out", l))
    frames.append(frame(screen))
    hold.append(3600)
    screen.append(("out", ""))
pal = Image.new("P", (16, 16))
pal.putpalette([c for rgb in (BG, FG, DIM, GREEN, WHITE, (32, 32, 32)) for c in rgb] * 42 + [0] * 12)
q = [f.quantize(colors=16, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE) for f in frames]
q[0].save(out, save_all=True, append_images=q[1:], duration=hold, loop=0, optimize=True)
print(len(q), "frames,", round(sum(hold) / 1000, 1), "s,", os.path.getsize(out) // 1024, "KB,", W, "x", H)
