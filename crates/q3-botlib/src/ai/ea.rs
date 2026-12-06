//! Elementary actions: the per-client input a bot builds up during a
//! think frame (movement, view, buttons) and the client commands it sends.
//!
//! Port of `code/botlib/be_ea.c`. The input table has one entry per
//! client (`botlibglobals.maxclients`), allocated by [`Botlib::ea_setup`].
//! Client numbers outside the table are ignored (C indexed out of bounds).

use q3_shared::math::Vec3;
use q3_shared::state::Pod;

use crate::{BLERR_NOERROR, BotImport, Botlib};

// action flags (`ACTION_*`, botlib.h)
pub const ACTION_ATTACK: i32 = 0x0000001;
pub const ACTION_USE: i32 = 0x0000002;
pub const ACTION_RESPAWN: i32 = 0x0000008;
pub const ACTION_JUMP: i32 = 0x0000010;
pub const ACTION_MOVEUP: i32 = 0x0000020;
pub const ACTION_CROUCH: i32 = 0x0000080;
pub const ACTION_MOVEDOWN: i32 = 0x0000100;
pub const ACTION_MOVEFORWARD: i32 = 0x0000200;
pub const ACTION_MOVEBACK: i32 = 0x0000800;
pub const ACTION_MOVELEFT: i32 = 0x0001000;
pub const ACTION_MOVERIGHT: i32 = 0x0002000;
pub const ACTION_DELAYEDJUMP: i32 = 0x0008000;
pub const ACTION_TALK: i32 = 0x0010000;
pub const ACTION_GESTURE: i32 = 0x0020000;
pub const ACTION_WALK: i32 = 0x0080000;
pub const ACTION_AFFIRMATIVE: i32 = 0x0100000;
pub const ACTION_NEGATIVE: i32 = 0x0200000;
pub const ACTION_GETFLAG: i32 = 0x0800000;
pub const ACTION_GUARDBASE: i32 = 0x1000000;
pub const ACTION_PATROL: i32 = 0x2000000;
pub const ACTION_FOLLOWME: i32 = 0x8000000;
/// `ACTION_JUMPEDLASTFRAME` (be_ea.c only): set by
/// [`Botlib::ea_reset_input`] when the bot jumped, so it doesn't jump
/// again on the next frame. It is the same bit as [`ACTION_CROUCH`], so
/// in retail (and here) a crouching bot can't jump either.
pub const ACTION_JUMPEDLASTFRAME: i32 = 128;

/// `MAX_USERMOVE`: movement speed cap.
pub const MAX_USERMOVE: f32 = 400.0;

/// `bot_input_t` (game/botlib.h), C layout: 40 bytes.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BotInput {
    /// Seconds since the last output.
    pub thinktime: f32,
    /// Movement direction.
    pub dir: Vec3,
    /// Speed in `[0, 400]`.
    pub speed: f32,
    pub viewangles: Vec3,
    /// `ACTION_*` flags.
    pub actionflags: i32,
    /// Weapon to use.
    pub weapon: i32,
}

// SAFETY: repr(C) of f32/i32 fields only, no padding.
unsafe impl Pod for BotInput {}

const _: () = assert!(size_of::<BotInput>() == 40);

/// The bot inputs (`botinputs`).
#[derive(Default)]
pub struct EaState {
    pub inputs: Vec<BotInput>,
}

impl Botlib {
    fn ea_input(&mut self, client: i32) -> Option<&mut BotInput> {
        usize::try_from(client).ok().and_then(|c| self.ea.inputs.get_mut(c))
    }

    fn ea_flag(&mut self, client: i32, flag: i32) {
        if let Some(bi) = self.ea_input(client) {
            bi.actionflags |= flag;
        }
    }

    /// `EA_Say`.
    pub fn ea_say(&mut self, imp: &mut dyn BotImport, client: i32, s: &str) {
        imp.bot_client_command(client, &format!("say {s}"));
    }

    /// `EA_SayTeam`.
    pub fn ea_say_team(&mut self, imp: &mut dyn BotImport, client: i32, s: &str) {
        imp.bot_client_command(client, &format!("say_team {s}"));
    }

    /// `EA_Tell` (the comma after the client number is in retail too).
    pub fn ea_tell(&mut self, imp: &mut dyn BotImport, client: i32, clientto: i32, s: &str) {
        imp.bot_client_command(client, &format!("tell {clientto}, {s}"));
    }

    /// `EA_UseItem`.
    pub fn ea_use_item(&mut self, imp: &mut dyn BotImport, client: i32, it: &str) {
        imp.bot_client_command(client, &format!("use {it}"));
    }

    /// `EA_DropItem`.
    pub fn ea_drop_item(&mut self, imp: &mut dyn BotImport, client: i32, it: &str) {
        imp.bot_client_command(client, &format!("drop {it}"));
    }

    /// `EA_UseInv`.
    pub fn ea_use_inv(&mut self, imp: &mut dyn BotImport, client: i32, inv: &str) {
        imp.bot_client_command(client, &format!("invuse {inv}"));
    }

    /// `EA_DropInv`.
    pub fn ea_drop_inv(&mut self, imp: &mut dyn BotImport, client: i32, inv: &str) {
        imp.bot_client_command(client, &format!("invdrop {inv}"));
    }

    /// `EA_Command`.
    pub fn ea_command(&mut self, imp: &mut dyn BotImport, client: i32, command: &str) {
        imp.bot_client_command(client, command);
    }

    /// `EA_Gesture`.
    pub fn ea_gesture(&mut self, client: i32) {
        self.ea_flag(client, ACTION_GESTURE);
    }

    /// `EA_SelectWeapon`.
    pub fn ea_select_weapon(&mut self, client: i32, weapon: i32) {
        if let Some(bi) = self.ea_input(client) {
            bi.weapon = weapon;
        }
    }

    /// `EA_Attack`.
    pub fn ea_attack(&mut self, client: i32) {
        self.ea_flag(client, ACTION_ATTACK);
    }

    /// `EA_Talk`.
    pub fn ea_talk(&mut self, client: i32) {
        self.ea_flag(client, ACTION_TALK);
    }

    /// `EA_Use`.
    pub fn ea_use(&mut self, client: i32) {
        self.ea_flag(client, ACTION_USE);
    }

    /// `EA_Respawn`.
    pub fn ea_respawn(&mut self, client: i32) {
        self.ea_flag(client, ACTION_RESPAWN);
    }

    /// `EA_Jump`: no jump on the frame after a jump.
    pub fn ea_jump(&mut self, client: i32) {
        if let Some(bi) = self.ea_input(client) {
            if bi.actionflags & ACTION_JUMPEDLASTFRAME != 0 {
                bi.actionflags &= !ACTION_JUMP;
            } else {
                bi.actionflags |= ACTION_JUMP;
            }
        }
    }

    /// `EA_DelayedJump`: like [`Botlib::ea_jump`] with the delayed flag.
    pub fn ea_delayed_jump(&mut self, client: i32) {
        if let Some(bi) = self.ea_input(client) {
            if bi.actionflags & ACTION_JUMPEDLASTFRAME != 0 {
                bi.actionflags &= !ACTION_DELAYEDJUMP;
            } else {
                bi.actionflags |= ACTION_DELAYEDJUMP;
            }
        }
    }

    /// `EA_Crouch`.
    pub fn ea_crouch(&mut self, client: i32) {
        self.ea_flag(client, ACTION_CROUCH);
    }

    /// `EA_Walk`.
    pub fn ea_walk(&mut self, client: i32) {
        self.ea_flag(client, ACTION_WALK);
    }

    /// `EA_Action`: ORs any `ACTION_*` flags.
    pub fn ea_action(&mut self, client: i32, action: i32) {
        self.ea_flag(client, action);
    }

    /// `EA_MoveUp`.
    pub fn ea_move_up(&mut self, client: i32) {
        self.ea_flag(client, ACTION_MOVEUP);
    }

    /// `EA_MoveDown`.
    pub fn ea_move_down(&mut self, client: i32) {
        self.ea_flag(client, ACTION_MOVEDOWN);
    }

    /// `EA_MoveForward`.
    pub fn ea_move_forward(&mut self, client: i32) {
        self.ea_flag(client, ACTION_MOVEFORWARD);
    }

    /// `EA_MoveBack`.
    pub fn ea_move_back(&mut self, client: i32) {
        self.ea_flag(client, ACTION_MOVEBACK);
    }

    /// `EA_MoveLeft`.
    pub fn ea_move_left(&mut self, client: i32) {
        self.ea_flag(client, ACTION_MOVELEFT);
    }

    /// `EA_MoveRight`.
    pub fn ea_move_right(&mut self, client: i32) {
        self.ea_flag(client, ACTION_MOVERIGHT);
    }

    /// `EA_Move`: movement direction and speed (capped to
    /// ±[`MAX_USERMOVE`]).
    pub fn ea_move(&mut self, client: i32, dir: Vec3, speed: f32) {
        if let Some(bi) = self.ea_input(client) {
            bi.dir = dir;
            bi.speed = speed.clamp(-MAX_USERMOVE, MAX_USERMOVE);
        }
    }

    /// `EA_View`.
    pub fn ea_view(&mut self, client: i32, viewangles: Vec3) {
        if let Some(bi) = self.ea_input(client) {
            bi.viewangles = viewangles;
        }
    }

    /// `EA_EndRegular`: does nothing in 1.32 (the input is fetched with
    /// [`Botlib::ea_get_input`] instead).
    pub fn ea_end_regular(&mut self, _client: i32, _thinktime: f32) {}

    /// `EA_GetInput`: the accumulated input, stamped with `thinktime`.
    /// The input is not cleared ([`Botlib::ea_reset_input`] does that).
    pub fn ea_get_input(&mut self, client: i32, thinktime: f32) -> BotInput {
        match self.ea_input(client) {
            Some(bi) => {
                bi.thinktime = thinktime;
                *bi
            }
            None => BotInput::default(),
        }
    }

    /// `EA_ResetInput`: clears the input, remembering whether the bot
    /// jumped this frame.
    pub fn ea_reset_input(&mut self, client: i32) {
        if let Some(bi) = self.ea_input(client) {
            let jumped = bi.actionflags & ACTION_JUMP != 0;
            bi.thinktime = 0.0;
            bi.dir = Vec3::default();
            bi.speed = 0.0;
            bi.actionflags = if jumped { ACTION_JUMPEDLASTFRAME } else { 0 };
        }
    }

    /// `EA_Setup`: one cleared input per client (`maxclients`).
    pub fn ea_setup(&mut self) -> i32 {
        self.ea.inputs = vec![BotInput::default(); self.maxclients.max(0) as usize];
        BLERR_NOERROR
    }

    /// `EA_Shutdown`.
    pub fn ea_shutdown(&mut self) {
        self.ea.inputs = Vec::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::precomp::testimport::MemImport;

    #[test]
    fn accumulate_and_reset() {
        let mut bl = Botlib { maxclients: 4, ..Default::default() };
        bl.ea_setup();
        bl.ea_attack(1);
        bl.ea_walk(1);
        bl.ea_jump(1);
        bl.ea_select_weapon(1, 5);
        bl.ea_move(1, Vec3([1.0, 0.0, 0.0]), 1000.0);
        bl.ea_view(1, Vec3([0.0, 90.0, 0.0]));
        bl.ea_action(1, ACTION_AFFIRMATIVE);
        let bi = bl.ea_get_input(1, 0.05);
        assert_eq!(bi.actionflags, ACTION_ATTACK | ACTION_WALK | ACTION_JUMP | ACTION_AFFIRMATIVE);
        assert_eq!((bi.weapon, bi.speed, bi.thinktime), (5, 400.0, 0.05));
        assert_eq!(bi.viewangles, Vec3([0.0, 90.0, 0.0]));
        // other clients untouched; out of range ignored
        assert_eq!(bl.ea_get_input(2, 0.0), BotInput::default());
        bl.ea_attack(99);
        bl.ea_attack(-1);

        bl.ea_reset_input(1);
        let bi = bl.ea_get_input(1, 0.0);
        assert_eq!(bi.actionflags, ACTION_JUMPEDLASTFRAME);
        assert_eq!((bi.speed, bi.dir, bi.weapon), (0.0, Vec3::default(), 5));
        bl.ea_jump(1);
        assert_eq!(bl.ea_get_input(1, 0.0).actionflags & ACTION_JUMP, 0);
        bl.ea_reset_input(1);
        bl.ea_jump(1);
        assert_ne!(bl.ea_get_input(1, 0.0).actionflags & ACTION_JUMP, 0);
        bl.ea_move(1, Vec3::default(), -500.0);
        assert_eq!(bl.ea_get_input(1, 0.0).speed, -400.0);

        let mut buf = [0u8; 40];
        assert!(bi.write_to(&mut buf));
        assert_eq!(BotInput::read_from(&buf), Some(bi));
        bl.ea_shutdown();
        assert!(bl.ea.inputs.is_empty());
    }

    #[test]
    fn commands() {
        struct Rec(MemImport, Vec<(i32, String)>);
        impl BotImport for Rec {
            fn trace(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, e: i32, f: i32) -> crate::BspTrace {
                self.0.trace(a, b, c, d, e, f)
            }
            fn entity_trace(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, e: i32, f: i32) -> crate::BspTrace {
                self.0.entity_trace(a, b, c, d, e, f)
            }
            fn point_contents(&mut self, p: Vec3) -> i32 {
                self.0.point_contents(p)
            }
            fn in_pvs(&mut self, a: Vec3, b: Vec3) -> bool {
                self.0.in_pvs(a, b)
            }
            fn bsp_entity_data(&mut self) -> String {
                String::new()
            }
            fn bsp_model_mins_maxs_origin(&mut self, m: i32, a: Vec3) -> (Vec3, Vec3, Vec3) {
                self.0.bsp_model_mins_maxs_origin(m, a)
            }
            fn bot_client_command(&mut self, client: i32, command: &str) {
                self.1.push((client, command.to_string()));
            }
            fn read_file(&mut self, q: &str) -> Option<Vec<u8>> {
                self.0.read_file(q)
            }
            fn write_file(&mut self, q: &str, d: &[u8]) -> bool {
                self.0.write_file(q, d)
            }
        }
        let mut imp = Rec(MemImport::default(), Vec::new());
        let mut bl = Botlib::default();
        bl.ea_say(&mut imp, 2, "hi");
        bl.ea_say_team(&mut imp, 2, "go");
        bl.ea_tell(&mut imp, 2, 3, "psst");
        bl.ea_use_item(&mut imp, 2, "medkit");
        bl.ea_command(&mut imp, 2, "vtaunt");
        let cmds: Vec<&str> = imp.1.iter().map(|(_, c)| c.as_str()).collect();
        assert_eq!(cmds, ["say hi", "say_team go", "tell 3, psst", "use medkit", "vtaunt"]);
        assert!(imp.1.iter().all(|(c, _)| *c == 2));
    }
}
