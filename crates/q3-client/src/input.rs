//! Input buttons, usercmd building and sending (`CL_WritePacket`).
//!
//! Port of `code/client/cl_input.c`.
//!
//! Continuous buttons (`+forward`, `+attack`, ...) can be held by two keys
//! at once (say mouse button 1 and ctrl); the button is released only when
//! both are. A key event that runs a button command appends its key number
//! as argv(1) to match the release, and the event time as argv(2) so the
//! fraction of the frame the button was held is exact even at low frame
//! rates.

use q3_common::common::CmdOwner;
use q3_common::cvar::{flags, CvarRef};
use q3_common::error::{ComError, Q3Result};
use q3_common::msg::{Msg, MAX_MSGLEN};
use q3_common::protocol::{clc, CMD_MASK, MAX_PACKET_USERCMDS, MAX_RELIABLE_COMMANDS, PACKET_MASK};
use q3_shared::math::{angle_to_short, short_to_angle, PITCH, YAW};
use q3_shared::state::UserCmd;
use q3_shared::strings::atoi;
use q3_shared::{com_dprintf, com_printf};

use crate::{ClCtx, ConnState, KButton, MAX_JOYSTICK_AXIS};

// usercmd button bits (q_shared.h)
const BUTTON_TALK: i32 = 2;
const BUTTON_WALKING: i32 = 16;
const BUTTON_ANY: i32 = 2048;

// joystick axes (`joystickAxis_t`, qcommon.h)
const AXIS_SIDE: usize = 0;
const AXIS_FORWARD: usize = 1;
const AXIS_UP: usize = 2;

// vmMain commands (ui_public.h, cg_public.h)
const UI_MOUSE_EVENT: i32 = 4;
const CG_MOUSE_EVENT: i32 = 7;

/// The commands `CL_InitInput` registers.
pub const INPUT_COMMANDS: &[&str] = &[
    "centerview",
    "+moveup", "-moveup", "+movedown", "-movedown",
    "+left", "-left", "+right", "-right",
    "+forward", "-forward", "+back", "-back",
    "+lookup", "-lookup", "+lookdown", "-lookdown",
    "+strafe", "-strafe", "+moveleft", "-moveleft", "+moveright", "-moveright",
    "+speed", "-speed", "+attack", "-attack",
    "+button0", "-button0", "+button1", "-button1", "+button2", "-button2",
    "+button3", "-button3", "+button4", "-button4", "+button5", "-button5",
    "+button6", "-button6", "+button7", "-button7", "+button8", "-button8",
    "+button9", "-button9", "+button10", "-button10", "+button11", "-button11",
    "+button12", "-button12", "+button13", "-button13", "+button14", "-button14",
    "+mlook", "-mlook",
];

/// The cvars the input code reads. Most are registered by `CL_Init` too
/// (same defaults); getting them here again returns the same cvar.
#[derive(Debug, Clone)]
pub struct InputCvars {
    pub yawspeed: CvarRef,
    pub pitchspeed: CvarRef,
    pub anglespeedkey: CvarRef,
    pub run: CvarRef,
    /// `sensitivity`.
    pub sensitivity: CvarRef,
    pub mouse_accel: CvarRef,
    pub show_mouse_rate: CvarRef,
    pub freelook: CvarRef,
    pub m_pitch: CvarRef,
    pub m_yaw: CvarRef,
    pub m_forward: CvarRef,
    pub m_side: CvarRef,
    pub m_filter: CvarRef,
    pub maxpackets: CvarRef,
    pub packetdup: CvarRef,
    pub show_send: CvarRef,
    /// `cl_nodelta` (registered by `CL_InitInput`).
    pub nodelta: CvarRef,
    /// `cl_debugMove` (registered by `CL_InitInput`).
    pub debug_move: CvarRef,
    pub cl_paused: CvarRef,
    pub sv_paused: CvarRef,
    /// `sv_running` (`com_sv_running`).
    pub sv_running: CvarRef,
}

/// State of this module (C globals of `cl_input.c`).
#[derive(Debug, Default)]
pub struct InputState {
    pub in_left: KButton,
    pub in_right: KButton,
    pub in_forward: KButton,
    pub in_back: KButton,
    pub in_lookup: KButton,
    pub in_lookdown: KButton,
    pub in_moveleft: KButton,
    pub in_moveright: KButton,
    pub in_strafe: KButton,
    pub in_speed: KButton,
    pub in_up: KButton,
    pub in_down: KButton,
    /// `+button0` .. `+button14` (`+attack` is button 0).
    pub in_buttons: [KButton; 16],
    /// `in_mlooking`: `+mlook` held.
    pub mlooking: bool,
    /// Length of the frame the usercmd is built for.
    pub frame_msec: u32,
    /// `old_com_frameTime`.
    pub old_com_frame_time: i32,
    /// The input cvars, once `init_input` ran.
    pub cvars: Option<InputCvars>,
}

impl InputState {
    /// The button a `+name` / `-name` command drives.
    fn button(&mut self, name: &str) -> Option<&mut KButton> {
        Some(match name {
            "moveup" => &mut self.in_up,
            "movedown" => &mut self.in_down,
            "left" => &mut self.in_left,
            "right" => &mut self.in_right,
            "forward" => &mut self.in_forward,
            "back" => &mut self.in_back,
            "lookup" => &mut self.in_lookup,
            "lookdown" => &mut self.in_lookdown,
            "strafe" => &mut self.in_strafe,
            "moveleft" => &mut self.in_moveleft,
            "moveright" => &mut self.in_moveright,
            "speed" => &mut self.in_speed,
            "attack" => &mut self.in_buttons[0],
            _ => {
                let n: usize = name.strip_prefix("button")?.parse().ok()?;
                if n > 14 || name != format!("button{n}") {
                    return None;
                }
                &mut self.in_buttons[n]
            }
        })
    }
}

/// `IN_KeyDown`: `key` is argv(1) (empty when typed at the console),
/// `time` argv(2).
pub fn in_key_down(b: &mut KButton, key: &str, time: &str) {
    // a button typed manually at the console stays down
    let k = if key.is_empty() { -1 } else { atoi(key) };
    if k == b.down[0] || k == b.down[1] {
        return; // repeating key
    }
    if b.down[0] == 0 {
        b.down[0] = k;
    } else if b.down[1] == 0 {
        b.down[1] = k;
    } else {
        com_printf!("Three keys down for a button!\n");
        return;
    }
    if b.active {
        return; // still down
    }
    // save the timestamp for partial frame summing
    b.downtime = atoi(time) as u32;
    b.active = true;
    b.was_pressed = true;
}

/// `IN_KeyUp`.
pub fn in_key_up(b: &mut KButton, key: &str, time: &str, frame_msec: u32) {
    if key.is_empty() {
        // typed manually at the console: assume unsticking, clear all
        b.down = [0, 0];
        b.active = false;
        return;
    }
    let k = atoi(key);
    if b.down[0] == k {
        b.down[0] = 0;
    } else if b.down[1] == k {
        b.down[1] = 0;
    } else {
        return; // key up without corresponding down (menu pass through)
    }
    if b.down[0] != 0 || b.down[1] != 0 {
        return; // some other key is still holding it down
    }
    b.active = false;
    // save the timestamp for partial frame summing
    let uptime = atoi(time) as u32;
    if uptime != 0 {
        b.msec = b.msec.wrapping_add(uptime.wrapping_sub(b.downtime));
    } else {
        b.msec = b.msec.wrapping_add(frame_msec / 2);
    }
}

/// `CL_KeyState`: the fraction of the frame the button was down (also
/// updates its msec counters). `com_frame_time` is `com_frameTime`.
pub fn key_state(key: &mut KButton, com_frame_time: i32, frame_msec: u32) -> f32 {
    let mut msec = key.msec as i32;
    key.msec = 0;
    if key.active {
        // still down
        if key.downtime == 0 {
            msec = com_frame_time;
        } else {
            msec = msec.wrapping_add(com_frame_time.wrapping_sub(key.downtime as i32));
        }
        key.downtime = com_frame_time as u32;
    }
    (msec as f32 / frame_msec.max(1) as f32).clamp(0.0, 1.0)
}

/// `ClampChar`.
fn clamp_char(i: i32) -> i8 {
    i.clamp(-128, 127) as i8
}

/// `Com_HashKey`, keying the usercmd delta compression with the last
/// received server command.
///
/// ioq3 fix (`MSG_HashKey`): `%` and bytes above 127 hash as `.`, the way
/// the server sees them, so such a command doesn't desynchronise the key.
pub fn hash_key(s: &str, maxlen: usize) -> i32 {
    let mut hash: i32 = 0;
    for (i, &b) in q3_shared::latin1::encode(s).iter().take(maxlen).enumerate() {
        if b == 0 {
            break;
        }
        let c = if b & 0x80 != 0 || b == b'%' { b'.' } else { b };
        hash = hash.wrapping_add((c as i32).wrapping_mul(119 + i as i32));
    }
    hash ^ (hash >> 10) ^ (hash >> 20)
}

impl ClCtx<'_> {
    fn input_cvars(&self) -> Q3Result<InputCvars> {
        self.cl.input.cvars.clone().ok_or_else(|| ComError::fatal("CL_InitInput not called"))
    }

    /// `CL_InitInput`: registers the +/- button commands and input cvars.
    pub fn init_input(&mut self) {
        for &name in INPUT_COMMANDS {
            self.com.cmds.add(name, Some(CmdOwner::Client));
        }
        let cv = &mut self.com.cvars;
        let a = flags::ARCHIVE;
        self.cl.input.cvars = Some(InputCvars {
            yawspeed: cv.get("cl_yawspeed", "140", a),
            pitchspeed: cv.get("cl_pitchspeed", "140", a),
            anglespeedkey: cv.get("cl_anglespeedkey", "1.5", 0),
            run: cv.get("cl_run", "1", a),
            sensitivity: cv.get("sensitivity", "5", a),
            mouse_accel: cv.get("cl_mouseAccel", "0", a),
            show_mouse_rate: cv.get("cl_showmouserate", "0", 0),
            freelook: cv.get("cl_freelook", "1", a),
            m_pitch: cv.get("m_pitch", "0.022", a),
            m_yaw: cv.get("m_yaw", "0.022", a),
            m_forward: cv.get("m_forward", "0.25", a),
            m_side: cv.get("m_side", "0.25", a),
            m_filter: cv.get("m_filter", "0", a),
            maxpackets: cv.get("cl_maxpackets", "30", a),
            packetdup: cv.get("cl_packetdup", "1", a),
            show_send: cv.get("cl_showSend", "0", flags::TEMP),
            nodelta: cv.get("cl_nodelta", "0", 0),
            debug_move: cv.get("cl_debugMove", "0", 0),
            cl_paused: cv.get("cl_paused", "0", flags::ROM),
            sv_paused: cv.get("sv_paused", "0", flags::ROM),
            sv_running: cv.get("sv_running", "0", flags::ROM),
        });
    }

    /// Executes a button command registered by `init_input` (`+forward`,
    /// `-attack`, `centerview`, ...); false if `name` isn't one. The key
    /// number and time come from `com.args`.
    pub fn execute_input_command(&mut self, name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        if name == "centerview" {
            self.in_center_view();
            return true;
        }
        let (down, base) = match (name.strip_prefix('+'), name.strip_prefix('-')) {
            (Some(b), _) => (true, b),
            (_, Some(b)) => (false, b),
            _ => return false,
        };
        if base == "mlook" {
            if down {
                self.cl.input.mlooking = true;
            } else {
                // IN_MLookUp
                self.cl.input.mlooking = false;
                if !self.cl.input.cvars.as_ref().is_some_and(|c| c.freelook.integer() != 0) {
                    self.in_center_view();
                }
            }
            return true;
        }
        let frame_msec = self.cl.input.frame_msec;
        let (key, time) = (self.com.args.argv(1), self.com.args.argv(2));
        let Some(b) = self.cl.input.button(base) else { return false };
        if down {
            in_key_down(b, key, time);
        } else {
            in_key_up(b, key, time, frame_msec);
        }
        true
    }

    /// `IN_CenterView`.
    fn in_center_view(&mut self) {
        self.cl.cl.viewangles[PITCH] = -short_to_angle(self.cl.cl.snap.ps.delta_angles[PITCH]);
    }

    /// `CL_KeyState` for one of the input buttons.
    fn button_state(&mut self, get: fn(&mut crate::input::InputState) -> &mut KButton) -> f32 {
        let (t, ms) = (self.com.frame_time, self.cl.input.frame_msec);
        key_state(get(&mut self.cl.input), t, ms)
    }

    /// `CL_AdjustAngles`: turns with the arrow keys.
    fn adjust_angles(&mut self, cv: &InputCvars) {
        let mut speed = 0.001 * self.cl.cls.frametime as f32;
        if self.cl.input.in_speed.active {
            speed *= cv.anglespeedkey.value();
        }
        if !self.cl.input.in_strafe.active {
            let right = self.button_state(|i| &mut i.in_right);
            self.cl.cl.viewangles[YAW] -= speed * cv.yawspeed.value() * right;
            let left = self.button_state(|i| &mut i.in_left);
            self.cl.cl.viewangles[YAW] += speed * cv.yawspeed.value() * left;
        }
        let up = self.button_state(|i| &mut i.in_lookup);
        self.cl.cl.viewangles[PITCH] -= speed * cv.pitchspeed.value() * up;
        let down = self.button_state(|i| &mut i.in_lookdown);
        self.cl.cl.viewangles[PITCH] += speed * cv.pitchspeed.value() * down;
    }

    /// `CL_KeyMove`: the movement keys. The walking flag keeps animations
    /// consistent even during acceleration and deceleration.
    fn key_move(&mut self, cmd: &mut UserCmd, cv: &InputCvars) {
        let movespeed = if self.cl.input.in_speed.active ^ (cv.run.integer() != 0) {
            cmd.buttons &= !BUTTON_WALKING;
            127.0
        } else {
            cmd.buttons |= BUTTON_WALKING;
            64.0
        };
        let mut side = 0i32;
        let mut up = 0i32;
        let mut forward = 0i32;
        // C: int += float * float, truncated after each step
        let add = |acc: &mut i32, v: f32| *acc = (*acc as f32 + v) as i32;
        if self.cl.input.in_strafe.active {
            add(&mut side, movespeed * self.button_state(|i| &mut i.in_right));
            add(&mut side, -movespeed * self.button_state(|i| &mut i.in_left));
        }
        add(&mut side, movespeed * self.button_state(|i| &mut i.in_moveright));
        add(&mut side, -movespeed * self.button_state(|i| &mut i.in_moveleft));
        add(&mut up, movespeed * self.button_state(|i| &mut i.in_up));
        add(&mut up, -movespeed * self.button_state(|i| &mut i.in_down));
        add(&mut forward, movespeed * self.button_state(|i| &mut i.in_forward));
        add(&mut forward, -movespeed * self.button_state(|i| &mut i.in_back));
        cmd.forwardmove = clamp_char(forward);
        cmd.rightmove = clamp_char(side);
        cmd.upmove = clamp_char(up);
    }

    /// `CL_MouseEvent`.
    pub fn mouse_event(&mut self, dx: i32, dy: i32, time: i32) -> Q3Result<()> {
        let _ = time;
        let catchers = self.cl.cls.key_catchers;
        if catchers & crate::KEYCATCH_UI != 0 {
            self.call_ui(&[UI_MOUSE_EVENT, dx, dy])?;
        } else if catchers & crate::KEYCATCH_CGAME != 0 {
            self.call_cgame(&[CG_MOUSE_EVENT, dx, dy])?;
        } else {
            let cl = &mut self.cl.cl;
            let i = (cl.mouse_index & 1) as usize;
            cl.mouse_dx[i] += dx;
            cl.mouse_dy[i] += dy;
        }
        Ok(())
    }

    /// `CL_JoystickEvent`: joystick values stay set until changed.
    ///
    /// The C version is an `ERR_DROP` on a bad axis; here a bad axis is
    /// ignored with a warning (the stub has no error result).
    pub fn joystick_event(&mut self, axis: usize, value: i32, time: i32) {
        let _ = time;
        if axis >= MAX_JOYSTICK_AXIS {
            com_printf!("CL_JoystickEvent: bad axis {}\n", axis);
            return;
        }
        self.cl.cl.joystick_axis[axis] = value;
    }

    /// `CL_JoystickMove`.
    fn joystick_move(&mut self, cmd: &mut UserCmd, cv: &InputCvars) {
        let input = &self.cl.input;
        if !(input.in_speed.active ^ (cv.run.integer() != 0)) {
            cmd.buttons |= BUTTON_WALKING;
        }
        let mut anglespeed = 0.001 * self.cl.cls.frametime as f32;
        if input.in_speed.active {
            anglespeed *= cv.anglespeedkey.value();
        }
        let (strafe, mlooking) = (input.in_strafe.active, input.mlooking);
        let cl = &mut self.cl.cl;
        let axis = cl.joystick_axis;
        if !strafe {
            cl.viewangles[YAW] += anglespeed * cv.yawspeed.value() * axis[AXIS_SIDE] as f32;
        } else {
            cmd.rightmove = clamp_char(cmd.rightmove as i32 + axis[AXIS_SIDE]);
        }
        if mlooking {
            cl.viewangles[PITCH] += anglespeed * cv.pitchspeed.value() * axis[AXIS_FORWARD] as f32;
        } else {
            cmd.forwardmove = clamp_char(cmd.forwardmove as i32 + axis[AXIS_FORWARD]);
        }
        cmd.upmove = clamp_char(cmd.upmove as i32 + axis[AXIS_UP]);
    }

    /// `CL_MouseMove`.
    fn mouse_move(&mut self, cmd: &mut UserCmd, cv: &InputCvars) {
        let frame_msec = self.cl.input.frame_msec.max(1);
        let (strafe, mlooking) = (self.cl.input.in_strafe.active, self.cl.input.mlooking);
        let cl = &mut self.cl.cl;
        let idx = (cl.mouse_index & 1) as usize;
        // allow mouse smoothing
        let (mut mx, mut my) = if cv.m_filter.integer() != 0 {
            ((cl.mouse_dx[0] + cl.mouse_dx[1]) as f32 * 0.5, (cl.mouse_dy[0] + cl.mouse_dy[1]) as f32 * 0.5)
        } else {
            (cl.mouse_dx[idx] as f32, cl.mouse_dy[idx] as f32)
        };
        cl.mouse_index ^= 1;
        let idx = (cl.mouse_index & 1) as usize;
        cl.mouse_dx[idx] = 0;
        cl.mouse_dy[idx] = 0;

        let rate = (mx * mx + my * my).sqrt() / frame_msec as f32;
        let mut accel_sensitivity = cv.sensitivity.value() + rate * cv.mouse_accel.value();
        // scale by FOV
        accel_sensitivity *= cl.cgame_sensitivity;
        if rate != 0.0 && cv.show_mouse_rate.integer() != 0 {
            com_printf!("{:.6} : {:.6}\n", rate, accel_sensitivity);
        }
        mx *= accel_sensitivity;
        my *= accel_sensitivity;
        if mx == 0.0 && my == 0.0 {
            return;
        }

        // add mouse X/Y movement to the cmd
        if strafe {
            cmd.rightmove = clamp_char((cmd.rightmove as f32 + cv.m_side.value() * mx) as i32);
        } else {
            cl.viewangles[YAW] -= cv.m_yaw.value() * mx;
        }
        if (mlooking || cv.freelook.integer() != 0) && !strafe {
            cl.viewangles[PITCH] += cv.m_pitch.value() * my;
        } else {
            cmd.forwardmove = clamp_char((cmd.forwardmove as f32 - cv.m_forward.value() * my) as i32);
        }
    }

    /// `CL_CmdButtons`: a button bit is sent even if the key was pressed
    /// and released within the frame.
    fn cmd_buttons(&mut self, cmd: &mut UserCmd) {
        for (i, b) in self.cl.input.in_buttons.iter_mut().take(15).enumerate() {
            if b.active || b.was_pressed {
                cmd.buttons |= 1 << i;
            }
            b.was_pressed = false;
        }
        let catchers = self.cl.cls.key_catchers;
        if catchers != 0 {
            cmd.buttons |= BUTTON_TALK;
        }
        // the game may want to know if any key at all is pressed, even an
        // unbound one
        if self.cl.keys.anykeydown != 0 && catchers == 0 {
            cmd.buttons |= BUTTON_ANY;
        }
    }

    /// `CL_FinishMove`.
    fn finish_move(&mut self, cmd: &mut UserCmd) {
        let cl = &self.cl.cl;
        // the weapon the cgame currently selects
        cmd.weapon = cl.cgame_user_cmd_value as u8;
        // the current server time, so the amount of movement can be
        // determined without allowing cheating
        cmd.server_time = cl.server_time;
        for i in 0..3 {
            cmd.angles[i] = angle_to_short(cl.viewangles[i]);
        }
    }

    /// `CL_CreateCmd`.
    fn create_cmd(&mut self, cv: &InputCvars) -> UserCmd {
        let old_angles = self.cl.cl.viewangles;

        // keyboard angle adjustment
        self.adjust_angles(cv);

        let mut cmd = UserCmd::default();
        self.cmd_buttons(&mut cmd);
        // basic movement from the keyboard, mouse and joystick
        self.key_move(&mut cmd, cv);
        self.mouse_move(&mut cmd, cv);
        self.joystick_move(&mut cmd, cv);

        // make sure the angles haven't wrapped
        let va = &mut self.cl.cl.viewangles;
        if va[PITCH] - old_angles[PITCH] > 90.0 {
            va[PITCH] = old_angles[PITCH] + 90.0;
        } else if old_angles[PITCH] - va[PITCH] > 90.0 {
            va[PITCH] = old_angles[PITCH] - 90.0;
        }

        // store out the final values
        self.finish_move(&mut cmd);

        // debug graphs of turning for mouse testing (C: integer abs)
        let va = self.cl.cl.viewangles;
        match cv.debug_move.integer() {
            1 => self.scr_debug_graph(((va[YAW] - old_angles[YAW]) as i32).abs() as f32, 0),
            2 => self.scr_debug_graph(((va[PITCH] - old_angles[PITCH]) as i32).abs() as f32, 0),
            _ => {}
        }
        cmd
    }

    /// `CL_CreateNewCommands`: the usercmd for this frame.
    ///
    /// ioq3 fix: the frame is at least 1 msec, so frames faster than 1000fps
    /// don't divide by zero.
    fn create_new_commands(&mut self, cv: &InputCvars) {
        // no need to create usercmds until we have a gamestate
        if self.cl.cls.state < ConnState::Primed {
            return;
        }
        let frame_time = self.com.frame_time;
        // below 5fps the extra time is cut to prevent unexpected moves
        // after a hitch
        let frame_msec = (frame_time.wrapping_sub(self.cl.input.old_com_frame_time) as u32).clamp(1, 200);
        self.cl.input.frame_msec = frame_msec;
        self.cl.input.old_com_frame_time = frame_time;

        // generate a command for this frame
        self.cl.cl.cmd_number += 1;
        let cmd_num = (self.cl.cl.cmd_number & CMD_MASK) as usize;
        self.cl.cl.cmds[cmd_num] = self.create_cmd(cv);
    }

    /// `CL_ReadyToSendPacket`: false when over the `cl_maxpackets` limit,
    /// to save bandwidth; the commands go out in the next packet.
    fn ready_to_send_packet(&mut self, cv: &InputCvars) -> bool {
        let (cls, clc) = (&self.cl.cls, &self.cl.clc);
        // nothing is sent when playing back a demo
        if clc.demoplaying || cls.state == ConnState::Cinematic {
            return false;
        }
        let downloading = !clc.download_temp_name.is_empty();
        // at least 50ms between packets when downloading
        if downloading && cls.realtime - clc.last_packet_sent_time < 50 {
            return false;
        }
        // without a valid gamestate only one packet a second
        if cls.state != ConnState::Active
            && cls.state != ConnState::Primed
            && !downloading
            && cls.realtime - clc.last_packet_sent_time < 1000
        {
            return false;
        }
        // every frame for loopback and the LAN
        let remote = &clc.netchan.remote_address;
        if remote.is_local() || remote.is_lan() {
            return true;
        }
        // check for exceeding cl_maxpackets
        if cv.maxpackets.integer() < 15 {
            self.com.cvars.set("cl_maxpackets", "15");
        } else if cv.maxpackets.integer() > 125 {
            self.com.cvars.set("cl_maxpackets", "125");
        }
        let old_packet_num = (self.cl.clc.netchan.outgoing_sequence - 1) & PACKET_MASK;
        let delta = self.cl.cls.realtime - self.cl.cl.out_packets[old_packet_num as usize].p_realtime;
        // the accumulated commands go out in the next packet
        delta >= 1000 / cv.maxpackets.integer().max(1)
    }

    /// Builds the `CL_WritePacket` message: serverId, the last message and
    /// reliable command received, the unacknowledged reliable commands, and
    /// the last few usercmds delta compressed with the key. `clc_EOF` is
    /// added by `CL_Netchan_Transmit`.
    pub fn build_packet(&mut self) -> Msg {
        let packetdup = self.cl.input.cvars.as_ref().map_or(1, |c| c.packetdup.integer());
        let nodelta = self.cl.input.cvars.as_ref().is_some_and(|c| c.nodelta.integer() != 0);
        let show_send = self.cl.input.cvars.as_ref().is_some_and(|c| c.show_send.integer() != 0);
        let (cl, clc) = (&self.cl.cl, &self.cl.clc);

        let mut buf = Msg::new(MAX_MSGLEN);
        buf.bitstream();
        // the current serverId, so the server can tell if this is from the
        // current gamestate
        buf.write_long(cl.server_id);
        // the last message received, for delta compression and to tell if
        // a gamestate was dropped
        buf.write_long(clc.server_message_sequence);
        // the last reliable message received
        buf.write_long(clc.server_command_sequence);

        // any unacknowledged client commands
        for i in clc.reliable_acknowledge + 1..=clc.reliable_sequence {
            buf.write_byte(clc::CLIENT_COMMAND);
            buf.write_long(i);
            buf.write_string(&clc.reliable_commands[(i & (MAX_RELIABLE_COMMANDS as i32 - 1)) as usize]);
        }

        // send all the usercmds generated in the last few packets, so a
        // couple of dropped packets in a row lose nothing
        let old_packet_num = (clc.netchan.outgoing_sequence - 1 - packetdup) & PACKET_MASK;
        let mut count = cl.cmd_number - cl.out_packets[old_packet_num as usize].p_cmd_number;
        if count > MAX_PACKET_USERCMDS as i32 {
            count = MAX_PACKET_USERCMDS as i32;
            com_printf!("MAX_PACKET_USERCMDS\n");
        }
        let mut oldcmd = UserCmd::default();
        if count >= 1 {
            if show_send {
                com_printf!("({})", count);
            }
            // begin a client move command
            if nodelta || !cl.snap.valid || clc.demowaiting || clc.server_message_sequence != cl.snap.message_num {
                buf.write_byte(clc::MOVE_NO_DELTA);
            } else {
                buf.write_byte(clc::MOVE);
            }
            buf.write_byte(count);

            // the key mixes the checksum feed, the message acknowledge and
            // the last acknowledged server command
            let ack_cmd =
                &clc.server_commands[(clc.server_command_sequence & (MAX_RELIABLE_COMMANDS as i32 - 1)) as usize];
            let key = clc.checksum_feed ^ clc.server_message_sequence ^ hash_key(ack_cmd, 32);

            // all the commands, including the predicted command
            for i in 0..count {
                let j = ((cl.cmd_number - count + i + 1) & CMD_MASK) as usize;
                let cmd = cl.cmds[j];
                buf.write_delta_usercmd_key(key, &oldcmd, &cmd);
                oldcmd = cmd;
            }
        }

        // remember what this packet carried
        let packet_num = (self.cl.clc.netchan.outgoing_sequence & PACKET_MASK) as usize;
        let realtime = self.cl.cls.realtime;
        let cmd_number = self.cl.cl.cmd_number;
        let p = &mut self.cl.cl.out_packets[packet_num];
        p.p_realtime = realtime;
        p.p_server_time = oldcmd.server_time;
        p.p_cmd_number = cmd_number;
        self.cl.clc.last_packet_sent_time = realtime;

        if show_send {
            com_printf!("{} ", buf.cursize);
        }
        buf
    }

    /// `CL_WritePacket`: sends the reliable commands and usercmds.
    pub fn write_packet(&mut self) -> Q3Result<()> {
        // nothing is sent when playing back a demo
        if self.cl.clc.demoplaying || self.cl.cls.state == ConnState::Cinematic {
            return Ok(());
        }
        if let Some(cv) = &self.cl.input.cvars {
            // keep cl_packetdup in 0..=5
            if cv.packetdup.integer() < 0 {
                self.com.cvars.set("cl_packetdup", "0");
            } else if cv.packetdup.integer() > 5 {
                self.com.cvars.set("cl_packetdup", "5");
            }
        }
        let mut buf = self.build_packet();
        self.netchan_transmit(&mut buf)?;

        // clients shouldn't send messages large enough to fragment, but if
        // they do, fire them all off at once
        while self.cl.clc.netchan.unsent_fragments {
            com_dprintf!("WARNING: #462 unsent fragments (not supposed to happen!)\n");
            self.netchan_transmit_next_fragment()?;
        }
        Ok(())
    }

    /// `CL_SendCmd`: builds this frame's usercmd and sends a packet if it
    /// is time to.
    pub fn send_cmd(&mut self) -> Q3Result<()> {
        // nothing is sent when not connected
        if self.cl.cls.state < ConnState::Connected {
            return Ok(());
        }
        let cv = self.input_cvars()?;
        // no commands while paused
        if cv.sv_running.integer() != 0 && cv.sv_paused.integer() != 0 && cv.cl_paused.integer() != 0 {
            return Ok(());
        }
        // commands are created even when a demo is playing
        self.create_new_commands(&cv);

        // no packet if the last one was sent too recently
        if !self.ready_to_send_packet(&cv) {
            if cv.show_send.integer() != 0 {
                com_printf!(". ");
            }
            return Ok(());
        }
        self.write_packet()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_state_fraction() {
        let mut b = KButton::default();
        in_key_down(&mut b, "32", "1000");
        assert!(b.active && b.was_pressed && b.down[0] == 32 && b.downtime == 1000);
        // held for the second half of a 20ms frame ending at 1010
        assert_eq!(key_state(&mut b, 1010, 20), 0.5);
        // held through the next frame
        assert_eq!(key_state(&mut b, 1030, 20), 1.0);
        // a second key on the same button, then the first released
        in_key_down(&mut b, "33", "1031");
        in_key_up(&mut b, "32", "1035", 20);
        assert!(b.active);
        in_key_up(&mut b, "33", "1040", 20);
        assert!(!b.active);
        // released 10ms into the frame
        assert_eq!(b.msec, 10);
        assert_eq!(key_state(&mut b, 1050, 20), 0.5);
        assert_eq!(key_state(&mut b, 1070, 20), 0.0);
        // a key up without time counts half a frame
        in_key_down(&mut b, "5", "1070");
        in_key_up(&mut b, "5", "", 20);
        assert_eq!((b.active, b.down), (false, [0, 0]));
        // typed at the console: stays down until -cmd without a key
        in_key_down(&mut b, "", "");
        assert_eq!(b.down[0], -1);
        in_key_up(&mut b, "", "", 20);
        assert!(!b.active);
        // never over 1, never divides by zero
        in_key_down(&mut b, "7", "1");
        assert_eq!(key_state(&mut b, 5000, 0), 1.0);
    }

    #[test]
    fn three_keys() {
        let mut b = KButton::default();
        in_key_down(&mut b, "1", "0");
        in_key_down(&mut b, "1", "0"); // repeat
        in_key_down(&mut b, "2", "0");
        in_key_down(&mut b, "3", "0");
        assert_eq!(b.down, [1, 2]);
    }

    #[test]
    fn buttons_by_name() {
        let mut s = InputState::default();
        assert!(s.button("attack").is_some());
        assert!(s.button("button14").is_some());
        assert!(s.button("button15").is_none());
        assert!(s.button("button01").is_none());
        assert!(s.button("jump").is_none());
    }

    #[test]
    fn hash_key_values() {
        assert_eq!(hash_key("", 32), 0);
        // same function the server keys the usercmds with
        let h = |s: &str| {
            let mut hash: i32 = 0;
            for (i, b) in s.bytes().enumerate().take(32) {
                hash = hash.wrapping_add(b as i32 * (119 + i as i32));
            }
            hash ^ (hash >> 10) ^ (hash >> 20)
        };
        assert_eq!(hash_key("cs 5 \"hello\"", 32), h("cs 5 \"hello\""));
        assert_eq!(hash_key("100%", 32), h("100."));
    }

    #[test]
    fn usercmd_packet_decodes() {
        // the move part of a packet as CL_WritePacket writes it, read back
        // the way SV_UserMove does
        let key = 0x1234 ^ 77 ^ hash_key("print \"x\"", 32);
        let cmds: Vec<UserCmd> = (0..3)
            .map(|i| UserCmd {
                server_time: 1000 + i * 16,
                angles: [i * 100, angle_to_short(-7.0 * i as f32), 0],
                buttons: BUTTON_WALKING | i,
                weapon: 5,
                forwardmove: 127,
                rightmove: -64,
                upmove: 0,
            })
            .collect();
        let mut msg = Msg::new(MAX_MSGLEN);
        msg.bitstream();
        msg.write_byte(clc::MOVE_NO_DELTA);
        msg.write_byte(cmds.len() as i32);
        let mut old = UserCmd::default();
        for c in &cmds {
            msg.write_delta_usercmd_key(key, &old, c);
            old = *c;
        }
        let mut rd = Msg::from_bytes(msg.as_bytes(), MAX_MSGLEN);
        rd.bitstream();
        rd.begin_reading();
        assert_eq!(rd.read_byte(), clc::MOVE_NO_DELTA);
        let n = rd.read_byte();
        let mut old = UserCmd::default();
        for c in cmds.iter().take(n as usize) {
            let got = rd.read_delta_usercmd_key(key, &old);
            assert_eq!(&got, c);
            old = got;
        }
    }
}
