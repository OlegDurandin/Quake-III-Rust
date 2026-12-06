//! The botlib AI system calls (500..=574): characters, chat, goals, movement, weapons, genetic selection.
//!
//! Port of the matching part of `SV_GameSystemCalls` (`code/server/sv_game.c`),
//! which forwards to the botlib's `ai` export table (`Init_AI_Export`,
//! `code/botlib/be_interface.c`).
//!
//! All VM arguments are read before the botlib runs (see
//! [`Ctx::with_botlib`]); results are written back into the game's memory
//! afterwards. Game strings are Latin-1 in VM memory and pass through the
//! botlib as Rust strings.

use q3_botlib::ai::chat::{BotMatch, MAX_MATCHVARIABLES};
use q3_botlib::ai::goal::BotGoal;
use q3_botlib::ai::movement::BotInitMove;
use q3_common::error::Q3Result;
use q3_shared::game::imports::*;
use q3_shared::math::Vec3;
use q3_vm::{SyscallArgs, Vm, traps::float_as_int};

use crate::Ctx;

/// `MAX_ITEMS` (`game/ai_main.h`): the length of the bot inventory array
/// the game passes by pointer.
const MAX_ITEMS: usize = 256;

/// Reads `n` ints at `addr` (an `int *` argument).
fn read_i32s(vm: &Vm, addr: i32, n: usize) -> Q3Result<Vec<i32>> {
    let bytes = vm.slice(addr, n * 4)?;
    Ok(bytes.as_chunks::<4>().0.iter().map(|c| i32::from_le_bytes(*c)).collect())
}

/// Reads `n` floats at `addr` (a `float *` argument).
fn read_f32s(vm: &Vm, addr: i32, n: usize) -> Q3Result<Vec<f32>> {
    Ok(read_i32s(vm, addr, n)?.into_iter().map(|v| f32::from_bits(v as u32)).collect())
}

/// Writes `s` NUL-terminated with no size limit (a C `strcpy` into a game
/// buffer edited in place).
fn write_cstr_unbounded(vm: &mut Vm, addr: i32, s: &str) -> Q3Result<()> {
    vm.write_cstr(addr, s, s.chars().count() + 1)
}

impl Ctx<'_> {
    /// A string argument (`VMA(n)` as `char *`).
    fn ai_str(&mut self, addr: i32) -> Q3Result<String> {
        self.vm()?.read_cstr(addr)
    }

    /// An optional string argument: `NULL` is `None`.
    fn ai_opt_str(&mut self, addr: i32) -> Q3Result<Option<String>> {
        if addr == 0 { Ok(None) } else { self.ai_str(addr).map(Some) }
    }

    /// An optional `bot_goal_t *` argument: `NULL` is `None`.
    fn ai_opt_goal(&mut self, addr: i32) -> Q3Result<Option<BotGoal>> {
        if addr == 0 { Ok(None) } else { self.vm()?.read_pod(addr).map(Some) }
    }

    /// A `vec3_t` argument.
    fn ai_vec(&mut self, addr: i32) -> Q3Result<Vec3> {
        self.vm()?.read_vec3(addr)
    }

    /// The bot inventory argument (`int inventory[MAX_ITEMS]`).
    fn ai_inventory(&mut self, addr: i32) -> Q3Result<Vec<i32>> {
        read_i32s(self.vm()?, addr, MAX_ITEMS)
    }

    /// Writes an optional goal result: C copies the goal only on success.
    fn ai_write_goal(&mut self, addr: i32, goal: Option<&BotGoal>) -> Q3Result<()> {
        if let Some(g) = goal {
            self.vm()?.write_pod(addr, g)?;
        }
        Ok(())
    }

    /// `SV_GameSystemCalls` for the botlib AI system calls (500..=574): characters, chat, goals, movement, weapons, genetic selection.
    pub(crate) fn botlib_ai_syscall(&mut self, a: &SyscallArgs) -> Q3Result<i32> {
        let i = |n: usize| a.int(n);
        let f = |n: usize| a.float(n);
        Ok(match a.num() {
            // characters (be_ai_char.c)
            BOTLIB_AI_LOAD_CHARACTER => {
                let file = self.ai_str(i(1))?;
                self.with_botlib(|lib, imp| lib.bot_load_character(imp, &file, f(2)))?
            }
            BOTLIB_AI_FREE_CHARACTER => {
                self.with_botlib(|lib, _| lib.bot_free_character(i(1)))?;
                0
            }
            BOTLIB_AI_CHARACTERISTIC_FLOAT => {
                float_as_int(self.with_botlib(|lib, _| lib.characteristic_float(i(1), i(2)))?)
            }
            BOTLIB_AI_CHARACTERISTIC_BFLOAT => {
                float_as_int(self.with_botlib(|lib, _| lib.characteristic_bfloat(i(1), i(2), f(3), f(4)))?)
            }
            BOTLIB_AI_CHARACTERISTIC_INTEGER => self.with_botlib(|lib, _| lib.characteristic_integer(i(1), i(2)))?,
            BOTLIB_AI_CHARACTERISTIC_BINTEGER => {
                self.with_botlib(|lib, _| lib.characteristic_binteger(i(1), i(2), i(3), i(4)))?
            }
            BOTLIB_AI_CHARACTERISTIC_STRING => {
                let (buf, size) = (i(3), i(4));
                if size > 0 {
                    let s = self.with_botlib(|lib, _| lib.characteristic_string(i(1), i(2), size as usize))?;
                    // on error C leaves the buffer alone
                    if let Some(s) = s {
                        self.vm()?.write_cstr(buf, &s, size as usize)?;
                    }
                }
                0
            }

            // chat (be_ai_chat.c)
            BOTLIB_AI_ALLOC_CHAT_STATE => self.with_botlib(|lib, _| lib.bot_alloc_chat_state())?,
            BOTLIB_AI_FREE_CHAT_STATE => {
                self.with_botlib(|lib, _| lib.bot_free_chat_state(i(1)))?;
                0
            }
            BOTLIB_AI_QUEUE_CONSOLE_MESSAGE => {
                let msg = self.ai_str(i(3))?;
                self.with_botlib(|lib, _| lib.bot_queue_console_message(i(1), i(2), &msg))?;
                0
            }
            BOTLIB_AI_REMOVE_CONSOLE_MESSAGE => {
                self.with_botlib(|lib, _| lib.bot_remove_console_message(i(1), i(2)))?;
                0
            }
            BOTLIB_AI_NEXT_CONSOLE_MESSAGE => {
                match self.with_botlib(|lib, _| lib.bot_next_console_message(i(1)))? {
                    Some(cm) => {
                        self.vm()?.write_pod(i(2), &cm)?;
                        cm.handle
                    }
                    None => 0,
                }
            }
            BOTLIB_AI_NUM_CONSOLE_MESSAGE => self.with_botlib(|lib, _| lib.bot_num_console_messages(i(1)))?,
            BOTLIB_AI_INITIAL_CHAT => {
                let kind = self.ai_str(i(2))?;
                let mut vars = Vec::with_capacity(MAX_MATCHVARIABLES);
                for n in 4..4 + MAX_MATCHVARIABLES {
                    vars.push(self.ai_opt_str(i(n))?);
                }
                let vars: Vec<Option<&str>> = vars.iter().map(Option::as_deref).collect();
                self.with_botlib(|lib, _| lib.bot_initial_chat(i(1), &kind, i(3) as u32, &vars))?;
                0
            }
            BOTLIB_AI_NUM_INITIAL_CHATS => {
                let kind = self.ai_str(i(2))?;
                self.with_botlib(|lib, _| lib.bot_num_initial_chats(i(1), &kind))?
            }
            BOTLIB_AI_REPLY_CHAT => {
                let message = self.ai_str(i(2))?;
                let mut vars = Vec::with_capacity(MAX_MATCHVARIABLES);
                for n in 5..5 + MAX_MATCHVARIABLES {
                    vars.push(self.ai_opt_str(i(n))?);
                }
                let vars: Vec<Option<&str>> = vars.iter().map(Option::as_deref).collect();
                self.with_botlib(|lib, _| lib.bot_reply_chat(i(1), &message, i(3) as u32, i(4) as u32, &vars))?
                    as i32
            }
            BOTLIB_AI_CHAT_LENGTH => self.with_botlib(|lib, _| lib.bot_chat_length(i(1)))?,
            BOTLIB_AI_ENTER_CHAT => {
                self.with_botlib(|lib, imp| lib.bot_enter_chat(imp, i(1), i(2), i(3)))?;
                0
            }
            BOTLIB_AI_GET_CHAT_MESSAGE => {
                let (buf, size) = (i(2), i(3));
                // the pending message is taken even if the buffer is unusable
                let s = self.with_botlib(|lib, _| lib.bot_get_chat_message(i(1), size.max(0) as usize))?;
                if size > 0 {
                    self.vm()?.write_cstr(buf, &s, size as usize)?;
                }
                0
            }
            BOTLIB_AI_STRING_CONTAINS => {
                let (s1, s2) = (self.ai_str(i(1))?, self.ai_str(i(2))?);
                self.with_botlib(|lib, _| lib.string_contains(&s1, &s2, i(3) != 0))?
            }
            BOTLIB_AI_FIND_MATCH => {
                let s = self.ai_str(i(1))?;
                let (found, m) = self.with_botlib(|lib, _| lib.bot_find_match(&s, i(3) as u32))?;
                // C fills in the match whether or not a template matched
                self.vm()?.write_pod(i(2), &m)?;
                found as i32
            }
            BOTLIB_AI_MATCH_VARIABLE => {
                let (buf, size) = (i(3), i(4));
                let m: BotMatch = self.vm()?.read_pod(i(1))?;
                let s = self.with_botlib(|lib, _| lib.bot_match_variable(&m, i(2), size.max(0) as usize))?;
                if size > 0 {
                    self.vm()?.write_cstr(buf, &s, size as usize)?;
                }
                0
            }
            BOTLIB_AI_UNIFY_WHITE_SPACES => {
                // edited in place; the string only gets shorter
                let mut s = self.ai_str(i(1))?;
                self.with_botlib(|lib, _| lib.unify_white_spaces(&mut s))?;
                write_cstr_unbounded(self.vm()?, i(1), &s)?;
                0
            }
            BOTLIB_AI_REPLACE_SYNONYMS => {
                // edited in place without a bound, as in C (the game passes
                // pointers into the middle of its message buffers, so the
                // buffer size is unknown here); VM memory bounds still apply
                let mut s = self.ai_str(i(1))?;
                self.with_botlib(|lib, _| lib.bot_replace_synonyms(&mut s, i(2) as u32))?;
                write_cstr_unbounded(self.vm()?, i(1), &s)?;
                0
            }
            BOTLIB_AI_LOAD_CHAT_FILE => {
                let (file, name) = (self.ai_str(i(2))?, self.ai_str(i(3))?);
                self.with_botlib(|lib, imp| lib.bot_load_chat_file(imp, i(1), &file, &name))?
            }
            BOTLIB_AI_SET_CHAT_GENDER => {
                self.with_botlib(|lib, _| lib.bot_set_chat_gender(i(1), i(2)))?;
                0
            }
            BOTLIB_AI_SET_CHAT_NAME => {
                let name = self.ai_str(i(2))?;
                self.with_botlib(|lib, _| lib.bot_set_chat_name(i(1), &name, i(3)))?;
                0
            }

            // goals (be_ai_goal.c)
            BOTLIB_AI_RESET_GOAL_STATE => {
                self.with_botlib(|lib, _| lib.bot_reset_goal_state(i(1)))?;
                0
            }
            BOTLIB_AI_RESET_AVOID_GOALS => {
                self.with_botlib(|lib, _| lib.bot_reset_avoid_goals(i(1)))?;
                0
            }
            BOTLIB_AI_REMOVE_FROM_AVOID_GOALS => {
                self.with_botlib(|lib, _| lib.bot_remove_from_avoid_goals(i(1), i(2)))?;
                0
            }
            BOTLIB_AI_PUSH_GOAL => {
                let goal: BotGoal = self.vm()?.read_pod(i(2))?;
                self.with_botlib(|lib, _| lib.bot_push_goal(i(1), &goal))?;
                0
            }
            BOTLIB_AI_POP_GOAL => {
                self.with_botlib(|lib, _| lib.bot_pop_goal(i(1)))?;
                0
            }
            BOTLIB_AI_EMPTY_GOAL_STACK => {
                self.with_botlib(|lib, _| lib.bot_empty_goal_stack(i(1)))?;
                0
            }
            BOTLIB_AI_DUMP_AVOID_GOALS => {
                // C writes the dump to the bot log
                self.with_botlib(|lib, _| {
                    let s = lib.bot_dump_avoid_goals(i(1));
                    lib.log.write(&s);
                })?;
                0
            }
            BOTLIB_AI_DUMP_GOAL_STACK => {
                self.with_botlib(|lib, _| {
                    let s = lib.bot_dump_goal_stack(i(1));
                    lib.log.write(&s);
                })?;
                0
            }
            BOTLIB_AI_GOAL_NAME => {
                let (buf, size) = (i(2), i(3));
                if size > 0 {
                    // C leaves the buffer alone when no item config is loaded
                    let name = self.with_botlib(|lib, _| {
                        lib.goal.itemconfig.is_some().then(|| lib.bot_goal_name(i(1), size as usize))
                    })?;
                    if let Some(name) = name {
                        self.vm()?.write_cstr(buf, &name, size as usize)?;
                    }
                }
                0
            }
            BOTLIB_AI_GET_TOP_GOAL => {
                let goal = self.with_botlib(|lib, _| lib.bot_get_top_goal(i(1)))?;
                self.ai_write_goal(i(2), goal.as_ref())?;
                goal.is_some() as i32
            }
            BOTLIB_AI_GET_SECOND_GOAL => {
                let goal = self.with_botlib(|lib, _| lib.bot_get_second_goal(i(1)))?;
                self.ai_write_goal(i(2), goal.as_ref())?;
                goal.is_some() as i32
            }
            BOTLIB_AI_CHOOSE_LTG_ITEM => {
                let origin = self.ai_vec(i(2))?;
                let inventory = self.ai_inventory(i(3))?;
                self.with_botlib(|lib, imp| lib.bot_choose_ltg_item(imp, i(1), origin, &inventory, i(4)))? as i32
            }
            BOTLIB_AI_CHOOSE_NBG_ITEM => {
                let origin = self.ai_vec(i(2))?;
                let inventory = self.ai_inventory(i(3))?;
                let ltg = self.ai_opt_goal(i(5))?;
                self.with_botlib(|lib, imp| {
                    lib.bot_choose_nbg_item(imp, i(1), origin, &inventory, i(4), ltg.as_ref(), f(6))
                })? as i32
            }
            BOTLIB_AI_TOUCHING_GOAL => {
                let origin = self.ai_vec(i(1))?;
                let goal: BotGoal = self.vm()?.read_pod(i(2))?;
                self.with_botlib(|lib, _| lib.bot_touching_goal(origin, &goal))? as i32
            }
            BOTLIB_AI_ITEM_GOAL_IN_VIS_BUT_NOT_VISIBLE => {
                let (eye, viewangles) = (self.ai_vec(i(2))?, self.ai_vec(i(3))?);
                let goal: BotGoal = self.vm()?.read_pod(i(4))?;
                self.with_botlib(|lib, imp| lib.bot_item_goal_in_vis_but_not_visible(imp, i(1), eye, viewangles, &goal))?
                    as i32
            }
            BOTLIB_AI_GET_LEVEL_ITEM_GOAL => {
                let name = self.ai_str(i(2))?;
                let goal = self.with_botlib(|lib, _| lib.bot_get_level_item_goal(i(1), &name))?;
                self.ai_write_goal(i(3), goal.as_ref())?;
                goal.map_or(-1, |g| g.number)
            }
            BOTLIB_AI_GET_NEXT_CAMP_SPOT_GOAL => {
                match self.with_botlib(|lib, _| lib.bot_get_next_camp_spot_goal(i(1)))? {
                    Some((next, goal)) => {
                        self.vm()?.write_pod(i(2), &goal)?;
                        next
                    }
                    None => 0,
                }
            }
            BOTLIB_AI_GET_MAP_LOCATION_GOAL => {
                let name = self.ai_str(i(1))?;
                let goal = self.with_botlib(|lib, _| lib.bot_get_map_location_goal(&name))?;
                self.ai_write_goal(i(2), goal.as_ref())?;
                goal.is_some() as i32
            }
            BOTLIB_AI_AVOID_GOAL_TIME => float_as_int(self.with_botlib(|lib, _| lib.bot_avoid_goal_time(i(1), i(2)))?),
            BOTLIB_AI_SET_AVOID_GOAL_TIME => {
                self.with_botlib(|lib, _| lib.bot_set_avoid_goal_time(i(1), i(2), f(3)))?;
                0
            }
            BOTLIB_AI_INIT_LEVEL_ITEMS => {
                self.with_botlib(|lib, imp| lib.bot_init_level_items(imp))?;
                0
            }
            BOTLIB_AI_UPDATE_ENTITY_ITEMS => {
                self.with_botlib(|lib, imp| lib.bot_update_entity_items(imp))?;
                0
            }
            BOTLIB_AI_LOAD_ITEM_WEIGHTS => {
                let file = self.ai_str(i(2))?;
                self.with_botlib(|lib, imp| lib.bot_load_item_weights(imp, i(1), &file))?
            }
            BOTLIB_AI_FREE_ITEM_WEIGHTS => {
                self.with_botlib(|lib, _| lib.bot_free_item_weights(i(1)))?;
                0
            }
            BOTLIB_AI_INTERBREED_GOAL_FUZZY_LOGIC => {
                self.with_botlib(|lib, _| lib.bot_interbreed_goal_fuzzy_logic(i(1), i(2), i(3)))?;
                0
            }
            BOTLIB_AI_SAVE_GOAL_FUZZY_LOGIC => {
                let file = self.ai_str(i(2))?;
                self.with_botlib(|lib, _| lib.bot_save_goal_fuzzy_logic(i(1), &file))?;
                0
            }
            BOTLIB_AI_MUTATE_GOAL_FUZZY_LOGIC => {
                self.with_botlib(|lib, _| lib.bot_mutate_goal_fuzzy_logic(i(1), f(2)))?;
                0
            }
            BOTLIB_AI_ALLOC_GOAL_STATE => self.with_botlib(|lib, _| lib.bot_alloc_goal_state(i(1)))?,
            BOTLIB_AI_FREE_GOAL_STATE => {
                self.with_botlib(|lib, _| lib.bot_free_goal_state(i(1)))?;
                0
            }

            // movement (be_ai_move.c)
            BOTLIB_AI_RESET_MOVE_STATE => {
                self.with_botlib(|lib, _| lib.bot_reset_move_state(i(1)))?;
                0
            }
            BOTLIB_AI_ADD_AVOID_SPOT => {
                let origin = self.ai_vec(i(2))?;
                self.with_botlib(|lib, _| lib.bot_add_avoid_spot(i(1), origin, f(3), i(4)))?;
                0
            }
            BOTLIB_AI_MOVE_TO_GOAL => {
                let goal = self.ai_opt_goal(i(3))?;
                let result = self.with_botlib(|lib, imp| lib.bot_move_to_goal(imp, i(2), goal.as_ref(), i(4)))?;
                self.vm()?.write_pod(i(1), &result)?;
                0
            }
            BOTLIB_AI_MOVE_IN_DIRECTION => {
                let dir = self.ai_vec(i(2))?;
                self.with_botlib(|lib, imp| lib.bot_move_in_direction(imp, i(1), dir, f(3), i(4)))? as i32
            }
            BOTLIB_AI_RESET_AVOID_REACH => {
                self.with_botlib(|lib, _| lib.bot_reset_avoid_reach(i(1)))?;
                0
            }
            BOTLIB_AI_RESET_LAST_AVOID_REACH => {
                self.with_botlib(|lib, _| lib.bot_reset_last_avoid_reach(i(1)))?;
                0
            }
            BOTLIB_AI_REACHABILITY_AREA => {
                let origin = self.ai_vec(i(1))?;
                self.with_botlib(|lib, imp| lib.bot_reachability_area(imp, origin, i(2)))?
            }
            BOTLIB_AI_MOVEMENT_VIEW_TARGET => {
                let goal = self.ai_opt_goal(i(2))?;
                let target = self.with_botlib(|lib, _| lib.bot_movement_view_target(i(1), goal.as_ref(), i(3), f(4)))?;
                match target {
                    Some(t) => {
                        self.vm()?.write_vec3(i(5), t)?;
                        1
                    }
                    None => 0,
                }
            }
            BOTLIB_AI_PREDICT_VISIBLE_POSITION => {
                let origin = self.ai_vec(i(1))?;
                let goal = self.ai_opt_goal(i(3))?;
                let target = self.with_botlib(|lib, imp| {
                    lib.bot_predict_visible_position(imp, origin, i(2), goal.as_ref(), i(4))
                })?;
                match target {
                    Some(t) => {
                        self.vm()?.write_vec3(i(5), t)?;
                        1
                    }
                    None => 0,
                }
            }
            BOTLIB_AI_ALLOC_MOVE_STATE => self.with_botlib(|lib, _| lib.bot_alloc_move_state())?,
            BOTLIB_AI_FREE_MOVE_STATE => {
                self.with_botlib(|lib, _| lib.bot_free_move_state(i(1)))?;
                0
            }
            BOTLIB_AI_INIT_MOVE_STATE => {
                // C dereferences the pointer; NULL is ignored here
                if i(2) != 0 {
                    let init: BotInitMove = self.vm()?.read_pod(i(2))?;
                    self.with_botlib(|lib, _| lib.bot_init_move_state(i(1), &init))?;
                }
                0
            }

            // weapons (be_ai_weap.c)
            BOTLIB_AI_CHOOSE_BEST_FIGHT_WEAPON => {
                let inventory = self.ai_inventory(i(2))?;
                self.with_botlib(|lib, _| lib.bot_choose_best_fight_weapon(i(1), &inventory))?
            }
            BOTLIB_AI_GET_WEAPON_INFO => {
                // C copies the info only for a valid weapon and state
                if let Some(wi) = self.with_botlib(|lib, _| lib.bot_get_weapon_info(i(1), i(2)))? {
                    self.vm()?.write_pod(i(3), &wi)?;
                }
                0
            }
            BOTLIB_AI_LOAD_WEAPON_WEIGHTS => {
                let file = self.ai_str(i(2))?;
                self.with_botlib(|lib, imp| lib.bot_load_weapon_weights(imp, i(1), &file))?
            }
            BOTLIB_AI_ALLOC_WEAPON_STATE => self.with_botlib(|lib, _| lib.bot_alloc_weapon_state())?,
            BOTLIB_AI_FREE_WEAPON_STATE => {
                self.with_botlib(|lib, _| lib.bot_free_weapon_state(i(1)))?;
                0
            }
            BOTLIB_AI_RESET_WEAPON_STATE => {
                self.with_botlib(|lib, _| lib.bot_reset_weapon_state(i(1)))?;
                0
            }

            // genetic selection (be_ai_gen.c)
            BOTLIB_AI_GENETIC_PARENTS_AND_CHILD_SELECTION => {
                let numranks = i(1);
                // C copies at most 256 ranks after the "too many bots"
                // check; reading more is pointless
                let ranks = if numranks > 256 {
                    vec![0.0; 257] // only its length (> 256) matters
                } else {
                    read_f32s(self.vm()?, i(2), numranks.max(0) as usize)?
                };
                let r = self.with_botlib(|lib, _| lib.bot_genetic_parents_and_child_selection(&ranks))?;
                // C sets all three to 0 on failure
                let (p1, p2, c) = r.unwrap_or((0, 0, 0));
                let vm = self.vm()?;
                vm.write_i32(i(3), p1)?;
                vm.write_i32(i(4), p2)?;
                vm.write_i32(i(5), c)?;
                r.is_some() as i32
            }

            _ => 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use q3_botlib::ai::chat::{BotConsoleMessage, BotMatch};
    use q3_botlib::ai::goal::BotGoal;
    use q3_botlib::ai::movement::{BotAvoidSpot, BotInitMove, BotMoveResult};
    use q3_botlib::ai::weapon::WeaponInfo;

    /// The structs the game passes by pointer have the C (`be_ai_*.h`)
    /// layout of the 32-bit VM.
    #[test]
    fn vm_struct_sizes() {
        assert_eq!(size_of::<BotGoal>(), 56);
        assert_eq!(size_of::<BotMatch>(), 328);
        assert_eq!(size_of::<BotConsoleMessage>(), 276);
        assert_eq!(size_of::<BotInitMove>(), 68);
        assert_eq!(size_of::<BotMoveResult>(), 52);
        assert_eq!(size_of::<BotAvoidSpot>(), 20);
        assert_eq!(size_of::<WeaponInfo>(), 552);
    }
}
