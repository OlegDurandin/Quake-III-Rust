//! Our own content, made in code (stage 4 of the renderer replacement):
//! PBR textures from noise ([`materials`]), props written as glTF
//! ([`props`]) and the reference room map ([`room`]), compiled with the
//! Rust q3map. Nothing here comes from Quake III or any other source:
//! every image and mesh is computed by these functions (ASSETS.md lists
//! them). Run `cargo run --release -p q3-content --bin refroom -- <dir>`.

pub mod image;
pub mod materials;
pub mod noise;
pub mod props;
pub mod room;
