//! Content and surface flags shared by q3map, the engine and the game.
//!
//! Port of `code/game/surfaceflags.h`.

pub const CONTENTS_SOLID: i32 = 1;
pub const CONTENTS_LAVA: i32 = 8;
pub const CONTENTS_SLIME: i32 = 16;
pub const CONTENTS_WATER: i32 = 32;
pub const CONTENTS_FOG: i32 = 64;
pub const CONTENTS_NOTTEAM1: i32 = 0x0080;
pub const CONTENTS_NOTTEAM2: i32 = 0x0100;
pub const CONTENTS_NOBOTCLIP: i32 = 0x0200;
pub const CONTENTS_AREAPORTAL: i32 = 0x8000;
pub const CONTENTS_PLAYERCLIP: i32 = 0x10000;
pub const CONTENTS_MONSTERCLIP: i32 = 0x20000;
pub const CONTENTS_TELEPORTER: i32 = 0x40000;
pub const CONTENTS_JUMPPAD: i32 = 0x80000;
pub const CONTENTS_CLUSTERPORTAL: i32 = 0x100000;
pub const CONTENTS_DONOTENTER: i32 = 0x200000;
pub const CONTENTS_BOTCLIP: i32 = 0x400000;
pub const CONTENTS_MOVER: i32 = 0x800000;
pub const CONTENTS_ORIGIN: i32 = 0x1000000;
pub const CONTENTS_BODY: i32 = 0x2000000;
pub const CONTENTS_CORPSE: i32 = 0x4000000;
pub const CONTENTS_DETAIL: i32 = 0x8000000;
pub const CONTENTS_STRUCTURAL: i32 = 0x10000000;
pub const CONTENTS_TRANSLUCENT: i32 = 0x20000000;
pub const CONTENTS_TRIGGER: i32 = 0x40000000;
pub const CONTENTS_NODROP: i32 = 0x80000000u32 as i32;

pub const SURF_NODAMAGE: i32 = 0x1;
pub const SURF_SLICK: i32 = 0x2;
pub const SURF_SKY: i32 = 0x4;
pub const SURF_LADDER: i32 = 0x8;
pub const SURF_NOIMPACT: i32 = 0x10;
pub const SURF_NOMARKS: i32 = 0x20;
pub const SURF_FLESH: i32 = 0x40;
pub const SURF_NODRAW: i32 = 0x80;
pub const SURF_HINT: i32 = 0x100;
pub const SURF_SKIP: i32 = 0x200;
pub const SURF_NOLIGHTMAP: i32 = 0x400;
pub const SURF_POINTLIGHT: i32 = 0x800;
pub const SURF_METALSTEPS: i32 = 0x1000;
pub const SURF_NOSTEPS: i32 = 0x2000;
pub const SURF_NONSOLID: i32 = 0x4000;
pub const SURF_LIGHTFILTER: i32 = 0x8000;
pub const SURF_ALPHASHADOW: i32 = 0x10000;
pub const SURF_NODLIGHT: i32 = 0x20000;
pub const SURF_DUST: i32 = 0x40000;

/// `MASK_ALL` and friends from `bg_public.h`.
pub const MASK_ALL: i32 = -1;
pub const MASK_SOLID: i32 = CONTENTS_SOLID;
pub const MASK_PLAYERSOLID: i32 = CONTENTS_SOLID | CONTENTS_PLAYERCLIP | CONTENTS_BODY;
pub const MASK_DEADSOLID: i32 = CONTENTS_SOLID | CONTENTS_PLAYERCLIP;
pub const MASK_WATER: i32 = CONTENTS_WATER | CONTENTS_LAVA | CONTENTS_SLIME;
pub const MASK_OPAQUE: i32 = CONTENTS_SOLID | CONTENTS_SLIME | CONTENTS_LAVA;
pub const MASK_SHOT: i32 = CONTENTS_SOLID | CONTENTS_BODY | CONTENTS_CORPSE;
