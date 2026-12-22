**English** · [Русский](PARITY.ru.md)

# Retail qagame differential replay

From the repository root on macOS, with the original baseq3 packs in
`../Quake-III-Arena/build/baseq3`, run

```sh
cargo test --release -p q3-server --lib retail_game_parity -- --nocapture
```

The test checks the loaded vm/qagame.qvm (MD4 9feb9560547ca87b6489c04823864430).
Without pak0 the retail test skips. Each scenario boots two QVM servers and two
native servers, each in a fresh home directory. Both repeat runs must reproduce
every sample. Seed 187 enters GAME_INIT through a test-only override of the
server clock. All servers run at 20 Hz with identical cvars and two loopback
players. User commands, console commands and fixture placements are scripted.
The FFA arsenal phase places players at fixed positions, grants equipment and
records an EV_FIRE_WEAPON for each weapon. Powerups use the give command and
the real item touch path. The train uses q3dm2 geometry and a two-stop test
route. Frame 0 is after server spawn, frame 1 after client entry, and each
subsequent sample advances by 50 ms.

The comparison records all registered entityState slots, all playerState
slots, per-client server snapshots including area bits, all configstrings,
reliable server commands, the flushed games log and the bot's last usercmd.
Snapshots are compared before network delta compression. No configstrings,
fields or log text are normalized. The per-scenario digest covers all altered
bytes, frame by frame, including differences after the first. A changed
digest fails the test and requires investigation. It does not establish that
every later difference has the same root cause. Set Q3_GAME_PARITY_FIELDS=1
for the first mismatch of each entity type/field combination.

## Results on macOS arm64

Baseline game from 8ac27e3 and corrected game, using the same final fixture.
A dash means all samples matched in that stream. The bot row includes metadata
in the overall first frame.

| Scenario | Samples | First, before | First, after | First entityState after | First playerState after | First client snapshot after |
|---|---:|---:|---:|---:|---:|---:|
| q3dm17 FFA | 602 | 1 | 417 | 417 | — | 417 |
| q3dm6 FFA | 602 | 1 | 52 | 52 | 142 | 52 |
| q3dm7 door | 242 | 1 | 24 | 24 | — | 24 |
| q3dm2 doors | 242 | 1 | 24 | 24 | 192 | 24 |
| q3dm19 platform | 242 | 1 | 29 | 29 | — | 29 |
| q3dm2 test train | 242 | 1 | 24 | 24 | 192 | 24 |
| q3ctf1 capture | 242 | 32 | 32 | 32 | 32 | 32 |
| q3tourney3 duel | 242 | 1 | 24 | 24 | 181 | 24 |
| q3dm17 Sarge | 242 | 1 | 1 | 8 | 8 | 8 |
| q3dm17 Sarge, retail rules | 242 | — | — | — | — | — |

## Causes

- ClientSpawn used the cleared entity state's clientNum for the early ioquake3 teleport effect. Using the established client index fixes the event for a second player. The ioquake3 placement of the effect before the spawn think is retained. On q3dm17 frame 417, slot 167 has eType 269 in retail (ET_EVENTS + EV_EVENT_BIT1, from SendPendingPredictableEvents during spawn think) and 55 in Rust (ET_EVENTS + EV_PLAYER_TELEPORT_IN). Retail respawn allocates the teleport event after ClientSpawn returns. ioquake3 allocates it inside ClientSpawn before ClientThink, reversing the allocation order.
- vectoangles used single-precision atan2. On macOS arm64 an identical damage vector gave a damageYaw byte of 127 versus retail 128 (q3dm17 frame 142). Calling atan2 at the precision of the QVM syscall before narrowing the result restores the byte.
- SnapVectorTowards in ioquake3 uses floor/ceil. The retail integer cast behaves differently at negative map coordinates. A control build with the retail rule eliminated the playerState differences throughout the q3dm6, q3dm2, train and duel scripts. The first remaining entity differences in that control were frames 522, 162, 162 and 162 respectively. The shipped Rust code retains ioquake3 rounding.
- Team_TouchOurFlag excludes the capturing client from assist awards in ioquake3. An early capture triggers the retail self-assist. At frame 32 the reward flags differ, and at frame 42 the scores command reports six points in retail versus five in Rust.
- G_AddBot emits the skill string with ioquake3 formatting. The retail QVM formatter produces four leading spaces before 3.00. This propagates into the bot configstring, server command and log at frame 1. BotInputToUserCommand scales movement to the largest component in ioquake3. At frame 8 the first different command has identical view angles but forward/right movement of -35/121 in retail and -36/127 in native. Later bot decisions are on different trajectories.

## Bots under the retail rules

The last scenario sets `test_retailRules 1`, which only the native game
reads (`Game::retail_rules`). It keeps the retail behaviour at the four ioq3
fixes above that change what a bot match sends: the `%5.2f` skill text of the
QVM formatter, BotInputToUserCommand's truncated and wrapping movement, the
integer cast of SnapVectorTowards and the teleport-in event after
ClientSpawn. Play never sets it. With these four kept, every stream of the
Sarge match is equal to the retail QVM for all 242 samples: the bot's
movement, aim, weapon choice, rocket shots and the usercmd it builds each
frame.

The run first showed two porting errors, now fixed for play too.
q_math.c is compiled into the retail QVMs, where lcc folds `M_PI*2/360` and
`65536/360.0` into float constants and multiplies in float; only sin, cos,
atan2 and sqrt are engine calls. The port computed AngleVectors and
AngleMod with the double products of the engine's native C build. About one
angle in ten got a different radian value. BotCheckAttack's muzzle point was
one ULP off at frame 31, and Sarge's position at frame 74. The game, the bot
AI and pmove now use `angle_vectors_vm`, `angle_mod_vm` and
`vec_to_angles_vm` from q3-shared. The engine side (collision, botlib,
renderer) keeps the double forms. The human-only scenarios keep their
digests.

Across the seven non-CTF human-only runs, configstrings, reliable commands
and the game log match byte for byte. CTF differs only in the reliable
scoreboard among those three streams. The scripts sample a fixed seed and
route and do not exhaust item interactions, bot decisions or tournament rules:
the bot scenario is one bot on one map for twelve seconds, without team play,
chat or orders.
