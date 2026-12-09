**English** · [Русский](PARITY.ru.md)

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

The standalone server test packages a freshly compiled AAS with its BSP, starts a loopback dedicated server with four skill-3 Sarges, runs for 20 wall seconds at timescale 6 and checks item pickups from each bot and a bot-on-bot kill. The repeat on the corrected build recorded 24 Kill events and 94 pickups. Scores were 7, 4, 3 and 8. Kill events include suicides.

On the verified arm64 workspace run, 530 tests passed, 0 failed and 2 were ignored. The separate q3-botlib run passed all 94 tests.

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

On rq3dm1, a single worker and four workers with `-breadthfirst` produced byte-identical AAS files. With `-threads 1 -cfg cfgq3-valid.c -optimize`, both corrected runs produced identical 76,124-byte files. This fixture uses cfgq3.c with its obsolete phys_maxacceleration key renamed to phys_walkaccelerate. Direct input from pak0.pk3 was also exercised on q3dm17.

## Serialized comparison

Single-threaded arm64 clang -O2 reference and release Rust, on identical BSP inputs. `=` means byte-identical. An arrow gives the reference and Rust record counts when the lengths differ. Δ counts differing bytes in equal-length lumps. Counts include record zero where the format reserves it.

### Fresh C build

q3dm1, q3dm6 and q3ctf1 reach a repeated ancestor plane in the original C tree builder. The diagnostic C build skips this candidate in SelectSplitSide and continues searching, matching the intent of the existing Rust guard. All other columns use the stock reference.

| Lump | rq3dm1 | rq3dm2 | rq3dm3 | q3dm17 | q3dm1 | q3dm6 | q3ctf1 |
|---|---|---|---|---|---|---|---|
| BBoxes | = | = | = | = | = | = | = |
| Vertices | = | = | = | = | = | = | = |
| Planes | = | = | = | = | = | = | = |
| Edges | = | = | = | = | = | = | = |
| EdgeIndex | = | = | = | = | = | = | = |
| Faces | = | = | = | = | = | = | = |
| FaceIndex | = | = | = | = | = | = | = |
| Areas | = | = | = | = | = | = | = |
| AreaSettings | = | = | = | = | = | = | = |
| Reachability | = | = | = | = | = | = | = |
| Nodes | = | = | = | = | = | = | = |
| Portals | = | = | = | = | = | = | = |
| PortalIndex | = | = | = | = | = | = | = |
| Clusters | = | = | = | = | = | = | = |

Whole-file comparisons (headers included):

| Map | Bytes | SHA-256 prefix, same in both files |
|---|---:|---|
| rq3dm1 | 194,320 | `bc57e70bdb6b04a3` |
| rq3dm2 | 257,552 | `c0e61a80b363e2b1` |
| rq3dm3 | 9,255,700 | `e761fdc216c6ae7c` |
| q3dm17 | 1,553,068 | `d728250d28069742` |
| q3dm1 | 1,026,960 | `d9976f8ee6a91da9` |
| q3dm6 | 1,638,244 | `ca9264253fefcfad` |
| q3ctf1 | 1,310,648 | `a222e0a8ea5ce1f1` |

### Shipped AAS references

In the two q3ctf1 columns the references are pak0 and pak4 respectively. Other columns use the highest installed pak containing the AAS.

| Lump | q3dm17 | q3dm1 | q3dm6 | q3ctf1 pak0 | q3ctf1 pak4 |
|---|---|---|---|---|---|
| BBoxes | = | = | = | Δ1 | = |
| Vertices | 0 → 11208 | 0 → 7344 | 0 → 12035 | 10636 → 9599 | 0 → 9599 |
| Planes | 3212 → 3206 | 2530 → 2546 | 3762 → 3794 | 2842 → 2580 | 2620 → 2580 |
| Edges | 1 → 24389 | 1 → 16018 | 1 → 25152 | 22123 → 20106 | 1 → 20106 |
| EdgeIndex | 0 → 71710 | 0 → 44155 | 0 → 72427 | 63644 → 57562 | 0 → 57562 |
| Faces | 1 → 15231 | 1 → 9480 | 1 → 15503 | 13642 → 12420 | 1 → 12420 |
| FaceIndex | 0 → 27078 | 0 → 15977 | 0 → 25565 | 22025 → 20051 | 0 → 20051 |
| Areas | 2621 → 2661 | Δ40,315 | 2606 → 2665 | 2318 → 2162 | 2147 → 2162 |
| AreaSettings | 2621 → 2661 | Δ7,948 | 2606 → 2665 | 2318 → 2162 | 2147 → 2162 |
| Reachability | 2618 → 2653 | 1975 → 1961 | 3148 → 3142 | 2838 → 2745 | 2727 → 2745 |
| Nodes | 6639 → 6617 | 6197 → 6238 | 9238 → 9305 | 8155 → 7406 | 7300 → 7406 |
| Portals | = | = | = | 37 → 8 | 38 → 8 |
| PortalIndex | = | = | = | 72 → 14 | 74 → 14 |
| Clusters | 2 → 4 | 3 → 2 | Δ3 | 8 → 7 | Δ24 |

### q3dm17 jump pads

On the identical C geometry the old Rust botlib produced 46 jump-pad transitions and C produced 32. The C and ioq3 fast horizontal launch path continues before unlinking the trigger areas. The next overlapping trigger sees those areas linked to the same temporary entity. Rust had immediately unlinked every query. It now remembers the occupied areas for the duration of the pass. All 13 trigger/target pairs were checked. The full BSP rebuild yields 32 transitions on 2,661 areas in each compiler.

For q3dm17 the complete C and Rust files are 1,553,068 bytes. Two further front-end fixes were needed for this comparison:

* The first different curve brush was brush 887. BSPC links cm_patch.c against its own l_math.c and l_poly.c and omits the back plane. The runtime patch generator previously supplied game-rounded bevels to the compiler. The shared generator now accepts the compiler's vector and winding operations while retaining the engine defaults. All 1,241 input brushes then agreed on plane indices, flags and winding sizes.
* Face 3038 had one extra closing edge. `AAS_GetEdge` looks up both coordinates separately for every edge. A vertex inserted later in the face can supersede an earlier epsilon match. C uses that newer match even for the closing point. Caching one index per polygon point produced an extra edge and shifted the following edge numbers.

### rq3dm3 stage comparison

The ordered split input matched C byte for byte before gravitational subdivision. Counts here exclude the area/face sentinels. First face merge corresponds to the input to subdivision.

| Stage | Old Rust areas / faces | C and corrected Rust areas / faces |
|---|---:|---:|
| Create areas from portal tree | 10696 / 70137 | 10696 / 70137 |
| First face merge | 10696 / 64828 | 10696 / 64828 |
| Gravity subdivision and second face merge | 18986 / 99301 | 18989 / 99316 |
| Area merge | 12392 / 90690 | 12394 / 90703 |
| Flip and merge faces | 12392 / 74223 | 12394 / 74225 |
| Plane-face merge and edge melting | 12392 / 73855 | 12394 / 73859 |
| Drop tiny faces | 12392 / 73161 | 12394 / 73170 |
| Serialized areas / faces | 12393 / 73162 | 12395 / 73171 |

* `AAS_FindBestAreaSplitPlane` scores the snapped normal. C's `FindFloatPlane` mutates its normal argument and takes the distance by value. It looks up the winning coefficients again after evaluating all candidates. At subdivision 5328, area 21348, a later candidate had added a newer equivalent plane. The cached plane was 71376 and the C lookup returned 119446.
* `AAS_SplitFace` rejects tiny fragments in the reference release build because qbsp.h defines DEBUG. The initial Rust split kept four extra faces even after the splitting planes agreed.
* Windings, AAS traces and reachability vectors use clang arm64's contracted multiply-add rounding. Matching the trace interpolation alone removes the remaining 32 and 84 differing reachability bytes on rq3dm1 and rq3dm2.
* During a slide `AAS_PredictClientMovement` passes the velocity both as input and destination to the `VectorMA` macro. Each component assignment re-evaluates the dot product, observing earlier component writes. Computing the scalar only once changed landings on slopes. On rq3dm3 the isolated reachability run then reproduced the C AAS byte for byte.

### q3ctf1 cluster portals

| Geometry | Clustering | Portal records | Cluster records |
|---|---|---:|---:|
| Rebuilt BSP, diagnostic C | GPL default | 8 | 7 |
| Same rebuilt BSP, diagnostic C | Flood across faces | 39 | 7 |
| Original unstripped pak0, C reclustering | GPL default | 8 | 7 |
| Same pak0, C reclustering | Flood across faces | 37 | 8 |
| Shipped pak0 | As distributed | 37 | 8 |
| Shipped pak4 override | As distributed | 38 | 7 |

The only clustering change in the diagnostic build was setting the file-scope `nofaceflood` to false in be_aas_cluster.c. Running C bspc `-cluster` on a copy of the pak0 AAS then reproduced the **entire pak0 file**. Both the GPL and ioq3 sources initialize the flag to true. Rust preserves that default. The two retail archives contain different area graphs for the same BSP. Pak4 omits face geometry, preventing the same face-flood experiment on that file. The stock C error checks for a repeated split plane on the ancestor path. Increasing an array limit would leave this condition intact.

Run `/usr/bin/python3 crates/q3-map/src/aas/check_retail_clusters.py` to repeat the two pak0 clustering checks. It relinks one changed C object per diagnostic binary in a temporary directory under target, verifies the original pak0 bytes, and compares fresh C and Rust files on the three maps that abort with stock C. The shipped-data differences in the table are relative to the installed retail graphs. The original retail map compiler, flags and geometry-processing history are unavailable. The face-flood result isolates clustering on the original graph without attributing all upstream retail geometry differences to it.

### Routing and remaining differences

The release differential test samples 256 area pairs per map, including unreachable pairs. The four stock C builds matched Rust on all sampled reachability decisions and travel times. On the other three target maps the full AAS matched the diagnostic C build. The following table compares Rust against the highest installed retail AAS and also records the extra q3tourney2 control.

| Map | Reference | Same reachability / 256 | Same travel time / 256 |
|---|---|---:|---:|
| q3dm17 | retail | 248 | 119 |
| q3dm1 | retail | 246 | 75 |
| q3dm6 | retail | 248 | 51 |
| q3ctf1 | retail pak4 | 252 | 136 |
| q3tourney2 | stock C | 256 | 250 |
| q3tourney2 | retail | 231 | 66 |

The extra q3tourney2 control has 1,812 areas and 2,825 reachabilities in both new compilations. Rust retains 10,801 faces versus 10,802 in stock C, two fewer vertices, three fewer edges and six fewer planes. The first geometric divergence on this additional map is still unlocalized. On rq3dm3 the release run took 40.234 s in Rust and 43.064 s in C with concurrent workspace tests. These are individual observations.

## C function inventory

Run `/usr/bin/python3 crates/q3-map/src/aas/check_inventory.py` from the repository root. The audit found 681 distinct function names in 47 C files, with 209 names in Rust doc comments and 472 in the inventory below. The checker scans function definitions in each GPL bspc C file, including platform variants. It checks names in Rust doc comments and the explicit exceptions below. Multiple implementations of one name share an entry. Comments and strings in C are excluded.

| C file | Reason for the following functions having no separate Rust implementation under aas/ | Functions |
|---|---|---|
| aas_cfg.c | Formatting uses Rust formatting. | `va` |
| aas_create.c | Diagnostic area/face checks and reporting, or C temporary allocation/free handled by owned vectors. | `AAS_CheckArea`, `AAS_CheckAreaSharedFaces`, `AAS_CheckAreaWindingPlanes`, `AAS_CheckFaceWindingPlane`, `AAS_CheckSharedFaces`, `AAS_FlipAreaFaces`, `AAS_FreeTmpAAS`, `AAS_FreeTmpArea`, `AAS_FreeTmpNode`, `AAS_PrintNumGroundFaces` |
| aas_file.c | Standalone AAS input/inspection, or serialization shared with q3-botlib. | `AAS_DumpAASData`, `AAS_LoadAASFile`, `AAS_LoadAASLump`, `AAS_ShowNumReachabilities`, `AAS_ShowTotals` |
| aas_map.c | The only call to AAS_FixMapBrush is commented out; its helper AAS_AddMapBrushSide is unused as well. | `AAS_AddMapBrushSide`, `AAS_FixMapBrush` |
| aas_store.c | Private C array sizing, hash functions and alternate linear lookup. Rust uses dynamic arrays and map keys. | `AAS_CountTmpNodes`, `AAS_FindPlane`, `AAS_FreeMaxAAS`, `AAS_HashEdge` |
| be_aas_bspc.c | Host support supplied by BotImport, Rust allocation and the shared engine, including debug output. | `AAS_ClearShownDebugLines`, `AAS_DebugLine`, `AAS_Error`, `BotImport_GetMemory`, `BotImport_Print`, `COM_Compress`, `Com_DPrintf`, `Com_Memcpy`, `Com_Memset`, `Sys_MilliSeconds` |
| brushbsp.c | C diagnostics, alternate split/build implementations and manual list/allocator bookkeeping. | `BrushOutOfBounds`, `BuildTree_r`, `CheckBrushLists`, `CountBrushList`, `DrawBrushList`, `FindBrushInTree`, `FreeBrush`, `FreeBrushList`, `IncreaseNodeCounter`, `NodeListSize`, `PointInLeaf`, `PrintBrush`, `PrintContents`, `QuickTestBrushToPlanenum`, `ResetBrushBSP`, `WindingIsHuge`, `WriteBrushList` |
| bspc.c | The bulk/multi-command driver is outside the single BSP-to-AAS entry point. | `CreateAASFilesForAllBSPFiles` |
| csg.c | Alternate CSG/brush merging, clipping for other conversion modes or working-list maintenance. | `BSPBrushWindings`, `CheckBSPBrush`, `ClipBrushToBox`, `IntersectBrush`, `IntersectionContents`, `MergeBrushes`, `OptimizedBrushList`, `SplitBrush2`, `TryMergeBrushes` |
| faces.c | BSP/PRT polygon emission and output for other compiler modes. | `AllocFace`, `EmitFaceVertexes`, `EmitVertexes_r`, `FaceFromPortal`, `FaceFromSuperverts`, `FindEdgeVerts`, `FixEdges_r`, `FixFaceEdges`, `FixTjuncs`, `FreeFace`, `GetEdge2`, `GetVertexnum`, `HashVec`, `MakeFaces`, `MakeFaces_r`, `MergeNodeFaces`, `NewFaceFromFace`, `SubdivideFace`, `SubdivideNodeFaces`, `TestEdge`, `TryMerge` |
| gldraw.c | GL visualization or its headless stubs. | `DrawAuxWinding`, `DrawWinding`, `Draw_ClearWindow`, `Draw_SetBlack`, `Draw_SetGrey`, `Draw_SetRed`, `GLS_BeginScene`, `GLS_EndScene`, `GLS_Winding`, `InitWindow` |
| glfile.c | GL visualization or its headless stubs. | `OutputPortal`, `OutputWinding`, `PortalVisibleSides`, `WriteGLView`, `WriteGLView_r` |
| l_bsp_ent.c | Entity editing/printing for map output, or shared BSP entity accessors. | `PrintEntity`, `SetKeyValue` |
| l_bsp_hl.c | Loader/converter for another game format. | `ArrayUsage`, `FastChecksum`, `GlobUsage`, `HL_AddLump`, `HL_AllocMaxBSP`, `HL_CompressVis`, `HL_CopyLump`, `HL_DecompressVis`, `HL_FreeMaxBSP`, `HL_LoadBSPFile`, `HL_ParseEntities`, `HL_PrintBSPFileSizes`, `HL_SwapBSPFile`, `HL_UnparseEntities`, `HL_WriteBSPFile` |
| l_bsp_q1.c | Loader/converter for another game format. | `Q1_AddLump`, `Q1_AllocMaxBSP`, `Q1_CopyLump`, `Q1_FreeMaxBSP`, `Q1_LoadBSPFile`, `Q1_ParseEntities`, `Q1_PrintBSPFileSizes`, `Q1_SwapBSPFile`, `Q1_UnparseEntities`, `Q1_WriteBSPFile` |
| l_bsp_q2.c | Loader/converter for another game format. | `InsideFace`, `InsideWinding`, `Q2_AddLump`, `Q2_AllocMaxBSP`, `Q2_BrushSideWinding`, `Q2_CompressVis`, `Q2_CopyLump`, `Q2_DecompressVis`, `Q2_FaceOnWinding`, `Q2_FixTextureReferences`, `Q2_FreeMaxBSP`, `Q2_HintSkipBrush`, `Q2_LoadBSPFile`, `Q2_LoadBSPFileTexinfo`, `Q2_ParseEntities`, `Q2_PrintBSPFileSizes`, `Q2_SwapBSPFile`, `Q2_UnparseEntities`, `Q2_WriteBSPFile` |
| l_bsp_q3.c | BSP writing, diagnostics, optional loaders and manual lump allocation. | `CountTriangles`, `Q3_AddLump`, `Q3_FreeMaxBSP`, `Q3_PlaneFromPoints`, `Q3_PrintBSPFileSizes`, `Q3_SwapBlock`, `Q3_UnparseEntities`, `Q3_WriteBSPFile` |
| l_bsp_sin.c | Loader/converter for another game format. | `FreeValueKeys`, `Sin_AddLump`, `Sin_AllocMaxBSP`, `Sin_BrushSideWinding`, `Sin_CompressVis`, `Sin_CopyLump`, `Sin_DecompressVis`, `Sin_FaceOnWinding`, `Sin_FixTextureReferences`, `Sin_FreeMaxBSP`, `Sin_HintSkipBrush`, `Sin_LoadBSPFile`, `Sin_LoadBSPFileTexinfo`, `Sin_ParseEntities`, `Sin_PrintBSPFileSizes`, `Sin_SwapBSPFile`, `Sin_UnparseEntities`, `Sin_WriteBSPFile` |
| l_cmd.c | Path/file, endian, error and console support uses Rust std or the shared tool foundation. The standalone C utility APIs are omitted. | `BigFloat`, `BigLong`, `BigShort`, `BigUnsigned`, `BigUnsignedShort`, `COM_Parse`, `CRC_Init`, `CRC_ProcessByte`, `CRC_Value`, `CheckParm`, `Com_Error`, `Com_Printf`, `CreatePath`, `DefaultExtension`, `DefaultPath`, `Error`, `ExpandArg`, `ExpandPath`, `ExpandPathAndArchive`, `ExpandWildcards`, `ExtractFileBase`, `ExtractFileExtension`, `ExtractFilePath`, `FS_FOpenFileRead`, `FS_FreeFile`, `FS_ReadFileAndCache`, `FileExists`, `FileTime`, `I_FloatTime`, `LittleFloat`, `LittleLong`, `LittleShort`, `LittleUnsigned`, `LittleUnsignedShort`, `LoadFile`, `ParseHex`, `ParseNum`, `QCopyFile`, `Q_filelength`, `Q_getwd`, `Q_mkdir`, `Q_strcasecmp`, `Q_stricmp`, `Q_strncasecmp`, `Q_strncpyz`, `SafeOpenRead`, `SafeOpenWrite`, `SafeRead`, `SafeWrite`, `SaveFile`, `SetProgramHandle`, `SetQdirFromPath`, `StripExtension`, `StripFilename`, `TryLoadFile`, `Warning`, `copystring`, `qprintf`, `strlower`, `strupr` |
| l_log.c | Compiler log-file formatting and global logging lifecycle. | `Log_Close`, `Log_FileStruct`, `Log_Flush`, `Log_Open`, `Log_Print`, `Log_Shutdown`, `Log_UnifyEndOfLine`, `Log_Write`, `Log_WriteTimeStamped` |
| l_math.c | Shared mathlib, Vec3 operations or helpers unused by the Q3 compiler. | `AddPointToBounds`, `AngleVectors`, `AxisClear`, `ClearBounds`, `ColorNormalize`, `Q_rint`, `R_ConcatRotations`, `RadiusFromBounds`, `VectorCompare`, `VectorInverse`, `VectorLength`, `VectorLengthSquared`, `VectorNormalize2`, `_DotProduct`, `_VectorAdd`, `_VectorCopy`, `_VectorMA`, `_VectorScale`, `_VectorSubtract` |
| l_mem.c | C heap/hunk/zone management and allocation diagnostics. Rust owns the working storage. | `BlockFromPointer`, `DumpMemory`, `FreeMemory`, `GetClearedHunkMemory`, `GetClearedMemory`, `GetHunkMemory`, `GetMemory`, `Hunk_Alloc`, `Hunk_ClearHigh`, `LinkMemoryBlock`, `MemoryByteSize`, `MemorySize`, `PrintMemoryLabels`, `PrintMemorySize`, `PrintUsedMemorySize`, `TotalAllocatedMemory`, `UnlinkMemoryBlock`, `Z_Free`, `Z_Malloc` |
| l_poly.c | Shared polylib operations, allocation accounting and diagnostic printing. | `ActiveWindings`, `AllocWinding`, `CheckWinding`, `ChopWinding`, `FreeWinding`, `ResetWindings`, `WindingErrorString`, `WindingMemory`, `WindingOnPlaneSide`, `WindingPeakMemory`, `WindingPlane`, `WindingsNonConvex`, `pw` |
| l_qfiles.c | File/PK3 support uses the engine archive reader and the standard filesystem. Legacy PAK/format detection is outside the Q3 input path. | `FindQuakeFilesInPak`, `QuakeFileExtensionType`, `QuakeFileType`, `QuakeFileTypeExtension`, `StringContains` |
| l_threads.c | Thread lifecycle, dispatch and synchronization use shared Threads and Rust synchronization. | `AddThread`, `GetNumThreads`, `GetThreadWork`, `RemoveThread`, `RunThreadsOnIndividual`, `ThreadSemaphoreIncrease`, `ThreadSemaphoreWait`, `ThreadSetupLock`, `ThreadSetupSemaphore`, `ThreadShutdownLock`, `ThreadShutdownSemaphore`, `ThreadWorkerFunction` |
| l_utils.c | Legacy file-search/platform adapters, path operations and shared math. | `ConvertPath`, `FindFileInPak`, `FindQuakeFile`, `FindQuakeFile2`, `Vector2Angles` |
| map.c | Map-source output and editing, diagnostics or geometry primitives provided by shared modules. | `GetAreaPortalBrush`, `MakeBrushWindings`, `MarkBrushBevels`, `PlaneFromPoints`, `PlaneSignBits`, `PrintMapInfo`, `WriteMapBrush`, `WriteMapFile`, `WriteMapFileSafe`, `WriteOriginBrush` |
| map_hl.c | Loader/converter for another game format. | `HL_BSPBrushToMapBrush`, `HL_CreateBrushesFromBSP`, `HL_CreateBrushes_r`, `HL_CreateMapBrushes`, `HL_FaceOnWinding`, `HL_FixContentsTextures`, `HL_LoadMapFromBSP`, `HL_MergeBrushes`, `HL_ResetMapLoading`, `HL_SolidTree_r`, `HL_SplitBrush`, `HL_SplitBrushWithFace`, `HL_TextureBrushes`, `HL_TextureContents` |
| map_q1.c | Loader/converter for another game format. | `Q1_BSPBrushToMapBrush`, `Q1_CreateBrushesFromBSP`, `Q1_CreateBrushes_r`, `Q1_CreateMapBrushes`, `Q1_FaceArea`, `Q1_FaceOnWinding`, `Q1_FacePlane`, `Q1_FixContentsTextures`, `Q1_LoadMapFromBSP`, `Q1_MergeBrushes`, `Q1_PointInLeaf`, `Q1_ResetMapLoading`, `Q1_SolidTree_r`, `Q1_SplitBrush`, `Q1_SplitBrushWithFace`, `Q1_TextureBrushes`, `Q1_TextureContents` |
| map_q2.c | Loader/converter for another game format. | `DPlanes2MapPlanes`, `MakeAreaPortalBrush`, `MarkVisibleBrushSides`, `Q2_BSPBrushToMapBrush`, `Q2_BrushContents`, `Q2_CreateMapTexinfo`, `Q2_InitNodeStack`, `Q2_LoadMapFile`, `Q2_LoadMapFromBSP`, `Q2_MoveBrushesToWorld`, `Q2_ParseBSPBrushes`, `Q2_ParseBSPEntity`, `Q2_ParseBrush`, `Q2_ParseMapEntity`, `Q2_PopNodeStack`, `Q2_PushNodeStack`, `Q2_ResetMapLoading`, `Q2_SetBrushModelNumbers`, `Q2_SetLeafBrushesModelNumbers`, `TestExpandBrushes` |
| map_q3.c | The bulk plane import is disabled in Q3_LoadMapFromBSP; both compilers intern planes as brushes are visited. | `Q3_DPlanes2MapPlanes` |
| map_sin.c | Loader/converter for another game format. | `Sin_BSPBrushToMapBrush`, `Sin_BrushContents`, `Sin_CreateMapTexinfo`, `Sin_InitNodeStack`, `Sin_LoadMapFromBSP`, `Sin_ParseBSPBrushes`, `Sin_ParseBSPEntity`, `Sin_PopNodeStack`, `Sin_PushNodeStack`, `Sin_ResetMapLoading`, `Sin_SetBrushModelNumbers`, `Sin_SetLeafBrushesModelNumbers` |
| nodraw.c | GL visualization or its headless stubs. | `Draw_ClearWindow`, `GLS_BeginScene`, `GLS_EndScene`, `GLS_Winding` |
| portals.c | VIS/area-file output, diagnostics and the alternate recursive flood. | `CalcNodeBounds`, `ClusterContents`, `FindAreas_r`, `FindPortalSide`, `FloodAreas`, `FloodAreas_r`, `FloodPortals_r`, `FreePortal`, `MarkVisibleSides`, `MarkVisibleSides_r`, `Portal_VisFlood`, `PrintPortal`, `SetAreaPortalAreas_r`, `VisibleContents` |
| prtfile.c | BSP/PRT polygon emission and output for other compiler modes. | `CreateVisPortals_r`, `FillLeafNumbers_r`, `FinishVisPortals2_r`, `FinishVisPortals_r`, `NumberLeafs_r`, `SaveClusters_r`, `WriteFloat2`, `WritePortalFile`, `WritePortalFile_r` |
| tetrahedron.c | Experimental tetrahedral decomposition. | `TH_AASFaceVertex`, `TH_AASToTetrahedrons`, `TH_AASToTriangleMesh`, `TH_AddEdgeToHash`, `TH_AddEdgeUser`, `TH_AddPlaneToHash`, `TH_AddTriangleToHash`, `TH_AddTriangleToList`, `TH_AddVertexToHash`, `TH_Colinear`, `TH_CreateAASFaceTriangles`, `TH_CreateEdge`, `TH_CreateFloatPlane`, `TH_CreateTetrahedron`, `TH_CreateTriangle`, `TH_CreateTrianglePlanes`, `TH_CreateVertex`, `TH_FaceCenter`, `TH_FindEdge`, `TH_FindFloatPlane`, `TH_FindOrCreateEdge`, `TH_FindOrCreateVertex`, `TH_FindTetrahedron1`, `TH_FindTetrahedron2`, `TH_FindTriangle`, `TH_FindVertex`, `TH_FreeMaxTH`, `TH_FreeTriangleEdges`, `TH_HashVec`, `TH_InitMaxTH`, `TH_IntersectTrianglePlanes`, `TH_OutsideBoundingBox`, `TH_PlaneEqual`, `TH_PlaneFromPoints`, `TH_PlaneSignBits`, `TH_PlaneTypeForNormal`, `TH_RemoveEdgeUser`, `TH_RemoveTriangleFromList`, `TH_SnapPlane`, `TH_SnapVector`, `TH_TetrahedralDecomposition`, `TH_TetrahedronVolume`, `TH_TriangleArea`, `TH_TryEdge`, `TH_TryTriangle` |
| textures.c | Brush texture reconstruction for MAP output. | `FindMiptex`, `TexinfoForBrushTexture`, `TextureAxisFromPlane` |
| tree.c | Manual tree and portal freeing, diagnostic printing, or point lookup via tree traversal. | `NodeForPoint`, `Tree_Free`, `Tree_FreePortals_r`, `Tree_Free_r`, `Tree_Print_r` |
| writebsp.c | BSP/PRT polygon emission and output for other compiler modes. | `BeginBSPFile`, `BeginModel`, `EmitBrushes`, `EmitDrawNode_r`, `EmitFace`, `EmitLeaf`, `EmitMarkFace`, `EmitPlanes`, `EndBSPFile`, `EndModel`, `SetLightStyles`, `SetModelNumbers`, `WriteBSP` |
