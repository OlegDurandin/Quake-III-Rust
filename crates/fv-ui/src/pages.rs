//! The pages of Ferrovane's menus: their rows, the settings the rows
//! change, and the commands that start a trial.

use q3_ui::UiImport;

use crate::keys::K_LAST_KEY;

/// A page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// The main menu.
    Main,
    /// Setting up a trial: arena, opponents, skill, limit.
    Trial,
    /// Video, sound and mouse.
    Settings,
    /// Key bindings.
    Controls,
    /// Over a running trial.
    InGame,
}

impl Page {
    /// The line under the title.
    pub fn subtitle(self) -> &'static str {
        match self {
            Page::Main => "the foundry trials",
            Page::Trial => "set up a trial",
            Page::Settings => "settings",
            Page::Controls => "controls",
            Page::InGame => "trial paused",
        }
    }

    /// The help line at the bottom.
    pub fn hint(self, binding: bool) -> Option<&'static str> {
        Some(match self {
            Page::Controls if binding => "press the new key  -  esc cancels  -  backspace clears",
            Page::Controls => "enter rebinds  -  esc goes back",
            Page::Trial | Page::Settings => "left and right change  -  esc goes back",
            Page::Main | Page::InGame => return None,
        })
    }
}

/// A value the menus change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Arena,
    Opponents,
    Skill,
    FragLimit,
    Quality,
    Sensitivity,
    FieldOfView,
    Volume,
    MusicVolume,
    InvertMouse,
    ShowFps,
    Fullscreen,
}

/// What a row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// A label; it can't be selected.
    None,
    Open(Page),
    Back,
    /// Closes the in-game menu.
    Resume,
    /// Changes a setting (left and right).
    Cycle(Setting),
    /// Rebinds the keys of a command.
    Bind(String),
    /// Starts the trial set up.
    Begin,
    /// Runs a console command.
    Command(&'static str),
}

/// A row of a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: String,
    pub value: String,
    pub action: Action,
}

fn row(label: &str, action: Action) -> Row {
    Row { label: label.to_owned(), value: String::new(), action }
}

fn value_row(label: &str, value: String, setting: Setting) -> Row {
    Row { label: label.to_owned(), value, action: Action::Cycle(setting) }
}

/// The drones the player can face (bot names, GAME.md).
pub const OPPONENTS: [&str; 4] = ["Tallow", "Gauge", "Rook", "Cinder"];

/// The skill levels, 1..5 (`g_spSkill`, the bots' skill).
pub const SKILLS: [&str; 5] = ["Apprentice", "Journeyman", "Foreman", "Overseer", "Furnace"];

/// The frag limits offered.
pub const FRAG_LIMITS: [i32; 6] = [5, 10, 15, 20, 25, 30];

/// The quality levels (`r_quality` 0..3).
pub const QUALITIES: [&str; 4] = ["Low", "Medium", "High", "Ultra"];

/// The trial being set up.
#[derive(Debug, Clone, PartialEq)]
pub struct MatchSetup {
    /// The arenas found (`maps/*.bsp`), and the one chosen.
    pub arenas: Vec<String>,
    pub arena: usize,
    /// How many drones, 1..=4.
    pub opponents: usize,
    /// 1..=5.
    pub skill: usize,
    /// An index into [`FRAG_LIMITS`].
    pub frag_limit: usize,
}

impl Default for MatchSetup {
    fn default() -> MatchSetup {
        MatchSetup { arenas: Vec::new(), arena: 0, opponents: 3, skill: 2, frag_limit: 2 }
    }
}

impl MatchSetup {
    /// The arenas on disk and the last choices (archived cvars).
    pub fn from_cvars(imp: &mut dyn UiImport) -> MatchSetup {
        let mut arenas: Vec<String> = imp
            .fs_get_file_list("maps", ".bsp")
            .into_iter()
            .map(|f| f.trim_end_matches(".bsp").to_owned())
            .filter(|f| !f.is_empty())
            .collect();
        arenas.sort();
        let mut s = MatchSetup { arenas, ..MatchSetup::default() };
        imp.cvar_create("fv_opponents", "3", ARCHIVE);
        imp.cvar_create("fv_skill", "2", ARCHIVE);
        imp.cvar_create("fv_fraglimit", "15", ARCHIVE);
        imp.cvar_create("fv_arena", "", ARCHIVE);
        s.opponents = (imp.cvar_variable_value("fv_opponents") as usize).clamp(1, OPPONENTS.len());
        s.skill = (imp.cvar_variable_value("fv_skill") as usize).clamp(1, SKILLS.len());
        let limit = imp.cvar_variable_value("fv_fraglimit") as i32;
        s.frag_limit = FRAG_LIMITS.iter().position(|&l| l == limit).unwrap_or(2);
        let arena = imp.cvar_variable_string("fv_arena");
        s.arena = s.arenas.iter().position(|a| a.eq_ignore_ascii_case(&arena)).unwrap_or(0);
        s
    }

    fn save(&self, imp: &mut dyn UiImport) {
        imp.cvar_set("fv_opponents", &self.opponents.to_string());
        imp.cvar_set("fv_skill", &self.skill.to_string());
        imp.cvar_set("fv_fraglimit", &FRAG_LIMITS[self.frag_limit].to_string());
        if let Some(a) = self.arenas.get(self.arena) {
            imp.cvar_set("fv_arena", a);
        }
    }
}

/// `CVAR_ARCHIVE`.
const ARCHIVE: i32 = 1;

/// An arena's name as shown: `fv_pour_hall` → `Pour Hall`.
pub fn arena_title(map: &str) -> String {
    let name = map.strip_prefix("fv_").unwrap_or(map);
    name.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or(String::new(), |f| f.to_ascii_uppercase().to_string() + c.as_str())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The commands that start trial `s`: a deathmatch on the arena, then the
/// drones, added once the map runs.
pub fn trial_commands(s: &MatchSetup) -> Option<String> {
    let arena = s.arenas.get(s.arena)?;
    let mut text = format!(
        "set g_gametype 0; set fraglimit {}; set timelimit 0; set sv_maxclients 8; set g_spSkill {}; set bot_minplayers 0; map {arena}\n",
        FRAG_LIMITS[s.frag_limit], s.skill
    );
    for name in OPPONENTS.iter().take(s.opponents) {
        text.push_str(&format!("addbot {name} {} free 0\n", s.skill));
    }
    Some(text)
}

/// [`trial_commands`] for the trial set up, which is also saved; a message
/// when there is no arena to play.
pub fn begin_commands(s: &MatchSetup, imp: &mut dyn UiImport) -> String {
    s.save(imp);
    trial_commands(s).unwrap_or_else(|| "echo No arena found in maps/.\n".to_owned())
}

/// The commands the controls page binds, with their names.
pub const CONTROLS: [(&str, &str); 18] = [
    ("Forward", "+forward"),
    ("Back", "+back"),
    ("Step left", "+moveleft"),
    ("Step right", "+moveright"),
    ("Jump", "+moveup"),
    ("Crouch", "+movedown"),
    ("Walk", "+speed"),
    ("Fire", "+attack"),
    ("Next weapon", "weapnext"),
    ("Previous weapon", "weapprev"),
    ("Rivet Punch", "weapon 1"),
    ("Pulse Carbine", "weapon 2"),
    ("Scatter Coil", "weapon 3"),
    ("Slag Lobber", "weapon 4"),
    ("Arc Welder", "weapon 6"),
    ("Coil Lance", "weapon 7"),
    ("Scores", "+scores"),
    ("Talk", "messagemode"),
];

/// The keys bound to `command`, at most the first two.
pub fn keys_bound_to(imp: &mut dyn UiImport, command: &str) -> Vec<i32> {
    (0..K_LAST_KEY)
        .filter(|&k| imp.key_get_binding(k).eq_ignore_ascii_case(command))
        .take(2)
        .collect()
}

fn yes_no(v: bool) -> String {
    if v { "on" } else { "off" }.to_owned()
}

/// The rows of `page`, with the current values.
pub fn rows(page: Page, setup: &MatchSetup, imp: &mut dyn UiImport) -> Vec<Row> {
    match page {
        Page::Main => vec![
            row("Start a trial", Action::Open(Page::Trial)),
            row("Settings", Action::Open(Page::Settings)),
            row("Controls", Action::Open(Page::Controls)),
            row("Quit", Action::Command("quit")),
        ],
        Page::InGame => vec![
            row("Resume", Action::Resume),
            row("Settings", Action::Open(Page::Settings)),
            row("Controls", Action::Open(Page::Controls)),
            row("Leave the trial", Action::Command("disconnect")),
            row("Quit", Action::Command("quit")),
        ],
        Page::Trial => {
            let arena = setup.arenas.get(setup.arena).map_or("none found".to_owned(), |a| arena_title(a));
            let names = OPPONENTS[..setup.opponents].join(", ");
            vec![
                value_row("Arena", arena, Setting::Arena),
                value_row("Drones", setup.opponents.to_string(), Setting::Opponents),
                Row { label: String::new(), value: names, action: Action::None },
                value_row("Skill", SKILLS[setup.skill - 1].to_owned(), Setting::Skill),
                value_row("Frag limit", FRAG_LIMITS[setup.frag_limit].to_string(), Setting::FragLimit),
                row("Begin", Action::Begin),
                row("Back", Action::Back),
            ]
        }
        Page::Settings => {
            let q = (imp.cvar_variable_value("r_quality") as usize).min(QUALITIES.len() - 1);
            vec![
                value_row("Quality", QUALITIES[q].to_owned(), Setting::Quality),
                value_row("Mouse speed", format!("{:.1}", imp.cvar_variable_value("sensitivity")), Setting::Sensitivity),
                value_row("Field of view", format!("{}", imp.cvar_variable_value("cg_fov") as i32), Setting::FieldOfView),
                value_row("Effects volume", percent(imp.cvar_variable_value("s_volume")), Setting::Volume),
                value_row("Music volume", percent(imp.cvar_variable_value("s_musicvolume")), Setting::MusicVolume),
                value_row("Invert mouse", yes_no(imp.cvar_variable_value("m_pitch") < 0.0), Setting::InvertMouse),
                value_row("Show FPS", yes_no(imp.cvar_variable_value("cg_drawFPS") != 0.0), Setting::ShowFps),
                value_row("Full screen", yes_no(imp.cvar_variable_value("r_fullscreen") != 0.0), Setting::Fullscreen),
                row("Back", Action::Back),
            ]
        }
        Page::Controls => {
            let mut rows: Vec<Row> = CONTROLS
                .iter()
                .map(|&(name, command)| {
                    let keys: Vec<String> =
                        keys_bound_to(imp, command).into_iter().map(|k| imp.key_keynum_to_string(k)).collect();
                    let value = if keys.is_empty() { "---".to_owned() } else { keys.join(" or ") };
                    Row { label: name.to_owned(), value, action: Action::Bind(command.to_owned()) }
                })
                .collect();
            rows.push(row("Back", Action::Back));
            rows
        }
    }
}

fn percent(v: f32) -> String {
    format!("{}%", (v * 100.0).round() as i32)
}

/// Steps `v` by `dir` within `0..n`, wrapping.
pub fn wrap(v: usize, dir: i32, n: usize) -> usize {
    (v as i32 + dir).rem_euclid(n.max(1) as i32) as usize
}

/// Steps `v` by `step` within `lo..=hi`, clamped, rounded to the step.
pub fn stepped(v: f32, dir: i32, step: f32, lo: f32, hi: f32) -> f32 {
    let n = ((v / step).round() + dir as f32) * step;
    n.clamp(lo, hi)
}

/// Changes setting `s` one step in direction `dir` (+1 / -1).
pub fn cycle(s: Setting, dir: i32, setup: &mut MatchSetup, imp: &mut dyn UiImport) {
    let value = |imp: &mut dyn UiImport, name: &str| imp.cvar_variable_value(name);
    match s {
        Setting::Arena => setup.arena = wrap(setup.arena, dir, setup.arenas.len()),
        Setting::Opponents => setup.opponents = wrap(setup.opponents - 1, dir, OPPONENTS.len()) + 1,
        Setting::Skill => setup.skill = wrap(setup.skill - 1, dir, SKILLS.len()) + 1,
        Setting::FragLimit => setup.frag_limit = wrap(setup.frag_limit, dir, FRAG_LIMITS.len()),
        Setting::Quality => {
            let q = wrap(value(imp, "r_quality") as usize, dir, QUALITIES.len());
            imp.cvar_set("r_quality", &q.to_string());
        }
        Setting::Sensitivity => {
            let v = stepped(value(imp, "sensitivity"), dir, 0.5, 0.5, 20.0);
            imp.cvar_set("sensitivity", &format!("{v}"));
        }
        Setting::FieldOfView => {
            let v = stepped(value(imp, "cg_fov"), dir, 5.0, 80.0, 130.0);
            imp.cvar_set("cg_fov", &format!("{v}"));
        }
        Setting::Volume | Setting::MusicVolume => {
            let name = if s == Setting::Volume { "s_volume" } else { "s_musicvolume" };
            let v = stepped(value(imp, name), dir, 0.1, 0.0, 1.0);
            imp.cvar_set(name, &format!("{v:.1}"));
        }
        Setting::InvertMouse => {
            let v = value(imp, "m_pitch");
            imp.cvar_set("m_pitch", &format!("{}", -v));
        }
        Setting::ShowFps => {
            let v = value(imp, "cg_drawFPS") == 0.0;
            imp.cvar_set("cg_drawFPS", if v { "1" } else { "0" });
        }
        Setting::Fullscreen => {
            let v = value(imp, "r_fullscreen") == 0.0;
            imp.cvar_set("r_fullscreen", if v { "1" } else { "0" });
            imp.cmd_execute_text(q3_shared::ExecWhen::Append, "vid_restart\n");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_titles_read_well() {
        assert_eq!(arena_title("fv_pour_hall"), "Pour Hall");
        assert_eq!(arena_title("refroom"), "Refroom");
    }

    #[test]
    fn trial_starts_the_map_then_adds_the_drones() {
        let s = MatchSetup { arenas: vec!["fv_pour_hall".into()], arena: 0, opponents: 2, skill: 3, frag_limit: 1 };
        let t = trial_commands(&s).unwrap();
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("fraglimit 10") && lines[0].ends_with("map fv_pour_hall"));
        assert_eq!(lines[1], "addbot Tallow 3 free 0");
        assert_eq!(lines[2], "addbot Gauge 3 free 0");
        assert!(trial_commands(&MatchSetup::default()).is_none());
    }

    #[test]
    fn values_wrap_and_clamp() {
        assert_eq!(wrap(0, -1, 4), 3);
        assert_eq!(wrap(3, 1, 4), 0);
        assert_eq!(wrap(0, 1, 0), 0);
        assert_eq!(stepped(5.0, 1, 0.5, 0.5, 20.0), 5.5);
        assert_eq!(stepped(20.0, 1, 0.5, 0.5, 20.0), 20.0);
        assert_eq!(stepped(0.3, -1, 0.1, 0.0, 1.0), 0.2);
    }

    #[test]
    fn every_weapon_has_a_control() {
        // the weapon numbers of q3_bg::fv_items::FV_WEAPONS
        for n in [1, 2, 3, 4, 6, 7] {
            assert!(CONTROLS.iter().any(|&(_, c)| c == format!("weapon {n}")));
        }
    }
}
