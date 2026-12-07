//! Shared bot AI types and constants: `bot_state_t` and the defines of
//! `code/game/ai_main.h`, `ai_dmq3.h`, `ai_dmnet.h`, `ai_team.h`.
//!
//! # Conventions for the ai_*.rs files
//!
//! - A C function `Foo(bot_state_t *bs, ...)` becomes
//!   `foo(g: &mut Game, imp: &mut dyn GameImport, bs: &mut BotState, ...)`.
//! - `botstates[]` is `g.ai_main.botstates: Vec<Option<Box<BotState>>>`.
//!   While a bot thinks (`BotAI`) its own state is *taken out* of that
//!   array and passed as `bs`, so `g` and `bs` can be borrowed together;
//!   `g.ai_main.botstates[bs.client]` is `None` during that time.
//! - `bs->ainode` is [`AiNode`]; `BotDeathmatchAI` dispatches it with
//!   `crate::ai_dmnet::run_ai_node`.
//! - `FloatTime()` is `g.ai_main.floattime`.
//! - Linked lists of the C state are indexes: waypoints are `Vec`s,
//!   `curpatrolpoint` an index into `patrolpoints`, the activate goal stack
//!   an index list into `activategoalheap`.

use q3_botlib::ai::goal::BotGoal;
use q3_shared::math::Vec3;
use q3_shared::state::{PlayerState, UserCmd};

use crate::local::BotSettings;

// ---------------------------------------------------------------------
// ai_main.h

/// `MAX_ITEMS`: inventory size.
pub const MAX_ITEMS: usize = 256;

// bot flags
/// Strafe to the right.
pub const BFL_STRAFERIGHT: i32 = 1;
/// Bot has attacked last ai frame.
pub const BFL_ATTACKED: i32 = 2;
/// Bot jumped during attack last frame.
pub const BFL_ATTACKJUMPED: i32 = 4;
/// Bot aimed at the enemy this frame.
pub const BFL_AIMATENEMY: i32 = 8;
/// Avoid obstacles by going to the right.
pub const BFL_AVOIDRIGHT: i32 = 16;
/// Bot has ideal view angles set.
pub const BFL_IDEALVIEWSET: i32 = 32;
/// Bot is in a suicidal fight.
pub const BFL_FIGHTSUICIDAL: i32 = 64;

// long term goal types
pub const LTG_TEAMHELP: i32 = 1;
pub const LTG_TEAMACCOMPANY: i32 = 2;
pub const LTG_DEFENDKEYAREA: i32 = 3;
pub const LTG_GETFLAG: i32 = 4;
pub const LTG_RUSHBASE: i32 = 5;
pub const LTG_RETURNFLAG: i32 = 6;
pub const LTG_CAMP: i32 = 7;
pub const LTG_CAMPORDER: i32 = 8;
pub const LTG_PATROL: i32 = 9;
pub const LTG_GETITEM: i32 = 10;
pub const LTG_KILL: i32 = 11;
pub const LTG_HARVEST: i32 = 12;
pub const LTG_ATTACKENEMYBASE: i32 = 13;
pub const LTG_MAKELOVE_UNDER: i32 = 14;
pub const LTG_MAKELOVE_ONTOP: i32 = 15;

// some goal dedication times (seconds)
pub const TEAM_HELP_TIME: f32 = 60.0;
pub const TEAM_ACCOMPANY_TIME: f32 = 600.0;
pub const TEAM_DEFENDKEYAREA_TIME: f32 = 600.0;
pub const TEAM_CAMP_TIME: f32 = 600.0;
pub const TEAM_PATROL_TIME: f32 = 600.0;
pub const TEAM_LEAD_TIME: f32 = 600.0;
pub const TEAM_GETITEM_TIME: f32 = 60.0;
pub const TEAM_KILL_SOMEONE: f32 = 180.0;
pub const TEAM_ATTACKENEMYBASE_TIME: f32 = 600.0;
pub const TEAM_HARVEST_TIME: f32 = 120.0;
pub const CTF_GETFLAG_TIME: f32 = 600.0;
pub const CTF_RUSHBASE_TIME: f32 = 120.0;
pub const CTF_RETURNFLAG_TIME: f32 = 180.0;
pub const CTF_ROAM_TIME: f32 = 60.0;

// patrol flags
pub const PATROL_LOOP: i32 = 1;
pub const PATROL_REVERSE: i32 = 2;
pub const PATROL_BACK: i32 = 4;

// teamplay task preference
pub const TEAMTP_DEFENDER: i32 = 1;
pub const TEAMTP_ATTACKER: i32 = 2;

// CTF strategy
pub const CTFS_AGRESSIVE: i32 = 1;

// copied from the aas file header
pub const PRESENCE_NONE: i32 = 1;
pub const PRESENCE_NORMAL: i32 = 2;
pub const PRESENCE_CROUCH: i32 = 4;

pub const MAX_PROXMINES: usize = 64;

/// `bot_waypoint_t` (check points and patrol points). The C list links
/// (`next`, `prev`) are the order of the containing `Vec`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BotWaypoint {
    pub inuse: bool,
    /// `char name[32]`.
    pub name: String,
    pub goal: BotGoal,
}

pub const MAX_ACTIVATESTACK: usize = 8;
pub const MAX_ACTIVATEAREAS: usize = 32;

/// `bot_activategoal_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BotActivateGoal {
    pub inuse: bool,
    /// Goal to activate (buttons etc.).
    pub goal: BotGoal,
    /// Time to activate something.
    pub time: f32,
    /// Time starting to activate something.
    pub start_time: f32,
    /// Time the goal was used.
    pub justused_time: f32,
    /// True if bot has to shoot to activate.
    pub shoot: bool,
    /// Weapon to be used for activation.
    pub weapon: i32,
    /// Target to shoot at to activate something.
    pub target: Vec3,
    /// Origin of the blocking entity to activate.
    pub origin: Vec3,
    /// Routing areas disabled by the blocking entity.
    pub areas: [i32; MAX_ACTIVATEAREAS],
    pub numareas: i32,
    /// True if the areas are disabled for the routing.
    pub areasdisabled: bool,
    /// Next activate goal on the stack (index into `activategoalheap`).
    pub next: Option<usize>,
}

/// The AI node a bot is in (`bs->ainode`, the `AINode_*` functions of
/// ai_dmnet.c).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiNode {
    Intermission,
    Observer,
    Respawn,
    Stand,
    SeekActivateEntity,
    SeekNbg,
    SeekLtg,
    BattleFight,
    BattleChase,
    BattleRetreat,
    BattleNbg,
}

/// `bot_state_t`.
#[derive(Debug, Clone)]
pub struct BotState {
    /// True if this state is used by a bot client.
    pub inuse: bool,
    /// Residual for the bot thinks (msec).
    pub botthink_residual: i32,
    /// Client number of the bot.
    pub client: i32,
    /// Entity number of the bot.
    pub entitynum: i32,
    /// Current player state.
    pub cur_ps: PlayerState,
    /// Last ps flags.
    pub last_e_flags: i32,
    /// Usercmd from last frame.
    pub lastucmd: UserCmd,
    /// Last entity event time.
    pub entityevent_time: [i32; 1024],
    /// Several bot settings.
    pub settings: BotSettings,
    /// Current AI node.
    pub ainode: Option<AiNode>,
    /// Time the bot thinks this frame.
    pub thinktime: f32,
    pub origin: Vec3,
    pub velocity: Vec3,
    pub presencetype: i32,
    /// Eye coordinates of the bot.
    pub eye: Vec3,
    /// The number of the area the bot is in.
    pub areanum: i32,
    /// Item amounts the bot has (`INVENTORY_*`).
    pub inventory: [i32; MAX_ITEMS],
    /// The travel flags the bot uses.
    pub tfl: i32,
    /// `BFL_*`.
    pub flags: i32,
    /// Wait until respawned.
    pub respawn_wait: bool,
    /// Health value previous frame.
    pub lasthealth: i32,
    pub lastkilledplayer: i32,
    pub lastkilledby: i32,
    pub botdeathtype: i32,
    pub enemydeathtype: i32,
    pub botsuicide: bool,
    pub enemysuicide: bool,
    /// True when the bot has just been setup (counts down).
    pub setupcount: i32,
    /// True when the map is being restarted.
    pub map_restart: bool,
    /// True when the bot used an enter game chat.
    pub entergamechat: bool,
    pub num_deaths: i32,
    pub num_kills: i32,
    pub revenge_enemy: i32,
    pub revenge_kills: i32,
    pub lastframe_health: i32,
    pub lasthitcount: i32,
    /// Chat to all or team.
    pub chatto: i32,
    /// Walker charactertic.
    pub walker: f32,
    /// Local bot time.
    pub ltime: f32,
    pub entergame_time: f32,
    pub ltg_time: f32,
    pub nbg_time: f32,
    pub respawn_time: f32,
    pub respawnchat_time: f32,
    pub chase_time: f32,
    pub enemyvisible_time: f32,
    pub check_time: f32,
    pub stand_time: f32,
    pub lastchat_time: f32,
    pub kamikaze_time: f32,
    pub invulnerability_time: f32,
    pub standfindenemy_time: f32,
    pub attackstrafe_time: f32,
    pub attackcrouch_time: f32,
    pub attackchase_time: f32,
    pub attackjump_time: f32,
    pub enemysight_time: f32,
    pub enemydeath_time: f32,
    pub enemyposition_time: f32,
    pub defendaway_time: f32,
    pub defendaway_range: f32,
    pub rushbaseaway_time: f32,
    pub attackaway_time: f32,
    pub harvestaway_time: f32,
    pub ctfroam_time: f32,
    pub killedenemy_time: f32,
    pub arrive_time: f32,
    pub lastair_time: f32,
    pub teleport_time: f32,
    pub camp_time: f32,
    pub camp_range: f32,
    pub weaponchange_time: f32,
    pub firethrottlewait_time: f32,
    pub firethrottleshoot_time: f32,
    pub notblocked_time: f32,
    pub blockedbyavoidspot_time: f32,
    pub predictobstacles_time: f32,
    pub predictobstacles_goalareanum: i32,
    pub aimtarget: Vec3,
    /// Enemy velocity 0.5 secs ago during battle.
    pub enemyvelocity: Vec3,
    /// Enemy origin 0.5 secs ago during battle.
    pub enemyorigin: Vec3,
    pub kamikazebody: i32,
    pub proxmines: [i32; MAX_PROXMINES],
    pub numproxmines: i32,
    /// The bot character handle.
    pub character: i32,
    /// Move state handle.
    pub ms: i32,
    /// Goal state handle.
    pub gs: i32,
    /// Chat state handle.
    pub cs: i32,
    /// Weapon state handle.
    pub ws: i32,
    /// Enemy entity number (-1: none).
    pub enemy: i32,
    pub lastenemyareanum: i32,
    pub lastenemyorigin: Vec3,
    pub weaponnum: i32,
    pub viewangles: Vec3,
    pub ideal_viewangles: Vec3,
    pub viewanglespeed: Vec3,
    /// Long term goal type (`LTG_*`).
    pub ltgtype: i32,
    // team goals
    pub teammate: i32,
    pub decisionmaker: i32,
    pub ordered: bool,
    pub order_time: f32,
    pub owndecision_time: i32,
    pub teamgoal: BotGoal,
    pub altroutegoal: BotGoal,
    pub reachedaltroutegoal_time: f32,
    pub teammessage_time: f32,
    pub teamgoal_time: f32,
    pub teammatevisible_time: f32,
    pub teamtaskpreference: i32,
    // last ordered team goal
    pub lastgoal_decisionmaker: i32,
    pub lastgoal_ltgtype: i32,
    pub lastgoal_teammate: i32,
    pub lastgoal_teamgoal: BotGoal,
    // for leading team mates
    pub lead_teammate: i32,
    pub lead_teamgoal: BotGoal,
    pub lead_time: f32,
    pub leadvisible_time: f32,
    pub leadmessage_time: f32,
    pub leadbackup_time: f32,
    /// `char teamleader[32]`: netname of the team leader.
    pub teamleader: String,
    pub askteamleader_time: f32,
    pub becometeamleader_time: f32,
    pub teamgiveorders_time: f32,
    pub lastflagcapture_time: f32,
    pub numteammates: i32,
    /// 0 = at base, 1 = not at base.
    pub redflagstatus: i32,
    pub blueflagstatus: i32,
    pub neutralflagstatus: i32,
    pub flagstatuschanged: bool,
    pub forceorders: bool,
    pub flagcarrier: i32,
    pub ctfstrategy: i32,
    /// `char subteam[32]`.
    pub subteam: String,
    pub formation_dist: f32,
    /// `char formation_teammate[16]`.
    pub formation_teammate: String,
    pub formation_angle: f32,
    pub formation_dir: Vec3,
    pub formation_origin: Vec3,
    pub formation_goal: BotGoal,
    /// First activate goal on the stack (index into `activategoalheap`).
    pub activatestack: Option<usize>,
    pub activategoalheap: [BotActivateGoal; MAX_ACTIVATESTACK],
    /// Check points.
    pub checkpoints: Vec<BotWaypoint>,
    /// Patrol points.
    pub patrolpoints: Vec<BotWaypoint>,
    /// Current patrol point the bot is going for (index into
    /// `patrolpoints`).
    pub curpatrolpoint: Option<usize>,
    pub patrolflags: i32,
}

impl Default for BotState {
    /// The all-zero C state (`memset(bs, 0, sizeof(bot_state_t))`).
    fn default() -> Self {
        BotState {
            inuse: false,
            botthink_residual: 0,
            client: 0,
            entitynum: 0,
            cur_ps: PlayerState::default(),
            last_e_flags: 0,
            lastucmd: UserCmd::default(),
            entityevent_time: [0; 1024],
            settings: BotSettings::default(),
            ainode: None,
            thinktime: 0.0,
            origin: Vec3::ZERO,
            velocity: Vec3::ZERO,
            presencetype: 0,
            eye: Vec3::ZERO,
            areanum: 0,
            inventory: [0; MAX_ITEMS],
            tfl: 0,
            flags: 0,
            respawn_wait: false,
            lasthealth: 0,
            lastkilledplayer: 0,
            lastkilledby: 0,
            botdeathtype: 0,
            enemydeathtype: 0,
            botsuicide: false,
            enemysuicide: false,
            setupcount: 0,
            map_restart: false,
            entergamechat: false,
            num_deaths: 0,
            num_kills: 0,
            revenge_enemy: 0,
            revenge_kills: 0,
            lastframe_health: 0,
            lasthitcount: 0,
            chatto: 0,
            walker: 0.0,
            ltime: 0.0,
            entergame_time: 0.0,
            ltg_time: 0.0,
            nbg_time: 0.0,
            respawn_time: 0.0,
            respawnchat_time: 0.0,
            chase_time: 0.0,
            enemyvisible_time: 0.0,
            check_time: 0.0,
            stand_time: 0.0,
            lastchat_time: 0.0,
            kamikaze_time: 0.0,
            invulnerability_time: 0.0,
            standfindenemy_time: 0.0,
            attackstrafe_time: 0.0,
            attackcrouch_time: 0.0,
            attackchase_time: 0.0,
            attackjump_time: 0.0,
            enemysight_time: 0.0,
            enemydeath_time: 0.0,
            enemyposition_time: 0.0,
            defendaway_time: 0.0,
            defendaway_range: 0.0,
            rushbaseaway_time: 0.0,
            attackaway_time: 0.0,
            harvestaway_time: 0.0,
            ctfroam_time: 0.0,
            killedenemy_time: 0.0,
            arrive_time: 0.0,
            lastair_time: 0.0,
            teleport_time: 0.0,
            camp_time: 0.0,
            camp_range: 0.0,
            weaponchange_time: 0.0,
            firethrottlewait_time: 0.0,
            firethrottleshoot_time: 0.0,
            notblocked_time: 0.0,
            blockedbyavoidspot_time: 0.0,
            predictobstacles_time: 0.0,
            predictobstacles_goalareanum: 0,
            aimtarget: Vec3::ZERO,
            enemyvelocity: Vec3::ZERO,
            enemyorigin: Vec3::ZERO,
            kamikazebody: 0,
            proxmines: [0; MAX_PROXMINES],
            numproxmines: 0,
            character: 0,
            ms: 0,
            gs: 0,
            cs: 0,
            ws: 0,
            enemy: 0,
            lastenemyareanum: 0,
            lastenemyorigin: Vec3::ZERO,
            weaponnum: 0,
            viewangles: Vec3::ZERO,
            ideal_viewangles: Vec3::ZERO,
            viewanglespeed: Vec3::ZERO,
            ltgtype: 0,
            teammate: 0,
            decisionmaker: 0,
            ordered: false,
            order_time: 0.0,
            owndecision_time: 0,
            teamgoal: BotGoal::default(),
            altroutegoal: BotGoal::default(),
            reachedaltroutegoal_time: 0.0,
            teammessage_time: 0.0,
            teamgoal_time: 0.0,
            teammatevisible_time: 0.0,
            teamtaskpreference: 0,
            lastgoal_decisionmaker: 0,
            lastgoal_ltgtype: 0,
            lastgoal_teammate: 0,
            lastgoal_teamgoal: BotGoal::default(),
            lead_teammate: 0,
            lead_teamgoal: BotGoal::default(),
            lead_time: 0.0,
            leadvisible_time: 0.0,
            leadmessage_time: 0.0,
            leadbackup_time: 0.0,
            teamleader: String::new(),
            askteamleader_time: 0.0,
            becometeamleader_time: 0.0,
            teamgiveorders_time: 0.0,
            lastflagcapture_time: 0.0,
            numteammates: 0,
            redflagstatus: 0,
            blueflagstatus: 0,
            neutralflagstatus: 0,
            flagstatuschanged: false,
            forceorders: false,
            flagcarrier: 0,
            ctfstrategy: 0,
            subteam: String::new(),
            formation_dist: 0.0,
            formation_teammate: String::new(),
            formation_angle: 0.0,
            formation_dir: Vec3::ZERO,
            formation_origin: Vec3::ZERO,
            formation_goal: BotGoal::default(),
            activatestack: None,
            activategoalheap: [BotActivateGoal::default(); MAX_ACTIVATESTACK],
            checkpoints: Vec::new(),
            patrolpoints: Vec::new(),
            curpatrolpoint: None,
            patrolflags: 0,
        }
    }
}

// ---------------------------------------------------------------------
// ai_dmq3.h

// ctf flags
pub const CTF_FLAG_NONE: i32 = 0;
pub const CTF_FLAG_RED: i32 = 1;
pub const CTF_FLAG_BLUE: i32 = 2;
// CTF skins
pub const CTF_SKIN_REDTEAM: &str = "red";
pub const CTF_SKIN_BLUETEAM: &str = "blue";

// ---------------------------------------------------------------------
// ai_dmnet.h

pub const MAX_NODESWITCHES: usize = 50;

// ---------------------------------------------------------------------
// botlib print types (botlib.h), re-exported for BotAI_Print

pub use q3_botlib::{PRT_ERROR, PRT_EXIT, PRT_FATAL, PRT_MESSAGE, PRT_WARNING};

// ---------------------------------------------------------------------
// inv.h, chars.h, syn.h (botfiles headers shared with the game)

pub const CHARACTERISTIC_NAME: i32 = 0;
pub const CHARACTERISTIC_GENDER: i32 = 1;
pub const CHARACTERISTIC_ATTACK_SKILL: i32 = 2;
pub const CHARACTERISTIC_WEAPONWEIGHTS: i32 = 3;
pub const CHARACTERISTIC_VIEW_FACTOR: i32 = 4;
pub const CHARACTERISTIC_VIEW_MAXCHANGE: i32 = 5;
pub const CHARACTERISTIC_REACTIONTIME: i32 = 6;
pub const CHARACTERISTIC_AIM_ACCURACY: i32 = 7;
pub const CHARACTERISTIC_AIM_ACCURACY_MACHINEGUN: i32 = 8;
pub const CHARACTERISTIC_AIM_ACCURACY_SHOTGUN: i32 = 9;
pub const CHARACTERISTIC_AIM_ACCURACY_ROCKETLAUNCHER: i32 = 10;
pub const CHARACTERISTIC_AIM_ACCURACY_GRENADELAUNCHER: i32 = 11;
pub const CHARACTERISTIC_AIM_ACCURACY_LIGHTNING: i32 = 12;
pub const CHARACTERISTIC_AIM_ACCURACY_PLASMAGUN: i32 = 13;
pub const CHARACTERISTIC_AIM_ACCURACY_RAILGUN: i32 = 14;
pub const CHARACTERISTIC_AIM_ACCURACY_BFG10K: i32 = 15;
pub const CHARACTERISTIC_AIM_SKILL: i32 = 16;
pub const CHARACTERISTIC_AIM_SKILL_ROCKETLAUNCHER: i32 = 17;
pub const CHARACTERISTIC_AIM_SKILL_GRENADELAUNCHER: i32 = 18;
pub const CHARACTERISTIC_AIM_SKILL_PLASMAGUN: i32 = 19;
pub const CHARACTERISTIC_AIM_SKILL_BFG10K: i32 = 20;
pub const CHARACTERISTIC_CHAT_FILE: i32 = 21;
pub const CHARACTERISTIC_CHAT_NAME: i32 = 22;
pub const CHARACTERISTIC_CHAT_CPM: i32 = 23;
pub const CHARACTERISTIC_CHAT_INSULT: i32 = 24;
pub const CHARACTERISTIC_CHAT_MISC: i32 = 25;
pub const CHARACTERISTIC_CHAT_STARTENDLEVEL: i32 = 26;
pub const CHARACTERISTIC_CHAT_ENTEREXITGAME: i32 = 27;
pub const CHARACTERISTIC_CHAT_KILL: i32 = 28;
pub const CHARACTERISTIC_CHAT_DEATH: i32 = 29;
pub const CHARACTERISTIC_CHAT_ENEMYSUICIDE: i32 = 30;
pub const CHARACTERISTIC_CHAT_HITTALKING: i32 = 31;
pub const CHARACTERISTIC_CHAT_HITNODEATH: i32 = 32;
pub const CHARACTERISTIC_CHAT_HITNOKILL: i32 = 33;
pub const CHARACTERISTIC_CHAT_RANDOM: i32 = 34;
pub const CHARACTERISTIC_CHAT_REPLY: i32 = 35;
pub const CHARACTERISTIC_CROUCHER: i32 = 36;
pub const CHARACTERISTIC_JUMPER: i32 = 37;
pub const CHARACTERISTIC_WALKER: i32 = 48;
pub const CHARACTERISTIC_WEAPONJUMPING: i32 = 38;
pub const CHARACTERISTIC_GRAPPLE_USER: i32 = 39;
pub const CHARACTERISTIC_ITEMWEIGHTS: i32 = 40;
pub const CHARACTERISTIC_AGGRESSION: i32 = 41;
pub const CHARACTERISTIC_SELFPRESERVATION: i32 = 42;
pub const CHARACTERISTIC_VENGEFULNESS: i32 = 43;
pub const CHARACTERISTIC_CAMPER: i32 = 44;
pub const CHARACTERISTIC_EASY_FRAGGER: i32 = 45;
pub const CHARACTERISTIC_ALERTNESS: i32 = 46;
pub const CHARACTERISTIC_FIRETHROTTLE: i32 = 47;
pub const INVENTORY_NONE: usize = 0;
pub const INVENTORY_ARMOR: usize = 1;
pub const INVENTORY_GAUNTLET: usize = 4;
pub const INVENTORY_SHOTGUN: usize = 5;
pub const INVENTORY_MACHINEGUN: usize = 6;
pub const INVENTORY_GRENADELAUNCHER: usize = 7;
pub const INVENTORY_ROCKETLAUNCHER: usize = 8;
pub const INVENTORY_LIGHTNING: usize = 9;
pub const INVENTORY_RAILGUN: usize = 10;
pub const INVENTORY_PLASMAGUN: usize = 11;
pub const INVENTORY_BFG10K: usize = 13;
pub const INVENTORY_GRAPPLINGHOOK: usize = 14;
pub const INVENTORY_NAILGUN: usize = 15;
pub const INVENTORY_PROXLAUNCHER: usize = 16;
pub const INVENTORY_CHAINGUN: usize = 17;
pub const INVENTORY_SHELLS: usize = 18;
pub const INVENTORY_BULLETS: usize = 19;
pub const INVENTORY_GRENADES: usize = 20;
pub const INVENTORY_CELLS: usize = 21;
pub const INVENTORY_LIGHTNINGAMMO: usize = 22;
pub const INVENTORY_ROCKETS: usize = 23;
pub const INVENTORY_SLUGS: usize = 24;
pub const INVENTORY_BFGAMMO: usize = 25;
pub const INVENTORY_NAILS: usize = 26;
pub const INVENTORY_MINES: usize = 27;
pub const INVENTORY_BELT: usize = 28;
pub const INVENTORY_HEALTH: usize = 29;
pub const INVENTORY_TELEPORTER: usize = 30;
pub const INVENTORY_MEDKIT: usize = 31;
pub const INVENTORY_KAMIKAZE: usize = 32;
pub const INVENTORY_PORTAL: usize = 33;
pub const INVENTORY_INVULNERABILITY: usize = 34;
pub const INVENTORY_QUAD: usize = 35;
pub const INVENTORY_ENVIRONMENTSUIT: usize = 36;
pub const INVENTORY_HASTE: usize = 37;
pub const INVENTORY_INVISIBILITY: usize = 38;
pub const INVENTORY_REGEN: usize = 39;
pub const INVENTORY_FLIGHT: usize = 40;
pub const INVENTORY_SCOUT: usize = 41;
pub const INVENTORY_GUARD: usize = 42;
pub const INVENTORY_DOUBLER: usize = 43;
pub const INVENTORY_AMMOREGEN: usize = 44;
pub const INVENTORY_REDFLAG: usize = 45;
pub const INVENTORY_BLUEFLAG: usize = 46;
pub const INVENTORY_NEUTRALFLAG: usize = 47;
pub const INVENTORY_REDCUBE: usize = 48;
pub const INVENTORY_BLUECUBE: usize = 49;
pub const ENEMY_HORIZONTAL_DIST: usize = 200;
pub const ENEMY_HEIGHT: usize = 201;
pub const NUM_VISIBLE_ENEMIES: usize = 202;
pub const NUM_VISIBLE_TEAMMATES: usize = 203;
pub const MODELINDEX_ARMORSHARD: i32 = 1;
pub const MODELINDEX_ARMORCOMBAT: i32 = 2;
pub const MODELINDEX_ARMORBODY: i32 = 3;
pub const MODELINDEX_HEALTHSMALL: i32 = 4;
pub const MODELINDEX_HEALTH: i32 = 5;
pub const MODELINDEX_HEALTHLARGE: i32 = 6;
pub const MODELINDEX_HEALTHMEGA: i32 = 7;
pub const MODELINDEX_GAUNTLET: i32 = 8;
pub const MODELINDEX_SHOTGUN: i32 = 9;
pub const MODELINDEX_MACHINEGUN: i32 = 10;
pub const MODELINDEX_GRENADELAUNCHER: i32 = 11;
pub const MODELINDEX_ROCKETLAUNCHER: i32 = 12;
pub const MODELINDEX_LIGHTNING: i32 = 13;
pub const MODELINDEX_RAILGUN: i32 = 14;
pub const MODELINDEX_PLASMAGUN: i32 = 15;
pub const MODELINDEX_BFG10K: i32 = 16;
pub const MODELINDEX_GRAPPLINGHOOK: i32 = 17;
pub const MODELINDEX_SHELLS: i32 = 18;
pub const MODELINDEX_BULLETS: i32 = 19;
pub const MODELINDEX_GRENADES: i32 = 20;
pub const MODELINDEX_CELLS: i32 = 21;
pub const MODELINDEX_LIGHTNINGAMMO: i32 = 22;
pub const MODELINDEX_ROCKETS: i32 = 23;
pub const MODELINDEX_SLUGS: i32 = 24;
pub const MODELINDEX_BFGAMMO: i32 = 25;
pub const MODELINDEX_TELEPORTER: i32 = 26;
pub const MODELINDEX_MEDKIT: i32 = 27;
pub const MODELINDEX_QUAD: i32 = 28;
pub const MODELINDEX_ENVIRONMENTSUIT: i32 = 29;
pub const MODELINDEX_HASTE: i32 = 30;
pub const MODELINDEX_INVISIBILITY: i32 = 31;
pub const MODELINDEX_REGEN: i32 = 32;
pub const MODELINDEX_FLIGHT: i32 = 33;
pub const MODELINDEX_REDFLAG: i32 = 34;
pub const MODELINDEX_BLUEFLAG: i32 = 35;
pub const MODELINDEX_KAMIKAZE: i32 = 36;
pub const MODELINDEX_PORTAL: i32 = 37;
pub const MODELINDEX_INVULNERABILITY: i32 = 38;
pub const MODELINDEX_NAILS: i32 = 39;
pub const MODELINDEX_MINES: i32 = 40;
pub const MODELINDEX_BELT: i32 = 41;
pub const MODELINDEX_SCOUT: i32 = 42;
pub const MODELINDEX_GUARD: i32 = 43;
pub const MODELINDEX_DOUBLER: i32 = 44;
pub const MODELINDEX_AMMOREGEN: i32 = 45;
pub const MODELINDEX_NEUTRALFLAG: i32 = 46;
pub const MODELINDEX_REDCUBE: i32 = 47;
pub const MODELINDEX_BLUECUBE: i32 = 48;
pub const MODELINDEX_NAILGUN: i32 = 49;
pub const MODELINDEX_PROXLAUNCHER: i32 = 50;
pub const MODELINDEX_CHAINGUN: i32 = 51;
pub const WEAPONINDEX_GAUNTLET: i32 = 1;
pub const WEAPONINDEX_MACHINEGUN: i32 = 2;
pub const WEAPONINDEX_SHOTGUN: i32 = 3;
pub const WEAPONINDEX_GRENADE_LAUNCHER: i32 = 4;
pub const WEAPONINDEX_ROCKET_LAUNCHER: i32 = 5;
pub const WEAPONINDEX_LIGHTNING: i32 = 6;
pub const WEAPONINDEX_RAILGUN: i32 = 7;
pub const WEAPONINDEX_PLASMAGUN: i32 = 8;
pub const WEAPONINDEX_BFG: i32 = 9;
pub const WEAPONINDEX_GRAPPLING_HOOK: i32 = 10;
pub const WEAPONINDEX_NAILGUN: i32 = 11;
pub const WEAPONINDEX_PROXLAUNCHER: i32 = 12;
pub const WEAPONINDEX_CHAINGUN: i32 = 13;
pub const CONTEXT_ALL: u32 = 0xFFFFFFFF;
pub const CONTEXT_NORMAL: u32 = 1;
pub const CONTEXT_NEARBYITEM: u32 = 2;
pub const CONTEXT_CTFREDTEAM: u32 = 4;
pub const CONTEXT_CTFBLUETEAM: u32 = 8;
pub const CONTEXT_REPLY: u32 = 16;
pub const CONTEXT_OBELISKREDTEAM: u32 = 32;
pub const CONTEXT_OBELISKBLUETEAM: u32 = 64;
pub const CONTEXT_HARVESTERREDTEAM: u32 = 128;
pub const CONTEXT_HARVESTERBLUETEAM: u32 = 256;
pub const CONTEXT_NAMES: u32 = 1024;

// ---------------------------------------------------------------------
// be_ai_chat.h console message types

pub const CMS_NORMAL: i32 = 0;
pub const CMS_CHAT: i32 = 1;

// ---------------------------------------------------------------------
// match.h (message types, subtypes and variables of botfiles/match.c)

pub const EC: &str = "\x19";
pub const MTCONTEXT_MISC: u32 = 2;
pub const MTCONTEXT_INITIALTEAMCHAT: u32 = 4;
pub const MTCONTEXT_TIME: u32 = 8;
pub const MTCONTEXT_TEAMMATE: u32 = 16;
pub const MTCONTEXT_ADDRESSEE: u32 = 32;
pub const MTCONTEXT_PATROLKEYAREA: u32 = 64;
pub const MTCONTEXT_REPLYCHAT: u32 = 128;
pub const MTCONTEXT_CTF: u32 = 256;
pub const MSG_NEWLEADER: i32 = 1;
pub const MSG_ENTERGAME: i32 = 2;
pub const MSG_HELP: i32 = 3;
pub const MSG_ACCOMPANY: i32 = 4;
pub const MSG_DEFENDKEYAREA: i32 = 5;
pub const MSG_RUSHBASE: i32 = 6;
pub const MSG_GETFLAG: i32 = 7;
pub const MSG_STARTTEAMLEADERSHIP: i32 = 8;
pub const MSG_STOPTEAMLEADERSHIP: i32 = 9;
pub const MSG_WHOISTEAMLAEDER: i32 = 10;
pub const MSG_WAIT: i32 = 11;
pub const MSG_WHATAREYOUDOING: i32 = 12;
pub const MSG_JOINSUBTEAM: i32 = 13;
pub const MSG_LEAVESUBTEAM: i32 = 14;
pub const MSG_CREATENEWFORMATION: i32 = 15;
pub const MSG_FORMATIONPOSITION: i32 = 16;
pub const MSG_FORMATIONSPACE: i32 = 17;
pub const MSG_DOFORMATION: i32 = 18;
pub const MSG_DISMISS: i32 = 19;
pub const MSG_CAMP: i32 = 20;
pub const MSG_CHECKPOINT: i32 = 21;
pub const MSG_PATROL: i32 = 22;
pub const MSG_LEADTHEWAY: i32 = 23;
pub const MSG_GETITEM: i32 = 24;
pub const MSG_KILL: i32 = 25;
pub const MSG_WHEREAREYOU: i32 = 26;
pub const MSG_RETURNFLAG: i32 = 27;
pub const MSG_WHATISMYCOMMAND: i32 = 28;
pub const MSG_WHICHTEAM: i32 = 29;
pub const MSG_TASKPREFERENCE: i32 = 30;
pub const MSG_ATTACKENEMYBASE: i32 = 31;
pub const MSG_HARVEST: i32 = 32;
pub const MSG_SUICIDE: i32 = 33;
pub const MSG_ME: i32 = 100;
pub const MSG_EVERYONE: i32 = 101;
pub const MSG_MULTIPLENAMES: i32 = 102;
pub const MSG_NAME: i32 = 103;
pub const MSG_PATROLKEYAREA: i32 = 104;
pub const MSG_MINUTES: i32 = 105;
pub const MSG_SECONDS: i32 = 106;
pub const MSG_FOREVER: i32 = 107;
pub const MSG_FORALONGTIME: i32 = 108;
pub const MSG_FORAWHILE: i32 = 109;
pub const MSG_CHATALL: i32 = 200;
pub const MSG_CHATTEAM: i32 = 201;
pub const MSG_CHATTELL: i32 = 202;
pub const MSG_CTF: i32 = 300;
pub const ST_SOMEWHERE: i32 = 0;
pub const ST_NEARITEM: i32 = 1;
pub const ST_ADDRESSED: i32 = 2;
pub const ST_METER: i32 = 4;
pub const ST_FEET: i32 = 8;
pub const ST_TIME: i32 = 16;
pub const ST_HERE: i32 = 32;
pub const ST_THERE: i32 = 64;
pub const ST_I: i32 = 128;
pub const ST_MORE: i32 = 256;
pub const ST_BACK: i32 = 512;
pub const ST_REVERSE: i32 = 1024;
pub const ST_SOMEONE: i32 = 2048;
pub const ST_GOTFLAG: i32 = 4096;
pub const ST_CAPTUREDFLAG: i32 = 8192;
pub const ST_RETURNEDFLAG: i32 = 16384;
pub const ST_TEAM: i32 = 32768;
pub const ST_1FCTFGOTFLAG: i32 = 65535;
pub const ST_DEFENDER: i32 = 1;
pub const ST_ATTACKER: i32 = 2;
pub const ST_ROAMER: i32 = 4;
pub const THE_ENEMY: i32 = 7;
pub const THE_TEAM: i32 = 7;
pub const NETNAME: i32 = 0;
pub const PLACE: i32 = 1;
pub const FLAG: i32 = 1;
pub const MESSAGE: i32 = 2;
pub const ADDRESSEE: i32 = 2;
pub const ITEM: i32 = 3;
pub const TEAMMATE: i32 = 4;
pub const TEAMNAME: i32 = 4;
pub const ENEMY: i32 = 4;
pub const KEYAREA: i32 = 5;
pub const FORMATION: i32 = 5;
pub const POSITION: i32 = 5;
pub const NUMBER: i32 = 5;
pub const TIME: i32 = 6;
pub const NAME: i32 = 6;
pub const MORE: i32 = 6;

// ---------------------------------------------------------------------
// ui/menudef.h voice chats (BotVoiceChat is empty without MISSIONPACK)

pub const VOICECHAT_GETFLAG: &str = "getflag";
pub const VOICECHAT_OFFENSE: &str = "offense";
pub const VOICECHAT_DEFEND: &str = "defend";
pub const VOICECHAT_DEFENDFLAG: &str = "defendflag";
pub const VOICECHAT_PATROL: &str = "patrol";
pub const VOICECHAT_CAMP: &str = "camp";
pub const VOICECHAT_FOLLOWME: &str = "followme";
pub const VOICECHAT_RETURNFLAG: &str = "returnflag";
pub const VOICECHAT_FOLLOWFLAGCARRIER: &str = "followflagcarrier";
pub const VOICECHAT_YES: &str = "yes";
pub const VOICECHAT_NO: &str = "no";
pub const VOICECHAT_ONGETFLAG: &str = "ongetflag";
pub const VOICECHAT_ONOFFENSE: &str = "onoffense";
pub const VOICECHAT_ONDEFENSE: &str = "ondefense";
pub const VOICECHAT_ONPATROL: &str = "onpatrol";
pub const VOICECHAT_ONCAMPING: &str = "oncamp";
pub const VOICECHAT_ONFOLLOW: &str = "onfollow";
pub const VOICECHAT_ONFOLLOWCARRIER: &str = "onfollowcarrier";
pub const VOICECHAT_ONRETURNFLAG: &str = "onreturnflag";
pub const VOICECHAT_INPOSITION: &str = "inposition";
pub const VOICECHAT_IHAVEFLAG: &str = "ihaveflag";
pub const VOICECHAT_BASEATTACK: &str = "baseattack";
pub const VOICECHAT_ENEMYHASFLAG: &str = "enemyhasflag";
pub const VOICECHAT_STARTLEADER: &str = "startleader";
pub const VOICECHAT_STOPLEADER: &str = "stopleader";
pub const VOICECHAT_TRASH: &str = "trash";
pub const VOICECHAT_WHOISLEADER: &str = "whoisleader";
pub const VOICECHAT_WANTONDEFENSE: &str = "wantondefense";
pub const VOICECHAT_WANTONOFFENSE: &str = "wantonoffense";
pub const VOICECHAT_KILLINSULT: &str = "kill_insult";
pub const VOICECHAT_TAUNT: &str = "taunt";
pub const VOICECHAT_DEATHINSULT: &str = "death_insult";
pub const VOICECHAT_KILLGAUNTLET: &str = "kill_gauntlet";
pub const VOICECHAT_PRAISE: &str = "praise";
