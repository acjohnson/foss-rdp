#!/usr/bin/env python3
"""Small animated synthetic tiles; report actual Tk update cadence, not scanout."""
import argparse
import json
from pathlib import Path
import random
import time
import tkinter as tk

parser = argparse.ArgumentParser()
parser.add_argument('--fps', type=int, choices=(60, 90, 120), required=True)
parser.add_argument('--report', type=Path, required=True)
parser.add_argument('--orientation-markers', action='store_true')
parser.add_argument('--marker-color', choices=('#2266aa', '#aa4422'), default='#2266aa')
args = parser.parse_args()
rng = random.Random(4891)
root = tk.Tk()
root.overrideredirect(True)
root.geometry('1280x720+0+0')
canvas = tk.Canvas(root, width=1280, height=720, highlightthickness=0)
canvas.pack()
tiles = [canvas.create_rectangle(x, y, x + 160, y + 120, outline='')
         for y in range(0, 720, 120) for x in range(0, 1280, 160)]
canvas.create_rectangle(600, 320, 680, 400, fill=args.marker_color, outline='')
if args.orientation_markers:
    for x, y, color in [(100, 100, '#2266aa'), (1180, 100, '#aa4422'), (100, 620, '#22aa66'), (1180, 620, '#aa22aa')]:
        canvas.create_rectangle(x-32, y-32, x+32, y+32, fill=color, outline='')
started = time.monotonic()
updates = 0


def paint():
    global updates
    for tile in tiles:
        canvas.itemconfigure(tile, fill=f'#{rng.randrange(1 << 24):06x}')
    # Flush submitted X requests before counting the source update. This is not
    # a captured-frame or physical-presentation acknowledgement.
    root.update_idletasks()
    updates += 1
    elapsed = time.monotonic() - started
    if updates == 1 or updates % args.fps == 0:
        temporary = args.report.with_suffix('.tmp')
        temporary.write_text(json.dumps(dict(target_fps=args.fps, updates=updates,
                                            elapsed_seconds=elapsed)))
        temporary.replace(args.report)
    # Absolute deadlines avoid accumulating painting cost. Skip missed slots;
    # never catch up with an unbounded burst after a stall.
    next_slot = max(updates, int(elapsed * args.fps) + 1)
    delay = max(1, int(1000 * (next_slot / args.fps - elapsed) + 0.999))
    root.after(delay, paint)


paint()
root.update()
print('workload ready', flush=True)
root.mainloop()
