//! The BSP side of the AAS: map entities and engine collision queries.
//!
//! Port of `code/botlib/be_aas_bspq3.c`. The traces and contents queries
//! forward to the engine ([`BotImport`]); the map's entity string is parsed
//! into key/value pairs that the reachability and goal code look up.

use q3_shared::math::Vec3;

use super::AasWorld;
use crate::{bot_print, BotImport, BspTrace, BLERR_NOERROR, PRT_ERROR, PRT_MESSAGE};

/// `MAX_BSPENTITIES`.
pub const MAX_BSPENTITIES: usize = 2048;
/// `MAX_EPAIRKEY`: buffer size the C callers use for epair values.
pub const MAX_EPAIRKEY: usize = 128;
/// `MAX_TOKEN` of the script parser.
const MAX_TOKEN: usize = 1024;

/// `bsp_entity_t`: the key/value pairs of one map entity, in file order.
/// C keeps them in a list with the newest pair first, so lookups search
/// from the end and the last duplicate key in the file wins.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BspEntity {
    pub epairs: Vec<(String, String)>,
}

/// `bsp_t`: the C `bspworld` global.
#[derive(Debug, Default)]
pub struct BspWorld {
    pub loaded: bool,
    /// The entity string (`dentdata`).
    pub dentdata: String,
    /// Entity 0 is a dummy; `entities.len()` is `numentities`.
    pub entities: Vec<BspEntity>,
}

/// `atoi`: optional whitespace and sign, then decimal digits; 0 when there
/// are none. Overflow wraps.
pub fn atoi(s: &str) -> i32 {
    let s = s.trim_start();
    let (neg, rest) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut v: i32 = 0;
    for c in rest.bytes().take_while(u8::is_ascii_digit) {
        v = v.wrapping_mul(10).wrapping_add((c - b'0') as i32);
    }
    if neg {
        v.wrapping_neg()
    } else {
        v
    }
}

/// `strtod` on the longest numeric prefix of `s` (after whitespace):
/// the value and the remaining text, or `None` when no number starts here.
pub fn strtod_prefix(s: &str) -> Option<(f64, &str)> {
    let t = s.trim_start();
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut digits = i - int_start;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let f = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        digits += i - f;
    }
    if digits == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            i = j;
        }
    }
    let v = t[..i].parse::<f64>().ok()?;
    Some((v, &t[i..]))
}

/// `atof`: [`strtod_prefix`] or 0.
pub fn atof(s: &str) -> f64 {
    strtod_prefix(s).map_or(0.0, |(v, _)| v)
}

/// A token of the entity string.
enum Tok {
    /// A double-quoted string, quotes stripped.
    Str(String),
    /// Anything else (`{`, `}`, or a bare word).
    Other(String),
}

/// A minimal tokenizer for the entity string, standing in for `l_script`
/// with the flags `AAS_ParseBSPEntities` sets (`SCFL_NOSTRINGWHITESPACES |
/// SCFL_NOSTRINGESCAPECHARS`): whitespace and `//` / `/* */` comments are
/// skipped, strings are double-quoted with no escapes and no concatenation,
/// may not contain a newline, and are limited to `MAX_TOKEN`; `{` and `}`
/// are single-character tokens; anything else is read as a bare word.
struct EntTokenizer<'a> {
    s: &'a [u8],
    pos: usize,
    line: i32,
}

impl<'a> EntTokenizer<'a> {
    fn new(s: &'a str) -> Self {
        EntTokenizer { s: s.as_bytes(), pos: 0, line: 1 }
    }

    /// `ScriptError`.
    fn error(&self, msg: &str) {
        bot_print!(PRT_ERROR, "file entdata, line {}: {}\n", self.line, msg);
    }

    fn skip_white(&mut self) {
        let s = self.s;
        loop {
            while self.pos < s.len() && s[self.pos] <= b' ' {
                if s[self.pos] == b'\n' {
                    self.line += 1;
                }
                self.pos += 1;
            }
            if self.pos + 1 < s.len() && s[self.pos] == b'/' && s[self.pos + 1] == b'/' {
                while self.pos < s.len() && s[self.pos] != b'\n' {
                    self.pos += 1;
                }
                continue;
            }
            if self.pos + 1 < s.len() && s[self.pos] == b'/' && s[self.pos + 1] == b'*' {
                self.pos += 2;
                while self.pos < s.len() && !(s[self.pos] == b'*' && s.get(self.pos + 1) == Some(&b'/')) {
                    if s[self.pos] == b'\n' {
                        self.line += 1;
                    }
                    self.pos += 1;
                }
                self.pos = (self.pos + 2).min(s.len());
                continue;
            }
            break;
        }
    }

    /// `PS_ReadToken`: `Ok(None)` at the end, `Err(())` after a script error.
    fn next(&mut self) -> Result<Option<Tok>, ()> {
        self.skip_white();
        let s = self.s;
        if self.pos >= s.len() {
            return Ok(None);
        }
        let c = s[self.pos];
        if c == b'"' {
            self.pos += 1;
            let start = self.pos;
            loop {
                // the leading quote counts towards the length, as in C
                if self.pos - start + 1 >= MAX_TOKEN - 2 {
                    self.error(&format!("string longer than MAX_TOKEN = {MAX_TOKEN}"));
                    return Err(());
                }
                match s.get(self.pos) {
                    None | Some(0) => {
                        self.error("missing trailing quote");
                        return Err(());
                    }
                    Some(b'\n') => {
                        let partial = String::from_utf8_lossy(&s[start - 1..self.pos]).into_owned();
                        self.error(&format!("newline inside string {partial}"));
                        return Err(());
                    }
                    Some(b'"') => break,
                    Some(_) => self.pos += 1,
                }
            }
            let text = String::from_utf8_lossy(&s[start..self.pos]).into_owned();
            self.pos += 1;
            return Ok(Some(Tok::Str(text)));
        }
        if c == b'{' || c == b'}' {
            self.pos += 1;
            return Ok(Some(Tok::Other((c as char).to_string())));
        }
        let start = self.pos;
        while self.pos < s.len() && s[self.pos] > b' ' && !matches!(s[self.pos], b'"' | b'{' | b'}') {
            self.pos += 1;
        }
        Ok(Some(Tok::Other(String::from_utf8_lossy(&s[start..self.pos]).into_owned())))
    }
}

impl AasWorld {
    /// `AAS_Trace`: a box trace through the engine's world.
    #[allow(clippy::too_many_arguments)]
    pub fn trace(
        &self,
        imp: &mut dyn BotImport,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        passent: i32,
        contentmask: i32,
    ) -> BspTrace {
        imp.trace(start, mins, maxs, end, passent, contentmask)
    }

    /// `AAS_PointContents`.
    pub fn point_contents(&self, imp: &mut dyn BotImport, point: Vec3) -> i32 {
        imp.point_contents(point)
    }

    /// `AAS_EntityCollision`: traces against entity `entnum` only and, if
    /// that hits earlier than `trace` so far, replaces `trace` (an in/out
    /// parameter, as in C) and returns true.
    #[allow(clippy::too_many_arguments)]
    pub fn entity_collision(
        &self,
        imp: &mut dyn BotImport,
        entnum: i32,
        start: Vec3,
        boxmins: Vec3,
        boxmaxs: Vec3,
        end: Vec3,
        contentmask: i32,
        trace: &mut BspTrace,
    ) -> bool {
        let enttrace = imp.entity_trace(start, boxmins, boxmaxs, end, entnum, contentmask);
        if enttrace.fraction < trace.fraction {
            *trace = enttrace;
            return true;
        }
        false
    }

    /// `AAS_inPVS`.
    pub fn in_pvs(&self, imp: &mut dyn BotImport, p1: Vec3, p2: Vec3) -> bool {
        imp.in_pvs(p1, p2)
    }

    /// `AAS_inPHS`: always true (not implemented in the botlib).
    pub fn in_phs(&self, _p1: Vec3, _p2: Vec3) -> bool {
        true
    }

    /// `AAS_BSPModelMinsMaxsOrigin`: `(mins, maxs, origin)` of inline model
    /// `modelnum` rotated by `angles`.
    pub fn bsp_model_mins_maxs_origin(&self, imp: &mut dyn BotImport, modelnum: i32, angles: Vec3) -> (Vec3, Vec3, Vec3) {
        imp.bsp_model_mins_maxs_origin(modelnum, angles)
    }

    /// `AAS_UnlinkFromBSPLeaves`: empty in the botlib, kept for the callers.
    pub fn unlink_from_bsp_leaves(&mut self, _leaves: Option<usize>) {}

    /// `AAS_BSPLinkEntity`: empty in the botlib (no BSP leaf links).
    pub fn bsp_link_entity(&mut self, _absmins: Vec3, _absmaxs: Vec3, _entnum: i32, _modelnum: i32) -> Option<usize> {
        None
    }

    /// `AAS_BoxEntities`: empty in the botlib.
    pub fn box_entities(&self, _absmins: Vec3, _absmaxs: Vec3, _maxcount: i32) -> Vec<i32> {
        Vec::new()
    }

    /// `AAS_BSPTraceLight`: not implemented in the botlib.
    pub fn bsp_trace_light(&self, _start: Vec3, _end: Vec3) -> Option<(Vec3, i32, i32, i32)> {
        None
    }

    /// `AAS_NextBSPEntity`: the entity after `ent`, or 0 after the last.
    pub fn next_bsp_entity(&self, ent: i32) -> i32 {
        let ent = ent.wrapping_add(1);
        if ent >= 1 && (ent as usize) < self.bsp.entities.len() {
            ent
        } else {
            0
        }
    }

    /// `AAS_BSPEntityInRange`.
    pub fn bsp_entity_in_range(&self, ent: i32) -> bool {
        if ent <= 0 || ent as usize >= self.bsp.entities.len() {
            bot_print!(PRT_MESSAGE, "bsp entity out of range\n");
            return false;
        }
        true
    }

    /// `AAS_ValueForBSPEpairKey`: the value of `key` (case-sensitive) on
    /// entity `ent`, or `None` (C: false and an empty string).
    ///
    /// Deviation: the C `size` truncation is left to the caller; the full
    /// value is returned.
    pub fn value_for_bsp_epair_key(&self, ent: i32, key: &str) -> Option<String> {
        if !self.bsp_entity_in_range(ent) {
            return None;
        }
        self.bsp.entities[ent as usize].epairs.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    /// `AAS_VectorForBSPEpairKey`: up to three numbers from the value
    /// (`sscanf("%lf %lf %lf")`, missing ones are 0).
    pub fn vector_for_bsp_epair_key(&self, ent: i32, key: &str) -> Option<Vec3> {
        let buf = self.value_for_bsp_epair_key(ent, key)?;
        let buf: String = buf.chars().take(MAX_EPAIRKEY - 1).collect();
        let mut v = [0.0f64; 3];
        let mut rest = buf.as_str();
        for x in &mut v {
            match strtod_prefix(rest) {
                Some((val, r)) => {
                    *x = val;
                    rest = r;
                }
                None => break,
            }
        }
        Some(Vec3([v[0] as f32, v[1] as f32, v[2] as f32]))
    }

    /// `AAS_FloatForBSPEpairKey`: `atof` of the value.
    pub fn float_for_bsp_epair_key(&self, ent: i32, key: &str) -> Option<f32> {
        self.value_for_bsp_epair_key(ent, key).map(|v| atof(&v) as f32)
    }

    /// `AAS_IntForBSPEpairKey`: `atoi` of the value.
    pub fn int_for_bsp_epair_key(&self, ent: i32, key: &str) -> Option<i32> {
        self.value_for_bsp_epair_key(ent, key).map(|v| atoi(&v))
    }

    /// `AAS_FreeBSPEntities`.
    pub fn free_bsp_entities(&mut self) {
        self.bsp.entities.clear();
    }

    /// `AAS_ParseBSPEntities`: splits the entity string into entities of
    /// key/value pairs. On a syntax error all entities are dropped.
    pub fn parse_bsp_entities(&mut self) {
        let data = std::mem::take(&mut self.bsp.dentdata);
        let ok = Self::parse_entity_string(&data, &mut self.bsp.entities);
        self.bsp.dentdata = data;
        if !ok {
            self.free_bsp_entities();
        }
    }

    fn parse_entity_string(data: &str, entities: &mut Vec<BspEntity>) -> bool {
        let mut script = EntTokenizer::new(data);
        entities.clear();
        entities.push(BspEntity::default());
        loop {
            let tok = match script.next() {
                Ok(Some(t)) => t,
                Ok(None) => return true,
                Err(()) => return false,
            };
            match tok {
                Tok::Other(ref s) if s == "{" => {}
                Tok::Other(s) | Tok::Str(s) => {
                    script.error(&format!("invalid {s}"));
                    return false;
                }
            }
            if entities.len() >= MAX_BSPENTITIES {
                bot_print!(PRT_MESSAGE, "too many entities in BSP file\n");
                return true;
            }
            let mut ent = BspEntity::default();
            let mut closed = false;
            loop {
                let key = match script.next() {
                    Ok(Some(Tok::Other(s))) if s == "}" => {
                        closed = true;
                        break;
                    }
                    Ok(Some(Tok::Str(s))) => s,
                    Ok(Some(Tok::Other(s))) => {
                        script.error(&format!("invalid {s}"));
                        return false;
                    }
                    Ok(None) => break,
                    Err(()) => return false,
                };
                // `PS_ExpectTokenType(script, TT_STRING, ...)`
                let value = match script.next() {
                    Ok(Some(Tok::Str(s))) => s,
                    Ok(Some(Tok::Other(s))) => {
                        script.error(&format!("expected a string, found {s}"));
                        return false;
                    }
                    Ok(None) => {
                        script.error("couldn't read expected token");
                        return false;
                    }
                    Err(()) => return false,
                };
                ent.epairs.push((key, value));
            }
            entities.push(ent);
            if !closed {
                script.error("missing }");
                return false;
            }
        }
    }

    /// `AAS_DumpBSPData`.
    pub fn dump_bsp_data(&mut self) {
        self.bsp = BspWorld::default();
    }

    /// `AAS_LoadBSPFile`: fetches and parses the map's entity string.
    pub fn load_bsp_file(&mut self, imp: &mut dyn BotImport) -> i32 {
        self.dump_bsp_data();
        let mut data = imp.bsp_entity_data();
        // C copies up to the terminating NUL
        if let Some(n) = data.find('\0') {
            data.truncate(n);
        }
        self.bsp.dentdata = data;
        self.parse_bsp_entities();
        self.bsp.loaded = true;
        BLERR_NOERROR
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_entities() {
        let mut aas = AasWorld::default();
        aas.bsp.dentdata = "{\n\"classname\" \"worldspawn\"\n}\n// c\n{ \"origin\" \"1 -2.5 3e1\" \"spawnflags\" \"5\" \
                            \"spawnflags\" \"7\" }"
            .into();
        aas.parse_bsp_entities();
        assert_eq!(aas.bsp.entities.len(), 3);
        assert_eq!(aas.next_bsp_entity(0), 1);
        assert_eq!(aas.next_bsp_entity(2), 0);
        assert_eq!(aas.value_for_bsp_epair_key(1, "classname").as_deref(), Some("worldspawn"));
        assert_eq!(aas.vector_for_bsp_epair_key(2, "origin"), Some(Vec3([1.0, -2.5, 30.0])));
        assert_eq!(aas.int_for_bsp_epair_key(2, "spawnflags"), Some(7));
        assert_eq!(aas.float_for_bsp_epair_key(2, "missing"), None);
        assert_eq!(aas.value_for_bsp_epair_key(3, "classname"), None);

        aas.bsp.dentdata = "{ \"a\" \"b\" } { \"a\" }".into();
        aas.parse_bsp_entities();
        assert!(aas.bsp.entities.is_empty());
    }

    #[test]
    fn number_parsing() {
        assert_eq!(atoi("  -12x"), -12);
        assert_eq!(atoi("x"), 0);
        assert_eq!(atof("1.5e2 3"), 150.0);
        assert_eq!(atof(".5"), 0.5);
        assert_eq!(atof("abc"), 0.0);
    }
}
