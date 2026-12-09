# Quake III BSP to AAS

Build and exercise the native compiler from the repository root. Create the output directory first.

```sh
cargo build --release -p q3-map --bin bspc
mkdir -p target/aas-out
target/release/bspc -threads 4 -output target/aas-out -bsp2aas target/maps/quake3/baseq3/maps/rq3dm1.bsp
cargo test --release -p q3-map --lib bsp_to_aas_parity -- --nocapture
cargo build --release -p quake3
/usr/bin/python3 crates/q3-map/src/aas/bot_match.py
```

The differential test uses the local C executable at `target/map-tools/bin/bspc`, generated BSPs under `target/maps/quake3/baseq3/maps` and retail packs under `../Quake-III-Arena/build/baseq3`. It compiles each input in a temporary directory, validates the BSP checksum on loading the AAS, and samples 256 deterministic pairs of world positions. Each position comes from the center of a reference area with outgoing reachabilities. Each world looks up its own area numbers and routes with `TFL_DEFAULT`. Equal times include pairs for which both worlds report no route. Missing fixtures are skipped.

The standalone server test packages a freshly compiled AAS with its BSP, starts a loopback dedicated server with four skill-3 Sarges, runs for 20 wall seconds at timescale 6 and checks item pickups from each bot and a bot-on-bot kill. The final run recorded 25 Kill events and 95 pickups. Scores were 5, 1, 8 and 5. A previous run recorded 24 Kill events and 102 pickups. Kill events include suicides.

## Implementation

| Source in code/bspc | Rust implementation |
|---|---|
| bspc.c, l_utils.c | mod.rs and files.rs handle loose files, PK3 input, wildcard matching and output names |
| l_bsp_q3.c and BSP entity parsing | input.rs uses the shared BSP reader and botlib's script tokenizer with string concatenation and escape processing disabled |
| map_q3.c, map.c, aas_map.c | brush.rs and planes.rs convert BSP brushes and curve collision facets, handle entity transforms, bevels and presence boxes |
| l_poly.c, csg.c | winding.rs and shared polylib implement winding operations. csg.rs splits and subtracts brushes |
| brushbsp.c, tree.c | tree.rs schedules split jobs through the shared Threads implementation |
| portals.c, leakfile.c | portals.rs builds and cuts portals, floods from entities, fills the exterior and writes the leak path |
| aas_create.c, aas_gsubdiv.c, aas_areamerging.c, aas_facemerging.c, aas_edgemelting.c, aas_prunenodes.c | areas.rs creates, subdivides and merges areas/faces, melts edge vertices and prunes the tree |
| aas_store.c, aas_cfg.c | store.rs builds indexed AAS lumps; config.rs reads the Q3 defaults and custom botlib structures |
| be_aas_bspc.c, aas_file.c, botlib/be_aas_optimize.c | backend.rs supplies world collision and entity imports, then runs the existing botlib reachability and clustering. optimize.rs compacts the world before the shared AAS serializer writes it |

The compiler releases the temporary BSP and portal tree before reachability. It accepts `-freetree` for CLI compatibility. `-nobrushmerge` and `-noliquids` concern other C tool paths. Output covers Quake III BSP v46. The separate `-reach`, `-aasopt`, and older game-format commands are outside this entry point; `-bsp2aas -optimize` is implemented. No new botlib API was needed.

On rq3dm1, a single worker and four workers with `-breadthfirst` produced byte-identical AAS files. A separate `-cfg -optimize` run produced 76,124-byte files in both compilers, differing in 32 bytes. That fixture used cfgq3.c with its obsolete `phys_maxacceleration` field renamed to the parser's `phys_walkaccelerate`. Direct input from pak0.pk3 was also exercised on q3dm17.

## Comparison

Counts below are serialized array lengths, including sentinel entries. Retail files have stripped geometry and generally come from a different compiler build/configuration. Fresh C output is the primary reference for geometry. On q3dm1, q3dm6 and q3ctf1 the local C executable terminates in `CheckPlaneAgainstParents` with `Tried parent`. Rust skips an already-used boundary when selecting a split and finishes all three.

### Geometry

| Map | Source | Areas | Faces | Edges | Vertices | Planes | Reaches | Clusters | Portals |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| rq3dm1 | Rust | 272 | 1647 | 2693 | 1294 | 392 | 924 | 2 | 1 |
| rq3dm1 | C | 272 | 1647 | 2693 | 1294 | 392 | 924 | 2 | 1 |
| rq3dm2 | Rust | 400 | 2432 | 4006 | 1954 | 358 | 815 | 3 | 7 |
| rq3dm2 | C | 400 | 2432 | 4006 | 1954 | 358 | 815 | 3 | 7 |
| q3dm17 | Rust | 2664 | 15168 | 24300 | 11152 | 3234 | 2670 | 4 | 1 |
| q3dm17 | C | 2661 | 15231 | 24389 | 11208 | 3206 | 2653 | 4 | 1 |
| q3dm17 | retail | 2621 | 1 | 1 | 0 | 3212 | 2618 | 2 | 1 |
| q3tourney2 | Rust | 1805 | 10720 | 17762 | 8587 | 2514 | 2833 | 3 | 1 |
| q3tourney2 | C | 1812 | 10802 | 17922 | 8672 | 2520 | 2825 | 3 | 1 |
| q3tourney2 | retail | 1793 | 1 | 1 | 0 | 2506 | 2782 | 2 | 1 |
| q3dm1 | Rust | 1753 | 9624 | 16286 | 7468 | 2560 | 1962 | 2 | 1 |
| q3dm1 | retail | 1715 | 1 | 1 | 0 | 2530 | 1975 | 3 | 1 |
| q3dm6 | Rust | 2660 | 15494 | 25156 | 12040 | 3804 | 3164 | 2 | 1 |
| q3dm6 | retail | 2606 | 1 | 1 | 0 | 3762 | 3148 | 2 | 1 |
| q3ctf1 | Rust | 2161 | 12415 | 20087 | 9587 | 2592 | 2710 | 7 | 8 |
| q3ctf1 | retail | 2147 | 1 | 1 | 0 | 2620 | 2727 | 7 | 38 |
| rq3dm3 | Rust | 12393 | 73162 | 121791 | 57385 | 26664 | 46538 | 4 | 3 |
| rq3dm3 | C | 12395 | 73171 | 121805 | 57389 | 26742 | 46510 | 4 | 3 |

### Reachability by type

Each file also has one dummy reachability of type 0. Types absent from this table have zero entries on the fixtures.

| Map | Source | Walk | Barrier jump | Jump | Walk off ledge | Teleport | Rocket jump | Jump pad |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| rq3dm1 | Rust | 628 | 21 | 14 | 229 | 0 | 27 | 4 |
| rq3dm1 | C | 628 | 21 | 14 | 229 | 0 | 27 | 4 |
| rq3dm2 | Rust | 578 | 23 | 22 | 119 | 1 | 69 | 2 |
| rq3dm2 | C | 578 | 23 | 22 | 119 | 1 | 69 | 2 |
| q3dm17 | Rust | 1733 | 63 | 93 | 421 | 56 | 256 | 47 |
| q3dm17 | C | 1736 | 62 | 89 | 423 | 53 | 257 | 32 |
| q3dm17 | retail | 1728 | 61 | 74 | 405 | 63 | 254 | 32 |
| q3tourney2 | Rust | 2036 | 32 | 264 | 453 | 30 | 0 | 17 |
| q3tourney2 | C | 2032 | 32 | 259 | 453 | 32 | 0 | 16 |
| q3tourney2 | retail | 2014 | 32 | 229 | 456 | 32 | 0 | 18 |
| q3dm1 | Rust | 1869 | 12 | 0 | 80 | 0 | 0 | 0 |
| q3dm1 | retail | 1883 | 12 | 0 | 79 | 0 | 0 | 0 |
| q3dm6 | Rust | 2550 | 4 | 148 | 429 | 0 | 11 | 21 |
| q3dm6 | retail | 2551 | 4 | 150 | 408 | 0 | 11 | 23 |
| q3ctf1 | Rust | 1950 | 79 | 82 | 555 | 0 | 40 | 3 |
| q3ctf1 | retail | 1964 | 81 | 80 | 552 | 0 | 46 | 3 |
| rq3dm3 | Rust | 41492 | 346 | 675 | 3990 | 0 | 25 | 9 |
| rq3dm3 | C | 41468 | 346 | 673 | 3991 | 0 | 23 | 8 |

### Routing and wall time

Timings are single release runs from the differential test, with other workspace tests active. They describe the cost of this run. Retail rows load an existing file.

| Map | Reference | Rust seconds | Reference seconds | Routes in reference | Routes in Rust | Same reachability / 256 | Same time / 256 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| rq3dm1 | C | 0.087 | 0.068 | 249 | 249 | 256 | 256 |
| rq3dm2 | C | 0.077 | 0.080 | 229 | 229 | 256 | 256 |
| q3dm17 | C | 2.865 | 4.035 | 206 | 204 | 248 | 171 |
| q3dm17 | retail | 2.865 | — | 201 | 198 | 245 | 98 |
| q3tourney2 | C | 5.175 | 6.267 | 219 | 217 | 252 | 170 |
| q3tourney2 | retail | 5.175 | — | 214 | 187 | 227 | 63 |
| q3dm1 | retail | 3.441 | — | 252 | 243 | 247 | 112 |
| q3dm6 | retail | 8.729 | — | 252 | 244 | 248 | 46 |
| q3ctf1 | retail | 5.047 | — | 201 | 199 | 254 | 138 |
| rq3dm3 | C | 77.511 | 72.296 | 239 | 236 | 253 | 197 |

### Remaining differences

* On rq3dm1 and rq3dm2 the thirteen lumps outside reachability match byte for byte. The reachability lump differs in 32 and 84 bytes respectively, in rocket-jump start Z and walk-off-ledge end Z. All travel types, sampled routes and travel times match.
* On rq3dm3 the Rust compiler produces two fewer areas and 28 more reachabilities. The first large-map geometric divergence has not been isolated. Small changes in plane selection or winding coordinates can change subsequent splits and the numbering of connected areas.
* On q3dm17 the same C geometry fed to Rust botlib yields 2,669 reachability records against 2,653 from C. The entire count difference on identical geometry is 14 additional jump-pad transitions (46 vs 32) and two walk-off-ledge transitions (425 vs 423). Using the Rust geometry yields 47 jump-pad transitions. The specific movement-prediction divergence remains open.
* On q3ctf1 the Rust output has eight portal records and the shipped AAS has 38. Both have seven cluster records. The failed C build leaves no fresh reference for this discrepancy. On q3dm6, 248 sampled reachability decisions agree with retail but only 46 travel times agree.
* The isolated rq3dm1 optimizer test starts from the same C-generated AAS and checks areas, vertices, faces, edges and reachabilities against C's standalone optimizer. It exercises the storage and remapping stage independently of geometric differences.

On a separate invocation of the release executables, rq3dm3 took 31.594 seconds in Rust and 29.238 seconds in C. The spread between that measurement and the concurrent workspace run is large enough that these single samples do not establish a performance advantage. The maximum Z endpoint differences on rq3dm1 and rq3dm2 were 0.00001145 and 0.00000763 game units, respectively.

On q3tourney2 both front ends find 5,895 textured brush sides out of 12,406 and produce 4,529 brushes before CSG. Matching the arm64 C compiler's contracted cross product in WindingArea was necessary for the textured-side count. The later convex-area result still differs by seven areas.
