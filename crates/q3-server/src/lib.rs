//! The game server.
//!
//! Port of `code/server` (`server.h`). The C globals `sv` (cleared each
//! map), `svs` (persistent) and `gvm` become fields of [`Server`]; the engine
//! core (cvars, commands, file system, network, collision map) is passed in
//! as [`Common`].
//!
//! Calls into the game module are re-entrant (a game system call such as
//! `trap_DropClient` calls `GAME_CLIENT_DISCONNECT` again), so the game VM is
//! not borrowed through the server while it runs: server code that may call
//! the game takes a [`Ctx`], which carries the VM separately.
//!
//! The game module is either the QVM (`vm/qagame.qvm`, run by `q3-vm`) or a
//! native Rust module implementing [`q3_game::GameExport`], registered with
//! [`Server::register_native_game`] and chosen with `vm_game 0` (ioq3
//! semantics: 0 (the Rust default) = native, falling back to the QVM when none is registered;
//! 1 or 2 = QVM). Both backends share one implementation of the
//! system calls: [`q3_game::GameImport`] on the server (`game_import.rs`);
//! the QVM syscall handler only marshals VM memory to and from it. A native
//! module's shared entities and player states live in the server
//! ([`NativeGameData`]); see the `q3-game` crate docs for the design and for
//! how calls that would re-enter a running native module are deferred.

mod bot;
mod botlib_aas;
mod botlib_ai;
mod ccmds;
mod client;
mod game;
mod game_import;
mod init;
mod main_loop;
mod netchan;
mod snapshot;
mod world;

use q3_common::common::Common;
use q3_common::cvar::{CvarRef, Cvars, flags};
use q3_common::error::Q3Result;
use q3_common::net::{NetAdr, NetSrc};
use q3_common::netchan::{Netchan, NetchanConfig};
use q3_shared::state::{EntityState, PlayerState, UserCmd};
use q3_shared::{MAX_CONFIGSTRINGS, MAX_GENTITIES, MAX_MAP_AREA_BYTES};
use q3_game::GameExport;
use q3_shared::game::SharedEntity;
use q3_vm::Vm;

pub use ccmds::OPERATOR_COMMANDS;
pub use main_loop::RconRequest;
pub use world::World;

/// `PERS_SCORE`: must not change, server and game both reference it.
pub const PERS_SCORE: usize = 0;
pub const MAX_ENT_CLUSTERS: usize = 16;
pub use q3_common::protocol::{
    MAX_DOWNLOAD_BLKSIZE, MAX_DOWNLOAD_WINDOW, MAX_PACKET_USERCMDS, MAX_RELIABLE_COMMANDS, PACKET_BACKUP, PACKET_MASK,
    SNAPFLAG_NOT_ACTIVE, SNAPFLAG_RATE_DELAYED, SNAPFLAG_SERVERCOUNT, clc, svc,
};
/// Max entities in one snapshot.
pub const MAX_SNAPSHOT_ENTITIES: usize = 256;
/// `MAX_CHALLENGES` is large to prevent a denial of service attack that
/// could cycle all of them out before legitimate users connected.
pub const MAX_CHALLENGES: usize = 1024;
pub const MAX_MASTER_SERVERS: usize = 5;

/// `svEntity_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SvEntity {
    pub(crate) world_sector: Option<usize>,
    pub(crate) next_in_sector: Option<usize>,
    /// For delta compression of initial sighting.
    pub baseline: EntityState,
    /// If -1, use headnode instead.
    pub num_clusters: i32,
    pub clusternums: [i32; MAX_ENT_CLUSTERS],
    /// If all the clusters don't fit in clusternums.
    pub last_cluster: i32,
    pub areanum: i32,
    pub areanum2: i32,
    /// Used to prevent double adding from portal views.
    pub snapshot_counter: i32,
}

/// `serverState_t`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ServerState {
    /// No map loaded.
    #[default]
    Dead,
    /// Spawning level entities.
    Loading,
    /// Actively running.
    Game,
}

/// `server_t`: the state of the current level, cleared each map.
pub struct Level {
    pub state: ServerState,
    /// If true, send configstring changes during `Loading`.
    pub restarting: bool,
    /// Changes each server start.
    pub server_id: i32,
    /// serverId before a map_restart.
    pub restarted_server_id: i32,
    /// The feed key used to compute the pure checksum strings.
    pub checksum_feed: i32,
    /// The serverId associated with the current checksumFeed.
    pub checksum_feed_server_id: i32,
    /// Incremented for each snapshot built.
    pub snapshot_counter: i32,
    /// <= 1000 / sv_frame->value
    pub time_residual: i32,
    pub configstrings: Vec<String>,
    pub sv_entities: Vec<SvEntity>,
    /// Position of the game's entity string parser (`G_GET_ENTITY_TOKEN`),
    /// `None` once it reached the end.
    pub entity_parse_point: Option<usize>,
    /// Where the game keeps its entities and clients (`trap_LocateGameData`).
    pub game_data: GameData,
    pub restart_time: i32,
    pub world: World,
}

impl Default for Level {
    fn default() -> Self {
        Level {
            state: ServerState::Dead,
            restarting: false,
            server_id: 0,
            restarted_server_id: 0,
            checksum_feed: 0,
            checksum_feed_server_id: 0,
            snapshot_counter: 0,
            time_residual: 0,
            configstrings: vec![String::new(); MAX_CONFIGSTRINGS],
            sv_entities: vec![SvEntity::default(); MAX_GENTITIES],
            entity_parse_point: Some(0),
            game_data: GameData::default(),
            restart_time: 0,
            world: World::default(),
        }
    }
}

/// The game data registered with `trap_LocateGameData`: addresses in VM
/// memory for the QVM, or the server-owned arrays of a native game.
#[derive(Debug, Clone, Default)]
pub struct GameData {
    pub gentities: i32,
    /// Size of the game's `gentity_t` (larger than `sharedEntity_t`).
    pub gentity_size: i32,
    /// Current number, <= MAX_GENTITIES.
    pub num_entities: i32,
    pub game_clients: i32,
    /// Will be > sizeof(playerState_t) due to game private data.
    pub game_client_size: i32,
    /// A native game's shared data; `None` for the QVM.
    pub native: Option<Box<NativeGameData>>,
}

/// The shared heads of a native game's entities and clients
/// (`sharedEntity_t` of `g_entities`, `playerState_t` of `level.clients`),
/// owned by the server and lent to the game through
/// [`q3_game::GameImport`].
#[derive(Debug, Clone)]
pub struct NativeGameData {
    /// `MAX_GENTITIES` entities.
    pub entities: Vec<SharedEntity>,
    /// One per client slot.
    pub clients: Vec<PlayerState>,
}

impl NativeGameData {
    /// Cleared arrays for `maxclients` client slots (like a freshly loaded
    /// VM data segment).
    pub fn new(maxclients: usize) -> Self {
        NativeGameData {
            entities: vec![SharedEntity::default(); MAX_GENTITIES],
            clients: vec![PlayerState::default(); maxclients],
        }
    }
}

/// `clientSnapshot_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClientSnapshot {
    pub areabytes: i32,
    /// Portal area visibility bits.
    pub areabits: [u8; MAX_MAP_AREA_BYTES],
    pub ps: PlayerState,
    pub num_entities: i32,
    /// Into the circular `snapshot_entities`. The entities MUST be in
    /// increasing state number order, otherwise the delta compression fails.
    pub first_entity: i32,
    /// Time the message was transmitted.
    pub message_sent: i32,
    /// Time the message was acked.
    pub message_acked: i32,
    /// Used to rate drop packets.
    pub message_size: i32,
}

/// `clientState_t`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum ClientState {
    /// Can be reused for a new connection.
    #[default]
    Free,
    /// Client has been disconnected, but don't reuse connection for a couple
    /// seconds.
    Zombie,
    /// Has been assigned to a client_t, but no gamestate yet.
    Connected,
    /// Gamestate has been sent, but client hasn't sent a usercmd.
    Primed,
    /// Client is fully in game.
    Active,
}

/// `client_t`.
pub struct Client {
    pub state: ClientState,
    /// Name, etc.
    pub userinfo: String,
    pub reliable_commands: Vec<String>,
    /// Last added reliable message, not necessarily sent or acknowledged.
    pub reliable_sequence: i32,
    /// Last acknowledged reliable message.
    pub reliable_acknowledge: i32,
    /// Last sent reliable message, not necessarily acknowledged yet.
    pub reliable_sent: i32,
    pub message_acknowledge: i32,
    /// netchan outgoingSequence of the gamestate.
    pub gamestate_message_num: i32,
    pub challenge: i32,
    pub last_usercmd: UserCmd,
    /// For delta compression.
    pub last_message_num: i32,
    /// Reliable client message sequence.
    pub last_client_command: i32,
    pub last_client_command_string: String,
    /// `SV_GentityNum(clientnum)` once the game knows the client.
    pub gentity: Option<i32>,
    /// Extracted from userinfo, high bits masked.
    pub name: String,

    // downloading
    /// If not empty, we are downloading.
    pub download_name: String,
    pub download: i32,
    /// Total bytes (can't use EOF because of paks).
    pub download_size: i32,
    /// Bytes sent.
    pub download_count: i32,
    /// Last block we sent to the client, awaiting ack.
    pub download_client_block: i32,
    /// Current block number.
    pub download_current_block: i32,
    /// Last block we xmited.
    pub download_xmit_block: i32,
    pub download_blocks: [Vec<u8>; MAX_DOWNLOAD_WINDOW],
    pub download_block_size: [i32; MAX_DOWNLOAD_WINDOW],
    /// We have sent the EOF block.
    pub download_eof: bool,
    /// Time we last got an ack from the client.
    pub download_send_time: i32,

    /// Frame last client usercmd message.
    pub delta_message: i32,
    /// svs.time when another reliable command will be allowed.
    pub next_reliable_time: i32,
    /// svs.time when packet was last received.
    pub last_packet_time: i32,
    /// svs.time when connection started.
    pub last_connect_time: i32,
    /// Send another snapshot when svs.time >= nextSnapshotTime.
    pub next_snapshot_time: i32,
    /// True if nextSnapshotTime was set based on rate instead of
    /// snapshotMsec.
    pub rate_delayed: bool,
    /// Must timeout a few frames in a row so debugging doesn't break.
    pub timeout_count: i32,
    /// Updates can be delta'd from here.
    pub frames: Box<[ClientSnapshot; PACKET_BACKUP]>,
    pub ping: i32,
    /// Bytes / second.
    pub rate: i32,
    /// Requests a snapshot every snapshotMsec unless rate choked.
    pub snapshot_msec: i32,
    pub pure_authentic: i32,
    /// Distinguishes between a bad pure checksum and no cp command at all.
    pub got_cp: bool,
    pub netchan: Netchan,
    /// Outgoing fragmented messages queued so they go out without UDP
    /// bursts.
    pub netchan_queue: std::collections::VecDeque<netchan::QueuedMsg>,
    /// Set by `SV_AddServerCommand` on overflow: the client is dropped with
    /// this reason at the next safe point (C drops it immediately, which
    /// needs the game VM).
    pub pending_drop: Option<String>,
}

impl Default for Client {
    fn default() -> Self {
        Client {
            state: ClientState::Free,
            userinfo: String::new(),
            reliable_commands: vec![String::new(); MAX_RELIABLE_COMMANDS],
            reliable_sequence: 0,
            reliable_acknowledge: 0,
            reliable_sent: 0,
            message_acknowledge: 0,
            gamestate_message_num: 0,
            challenge: 0,
            last_usercmd: UserCmd::default(),
            last_message_num: 0,
            last_client_command: 0,
            last_client_command_string: String::new(),
            gentity: None,
            name: String::new(),
            download_name: String::new(),
            download: 0,
            download_size: 0,
            download_count: 0,
            download_client_block: 0,
            download_current_block: 0,
            download_xmit_block: 0,
            download_blocks: Default::default(),
            download_block_size: [0; MAX_DOWNLOAD_WINDOW],
            download_eof: false,
            download_send_time: 0,
            delta_message: 0,
            next_reliable_time: 0,
            last_packet_time: 0,
            last_connect_time: 0,
            next_snapshot_time: 0,
            rate_delayed: false,
            timeout_count: 0,
            frames: Box::new([ClientSnapshot::default(); PACKET_BACKUP]),
            ping: 0,
            rate: 0,
            snapshot_msec: 0,
            pure_authentic: 0,
            got_cp: false,
            netchan: Netchan::new(NetSrc::Server, NetAdr::default(), 0),
            netchan_queue: Default::default(),
            pending_drop: None,
        }
    }
}

/// `challenge_t`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Challenge {
    pub adr: NetAdr,
    pub challenge: i32,
    /// Time the last packet was sent to the authorize server.
    pub time: i32,
    /// Time the challenge response was sent to client.
    pub ping_time: i32,
    /// Time the adr was first used, for authorize timeout checks.
    pub first_time: i32,
    pub connected: bool,
}

/// The server cvars (`sv_*` globals).
pub struct ServerCvars {
    pub fps: CvarRef,
    pub timeout: CvarRef,
    pub zombietime: CvarRef,
    pub rcon_password: CvarRef,
    pub private_password: CvarRef,
    pub allow_download: CvarRef,
    pub maxclients: CvarRef,
    pub private_clients: CvarRef,
    pub hostname: CvarRef,
    pub master: Vec<CvarRef>,
    pub reconnectlimit: CvarRef,
    pub showloss: CvarRef,
    pub pad_packets: CvarRef,
    pub killserver: CvarRef,
    pub mapname: CvarRef,
    pub map_checksum: CvarRef,
    pub serverid: CvarRef,
    pub max_rate: CvarRef,
    pub min_ping: CvarRef,
    pub max_ping: CvarRef,
    pub gametype: CvarRef,
    pub pure: CvarRef,
    pub flood_protect: CvarRef,
    pub lan_force_rate: CvarRef,
    pub strict_auth: CvarRef,
    pub sv_running: CvarRef,
    pub dedicated: CvarRef,
    pub netchan: NetchanConfig,
}

type NativeGameFactory = Box<dyn Fn(&q3_common::fs::FileSystem) -> Option<Box<dyn GameExport>>>;

/// The server: `svs` (persistent across maps), `sv` (the current level) and
/// the game VM.
pub struct Server {
    /// sv_init has completed.
    pub initialized: bool,
    /// Will be strictly increasing across level changes.
    pub time: i32,
    /// ^= SNAPFLAG_SERVERCOUNT every SV_SpawnServer().
    pub snap_flag_server_bit: i32,
    /// `[sv_maxclients]`
    pub clients: Vec<Client>,
    /// sv_maxclients * PACKET_BACKUP * MAX_PACKET_ENTITIES
    pub num_snapshot_entities: i32,
    /// Next snapshotEntities to use.
    pub next_snapshot_entities: i32,
    pub snapshot_entities: Vec<EntityState>,
    pub next_heartbeat_time: i32,
    /// To prevent invalid IPs from connecting.
    pub challenges: Vec<Challenge>,
    /// For rcon return messages.
    pub redirect_address: NetAdr,
    pub authorize_address: NetAdr,

    /// `sv`: the current level.
    pub sv: Level,
    /// `gvm`: the game module, when not running.
    pub(crate) game_vm: Option<GameModule>,
    /// Creates the native game module (`vm_game 0`).
    pub(crate) native_game_factory: Option<NativeGameFactory>,
    /// Game calls that would have re-entered a running native module, run
    /// when its export returns (see the `q3-game` crate docs).
    pub(crate) deferred_game_calls: std::collections::VecDeque<game::DeferredCall>,
    /// `botlib_export`: the bot library, taken out while a botlib call
    /// runs ([`Ctx::with_botlib`]).
    pub(crate) botlib: Option<Box<q3_botlib::Botlib>>,
    /// `bot_enable`, read when the game is loaded.
    pub(crate) bot_enable: bool,
    pub cvars: ServerCvars,
}

/// A loaded game module.
pub enum GameModule {
    /// `qagame.qvm` in the interpreter.
    Qvm(Vm),
    /// A native Rust module.
    Native(Box<dyn GameExport>),
}

/// Where the game module is while server code runs.
pub enum VmSlot<'a> {
    /// At the top level: the module can be created, replaced or freed.
    Top(&'a mut Option<GameModule>),
    /// Inside a QVM system call: the running VM.
    Nested(&'a mut Vm),
    /// Inside a native game's import call: the module is borrowed by the
    /// running export and can't be called (calls are deferred).
    NativeRunning,
}

impl VmSlot<'_> {
    /// The QVM, if the game module is one and is loaded.
    pub fn get(&mut self) -> Option<&mut Vm> {
        match self {
            VmSlot::Top(v) => match v.as_mut() {
                Some(GameModule::Qvm(vm)) => Some(vm),
                _ => None,
            },
            VmSlot::Nested(v) => Some(v),
            VmSlot::NativeRunning => None,
        }
    }

    /// True if a game module (QVM or native) is loaded.
    pub fn loaded(&self) -> bool {
        match self {
            VmSlot::Top(v) => v.is_some(),
            VmSlot::Nested(_) | VmSlot::NativeRunning => true,
        }
    }

    /// True inside a running native game's import call.
    pub fn native_running(&self) -> bool {
        matches!(self, VmSlot::NativeRunning)
    }
}

/// Everything server code needs while the game module may be called: the
/// server, the engine core and the game VM (taken out of the server for the
/// duration).
pub struct Ctx<'a> {
    pub sv: &'a mut Server,
    pub com: &'a mut Common,
    pub vm: VmSlot<'a>,
}

impl Server {
    /// `SV_Init`: registers the server cvars.
    pub fn new(com: &mut Common) -> Self {
        let cv = &mut com.cvars;
        let cvars = Self::register_cvars(cv);
        Server {
            initialized: false,
            time: 0,
            snap_flag_server_bit: 0,
            clients: Vec::new(),
            num_snapshot_entities: 0,
            next_snapshot_entities: 0,
            snapshot_entities: Vec::new(),
            next_heartbeat_time: 0,
            challenges: vec![Challenge::default(); MAX_CHALLENGES],
            redirect_address: NetAdr::default(),
            authorize_address: NetAdr::default(),
            sv: Level::default(),
            game_vm: None,
            native_game_factory: None,
            deferred_game_calls: Default::default(),
            // SV_BotInitBotLib
            botlib: Some(Box::default()),
            bot_enable: false,
            cvars,
        }
    }

    fn register_cvars(cv: &mut Cvars) -> ServerCvars {
        use flags::*;
        cv.get("dmflags", "0", SERVERINFO);
        cv.get("fraglimit", "20", SERVERINFO);
        cv.get("timelimit", "0", SERVERINFO);
        let gametype = cv.get("g_gametype", "0", SERVERINFO | LATCH);
        cv.get("sv_keywords", "", SERVERINFO);
        cv.get("protocol", &q3_common::PROTOCOL_VERSION.to_string(), SERVERINFO | ROM);
        let mapname = cv.get("mapname", "nomap", SERVERINFO | ROM);
        let private_clients = cv.get("sv_privateClients", "0", SERVERINFO);
        let hostname = cv.get("sv_hostname", "noname", SERVERINFO | ARCHIVE);
        let maxclients = cv.get("sv_maxclients", "8", SERVERINFO | LATCH);
        let max_rate = cv.get("sv_maxRate", "0", ARCHIVE | SERVERINFO);
        let min_ping = cv.get("sv_minPing", "0", ARCHIVE | SERVERINFO);
        let max_ping = cv.get("sv_maxPing", "0", ARCHIVE | SERVERINFO);
        let flood_protect = cv.get("sv_floodProtect", "1", ARCHIVE | SERVERINFO);
        let allow_download = cv.get("sv_allowDownload", "0", SERVERINFO);
        cv.get("sv_dlRate", "100", ARCHIVE | SERVERINFO);

        // systeminfo
        cv.get("sv_cheats", "1", SYSTEMINFO | ROM);
        let serverid = cv.get("sv_serverid", "0", SYSTEMINFO | ROM);
        let pure = cv.get("sv_pure", "1", SYSTEMINFO);
        cv.get("sv_paks", "", SYSTEMINFO | ROM);
        cv.get("sv_pakNames", "", SYSTEMINFO | ROM);
        cv.get("sv_referencedPaks", "", SYSTEMINFO | ROM);
        cv.get("sv_referencedPakNames", "", SYSTEMINFO | ROM);

        // server vars
        let rcon_password = cv.get("rconPassword", "", TEMP);
        let private_password = cv.get("sv_privatePassword", "", TEMP);
        let fps = cv.get("sv_fps", "20", TEMP);
        let timeout = cv.get("sv_timeout", "200", TEMP);
        let zombietime = cv.get("sv_zombietime", "2", TEMP);
        cv.get("nextmap", "", TEMP);

        // ioq3 fix: register both default directories.
        // A standalone game (`product::get().master_servers` false) has no
        // default directories.
        let master_defaults = if q3_common::product::get().master_servers {
            ["master.quake3arena.com", "directory.ioquake3.org", "", "", ""]
        } else {
            [""; MAX_MASTER_SERVERS]
        };
        let master = (0..MAX_MASTER_SERVERS)
            .map(|i| cv.get(&format!("sv_master{}", i + 1), master_defaults[i], if i < 2 { 0 } else { ARCHIVE }))
            .collect();
        let reconnectlimit = cv.get("sv_reconnectlimit", "3", 0);
        let showloss = cv.get("sv_showloss", "0", 0);
        let pad_packets = cv.get("sv_padPackets", "0", 0);
        let killserver = cv.get("sv_killserver", "0", 0);
        let map_checksum = cv.get("sv_mapChecksum", "", ROM);
        let lan_force_rate = cv.get("sv_lanForceRate", "1", ARCHIVE);
        let strict_auth = cv.get("sv_strictAuth", "1", ARCHIVE);
        let sv_running = cv.get("sv_running", "0", ROM);
        let dedicated = cv.get("dedicated", "0", LATCH);
        // ioq3 VM_Init: 0 = native module, 1/2 = QVM
        cv.get("vm_game", "0", ARCHIVE);

        // initialize bot cvars so they are listed and can be set before
        // loading the botlib (SV_BotInitCvars)
        Self::bot_init_cvars(cv);

        let port = cv.variable_integer("net_qport");
        ServerCvars {
            fps,
            timeout,
            zombietime,
            rcon_password,
            private_password,
            allow_download,
            maxclients,
            private_clients,
            hostname,
            master,
            reconnectlimit,
            showloss,
            pad_packets,
            killserver,
            mapname,
            map_checksum,
            serverid,
            max_rate,
            min_ping,
            max_ping,
            gametype,
            pure,
            flood_protect,
            lan_force_rate,
            strict_auth,
            sv_running,
            dedicated,
            netchan: NetchanConfig::new(cv, port),
        }
    }

    /// `SV_BotInitCvars`.
    fn bot_init_cvars(cv: &mut Cvars) {
        for (name, value, f) in [
            ("bot_enable", "1", 0),
            ("bot_developer", "0", flags::CHEAT),
            ("bot_debug", "0", flags::CHEAT),
            ("bot_maxdebugpolys", "2", 0),
            ("bot_groundonly", "1", 0),
            ("bot_reachability", "0", 0),
            ("bot_visualizejumppads", "0", flags::CHEAT),
            ("bot_forceclustering", "0", 0),
            ("bot_forcereachability", "0", 0),
            ("bot_forcewrite", "0", 0),
            ("bot_aasoptimize", "0", 0),
            ("bot_saveroutingcache", "0", 0),
            ("bot_thinktime", "100", flags::CHEAT),
            ("bot_reloadcharacters", "0", 0),
            ("bot_testichat", "0", 0),
            ("bot_testrchat", "0", 0),
            ("bot_testsolid", "0", flags::CHEAT),
            ("bot_testclusters", "0", flags::CHEAT),
            ("bot_fastchat", "0", 0),
            ("bot_nochat", "0", 0),
            ("bot_pause", "0", flags::CHEAT),
            ("bot_report", "0", flags::CHEAT),
            ("bot_grapple", "0", 0),
            ("bot_rocketjump", "1", 0),
            ("bot_challenge", "0", 0),
            ("bot_minplayers", "0", 0),
            ("bot_interbreedchar", "", flags::CHEAT),
            ("bot_interbreedbots", "10", flags::CHEAT),
            ("bot_interbreedcycle", "20", flags::CHEAT),
            ("bot_interbreedwrite", "", flags::CHEAT),
        ] {
            cv.get(name, value, f);
        }
    }

    /// Registers the native game module, used when `vm_game` is 0 (the
    /// replacement for ioq3's `qagame` shared library). `factory` is called
    /// at every map load (`SV_InitGameProgs`).
    pub fn register_native_game(&mut self, factory: impl Fn() -> Box<dyn GameExport> + 'static) {
        self.native_game_factory = Some(Box::new(move |_| Some(factory())));
    }

    /// Register the built-in baseq3 game. Mods supply their own qagame.qvm.
    pub fn register_baseq3_game(&mut self) {
        self.native_game_factory = Some(Box::new(|fs| {
            (!fs.mod_provides_vm("qagame")).then(|| Box::new(q3_game::Game::new()) as Box<dyn GameExport>)
        }));
    }

    /// The shared entity `n` of a native game (`None` for the QVM or out of
    /// range).
    pub fn native_entity(&self, n: usize) -> Option<&SharedEntity> {
        self.sv.game_data.native.as_ref()?.entities.get(n)
    }

    /// The player state of client `n` of a native game.
    pub fn native_player_state(&self, n: usize) -> Option<&PlayerState> {
        self.sv.game_data.native.as_ref()?.clients.get(n)
    }

    /// True if the loaded game module is native.
    pub fn game_is_native(&self) -> bool {
        matches!(self.game_vm, Some(GameModule::Native(_)))
    }

    /// The maxclients the client array was allocated for.
    pub fn maxclients(&self) -> usize {
        self.clients.len()
    }

    /// Runs `f` with a context holding the game VM.
    pub fn with_ctx<R>(&mut self, com: &mut Common, f: impl FnOnce(&mut Ctx) -> R) -> R {
        let mut vm = self.game_vm.take();
        let r = f(&mut Ctx { sv: self, com, vm: VmSlot::Top(&mut vm) });
        self.game_vm = vm;
        r
    }
}

impl Ctx<'_> {
    /// The game VM; an error if no game is loaded.
    pub(crate) fn vm(&mut self) -> Q3Result<&mut Vm> {
        match self.vm.get() {
            Some(vm) => Ok(vm),
            None => Err(q3_common::error::ComError::drop("no game module loaded")),
        }
    }
}

#[cfg(test)]
mod ffa_test;
#[cfg(test)]
mod damage_test;
