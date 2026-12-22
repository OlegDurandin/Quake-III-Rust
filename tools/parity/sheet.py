"""sheet.py <out.png> <scale> <dir>...: a contact sheet of same-named
screenshots, one row per shot and one column per directory (in the order
given), each shot shrunk by <scale> (an integer, box filter). Reads the
uncompressed 24-bit TGAs the game writes; writes a PNG with the standard
library only (zlib)."""
import os, struct, sys, zlib

def load(path):
    b = open(path, 'rb').read()
    w, h = b[12] | b[13] << 8, b[14] | b[15] << 8
    assert b[2] == 2 and b[16] == 24, f'{path}: not an uncompressed 24-bit TGA'
    px = b[18 + b[0]:18 + b[0] + w * h * 3]
    top_down = bool(b[17] & 0x20)
    rows = [px[y * w * 3:(y + 1) * w * 3] for y in range(h)]
    if not top_down:
        rows.reverse()
    # BGR -> RGB
    return w, h, [bgr_to_rgb(r) for r in rows]

def bgr_to_rgb(row):
    out = bytearray(row)
    out[0::3], out[2::3] = row[2::3], row[0::3]
    return bytes(out)

def shrink(w, h, rows, s):
    nw, nh = w // s, h // s
    out = []
    for y in range(nh):
        acc = [0] * (nw * 3)
        for dy in range(s):
            r = rows[y * s + dy]
            for x in range(nw):
                for dx in range(s):
                    o = (x * s + dx) * 3
                    acc[x * 3] += r[o]; acc[x * 3 + 1] += r[o + 1]; acc[x * 3 + 2] += r[o + 2]
        n = s * s
        out.append(bytes(v // n for v in acc))
    return nw, nh, out

def png(path, w, h, rows):
    raw = b''.join(b'\0' + r for r in rows)
    chunk = lambda t, d: struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d) & 0xffffffff)
    data = b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0))
    data += chunk(b'IDAT', zlib.compress(raw, 6)) + chunk(b'IEND', b'')
    open(path, 'wb').write(data)

def main():
    out, scale, dirs = sys.argv[1], int(sys.argv[2]), sys.argv[3:]
    names = sorted(n for n in os.listdir(dirs[0]) if n.endswith('.tga'))
    gap = 8
    sheet = []
    width = None
    for name in names:
        tiles = [shrink(*load(os.path.join(d, name)), scale) for d in dirs]
        tw, th = tiles[0][0], tiles[0][1]
        sep = bytes([40, 40, 40]) * gap
        for y in range(th):
            sheet.append(sep.join(t[2][y] for t in tiles))
        width = len(sheet[-1]) // 3
        sheet.extend([bytes([40, 40, 40]) * width] * gap)
    png(out, width, len(sheet), sheet)
    print(f'{out}: {len(names)} rows x {len(dirs)} columns ({", ".join(os.path.basename(d.rstrip("/")) for d in dirs)})')

main()
