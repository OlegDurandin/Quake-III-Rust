"""Summarize main-thread self samples from exported xctrace Time Profiler XML."""
import argparse
from collections import Counter
import subprocess
import xml.etree.ElementTree as ET


def samples(path, scopes):
    root = ET.parse(path)
    by_id = {node.get("id"): node for node in root.iter() if node.get("id")}

    def resolve(node):
        return by_id[node.get("ref")] if node.get("ref") else node

    counts = Counter()
    for row in root.iter("row"):
        if not resolve(row.find("thread")).get("fmt", "").startswith("Main Thread"):
            continue
        backtrace = row.find("tagged-backtrace")
        if backtrace is None:
            continue
        stack = [resolve(node).get("name", "?") for node in resolve(backtrace).findall("frame")]
        if stack and (not scopes or any(scope in name for scope in scopes for name in stack)):
            counts[stack[0]] += 1
    return counts


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("xml")
    parser.add_argument("--scope", action="append", default=[], help="match any given substring in the stack")
    args = parser.parse_args()
    counts = samples(args.xml, args.scope)
    for symbol, count in counts.most_common(10):
        name = subprocess.check_output(["xcrun", "llvm-cxxfilt", symbol], text=True).strip()
        print(f"{count:5} {100 * count / sum(counts.values()):5.1f}%  {name}")
