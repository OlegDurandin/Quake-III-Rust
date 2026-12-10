**English** · [Русский](README.ru.md)

# Running on OpenArena data

[OpenArena](http://openarena.ws) 0.8.8 is a free (GPLv2) replacement for the
Quake III Arena game data. The engine runs on it with its built-in Rust
game, cgame and ui modules, so no retail paks are needed.

The data is not stored in this repository (about 430 MB, with its own
licence and credits). Fetch it with

```sh
tools/openarena/fetch.sh            # into ../OpenArena
tools/openarena/fetch.sh /some/dir  # or elsewhere
```

The script downloads `openarena-0.8.8.zip` in parallel byte ranges from
several mirrors (each mirror is slow per connection), checks its SHA-256 and
unpacks `baseoa/` with `COPYING` and `CREDITS`. It resumes: finished parts
are kept if it is interrupted.

Run:

```sh
cargo run --release -p quake3 --bin quake3 -- \
  +set fs_basepath ../OpenArena +set fs_basegame baseoa \
  +map oa_dm1 +addbot sarge +addbot grism
```

`fs_basegame baseoa` adds `baseoa` on top of `baseq3` (which may be
absent). The built-in modules stay in use because `fs_basegame` counts as a
base game, not a mod. To run OpenArena's own QVMs instead, add
`+set vm_game 1 +set vm_cgame 1 +set vm_ui 1`.

## Known differences

- Our ui is the Quake III one, so menu texts (for example the copyright
  line) are the retail ones; the art comes from OpenArena.
- The console warns about 44 kHz sounds and a few textures missing from
  OpenArena's own models; the original OpenArena engine prints the same.

## Changing the assets

The assets are GPLv2 (see `CREDITS` for the exceptions), so they can be
modified and shared under the same terms, with sources and credits. Leave
the original paks untouched and put replacements in a pk3 sorted after
them (for example `zz-mine.pk3` in `baseoa/`): later paks override
earlier ones.
