# Quake-III-Rust

100% Rust rewrite of Quake III Arena (C source in `../Quake-III-Arena`).
See PLAN.md for architecture, conventions, phase status. Keep PLAN.md's
status table current when a module lands.

- Port from the C source: read the original function before writing its
  Rust version; keep doc comments naming the C function (`FS_ReadFile`).
- Also check ioquake3 (`../ioq3`, https://github.com/ioquake/ioq3, GPL-2.0)
  for bug and security fixes to the same function; adopt them and say so in
  the doc comment. Keep protocol/behaviour compatible with retail 1.32.
- Test data: `../Quake-III-Arena/build/baseq3` (retail paks + built QVMs).
  Tests that need it must skip silently when it is absent.
- `cargo test --workspace` must pass before committing.
- Documents are bilingual: English `X.md` (main) and Russian `X.ru.md`
  next to it, each starting with a language switch line. Change both in
  the same commit; new documents get both versions. CLAUDE.md itself is
  English only.
