"""Makes the app's recording from the frames tour.ps1 wrote: python tour_gif.py <frames folder> <out.gif>

One palette is taken from all the frames together, so colours do not shift from one frame to the next, and
nothing is dithered, so text stays sharp. Needs Pillow."""
import glob
import os
import sys

from PIL import Image

frames_dir, out = sys.argv[1], sys.argv[2]
files = sorted(glob.glob(os.path.join(frames_dir, "f*.png")))
# How long each step is shown, in milliseconds: the first page, Chats, the chat, three prompts, a day in the
# grid, Files, Recover, Search.
hold = [2600, 1300, 1800, 1300, 1300, 1600, 2000, 2200, 2200, 2600]
if len(files) != len(hold):
    sys.exit(f"expected {len(hold)} frames, found {len(files)}")
frames = [Image.open(f).convert("RGB").resize((940, 620), Image.LANCZOS) for f in files]
strip = Image.new("RGB", (940, 620 * len(frames)))
for i, f in enumerate(frames):
    strip.paste(f, (0, 620 * i))
palette = strip.quantize(colors=128, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE)
q = [f.quantize(palette=palette, dither=Image.Dither.NONE) for f in frames]
q[0].save(out, save_all=True, append_images=q[1:], duration=hold, loop=0, optimize=True, disposal=1)
print(f"{len(q)} frames, {sum(hold) / 1000} s, {os.path.getsize(out) // 1024} KB")
