//! The test maps. Coordinates are part of the tests: they say where each
//! feature is, so a test can put the player in front of it.

use crate::{Brush, Entity, MapBuilder, Surface};

/// Every map, by name.
pub fn all() -> Vec<(&'static str, MapBuilder)> {
    vec![("tm_move", move_lab()), ("tm_arena", arena())]
}

/// `tm_move`: six lanes along +x, separated by walls, each with one
/// feature starting at x = 0. A test starts the player at
/// `(LANE_START_X, lane centre, FLOOR_Z)` and runs +x.
pub mod lane {
    /// Centres (y) of the lanes.
    pub const STAIRS: f64 = -960.0;
    pub const BLOCK: f64 = -576.0;
    pub const RAMP: f64 = -192.0;
    pub const STEEP: f64 = 192.0;
    pub const WATER: f64 = 576.0;
    pub const TUNNEL: f64 = 960.0;
    /// Where a lane run starts.
    pub const START_X: f64 = -512.0;
    /// Stairs: 8 steps, `STEP_H` high and `STEP_D` deep.
    pub const STEP_H: f64 = 16.0;
    pub const STEP_D: f64 = 32.0;
    /// A block too high to step on (STEPSIZE is 18).
    pub const BLOCK_H: f64 = 24.0;
    /// Gentle ramp: 512 long, 256 high (26.6°, walkable).
    pub const RAMP_L: f64 = 512.0;
    pub const RAMP_H: f64 = 256.0;
    /// Steep ramp: 128 long, 256 high (63.4°, steeper than MIN_WALK_NORMAL).
    pub const STEEP_L: f64 = 128.0;
    /// Water: x 0..1024, 192 deep.
    pub const WATER_L: f64 = 1024.0;
    pub const WATER_D: f64 = 192.0;
    /// Tunnel: x 512..1024, ceiling 48 above the floor (crouch only).
    pub const TUNNEL_X: (f64, f64) = (512.0, 1024.0);
    pub const TUNNEL_H: f64 = 48.0;
    /// Slick pad in the tunnel lane: x 1536..2560, 8 high.
    pub const SLICK_X: (f64, f64) = (1536.0, 2560.0);
    pub const SLICK_H: f64 = 8.0;
    /// Half width of a lane between its walls.
    pub const HALF_WIDTH: f64 = 184.0;
}

/// See [`lane`].
pub fn move_lab() -> MapBuilder {
    use lane::*;
    let mut m = MapBuilder::new();
    m.hollow_box([-1024.0, -1152.0, 0.0], [3072.0, 1152.0, 512.0], 16.0);
    // lane walls, open at the start end so that one entity sees every lane
    for y in [-768.0, -384.0, 0.0, 384.0, 768.0] {
        m.cuboid([-768.0, y - 8.0, 0.0], [3072.0, y + 8.0, 512.0], Surface::Solid);
    }
    let ys = |c: f64| (c - HALF_WIDTH, c + HALF_WIDTH);
    let (a, b) = ys(STAIRS);
    for i in 0..8 {
        let x = i as f64 * STEP_D;
        let z = i as f64 * STEP_H;
        m.cuboid([x, a, z], [3072.0, b, z + STEP_H], Surface::Solid);
    }
    let (a, b) = ys(BLOCK);
    m.cuboid([0.0, a, 0.0], [3072.0, b, BLOCK_H], Surface::Solid);
    let (a, b) = ys(RAMP);
    m.brush(Brush::ramp_x([0.0, a, 0.0], [RAMP_L, b, RAMP_H], Surface::Solid));
    m.cuboid([RAMP_L, a, 0.0], [3072.0, b, RAMP_H], Surface::Solid);
    let (a, b) = ys(STEEP);
    m.brush(Brush::ramp_x([0.0, a, 0.0], [STEEP_L, b, RAMP_H], Surface::Solid));
    m.cuboid([STEEP_L, a, 0.0], [3072.0, b, RAMP_H], Surface::Solid);
    let (a, b) = ys(WATER);
    m.cuboid([0.0, a, 0.0], [WATER_L, b, WATER_D], Surface::Water);
    let (a, b) = ys(TUNNEL);
    m.cuboid([TUNNEL_X.0, a, TUNNEL_H], [TUNNEL_X.1, b, 512.0], Surface::Solid);
    m.cuboid([SLICK_X.0, a, 0.0], [SLICK_X.1, b, SLICK_H], Surface::Slick);
    m.entity(Entity::new("info_player_deathmatch").at([-896.0, 0.0, 40.0]).with("angle", 0));
    m
}

/// `tm_arena`: one room for the game tests.
pub mod arena {
    /// Inside of the room.
    pub const MIN: [f64; 3] = [-1024.0, -1024.0, 0.0];
    pub const MAX: [f64; 3] = [1024.0, 1024.0, 2048.0];
    /// Lava and slime pools on the floor, 48 deep.
    pub const LAVA: ([f64; 3], [f64; 3]) = ([512.0, 512.0, 0.0], [896.0, 896.0, 48.0]);
    pub const SLIME: ([f64; 3], [f64; 3]) = ([512.0, -896.0, 0.0], [896.0, -512.0, 48.0]);
    /// Jump pad (trigger_push) and its target.
    pub const PAD: ([f64; 3], [f64; 3]) = ([-896.0, -896.0, 0.0], [-768.0, -768.0, 16.0]);
    pub const PAD_TARGET: [f64; 3] = [-832.0, -832.0, 512.0];
    /// Teleporter trigger and destination (facing +y).
    pub const TELE: ([f64; 3], [f64; 3]) = ([-896.0, 768.0, 0.0], [-768.0, 896.0, 64.0]);
    pub const TELE_DEST: [f64; 3] = [0.0, 640.0, 32.0];
    /// A `nodamage` floor pad, 8 high: landing on it never hurts.
    pub const NODAMAGE: ([f64; 3], [f64; 3]) = ([-128.0, -768.0, 0.0], [128.0, -512.0, 8.0]);
    /// Spawn points.
    pub const SPAWNS: [[f64; 3]; 4] =
        [[-256.0, -256.0, 40.0], [256.0, -256.0, 40.0], [-256.0, 256.0, 40.0], [256.0, 256.0, 40.0]];
}

/// See [`arena`].
pub fn arena() -> MapBuilder {
    use arena::*;
    let mut m = MapBuilder::new();
    m.hollow_box(MIN, MAX, 16.0);
    m.cuboid(LAVA.0, LAVA.1, Surface::Lava);
    m.cuboid(SLIME.0, SLIME.1, Surface::Slime);
    m.cuboid(NODAMAGE.0, NODAMAGE.1, Surface::NoDamage);
    m.entity(
        Entity::new("trigger_push").with("target", "pad_target").brush(Brush::cuboid(PAD.0, PAD.1, Surface::Trigger)),
    );
    m.entity(Entity::new("target_position").with("targetname", "pad_target").at(PAD_TARGET));
    m.entity(
        Entity::new("trigger_teleport")
            .with("target", "tele_dest")
            .brush(Brush::cuboid(TELE.0, TELE.1, Surface::Trigger)),
    );
    m.entity(Entity::new("misc_teleporter_dest").with("targetname", "tele_dest").with("angle", 90).at(TELE_DEST));
    for (i, s) in SPAWNS.iter().enumerate() {
        m.entity(Entity::new("info_player_deathmatch").at(*s).with("angle", 90 * i));
    }
    m
}
