//! Ferrovane's items (GAME.md, stage 5): the list [`crate::items::item_list`]
//! gives when the Ferrovane profile runs. Our own names, models, icons,
//! sounds and amounts; the data files are made by `fv-content`.
//!
//! Weapons use the engine's weapon numbers, whose code paths they share:
//! Rivet Punch 1, Pulse Carbine 2, Scatter Coil 3, Slag Lobber 4, Arc
//! Welder 6 and Coil Lance 7. Numbers 5, 8 and 9 are unused.

use crate::items::GItem;
use crate::*;
use q3_shared::math::{Vec3, perpendicular_vector, q_crandom};

/// The weapons in the order the player sees them (keys 1..6).
pub const FV_WEAPONS: [i32; 6] = [WP_GAUNTLET, WP_MACHINEGUN, WP_SHOTGUN, WP_GRENADE_LAUNCHER, WP_LIGHTNING, WP_RAILGUN];

#[allow(clippy::too_many_arguments)]
const fn item(
    classname: &'static str,
    sound: &'static str,
    model: &'static str,
    icon: &'static str,
    name: &'static str,
    quantity: i32,
    gi_type: i32,
    gi_tag: i32,
) -> GItem {
    GItem {
        classname: Some(classname),
        pickup_sound: Some(sound),
        world_model: [Some(model), None, None, None],
        icon: Some(icon),
        pickup_name: Some(name),
        quantity,
        gi_type,
        gi_tag,
        precaches: "",
        sounds: "",
    }
}

#[rustfmt::skip]
pub static FV_ITEMLIST: [GItem; 20] = [
    GItem::NULL,
    // plating: armour
    item("item_plating_scrap", "sound/fv/items/plating.wav", "models/fv/items/plating_scrap.md3", "icons/fv/plating_scrap", "Plating Scrap", 5, IT_ARMOR, 0),
    item("item_plating", "sound/fv/items/plating.wav", "models/fv/items/plating.md3", "icons/fv/plating", "Plating", 50, IT_ARMOR, 0),
    item("item_plating_heavy", "sound/fv/items/plating_heavy.wav", "models/fv/items/plating_heavy.md3", "icons/fv/plating_heavy", "Heavy Plating", 100, IT_ARMOR, 0),
    // coolant: health (the 100 one may go over the maximum)
    item("item_coolant_cell", "sound/fv/items/coolant.wav", "models/fv/items/coolant_cell.md3", "icons/fv/coolant_cell", "Coolant Cell", 10, IT_HEALTH, 0),
    item("item_coolant", "sound/fv/items/coolant.wav", "models/fv/items/coolant.md3", "icons/fv/coolant", "Coolant Canister", 25, IT_HEALTH, 0),
    item("item_coolant_reserve", "sound/fv/items/coolant_reserve.wav", "models/fv/items/coolant_reserve.md3", "icons/fv/coolant_reserve", "Reserve Tank", 100, IT_HEALTH, 0),
    // weapons
    item("weapon_rivet_punch", "sound/fv/items/weapon.wav", "models/fv/weapons/rivet_punch.md3", "icons/fv/rivet_punch", "Rivet Punch", 0, IT_WEAPON, WP_GAUNTLET),
    item("weapon_pulse_carbine", "sound/fv/items/weapon.wav", "models/fv/weapons/pulse_carbine.md3", "icons/fv/pulse_carbine", "Pulse Carbine", 40, IT_WEAPON, WP_MACHINEGUN),
    item("weapon_scatter_coil", "sound/fv/items/weapon.wav", "models/fv/weapons/scatter_coil.md3", "icons/fv/scatter_coil", "Scatter Coil", 10, IT_WEAPON, WP_SHOTGUN),
    item("weapon_slag_lobber", "sound/fv/items/weapon.wav", "models/fv/weapons/slag_lobber.md3", "icons/fv/slag_lobber", "Slag Lobber", 8, IT_WEAPON, WP_GRENADE_LAUNCHER),
    item("weapon_arc_welder", "sound/fv/items/weapon.wav", "models/fv/weapons/arc_welder.md3", "icons/fv/arc_welder", "Arc Welder", 80, IT_WEAPON, WP_LIGHTNING),
    item("weapon_coil_lance", "sound/fv/items/weapon.wav", "models/fv/weapons/coil_lance.md3", "icons/fv/coil_lance", "Coil Lance", 8, IT_WEAPON, WP_RAILGUN),
    // ammunition
    item("ammo_pulse", "sound/fv/items/ammo.wav", "models/fv/items/ammo_pulse.md3", "icons/fv/ammo_pulse", "Pulse Cells", 50, IT_AMMO, WP_MACHINEGUN),
    item("ammo_scatter", "sound/fv/items/ammo.wav", "models/fv/items/ammo_scatter.md3", "icons/fv/ammo_scatter", "Coil Charges", 10, IT_AMMO, WP_SHOTGUN),
    item("ammo_slag", "sound/fv/items/ammo.wav", "models/fv/items/ammo_slag.md3", "icons/fv/ammo_slag", "Slag Pellets", 6, IT_AMMO, WP_GRENADE_LAUNCHER),
    item("ammo_arc", "sound/fv/items/ammo.wav", "models/fv/items/ammo_arc.md3", "icons/fv/ammo_arc", "Welding Gas", 60, IT_AMMO, WP_LIGHTNING),
    item("ammo_lance", "sound/fv/items/ammo.wav", "models/fv/items/ammo_lance.md3", "icons/fv/ammo_lance", "Lance Slugs", 6, IT_AMMO, WP_RAILGUN),
    // the one power-up: faster movement and firing (the haste power-up)
    item("item_overclock", "sound/fv/items/overclock.wav", "models/fv/items/overclock.md3", "icons/fv/overclock", "Overclock", 30, IT_POWERUP, PW_HASTE),
    // end of list marker
    GItem::NULL,
];

/// The time between shots of `weapon`, in milliseconds (`PM_Weapon`'s
/// `addTime` for the Ferrovane weapons).
pub fn fv_refire(weapon: i32) -> i32 {
    match weapon {
        WP_GAUNTLET => 450,          // Rivet Punch
        WP_MACHINEGUN => 110,        // Pulse Carbine
        WP_SHOTGUN => 950,           // Scatter Coil
        WP_GRENADE_LAUNCHER => 700,  // Slag Lobber
        WP_LIGHTNING => 50,          // Arc Welder
        WP_RAILGUN => 1400,          // Coil Lance
        _ => 400,
    }
}

/// The Arc Welder's reach: a short beam.
pub const FV_ARC_RANGE: i32 = 400;
/// The Arc Welder's damage a 50 ms shot.
pub const FV_ARC_DAMAGE: i32 = 7;
/// The Rivet Punch's reach and damage; it also throws the target back.
pub const FV_PUNCH_RANGE: f32 = 44.0;
pub const FV_PUNCH_DAMAGE: i32 = 35;
pub const FV_PUNCH_KNOCK: f32 = 420.0;
/// The Pulse Carbine: nearly no spread, light damage.
pub const FV_CARBINE_SPREAD: f32 = 40.0;
pub const FV_CARBINE_DAMAGE: i32 = 10;
/// The Coil Lance's damage to each drone it passes through.
pub const FV_LANCE_DAMAGE: i32 = 90;
/// The Scatter Coil's pellets and their damage.
pub const FV_SCATTER_PELLETS: usize = 9;
pub const FV_SCATTER_DAMAGE: i32 = 9;
/// Half the fan's width and the jitter, in the units of the shotgun spread
/// (a sideways offset at 8192 × 16 units).
const FV_SCATTER_FAN: f32 = 1100.0 * 16.0;
const FV_SCATTER_JITTER: f32 = 90.0 * 16.0;

/// The end points of the Scatter Coil's pellets fired from `origin` along
/// `origin2` (the snapped forward vector the blast event carries): a flat
/// fan, level with the horizon, with a little jitter from `seed`. The
/// game traces them and the cgame draws their impacts, so both call this.
pub fn fv_scatter_ends(origin: Vec3, origin2: Vec3, seed: i32) -> [Vec3; FV_SCATTER_PELLETS] {
    let (forward, _) = origin2.normalized();
    let mut right = forward.cross(Vec3::new(0.0, 0.0, 1.0));
    if right.length() < 0.01 {
        right = perpendicular_vector(forward);
    }
    let (right, _) = right.normalized();
    let up = right.cross(forward);
    let mut seed = seed;
    std::array::from_fn(|i| {
        let t = i as f32 / (FV_SCATTER_PELLETS - 1) as f32 * 2.0 - 1.0;
        let r = t * FV_SCATTER_FAN + q_crandom(&mut seed) * FV_SCATTER_JITTER;
        let u = q_crandom(&mut seed) * FV_SCATTER_JITTER;
        origin.ma(8192.0 * 16.0, forward).ma(r, right).ma(u, up)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_is_framed_by_null_and_names_are_unique() {
        assert_eq!(FV_ITEMLIST[0], GItem::NULL);
        assert_eq!(FV_ITEMLIST[FV_ITEMLIST.len() - 1], GItem::NULL);
        let real = &FV_ITEMLIST[1..FV_ITEMLIST.len() - 1];
        assert!(real.iter().all(|i| i.classname.is_some()));
        for (n, a) in real.iter().enumerate() {
            for b in &real[n + 1..] {
                assert_ne!(a.classname, b.classname);
                assert_ne!(a.pickup_name, b.pickup_name);
            }
        }
        const { assert!(FV_ITEMLIST.len() - 1 <= MAX_ITEMS) };
    }

    #[test]
    fn every_weapon_has_an_item_and_every_ammo_a_weapon() {
        for wp in FV_WEAPONS {
            assert!(FV_ITEMLIST.iter().any(|i| i.gi_type == IT_WEAPON && i.gi_tag == wp), "weapon {wp}");
        }
        for ammo in FV_ITEMLIST.iter().filter(|i| i.gi_type == IT_AMMO) {
            assert!(FV_WEAPONS.contains(&ammo.gi_tag), "{:?}", ammo.classname);
        }
    }

    #[test]
    fn scatter_fan_is_flat_and_wide() {
        let origin = Vec3::new(0.0, 0.0, 64.0);
        let ends = fv_scatter_ends(origin, Vec3::new(4096.0, 0.0, 0.0), 77);
        // level with the horizon: far wider than tall
        let ys: Vec<f32> = ends.iter().map(|e| e[1]).collect();
        let zs: Vec<f32> = ends.iter().map(|e| e[2] - origin[2]).collect();
        let width = ys.iter().cloned().fold(f32::MIN, f32::max) - ys.iter().cloned().fold(f32::MAX, f32::min);
        let height = zs.iter().cloned().fold(f32::MIN, f32::max) - zs.iter().cloned().fold(f32::MAX, f32::min);
        assert!(width > height * 5.0, "{width} {height}");
        // the same seed, the same fan (game and cgame agree)
        assert_eq!(ends, fv_scatter_ends(origin, Vec3::new(4096.0, 0.0, 0.0), 77));
        // looking straight up still gives a fan
        let up = fv_scatter_ends(origin, Vec3::new(0.0, 0.0, 4096.0), 3);
        assert!(up.iter().all(|e| (0..3).all(|k| e[k].is_finite())));
    }

    #[test]
    fn refire_times_differ_by_weapon() {
        assert_eq!(fv_refire(WP_LIGHTNING), 50);
        assert!(fv_refire(WP_RAILGUN) > fv_refire(WP_SHOTGUN));
    }

    #[test]
    fn nothing_points_into_another_games_data() {
        for i in &FV_ITEMLIST[1..FV_ITEMLIST.len() - 1] {
            for path in [i.pickup_sound, i.world_model[0], i.icon].into_iter().flatten() {
                assert!(path.contains("/fv/"), "{path}");
            }
        }
    }
}
