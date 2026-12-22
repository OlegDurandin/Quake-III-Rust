**English** · [Русский](GAME.ru.md)

# Ferrovane

Stage 5 of the renderer replacement ([AUDIT.md](AUDIT.md)): an original
game on the engine of this repository. It has its own name, setting,
characters, weapons, level, sound, music and menus. It ships none of the
Quake III data and none of its names. The engine (GPL code) is the only
part it shares with the port.

*Ferrovane* is a working title (a made-up word: *ferro* + *vane*; no game
of that name was found in a web search on 2026-12-19). It lives in one
place in the code (`ferrovane::GAME_NAME`), so it is cheap to change.

## Concept

A decommissioned automatic foundry at the top of a wind tower: the Vane.
Its maintenance drones still run the old combat trials in the casting
halls. The player is a drone pilot who joins the trials. It is an arena
match: one player against drone opponents (bots), first to the frag limit.

The look is industrial: concrete, scorched steel, warm molten light
against cold daylight from the vents. The materials, lights, particles
and decals are the ones from stage 4.

## What is new and what is kept

| Part | Ferrovane | Kept from the engine |
|---|---|---|
| Name, window, version, icon | own | — |
| Data directory | `ferrovane/` instead of `baseq3/` (`com_basegame`, ioq3) | the pk3 filesystem |
| Movement physics | unchanged | `q3-bg` pmove, locked by the stage 1 tests |
| Weapons | own roster of six (below): names, models, sounds, effects, tuning; a few own behaviours | the weapon code paths (hitscan, projectile, beam, melee) |
| Items | own health, armour, ammo and one power-up | item pickup code |
| Opponents | four drone characters: own models, names, bot personalities and bot data files | the bot AI (`q3-botlib`, `ai_*`) |
| Level | one original arena made in code, compiled by our q3map and bspc | q3map, bspc |
| Sound and music | synthesized in code | the mixer |
| Menus | a new, small native ui module | the ui module interface |
| HUD | own art and fonts at the paths the cgame loads | the cgame HUD code |

The rules of Ferrovane are a **profile** (`q3_bg::profile`). The
`quake3` binary keeps the baseq3 profile, so every stage 1 golden test
still checks the original behaviour unchanged. The `ferrovane` binary
selects the Ferrovane profile at start-up, and the game and cgame read
weapon and item data through it. This departs from AUDIT.md, which
planned new models and sounds on the existing nine weapons. A reskin of
the original roster would not be an original game, so the roster is our
own.

## Weapons

| Slot | Name | Kind | Idea |
|---|---|---|---|
| 1 | Rivet Punch | melee | a pneumatic fist; short reach, strong knock-back |
| 2 | Pulse Carbine | hitscan | the start weapon; steady, accurate, light damage |
| 3 | Scatter Coil | pellets | a flat horizontal fan of pellets, wide at range |
| 4 | Slag Lobber | projectile | a slow glob of molten metal under gravity; it bursts on a drone or after a short fuse |
| 5 | Arc Welder | beam | a short, hot beam; damage every frame it touches |
| 6 | Coil Lance | hitscan | a slow, heavy piercing shot that passes through drones |

Weapons use engine slots internally; the player sees only these six.

## Opponents

Four maintenance drones with their own models and personalities (bot
characteristics written for this game). Each has its own preferred weapon,
aim and aggression:

- **Tallow**: cautious, keeps distance, likes the Coil Lance.
- **Gauge**: steady all-rounder.
- **Rook**: aggressive, rushes in with the Scatter Coil.
- **Cinder**: erratic and fast, loves the Slag Lobber.

## Content and licences

Everything is made in code in `crates/fv-content` (procedural textures,
models, sounds, music, fonts, level) and listed in [ASSETS.md](ASSETS.md).
The built game is `ferrovane` plus the `ferrovane/` data directory; it
reads no file from the retail paks. `tools/ferrovane/check.sh` checks it
before a release: the game runs with an empty retail directory, and the
binary and data hold no Quake names.

## The arena: the Pour Hall

`fv_pour_hall` (`crates/fv-content/src/arena.rs`), 2304×1536 units,
448 high. A casting floor in the middle with a channel of molten slag
across it (it burns; one bridge over it), a raised wing at each end lit
cold through a skylight, gantries along both long walls (stairs up from
the wings' corners, two jump pads from the floor), four steel pillars
holding the roof beams, and work lamps hung under the beams. All six
weapons but the Rivet Punch lie in the hall (the Coil Lance and the Arc
Welder on the gantries, the Slag Lobber on a wing); the heavy plating is
on the bridge. Eight starts. `fvdata` compiles it with our q3map (BSP,
vis, light with `-extra -dirty`). On the `next` renderer at 2560×1440 on
the M5 Pro a walk over its six views runs at about 246 fps (frames
2–12 ms).

## Steps

Each step is a small commit; `cargo test` and clippy after each.

1. Profile switch, `com_basegame`, the `ferrovane` binary: own name,
   window title, version, no master servers.
2. Own data directory: `default.cfg`, a dot-matrix font for the console
   and HUD, and HUD art. The game starts with no retail data.
3. Menus: the `fv-ui` module (main menu, match set-up, settings, in-game
   menu, connect screen).
4. Weapons and items: the Ferrovane profile in bg, game and cgame;
   weapon models and effects (done: `fv-content::guns` models the six
   weapons as foundry tools, sculpted from signed distance fields
   (`fv-content::sdf`: shapes blended with fillets, cut, painted by
   region, meshed by surface nets with smooth normals), so their forms
   are cast and forged, not faceted: heavy rounded receivers, fluted and
   ribbed barrels, glows deep in the bores, dark gunmetal and phosphated
   steel with muted painted panels, in PBR materials; the Pulse
   Carbine's coil spins while firing; each weapon has its own
   first-person mount, drawn 2.5 times life size and as many times
   farther off (a narrower view model field of view, which keeps the
   receiver clear of the near plane), animated by the engine's hand
   frames: its own kick when it fires, the drop and raise of a weapon
   change; the Coil Lance's core goes dark on a shot and charges back
   over the reload).
5. Opponents: drone models with animation, bot data files, AAS (done:
   `fv-content::bots` writes the weapon and item configs, the four
   drones' characters, weights and chat lines, and `scripts/bots.txt`;
   `fvdata` runs our bspc on the arena; a test loads every file through
   the botlib).
6. Sound and music, synthesized (done: `fv-content::sound` makes every
   file the engine asks for under `sound/` from oscillators, noise,
   filters and envelopes: the six weapons' shots and loops, the drones'
   servos, pains and deaths, footsteps, pick-ups, the jump pad and
   teleporter; the announcer speaks in a foundry's signals, horns,
   bells and pips, not words. Two tracks of our own: the menu theme
   (80 bpm, bells over pads) and the Pour Hall's (126 bpm, industrial,
   D minor), both looping without a seam).
7. The arena level (done: the Pour Hall, above).
8. Packaging (`.app`, icon), the trademark check, screenshots and FPS.
