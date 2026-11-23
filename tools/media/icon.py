"""Draws the app's icon and writes every file made from it: python tools/media/icon.py (from the repository root)

  crates/win/assets/icon.ico   the Windows app and its notification-area icon: 16 and 32 pixels
  docs/images/logo.svg         the 32-pixel icon as squares, for the README and the site's tab
  docs/images/icon-16.png      the 16-pixel icon, for the site's title bar

The icon is a transcript page with a green restore badge. The 16-pixel one is drawn separately, not scaled
down from the 32, so it stays sharp in title bars and the notification area. Needs Pillow."""
import os

from PIL import Image

COLOURS = {
    "K": (0, 0, 0), "W": (255, 255, 255), "L": (192, 192, 192), "D": (128, 128, 128),
    "N": (0, 0, 128), "T": (0, 128, 128), "G": (0, 170, 0), "g": (0, 100, 0), "H": (85, 255, 85),
}

# The badge: a green disc with a white arrow pointing up, as in "put it back".
BADGE_32 = [
    "....KKKKKKK....",
    "..KKHHHHHHHKK..",
    ".KHHHGGWGGGGgK.",
    ".KHGGGWWWGGGgK.",
    "KHGGGWWWWWGGGgK",
    "KHGGWWWWWWWGGgK",
    "KHGWWWWWWWWWGgK",
    "KHGGGGWWWGGGGgK",
    "KHGGGGWWWGGGGgK",
    "KHGGGGWWWGGGggK",
    "KGGGGGWWWGGGggK",
    ".KGGGGWWWGGggK.",
    ".KgGGGGGGGgggK.",
    "..KKgggggggKK..",
    "....KKKKKKK....",
]
BADGE_16 = [
    "..KKKKK..",
    ".KHHWHHK.",
    "KHGWWWGgK",
    "KGWWWWWgK",
    "KGGGWGGgK",
    "KGGGWGGgK",
    "KgGGWGggK",
    ".KgggggK.",
    "..KKKKK..",
]


def draw(size, page, ear, shadow, lines, badge, badge_at):
    """A page with a folded corner and a shadow, lines of text (yours in navy, the agent's in grey), and the badge."""
    g = [["."] * size for _ in range(size)]

    def px(x, y, c):
        if 0 <= x < size and 0 <= y < size:
            g[y][x] = c

    x0, y0, x1, y1 = page
    for y in range(y0 + shadow, y1 + 2):
        px(x1 + 1, y, "D")
    for x in range(x0 + shadow, x1 + 2):
        px(x, y1 + 1, "D")
    for y in range(y0, y1 + 1):
        for x in range(x0, x1 + 1):
            if x - (x1 - ear) > y - y0:
                continue
            edge = x in (x0, x1) or y in (y0, y1) or x - (x1 - ear) == y - y0
            px(x, y, "K" if edge else "W")
    for k in range(ear + 1):
        for x in range(x1 - ear, x1 - ear + k + 1):
            px(x, y0 + k, "L")
    for k in range(ear + 1):
        px(x1 - ear, y0 + k, "K")
        px(x1 - ear + k, y0 + ear, "K")
        px(x1 - ear + k, y0 + k, "K")
    for y, xa, xb, c in lines:
        for x in range(xa, xb + 1):
            px(x, y, c)
    bx, by = badge_at
    for y, row in enumerate(badge):
        for x, c in enumerate(row):
            if c != ".":
                px(bx + x, by + y, c)
    return g


def icon_32():
    g = draw(32, (4, 1, 22, 28), 6, 3, [], BADGE_32, (16, 16))
    for y in range(8, 28):  # a bevel down the right and along the bottom
        if g[y][21] == "W":
            g[y][21] = "L"
    for x in range(5, 22):
        if g[27][x] == "W":
            g[27][x] = "L"
    lines = [(6, 7, 7, "T"), (6, 9, 14, "N"), (8, 7, 17, "N"), (11, 7, 19, "D"), (13, 7, 16, "D"), (15, 7, 18, "D"),
             (18, 7, 7, "T"), (18, 9, 13, "N"), (20, 7, 12, "D"), (22, 7, 10, "D")]
    for y, xa, xb, c in lines:
        for x in range(xa, xb + 1):
            g[y][x] = c
    for y, row in enumerate(BADGE_32):  # the badge sits on top of the lines
        for x, c in enumerate(row):
            if c != ".":
                g[16 + y][16 + x] = c
    return g


def icon_16():
    lines = [(3, 3, 3, "T"), (3, 5, 7, "N"), (5, 3, 9, "N"), (7, 3, 9, "D"), (9, 3, 6, "D"), (11, 3, 5, "D")]
    return draw(16, (1, 0, 11, 14), 3, 2, lines, BADGE_16, (7, 7))


def image(g):
    im = Image.new("RGBA", (len(g[0]), len(g)), (0, 0, 0, 0))
    for y, row in enumerate(g):
        for x, c in enumerate(row):
            if c != ".":
                im.putpixel((x, y), COLOURS[c] + (255,))
    return im


def svg(g):
    """One rectangle per run of same-coloured pixels in a row."""
    rects = []
    for y, row in enumerate(g):
        x = 0
        while x < len(row):
            c, run = row[x], 1
            while x + run < len(row) and row[x + run] == c:
                run += 1
            if c != ".":
                rects.append(f'<rect x="{x}" y="{y}" width="{run}" height="1" fill="#{"%02x%02x%02x" % COLOURS[c]}"/>')
            x += run
    rects = "".join(rects)
    n = len(g)
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {n} {n}" shape-rendering="crispEdges">{rects}</svg>\n'


if __name__ == "__main__":
    small, large = image(icon_16()), image(icon_32())
    # Uncompressed bitmaps, as before: the app's resource compiler in build.rs copies them in unchanged.
    large.save("crates/win/assets/icon.ico", sizes=[(16, 16), (32, 32)], append_images=[small], bitmap_format="bmp")
    with open("docs/images/logo.svg", "w", newline="\n") as f:
        f.write(svg(icon_32()))
    small.save("docs/images/icon-16.png", optimize=True)
    for p in ("crates/win/assets/icon.ico", "docs/images/logo.svg", "docs/images/icon-16.png"):
        print(p, os.path.getsize(p), "bytes")
