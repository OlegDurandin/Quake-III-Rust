//! Console variables (`cvar.c`).
//!
//! Subsystems keep a [`CvarRef`] to the variables they read every frame,
//! exactly as the C code keeps `cvar_t *` pointers; the values live in
//! cells so they can be read without access to the [`Cvars`] registry.

use std::cell::{Cell, Ref, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use q3_shared::strings::{atof, atoi, float_to_cvar_string};
use q3_shared::{com_dprintf, com_printf, info};

use crate::error::{ComError, Q3Result};

/// Cvar flags (`CVAR_*`).
pub mod flags {
    /// Saved to the config file.
    pub const ARCHIVE: u32 = 1;
    /// Sent to the server on connect or change.
    pub const USERINFO: u32 = 2;
    /// Sent in response to front end requests.
    pub const SERVERINFO: u32 = 4;
    /// Duplicated on all clients.
    pub const SYSTEMINFO: u32 = 8;
    /// Can't be changed from the console at all; only set on the command line.
    pub const INIT: u32 = 16;
    /// Only changes when the code next calls `get`, so it can't be changed
    /// while a game is running.
    pub const LATCH: u32 = 32;
    /// Display only, cannot be set by the user at all.
    pub const ROM: u32 = 64;
    /// Created by a set command.
    pub const USER_CREATED: u32 = 128;
    /// Can be set even when cheats are disabled, but is not archived.
    pub const TEMP: u32 = 256;
    /// Can not be changed if cheats are disabled.
    pub const CHEAT: u32 = 512;
    /// Not cleared by `cvar_restart`.
    pub const NORESTART: u32 = 1024;
}

pub const MAX_CVARS: usize = 1024;

/// A console variable.
#[derive(Debug)]
pub struct Cvar {
    name: String,
    string: RefCell<String>,
    reset_string: RefCell<String>,
    latched_string: RefCell<Option<String>>,
    flags: Cell<u32>,
    modified: Cell<bool>,
    modification_count: Cell<i32>,
    value: Cell<f32>,
    integer: Cell<i32>,
    /// Set when `cvar_restart` throws out a user-created variable; the slot
    /// stays allocated because VM handles index the table.
    cleared: Cell<bool>,
}

pub type CvarRef = Rc<Cvar>;

impl Cvar {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn string(&self) -> Ref<'_, String> {
        self.string.borrow()
    }

    pub fn reset_string(&self) -> Ref<'_, String> {
        self.reset_string.borrow()
    }

    pub fn latched_string(&self) -> Option<String> {
        self.latched_string.borrow().clone()
    }

    pub fn integer(&self) -> i32 {
        self.integer.get()
    }

    pub fn value(&self) -> f32 {
        self.value.get()
    }

    /// True if non-zero (the common `cvar->integer` truth test).
    pub fn is_set(&self) -> bool {
        self.integer.get() != 0
    }

    pub fn flags(&self) -> u32 {
        self.flags.get()
    }

    pub fn add_flags(&self, f: u32) {
        self.flags.set(self.flags.get() | f);
    }

    pub fn modified(&self) -> bool {
        self.modified.get()
    }

    pub fn set_modified(&self, m: bool) {
        self.modified.set(m);
    }

    pub fn modification_count(&self) -> i32 {
        self.modification_count.get()
    }

    pub fn is_cleared(&self) -> bool {
        self.cleared.get()
    }

    fn set_string_raw(&self, value: &str) {
        *self.string.borrow_mut() = value.to_owned();
        self.value.set(atof(value));
        self.integer.set(atoi(value));
    }
}

/// `Cvar_ValidateString`: names may not contain `\`, `"` or `;`.
fn validate_string(s: &str) -> bool {
    !s.contains('\\') && !s.contains('"') && !s.contains(';')
}

/// The cvar registry.
#[derive(Debug, Default)]
pub struct Cvars {
    /// In creation order; VM handles are indexes into this table.
    vars: Vec<CvarRef>,
    by_name: HashMap<String, usize>,
    /// Union of the flags of every cvar changed since last cleared
    /// (`cvar_modifiedFlags`).
    pub modified_flags: u32,
    cheats: Option<CvarRef>,
}

impl Cvars {
    /// `Cvar_Init`: creates the registry and `sv_cheats`.
    pub fn new() -> Self {
        let mut c = Self::default();
        let cheats = c.get("sv_cheats", "1", flags::ROM | flags::SYSTEMINFO);
        c.cheats = Some(cheats);
        c
    }

    fn key(name: &str) -> String {
        name.to_ascii_lowercase()
    }

    /// `Cvar_FindVar`.
    pub fn find(&self, name: &str) -> Option<&CvarRef> {
        self.by_name.get(&Self::key(name)).map(|&i| &self.vars[i])
    }

    /// Variables, newest first (the order of the C linked list).
    pub fn iter(&self) -> impl Iterator<Item = &CvarRef> {
        self.vars.iter().rev().filter(|v| !v.is_cleared())
    }

    pub fn num_indexes(&self) -> usize {
        self.vars.len()
    }

    pub fn variable_value(&self, name: &str) -> f32 {
        self.find(name).map_or(0.0, |v| v.value())
    }

    pub fn variable_integer(&self, name: &str) -> i32 {
        self.find(name).map_or(0, |v| v.integer())
    }

    pub fn variable_string(&self, name: &str) -> String {
        self.find(name).map(|v| v.string().clone()).unwrap_or_default()
    }

    /// `Cvar_Get`: creates the variable if needed. An existing variable keeps
    /// its value; the flags are or'ed in and a latched value takes effect.
    pub fn get(&mut self, name: &str, value: &str, flags: u32) -> CvarRef {
        let name = if validate_string(name) {
            name
        } else {
            com_printf!("invalid cvar name string: {}\n", name);
            "BADNAME"
        };

        if let Some(var) = self.find(name).cloned() {
            // if the code is now specifying a variable that the user already
            // set a value for, take the new value as the reset value
            if var.flags() & flags::USER_CREATED != 0
                && flags & flags::USER_CREATED == 0
                && !value.is_empty()
            {
                var.flags.set(var.flags() & !flags::USER_CREATED);
                *var.reset_string.borrow_mut() = value.to_owned();
                // needs to be set so that cvars the game sets as
                // SERVERINFO get sent to clients
                self.modified_flags |= flags;
            }
            var.add_flags(flags);

            // only allow one non-empty reset string without a warning
            let reset_empty = var.reset_string().is_empty();
            if reset_empty {
                *var.reset_string.borrow_mut() = value.to_owned();
            } else if !value.is_empty() && *var.reset_string() != value {
                com_dprintf!(
                    "Warning: cvar \"{}\" given initial values: \"{}\" and \"{}\"\n",
                    name,
                    var.reset_string(),
                    value
                );
            }

            // if we have a latched string, take that value now
            let latched = var.latched_string.borrow_mut().take();
            if let Some(s) = latched {
                self.set2(name, Some(&s), true);
            }
            return var;
        }

        let var = Rc::new(Cvar {
            name: name.to_owned(),
            string: RefCell::new(value.to_owned()),
            reset_string: RefCell::new(value.to_owned()),
            latched_string: RefCell::new(None),
            flags: Cell::new(flags),
            modified: Cell::new(true),
            modification_count: Cell::new(1),
            value: Cell::new(atof(value)),
            integer: Cell::new(atoi(value)),
            cleared: Cell::new(false),
        });
        self.by_name.insert(Self::key(name), self.vars.len());
        self.vars.push(var.clone());
        var
    }

    /// `Cvar_Set2`. `value == None` resets to the default.
    pub fn set2(&mut self, name: &str, value: Option<&str>, force: bool) -> Option<CvarRef> {
        com_dprintf!("Cvar_Set2: {} {}\n", name, value.unwrap_or("(null)"));
        let name = if validate_string(name) {
            name
        } else {
            com_printf!("invalid cvar name string: {}\n", name);
            "BADNAME"
        };

        let Some(var) = self.find(name).cloned() else {
            let value = value?;
            let f = if force { 0 } else { flags::USER_CREATED };
            return Some(self.get(name, value, f));
        };

        let reset;
        let value = match value {
            Some(v) => v,
            None => {
                reset = var.reset_string().clone();
                &reset
            }
        };

        if *var.string() == value {
            return Some(var);
        }
        // note what types of cvars have been modified
        self.modified_flags |= var.flags();

        if !force {
            let f = var.flags();
            if f & flags::ROM != 0 {
                com_printf!("{} is read only.\n", name);
                return Some(var);
            }
            if f & flags::INIT != 0 {
                com_printf!("{} is write protected.\n", name);
                return Some(var);
            }
            if f & flags::LATCH != 0 {
                let mut latched = var.latched_string.borrow_mut();
                match latched.as_deref() {
                    Some(l) if l == value => return Some(var.clone()),
                    None if *var.string() == value => return Some(var.clone()),
                    _ => {}
                }
                com_printf!("{} will be changed upon restarting.\n", name);
                *latched = Some(value.to_owned());
                drop(latched);
                var.modified.set(true);
                var.modification_count.set(var.modification_count() + 1);
                return Some(var);
            }
            if f & flags::CHEAT != 0 && !self.cheats.as_ref().is_some_and(|c| c.is_set()) {
                com_printf!("{} is cheat protected.\n", name);
                return Some(var);
            }
        } else {
            *var.latched_string.borrow_mut() = None;
        }

        if *var.string() == value {
            return Some(var); // not changed
        }
        var.modified.set(true);
        var.modification_count.set(var.modification_count() + 1);
        var.set_string_raw(value);
        Some(var)
    }

    /// `Cvar_Set`: forced set.
    pub fn set(&mut self, name: &str, value: &str) {
        self.set2(name, Some(value), true);
    }

    /// `Cvar_SetLatched`: set as if from the console.
    pub fn set_latched(&mut self, name: &str, value: &str) {
        self.set2(name, Some(value), false);
    }

    /// `Cvar_SetValue`.
    pub fn set_value(&mut self, name: &str, value: f32) {
        self.set(name, &float_to_cvar_string(value));
    }

    /// `Cvar_Reset`.
    pub fn reset(&mut self, name: &str) {
        self.set2(name, None, false);
    }

    /// `Cvar_SetCheatState`: resets every cheat variable to its default.
    pub fn set_cheat_state(&mut self) {
        let cheat_vars: Vec<CvarRef> =
            self.iter().filter(|v| v.flags() & flags::CHEAT != 0).cloned().collect();
        for var in cheat_vars {
            // the LATCH|CHEAT vars might escape the reset here because of a
            // different latched string
            *var.latched_string.borrow_mut() = None;
            let reset = var.reset_string().clone();
            if *var.string() != reset {
                self.set(var.name(), &reset);
            }
        }
    }

    /// `Cvar_Command`: handles `<name>` and `<name> <value>` typed at the
    /// console. Returns false if `args[0]` is not a cvar.
    pub fn command(&mut self, args: &[String]) -> bool {
        let Some(name) = args.first() else { return false };
        let Some(v) = self.find(name).cloned() else { return false };
        if args.len() == 1 {
            com_printf!(
                "\"{}\" is:\"{}^7\" default:\"{}^7\"\n",
                v.name(),
                v.string(),
                v.reset_string()
            );
            if let Some(l) = v.latched_string() {
                com_printf!("latched: \"{}\"\n", l);
            }
            return true;
        }
        self.set2(v.name(), Some(&args[1]), false);
        true
    }

    /// `toggle <variable>`.
    pub fn cmd_toggle(&mut self, args: &[String]) {
        if args.len() != 2 {
            com_printf!("usage: toggle <variable>\n");
            return;
        }
        let v = self.variable_value(&args[1]) as i32;
        let v = i32::from(v == 0);
        self.set2(&args[1], Some(&v.to_string()), false);
    }

    /// `set <variable> <value...>`, `sets`, `setu`, `seta`: `extra_flag`
    /// is or'ed into the variable's flags (0 for plain `set`).
    pub fn cmd_set(&mut self, args: &[String], extra_flag: u32) {
        let usage = match extra_flag {
            flags::SERVERINFO => "sets",
            flags::USERINFO => "setu",
            flags::ARCHIVE => "seta",
            _ => "set",
        };
        if args.len() < 3 || (extra_flag != 0 && args.len() != 3) {
            com_printf!("usage: {} <variable> <value>\n", usage);
            return;
        }
        let mut combined = String::new();
        let mut l = 0;
        for (i, a) in args.iter().enumerate().skip(2) {
            // the C code measures strlen(argv + 1), i.e. one less than the length
            let len = a.len().saturating_sub(1);
            if l + len >= q3_shared::MAX_STRING_TOKENS - 2 {
                break;
            }
            combined.push_str(a);
            if i != args.len() - 1 {
                combined.push(' ');
            }
            l += len;
        }
        self.set2(&args[1], Some(&combined), false);
        if extra_flag != 0 {
            if let Some(v) = self.find(&args[1]) {
                v.add_flags(extra_flag);
            }
        }
    }

    /// `reset <variable>`.
    pub fn cmd_reset(&mut self, args: &[String]) {
        if args.len() != 2 {
            com_printf!("usage: reset <variable>\n");
            return;
        }
        self.reset(&args[1]);
    }

    /// `cvarlist [filter]`.
    pub fn cmd_list(&self, args: &[String]) {
        let pattern = args.get(1);
        let mut n = 0;
        for var in self.iter() {
            n += 1;
            if let Some(p) = pattern {
                if !q3_shared::strings::filter(p, var.name(), false) {
                    continue;
                }
            }
            let f = var.flags();
            let flag = |bit: u32, c: char| if f & bit != 0 { c } else { ' ' };
            com_printf!(
                "{}{}{}{}{}{}{} {} \"{}\"\n",
                flag(flags::SERVERINFO, 'S'),
                flag(flags::USERINFO, 'U'),
                flag(flags::ROM, 'R'),
                flag(flags::INIT, 'I'),
                flag(flags::ARCHIVE, 'A'),
                flag(flags::LATCH, 'L'),
                flag(flags::CHEAT, 'C'),
                var.name(),
                var.string()
            );
        }
        com_printf!("\n{} total cvars\n", n);
        com_printf!("{} cvar indexes\n", self.vars.len());
    }

    /// `cvar_restart`: resets all cvars to their hardcoded values.
    pub fn restart(&mut self) {
        let vars: Vec<CvarRef> = self.iter().cloned().collect();
        for var in vars {
            let f = var.flags();
            // don't mess with rom values, or some inter-module communication
            // will get broken (com_cl_running, etc)
            if f & (flags::ROM | flags::INIT | flags::NORESTART) != 0 {
                continue;
            }
            // throw out any variables the user created
            if f & flags::USER_CREATED != 0 {
                self.by_name.remove(&Self::key(var.name()));
                var.cleared.set(true);
                var.string.borrow_mut().clear();
                *var.latched_string.borrow_mut() = None;
                continue;
            }
            let reset = var.reset_string().clone();
            self.set(var.name(), &reset);
        }
    }

    /// `Cvar_WriteVariables`: `seta` lines for every archived variable.
    pub fn write_variables(&self, out: &mut String) {
        for var in self.iter() {
            if var.name().eq_ignore_ascii_case("cl_cdkey") {
                continue;
            }
            if var.flags() & flags::ARCHIVE != 0 {
                // write the latched value, even if it hasn't taken effect yet
                let value = var.latched_string().unwrap_or_else(|| var.string().clone());
                let line = format!("seta {} \"{}\"\n", var.name(), value);
                out.push_str(q3_shared::strings::truncate(&line, 1023));
            }
        }
    }

    fn info_string_impl(&self, bit: u32, big: bool) -> String {
        let mut s = String::new();
        // walk oldest last, like the C list, so prepending yields oldest first
        for var in self.iter() {
            if var.flags() & bit != 0 {
                let r = if big {
                    info::set_value_for_key_big(&mut s, var.name(), &var.string())
                } else {
                    info::set_value_for_key(&mut s, var.name(), &var.string())
                };
                if let Err(e) = r {
                    com_printf!("{}\n", e);
                }
            }
        }
        s
    }

    /// `Cvar_InfoString`.
    pub fn info_string(&self, bit: u32) -> String {
        self.info_string_impl(bit, false)
    }

    /// `Cvar_InfoString_Big`.
    pub fn info_string_big(&self, bit: u32) -> String {
        self.info_string_impl(bit, true)
    }

    /// The handle a VM uses to refer to a variable (`vmCvar_t.handle`).
    pub fn handle_of(&self, var: &CvarRef) -> usize {
        self.by_name.get(&Self::key(var.name())).copied().unwrap_or(0)
    }

    /// Looks a variable up by VM handle (`Cvar_Update`).
    pub fn by_handle(&self, handle: i32) -> Q3Result<&CvarRef> {
        usize::try_from(handle)
            .ok()
            .and_then(|h| self.vars.get(h))
            .ok_or_else(|| ComError::drop("Cvar_Update: handle out of range"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_and_set() {
        let mut c = Cvars::new();
        let v = c.get("sv_fps", "20", 0);
        assert_eq!(v.integer(), 20);
        c.set("SV_FPS", "30");
        assert_eq!(v.integer(), 30);
        assert_eq!(v.modification_count(), 2);
        // existing value is kept by a later get
        let v2 = c.get("sv_fps", "20", flags::ARCHIVE);
        assert!(Rc::ptr_eq(&v, &v2));
        assert_eq!(v.integer(), 30);
        assert_eq!(v.flags(), flags::ARCHIVE);
        c.reset("sv_fps");
        assert_eq!(v.integer(), 20);
    }

    #[test]
    fn latch_and_rom() {
        let mut c = Cvars::new();
        let v = c.get("fs_game", "", flags::LATCH);
        c.set_latched("fs_game", "mymod");
        assert_eq!(&*v.string(), "");
        assert_eq!(v.latched_string().as_deref(), Some("mymod"));
        c.get("fs_game", "", 0);
        assert_eq!(&*v.string(), "mymod");

        let r = c.get("version", "1.32", flags::ROM);
        c.set_latched("version", "x");
        assert_eq!(&*r.string(), "1.32");
    }

    #[test]
    fn cheats() {
        let mut c = Cvars::new();
        c.set("sv_cheats", "0");
        let v = c.get("r_showtris", "0", flags::CHEAT);
        c.set_latched("r_showtris", "1");
        assert_eq!(v.integer(), 0);
        c.set("r_showtris", "1");
        c.set_cheat_state();
        assert_eq!(v.integer(), 0);
    }

    #[test]
    fn info_strings() {
        let mut c = Cvars::new();
        c.get("a", "1", flags::SERVERINFO);
        c.get("b", "2", flags::SERVERINFO);
        assert_eq!(c.info_string(flags::SERVERINFO), "\\a\\1\\b\\2");
    }

    #[test]
    fn set_command() {
        let mut c = Cvars::new();
        let args: Vec<String> = ["seta", "name", "Big", "Boss"].map(String::from).to_vec();
        c.cmd_set(&args, 0);
        assert_eq!(c.variable_string("name"), "Big Boss");
        assert_ne!(c.find("name").unwrap().flags() & flags::USER_CREATED, 0);
        c.restart();
        assert!(c.find("name").is_none());
    }
}
