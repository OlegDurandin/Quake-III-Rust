"""Record build inputs without copying original assets or changing either checkout."""
import hashlib
import os
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parents[1]
build = Path(os.environ["Q3_C_BUILD"]).resolve()
raw = Path(os.environ["Q3_BENCH_RUN"]).resolve()
lines = []
for title, tree in [("Rust", root), ("C", build.parent)]:
    revision = subprocess.check_output(["git", "-C", tree, "rev-parse", "HEAD"], text=True).strip()
    changes = subprocess.check_output(["git", "-C", tree, "diff", "--name-only", "HEAD"], text=True).strip()
    lines.extend([f"{title} revision {revision}", f"tracked changes: {changes or 'none'}"])
lines += (build / "CMakeFiles/quake3.dir/flags.make").read_text().splitlines()
for demo in sorted((root / "crates/q3-renderer/tests/demo/fixtures").glob("*.dm_68")):
    lines.append(f"{demo.name} SHA256 {hashlib.sha256(demo.read_bytes()).hexdigest()}")
destination = raw / "provenance.txt"
description = "\n".join(lines) + "\n"
if destination.exists() and destination.read_text() != description:
    raise RuntimeError("The sources or build flags changed; choose a fresh Q3_BENCH_RUN")
destination.write_text(description)
