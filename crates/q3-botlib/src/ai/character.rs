//! Bot characters: the numbered characteristics of `botfiles/bots/*_c.c`
//! at a given skill.
//!
//! Port of `code/botlib/be_ai_char.c`. A character file holds `skill N {
//! index value ... }` blocks for skills 1, 4 and 5; other skills are
//! interpolated, and characteristics missing from a file come from
//! `bots/default_c.c`. Loaded characters stay cached in the handle table
//! unless `bot_reloadcharacters` is set.

use crate::precomp::Source;
use crate::script::{TT_FLOAT, TT_INTEGER, TT_NUMBER, TT_STRING, strip_double_quotes};
use crate::{BotImport, Botlib, MAX_CLIENTS, PRT_ERROR, PRT_FATAL, PRT_MESSAGE, PRT_WARNING};

/// `MAX_CHARACTERISTICS`.
pub const MAX_CHARACTERISTICS: usize = 80;
/// `DEFAULT_CHARACTER`.
pub const DEFAULT_CHARACTER: &str = "bots/default_c.c";
/// `MAX_QPATH`.
const MAX_QPATH: usize = 64;

/// `bot_characteristic_t` (type tag + `union cvalue`).
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Characteristic {
    /// Not initialized (type 0).
    #[default]
    None,
    /// `CT_INTEGER`.
    Integer(i32),
    /// `CT_FLOAT`.
    Float(f32),
    /// `CT_STRING`.
    String(String),
}

/// `bot_character_t`.
#[derive(Debug, Clone, PartialEq)]
pub struct BotCharacter {
    pub filename: String,
    pub skill: f32,
    /// One slot more than [`MAX_CHARACTERISTICS`]: as in C the file
    /// parser accepts index 80, though the accessors reject it.
    pub c: Vec<Characteristic>,
}

impl BotCharacter {
    fn new(filename: &str, skill: f32) -> Self {
        BotCharacter {
            filename: filename.chars().take(MAX_QPATH - 1).collect(),
            skill,
            c: vec![Characteristic::None; MAX_CHARACTERISTICS + 1],
        }
    }

    /// `BotDumpCharacter`, as the text it wrote to the bot log. ioq3 fix:
    /// the file name ends its line and the float skill prints as `%.1f`
    /// (retail printed it with `%d`).
    pub fn dump(&self) -> String {
        let mut s = format!("{}\nskill {:.1}\n{{\n", self.filename, self.skill);
        for (i, c) in self.c.iter().take(MAX_CHARACTERISTICS).enumerate() {
            match c {
                Characteristic::Integer(v) => s.push_str(&format!(" {i:4} {v}\n")),
                Characteristic::Float(v) => s.push_str(&format!(" {i:4} {v:.6}\n")),
                Characteristic::String(v) => s.push_str(&format!(" {i:4} {v}\n")),
                Characteristic::None => {}
            }
        }
        s.push_str("}\n");
        s
    }
}

/// The character handle table (`botcharacters`, index 0 unused).
pub struct CharacterState {
    chars: Vec<Option<BotCharacter>>,
}

impl Default for CharacterState {
    fn default() -> Self {
        CharacterState { chars: vec![None; MAX_CLIENTS + 1] }
    }
}

impl CharacterState {
    /// The character behind `handle`, if loaded (no messages).
    pub fn get(&self, handle: i32) -> Option<&BotCharacter> {
        usize::try_from(handle).ok().and_then(|h| self.chars.get(h)).and_then(Option::as_ref)
    }

    fn free_slot(&self) -> Option<usize> {
        (1..=MAX_CLIENTS).find(|&h| self.chars[h].is_none())
    }

    /// `BotCharacterFromHandle`.
    fn by_handle(&self, handle: i32) -> Option<&BotCharacter> {
        if handle <= 0 || handle as usize > MAX_CLIENTS {
            bot_print!(PRT_FATAL, "character handle {} out of range\n", handle);
            return None;
        }
        let ch = self.chars[handle as usize].as_ref();
        if ch.is_none() {
            bot_print!(PRT_FATAL, "invalid character {}\n", handle);
        }
        ch
    }

    /// `BotFindCachedCharacter`: a loaded character from `charfile` at
    /// `skill` (any skill if negative).
    fn find_cached(&self, charfile: &str, skill: f32) -> i32 {
        for (h, ch) in self.chars.iter().enumerate().skip(1) {
            if let Some(ch) = ch
                && ch.filename == charfile
                && (skill < 0.0 || ((ch.skill - skill) as f64).abs() < 0.01)
            {
                return h as i32;
            }
        }
        0
    }
}

/// `BotDefaultCharacteristics`: copies into `ch` what it lacks from
/// `defaultch`.
fn default_characteristics(ch: &mut BotCharacter, defaultch: &BotCharacter) {
    for (c, d) in ch.c.iter_mut().zip(&defaultch.c).take(MAX_CHARACTERISTICS) {
        if *c == Characteristic::None {
            *c = d.clone();
        }
    }
}

/// `BotLoadCharacterFromFile`: the `skill` block of `charfile` (the first
/// block if `skill` is negative). Files are parsed with includes from the
/// `botfiles` folder.
fn load_character_from_file(imp: &mut dyn BotImport, charfile: &str, skill: i32) -> Option<BotCharacter> {
    crate::precomp::set_base_folder(crate::ai::weight::BOTFILESBASEFOLDER);
    let Some(mut source) = Source::load_file(imp, charfile) else {
        // ioq3 fix: "couldn't" spelled right
        bot_print!(PRT_ERROR, "couldn't load {}\n", charfile);
        return None;
    };
    let mut ch = BotCharacter::new(charfile, 0.0);
    let mut foundcharacter = false;
    while let Some(token) = source.read_token(imp) {
        if token.string != "skill" {
            source.source_error(&format!("unknown definition {}", token.string));
            return None;
        }
        let token = source.expect_token_type(imp, TT_NUMBER, 0)?;
        if !source.expect_token_string(imp, "{") {
            return None;
        }
        // ioq3 fix: the unsigned token value is compared as an int
        if skill < 0 || token.intvalue as i32 == skill {
            foundcharacter = true;
            ch.skill = token.intvalue as f32;
            while let Some(token) = source.expect_any_token(imp) {
                if token.string == "}" {
                    break;
                }
                if token.kind != TT_NUMBER || token.subtype & TT_INTEGER == 0 {
                    source.source_error(&format!("expected integer index, found {}", token.string));
                    return None;
                }
                let index = token.intvalue as i32;
                if index < 0 || index as usize > MAX_CHARACTERISTICS {
                    source.source_error(&format!("characteristic index out of range [0, {MAX_CHARACTERISTICS}]"));
                    return None;
                }
                let index = index as usize;
                if ch.c[index] != Characteristic::None {
                    source.source_error(&format!("characteristic {index} already initialized"));
                    return None;
                }
                let token = source.expect_any_token(imp)?;
                ch.c[index] = if token.kind == TT_NUMBER {
                    if token.subtype & TT_FLOAT != 0 {
                        Characteristic::Float(token.floatvalue as f32)
                    } else {
                        Characteristic::Integer(token.intvalue as i32)
                    }
                } else if token.kind == TT_STRING {
                    let mut s = token.string;
                    strip_double_quotes(&mut s);
                    Characteristic::String(s)
                } else {
                    source.source_error(&format!("expected integer, float or string, found {}", token.string));
                    return None;
                };
            }
            break;
        }
        // skip a block of another skill
        let mut indent = 1;
        while indent > 0 {
            let token = source.expect_any_token(imp)?;
            if token.string == "{" {
                indent += 1;
            } else if token.string == "}" {
                indent -= 1;
            }
        }
    }
    foundcharacter.then_some(ch)
}

impl Botlib {
    /// `BotLoadCachedCharacter`: loads `charfile` at `skill` into a free
    /// handle, falling back to the default character and to any skill.
    /// Without `reload`, already loaded characters are reused.
    fn bot_load_cached_character(&mut self, imp: &mut dyn BotImport, charfile: &str, skill: f32, reload: bool) -> i32 {
        let Some(handle) = self.characters.free_slot() else { return 0 };
        let cs = &mut self.characters;
        if !reload {
            let cached = cs.find_cached(charfile, skill);
            if cached != 0 {
                bot_print!(PRT_MESSAGE, "loaded cached skill {:.6} from {}\n", skill, charfile);
                return cached;
            }
        }
        let intskill = (skill as f64 + 0.5) as i32;
        if let Some(ch) = load_character_from_file(imp, charfile, intskill) {
            cs.chars[handle] = Some(ch);
            bot_print!(PRT_MESSAGE, "loaded skill {} from {}\n", intskill, charfile);
            return handle as i32;
        }
        bot_print!(PRT_WARNING, "couldn't find skill {} in {}\n", intskill, charfile);
        if !reload {
            let cached = cs.find_cached(DEFAULT_CHARACTER, skill);
            if cached != 0 {
                bot_print!(PRT_MESSAGE, "loaded cached default skill {} from {}\n", intskill, charfile);
                return cached;
            }
        }
        if let Some(ch) = load_character_from_file(imp, DEFAULT_CHARACTER, intskill) {
            cs.chars[handle] = Some(ch);
            bot_print!(PRT_MESSAGE, "loaded default skill {} from {}\n", intskill, charfile);
            return handle as i32;
        }
        if !reload {
            let cached = cs.find_cached(charfile, -1.0);
            if cached != 0 {
                let s = cs.chars[cached as usize].as_ref().map_or(0.0, |c| c.skill);
                bot_print!(PRT_MESSAGE, "loaded cached skill {:.6} from {}\n", s, charfile);
                return cached;
            }
        }
        if let Some(ch) = load_character_from_file(imp, charfile, -1) {
            bot_print!(PRT_MESSAGE, "loaded skill {:.6} from {}\n", ch.skill, charfile);
            cs.chars[handle] = Some(ch);
            return handle as i32;
        }
        if !reload {
            let cached = cs.find_cached(DEFAULT_CHARACTER, -1.0);
            if cached != 0 {
                let s = cs.chars[cached as usize].as_ref().map_or(0.0, |c| c.skill);
                bot_print!(PRT_MESSAGE, "loaded cached default skill {:.6} from {}\n", s, charfile);
                return cached;
            }
        }
        if let Some(ch) = load_character_from_file(imp, DEFAULT_CHARACTER, -1) {
            bot_print!(PRT_MESSAGE, "loaded default skill {:.6} from {}\n", ch.skill, charfile);
            cs.chars[handle] = Some(ch);
            return handle as i32;
        }
        bot_print!(PRT_WARNING, "couldn't load any skill from {}\n", charfile);
        0
    }

    /// `BotLoadCharacterSkill`: `charfile` at `skill`, completed with the
    /// default character's characteristics.
    fn bot_load_character_skill(&mut self, imp: &mut dyn BotImport, charfile: &str, skill: f32) -> i32 {
        let defaultch = self.bot_load_cached_character(imp, DEFAULT_CHARACTER, skill, false);
        let reload = self.libvars.get_value("bot_reloadcharacters") != 0.0;
        let ch = self.bot_load_cached_character(imp, charfile, skill, reload);
        if defaultch != 0 && ch != 0 && defaultch != ch {
            let d = self.characters.chars[defaultch as usize].clone();
            if let (Some(c), Some(d)) = (self.characters.chars[ch as usize].as_mut(), d.as_ref()) {
                default_characteristics(c, d);
            }
        }
        ch
    }

    /// `BotInterpolateCharacters`: a new character at `desiredskill`,
    /// with float characteristics interpolated between the two handles
    /// and the others taken from the first.
    pub fn bot_interpolate_characters(&mut self, handle1: i32, handle2: i32, desiredskill: f32) -> i32 {
        let cs = &mut self.characters;
        let (Some(ch1), Some(ch2)) = (cs.by_handle(handle1), cs.by_handle(handle2)) else { return 0 };
        let Some(handle) = cs.free_slot() else { return 0 };
        let mut out = BotCharacter::new(&ch1.filename, desiredskill);
        let scale = (desiredskill - ch1.skill) / (ch2.skill - ch1.skill);
        for i in 0..MAX_CHARACTERISTICS {
            out.c[i] = match (&ch1.c[i], &ch2.c[i]) {
                (Characteristic::Float(a), Characteristic::Float(b)) => Characteristic::Float(a + (b - a) * scale),
                (Characteristic::Integer(a), _) => Characteristic::Integer(*a),
                (Characteristic::String(a), _) => Characteristic::String(a.clone()),
                _ => Characteristic::None,
            };
        }
        cs.chars[handle] = Some(out);
        handle as i32
    }

    /// `BotLoadCharacter`: a character handle for `charfile` at `skill`
    /// (clamped to `[1, 5]`), interpolating between the skill 1/4/5
    /// blocks; 0 on failure.
    pub fn bot_load_character(&mut self, imp: &mut dyn BotImport, charfile: &str, skill: f32) -> i32 {
        let skill = skill.clamp(1.0, 5.0);
        if skill == 1.0 || skill == 4.0 || skill == 5.0 {
            return self.bot_load_character_skill(imp, charfile, skill);
        }
        let handle = self.characters.find_cached(charfile, skill);
        if handle != 0 {
            bot_print!(PRT_MESSAGE, "loaded cached skill {:.6} from {}\n", skill, charfile);
            return handle;
        }
        let (s1, s2) = if skill < 4.0 { (1.0, 4.0) } else { (4.0, 5.0) };
        let firstskill = self.bot_load_character_skill(imp, charfile, s1);
        if firstskill == 0 {
            return 0;
        }
        let secondskill = self.bot_load_character_skill(imp, charfile, s2);
        if secondskill == 0 {
            return firstskill;
        }
        // C then dumped the character to the bot log (not owned by
        // Botlib here; see BotCharacter::dump)
        self.bot_interpolate_characters(firstskill, secondskill, skill)
    }

    /// `BotFreeCharacter2`.
    fn bot_free_character2(&mut self, handle: i32) {
        if handle <= 0 || handle as usize > MAX_CLIENTS {
            bot_print!(PRT_FATAL, "character handle {} out of range\n", handle);
            return;
        }
        if self.characters.chars[handle as usize].take().is_none() {
            bot_print!(PRT_FATAL, "invalid character {}\n", handle);
        }
    }

    /// `BotFreeCharacter`: only frees with `bot_reloadcharacters` set;
    /// otherwise characters stay cached.
    pub fn bot_free_character(&mut self, handle: i32) {
        if self.libvars.get_value("bot_reloadcharacters") == 0.0 {
            return;
        }
        self.bot_free_character2(handle);
    }

    /// `CheckCharacteristicIndex`.
    fn check_characteristic_index(&self, character: i32, index: i32) -> Option<&Characteristic> {
        let ch = self.characters.by_handle(character)?;
        if index < 0 || index as usize >= MAX_CHARACTERISTICS {
            bot_print!(PRT_ERROR, "characteristic {} does not exist\n", index);
            return None;
        }
        let c = &ch.c[index as usize];
        if *c == Characteristic::None {
            bot_print!(PRT_ERROR, "characteristic {} is not initialized\n", index);
            return None;
        }
        Some(c)
    }

    /// `Characteristic_Float`: integers are converted; strings give an
    /// error and 0.
    pub fn characteristic_float(&self, character: i32, index: i32) -> f32 {
        match self.check_characteristic_index(character, index) {
            Some(Characteristic::Integer(v)) => *v as f32,
            Some(Characteristic::Float(v)) => *v,
            Some(_) => {
                bot_print!(PRT_ERROR, "characteristic {} is not a float\n", index);
                0.0
            }
            None => 0.0,
        }
    }

    /// `Characteristic_BFloat`: [`Botlib::characteristic_float`] bounded
    /// to `[min, max]`.
    pub fn characteristic_bfloat(&self, character: i32, index: i32, min: f32, max: f32) -> f32 {
        if self.characters.by_handle(character).is_none() {
            return 0.0;
        }
        if min > max {
            bot_print!(PRT_ERROR, "cannot bound characteristic {} between {:.6} and {:.6}\n", index, min, max);
            return 0.0;
        }
        let value = self.characteristic_float(character, index);
        if value < min {
            min
        } else if value > max {
            max
        } else {
            value
        }
    }

    /// `Characteristic_Integer`: floats are truncated. ioq3 fix: "an
    /// integer" in the error message.
    pub fn characteristic_integer(&self, character: i32, index: i32) -> i32 {
        match self.check_characteristic_index(character, index) {
            Some(Characteristic::Integer(v)) => *v,
            Some(Characteristic::Float(v)) => *v as i32,
            Some(_) => {
                bot_print!(PRT_ERROR, "characteristic {} is not an integer\n", index);
                0
            }
            None => 0,
        }
    }

    /// `Characteristic_BInteger`: [`Botlib::characteristic_integer`]
    /// bounded to `[min, max]`.
    pub fn characteristic_binteger(&self, character: i32, index: i32, min: i32, max: i32) -> i32 {
        if self.characters.by_handle(character).is_none() {
            return 0;
        }
        if min > max {
            bot_print!(PRT_ERROR, "cannot bound characteristic {} between {} and {}\n", index, min, max);
            return 0;
        }
        self.characteristic_integer(character, index).clamp(min, max)
    }

    /// `Characteristic_String`: the string cut to `size - 1` bytes (the C
    /// buffer size; ioq3 fix: `Q_strncpyz`). `None` (C left the buffer
    /// alone) on error.
    pub fn characteristic_string(&self, character: i32, index: i32, size: usize) -> Option<String> {
        match self.check_characteristic_index(character, index)? {
            Characteristic::String(s) => {
                let max = size.saturating_sub(1);
                let mut end = s.len().min(max);
                while !s.is_char_boundary(end) {
                    end -= 1;
                }
                Some(s[..end].to_string())
            }
            _ => {
                bot_print!(PRT_ERROR, "characteristic {} is not a string\n", index);
                None
            }
        }
    }

    /// `BotShutdownCharacters`.
    pub fn bot_shutdown_characters(&mut self) {
        for h in 1..=MAX_CLIENTS {
            if self.characters.chars[h].is_some() {
                self.bot_free_character2(h as i32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aas::file::tests::pak_import;
    use crate::precomp::testimport::MemImport;

    const CHAR_NAME: i32 = 0;
    const CHAR_ATTACK_SKILL: i32 = 2;
    const CHAR_WEAPONWEIGHTS: i32 = 3;
    const CHAR_REACTIONTIME: i32 = 6;

    #[test]
    fn inline_character() {
        let mut imp = MemImport::with(&[
            ("botfiles/bots/default_c.c", "skill 1 { 0 \"def\" 1 \"it\" 2 0.1 5 3 } skill 4 { 0 \"def\" 2 0.4 5 4 } skill 5 { 0 \"def\" 2 0.5 }"),
            ("botfiles/bots/x_c.c", "skill 1 { 0 \"X\" 2 0.2 } skill 4 { 0 \"X\" 2 0.8 } skill 5 { 0 \"X\" 2 1.0 }"),
        ]);
        let mut bl = Botlib::default();
        let h = bl.bot_load_character(&mut imp, "bots/x_c.c", 2.0);
        assert!(h > 0);
        assert_eq!(bl.characteristic_string(h, 0, 64).as_deref(), Some("X"));
        assert!((bl.characteristic_float(h, 2) - 0.4).abs() < 1e-6);
        // from the default character, integers come from skill 1
        assert_eq!(bl.characteristic_string(h, 1, 64).as_deref(), Some("it"));
        assert_eq!(bl.characteristic_integer(h, 5), 3);
        assert_eq!(bl.characteristic_float(h, 5), 3.0);
        assert_eq!(bl.characteristic_binteger(h, 5, 0, 2), 2);
        assert_eq!(bl.characteristic_bfloat(h, 2, 0.5, 1.0), 0.5);
        assert_eq!(bl.characteristic_string(h, 0, 1).as_deref(), Some(""));
        // errors
        assert_eq!(bl.characteristic_float(h, 9), 0.0);
        assert_eq!(bl.characteristic_float(h, 80), 0.0);
        assert_eq!(bl.characteristic_integer(h, 0), 0);
        assert_eq!(bl.characteristic_string(h, 2, 64), None);
        assert_eq!(bl.characteristic_float(0, 2), 0.0);
        assert_eq!(bl.characteristic_float(60, 2), 0.0);
        // cached
        assert_eq!(bl.bot_load_character(&mut imp, "bots/x_c.c", 2.0), h);
        assert!(bl.characters.get(h).unwrap().dump().contains("skill 2.0"));
        bl.bot_free_character(h);
        assert!(bl.characters.get(h).is_some());
        bl.bot_shutdown_characters();
        assert!(bl.characters.get(h).is_none());
        crate::precomp::set_base_folder("");
    }

    #[test]
    fn retail_characters() {
        let Some(mut imp) = pak_import() else { return };
        let mut bl = Botlib::default();
        let d = bl.bot_load_character(&mut imp, DEFAULT_CHARACTER, 3.0);
        assert!(d > 0);
        let h = bl.bot_load_character(&mut imp, "bots/sarge_c.c", 3.0);
        assert!(h > 0 && h != d);
        assert_eq!(bl.characteristic_string(h, CHAR_NAME, 256).as_deref(), Some("Sarge"));
        assert_eq!(bl.characteristic_string(h, CHAR_WEAPONWEIGHTS, 256).as_deref(), Some("bots/sarge_w.c"));
        let h1 = bl.bot_load_character(&mut imp, "bots/sarge_c.c", 1.0);
        let h4 = bl.bot_load_character(&mut imp, "bots/sarge_c.c", 4.0);
        let a1 = bl.characteristic_float(h1, CHAR_ATTACK_SKILL);
        let a4 = bl.characteristic_float(h4, CHAR_ATTACK_SKILL);
        let a3 = bl.characteristic_float(h, CHAR_ATTACK_SKILL);
        assert!((a3 - (a1 + (a4 - a1) * 2.0 / 3.0)).abs() < 1e-5, "{a1} {a3} {a4}");
        let rt = bl.characteristic_bfloat(h, CHAR_REACTIONTIME, 0.0, 5.0);
        assert!(rt > 0.0 && rt <= 5.0);
        crate::precomp::set_base_folder("");
    }
}
