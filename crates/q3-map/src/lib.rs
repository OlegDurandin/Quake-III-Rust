//! Shared foundation of the map tools: the q3map BSP compiler (bsp, vis,
//! light) and the bspc AAS compiler.
//!
//! Port of the original `common/` library the tools link against:
//!
//! | Module      | Replaces (C)                                   |
//! |-------------|------------------------------------------------|
//! | [`bspfile`] | common/bspfile.c, qcommon/qfiles.h (BSP part)  |
//! | [`polylib`] | common/polylib.c, plus bspc's code/bspc/l_poly.c in [`polylib::bspc`] |
//! | [`mathlib`] | common/mathlib.c (what q3-shared lacks)        |
//! | [`scriplib`]| common/scriplib.c                              |
//! | [`imagelib`]| common/imagelib.c (TGA) + JPEG, shaders.c image lookup |
//! | [`threads`] | common/threads.c                               |
//! | [`cmdlib`]  | common/cmdlib.c (printing, errors, paths)      |
//! | [`bsp`]     | q3map BSP stage (bsp.c and what it drives)      |
//! | [`vis`]     | q3map -vis (vis.c, visflow.c)                  |
//! | [`light`]   | q3map -light (light.c, light_trace.c, lightmaps.c) |
//! | [`aas`]     | bspc -bsp2aas (code/bspc, Quake 3 path)        |
//!
//! # Precision
//!
//! q3map and bspc are built without `DOUBLEVEC_T`, so `vec_t` is `float`.
//! This crate uses [`Vec3`] (`[f32; 3]`) and keeps every place where the C
//! code widens to `double` (a `double` parameter, a `double` return value
//! such as `VectorLength`, or a comparison against a `double` literal such as
//! `0.999`), so results round like the C tools. The arithmetic is plain
//! IEEE without fused multiply-add: clang on arm64 may contract `a*b+c` into
//! `fmadd`, so bit equality with a particular C binary is not guaranteed.

pub mod aas;
pub mod bsp;
pub mod bspfile;
pub mod cmdlib;
pub mod imagelib;
pub mod light;
pub mod mathlib;
pub mod polylib;
pub mod scriplib;
pub mod threads;
pub mod vis;

pub use cmdlib::{Error, Result};
pub use q3_shared::math::Vec3;
