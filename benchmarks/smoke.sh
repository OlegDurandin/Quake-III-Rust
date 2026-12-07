#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
export Q3_C_BUILD="${Q3_C_BUILD:-$PWD/../Quake-III-Arena/build}"
/usr/bin/python3 - <<'PY'
import os
import subprocess
import tempfile

with tempfile.TemporaryDirectory() as home:
    subprocess.run(
        ["cargo", "bench", "--offline", "--manifest-path", "target/bench/micro/Cargo.toml", "--", "--test"],
        env={**os.environ, "Q3_BENCH_HOME": home},
        check=True,
    )
PY
