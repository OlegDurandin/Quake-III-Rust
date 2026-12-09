"""Writes textures/rq3/facade.tga: one storey of a block of flats, two
windows wide (128 x 64, greyscale walls so shaders can tint them).

    python3 facade.py OUT_DIR

Our own image, so the pk3 can carry it; the far city in rq3dm3 uses it
instead of a brush per window band.
"""

import os
import random
import struct
import sys

W, H = 128, 64


def pixel(x, y, rng):
    # y = 0 is the top of the storey: slab, windows, spandrel
    n = rng.randint(-6, 6)
    in_win = 8 <= y < 40 and (12 <= x < 52 or 76 <= x < 116)
    frame = 7 <= y < 41 and (11 <= x < 53 or 75 <= x < 117) and not in_win
    if in_win:
        mullion = x in (31, 32, 95, 96) or y == 20
        if mullion:
            return (190 + n,) * 3
        return (48 + n, 58 + n, 74 + n)
    if frame:
        return (215 + n,) * 3
    if y < 4:
        return (150 + n,) * 3          # floor slab edge
    return (196 + n, 194 + n, 188 + n)


def main(out):
    rng = random.Random(7)
    rows = [[pixel(x, y, rng) for x in range(W)] for y in range(H)]
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "facade.tga"), "wb") as f:
        # uncompressed true colour, origin top left (descriptor bit 5)
        f.write(struct.pack("<BBBHHBHHHHBB", 0, 0, 2, 0, 0, 0, 0, 0, W, H, 24, 0x20))
        for row in rows:
            f.write(bytes(c for r, g, b in row for c in (max(0, min(255, b)), max(0, min(255, g)), max(0, min(255, r)))))


if __name__ == "__main__":
    main(sys.argv[1])
