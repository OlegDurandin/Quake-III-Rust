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
`+set vm_game 1 +set vm_cgame 1 +set vm_ui 1`. The engine loads their
ioq3 format (`VM_MAGIC_VER2`, unaligned block copies), but OpenArena's game
module still refuses the player ("Invalid GUID"): it wants ioq3's `cl_guid`,
which this engine doesn't send yet.

Give OpenArena its own home directory, for example
`+set fs_homepath "$HOME/Library/Application Support/Quake3-OpenArena"`.
The default home (`~/Library/Application Support/Quake3`) may hold retail
paks and a `q3config.cfg` with `vm_ui "2"` and the like, written by another
Quake III engine: those would mix retail data in and select the QVMs.

## What the engine does for other game data

These apply only when `fs_basegame` is set; retail baseq3 behaves as 1.32.

- The main menu and credits name the engine and the data ("Quake III
  engine (c) id Software, GPL — Game data: OpenArena") instead of the
  retail copyright line, and drop the retail order line.
- Many OpenArena maps name music that 0.8.8 doesn't ship (the retail
  track names). When neither the intro nor the loop exists, a track from
  `music/` is played instead, picked by a hash of the name, so a map always
  gets the same one.

These follow ioquake3 and apply to all data:

- Images named without an extension, or missing in the named format, are
  looked for as tga, jpg, jpeg, png, pcx, bmp; PNG is decoded.
- Music is looked for as `.wav` and `.ogg`; Ogg Vorbis is decoded.
- `give gauntlet` leaves the gauntlet unable to fire: the pickup adds one
  "shot" to its -1 (unlimited) ammo. Retail 1.32 and ioquake3 do the same.

The console still warns about 44 kHz sounds and a few textures missing
from OpenArena's own models; these are in the data.

## Changing the assets

The assets are GPLv2 (see `CREDITS` for the exceptions), so they can be
modified and shared under the same terms, with sources and credits. Leave
the original paks untouched and put replacements in a pk3 sorted after
them (for example `zz-mine.pk3` in `baseoa/`): later paks override
earlier ones.
