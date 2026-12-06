//! Bot library variables.
//!
//! Port of `code/botlib/l_libvar.c`: a small name → string/value store the
//! engine fills through `BotLibVarSet` (the `bot_*` cvars) and the botlib
//! reads.

/// `libvar_t`.
#[derive(Debug, Clone, PartialEq)]
struct LibVar {
    name: String,
    string: String,
    value: f32,
    modified: bool,
}

/// The library variables (`libvarlist`).
#[derive(Debug, Clone, Default)]
pub struct LibVars {
    vars: Vec<LibVar>,
}

/// `LibVarStringValue`: the value of a string made only of digits and at
/// most one dot; anything else is 0.
pub fn string_value(s: &str) -> f32 {
    let mut dotfound = 0i32;
    let mut value: f32 = 0.0;
    let mut chars = s.bytes().peekable();
    while let Some(mut c) = chars.next() {
        if !c.is_ascii_digit() {
            if dotfound != 0 || c != b'.' {
                return 0.0;
            }
            dotfound = 10;
            match chars.next() {
                Some(n) => c = n,
                // a trailing dot: C reads past the terminator here
                // (undefined behaviour); take the integer part
                None => return value,
            }
        }
        let d = c as i32 - b'0' as i32;
        if dotfound != 0 {
            value += d as f32 / dotfound as f32;
            dotfound = dotfound.wrapping_mul(10);
        } else {
            // `value * 10.0` is a double expression in C
            value = (value as f64 * 10.0 + d as f64) as f32;
        }
    }
    value
}

impl LibVars {
    pub fn new() -> Self {
        Self::default()
    }

    /// `LibVarGet`.
    fn find(&self, name: &str) -> Option<&LibVar> {
        self.vars.iter().find(|v| v.name.eq_ignore_ascii_case(name))
    }

    fn find_mut(&mut self, name: &str) -> Option<&mut LibVar> {
        self.vars.iter_mut().find(|v| v.name.eq_ignore_ascii_case(name))
    }

    /// `LibVarGetString`: the string, or "" if the variable doesn't exist.
    pub fn get_string(&self, name: &str) -> String {
        self.find(name).map(|v| v.string.clone()).unwrap_or_default()
    }

    /// `LibVarGetValue`: the value, or 0 if the variable doesn't exist.
    pub fn get_value(&self, name: &str) -> f32 {
        self.find(name).map_or(0.0, |v| v.value)
    }

    /// `LibVar`: creates the variable with `value` if it doesn't exist.
    fn ensure(&mut self, name: &str, value: &str) -> &mut LibVar {
        if let Some(i) = self.vars.iter().position(|v| v.name.eq_ignore_ascii_case(name)) {
            return &mut self.vars[i];
        }
        // new variables go to the front of the list, as in C
        self.vars.insert(
            0,
            LibVar { name: name.to_string(), string: value.to_string(), value: string_value(value), modified: true },
        );
        &mut self.vars[0]
    }

    /// `LibVarString`: the string, creating the variable with `value`.
    pub fn string(&mut self, name: &str, value: &str) -> String {
        self.ensure(name, value).string.clone()
    }

    /// `LibVarValue`: the value, creating the variable with `value`.
    pub fn value(&mut self, name: &str, value: &str) -> f32 {
        self.ensure(name, value).value
    }

    /// `LibVarSet`.
    pub fn set(&mut self, name: &str, value: &str) {
        let v = self.ensure(name, value);
        v.string = value.to_string();
        v.value = string_value(value);
        v.modified = true;
    }

    /// `LibVarChanged`.
    pub fn changed(&self, name: &str) -> bool {
        self.find(name).is_some_and(|v| v.modified)
    }

    /// `LibVarSetNotModified`.
    pub fn set_not_modified(&mut self, name: &str) {
        if let Some(v) = self.find_mut(name) {
            v.modified = false;
        }
    }

    /// `LibVarDeAllocAll`.
    pub fn clear(&mut self) {
        self.vars.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        assert_eq!(string_value("100"), 100.0);
        assert_eq!(string_value("0.5"), 0.5);
        assert_eq!(string_value("-1"), 0.0);
        assert_eq!(string_value("1e3"), 0.0);
        let mut v = LibVars::new();
        assert_eq!(v.value("bot_thinktime", "100"), 100.0);
        assert!(v.changed("BOT_THINKTIME"));
        v.set_not_modified("bot_thinktime");
        v.set("bot_thinktime", "50");
        assert_eq!(v.get_value("bot_thinktime"), 50.0);
        assert!(v.changed("bot_thinktime"));
        assert_eq!(v.get_string("missing"), "");
    }
}
