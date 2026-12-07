"""Compare retail-QVM playback of protocol 68 recordings in the two macOS engines."""
import argparse
import csv
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

import numpy as np
from PIL import Image, ImageChops


def capture(binary, base, demo, frames, dest, waits_per_frame, settings):
    dest.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as home:
        game = Path(home) / "baseq3"
        (game / "demos").mkdir(parents=True)
        if demo.is_file():
            shutil.copyfile(demo, game / "demos/probe.dm_68")
            name = "probe.dm_68"
        else:
            if demo.name != "four.dm_68":
                raise FileNotFoundError(demo)
            name = "four.dm_68"
        script = []
        last = 0
        for n in frames:
            script += [f"wait {(n-last)*waits_per_frame}", f"echo ENGINE_FRAME_{n}", f"screenshot shot{n}"]
            last = n
        (game / "shots.cfg").write_text("\n".join(script + ["wait 2", "quit", ""]))
        cfg = {"fs_basepath": base, "fs_homepath": home, "dedicated": 0, "vm_cgame": 2,
               "vm_ui": 2, "sv_pure": 0, "r_mode": 3, "r_fullscreen": 0, "r_swapInterval": 0,
               "s_volume": 0, "r_gamma": 1, "r_picmip": 1, "r_overBrightBits": 1,
               "fixedtime": 50, "timedemo": 1, "com_introplayed": 1, "con_notifytime": -1,
               "cg_drawFPS": 0, "cl_shownet": 3}
        cfg.update(settings)
        args = [str(binary)]
        for k, v in cfg.items():
            args.extend(["+set", k, str(v)])
        (game / "begin.cfg").write_text(f'set activeAction "exec shots.cfg"\ndemo {name}\n')
        log = dest / "engine.log"
        with log.open("wb") as stream:
            subprocess.run(args + ["+exec", "begin.cfg"], cwd=base, stdout=stream, stderr=subprocess.STDOUT,
                           check=True, timeout=160)
        snaps = {}
        snapshot = None
        for line in log.read_text(errors="replace").splitlines():
            m = re.search(r"snapshot:(-?\d+)\s+delta:", line)
            if m:
                snapshot = int(m[1])
            m = re.fullmatch(r"\s*ENGINE_FRAME_(\d+)\s*", line)
            if m:
                snaps[int(m[1])] = snapshot
        for n in frames:
            shutil.copyfile(game / f"screenshots/shot{n}.tga", dest / f"{n}.tga")
            if snaps.get(n) is None:
                raise RuntimeError(f"missing snapshot marker for frame {n} in {log}")
        return snaps


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("base", "c", "rust", "out"):
        parser.add_argument("--"+name, type=Path, required=True)
    parser.add_argument("demos", nargs="+", type=Path)
    parser.add_argument("--set", nargs=2, action="append", default=[], metavar=("CVAR","VALUE"))
    p = parser.parse_args()
    for demo in p.demos:
        frames = [40,160,320] + ([640,960,1200] if demo.name == "four.dm_68" else [])
        root = p.out.resolve() / demo.stem
        streams = [capture(binary.resolve(), p.base.resolve(), demo, frames, root / name, 2 if name == "C" else 1, p.set)
                   for name, binary in (("C", p.c), ("Rust", p.rust))]
        with (root / "metrics.tsv").open("w") as out:
            writer = csv.writer(out, delimiter="\t")
            writer.writerow(["frame","snapshot","SSIM","changed_pixels"])
            for n in frames:
                if streams[0][n] != streams[1][n]:
                    raise RuntimeError(f"{demo} frame {n}: snapshot mismatch {streams}")
                paths = [root / name / f"{n}.tga" for name in ("C","Rust")]
                a,b = [Image.open(path).convert("RGB") for path in paths]
                if a.size != b.size:
                    raise RuntimeError(f"drawable size mismatch: {a.size} vs {b.size}")
                delta = np.asarray(ImageChops.difference(a,b)).max(axis=2)
                heat = Image.fromarray(np.minimum(delta.astype(np.uint16)*4,255).astype(np.uint8))
                sheet = Image.new("RGB",(a.width*3,a.height))
                for i,img in enumerate((a,b,heat)):
                    sheet.paste(img,(i*a.width,0))
                sheet.save(root / f"{n}-comparison.png")
                run = subprocess.run(["ffmpeg","-hide_banner","-i",paths[0],"-i",paths[1],
                                      "-lavfi","ssim","-f","null","-"], capture_output=True,text=True,check=True)
                score = re.search(r"All:([0-9.]+)",run.stderr)[1]
                writer.writerow([n,streams[0][n],score,np.count_nonzero(delta)])
                print(demo,n,streams[0][n],score,flush=True)


if __name__ == "__main__":
    main()
