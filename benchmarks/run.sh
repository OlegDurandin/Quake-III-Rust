#!/bin/bash
set -eu

main() {
    cd "$(dirname "$0")/.."
    export PYTHONDONTWRITEBYTECODE=1
    export Q3_C_BUILD="${Q3_C_BUILD:-$PWD/../Quake-III-Arena/build}"
    export Q3_BENCH_RUN="${Q3_BENCH_RUN:-$PWD/target/bench/runs/$(date +%Y%m%d-%H%M%S)}"
    mkdir -p "$Q3_BENCH_RUN"
    echo "$Q3_BENCH_RUN"
    pmset -g batt | grep -q 'AC Power' || { echo 'Connect AC power' >&2; return 1; }
    /usr/bin/python3 benchmarks/provenance.py
    /usr/bin/python3 benchmarks/build.py >"$Q3_BENCH_RUN/build.log" 2>&1
    if [ "$#" -ne 1 ] || [ "$1" != shipped ]; then
        /usr/bin/python3 benchmarks/native.py >"$Q3_BENCH_RUN/native.log" 2>&1
    fi
    if [ ! -e "$Q3_BENCH_RUN/processes-at-start.txt" ]; then
        ps -axo pid,pcpu,comm >"$Q3_BENCH_RUN/processes-at-start.txt"
    fi

    # Run one foreground workload at a time. An explicit run directory
    # resumes on the same sources, toolchain, display and power supply.
    /usr/bin/python3 benchmarks/measure.py "$@"
    if [ "$#" -eq 1 ] && [ "$1" = shipped ]; then
        /usr/bin/python3 benchmarks/shipped_report.py
    elif [ "$#" -eq 0 ]; then
        /usr/bin/python3 benchmarks/run_micro.py
        /usr/bin/python3 benchmarks/report.py
    fi
}

main "$@"
