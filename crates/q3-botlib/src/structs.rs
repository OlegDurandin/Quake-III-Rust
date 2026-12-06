//! Reading `{ field value ... }` blocks described by field tables.
//!
//! Port of `code/botlib/l_struct.c` / `l_struct.h`. The C `ReadStructure`
//! wrote each value at `offsetof` positions inside a caller's struct.
//! Rust can't do that safely, so [`read_structure`] fills a
//! [`StructValue`] (field name → [`Value`]) that the caller copies into
//! its own struct with the typed getters; fields missing from the block
//! are simply absent, which plays the role of the caller's pre-zeroed (or
//! pre-filled) C struct. [`read_structure_into`] reads into an existing
//! value, so a block can update defaults.
//!
//! `WriteStructure`, `WriteIndent` and `WriteFloat` are only used by the
//! BSPC tool and are not ported.

use crate::BotImport;
use crate::precomp::Source;
use crate::script::{TT_FLOAT, TT_LITERAL, TT_NUMBER, TT_PUNCTUATION, TT_STRING, strip_double_quotes, strip_single_quotes};

/// `MAX_STRINGFIELD`: size of a C string field (79 characters + NUL).
pub const MAX_STRINGFIELD: usize = 80;

// field types (`FT_*`)
pub const FT_CHAR: i32 = 1;
pub const FT_INT: i32 = 2;
pub const FT_FLOAT: i32 = 3;
pub const FT_STRING: i32 = 4;
pub const FT_STRUCT: i32 = 6;
/// Mask for the type without the flags.
pub const FT_TYPE: i32 = 0x00FF;
// flags
pub const FT_ARRAY: i32 = 0x0100;
pub const FT_BOUNDED: i32 = 0x0200;
pub const FT_UNSIGNED: i32 = 0x0400;

/// `fielddef_t` (without the C offset).
#[derive(Debug, Clone, Copy)]
pub struct FieldDef {
    pub name: &'static str,
    /// `FT_*` type plus flags.
    pub kind: i32,
    /// Maximum number of elements for `FT_ARRAY` fields.
    pub maxarray: usize,
    /// Bounds for `FT_BOUNDED` fields.
    pub floatmin: f32,
    pub floatmax: f32,
    /// Layout of `FT_STRUCT` fields.
    pub substruct: Option<&'static StructDef>,
}

impl FieldDef {
    /// A plain field.
    pub const fn new(name: &'static str, kind: i32) -> FieldDef {
        FieldDef { name, kind, maxarray: 0, floatmin: 0.0, floatmax: 0.0, substruct: None }
    }

    /// An `FT_ARRAY` field of at most `maxarray` elements.
    pub const fn array(name: &'static str, kind: i32, maxarray: usize) -> FieldDef {
        FieldDef { name, kind: kind | FT_ARRAY, maxarray, floatmin: 0.0, floatmax: 0.0, substruct: None }
    }

    /// An `FT_BOUNDED` field.
    pub const fn bounded(name: &'static str, kind: i32, floatmin: f32, floatmax: f32) -> FieldDef {
        FieldDef { name, kind: kind | FT_BOUNDED, maxarray: 0, floatmin, floatmax, substruct: None }
    }

    /// An `FT_STRUCT` field.
    pub const fn structure(name: &'static str, def: &'static StructDef) -> FieldDef {
        FieldDef { name, kind: FT_STRUCT, maxarray: 0, floatmin: 0.0, floatmax: 0.0, substruct: Some(def) }
    }
}

/// `structdef_t`.
#[derive(Debug, Clone, Copy)]
pub struct StructDef {
    pub fields: &'static [FieldDef],
}

/// One field value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `FT_CHAR`: the byte stored (cast to `i8` for signed fields).
    Char(u8),
    /// `FT_INT`.
    Int(i32),
    /// `FT_FLOAT`.
    Float(f32),
    /// `FT_STRING`: at most `MAX_STRINGFIELD - 1` characters.
    String(String),
    /// `FT_STRUCT`.
    Struct(StructValue),
    /// `FT_ARRAY`: the elements read, in order.
    Array(Vec<Value>),
}

impl Value {
    /// The value as an integer (chars and floats converted as C would).
    pub fn as_int(&self) -> Option<i32> {
        match *self {
            Value::Char(c) => Some(c as i32),
            Value::Int(i) => Some(i),
            Value::Float(f) => Some(f as i32),
            _ => None,
        }
    }

    /// The value as a float.
    pub fn as_float(&self) -> Option<f32> {
        match *self {
            Value::Char(c) => Some(c as f32),
            Value::Int(i) => Some(i as f32),
            Value::Float(f) => Some(f),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }
}

/// The fields read from one `{ ... }` block, in first-seen order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StructValue {
    pub fields: Vec<(&'static str, Value)>,
}

impl StructValue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        self.fields.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
    }

    /// Stores a field. A field given twice overwrites the first; arrays
    /// overwrite element by element, like writes into the same C array.
    pub fn set(&mut self, name: &'static str, value: Value) {
        match self.fields.iter_mut().find(|(n, _)| *n == name) {
            Some((_, old)) => match (old, value) {
                (Value::Array(a), Value::Array(b)) => {
                    for (i, v) in b.into_iter().enumerate() {
                        if i < a.len() {
                            a[i] = v;
                        } else {
                            a.push(v);
                        }
                    }
                }
                (old, value) => *old = value,
            },
            None => self.fields.push((name, value)),
        }
    }

    /// Integer field, or `default` if absent.
    pub fn int_or(&self, name: &str, default: i32) -> i32 {
        self.get(name).and_then(Value::as_int).unwrap_or(default)
    }

    /// Float field, or `default` if absent.
    pub fn float_or(&self, name: &str, default: f32) -> f32 {
        self.get(name).and_then(Value::as_float).unwrap_or(default)
    }

    /// String field, or `default` if absent.
    pub fn string_or(&self, name: &str, default: &str) -> String {
        self.get(name).and_then(Value::as_str).unwrap_or(default).to_string()
    }

    /// Float array field into `out` (elements not given are left alone).
    pub fn floats_into(&self, name: &str, out: &mut [f32]) {
        if let Some(Value::Array(a)) = self.get(name) {
            for (o, v) in out.iter_mut().zip(a) {
                if let Some(f) = v.as_float() {
                    *o = f;
                }
            }
        }
    }

    /// Sub-structure field.
    pub fn substruct(&self, name: &str) -> Option<&StructValue> {
        match self.get(name) {
            Some(Value::Struct(s)) => Some(s),
            _ => None,
        }
    }
}

/// `FindField`.
fn find_field(defs: &'static [FieldDef], name: &str) -> Option<&'static FieldDef> {
    defs.iter().find(|f| f.name == name)
}

/// `ReadNumber`: an optionally negative number checked against the
/// field's type and bounds. As in 1.32, `FT_INT` fields are limited to the
/// 16-bit range and integer arithmetic is 32-bit.
fn read_number(source: &mut Source, imp: &mut dyn BotImport, fd: &FieldDef) -> Option<Value> {
    let mut token = source.expect_any_token(imp)?;
    let mut negative = false;
    if token.kind == TT_PUNCTUATION {
        if fd.kind & FT_UNSIGNED != 0 {
            source.source_error(&format!("expected unsigned value, found {}", token.string));
            return None;
        }
        if token.string != "-" {
            source.source_error(&format!("unexpected punctuation {}", token.string));
            return None;
        }
        negative = true;
        token = source.expect_any_token(imp)?;
    }
    if token.kind != TT_NUMBER {
        source.source_error(&format!("expected number, found {}", token.string));
        return None;
    }
    let ftype = fd.kind & FT_TYPE;
    if token.subtype & TT_FLOAT != 0 {
        if ftype != FT_FLOAT {
            source.source_error("unexpected float");
            return None;
        }
        let mut floatval = token.floatvalue;
        if negative {
            floatval = -floatval;
        }
        if fd.kind & FT_BOUNDED != 0 && (floatval < fd.floatmin as f64 || floatval > fd.floatmax as f64) {
            source.source_error(&format!("float out of range [{:.6}, {:.6}]", fd.floatmin, fd.floatmax));
            return None;
        }
        return Some(Value::Float(floatval as f32));
    }
    let mut intval = token.intvalue as i32;
    if negative {
        intval = intval.wrapping_neg();
    }
    if ftype == FT_CHAR || ftype == FT_INT {
        let unsigned = fd.kind & FT_UNSIGNED != 0;
        let (mut intmin, mut intmax): (i32, i32) = match (ftype == FT_CHAR, unsigned) {
            (true, true) => (0, 255),
            (true, false) => (-128, 127),
            (false, true) => (0, 65535),
            (false, false) => (-32768, 32767),
        };
        if fd.kind & FT_BOUNDED != 0 {
            intmin = (intmin as f32).max(fd.floatmin) as i32;
            intmax = (intmax as f32).min(fd.floatmax) as i32;
        }
        if intval < intmin || intval > intmax {
            source.source_error(&format!("value {intval} out of range [{intmin}, {intmax}]"));
            return None;
        }
    } else if ftype == FT_FLOAT
        && fd.kind & FT_BOUNDED != 0
        && ((intval as f32) < fd.floatmin || (intval as f32) > fd.floatmax)
    {
        source.source_error(&format!("value {intval} out of range [{:.6}, {:.6}]", fd.floatmin, fd.floatmax));
        return None;
    }
    Some(match ftype {
        FT_CHAR => Value::Char(intval as u8),
        FT_FLOAT => Value::Float(intval as f32),
        _ => Value::Int(intval),
    })
}

/// `ReadChar`: a literal such as `'a'` or a number.
fn read_char(source: &mut Source, imp: &mut dyn BotImport, fd: &FieldDef) -> Option<Value> {
    let token = source.expect_any_token(imp)?;
    if token.kind == TT_LITERAL {
        let mut s = token.string;
        strip_single_quotes(&mut s);
        let c = s.chars().next().map_or(0, |c| c as u32 as u8);
        return Some(Value::Char(c));
    }
    source.unread_last_token();
    read_number(source, imp, fd)
}

/// `ReadString`: a quoted string, cut to `MAX_STRINGFIELD - 1` characters
/// (ioq3 fix: `Q_strncpyz` instead of `strncpy` plus a manual NUL).
fn read_string(source: &mut Source, imp: &mut dyn BotImport) -> Option<Value> {
    let mut token = source.expect_token_type(imp, TT_STRING, 0)?;
    strip_double_quotes(&mut token.string);
    let s: String = token.string.chars().take(MAX_STRINGFIELD - 1).collect();
    Some(Value::String(s))
}

/// `ReadStructure`: reads a `{ name value ... }` block. Array fields are
/// written `{ v, v, ... }` with at most `maxarray` elements. `None` on
/// error (already printed).
pub fn read_structure(source: &mut Source, imp: &mut dyn BotImport, def: &'static StructDef) -> Option<StructValue> {
    let mut value = StructValue::new();
    read_structure_into(source, imp, def, &mut value).then_some(value)
}

/// [`read_structure`] into an existing value: fields in the block replace
/// those already there.
///
/// Unlike C, an error inside a sub-structure fails the whole read (C
/// ignored the result and carried on).
pub fn read_structure_into(
    source: &mut Source,
    imp: &mut dyn BotImport,
    def: &'static StructDef,
    out: &mut StructValue,
) -> bool {
    if !source.expect_token_string(imp, "{") {
        return false;
    }
    loop {
        let Some(token) = source.expect_any_token(imp) else { return false };
        if token.string == "}" {
            break;
        }
        let Some(fd) = find_field(def.fields, &token.string) else {
            source.source_error(&format!("unknown structure field {}", token.string));
            return false;
        };
        let is_array = fd.kind & FT_ARRAY != 0;
        let mut num = if is_array {
            if !source.expect_token_string(imp, "{") {
                return false;
            }
            fd.maxarray
        } else {
            1
        };
        let mut elements = Vec::new();
        while num > 0 {
            num -= 1;
            if is_array && source.check_token_string(imp, "}") {
                break;
            }
            let v = match fd.kind & FT_TYPE {
                FT_CHAR => read_char(source, imp, fd),
                FT_INT | FT_FLOAT => read_number(source, imp, fd),
                FT_STRING => read_string(source, imp),
                FT_STRUCT => match fd.substruct {
                    Some(sub) => read_structure(source, imp, sub).map(Value::Struct),
                    None => {
                        source.source_error("BUG: no sub structure defined");
                        None
                    }
                },
                // unknown types read nothing, as in C
                _ => {
                    elements.push(None);
                    if !is_array {
                        break;
                    }
                    continue;
                }
            };
            let Some(v) = v else { return false };
            elements.push(Some(v));
            if is_array {
                let Some(t) = source.expect_any_token(imp) else { return false };
                if t.string == "}" {
                    break;
                }
                if t.string != "," {
                    source.source_error(&format!("expected a comma, found {}", t.string));
                    return false;
                }
            }
        }
        let mut elements: Vec<Value> = elements.into_iter().flatten().collect();
        if is_array {
            out.set(fd.name, Value::Array(elements));
        } else if let Some(v) = elements.pop() {
            out.set(fd.name, v);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::precomp::testimport::MemImport;

    static VEC: StructDef = StructDef { fields: &[FieldDef::new("x", FT_FLOAT), FieldDef::new("y", FT_FLOAT)] };

    static WEAPON: StructDef = StructDef {
        fields: &[
            FieldDef::new("number", FT_INT),
            FieldDef::new("name", FT_STRING),
            FieldDef::new("speed", FT_FLOAT),
            FieldDef::array("offset", FT_FLOAT, 3),
            FieldDef::new("letter", FT_CHAR),
            FieldDef::bounded("gravity", FT_FLOAT, 0.0, 1.0),
            FieldDef::new("count", FT_INT | FT_UNSIGNED),
            FieldDef::structure("dir", &VEC),
        ],
    };

    fn read(text: &str) -> Option<StructValue> {
        let mut imp = MemImport::default();
        let mut src = Source::load_memory(text, "t");
        read_structure(&mut src, &mut imp, &WEAPON)
    }

    #[test]
    fn reads_fields() {
        let v = read(
            "#define IDX 3\n{ number IDX name \"Rocket Launcher\" speed 900 offset {1, -2.5, 3} \
             letter 'r' gravity 0.5 count 7 dir { x 1 y -1 } }",
        )
        .unwrap();
        assert_eq!(v.int_or("number", 0), 3);
        assert_eq!(v.string_or("name", ""), "Rocket Launcher");
        assert_eq!(v.get("speed"), Some(&Value::Float(900.0)));
        let mut off = [0.0; 3];
        v.floats_into("offset", &mut off);
        assert_eq!(off, [1.0, -2.5, 3.0]);
        assert_eq!(v.get("letter"), Some(&Value::Char(b'r')));
        assert_eq!(v.float_or("gravity", 0.0), 0.5);
        assert_eq!(v.int_or("count", 0), 7);
        assert_eq!(v.substruct("dir").unwrap().float_or("y", 0.0), -1.0);
        assert_eq!(v.float_or("missing", 2.0), 2.0);
    }

    #[test]
    fn short_arrays_and_long_strings() {
        let long = "x".repeat(100);
        let v = read(&format!("{{ offset {{ 4 }} name \"{long}\" }}")).unwrap();
        assert_eq!(v.get("offset"), Some(&Value::Array(vec![Value::Float(4.0)])));
        assert_eq!(v.string_or("name", "").len(), MAX_STRINGFIELD - 1);
        let v = read("{ offset { } }").unwrap();
        assert_eq!(v.get("offset"), Some(&Value::Array(vec![])));
    }

    #[test]
    fn errors() {
        assert!(read("{ bogus 1 }").is_none());
        assert!(read("{ number 1.5 }").is_none());
        assert!(read("{ number 40000 }").is_none());
        assert!(read("{ gravity 2.0 }").is_none());
        assert!(read("{ count -1 }").is_none());
        assert!(read("{ name 5 }").is_none());
        assert!(read("{ offset { 1 2 } }").is_none());
        assert!(read("number 1").is_none());
        assert!(read("{ number 1").is_none());
    }

    /// Reads retail weapons.c with the field tables of `be_ai_weap.c`.
    #[test]
    fn retail_weapons() {
        static WEAPONINFO: StructDef = StructDef {
            fields: &[
                FieldDef::new("number", FT_INT),
                FieldDef::new("name", FT_STRING),
                FieldDef::new("level", FT_INT),
                FieldDef::new("model", FT_STRING),
                FieldDef::new("weaponindex", FT_INT),
                FieldDef::new("flags", FT_INT),
                FieldDef::new("projectile", FT_STRING),
                FieldDef::new("numprojectiles", FT_INT),
                FieldDef::new("hspread", FT_FLOAT),
                FieldDef::new("vspread", FT_FLOAT),
                FieldDef::new("speed", FT_FLOAT),
                FieldDef::new("acceleration", FT_FLOAT),
                FieldDef::array("recoil", FT_FLOAT, 3),
                FieldDef::array("offset", FT_FLOAT, 3),
                FieldDef::array("angleoffset", FT_FLOAT, 3),
                FieldDef::new("extrazvelocity", FT_FLOAT),
                FieldDef::new("ammoamount", FT_INT),
                FieldDef::new("ammoindex", FT_INT),
                FieldDef::new("activate", FT_FLOAT),
                FieldDef::new("reload", FT_FLOAT),
                FieldDef::new("spinup", FT_FLOAT),
                FieldDef::new("spindown", FT_FLOAT),
            ],
        };
        static PROJECTILEINFO: StructDef = StructDef {
            fields: &[
                FieldDef::new("name", FT_STRING),
                FieldDef::new("model", FT_STRING),
                FieldDef::new("flags", FT_INT),
                FieldDef::new("gravity", FT_FLOAT),
                FieldDef::new("damage", FT_INT),
                FieldDef::new("radius", FT_FLOAT),
                FieldDef::new("visdamage", FT_INT),
                FieldDef::new("damagetype", FT_INT),
                FieldDef::new("healthinc", FT_INT),
                FieldDef::new("push", FT_FLOAT),
                FieldDef::new("detonation", FT_FLOAT),
                FieldDef::new("bounce", FT_FLOAT),
                FieldDef::new("bouncefric", FT_FLOAT),
                FieldDef::new("bouncestop", FT_FLOAT),
            ],
        };
        let pak =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build/baseq3/pak0.pk3");
        let Ok(zip) = q3_common::fs::pk3::ZipArchive::open(&pak) else { return };
        let mut imp = MemImport {
            reader: Some(Box::new(move |name: &str| zip.find(name).and_then(|e| zip.read(e).ok()))),
            ..Default::default()
        };
        // includes are opened while reading, under the base folder of the time
        crate::precomp::set_base_folder("botfiles");
        let mut src = Source::load_file(&mut imp, "weapons.c").unwrap();
        let (mut weapons, mut projectiles) = (Vec::new(), Vec::new());
        while let Some(t) = src.read_token(&mut imp) {
            match t.string.as_str() {
                "weaponinfo" => weapons.push(read_structure(&mut src, &mut imp, &WEAPONINFO).unwrap()),
                "projectileinfo" => projectiles.push(read_structure(&mut src, &mut imp, &PROJECTILEINFO).unwrap()),
                other => panic!("unexpected {other}"),
            }
        }
        crate::precomp::set_base_folder("");
        assert_eq!(src.num_errors(), 0);
        assert_eq!(weapons.len() + projectiles.len(), 18);
        let rl = weapons.iter().find(|w| w.string_or("name", "") == "Rocket Launcher").unwrap();
        assert_eq!(rl.int_or("number", 0), 5);
        assert_eq!(rl.float_or("speed", 0.0), 900.0);
        assert_eq!(rl.string_or("projectile", ""), "rocket");
        let g = projectiles.iter().find(|p| p.string_or("name", "") == "gauntletdamage").unwrap();
        assert_eq!((g.int_or("damage", 0), g.int_or("damagetype", 0)), (50, 1));
    }

    #[test]
    fn into_keeps_defaults() {
        let mut imp = MemImport::default();
        let mut src = Source::load_memory("{ speed 5 offset { 9 } }", "t");
        let mut v = StructValue::new();
        v.set("number", Value::Int(11));
        v.set("offset", Value::Array(vec![Value::Float(1.0), Value::Float(2.0)]));
        assert!(read_structure_into(&mut src, &mut imp, &WEAPON, &mut v));
        assert_eq!(v.int_or("number", 0), 11);
        assert_eq!(v.float_or("speed", 0.0), 5.0);
        assert_eq!(v.get("offset"), Some(&Value::Array(vec![Value::Float(9.0), Value::Float(2.0)])));
    }
}
