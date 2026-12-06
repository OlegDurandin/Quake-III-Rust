# Quake-III-Rust

100% Rust rewrite of Quake III Arena (C source in `../Quake-III-Arena`).
See PLAN.md for architecture, conventions, phase status. Keep PLAN.md's
status table current when a module lands.

- Port from the C source: read the original function before writing its
  Rust version; keep doc comments naming the C function (`FS_ReadFile`).
- Test data: `../Quake-III-Arena/build/baseq3` (retail paks + built QVMs).
  Tests that need it must skip silently when it is absent.
- `cargo test --workspace` must pass before committing.
