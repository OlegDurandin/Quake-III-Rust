//! Ferrovane's opponents' AI data (GAME.md, step 5b): the bot files the
//! botlib reads, written for this game. The weapon and item configs
//! describe Ferrovane's weapons and pickups; each of the four drones has a
//! character (skills 1, 4 and 5; the botlib interpolates 2 and 3), weapon
//! and item weights shaped by its favourite weapon, and chat lines.
//! `scripts/bots.txt` lists the drones for `addbot`.
//!
//! The numbers the files use (weapon numbers, inventory slots, the
//! characteristics) are the engine's (the game's `ai_local`, the C
//! `inv.h` and `chars.h`); `fv_bot.h` gives them our own names. A test
//! checks them against the game's constants.

use std::fmt::Write as _;

/// A Ferrovane weapon as the bots see it.
struct Weapon {
    /// The engine's weapon number.
    number: i32,
    name: &'static str,
    /// Its symbol in `fv_bot.h` (the weapon number and the inventory slot).
    sym: &'static str,
    /// The inventory slot of the weapon and of its ammunition (0: none).
    inv: i32,
    ammo_inv: i32,
    /// The ammunition's pickup classname, if any.
    ammo: Option<&'static str>,
    model: &'static str,
    /// The projectile: speed (0: instant), damage, splash radius, gravity,
    /// pellets, horizontal spread (degrees), fuse (seconds).
    speed: f32,
    damage: i32,
    radius: f32,
    gravity: bool,
    pellets: i32,
    hspread: f32,
    fuse: f32,
    /// Time between shots, in milliseconds (`fv_refire`).
    reload: i32,
    /// The fight weight by the enemy's horizontal distance: (closer than,
    /// weight) steps and the weight beyond.
    range: &'static [(i32, f32)],
    beyond: f32,
    /// The weight of picking it up when the drone lacks it.
    pickup: f32,
}

/// The roster (GAME.md), in the engine's slots (`q3_bg::fv_items`).
const WEAPONS: [Weapon; 6] = [
    Weapon {
        number: 1,
        name: "Rivet Punch",
        sym: "PUNCH",
        inv: 4,
        ammo_inv: 0,
        ammo: None,
        model: "models/fv/weapons/rivet_punch.md3",
        speed: 0.0,
        damage: 35,
        radius: 0.0,
        gravity: false,
        pellets: 1,
        hspread: 0.0,
        fuse: 0.0,
        reload: 450,
        range: &[(72, 70.0)],
        beyond: 1.0,
        pickup: 0.0,
    },
    Weapon {
        number: 2,
        name: "Pulse Carbine",
        sym: "CARBINE",
        inv: 6,
        ammo_inv: 19,
        ammo: Some("ammo_pulse"),
        model: "models/fv/weapons/pulse_carbine.md3",
        speed: 0.0,
        damage: 10,
        radius: 0.0,
        gravity: false,
        pellets: 1,
        hspread: 0.3,
        fuse: 0.0,
        reload: 110,
        range: &[(1200, 40.0)],
        beyond: 32.0,
        pickup: 20.0,
    },
    Weapon {
        number: 3,
        name: "Scatter Coil",
        sym: "SCATTER",
        inv: 5,
        ammo_inv: 18,
        ammo: Some("ammo_scatter"),
        model: "models/fv/weapons/scatter_coil.md3",
        speed: 0.0,
        damage: 9,
        radius: 0.0,
        gravity: false,
        pellets: 9,
        hspread: 8.0,
        fuse: 0.0,
        reload: 950,
        range: &[(300, 80.0), (600, 55.0)],
        beyond: 15.0,
        pickup: 70.0,
    },
    Weapon {
        number: 4,
        name: "Slag Lobber",
        sym: "SLAG",
        inv: 7,
        ammo_inv: 20,
        ammo: Some("ammo_slag"),
        model: "models/fv/weapons/slag_lobber.md3",
        speed: 650.0,
        damage: 90,
        radius: 140.0,
        gravity: true,
        pellets: 1,
        hspread: 0.0,
        fuse: 2.5,
        reload: 700,
        range: &[(160, 20.0), (700, 75.0)],
        beyond: 30.0,
        pickup: 80.0,
    },
    Weapon {
        number: 6,
        name: "Arc Welder",
        sym: "ARC",
        inv: 9,
        ammo_inv: 22,
        ammo: Some("ammo_arc"),
        model: "models/fv/weapons/arc_welder.md3",
        speed: 0.0,
        damage: 7,
        radius: 0.0,
        gravity: false,
        pellets: 1,
        hspread: 0.0,
        fuse: 0.0,
        reload: 50,
        range: &[(380, 95.0)],
        beyond: 4.0,
        pickup: 90.0,
    },
    Weapon {
        number: 7,
        name: "Coil Lance",
        sym: "LANCE",
        inv: 10,
        ammo_inv: 24,
        ammo: Some("ammo_lance"),
        model: "models/fv/weapons/coil_lance.md3",
        speed: 0.0,
        damage: 90,
        radius: 0.0,
        gravity: false,
        pellets: 1,
        hspread: 0.0,
        fuse: 0.0,
        reload: 1400,
        range: &[(300, 60.0)],
        beyond: 90.0,
        pickup: 110.0,
    },
];

/// The weapon classnames, in [`WEAPONS`] order.
const WEAPON_CLASSES: [&str; 6] =
    ["weapon_rivet_punch", "weapon_pulse_carbine", "weapon_scatter_coil", "weapon_slag_lobber", "weapon_arc_welder", "weapon_coil_lance"];

// inventory slots that are not weapons (`inv.h`)
const INV_PLATING: i32 = 1;
const INV_COOLANT: i32 = 29;
const INV_OVERCLOCK: i32 = 37;
// the enemy's horizontal distance, kept in the inventory by the game
const ENEMY_DISTANCE: i32 = 200;

/// The pickups that are not weapons: classname, pickup name, model, the
/// respawn time (seconds), and the weight function's source.
fn pickups() -> Vec<(&'static str, &'static str, &'static str, f32)> {
    vec![
        ("item_plating_scrap", "Plating Scrap", "models/fv/items/plating_scrap.md3", 25.0),
        ("item_plating", "Plating", "models/fv/items/plating.md3", 25.0),
        ("item_plating_heavy", "Heavy Plating", "models/fv/items/plating_heavy.md3", 25.0),
        ("item_coolant_cell", "Coolant Cell", "models/fv/items/coolant_cell.md3", 35.0),
        ("item_coolant", "Coolant Canister", "models/fv/items/coolant.md3", 35.0),
        ("item_coolant_reserve", "Reserve Tank", "models/fv/items/coolant_reserve.md3", 35.0),
        ("ammo_pulse", "Pulse Cells", "models/fv/items/ammo_pulse.md3", 40.0),
        ("ammo_scatter", "Coil Charges", "models/fv/items/ammo_scatter.md3", 40.0),
        ("ammo_slag", "Slag Pellets", "models/fv/items/ammo_slag.md3", 40.0),
        ("ammo_arc", "Welding Gas", "models/fv/items/ammo_arc.md3", 40.0),
        ("ammo_lance", "Lance Slugs", "models/fv/items/ammo_lance.md3", 40.0),
        ("item_overclock", "Overclock", "models/fv/items/overclock.md3", 120.0),
    ]
}

/// `fv_bot.h`: our names for the engine's numbers.
pub fn header() -> String {
    let mut s = String::from("// Ferrovane's bot files: the engine's numbers under our names (generated by fv-content)\n\n");
    for w in &WEAPONS {
        let _ = writeln!(s, "#define WP_{}\t\t{}", w.sym, w.number);
        let _ = writeln!(s, "#define INV_{}\t\t{}", w.sym, w.inv);
        if w.ammo_inv != 0 {
            let _ = writeln!(s, "#define INV_{}_AMMO\t{}", w.sym, w.ammo_inv);
        }
    }
    let _ = writeln!(s, "#define INV_PLATING\t\t{INV_PLATING}");
    let _ = writeln!(s, "#define INV_COOLANT\t\t{INV_COOLANT}");
    let _ = writeln!(s, "#define INV_OVERCLOCK\t\t{INV_OVERCLOCK}");
    let _ = writeln!(s, "#define ENEMY_DISTANCE\t\t{ENEMY_DISTANCE}");
    s.push_str("\n#define DAMAGE_IMPACT\t\t1\n#define DAMAGE_IMPACT_SPLASH\t3\n");
    for (i, c) in CHARACTERISTICS.iter().enumerate() {
        let _ = writeln!(s, "#define C_{}\t\t{i}", c.0);
    }
    s
}

/// `weapons.c`: the weapons and their projectiles.
pub fn weapon_config() -> String {
    let mut s = String::from("// Ferrovane's weapons for the bots (generated by fv-content)\n#include \"fv_bot.h\"\n\n");
    for w in &WEAPONS {
        let proj = w.name.to_lowercase().replace(' ', "_");
        let _ = write!(
            s,
            "weaponinfo\n{{\n\tnumber\t\tWP_{sym}\n\tname\t\t\"{name}\"\n\tlevel\t\t0\n\tmodel\t\t\"{model}\"\n\tweaponindex\tWP_{sym}\n\tflags\t\t0\n\tprojectile\t\"{proj}\"\n\tnumprojectiles\t{pellets}\n\thspread\t\t{hspread:.1}\n\tvspread\t\t0\n\tspeed\t\t{speed:.0}\n\tacceleration\t0\n\textrazvelocity\t0\n\tammoamount\t{ammo}\n\tammoindex\t{ammoindex}\n\tactivate\t0\n\treload\t\t{reload}\n\tspinup\t\t0\n\tspindown\t0\n}}\n\n",
            sym = w.sym,
            name = w.name,
            model = w.model,
            pellets = w.pellets,
            hspread = w.hspread,
            speed = w.speed,
            ammo = i32::from(w.ammo_inv != 0),
            ammoindex = if w.ammo_inv != 0 { format!("INV_{}_AMMO", w.sym) } else { "0".to_owned() },
            reload = w.reload,
        );
        let kind = if w.radius > 0.0 { "DAMAGE_IMPACT_SPLASH" } else { "DAMAGE_IMPACT" };
        let _ = write!(
            s,
            "projectileinfo\n{{\n\tname\t\t\"{proj}\"\n\tmodel\t\t\"\"\n\tflags\t\t0\n\tgravity\t\t{g}\n\tdamage\t\t{damage}\n\tradius\t\t{radius:.0}\n\tvisdamage\t0\n\tdamagetype\t{kind}\n\thealthinc\t0\n\tpush\t\t0\n\tdetonation\t{fuse:.1}\n\tbounce\t\t0\n\tbouncefric\t0\n\tbouncestop\t0\n}}\n\n",
            g = i32::from(w.gravity),
            damage = w.damage,
            radius = w.radius,
            fuse = w.fuse,
        );
    }
    s
}

/// `items.c`: what the bots know of each pickup (they find the level's
/// items by classname, and an item's entity by its model).
pub fn item_config() -> String {
    let mut s = String::from("// Ferrovane's pickups for the bots (generated by fv-content)\n#include \"fv_bot.h\"\n\n");
    let mut item = |class: &str, name: &str, model: &str, respawn: f32| {
        let _ = write!(
            s,
            "iteminfo \"{class}\"\n{{\n\tname\t\t\"{name}\"\n\tmodel\t\t\"{model}\"\n\trespawntime\t{respawn:.0}\n\tmins\t\t{{-15,-15,-15}}\n\tmaxs\t\t{{15,15,15}}\n}}\n\n"
        );
    };
    for (w, class) in WEAPONS.iter().zip(WEAPON_CLASSES) {
        item(class, w.name, w.model, 5.0);
    }
    for (class, name, model, respawn) in pickups() {
        item(class, name, model, respawn);
    }
    s
}

/// A drone's personality (GAME.md): what sets it apart from the default.
pub struct Drone {
    /// The bot's name (`addbot`), its file stem and skin.
    pub name: &'static str,
    /// The favourite weapon's number; its weights are raised.
    favourite: i32,
    aggression: f32,
    selfpreservation: f32,
    camper: f32,
    jumper: f32,
    croucher: f32,
    /// Added to the attack and aim skills (−0.1..0.1).
    edge: f32,
    /// Scales the reaction time.
    reaction: f32,
}

/// The four opponents.
pub const DRONES: [Drone; 4] = [
    // cautious, keeps its distance, loves the Coil Lance
    Drone { name: "Tallow", favourite: 7, aggression: 0.3, selfpreservation: 0.8, camper: 0.4, jumper: 0.2, croucher: 0.3, edge: 0.05, reaction: 1.0 },
    // a steady all-rounder
    Drone { name: "Gauge", favourite: 2, aggression: 0.5, selfpreservation: 0.5, camper: 0.15, jumper: 0.4, croucher: 0.1, edge: 0.0, reaction: 1.0 },
    // aggressive, rushes in with the Scatter Coil
    Drone { name: "Rook", favourite: 3, aggression: 0.9, selfpreservation: 0.2, camper: 0.0, jumper: 0.5, croucher: 0.05, edge: -0.05, reaction: 0.9 },
    // erratic and fast, loves the Slag Lobber
    Drone { name: "Cinder", favourite: 4, aggression: 0.7, selfpreservation: 0.35, camper: 0.05, jumper: 0.9, croucher: 0.2, edge: 0.0, reaction: 0.8 },
];

/// A characteristic's value at skills 1, 4 and 5.
#[derive(Clone, Copy)]
enum C {
    S(&'static str),
    F(f32, f32, f32),
}

/// The characteristics in the engine's order (`chars.h`), with the
/// default drone's values.
const CHARACTERISTICS: [(&str, C); 49] = [
    ("NAME", C::S("drone")),
    ("GENDER", C::S("it")),
    ("ATTACK_SKILL", C::F(0.15, 0.6, 0.9)),
    ("WEAPONWEIGHTS", C::S("bots/drone_w.c")),
    ("VIEW_FACTOR", C::F(0.3, 0.6, 0.8)),
    ("VIEW_MAXCHANGE", C::F(90.0, 270.0, 360.0)),
    ("REACTIONTIME", C::F(2.0, 0.6, 0.3)),
    ("AIM_ACCURACY", C::F(0.2, 0.6, 0.85)),
    ("AIM_ACCURACY_CARBINE", C::F(0.2, 0.6, 0.85)),
    ("AIM_ACCURACY_SCATTER", C::F(0.25, 0.65, 0.9)),
    ("AIM_ACCURACY_UNUSED1", C::F(0.2, 0.6, 0.85)),
    ("AIM_ACCURACY_SLAG", C::F(0.2, 0.6, 0.85)),
    ("AIM_ACCURACY_ARC", C::F(0.2, 0.6, 0.85)),
    ("AIM_ACCURACY_UNUSED2", C::F(0.2, 0.6, 0.85)),
    ("AIM_ACCURACY_LANCE", C::F(0.15, 0.55, 0.85)),
    ("AIM_ACCURACY_UNUSED3", C::F(0.2, 0.6, 0.85)),
    ("AIM_SKILL", C::F(0.15, 0.6, 0.9)),
    ("AIM_SKILL_UNUSED1", C::F(0.15, 0.6, 0.9)),
    ("AIM_SKILL_SLAG", C::F(0.15, 0.6, 0.9)),
    ("AIM_SKILL_UNUSED2", C::F(0.15, 0.6, 0.9)),
    ("AIM_SKILL_UNUSED3", C::F(0.15, 0.6, 0.9)),
    ("CHAT_FILE", C::S("bots/drones_t.c")),
    ("CHAT_NAME", C::S("drone")),
    ("CHAT_CPM", C::F(400.0, 400.0, 400.0)),
    ("CHAT_INSULT", C::F(0.3, 0.3, 0.3)),
    ("CHAT_MISC", C::F(0.2, 0.2, 0.2)),
    ("CHAT_STARTENDLEVEL", C::F(0.5, 0.5, 0.5)),
    ("CHAT_ENTEREXITGAME", C::F(0.5, 0.5, 0.5)),
    ("CHAT_KILL", C::F(0.3, 0.3, 0.3)),
    ("CHAT_DEATH", C::F(0.3, 0.3, 0.3)),
    ("CHAT_ENEMYSUICIDE", C::F(0.5, 0.5, 0.5)),
    ("CHAT_HITTALKING", C::F(0.5, 0.5, 0.5)),
    ("CHAT_HITNODEATH", C::F(0.15, 0.15, 0.15)),
    ("CHAT_HITNOKILL", C::F(0.15, 0.15, 0.15)),
    ("CHAT_RANDOM", C::F(0.05, 0.05, 0.05)),
    ("CHAT_REPLY", C::F(0.0, 0.0, 0.0)),
    ("CROUCHER", C::F(0.1, 0.1, 0.1)),
    ("JUMPER", C::F(0.4, 0.4, 0.4)),
    ("WEAPONJUMPING", C::F(0.0, 0.3, 0.5)),
    ("GRAPPLE_USER", C::F(0.0, 0.0, 0.0)),
    ("ITEMWEIGHTS", C::S("bots/drone_i.c")),
    ("AGGRESSION", C::F(0.5, 0.5, 0.5)),
    ("SELFPRESERVATION", C::F(0.5, 0.5, 0.5)),
    ("VENGEFULNESS", C::F(0.5, 0.5, 0.5)),
    ("CAMPER", C::F(0.1, 0.1, 0.1)),
    ("EASY_FRAGGER", C::F(0.5, 0.5, 0.5)),
    ("ALERTNESS", C::F(0.3, 0.6, 0.8)),
    ("FIRETHROTTLE", C::F(0.6, 0.8, 0.9)),
    ("WALKER", C::F(0.05, 0.05, 0.05)),
];

/// The skills written; the botlib interpolates the others.
const SKILLS: [usize; 3] = [1, 4, 5];

/// A characteristic's value in a written file.
enum Val {
    S(String),
    F([f32; 3]),
}

impl From<C> for Val {
    fn from(c: C) -> Val {
        match c {
            C::S(t) => Val::S(t.to_owned()),
            C::F(a, b, d) => Val::F([a, b, d]),
        }
    }
}

/// A character file from the characteristics `c`.
fn character_file(title: &str, c: &[(&str, Val)]) -> String {
    let mut s = format!("// {title} (generated by fv-content)\n#include \"fv_bot.h\"\n\n");
    for (k, skill) in SKILLS.iter().enumerate() {
        let _ = writeln!(s, "skill {skill}\n{{");
        for (name, v) in c {
            match v {
                Val::S(t) => {
                    let _ = writeln!(s, "\tC_{name}\t\t\"{t}\"");
                }
                Val::F(v) => {
                    let _ = writeln!(s, "\tC_{name}\t\t{:.3}", v[k]);
                }
            }
        }
        s.push_str("}\n\n");
    }
    s
}

/// `bots/default_c.c` (every characteristic; the botlib fills a drone's
/// missing ones from it) and the default drone's.
pub fn default_character() -> String {
    let c: Vec<(&str, Val)> = CHARACTERISTICS.iter().map(|&(n, v)| (n, v.into())).collect();
    character_file("the default drone: every characteristic", &c)
}

impl Drone {
    fn stem(&self) -> String {
        self.name.to_lowercase()
    }

    /// `bots/<name>_c.c`: only what differs from the default.
    pub fn character(&self) -> String {
        let stem = self.stem();
        let base = |n: &str| match CHARACTERISTICS.iter().find(|c| c.0 == n).unwrap().1 {
            C::F(a, b, c) => [a, b, c],
            C::S(_) => unreachable!("{n} is a string"),
        };
        let shift = |n: &'static str, d: f32| (n, Val::F(base(n).map(|v| (v + d).clamp(0.0, 1.0))));
        let flat = |n: &'static str, v: f32| (n, Val::F([v; 3]));
        let mut c = vec![
            ("NAME", Val::S(self.name.to_owned())),
            ("WEAPONWEIGHTS", Val::S(format!("bots/{stem}_w.c"))),
            ("ITEMWEIGHTS", Val::S(format!("bots/{stem}_i.c"))),
            ("CHAT_NAME", Val::S(stem.clone())),
            shift("ATTACK_SKILL", self.edge),
            shift("AIM_SKILL", self.edge),
            shift("AIM_ACCURACY", self.edge),
            flat("AGGRESSION", self.aggression),
            flat("SELFPRESERVATION", self.selfpreservation),
            flat("CAMPER", self.camper),
            flat("JUMPER", self.jumper),
            flat("CROUCHER", self.croucher),
        ];
        c.push(("REACTIONTIME", Val::F(base("REACTIONTIME").map(|v| v * self.reaction))));
        // the favourite weapon is aimed better
        let fav = match self.favourite {
            2 => Some("AIM_ACCURACY_CARBINE"),
            3 => Some("AIM_ACCURACY_SCATTER"),
            4 => Some("AIM_ACCURACY_SLAG"),
            6 => Some("AIM_ACCURACY_ARC"),
            7 => Some("AIM_ACCURACY_LANCE"),
            _ => None,
        };
        if let Some(f) = fav {
            c.push(shift(f, 0.1));
        }
        character_file(&format!("{}, a Ferrovane drone", self.name), &c)
    }

    /// `bots/<name>_w.c`: the fight weights; the favourite's are raised.
    pub fn weapon_weights(&self) -> String {
        weapon_weights(self.name, self.favourite)
    }

    /// `bots/<name>_i.c`: the item weights; the favourite is sought more.
    pub fn item_weights(&self) -> String {
        item_weights(self.name, self.favourite)
    }
}

/// A `switch` over `index` with `(below, weight)` cases and a default.
fn switch(index: &str, cases: &[(i32, String)], default: String, indent: usize) -> String {
    let t = "\t".repeat(indent);
    let mut s = format!("switch({index})\n{t}{{\n");
    for (v, body) in cases {
        let _ = writeln!(s, "{t}\tcase {v}: {body}");
    }
    let _ = writeln!(s, "{t}\tdefault: {default}");
    let _ = write!(s, "{t}}}");
    s
}

fn ret(w: f32) -> String {
    format!("return {w:.0};")
}

fn block(inner: String) -> String {
    format!("{{ {inner} }}")
}

fn weapon_weights(title: &str, favourite: i32) -> String {
    let mut s = format!("// {title}: weapon weights (generated by fv-content)\n#include \"fv_bot.h\"\n\n");
    for w in &WEAPONS {
        let k = if w.number == favourite { 1.3 } else { 1.0 };
        let cases: Vec<(i32, String)> = w.range.iter().map(|&(d, v)| (d, ret(v * k))).collect();
        let by_range = switch("ENEMY_DISTANCE", &cases, ret(w.beyond * k), 3);
        let armed = if w.ammo_inv != 0 {
            block(switch(&format!("INV_{}_AMMO", w.sym), &[(1, ret(0.0))], block(by_range), 2))
        } else {
            block(by_range)
        };
        let body = switch(&format!("INV_{}", w.sym), &[(1, ret(0.0))], armed, 1);
        let _ = write!(s, "weight \"{}\"\n{{\n\t{body}\n}}\n\n", w.name);
    }
    s
}

fn item_weights(title: &str, favourite: i32) -> String {
    let mut s = format!("// {title}: item weights (generated by fv-content)\n#include \"fv_bot.h\"\n\n");
    let mut weight = |class: &str, body: String| {
        let _ = write!(s, "weight \"{class}\"\n{{\n\t{body}\n}}\n\n");
    };
    for (w, class) in WEAPONS.iter().zip(WEAPON_CLASSES) {
        let k = if w.number == favourite { 1.5 } else { 1.0 };
        // a weapon it has still gives ammunition
        let have = if w.ammo_inv != 0 {
            block(switch(&format!("INV_{}_AMMO", w.sym), &[(10, ret(20.0))], ret(4.0), 2))
        } else {
            ret(0.0)
        };
        weight(class, switch(&format!("INV_{}", w.sym), &[(1, ret(w.pickup * k))], have, 1));
        if let Some(ammo) = w.ammo {
            let k = if w.number == favourite { 1.4 } else { 1.0 };
            let need = block(switch(&format!("INV_{}_AMMO", w.sym), &[(10, ret(40.0 * k)), (40, ret(18.0 * k))], ret(3.0), 2));
            weight(ammo, switch(&format!("INV_{}", w.sym), &[(1, ret(4.0))], need, 1));
        }
    }
    let plating = |steps: [f32; 4]| {
        switch("INV_PLATING", &[(50, ret(steps[0])), (100, ret(steps[1])), (150, ret(steps[2]))], ret(steps[3]), 1)
    };
    weight("item_plating_scrap", plating([20.0, 14.0, 8.0, 2.0]));
    weight("item_plating", plating([90.0, 60.0, 30.0, 6.0]));
    weight("item_plating_heavy", plating([150.0, 110.0, 70.0, 25.0]));
    weight("item_coolant_cell", switch("INV_COOLANT", &[(50, ret(35.0)), (100, ret(12.0))], ret(0.0), 1));
    weight("item_coolant", switch("INV_COOLANT", &[(40, ret(120.0)), (75, ret(70.0)), (100, ret(30.0))], ret(0.0), 1));
    weight(
        "item_coolant_reserve",
        switch("INV_COOLANT", &[(50, ret(200.0)), (100, ret(140.0)), (150, ret(80.0))], ret(30.0), 1),
    );
    weight("item_overclock", switch("INV_OVERCLOCK", &[(1, ret(130.0))], ret(0.0), 1));
    s
}

/// `bots/drone_w.c` and `bots/drone_i.c`: the default drone's weights.
pub fn default_weights() -> (String, String) {
    (weapon_weights("the default drone", 0), item_weights("the default drone", 0))
}

/// A chat line: strings, and [`NAME`] where the game puts a name (the
/// victim's or the killer's).
type Line = &'static [&'static str];

/// The name variable in a [`Line`] (written as `0`).
const NAME: &str = "\u{1}name";

/// The lines every drone may say, by chat type.
const SHARED: Chat = &[
    ("game_enter", &[&["Unit online."], &["Calibration complete. Joining the trial."]]),
    ("level_start", &[&["Pour Hall. Furnace at temperature."], &["Trial begins."]]),
    ("level_end_victory", &[&["Trial won. Logging the result."], &["Best score in the hall."]]),
    ("level_end_lose", &[&["Trial lost. Recalibrating."], &["Noted. Next trial."]]),
    ("level_end", &[&["Trial over."]]),
    ("death_lava", &[&["Thermal limit exceeded."], &["Fell in the slag. Embarrassing."]]),
    ("death_cratered", &[&["Leg servos failed on landing."]]),
    ("death_telefrag", &[&["Spawn point occupied."]]),
    ("death_suicide", &[&["Own goal. Logging it."]]),
    ("enemy_suicide", &[&["Sloppy."], &["That one counts against you."]]),
    ("hit_talking", &[&["Rude."], &["I was typing."]]),
    ("hit_nodeath", &[&["Plating holds."], &["Barely a scratch."]]),
    ("hit_nokill", &[&["Still standing, ", NAME, "?"]]),
    ("kill_insult", &[&["Scrap."]]),
    ("death_insult", &[&["Noted, ", NAME, "."]]),
    ("random_misc", &[&["The furnace never cools."], &["Who maintains the maintainers?"]]),
    ("random_insult", &[&["Your servos squeak."]]),
];

/// Each drone's own lines; the shared ones fill the other types.
/// A chat's lines by type.
type Chat = &'static [(&'static str, &'static [Line])];

const OWN: [(&str, Chat); 5] = [
    ("drone", &[]),
    (
        "tallow",
        &[
            ("kill_insult", &[&["Measured twice, shot once."], &["Too slow, ", NAME, "."]]),
            ("kill_rail", &[&["Through and through."]]),
            ("death_insult", &[&["A lucky shot, ", NAME, "."]]),
            ("death_praise", &[&["Clean work, ", NAME, "."]]),
            ("kill_praise", &[&["You held out well."]]),
        ],
    ),
    (
        "gauge",
        &[
            ("kill_insult", &[&["Within tolerance."], &["Out of spec, ", NAME, "."]]),
            ("death_insult", &[&["Recalibrating for you, ", NAME, "."]]),
            ("death_praise", &[&["Good reading, ", NAME, "."]]),
            ("kill_praise", &[&["Steady hands. Not steady enough."]]),
        ],
    ),
    (
        "rook",
        &[
            ("kill_insult", &[&["Up close and scrap."], &["Next!"], &["Too close for comfort, ", NAME, "?"]]),
            ("kill_gauntlet", &[&["Riveted."]]),
            ("death_insult", &[&["Back in four seconds, ", NAME, "."]]),
            ("death_praise", &[&["Hah. Fair."]]),
            ("kill_praise", &[&["You hit hard."]]),
        ],
    ),
    (
        "cinder",
        &[
            ("kill_insult", &[&["Hot delivery!"], &["Melted, ", NAME, "!"]]),
            ("death_insult", &[&["Burn later, ", NAME, "!"]]),
            ("death_lava", &[&["Back to the melt!"]]),
            ("death_praise", &[&["Whoa. Nice."]]),
            ("kill_praise", &[&["Fun! Again!"]]),
        ],
    ),
];

/// `bots/drones_t.c`: what the drones say, one chat per drone and the
/// default drone's.
pub fn chat_file() -> String {
    let mut s = String::from("// What the Ferrovane drones say (generated by fv-content)\n\n");
    for (name, own) in OWN {
        let _ = writeln!(s, "chat \"{name}\"\n{{");
        let mut types: Vec<(&str, &[Line])> = own.to_vec();
        for &(t, l) in SHARED {
            if !types.iter().any(|(u, _)| *u == t) {
                types.push((t, l));
            }
        }
        for (t, lines) in types {
            let _ = writeln!(s, "\ttype \"{t}\"\n\t{{");
            for line in lines {
                let parts: Vec<String> =
                    line.iter().map(|p| if *p == NAME { "0".to_owned() } else { format!("\"{p}\"") }).collect();
                let _ = writeln!(s, "\t\t{};", parts.join(", "));
            }
            s.push_str("\t}\n");
        }
        s.push_str("}\n\n");
    }
    s
}

/// `scripts/bots.txt`: the drones `addbot` knows.
pub fn bots_txt() -> String {
    let mut s = String::from("// Ferrovane's drones (generated by fv-content)\n");
    for d in &DRONES {
        let stem = d.stem();
        let _ = write!(s, "{{\nname\t\t{n}\nfunname\t\t{n}\nmodel\t\tdrone/{stem}\naifile\t\tbots/{stem}_c.c\n}}\n", n = d.name);
    }
    s
}

/// Every file, as (path under the game directory, text).
pub fn files() -> Vec<(String, String)> {
    let (w, i) = default_weights();
    let mut v = vec![
        ("botfiles/fv_bot.h".to_owned(), header()),
        ("botfiles/weapons.c".to_owned(), weapon_config()),
        ("botfiles/items.c".to_owned(), item_config()),
        ("botfiles/bots/default_c.c".to_owned(), default_character()),
        ("botfiles/bots/drone_w.c".to_owned(), w),
        ("botfiles/bots/drone_i.c".to_owned(), i),
        ("botfiles/bots/drones_t.c".to_owned(), chat_file()),
        // the chat AI's other files: no synonyms, random strings, match
        // templates or replies yet
        ("botfiles/syn.c".to_owned(), "// no synonyms\n".to_owned()),
        ("botfiles/rnd.c".to_owned(), "// no random strings\n".to_owned()),
        ("botfiles/match.c".to_owned(), "// no match templates\n".to_owned()),
        ("botfiles/rchat.c".to_owned(), "// no reply chats\n".to_owned()),
        ("scripts/bots.txt".to_owned(), bots_txt()),
    ];
    for d in &DRONES {
        let stem = d.stem();
        v.push((format!("botfiles/bots/{stem}_c.c"), d.character()));
        v.push((format!("botfiles/bots/{stem}_w.c"), d.weapon_weights()));
        v.push((format!("botfiles/bots/{stem}_i.c"), d.item_weights()));
    }
    v
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use q3_botlib::{BLERR_NOERROR, BotImport, Botlib, BspTrace};
    use q3_shared::math::Vec3;

    use super::*;

    /// The bot files in memory.
    struct Files(HashMap<String, Vec<u8>>);

    impl BotImport for Files {
        fn trace(&mut self, _: Vec3, _: Vec3, _: Vec3, _: Vec3, _: i32, _: i32) -> BspTrace {
            BspTrace::default()
        }
        fn entity_trace(&mut self, _: Vec3, _: Vec3, _: Vec3, _: Vec3, _: i32, _: i32) -> BspTrace {
            BspTrace::default()
        }
        fn point_contents(&mut self, _: Vec3) -> i32 {
            0
        }
        fn in_pvs(&mut self, _: Vec3, _: Vec3) -> bool {
            false
        }
        fn bsp_entity_data(&mut self) -> String {
            String::new()
        }
        fn bsp_model_mins_maxs_origin(&mut self, _: i32, _: Vec3) -> (Vec3, Vec3, Vec3) {
            (Vec3::default(), Vec3::default(), Vec3::default())
        }
        fn bot_client_command(&mut self, _: i32, _: &str) {}
        fn read_file(&mut self, qpath: &str) -> Option<Vec<u8>> {
            self.0.get(qpath).cloned()
        }
        fn write_file(&mut self, _: &str, _: &[u8]) -> bool {
            false
        }
    }

    /// The botlib reads every file without a warning or an error: the
    /// weapon and item configs, and each drone's character at every skill,
    /// its weights and its chat. Then the fight weights pick the expected
    /// weapon by distance.
    #[test]
    fn the_botlib_reads_every_file() {
        let printed = Arc::new(Mutex::new(String::new()));
        let sink = printed.clone();
        let old = q3_shared::print::set_sink(Some(Box::new(move |t: &str| sink.lock().unwrap().push_str(t))));
        let mut imp = Files(files().into_iter().map(|(p, t)| (p, t.into_bytes())).collect());
        let mut lib = Botlib::default();
        let setup = lib.lib_setup(&mut imp);
        assert_eq!(setup, BLERR_NOERROR, "{}", printed.lock().unwrap());
        let mut weapon_states = Vec::new();
        for d in &DRONES {
            let stem = d.stem();
            for skill in 1..=5 {
                assert_ne!(lib.bot_load_character(&mut imp, &format!("bots/{stem}_c.c"), skill as f32), 0, "{stem} {skill}");
            }
            let ws = lib.bot_alloc_weapon_state();
            assert_eq!(lib.bot_load_weapon_weights(&mut imp, ws, &format!("bots/{stem}_w.c")), BLERR_NOERROR);
            weapon_states.push(ws);
            let gs = lib.bot_alloc_goal_state(1);
            assert_eq!(lib.bot_load_item_weights(&mut imp, gs, &format!("bots/{stem}_i.c")), BLERR_NOERROR);
            let cs = lib.bot_alloc_chat_state();
            assert_eq!(lib.bot_load_chat_file(&mut imp, cs, "bots/drones_t.c", &stem), BLERR_NOERROR);
        }
        q3_shared::print::set_sink(old);
        let printed = printed.lock().unwrap().clone();
        assert!(!printed.contains("Error") && !printed.contains("Warning") && !printed.contains("Fatal"), "{printed}");

        // Gauge with every weapon and ammunition: the Arc Welder up close,
        // the Coil Lance far away
        let mut inv = vec![0; 256];
        for w in &WEAPONS {
            inv[w.inv as usize] = 1;
            inv[w.ammo_inv as usize] = 50;
        }
        inv[0] = 0;
        let ws = weapon_states[1];
        inv[ENEMY_DISTANCE as usize] = 200;
        assert_eq!(lib.bot_choose_best_fight_weapon(ws, &inv), 6);
        inv[ENEMY_DISTANCE as usize] = 1500;
        assert_eq!(lib.bot_choose_best_fight_weapon(ws, &inv), 7);
        // with the carbine and the punch only, the punch at arm's length
        let mut inv = vec![0; 256];
        inv[4] = 1;
        inv[6] = 1;
        inv[19] = 50;
        inv[ENEMY_DISTANCE as usize] = 40;
        assert_eq!(lib.bot_choose_best_fight_weapon(ws, &inv), 1);
        inv[ENEMY_DISTANCE as usize] = 400;
        assert_eq!(lib.bot_choose_best_fight_weapon(ws, &inv), 2);
    }

    /// The numbers in `fv_bot.h` are the engine's.
    #[test]
    fn the_numbers_are_the_engines() {
        use q3_game::ai_local as ai;
        let bg = [q3_bg::WP_GAUNTLET, q3_bg::WP_MACHINEGUN, q3_bg::WP_SHOTGUN, q3_bg::WP_GRENADE_LAUNCHER, q3_bg::WP_LIGHTNING, q3_bg::WP_RAILGUN];
        assert_eq!(WEAPONS.map(|w| w.number), bg);
        assert_eq!(bg, q3_bg::fv_items::FV_WEAPONS);
        let inv = [ai::INVENTORY_GAUNTLET, ai::INVENTORY_MACHINEGUN, ai::INVENTORY_SHOTGUN, ai::INVENTORY_GRENADELAUNCHER, ai::INVENTORY_LIGHTNING, ai::INVENTORY_RAILGUN];
        assert_eq!(WEAPONS.map(|w| w.inv as usize), inv);
        let ammo = [0, ai::INVENTORY_BULLETS, ai::INVENTORY_SHELLS, ai::INVENTORY_GRENADES, ai::INVENTORY_LIGHTNINGAMMO, ai::INVENTORY_SLUGS];
        assert_eq!(WEAPONS.map(|w| w.ammo_inv as usize), ammo);
        assert_eq!(INV_PLATING as usize, ai::INVENTORY_ARMOR);
        assert_eq!(INV_COOLANT as usize, ai::INVENTORY_HEALTH);
        assert_eq!(INV_OVERCLOCK as usize, ai::INVENTORY_HASTE);
        assert_eq!(ENEMY_DISTANCE as usize, ai::ENEMY_HORIZONTAL_DIST);
        let pos = |n: &str| CHARACTERISTICS.iter().position(|c| c.0 == n).unwrap() as i32;
        assert_eq!(pos("NAME"), ai::CHARACTERISTIC_NAME);
        assert_eq!(pos("AIM_ACCURACY_LANCE"), ai::CHARACTERISTIC_AIM_ACCURACY_RAILGUN);
        assert_eq!(pos("AIM_SKILL_SLAG"), ai::CHARACTERISTIC_AIM_SKILL_GRENADELAUNCHER);
        assert_eq!(pos("CHAT_FILE"), ai::CHARACTERISTIC_CHAT_FILE);
        assert_eq!(pos("ITEMWEIGHTS"), ai::CHARACTERISTIC_ITEMWEIGHTS);
        assert_eq!(pos("FIRETHROTTLE"), ai::CHARACTERISTIC_FIRETHROTTLE);
        assert_eq!(pos("WALKER"), ai::CHARACTERISTIC_WALKER);
        // the items the bots know are Ferrovane's, with its models
        let config = item_config();
        for it in q3_bg::fv_items::FV_ITEMLIST.iter().filter_map(|i| i.classname.map(|c| (c, i))) {
            let (class, item) = it;
            assert!(config.contains(&format!("iteminfo \"{class}\"")), "{class}");
            assert!(config.contains(&format!("model\t\t\"{}\"", item.world_model[0].unwrap())), "{class}");
            assert!(config.contains(&format!("name\t\t\"{}\"", item.pickup_name.unwrap())), "{class}");
        }
    }
}
