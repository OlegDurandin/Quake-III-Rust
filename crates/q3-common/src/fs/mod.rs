//! The virtual filesystem (`files.c`).
//!
//! Files are looked up through a list of search paths: game directories on
//! disk and the pk3 archives inside them. Later pk3s (alphabetically) and
//! mod directories take priority. All writes go below `fs_homepath`.

pub mod pk3;

use std::fs::{self, File, OpenOptions};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use q3_shared::strings::{atoi, eq_nocase};
use q3_shared::{com_dprintf, com_printf, latin1};

use crate::cmd::CmdArgs;
use crate::cvar::{CvarRef, Cvars, flags};
use crate::error::{ComError, Q3Result};
use crate::md4;
use pk3::ZipArchive;

/// The base game directory of the original game (`BASEGAME`).
pub const BASEGAME: &str = "baseq3";

static BASE_GAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Sets the base game directory for this process, as ioq3's `com_basegame`
/// does for a standalone game: a game built on the engine reads its own
/// directory in place of `baseq3`. Call it once, before the filesystem
/// starts; later calls are ignored. Returns whether it took effect.
pub fn set_base_game(name: &str) -> bool {
    BASE_GAME.set(name.to_owned()).is_ok()
}

/// The base game directory: [`BASEGAME`] unless [`set_base_game`] chose
/// another.
pub fn base_game() -> &'static str {
    BASE_GAME.get().map_or(BASEGAME, String::as_str)
}

pub const MAX_FILE_HANDLES: usize = 64;
pub const MAX_SEARCH_PATHS: usize = 4096;
const MAX_FOUND_FILES: usize = 0x1000;
const MAX_PAKFILES: usize = 1024;
const NUM_ID_PAKS: usize = 9;

/// Pak reference flags: which kinds of files have been loaded from a pak.
pub mod refs {
    pub const GENERAL: u32 = 0x01;
    pub const UI: u32 = 0x02;
    pub const CGAME: u32 = 0x04;
    pub const QAGAME: u32 = 0x08;
}

/// A loaded pk3 file (`pack_t`).
#[derive(Debug)]
pub struct Pack {
    /// Full OS path.
    pub filename: PathBuf,
    /// Name without `.pk3`, e.g. `pak0`.
    pub basename: String,
    /// Game directory, e.g. `baseq3`.
    pub gamename: String,
    pub checksum: i32,
    pub pure_checksum: i32,
    pub referenced: u32,
    zip: ZipArchive,
}

impl Pack {
    pub fn num_files(&self) -> usize {
        self.zip.entries().len()
    }
}

/// A game directory on disk (`directory_t`).
#[derive(Debug, Clone)]
pub struct Directory {
    /// Base path, e.g. `/Applications/Quake3`.
    pub path: String,
    /// Game directory, e.g. `baseq3`.
    pub gamedir: String,
}

#[derive(Debug)]
pub enum SearchPath {
    Pack(Box<Pack>),
    Dir(Directory),
}

/// File open modes for the VM interface (`fsMode_t`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsMode {
    Read,
    Write,
    Append,
    AppendSync,
}

impl FsMode {
    pub fn from_i32(v: i32) -> Option<Self> {
        Some(match v {
            0 => FsMode::Read,
            1 => FsMode::Write,
            2 => FsMode::Append,
            3 => FsMode::AppendSync,
            _ => return None,
        })
    }
}

/// Seek origins for the VM interface (`fsOrigin_t`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsOrigin {
    Cur,
    End,
    Set,
}

impl FsOrigin {
    pub fn from_i32(v: i32) -> Option<Self> {
        Some(match v {
            0 => FsOrigin::Cur,
            1 => FsOrigin::End,
            2 => FsOrigin::Set,
            _ => return None,
        })
    }
}

enum FileData {
    /// Contents of a pk3 entry, fully decompressed.
    Zip(Cursor<Vec<u8>>),
    Os(File),
}

struct OpenFile {
    data: FileData,
    name: String,
    sync: bool,
}

/// A file handle as handed to the VMs; 0 is never valid.
pub type FileHandle = i32;

/// Startup configuration (`Sys_DefaultInstallPath`, `Sys_DefaultHomePath`).
#[derive(Debug, Clone, Default)]
pub struct FsConfig {
    pub base_path: String,
    pub home_path: String,
}

pub struct FileSystem {
    search_paths: Vec<SearchPath>,
    /// Current game directory, a single name with no separators.
    gamedir: String,

    debug: CvarRef,
    pub basepath: CvarRef,
    pub homepath: CvarRef,
    basegame: CvarRef,
    /// `fs_game`.
    pub gamedirvar: CvarRef,

    handles: Vec<Option<OpenFile>>,

    pub read_count: usize,
    pub load_count: usize,
    pack_files: usize,
    fake_checksum: i32,
    checksum_feed: i32,
    reordered: bool,

    /// Never load anything from pk3 files that are not present at the server
    /// when pure.
    server_paks: Vec<i32>,
    server_pak_names: Vec<String>,
    /// Only used for autodownload.
    server_referenced_paks: Vec<i32>,
    server_referenced_pak_names: Vec<String>,

    last_valid_base: String,
    last_valid_game: String,
}

/// `FS_FilenameCompare` equivalence.
pub fn filename_eq(a: &str, b: &str) -> bool {
    pk3::normalize_name(a) == pk3::normalize_name(b)
}

/// `FS_PathCmp`: case-insensitive, `\` and `:` equal to `/`.
pub fn path_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let norm = |c: char| match c {
        '\\' | ':' => '/',
        c => c.to_ascii_uppercase(),
    };
    a.chars().map(norm).cmp(b.chars().map(norm))
}

fn ends_with_nocase(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len()
        && s.is_char_boundary(s.len() - suffix.len())
        && eq_nocase(&s[s.len() - suffix.len()..], suffix)
}

/// `FS_ReturnPath`: (directory part length, depth).
fn return_path(name: &str) -> (usize, usize) {
    let mut len = 0;
    let mut depth = 0;
    for (i, c) in name.char_indices() {
        if c == '/' || c == '\\' {
            len = i;
            depth += 1;
        }
    }
    (len, depth)
}

/// `FS_AddFileToList`: case-insensitive unique insert.
fn add_file_to_list(list: &mut Vec<String>, name: &str) {
    if list.len() == MAX_FOUND_FILES - 1 {
        return;
    }
    if list.iter().any(|n| eq_nocase(n, name)) {
        return;
    }
    list.push(name.to_owned());
}

/// `Sys_ListFiles`: files (or directories when `extension == "/"` or
/// `dirs_only`) in a directory, sorted by name.
pub fn sys_list_files(dir: &Path, extension: &str, dirs_only: bool) -> Vec<String> {
    let (extension, dirs_only) = if extension == "/" { ("", true) } else { (extension, dirs_only) };
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let Ok(meta) = fs::metadata(e.path()) else { continue };
        if meta.is_dir() != dirs_only {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if !extension.is_empty() && !ends_with_nocase(&name, extension) {
            continue;
        }
        if out.len() == MAX_FOUND_FILES - 1 {
            break;
        }
        out.push(name);
    }
    out.sort();
    out
}

/// `Sys_ListFilteredFiles`: recursive listing of paths matching `filter`.
fn sys_list_filtered_files(base: &Path, subdirs: &str, filter: &str, list: &mut Vec<String>) {
    if list.len() >= MAX_FOUND_FILES - 1 {
        return;
    }
    let search = if subdirs.is_empty() { base.to_owned() } else { base.join(subdirs) };
    let Ok(rd) = fs::read_dir(&search) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = fs::metadata(e.path()) else { continue };
        let filename =
            if subdirs.is_empty() { name.clone() } else { format!("{subdirs}/{name}") };
        if meta.is_dir() {
            sys_list_filtered_files(base, &filename, filter, list);
        }
        if list.len() >= MAX_FOUND_FILES - 1 {
            break;
        }
        if !q3_shared::strings::filter_path(filter, &filename, false) {
            continue;
        }
        list.push(filename);
    }
}

/// Extensions that may be read from directories on a pure server.
fn allowed_outside_pure(filename: &str) -> bool {
    let demo_ext = format!(".dm_{}", crate::PROTOCOL_VERSION);
    [".cfg", ".menu", ".game", ".dat", demo_ext.as_str()].iter().any(|e| ends_with_nocase(filename, e))
}

/// `FS_CreatePath`: creates the directories leading to `path`.
fn create_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if s.contains("..") || s.contains("::") {
        com_printf!("WARNING: refusing to create relative path \"{}\"\n", s);
        return false;
    }
    match path.parent() {
        Some(p) => fs::create_dir_all(p).is_ok(),
        None => true,
    }
}

impl FileSystem {
    /// `FS_InitFilesystem`: registers the cvars and builds the search path.
    /// Command-line `+set` overrides for the `fs_*` cvars must already have
    /// been applied to `cvars`.
    pub fn new(cvars: &mut Cvars, cfg: &FsConfig) -> Q3Result<Self> {
        let debug = cvars.get("fs_debug", "0", 0);
        let basepath = cvars.get("fs_basepath", &cfg.base_path, flags::INIT);
        let basegame = cvars.get("fs_basegame", "", flags::INIT);
        let home_default =
            if cfg.home_path.is_empty() { basepath.string().clone() } else { cfg.home_path.clone() };
        let homepath = cvars.get("fs_homepath", &home_default, flags::INIT);
        let gamedirvar = cvars.get("fs_game", "", flags::INIT | flags::SYSTEMINFO);

        let mut fs = Self {
            search_paths: Vec::new(),
            gamedir: String::new(),
            debug,
            basepath,
            homepath,
            basegame,
            gamedirvar,
            handles: (0..MAX_FILE_HANDLES).map(|_| None).collect(),
            read_count: 0,
            load_count: 0,
            pack_files: 0,
            fake_checksum: 0,
            checksum_feed: 0,
            reordered: false,
            server_paks: Vec::new(),
            server_pak_names: Vec::new(),
            server_referenced_paks: Vec::new(),
            server_referenced_pak_names: Vec::new(),
            last_valid_base: String::new(),
            last_valid_game: String::new(),
        };
        fs.startup(base_game());
        if !fs.file_exists("default.cfg") {
            return Err(ComError::fatal("Couldn't load default.cfg"));
        }
        fs.last_valid_base = fs.basepath.string().clone();
        fs.last_valid_game = fs.gamedirvar.string().clone();
        Ok(fs)
    }

    /// `FS_Startup`.
    fn startup(&mut self, game_name: &str) {
        com_printf!("----- FS_Startup -----\n");
        let base = self.basepath.string().clone();
        let home = self.homepath.string().clone();
        let home_differs = !eq_nocase(&home, &base);

        // add search path elements in reverse priority order
        let add_game = |fs: &mut Self, game: &str| {
            if !base.is_empty() {
                fs.add_game_directory(&base, game);
            }
            if !home.is_empty() && home_differs {
                fs.add_game_directory(&home, game);
            }
        };
        add_game(self, game_name);

        // check for additional base game so mods can be based upon other mods
        let basegame = self.basegame.string().clone();
        if !basegame.is_empty() && eq_nocase(game_name, base_game()) && !eq_nocase(&basegame, game_name) {
            add_game(self, &basegame);
        }
        // check for additional game folder for mods
        let gamedir = self.gamedirvar.string().clone();
        if !gamedir.is_empty() && eq_nocase(game_name, base_game()) && !eq_nocase(&gamedir, game_name) {
            add_game(self, &gamedir);
        }

        // reorder the pure pk3 files according to server order
        self.reorder_pure_paks();
        self.print_path();
        self.gamedirvar.set_modified(false);
        com_printf!("----------------------\n");
        com_printf!("{} files in pk3 files\n", self.pack_files);
    }

    /// `FS_AddGameDirectory`: adds the directory to the head of the path,
    /// then the pk3 files in it (later names override earlier ones).
    fn add_game_directory(&mut self, path: &str, dir: &str) {
        let exists = self.search_paths.iter().any(|sp| {
            matches!(sp, SearchPath::Dir(d) if eq_nocase(&d.path, path) && eq_nocase(&d.gamedir, dir))
        });
        if exists {
            return;
        }
        self.gamedir = dir.to_owned();
        self.search_paths.insert(0, SearchPath::Dir(Directory { path: path.to_owned(), gamedir: dir.to_owned() }));

        let os_dir = Path::new(path).join(dir);
        let mut pakfiles = sys_list_files(&os_dir, ".pk3", false);
        pakfiles.truncate(MAX_PAKFILES);
        pakfiles.sort_by(|a, b| path_cmp(a, b));
        for name in pakfiles {
            let os_path = os_dir.join(&name);
            match self.load_zip_file(&os_path, &name) {
                Some(mut pak) => {
                    pak.gamename = dir.to_owned();
                    self.search_paths.insert(0, SearchPath::Pack(Box::new(pak)));
                }
                None => com_printf!("WARNING: couldn't read {}\n", os_path.display()),
            }
        }
    }

    /// `FS_LoadZipFile`: opens a pk3 and computes its checksums from the
    /// CRCs of the non-empty files.
    fn load_zip_file(&mut self, path: &Path, basename: &str) -> Option<Pack> {
        let zip = ZipArchive::open(path).ok()?;
        self.pack_files += zip.entries().len();
        let header_longs: Vec<u8> = zip
            .entries()
            .iter()
            .filter(|e| e.uncompressed_size > 0)
            .flat_map(|e| e.crc.to_le_bytes())
            .collect();
        let checksum = md4::block_checksum(&header_longs) as i32;
        let pure_checksum = md4::block_checksum_key(&header_longs, self.checksum_feed) as i32;
        let basename = if basename.len() > 4 && ends_with_nocase(basename, ".pk3") {
            &basename[..basename.len() - 4]
        } else {
            basename
        };
        Some(Pack {
            filename: path.to_owned(),
            basename: basename.to_owned(),
            gamename: String::new(),
            checksum,
            pure_checksum,
            referenced: 0,
            zip,
        })
    }

    /// `FS_ReorderPurePaks`: moves the server's paks to the front, in the
    /// server's order.
    fn reorder_pure_paks(&mut self) {
        if self.server_paks.is_empty() {
            return;
        }
        self.reordered = false;
        let mut insert = 0;
        for &sum in &self.server_paks {
            let found = self.search_paths[insert..]
                .iter()
                .position(|sp| matches!(sp, SearchPath::Pack(p) if p.checksum == sum));
            if let Some(i) = found {
                self.reordered = true;
                let sp = self.search_paths.remove(insert + i);
                self.search_paths.insert(insert, sp);
                insert += 1;
            }
        }
    }

    /// `FS_Shutdown`: closes all files and drops the search path.
    pub fn shutdown(&mut self) {
        for h in &mut self.handles {
            *h = None;
        }
        self.search_paths.clear();
        self.pack_files = 0;
    }

    /// `FS_Restart`: rebuilds the search path, e.g. after `fs_game`
    /// changed or a new checksum feed arrived from a server. Returns true if
    /// `q3config.cfg` should be executed (the game directory changed).
    pub fn restart(&mut self, cvars: &mut Cvars, checksum_feed: i32) -> Q3Result<bool> {
        self.shutdown();
        self.checksum_feed = checksum_feed;
        self.clear_pak_references(0);
        self.startup(base_game());

        if !self.file_exists("default.cfg") {
            // this might happen when connecting to a pure server not using
            // BASEGAME/pak0.pk3 (for instance a TA demo server)
            if !self.last_valid_base.is_empty() {
                self.pure_server_set_loaded_paks("", "");
                let (b, g) = (std::mem::take(&mut self.last_valid_base), std::mem::take(&mut self.last_valid_game));
                cvars.set("fs_basepath", &b);
                cvars.set("fs_game", &g);
                self.restart(cvars, checksum_feed)?;
                return Err(ComError::drop("Invalid game folder\n"));
            }
            return Err(ComError::fatal("Couldn't load default.cfg"));
        }

        let exec_config = !eq_nocase(&self.gamedirvar.string(), &self.last_valid_game);
        self.last_valid_base = self.basepath.string().clone();
        self.last_valid_game = self.gamedirvar.string().clone();
        Ok(exec_config)
    }

    /// `FS_ConditionalRestart`: restarts if `fs_game` or the checksum feed
    /// changed. Returns `Some(exec_config)` if it restarted.
    pub fn conditional_restart(&mut self, cvars: &mut Cvars, checksum_feed: i32) -> Q3Result<Option<bool>> {
        if self.gamedirvar.modified() || checksum_feed != self.checksum_feed {
            return self.restart(cvars, checksum_feed).map(Some);
        }
        Ok(None)
    }

    pub fn gamedir(&self) -> &str {
        &self.gamedir
    }

    pub fn search_paths(&self) -> &[SearchPath] {
        &self.search_paths
    }

    /// `FS_BuildOSPath`.
    pub fn build_os_path(&self, base: &str, game: &str, qpath: &str) -> PathBuf {
        let game = if game.is_empty() { &self.gamedir } else { game };
        let mut p = PathBuf::from(base);
        p.push(game);
        for part in qpath.split(['/', '\\']).filter(|s| !s.is_empty()) {
            p.push(part);
        }
        p
    }

    /// `FS_FindVM`: whether the first eligible QVM comes from a mod.
    /// Baseq3 has a built-in implementation of each module. Looking up
    /// the provider must not read bytecode or record a pak reference.
    pub fn mod_provides_vm(&self, module: &str) -> bool {
        if filename_eq(&self.gamedir, base_game()) {
            return false;
        }
        let Some(index) = self.vm_search_path(module) else { return false };
        let game = match &self.search_paths[index] {
            SearchPath::Pack(p) => &p.gamename,
            SearchPath::Dir(d) => &d.gamedir,
        };
        !filename_eq(game, base_game())
    }

    fn vm_search_path(&self, module: &str) -> Option<usize> {
        let qpath = format!("vm/{module}.qvm");
        let qpath = self.sanitize(&qpath)?;
        self.search_paths.iter().position(|search| match search {
            SearchPath::Pack(p) => self.pak_is_pure(p) && p.zip.find(qpath).is_some(),
            SearchPath::Dir(d) => self.server_paks.is_empty()
                && self.build_os_path(&d.path, &d.gamedir, qpath).is_file(),
        })
    }

    /// `SV_TouchFile` (server download list): advertise the containing pak
    /// using its index. The dedicated server never executes client bytecode.
    pub fn reference_server_vm_download(&mut self, module: &str) {
        if let Some(index) = self.vm_search_path(module)
            && let SearchPath::Pack(p) = &mut self.search_paths[index]
        {
            p.referenced |= refs::GENERAL;
        }
    }

    /// Whether `FS_PureServerSetLoadedPaks` installed a pak allowlist.
    pub fn has_pure_pak_list(&self) -> bool {
        !self.server_paks.is_empty()
    }

    /// `FS_PakIsPure`.
    fn pak_is_pure(&self, pack: &Pack) -> bool {
        self.server_paks.is_empty() || self.server_paks.contains(&pack.checksum)
    }

    fn sanitize<'a>(&self, filename: &'a str) -> Option<&'a str> {
        let filename = filename.strip_prefix(['/', '\\']).unwrap_or(filename);
        if filename.contains("..") || filename.contains("::") {
            return None;
        }
        Some(filename)
    }

    /// Locates a file, updating pak reference flags. Returns the contents
    /// for a pak entry, or an OS path for a directory hit.
    fn locate(&mut self, filename: &str) -> Option<Located> {
        let filename = self.sanitize(filename)?;
        let pure = !self.server_paks.is_empty();
        for i in 0..self.search_paths.len() {
            let is_pure_pak = match &self.search_paths[i] {
                SearchPath::Pack(p) => self.pak_is_pure(p),
                SearchPath::Dir(_) => true,
            };
            match &mut self.search_paths[i] {
                SearchPath::Pack(pak) => {
                    if !is_pure_pak {
                        continue;
                    }
                    let Some(entry) = pak.zip.find(filename).cloned() else { continue };
                    // mark the pak as having been referenced and mark
                    // specifics on cgame and ui
                    if pak.referenced & refs::GENERAL == 0 {
                        let ignore = [".shader", ".txt", ".cfg", ".config", ".bot", ".arena", ".menu"]
                            .iter()
                            .any(|e| ends_with_nocase(filename, e))
                            || filename.contains("levelshots");
                        if !ignore {
                            pak.referenced |= refs::GENERAL;
                        }
                    }
                    if filename.contains("qagame.qvm") {
                        pak.referenced |= refs::QAGAME;
                    }
                    if filename.contains("cgame.qvm") {
                        pak.referenced |= refs::CGAME;
                    }
                    if filename.contains("ui.qvm") {
                        pak.referenced |= refs::UI;
                    }
                    if self.debug.is_set() {
                        com_printf!(
                            "FS_FOpenFileRead: {} (found in '{}')\n",
                            filename,
                            pak.filename.display()
                        );
                    }
                    return match pak.zip.read(&entry) {
                        Ok(data) => Some(Located::Data(data)),
                        Err(e) => {
                            com_printf!("ERROR: reading {} from {}: {}\n", filename, pak.filename.display(), e);
                            None
                        }
                    };
                }
                SearchPath::Dir(dir) => {
                    // if we are running restricted, or if the filesystem is
                    // configured for pure (fs_numServerPaks) the only files we
                    // will allow to come from the directory are .cfg files
                    if pure && !allowed_outside_pure(filename) {
                        continue;
                    }
                    let dir = dir.clone();
                    let path = self.build_os_path(&dir.path, &dir.gamedir, filename);
                    if !path.is_file() {
                        continue;
                    }
                    if !allowed_outside_pure(filename) {
                        self.fake_checksum = rand_i32();
                    }
                    if self.debug.is_set() {
                        com_printf!(
                            "FS_FOpenFileRead: {} (found in '{}/{}')\n",
                            filename,
                            dir.path,
                            dir.gamedir
                        );
                    }
                    return Some(Located::Path(path));
                }
            }
        }
        com_dprintf!("Can't find {}\n", filename);
        None
    }

    /// `FS_FileExists` / `FS_FOpenFileRead(name, NULL)`: true if the file
    /// is found anywhere on the search path. Does not touch references.
    pub fn file_exists(&self, filename: &str) -> bool {
        let Some(filename) = self.sanitize(filename) else { return false };
        self.search_paths.iter().any(|sp| match sp {
            SearchPath::Pack(p) => p.zip.find(filename).is_some(),
            SearchPath::Dir(d) => self.build_os_path(&d.path, &d.gamedir, filename).is_file(),
        })
    }

    /// `FS_ReadFile`: the whole file, or `None` if not found.
    pub fn read_file(&mut self, qpath: &str) -> Option<Vec<u8>> {
        let data = match self.locate(qpath)? {
            Located::Data(d) => d,
            Located::Path(p) => fs::read(p).ok()?,
        };
        self.load_count += 1;
        self.read_count += data.len();
        Some(data)
    }

    /// `FS_ReadFile` for text: decoded as Latin-1.
    pub fn read_text(&mut self, qpath: &str) -> Option<String> {
        self.read_file(qpath).map(|d| latin1::decode(&d))
    }

    /// Where [`FileSystem::write_file`] puts `qpath`: below
    /// `fs_homepath/<gamedir>` (our addition, for files written outside
    /// the frame, such as at shutdown).
    pub fn home_os_path(&self, qpath: &str) -> PathBuf {
        self.build_os_path(&self.homepath.string(), &self.gamedir, qpath)
    }

    /// `FS_WriteFile`: writes below `fs_homepath/<gamedir>`.
    pub fn write_file(&mut self, qpath: &str, data: &[u8]) {
        let path = self.build_os_path(&self.homepath.string(), &self.gamedir, qpath);
        if !create_path(&path) || fs::write(&path, data).is_err() {
            com_printf!("Failed to open {}\n", qpath);
        }
    }

    fn alloc_handle(&mut self, of: OpenFile) -> Q3Result<FileHandle> {
        let slot = (1..MAX_FILE_HANDLES)
            .find(|&i| self.handles[i].is_none())
            .ok_or_else(|| ComError::drop("FS_HandleForFile: none free"))?;
        self.handles[slot] = Some(of);
        Ok(slot as FileHandle)
    }

    fn handle_mut(&mut self, f: FileHandle) -> Q3Result<&mut OpenFile> {
        usize::try_from(f)
            .ok()
            .and_then(|i| self.handles.get_mut(i))
            .and_then(Option::as_mut)
            .ok_or_else(|| ComError::drop(format!("FS_FileForHandle: invalid handle {f}")))
    }

    /// `FS_FOpenFileRead`: opens a file for reading, returning the handle and
    /// length.
    pub fn fopen_read(&mut self, filename: &str) -> Q3Result<Option<(FileHandle, usize)>> {
        let Some(loc) = self.locate(filename) else { return Ok(None) };
        let (data, len) = match loc {
            Located::Data(d) => {
                let len = d.len();
                (FileData::Zip(Cursor::new(d)), len)
            }
            Located::Path(p) => match File::open(&p) {
                Ok(f) => {
                    let len = f.metadata().map(|m| m.len() as usize).unwrap_or(0);
                    (FileData::Os(f), len)
                }
                Err(_) => return Ok(None),
            },
        };
        let h = self.alloc_handle(OpenFile { data, name: filename.to_owned(), sync: false })?;
        Ok(Some((h, len)))
    }

    fn open_os_write(&mut self, path: PathBuf, name: &str, append: bool) -> Q3Result<Option<FileHandle>> {
        if self.debug.is_set() {
            com_printf!("FS_FOpenFile{}: {}\n", if append { "Append" } else { "Write" }, path.display());
        }
        if !create_path(&path) {
            return Ok(None);
        }
        let file = if append {
            OpenOptions::new().append(true).create(true).open(&path)
        } else {
            File::create(&path)
        };
        match file {
            Ok(f) => self.alloc_handle(OpenFile { data: FileData::Os(f), name: name.to_owned(), sync: false }).map(Some),
            Err(_) => Ok(None),
        }
    }

    /// `FS_FOpenFileWrite`.
    pub fn fopen_write(&mut self, filename: &str) -> Q3Result<Option<FileHandle>> {
        let path = self.build_os_path(&self.homepath.string(), &self.gamedir, filename);
        self.open_os_write(path, filename, false)
    }

    /// `FS_FOpenFileAppend`.
    pub fn fopen_append(&mut self, filename: &str) -> Q3Result<Option<FileHandle>> {
        let path = self.build_os_path(&self.homepath.string(), &self.gamedir, filename);
        self.open_os_write(path, filename, true)
    }

    /// `FS_FOpenFileByMode`: the VM interface. Returns the handle (0 on
    /// failure) and the length (`-1` on failure, 0 for writes).
    pub fn fopen_by_mode(&mut self, qpath: &str, mode: FsMode) -> Q3Result<(FileHandle, i32)> {
        let r = match mode {
            FsMode::Read => match self.fopen_read(qpath)? {
                Some((h, len)) => (h, len as i32),
                None => (0, -1),
            },
            FsMode::Write => match self.fopen_write(qpath)? {
                Some(h) => (h, 0),
                None => (0, -1),
            },
            FsMode::Append | FsMode::AppendSync => match self.fopen_append(qpath)? {
                Some(h) => (h, 0),
                None => (0, -1),
            },
        };
        if r.0 != 0 && mode == FsMode::AppendSync {
            self.handle_mut(r.0)?.sync = true;
        }
        Ok(r)
    }

    /// `FS_SV_FOpenFileWrite`: a path relative to `fs_homepath` itself.
    pub fn sv_fopen_write(&mut self, filename: &str) -> Q3Result<Option<FileHandle>> {
        let path = Path::new(&*self.homepath.string()).join(filename);
        self.open_os_write(path, filename, false)
    }

    /// `FS_SV_FOpenFileRead`: searches below the home path, then the base
    /// path.
    pub fn sv_fopen_read(&mut self, filename: &str) -> Q3Result<Option<(FileHandle, usize)>> {
        let candidates = [self.homepath.string().clone(), self.basepath.string().clone()];
        for base in candidates.iter().filter(|b| !b.is_empty()) {
            let path = Path::new(base).join(filename);
            if let Ok(f) = File::open(&path) {
                let len = f.metadata().map(|m| m.len() as usize).unwrap_or(0);
                let h = self.alloc_handle(OpenFile { data: FileData::Os(f), name: filename.to_owned(), sync: false })?;
                return Ok(Some((h, len)));
            }
        }
        Ok(None)
    }

    /// `FS_SV_FileExists`.
    pub fn sv_file_exists(&self, file: &str) -> bool {
        Path::new(&*self.homepath.string()).join(file).is_file()
    }

    /// `FS_SV_Rename`.
    pub fn sv_rename(&self, from: &str, to: &str) {
        let home = self.homepath.string().clone();
        let (a, b) = (Path::new(&home).join(from), Path::new(&home).join(to));
        if fs::rename(&a, &b).is_err() {
            // if it failed, try copying it
            if fs::copy(&a, &b).is_ok() {
                let _ = fs::remove_file(&a);
            }
        }
    }

    /// `FS_Rename`: within the current game directory.
    pub fn rename(&self, from: &str, to: &str) {
        let home = self.homepath.string().clone();
        let a = self.build_os_path(&home, &self.gamedir, from);
        let b = self.build_os_path(&home, &self.gamedir, to);
        if fs::rename(&a, &b).is_err() && fs::copy(&a, &b).is_ok() {
            let _ = fs::remove_file(&a);
        }
    }

    /// `FS_FCloseFile`.
    pub fn fclose(&mut self, f: FileHandle) {
        if let Some(slot) = usize::try_from(f).ok().and_then(|i| self.handles.get_mut(i)) {
            *slot = None;
        }
    }

    /// `FS_Read`: returns the number of bytes read.
    pub fn read(&mut self, buf: &mut [u8], f: FileHandle) -> Q3Result<usize> {
        let of = self.handle_mut(f)?;
        let mut total = 0;
        while total < buf.len() {
            let r = match &mut of.data {
                FileData::Zip(c) => c.read(&mut buf[total..]),
                FileData::Os(file) => file.read(&mut buf[total..]),
            };
            match r {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(ComError::fatal("FS_Read: -1 bytes read")),
            }
        }
        self.read_count += total;
        Ok(total)
    }

    /// `FS_Write`: returns the number of bytes written.
    pub fn write(&mut self, buf: &[u8], f: FileHandle) -> Q3Result<usize> {
        let of = self.handle_mut(f)?;
        match &mut of.data {
            FileData::Os(file) => {
                if file.write_all(buf).is_err() {
                    com_printf!("FS_Write: 0 bytes written\n");
                    return Ok(0);
                }
                if of.sync {
                    let _ = file.flush();
                }
                Ok(buf.len())
            }
            FileData::Zip(_) => Ok(0),
        }
    }

    /// `FS_Printf`.
    pub fn printf(&mut self, f: FileHandle, text: &str) -> Q3Result<()> {
        self.write(&latin1::encode(text), f).map(|_| ())
    }

    /// `FS_Seek`: returns 0 on success, -1 on failure.
    pub fn seek(&mut self, f: FileHandle, offset: i64, origin: FsOrigin) -> Q3Result<i32> {
        let of = self.handle_mut(f)?;
        let pos = match origin {
            FsOrigin::Cur => SeekFrom::Current(offset),
            FsOrigin::End => SeekFrom::End(offset),
            FsOrigin::Set => SeekFrom::Start(offset.max(0) as u64),
        };
        let r = match &mut of.data {
            FileData::Zip(c) => c.seek(pos),
            FileData::Os(file) => file.seek(pos),
        };
        Ok(if r.is_ok() { 0 } else { -1 })
    }

    /// `FS_FTell`.
    pub fn ftell(&mut self, f: FileHandle) -> Q3Result<i64> {
        let of = self.handle_mut(f)?;
        let r = match &mut of.data {
            FileData::Zip(c) => Ok(c.position()),
            FileData::Os(file) => file.stream_position(),
        };
        Ok(r.map(|p| p as i64).unwrap_or(-1))
    }

    /// `FS_Flush`.
    pub fn flush(&mut self, f: FileHandle) -> Q3Result<()> {
        if let FileData::Os(file) = &mut self.handle_mut(f)?.data {
            let _ = file.flush();
        }
        Ok(())
    }

    /// Name the file was opened with.
    pub fn handle_name(&mut self, f: FileHandle) -> Q3Result<String> {
        Ok(self.handle_mut(f)?.name.clone())
    }

    /// `FS_ListFilteredFiles`.
    pub fn list_filtered_files(&self, path: &str, extension: &str, filter: Option<&str>) -> Vec<String> {
        let mut path_len = path.len();
        if path.ends_with(['/', '\\']) {
            path_len -= 1;
        }
        let (_, path_depth) = return_path(path);
        let pure = !self.server_paks.is_empty();
        let mut list = Vec::new();

        for sp in &self.search_paths {
            match sp {
                SearchPath::Pack(pak) => {
                    // if we are pure, don't search for files on paks that
                    // aren't on the pure list
                    if !self.pak_is_pure(pak) {
                        continue;
                    }
                    for e in pak.zip.entries() {
                        let name = e.name.as_str();
                        if let Some(f) = filter {
                            if q3_shared::strings::filter_path(f, name, false) {
                                add_file_to_list(&mut list, name);
                            }
                            continue;
                        }
                        let (zpath_len, depth) = return_path(name);
                        if depth.saturating_sub(path_depth) > 2
                            || path_len > zpath_len
                            || !q3_shared::strings::eq_nocase_n(name, path, path_len)
                        {
                            continue;
                        }
                        if !ends_with_nocase(name, extension) {
                            continue;
                        }
                        let skip = if path_len > 0 { path_len + 1 } else { 0 };
                        if let Some(rest) = name.get(skip..) {
                            add_file_to_list(&mut list, rest);
                        }
                    }
                }
                SearchPath::Dir(dir) => {
                    // don't scan directories for files if we are pure
                    if pure {
                        continue;
                    }
                    let netpath = self.build_os_path(&dir.path, &dir.gamedir, path);
                    let files = match filter {
                        Some(f) => {
                            let mut v = Vec::new();
                            sys_list_filtered_files(&netpath, "", f, &mut v);
                            v
                        }
                        None => sys_list_files(&netpath, extension, false),
                    };
                    for name in files {
                        add_file_to_list(&mut list, &name);
                    }
                }
            }
        }
        list
    }

    /// `FS_ListFiles`.
    pub fn list_files(&self, path: &str, extension: &str) -> Vec<String> {
        self.list_filtered_files(path, extension, None)
    }

    /// `FS_GetFileList`: the VM interface, NUL-separated names in `out`.
    /// Returns the number of names that fit in `bufsize` bytes.
    pub fn get_file_list(&mut self, path: &str, extension: &str, bufsize: usize) -> (usize, Vec<u8>) {
        if eq_nocase(path, "$modlist") {
            return self.get_mod_list(bufsize);
        }
        let mut out = Vec::new();
        let mut n = 0;
        for f in self.list_files(path, extension) {
            let bytes = latin1::encode(&f);
            if out.len() + bytes.len() + 2 < bufsize {
                out.extend_from_slice(&bytes);
                out.push(0);
                n += 1;
            } else {
                break;
            }
        }
        (n, out)
    }

    /// `FS_GetModList`: pairs of (directory, description) for every mod
    /// directory that contains pk3 files.
    pub fn get_mod_list(&mut self, bufsize: usize) -> (usize, Vec<u8>) {
        let roots = [self.homepath.string().clone(), self.basepath.string().clone()];
        let mut dirs: Vec<String> = Vec::new();
        for r in roots.iter().filter(|r| !r.is_empty()) {
            for d in sys_list_files(Path::new(r), "", true) {
                if !dirs.iter().any(|x| eq_nocase(x, &d)) {
                    dirs.push(d);
                }
            }
        }
        let mut out = Vec::new();
        let mut n = 0;
        for name in dirs {
            if eq_nocase(&name, base_game()) || name.starts_with('.') {
                continue;
            }
            let has_paks = roots
                .iter()
                .filter(|r| !r.is_empty())
                .any(|r| !sys_list_files(&Path::new(r).join(&name), ".pk3", false).is_empty());
            if !has_paks {
                continue;
            }
            let desc = roots
                .iter()
                .filter(|r| !r.is_empty())
                .find_map(|r| fs::read(Path::new(r).join(&name).join("description.txt")).ok())
                .map(|d| latin1::decode_cstr(&d[..d.len().min(48)]))
                .unwrap_or_else(|| name.clone());
            let (nb, db) = (latin1::encode(&name), latin1::encode(&desc));
            if out.len() + nb.len() + 1 + db.len() + 1 + 1 < bufsize {
                out.extend_from_slice(&nb);
                out.push(0);
                out.extend_from_slice(&db);
                out.push(0);
                n += 1;
            } else {
                break;
            }
        }
        (n, out)
    }

    fn packs(&self) -> impl Iterator<Item = &Pack> {
        self.search_paths.iter().filter_map(|sp| match sp {
            SearchPath::Pack(p) => Some(&**p),
            SearchPath::Dir(_) => None,
        })
    }

    /// `FS_GamePureChecksum`: checksum of the pak qagame was loaded from.
    pub fn game_pure_checksum(&self) -> String {
        self.packs()
            .filter(|p| p.referenced & refs::QAGAME != 0)
            .last()
            .map(|p| p.checksum.to_string())
            .unwrap_or_default()
    }

    /// `FS_LoadedPakChecksums`.
    pub fn loaded_pak_checksums(&self) -> String {
        self.packs().map(|p| format!("{} ", p.checksum)).collect()
    }

    /// `FS_LoadedPakNames`.
    pub fn loaded_pak_names(&self) -> String {
        self.packs().map(|p| p.basename.as_str()).collect::<Vec<_>>().join(" ")
    }

    /// `FS_LoadedPakPureChecksums`.
    pub fn loaded_pak_pure_checksums(&self) -> String {
        self.packs().map(|p| format!("{} ", p.pure_checksum)).collect()
    }

    fn is_referenced_for_download(p: &Pack) -> bool {
        p.referenced != 0 || !q3_shared::strings::eq_nocase_n(&p.gamename, base_game(), base_game().len())
    }

    /// `FS_ReferencedPakChecksums`.
    pub fn referenced_pak_checksums(&self) -> String {
        self.packs()
            .filter(|p| Self::is_referenced_for_download(p))
            .map(|p| format!("{} ", p.checksum))
            .collect()
    }

    /// `FS_ReferencedPakNames`.
    pub fn referenced_pak_names(&self) -> String {
        let mut info = String::new();
        for p in self.packs() {
            if !info.is_empty() {
                info.push(' ');
            }
            if Self::is_referenced_for_download(p) {
                info.push_str(&p.gamename);
                info.push('/');
                info.push_str(&p.basename);
            }
        }
        info
    }

    /// `FS_ReferencedPakPureChecksums`: `"cgame ui @ ref1 ref2 ... sum "`.
    pub fn referenced_pak_pure_checksums(&self) -> String {
        let mut info = String::new();
        let mut checksum = self.checksum_feed;
        let mut num_paks = 0;
        let mut nflags = refs::CGAME;
        while nflags != 0 {
            if nflags & refs::GENERAL != 0 {
                info.push_str("@ ");
            }
            for p in self.packs() {
                if p.referenced & nflags != 0 {
                    info.push_str(&format!("{} ", p.pure_checksum));
                    if nflags & (refs::CGAME | refs::UI) != 0 {
                        break;
                    }
                    checksum ^= p.pure_checksum;
                    num_paks += 1;
                }
            }
            if self.fake_checksum != 0 {
                info.push_str(&format!("{} ", self.fake_checksum));
            }
            nflags >>= 1;
        }
        checksum ^= num_paks;
        info.push_str(&format!("{checksum} "));
        info
    }

    /// `FS_ClearPakReferences`: 0 clears all flags.
    pub fn clear_pak_references(&mut self, flags: u32) {
        let mask = if flags == 0 { u32::MAX } else { flags };
        for sp in &mut self.search_paths {
            if let SearchPath::Pack(p) = sp {
                p.referenced &= !mask;
            }
        }
    }

    /// `FS_PureServerSetLoadedPaks`: an empty list allows all data sources.
    /// Returns true if a filesystem restart is required.
    pub fn pure_server_set_loaded_paks(&mut self, pak_sums: &str, pak_names: &str) -> bool {
        let sums = CmdArgs::tokenize(pak_sums);
        self.server_paks = sums.as_slice().iter().take(MAX_SEARCH_PATHS).map(|s| atoi(s)).collect();
        let mut restart = false;
        if !self.server_paks.is_empty() {
            com_dprintf!("Connected to a pure server.\n");
        } else if self.reordered {
            // this is the case where we left a pure server and our search
            // path was reordered
            com_dprintf!("FS search reorder is required\n");
            restart = true;
        }
        self.server_pak_names = CmdArgs::tokenize(pak_names).as_slice().iter().take(MAX_SEARCH_PATHS).cloned().collect();
        restart
    }

    /// `FS_PureServerSetReferencedPaks`.
    pub fn pure_server_set_referenced_paks(&mut self, pak_sums: &str, pak_names: &str) {
        let sums = CmdArgs::tokenize(pak_sums);
        self.server_referenced_paks = sums.as_slice().iter().take(MAX_SEARCH_PATHS).map(|s| atoi(s)).collect();
        self.server_referenced_pak_names =
            CmdArgs::tokenize(pak_names).as_slice().iter().take(MAX_SEARCH_PATHS).cloned().collect();
    }

    /// `FS_idPak`.
    pub fn is_id_pak(pak: &str, base: &str) -> bool {
        (0..NUM_ID_PAKS).any(|i| filename_eq(pak, &format!("{base}/pak{i}")))
    }

    /// `FS_ComparePaks`: the paks referenced by the server that we lack.
    /// With `dlstring` the result is `@remote@local` pairs for download,
    /// otherwise a human readable list. `None` if nothing is missing.
    pub fn compare_paks(&self, dlstring: bool) -> Option<String> {
        if self.server_referenced_paks.is_empty() {
            return None;
        }
        let mut needed = String::new();
        for (i, &sum) in self.server_referenced_paks.iter().enumerate() {
            let name = self.server_referenced_pak_names.get(i).map_or("", String::as_str);
            // never autodownload any of the id paks
            if Self::is_id_pak(name, base_game()) || Self::is_id_pak(name, "missionpack") {
                continue;
            }
            let have = self.packs().any(|p| p.checksum == sum);
            if have || name.is_empty() {
                continue;
            }
            let local_exists = self.sv_file_exists(&format!("{name}.pk3"));
            if dlstring {
                needed.push_str(&format!("@{name}.pk3@"));
                if local_exists {
                    // we already have one called this, download it to
                    // another name with the checksum in it
                    needed.push_str(&format!("{name}.{:08x}.pk3", sum as u32));
                } else {
                    needed.push_str(&format!("{name}.pk3"));
                }
            } else {
                needed.push_str(&format!("{name}.pk3"));
                if local_exists {
                    needed.push_str(" (local file exists with wrong checksum)");
                }
                needed.push('\n');
            }
        }
        if needed.is_empty() { None } else { Some(needed) }
    }

    /// `path` command / `FS_Path_f`.
    pub fn print_path(&self) {
        com_printf!("Current search path:\n");
        for sp in &self.search_paths {
            match sp {
                SearchPath::Pack(p) => {
                    com_printf!("{} ({} files)\n", p.filename.display(), p.num_files());
                    if !self.server_paks.is_empty() {
                        if self.pak_is_pure(p) {
                            com_printf!("    on the pure list\n");
                        } else {
                            com_printf!("    not on the pure list\n");
                        }
                    }
                }
                SearchPath::Dir(d) => com_printf!("{}/{}\n", d.path, d.gamedir),
            }
        }
        com_printf!("\n");
        for (i, h) in self.handles.iter().enumerate() {
            if let Some(h) = h {
                com_printf!("handle {}: {}\n", i, h.name);
            }
        }
    }

    /// `dir <directory> [extension]`.
    pub fn cmd_dir(&self, args: &CmdArgs) {
        if args.argc() < 2 || args.argc() > 3 {
            com_printf!("usage: dir <directory> [extension]\n");
            return;
        }
        let path = args.argv(1);
        let ext = if args.argc() == 2 { "" } else { args.argv(2) };
        com_printf!("Directory of {} {}\n", path, ext);
        com_printf!("---------------\n");
        for name in self.list_files(path, ext) {
            com_printf!("{}\n", name);
        }
    }

    /// `fdir <filter>`.
    pub fn cmd_fdir(&self, args: &CmdArgs) {
        if args.argc() < 2 {
            com_printf!("usage: fdir <filter>\n");
            com_printf!("example: fdir *q3dm*.bsp\n");
            return;
        }
        let filter = args.argv(1);
        com_printf!("---------------\n");
        let mut list = self.list_filtered_files("", "", Some(filter));
        list.sort_by(|a, b| path_cmp(a, b));
        for name in &list {
            com_printf!("{}\n", name);
        }
        com_printf!("{} files listed\n", list.len());
    }

    /// `touchFile <file>`: marks the pak containing it as referenced.
    pub fn cmd_touch_file(&mut self, args: &CmdArgs) {
        if args.argc() != 2 {
            com_printf!("Usage: touchFile <file>\n");
            return;
        }
        let _ = self.locate(args.argv(1));
    }
}

enum Located {
    Data(Vec<u8>),
    Path(PathBuf),
}

/// A cheap random number for `fs_fakeChkSum` (the C code uses `random()`).
fn rand_i32() -> i32 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(1);
    ((t as u64).wrapping_mul(6364136223846793005) >> 33) as i32 & 0x7fff_ffff | 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_paths() {
        assert_eq!(path_cmp("pak1.pk3", "PAK0.pk3"), std::cmp::Ordering::Greater);
        assert!(filename_eq("Maps\\Q3DM1.bsp", "maps/q3dm1.bsp"));
        assert_eq!(return_path("a/b/c.txt"), (3, 2));
    }
}
