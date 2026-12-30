#!/usr/bin/env python3
"""Draws the Terminal cat: app icons for Mac and Windows, and the GitHub banner. Needs Pillow.

The same 16 by 16 grid is in Sources/Cat.swift and windows/Cat.cs.
Usage: make_icons.py [FOLDER_WITH_FONTS]   (Pixelify.ttf and Plex.ttf, only for the banner)
"""
import os, sys
from PIL import Image, ImageDraw, ImageFont

INDIGO, PHOSPHOR, DEEP, SCREEN = (58, 48, 176), (201, 197, 255), (29, 23, 102), (246, 245, 255)
HEAD = ["..#..........#..", "..##........##..", "..###......###..", "..############.."] + [".##############."] * 9 + ["..############..", "...##########..."]
FACES = {
    "needs": [(x + i, 6 + j) for x in (3, 10) for i in range(3) for j in range(3) if (i, j) != (1, 1)] + [(7, 11), (8, 11)],
    "done": [(3, 8), (4, 7), (5, 8), (10, 8), (11, 7), (12, 8), (7, 10), (8, 10)],
    "working": [(4, 5), (5, 6), (6, 7), (5, 8), (4, 9), (8, 9), (9, 9), (10, 9), (11, 9)],
    "idle": [(3, 8), (4, 8), (5, 8), (10, 8), (11, 8), (12, 8)],
    "error": [(x + i, 6 + j) for x in (3, 10) for i in range(3) for j in range(3) if (i + j) % 2 == 0] + [(6, 11), (7, 11), (8, 11), (9, 11)],
}
COLOURS = {"needs": (255, 66, 69), "done": (48, 209, 88), "working": (255, 146, 48), "idle": (163, 163, 171), "error": (255, 66, 69)}


def cat(d, x, y, k, head, ink, face="working"):
    for r, row in enumerate(HEAD):
        for c, on in enumerate(row):
            if on == "#":
                d.rectangle([x + c * k, y + r * k, x + (c + 1) * k - 1, y + (r + 1) * k - 1], fill=head)
    for c, r in FACES[face]:
        d.rectangle([x + c * k, y + r * k, x + (c + 1) * k - 1, y + (r + 1) * k - 1], fill=ink)


def tile(size, box, k):
    """A rounded indigo tile of `box` pixels in a `size` picture, with a cat whose pixels are k wide."""
    s = 8
    mask = Image.new("L", (size * s, size * s), 0)
    a = (size - box) * s / 2
    ImageDraw.Draw(mask).rounded_rectangle([a, a, a + box * s - 1, a + box * s - 1], radius=box * s * 0.2265, fill=255)
    im = Image.new("RGBA", (size, size), INDIGO + (0,))
    im.paste(Image.new("RGBA", (size, size), INDIGO + (255,)), mask=mask.resize((size, size), Image.LANCZOS))
    at = (size - 16 * k) // 2
    cat(ImageDraw.Draw(im), at, at + k // 2, k, PHOSPHOR, DEEP)
    return im


def tiny():
    """At 16 pixels there is no room for a tile, so the cat stands alone."""
    im = Image.new("RGBA", (16, 16), (0, 0, 0, 0))
    cat(ImageDraw.Draw(im), 0, 0, 1, (112, 101, 240), (255, 255, 255))
    return im


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    root = os.path.dirname(here)
    win = [tiny(), tile(20, 20, 1), tile(24, 24, 1), tile(512, 512, 22).resize((32, 32), Image.LANCZOS), tile(40, 40, 2), tile(48, 48, 2), tile(64, 64, 3), tile(128, 128, 5), tile(256, 256, 11)]
    win[-1].save(os.path.join(root, "windows", "Pspsps.ico"), sizes=[i.size for i in win], append_images=win[:-1])
    mac = [tiny(), tile(32, 26, 1), tile(64, 52, 2), tile(128, 103, 4), tile(256, 206, 9), tile(512, 412, 18), tile(1024, 824, 36)]
    mac[-1].save(os.path.join(root, "Resources", "Pspsps.icns"), append_images=mac[:-1])
    mac[-1].save(os.path.join(here, "icon-1024.png"))
    for name in FACES:
        im = Image.new("RGBA", (256, 256), (0, 0, 0, 0))
        cat(ImageDraw.Draw(im), 0, 8, 16, COLOURS[name], DEEP, name)
        im.save(os.path.join(here, f"status-{name}.png"))
    if len(sys.argv) > 1:
        big = ImageFont.truetype(os.path.join(sys.argv[1], "Pixelify.ttf"), 164); big.set_variation_by_axes([700])
        small = ImageFont.truetype(os.path.join(sys.argv[1], "Plex.ttf"), 29)
        im = Image.new("RGB", (1280, 640), (211, 207, 255)); d = ImageDraw.Draw(im)
        icon = tile(320, 320, 14); im.paste(icon, (84, 160), icon)
        d.text((458, 328), "pspsps", font=big, fill=DEEP, anchor="ls")
        end = 458 + d.textlength("pspsps", font=big)
        d.rectangle([end + 12, 232, end + 60, 327], fill=INDIGO)
        d.text((464, 412), "Claude Code calls you when it needs you.", font=small, fill=DEEP, anchor="ls")
        for i, name in enumerate(["needs", "done", "working", "idle"]): cat(d, 460 + i * 98, 448, 4, COLOURS[name], DEEP, name)
        im.save(os.path.join(here, "github-banner.png"))


main()
