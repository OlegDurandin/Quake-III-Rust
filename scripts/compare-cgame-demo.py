"""Capture a baseq3 demo at fixed timedemo frames with each client and a repeat QVM run."""

import argparse
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import time


FRAMES = (40, 160, 320, 640, 960, 1200)


def capture(binary, base, out, mode, frames, demo, settings_override):
    with tempfile.TemporaryDirectory() as home:
        game = Path(home) / "baseq3"
        game.mkdir()
        if demo:
            (game / "demos").mkdir()
            (game / "demos" / "capture.dm_68").write_bytes(demo)
        commands = []
        previous = 0
        for frame in frames:
            commands.extend([f"wait {frame - previous}", f"screenshot f{frame}"])
            previous = frame
        (game / "capture.cfg").write_text("\n".join(commands + ["wait 2", "quit", ""]))
        settings = {
            "fs_basepath": base, "fs_homepath": home, "vm_cgame": 0 if mode == "native" else 2,
            "vm_ui": 2, "r_fullscreen": 0, "r_mode": 3, "r_swapInterval": 0, "timedemo": 1,
            "fixedtime": 50, "com_introplayed": 1, "con_notifytime": 0, "s_volume": 0,
        }
        settings.update(settings_override)
        args = [binary]
        for key, value in settings.items():
            args.extend(["+set", key, str(value)])
        log = out / f"{mode}.log"
        with log.open("w") as stream, subprocess.Popen(
            args, stdin=subprocess.PIPE, stdout=stream, stderr=stream, cwd=home, text=True
        ) as process:
            try:
                deadline = time.monotonic() + 30
                while "Common Initialization Complete" not in log.read_text(errors="replace"):
                    if process.poll() is not None or time.monotonic() > deadline:
                        raise RuntimeError(f"Engine initialization failed. See {log}")
                    time.sleep(0.1)
                demo_name = "capture.dm_68" if demo else "four.dm_68"
                process.stdin.write(f'set activeAction "exec capture.cfg"\ndemo {demo_name}\n')
                process.stdin.flush()
                if process.wait(timeout=180):
                    raise RuntimeError(f"Playback failed. See {log}")
            finally:
                if process.poll() is None:
                    process.kill()
        for frame in frames:
            shutil.copyfile(game / "screenshots" / f"f{frame}.tga", out / f"{mode}-{frame}.tga")


def control_pixels(retail, control):
    """Count changed RGB pixels, tracking the live network graph separately."""
    a, b = retail.read_bytes(), control.read_bytes()
    if a[:18] != b[:18] or a[2] != 2 or a[16] != 24 or a[1] != 0:
        raise ValueError("Expected matching, uncompressed 24-bit TGA captures")
    width, height = struct.unpack_from("<HH", a, 12)
    start = 18 + a[0]
    if len(a) != len(b) or len(a) < start + width * height * 3:
        raise ValueError("Truncated capture")
    changed = outside = 0
    for row in range(height):
        offset = start + row * width * 3
        first = a[offset:offset + 3 * width]
        repeat = b[offset:offset + 3 * width]
        if first == repeat:
            continue
        y = row if a[17] & 32 else height - 1 - row
        for x in range(width):
            i = x * 3
            if first[i:i + 3] != repeat[i:i + 3]:
                changed += 1
                outside += (x < 592 * width // 640 or y < 432 * height // 480)
    return changed, outside


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", type=Path, help="directory containing baseq3/pak*.pk3")
    parser.add_argument("--binary", type=Path, default=Path("target/debug/quake3"))
    parser.add_argument("--output", type=Path, default=Path("target/cgame-parity/frames"))
    parser.add_argument("--analyze-only", action="store_true", help="compare captures already in the output directory")
    parser.add_argument("--demo", type=Path, help="external protocol 68 recording")
    parser.add_argument("--frames", type=int, nargs="+", default=FRAMES)
    parser.add_argument("--set", nargs=2, action="append", default=[], metavar=("CVAR", "VALUE"))
    args = parser.parse_args()
    frames = args.frames
    if tuple(sorted(set(frames))) != tuple(frames) or min(frames) <= 0:
        parser.error("frames must be positive and strictly increasing")
    args.output.mkdir(parents=True, exist_ok=True)
    demo = args.demo.read_bytes() if args.demo and not args.analyze_only else None
    for mode in (() if args.analyze_only else ("retail", "native", "control")):
        capture(args.binary.resolve(), args.base.resolve(), args.output.resolve(), mode, frames, demo, dict(args.set))
    rows = ["frame\tqvm_repeat_changed_pixels\tqvm_repeat_changed_outside_lagometer\tnative_full_frame_ssim"]
    for frame in frames:
        retail, control, native = (args.output / f"{m}-{frame}.tga" for m in ("retail", "control", "native"))
        changed, outside = control_pixels(retail, control)
        result = subprocess.run(
            ["ffmpeg", "-hide_banner", "-i", retail, "-i", native, "-lavfi", "ssim", "-f", "null", "-"],
            stderr=subprocess.PIPE, text=True, check=True,
        )
        score = re.search(r"All:([0-9.]+)", result.stderr).group(1)
        rows.append(f"{frame}\t{changed}\t{outside}\t{score}")
    report = "\n".join(rows) + "\n"
    (args.output / "comparison.tsv").write_text(report)
    print(report, end="")
    if any(row.split("\t")[2] != "0" for row in rows[1:]):
        raise SystemExit("QVM control changed outside the live lagometer. Check captures before interpreting SSIM.")


if __name__ == "__main__":
    main()
