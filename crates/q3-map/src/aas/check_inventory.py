"""Check GPL bspc C definitions against local Rust doc comments and PARITY.md."""
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parents[4] / "Quake-III-Arena/code/bspc"
# Mask literals/comments while preserving lines. This also indexes functions
# behind preprocessor switches, including the other game loaders and platforms.
MASK = re.compile(r'''/\*.*?\*/|//[^\n]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*' ''', re.S | re.X)
FUNCTION = re.compile(r"(?m)^[ \t]*(?:[\w*]+[ \t\n]+|\*+)*?\**([A-Za-z_]\w*)\s*\((?:[^(){};]|\([^(){};]*\))*\)\s*\{")
CONTROL = {"if", "while", "for", "switch", "else", "return", "sizeof", "do"}


def definitions(path):
    masked = MASK.sub(lambda m: re.sub(r"[^\n]", " ", m.group()), path.read_text(encoding="latin1"))
    masked = re.sub(r"(?m)^\s*#(?:[^\n\\]|\\.)*(?:\\\n[^\n]*)*", "", masked)
    return {m[1] for m in FUNCTION.finditer(masked) if m[1] not in CONTROL}


def documented():
    docs = "\n".join(line for path in HERE.glob("*.rs") for line in path.read_text().splitlines()
                     if line.lstrip().startswith("///"))
    return set(re.findall(r"`(\w+)`", docs))


if __name__ == "__main__":
    if not SOURCE.is_dir():
        sys.exit(0)
    doc = documented()
    # Match the inventory row of the same translation unit, so a similarly
    # named routine in an unrelated loader cannot hide a missing exception.
    notes = {}
    report = (HERE / "PARITY.md").read_text().partition("## C function inventory")[2]
    for line in report.splitlines():
        columns = [cell.strip() for cell in line.strip("|").split("|")]
        if len(columns) == 3 and columns[0].endswith(".c"):
            notes[columns[0]] = set(re.findall(r"`(\w+)`", columns[2]))
    sources = {p.name: definitions(p) for p in SOURCE.glob("*.c")}
    missing = [(filename, name) for filename, names in sorted(sources.items())
               for name in sorted(names - doc - notes.get(filename, set()))]
    for filename, name in missing:
        print(filename, name)
    if not missing:
        names = set().union(*sources.values())
        print(f"{len(sources)} C files, {len(names)} distinct function names, "
              f"{len(names & doc)} in Rust docs, {len(names - doc)} in the inventory")
    sys.exit(bool(missing))
