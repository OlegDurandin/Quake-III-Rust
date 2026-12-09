"""Smoke-test a freshly compiled rq3dm1.aas on the native dedicated server."""
import re
import subprocess
import zipfile
from collections import Counter
from pathlib import Path
from tempfile import TemporaryDirectory


def main():
    root = Path(__file__).resolve().parents[4]
    compiler = root / "target/release/bspc"
    server = root / "target/release/quake3"
    bsp = root / "target/maps/quake3/baseq3/maps/rq3dm1.bsp"
    retail = root.parent / "Quake-III-Arena/build/baseq3"
    if not all(p.is_file() for p in (compiler, server, bsp, retail / "pak0.pk3")):
        return

    with TemporaryDirectory(prefix="bspc-bots-") as work:
        work = Path(work)
        game = work / "baseq3"
        game.mkdir()
        for pak in retail.glob("pak*.pk3"):
            (game / pak.name).symlink_to(pak)
        subprocess.run([compiler, "-output", work, "-bsp2aas", bsp],
                       cwd=work, stdout=subprocess.DEVNULL, check=True)
        with zipfile.ZipFile(game / "z-bot-match.pk3", "w") as archive:
            archive.write(bsp, "maps/rq3dm1.bsp")
            archive.write(work / "rq3dm1.aas", "maps/rq3dm1.aas")

        command = [server, "+set", "dedicated", "1", "+set", "net_ip", "127.0.0.1",
                   "+set", "net_port", "0", "+set", "fs_basepath", work,
                   "+set", "fs_homepath", work / "home", "+set", "sv_pure", "1",
                   "+set", "timescale", "6", "+set", "fraglimit", "0", "+map", "rq3dm1"]
        log = work / "server.log"
        with log.open("wb") as stream:
            process = subprocess.Popen(command + ["+addbot", "sarge", "3"] * 4,
                                       cwd=work, stdin=subprocess.PIPE, stdout=stream,
                                       stderr=subprocess.STDOUT)
            try:
                try:
                    process.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    process.communicate(b"status\nquit\n", timeout=10)
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait()
        output = log.read_text(errors="replace")
        kills = re.findall(r"^Kill: (\d+) (\d+)", output, re.M)
        pickups = Counter(re.findall(r"^Item: (\d+) ", output, re.M))
        scores = re.findall(r"^\s*\d+\s+(-?\d+)\s+0\s+Sarge.*?\bbot\b", output, re.M)
        if (process.returncode or len(scores) != 4 or len(pickups) != 4 or
                not any(a != b and a in pickups and b in pickups for a, b in kills)):
            raise RuntimeError(output[-8000:])
        print(f"rq3dm1: {len(kills)} kills, {sum(pickups.values())} pickups, scores {scores}")


if __name__ == "__main__":
    main()
