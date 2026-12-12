"""tgadiff.py <dirA> <dirB> [heatmap dir]: per-shot pixel differences of
same-named uncompressed 24-bit TGA screenshots (as the game writes them).
Prints the mean and max channel difference and the share of pixels off by
more than 8; optionally writes a heatmap TGA per shot (difference x4)."""
import os, sys

def load(path):
    b = open(path, 'rb').read()
    w, h = b[12] | b[13] << 8, b[14] | b[15] << 8
    assert b[2] == 2 and b[16] == 24, f'{path}: not an uncompressed 24-bit TGA'
    return w, h, b[18 + b[0]:18 + b[0] + w * h * 3]

def main():
    a, c = sys.argv[1], sys.argv[2]
    heat = sys.argv[3] if len(sys.argv) > 3 else None
    if heat:
        os.makedirs(heat, exist_ok=True)
    worst = 0.0
    for name in sorted(n for n in os.listdir(a) if n.endswith('.tga')):
        if not os.path.exists(os.path.join(c, name)):
            print(f'{name}: missing in {c}'); continue
        w, h, x = load(os.path.join(a, name))
        w2, h2, y = load(os.path.join(c, name))
        if (w, h) != (w2, h2):
            print(f'{name}: size {w}x{h} vs {w2}x{h2}'); continue
        d = bytes(abs(p - q) for p, q in zip(x, y))
        px = [max(d[i:i + 3]) for i in range(0, len(d), 3)]
        bad = sum(1 for v in px if v > 8) / len(px)
        mean = sum(d) / len(d)
        worst = max(worst, mean)
        print(f'{name}: mean {mean:.2f} max {max(d)} over8 {100 * bad:.2f}%')
        if heat:
            hdr = bytes([0, 0, 2] + [0] * 9 + [w & 255, w >> 8, h & 255, h >> 8, 24, 0])
            body = bytes(min(255, v * 4) for v in px for _ in range(3))
            open(os.path.join(heat, name), 'wb').write(hdr + body)
    print(f'worst mean {worst:.2f}')

main()
