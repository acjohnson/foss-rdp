#!/usr/bin/env python3
"""Deterministic changing X11 workload; synthetic colors, never user content."""
import argparse
import random
import tkinter as tk

parser = argparse.ArgumentParser()
parser.add_argument('--client-timing-marker', action='store_true',
                    help='fixed center marker for decoded UI pixel acceptance')
args = parser.parse_args()
rng = random.Random(4891)
root = tk.Tk()
root.overrideredirect(True)
root.geometry('1280x720+0+0')
canvas = tk.Canvas(root, width=1280, height=720, highlightthickness=0)
canvas.pack()
rectangles = [canvas.create_rectangle(x, y, x + 20, y + 20, outline='')
              for y in range(0, 720, 20) for x in range(0, 1280, 20)]

marker = (canvas.create_rectangle(600, 320, 680, 400, fill='#2266aa', outline='')
          if args.client_timing_marker else None)


def paint():
    for rectangle in rectangles:
        canvas.itemconfigure(rectangle, fill=f'#{rng.randrange(1 << 24):06x}')
    root.after(100, paint)


paint()
root.update()
print('workload ready', flush=True)
root.mainloop()
