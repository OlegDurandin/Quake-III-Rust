#!/usr/bin/python3 -I
"""upscale.py: a high-resolution texture pack for Quake III from the
retail paks, made locally with Real-ESRGAN (realesrgan-ncnn-vulkan).

    upscale.py --base <dir with pak*.pk3> --bin <realesrgan-ncnn-vulkan>
               --out <zz_hires.pk3> [--scale 2|4] [--only substr] [--jobs N]
    upscale.py --pak <some.pk3> ... (the images of other paks, e.g. a map's)

Every .tga / .jpg under textures/, models/ and env/ (the last pak that
has a name wins, as in the game) is upscaled 4x with realesrgan-x4plus,
then scaled to --scale (default 4) of its size, and written under its
own name and format into a pk3 that sorts after the retail ones, so the
game loads it in their place. HUD, menu, font and icon art is left out:
the upscaler blurs flat 2D art.

--ui makes a pack of that 2D art instead (menu/, gfx/, icons/, sprites/,
levelshots/; e.g. zz_hires_ui.pk3): through realesrgan-x4plus-anime,
which keeps flat colours and hard edges, except the level shots, which
are pictures of the maps and go through realesrgan-x4plus. None of it
tiles: it is padded by repeating the edge pixels.

World textures tile: each one is padded with its opposite edges before
the upscale and cropped after, so the network sees the wrap and leaves
no seam. Model skins are padded by repeating the edge pixels.

The output is made from retail data: keep it local, never commit or
share it. Uses only the standard library and macOS sips.
"""

import argparse
import concurrent.futures
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import zipfile
import zlib

DIRS = ("textures/", "models/", "env/")
UI_DIRS = ("menu/", "gfx/", "icons/", "sprites/", "levelshots/")
MODEL = "realesrgan-x4plus"
UI_MODEL = "realesrgan-x4plus-anime"


def model_for(low, ui, net=None):
    """The upscaler's model for the image `low` (lower case name): `net`
    when given (--net), otherwise by kind."""
    if net:
        return net
    return UI_MODEL if ui and not low.startswith("levelshots/") else MODEL
PAD = 16


def collect(paks, only, dirs):
    """name (lower case) -> (pak path, member name), later paks winning."""
    files = {}
    for p in paks:
        with zipfile.ZipFile(p) as z:
            for n in z.namelist():
                low = n.lower()
                if low.startswith(dirs) and low.endswith((".tga", ".jpg")) and (not only or only in low):
                    files[low] = (p, n)
    return files


def png_read(path):
    """8-bit RGB / RGBA / grey PNG -> (width, height, channels, rows)."""
    d = open(path, "rb").read()
    i, idat = 8, b""
    while i < len(d):
        n, = struct.unpack(">I", d[i:i + 4])
        t, c = d[i + 4:i + 8], d[i + 8:i + 8 + n]
        i += 12 + n
        if t == b"IHDR":
            w, h, depth, ctype = struct.unpack(">IIBB", c[:10])
            if depth != 8 or ctype not in (0, 2, 4, 6):
                raise ValueError(f"{path}: PNG depth {depth} type {ctype}")
        elif t == b"IDAT":
            idat += c
    ch = {0: 1, 2: 3, 4: 2, 6: 4}[ctype]
    raw = zlib.decompress(idat)
    stride = w * ch
    rows, prev, o = [], bytearray(stride), 0
    for _ in range(h):
        f = raw[o]
        line = bytearray(raw[o + 1:o + 1 + stride])
        o += 1 + stride
        if f == 1:
            for x in range(ch, stride):
                line[x] = (line[x] + line[x - ch]) & 255
        elif f == 2:
            for x in range(stride):
                line[x] = (line[x] + prev[x]) & 255
        elif f == 3:
            for x in range(stride):
                a = line[x - ch] if x >= ch else 0
                line[x] = (line[x] + ((a + prev[x]) >> 1)) & 255
        elif f == 4:
            for x in range(stride):
                a = line[x - ch] if x >= ch else 0
                b = prev[x]
                c = prev[x - ch] if x >= ch else 0
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(line)
        prev = line
    return w, h, ch, rows


def png_write(path, w, h, ch, rows):
    ctype = {1: 0, 2: 4, 3: 2, 4: 6}[ch]
    raw = b"".join(b"\0" + bytes(r) for r in rows)

    def chunk(t, c):
        return struct.pack(">I", len(c)) + t + c + struct.pack(">I", zlib.crc32(t + c) & 0xffffffff)

    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, ctype, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b""))


def pad(w, h, ch, rows, wrap):
    """The image with PAD pixels on every side: the opposite edges
    (wrap) or the edge pixels repeated."""
    p = min(PAD, w, h)

    def sx(x):
        return x % w if wrap else min(max(x, 0), w - 1)

    def sy(y):
        return y % h if wrap else min(max(y, 0), h - 1)

    out = []
    for y in range(-p, h + p):
        src = rows[sy(y)]
        line = bytearray()
        for x in range(-p, w + p):
            i = sx(x) * ch
            line += src[i:i + ch]
        out.append(line)
    return w + 2 * p, h + 2 * p, out, p


def tga_read(path):
    """A TGA (types 2, 3 and RLE 10; 8, 24 or 32 bits) -> (width,
    height, channels, rows top down): RGB, or RGBA for 32 bits. Read here,
    not through sips: ImageIO drops an alpha channel that is 0 everywhere,
    which the game still reads."""
    d = open(path, "rb").read()
    idlen, cmap, itype = d[0], d[1], d[2]
    w, h = struct.unpack("<HH", d[12:16])
    bpp, desc = d[16], d[17]
    if cmap or itype not in (2, 3, 10) or bpp not in (8, 24, 32):
        raise ValueError(f"{path}: TGA type {itype} bpp {bpp}")
    px = bpp // 8
    i, need = 18 + idlen, w * h * px
    if itype in (2, 3):
        data = d[i:i + need]
    else:
        out = bytearray()
        while len(out) < need:
            c = d[i]
            i += 1
            n = (c & 0x7f) + 1
            if c & 0x80:
                out += d[i:i + px] * n
                i += px
            else:
                out += d[i:i + n * px]
                i += n * px
        data = bytes(out[:need])
    rows = []
    for y in range(h):
        r = data[y * w * px:(y + 1) * w * px]
        if px == 1:
            line = bytearray(w * 3)
            line[0::3] = line[1::3] = line[2::3] = r
            ch = 3
        else:
            ch = px
            line = bytearray(w * ch)
            line[0::ch], line[1::ch], line[2::ch] = r[2::px], r[1::px], r[0::px]
            if px == 4:
                line[3::4] = r[3::4]
        rows.append(line)
    if not desc & 0x20:
        rows.reverse()
    return w, h, ch, rows


def tga_write(path, w, h, rgb, alpha):
    """Writes RGB rows (top down) and alpha rows (or None for 24 bits) as
    the retail files are: uncompressed and bottom up. The game, as retail
    and ioq3, ignores the top-down bit of the header (tr_image_tga)."""
    px = 3 if alpha is None else 4
    head = struct.pack("<BBBHHBHHHHBB", 0, 0, 2, 0, 0, 0, 0, 0, w, h, 8 * px, 8 if px == 4 else 0)
    body = []
    for y in reversed(range(h)):
        r = rgb[y]
        line = bytearray(w * px)
        line[0::px], line[1::px], line[2::px] = r[2::3], r[1::3], r[0::3]
        if alpha is not None:
            line[3::4] = alpha[y]
        body.append(bytes(line))
    open(path, "wb").write(head + b"".join(body))


def split_alpha(rows):
    """RGBA rows -> (RGB rows, alpha rows)."""
    rgb, alpha = [], []
    for r in rows:
        line = bytearray(len(r) // 4 * 3)
        line[0::3], line[1::3], line[2::3] = r[0::4], r[1::4], r[2::4]
        rgb.append(line)
        alpha.append(bytearray(r[3::4]))
    return rgb, alpha


def grey_rgb(rows):
    """Grey rows -> RGB rows of the same grey."""
    out = []
    for r in rows:
        line = bytearray(len(r) * 3)
        line[0::3] = line[1::3] = line[2::3] = r
        out.append(line)
    return out


def sips(*args):
    subprocess.run(["sips", *args], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def prepare(job):
    """Source -> padded PNGs for the upscaler; returns the crop data.

    The colour goes to the upscaler without alpha: sips (ImageIO)
    premultiplies an RGBA image when it crops it, which turned the colour
    under alpha 0 black (light flares, a skin whose alpha only masks the
    glasses). A varying alpha is a grey image of its own (`<key>@a`),
    enlarged by sips' smooth resampling, not the network: the network
    thinned the bars of alpha-tested grates (a third fewer texels passed
    GE128), the smooth one keeps the 128 contour and rounds its steps. A
    constant alpha is just kept."""
    key, src, work, model, wrap = job
    if src.endswith(".tga"):
        w, h, ch, rows = tga_read(src)
    else:
        png = os.path.join(work, "png", key + ".png")
        sips("-s", "format", "png", src, "--out", png)
        w, h, ch, rows = png_read(png)
        if ch == 2:
            rows = [bytearray(v for i in range(0, len(r), 2) for v in (r[i], r[i], r[i], r[i + 1])) for r in rows]
            ch = 4
        elif ch == 1:
            rows = grey_rgb(rows)
            ch = 3
    alpha = None
    if ch == 4:
        rows, a = split_alpha(rows)
        first = a[0][0]
        if all(r.count(first) == len(r) for r in a):
            alpha = ("const", first)
        else:
            alpha = ("map",)
            pw, ph, prow, p = pad(w, h, 3, grey_rgb(a), wrap)
            png_write(os.path.join(work, "alpha", key + "@a.png"), pw, ph, 3, prow)
    pw, ph, prow, p = pad(w, h, 3, rows, wrap)
    png_write(os.path.join(work, "pad", model, key + ".png"), pw, ph, 3, prow)
    return key, w, h, p, alpha


def crop_tga(work, key, w, h, p, scale):
    """The upscaled PNG `key` cropped to the image and resized to `scale`
    times (w, h), as RGB rows top down."""
    crop = os.path.join(work, "crop", key + ".png")
    shutil.copyfile(os.path.join(work, "up", key + ".png"), crop)
    sips("-c", str(4 * h), str(4 * w), "--cropOffset", str(4 * p), str(4 * p), crop)
    if scale != 4:
        sips("-z", str(scale * h), str(scale * w), crop)
    tga = os.path.join(work, "crop", key + ".tga")
    sips("-s", "format", "tga", crop, "--out", tga)
    cw, chh, ch, rows = tga_read(tga)
    if ch == 4:
        rows = split_alpha(rows)[0]
    return cw, chh, rows


def finish(job):
    """Upscaled PNGs -> cropped, resized, in the source's format."""
    key, w, h, p, alpha, scale, ext, out, work = job
    os.makedirs(os.path.dirname(out), exist_ok=True)
    if ext == ".jpg":
        crop = os.path.join(work, "crop", key + ".png")
        shutil.copyfile(os.path.join(work, "up", key + ".png"), crop)
        sips("-c", str(4 * h), str(4 * w), "--cropOffset", str(4 * p), str(4 * p), crop)
        if scale != 4:
            sips("-z", str(scale * h), str(scale * w), crop)
        sips("-s", "format", "jpeg", "-s", "formatOptions", "95", crop, "--out", out)
        return out
    cw, chh, rgb = crop_tga(work, key, w, h, p, scale)
    a = None
    if alpha and alpha[0] == "const":
        a = [bytes([alpha[1]]) * cw] * chh
    elif alpha:
        up = os.path.join(work, "up", key + "@a.png")
        sips("-z", str(4 * (h + 2 * p)), str(4 * (w + 2 * p)), os.path.join(work, "alpha", key + "@a.png"), "--out", up)
        _, _, grey = crop_tga(work, key + "@a", w, h, p, scale)
        a = [r[0::3] for r in grey]
    tga_write(out, cw, chh, rgb, a)
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--base", help="directory with the retail pak*.pk3")
    ap.add_argument("--pak", action="append", default=[],
                    help="a pk3 to take the images from instead of the retail paks (repeatable)")
    ap.add_argument("--bin", required=True, help="realesrgan-ncnn-vulkan (its models/ next to it)")
    ap.add_argument("--out", required=True, help="the pk3 to write, e.g. .../baseq3/zz_hires.pk3")
    ap.add_argument("--scale", type=int, default=4, choices=(2, 3, 4))
    ap.add_argument("--only", default="", help="only names containing this")
    ap.add_argument("--jobs", type=int, default=os.cpu_count() or 4)
    ap.add_argument("--keep", help="keep the work directory here")
    ap.add_argument("--ui", action="store_true", help="the 2D art (menus, HUD, icons, sprites, level shots) instead")
    ap.add_argument("--net", help="the upscaler's model for every image, e.g. realesrgan-x4plus-anime or realesr-animevideov3-x4")
    a = ap.parse_args()

    if a.pak:
        paks = a.pak
    elif a.base:
        paks = sorted(os.path.join(a.base, f) for f in os.listdir(a.base) if f.lower().startswith("pak") and f.lower().endswith(".pk3"))
    else:
        ap.error("give --base or --pak")
    files = collect(paks, a.only.lower(), UI_DIRS if a.ui else DIRS)
    print(f"{len(files)} images")
    if not files:
        return
    work = a.keep or tempfile.mkdtemp(prefix="q3upscale-")
    nets = (a.net,) if a.net else (MODEL, UI_MODEL)
    for d in ("src", "png", "pad", "alpha", "up", "crop", "pk3") + tuple(os.path.join("pad", n) for n in nets):
        os.makedirs(os.path.join(work, d), exist_ok=True)

    names, jobs = {}, []
    for low, (pak, member) in sorted(files.items()):
        key = low[:-4].replace("/", "__")
        src = os.path.join(work, "src", key + low[-4:])
        with zipfile.ZipFile(pak) as z:
            open(src, "wb").write(z.read(member))
        names[key] = member
        # world textures and skies tile; model skins and 2D art don't
        wrap = not a.ui and not low.startswith("models/")
        jobs.append((key, src, work, model_for(low, a.ui, a.net), wrap))

    crops = {}
    with concurrent.futures.ProcessPoolExecutor(a.jobs) as ex:
        for i, r in enumerate(ex.map(prepare, jobs, chunksize=4)):
            crops[r[0]] = r[1:]
            if i % 200 == 0:
                print(f"prepare {i}/{len(jobs)}", flush=True)

    print("upscaling", flush=True)
    models = os.path.join(os.path.dirname(os.path.abspath(a.bin)), "models")
    for model in nets:
        src = os.path.join(work, "pad", model)
        if os.listdir(src):
            subprocess.run([a.bin, "-i", src, "-o", os.path.join(work, "up"), "-n", model, "-s", "4",
                            "-m", models, "-f", "png"], check=True, stdout=subprocess.DEVNULL)

    fjobs = []
    for key, (w, h, p, alpha) in crops.items():
        member = names[key]
        fjobs.append((key, w, h, p, alpha, a.scale, member[-4:].lower(), os.path.join(work, "pk3", member), work))
    with concurrent.futures.ProcessPoolExecutor(a.jobs) as ex:
        for i, _ in enumerate(ex.map(finish, fjobs, chunksize=4)):
            if i % 200 == 0:
                print(f"finish {i}/{len(fjobs)}", flush=True)

    tmp = a.out + ".tmp"
    with zipfile.ZipFile(tmp, "w") as z:
        for key, member in sorted(names.items(), key=lambda kv: kv[1]):
            path = os.path.join(work, "pk3", member)
            # stored, TGAs too: inflating a 4 MB TGA took the game ~10 ms,
            # most of a model's load time (the pack is ~600 MB bigger)
            z.write(path, member, zipfile.ZIP_STORED)
    os.replace(tmp, a.out)
    print(f"wrote {a.out} ({os.path.getsize(a.out) >> 20} MiB)")
    if not a.keep:
        shutil.rmtree(work)


if __name__ == "__main__":
    sys.exit(main())
