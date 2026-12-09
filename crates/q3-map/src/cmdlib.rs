//! Port of the parts of `common/cmdlib.c` the map tools use everywhere:
//! verbose printing (`qprintf`, `_printf`), errors (`Error`), the game
//! directory (`SetQdirFromPath`, `ExpandPath`) and small path/number helpers.
//!
//! `Error` in C prints and calls `exit(1)`; here every fallible function
//! returns [`Result`] and the tool's `main` decides what to do.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// The error type of the map tools (the message `Error` would print).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl Error {
    pub fn new(msg: impl Into<String>) -> Self {
        Error(msg.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(e.to_string())
    }
}

/// Result of the map tools.
pub type Result<T> = std::result::Result<T, Error>;

/// `Error`: returns early with an [`Error`] built from a format string.
#[macro_export]
macro_rules! bail {
    ($($arg:tt)*) => {
        return Err($crate::cmdlib::Error(format!($($arg)*)))
    };
}

static VERBOSE: AtomicBool = AtomicBool::new(false);

/// `verbose = qtrue/qfalse` (the tools' `-v` switch).
pub fn set_verbose(on: bool) {
    VERBOSE.store(on, Ordering::Relaxed);
}

/// The `verbose` global.
pub fn verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

/// `qprintf`: prints to stdout only in verbose mode. No newline is added.
#[macro_export]
macro_rules! qprintf {
    ($($arg:tt)*) => {
        if $crate::cmdlib::verbose() {
            $crate::cmdlib::print_flush(&format!($($arg)*));
        }
    };
}

/// `_printf`: always prints to stdout. No newline is added (the C format
/// strings carry their own `\n`).
#[macro_export]
macro_rules! printf {
    ($($arg:tt)*) => {
        $crate::cmdlib::print_flush(&format!($($arg)*))
    };
}

/// Writes `s` to stdout and flushes, so pacifier output (`0...1...`)
/// appears as it happens.
pub fn print_flush(s: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(s.as_bytes());
    let _ = out.flush();
}

/// `I_FloatTime`: seconds since the Unix epoch.
pub fn float_time() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

// ---------------------------------------------------------------------------
// game directory

/// `BASEDIRNAME`: `SetQdirFromPath` looks for this (any case), followed by
/// anything up to the next separator (`quake`, `quake3`, `Quake III Arena`).
pub const BASEDIRNAME: &str = "quake";

/// The `qdir` / `gamedir` / `writedir` globals of cmdlib.c.
///
/// All three are strings that end in `/` (C concatenates file names
/// directly onto them, e.g. `"%sscripts/shaderlist.txt", gamedir`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameDirs {
    /// The install directory, e.g. `/games/quake3/`.
    pub qdir: String,
    /// The game directory, e.g. `/games/quake3/baseq3/`. Shader scripts,
    /// textures and models are looked up relative to this.
    pub gamedir: String,
    /// Where tools write extra output; `gamedir` unless set.
    pub writedir: String,
}

fn with_slash(s: &str) -> String {
    let mut s = s.replace('\\', "/");
    if !s.ends_with('/') {
        s.push('/');
    }
    s
}

fn is_absolute(path: &str) -> bool {
    let b = path.as_bytes();
    // C: path[0] == '/' || path[0] == '\\' || path[1] == ':'
    matches!(b.first(), Some(b'/') | Some(b'\\')) || b.get(1) == Some(&b':')
}

fn getwd() -> String {
    // Q_getwd: the current directory with a trailing slash
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    with_slash(&cwd)
}

impl GameDirs {
    /// Sets the game directory explicitly (an improvement over C, which can
    /// only derive it from the map path). `qdir` becomes its parent.
    pub fn from_gamedir(gamedir: impl AsRef<Path>) -> Self {
        let g = gamedir.as_ref();
        let gamedir = with_slash(&g.to_string_lossy());
        let qdir = g
            .parent()
            .map(|p| with_slash(&p.to_string_lossy()))
            .unwrap_or_else(|| "/".into());
        GameDirs {
            qdir,
            writedir: gamedir.clone(),
            gamedir,
        }
    }

    /// `SetQdirFromPath`, exactly as C does it: a relative `path` is made
    /// absolute with the current directory; then the *last* occurrence of
    /// `quake` (any case) is searched, `qdir` is the path through the
    /// separator that follows it, and `gamedir` is `qdir` plus the next
    /// component. `writedir` is `gamedir` unless `writedir` was given.
    ///
    /// Note the C quirk this keeps: any directory whose name contains
    /// "quake" counts, so `/src/Quake-III-Arena/build/baseq3/maps/x.map`
    /// gives `gamedir = /src/Quake-III-Arena/build/`. Use
    /// [`GameDirs::from_path_game`] or [`GameDirs::from_gamedir`] to avoid it.
    pub fn set_qdir_from_path(path: &str, writedir: Option<&str>) -> Result<Self> {
        let full = if is_absolute(path) {
            path.to_owned()
        } else {
            getwd() + path
        };
        let b = full.as_bytes();
        let len = BASEDIRNAME.len();
        // for (c = path + strlen(path) - 1; c != path; c--)
        let mut c = b.len().saturating_sub(1);
        while c != 0 {
            if b.len() - c >= len && b[c..c + len].eq_ignore_ascii_case(BASEDIRNAME.as_bytes()) {
                let mut sep = c + len;
                let mut count = 1;
                while sep < b.len() && b[sep] != b'/' && b[sep] != b'\\' {
                    sep += 1;
                    count += 1;
                }
                let qend = (c + len + count).min(b.len());
                let qdir = full[..qend].replace('\\', "/");
                crate::qprintf!("qdir: {}\n", qdir);
                let mut c2 = c + len + count;
                while c2 < b.len() {
                    if b[c2] == b'/' || b[c2] == b'\\' {
                        let gamedir = full[..=c2].replace('\\', "/");
                        crate::qprintf!("gamedir: {}\n", gamedir);
                        let writedir = match writedir {
                            None | Some("") => gamedir.clone(),
                            Some(w) => with_slash(w),
                        };
                        return Ok(GameDirs {
                            qdir,
                            gamedir,
                            writedir,
                        });
                    }
                    c2 += 1;
                }
                crate::bail!("No gamedir in {}", full);
            }
            c -= 1;
        }
        crate::bail!("SetQdirFromPath: no '{}' in {}", BASEDIRNAME, full)
    }

    /// Finds the game directory as the last path component equal to `game`
    /// (case-insensitive, e.g. `"baseq3"`) in `path` (made absolute with the
    /// current directory). Not in C; it does what the C search was meant to
    /// do for any install directory name.
    pub fn from_path_game(path: impl AsRef<Path>, game: &str) -> Option<Self> {
        let p = path.as_ref();
        let abs = if p.is_absolute() {
            p.to_path_buf()
        } else {
            std::env::current_dir().ok()?.join(p)
        };
        let mut found: Option<PathBuf> = None;
        let mut acc = PathBuf::new();
        for comp in abs.components() {
            acc.push(comp);
            if comp
                .as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(game)
            {
                found = Some(acc.clone());
            }
        }
        found.map(Self::from_gamedir)
    }

    /// `ExpandPath`: absolute paths are kept, others are put after `qdir`.
    pub fn expand_path(&self, path: &str) -> String {
        if is_absolute(path) {
            path.to_owned()
        } else {
            format!("{}{}", self.qdir, path)
        }
    }

    /// `ExpandGamePath`: absolute paths are kept, others are put after
    /// `gamedir`.
    pub fn expand_game_path(&self, path: &str) -> String {
        if is_absolute(path) {
            path.to_owned()
        } else {
            format!("{}{}", self.gamedir, path)
        }
    }
}

/// `ExpandArg`: makes a command line path absolute with the current
/// directory.
pub fn expand_arg(path: &str) -> String {
    if is_absolute(path) {
        path.to_owned()
    } else {
        getwd() + path
    }
}

// ---------------------------------------------------------------------------
// files

/// `LoadFile`: reads a whole file (C exits on failure; this returns an error
/// with the C message).
pub fn load_file(path: impl AsRef<Path>) -> Result<Vec<u8>> {
    let p = path.as_ref();
    std::fs::read(p).map_err(|e| Error(format!("Error opening {}: {}", p.display(), e)))
}

/// `TryLoadFile`: `None` when the file cannot be read.
pub fn try_load_file(path: impl AsRef<Path>) -> Option<Vec<u8>> {
    std::fs::read(path).ok()
}

/// `SaveFile`.
pub fn save_file(path: impl AsRef<Path>, data: &[u8]) -> Result<()> {
    let p = path.as_ref();
    std::fs::write(p, data).map_err(|e| Error(format!("Error opening {}: {}", p.display(), e)))
}

/// `FileExists`.
pub fn file_exists(path: impl AsRef<Path>) -> bool {
    path.as_ref().is_file()
}

/// `DefaultExtension`: appends `ext` (with its dot) unless the last path
/// component already has a `.`.
///
/// C quirk kept: the scan stops at index 0 without looking at it.
pub fn default_extension(path: &str, ext: &str) -> String {
    let b = path.as_bytes();
    if !b.is_empty() {
        let mut i = b.len() - 1;
        while b[i] != b'/' && b[i] != b'\\' && i != 0 {
            if b[i] == b'.' {
                return path.to_owned();
            }
            i -= 1;
        }
    }
    format!("{path}{ext}")
}

/// `StripExtension`: removes everything from the last `.` of the last path
/// component.
pub fn strip_extension(path: &str) -> &str {
    let b = path.as_bytes();
    let mut i = b.len();
    while i > 0 {
        i -= 1;
        match b[i] {
            b'/' | b'\\' => return path,
            b'.' => return &path[..i],
            _ => {}
        }
    }
    path
}

/// `ExtractFileBase`: the file name without directories and extension.
pub fn extract_file_base(path: &str) -> &str {
    let start = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let name = &path[start..];
    match name.find('.') {
        Some(i) => &name[..i],
        None => name,
    }
}

/// `ExtractFileExtension`: the text after the last `.` of the last path
/// component, or `""`.
pub fn extract_file_extension(path: &str) -> &str {
    let start = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let name = &path[start..];
    match name.rfind('.') {
        Some(i) => &name[i + 1..],
        None => "",
    }
}

/// `CheckParm`: index of `check` (case-insensitive) in `args`, skipping
/// `args[0]`.
pub fn check_parm(args: &[String], check: &str) -> Option<usize> {
    args.iter()
        .skip(1)
        .position(|a| a.eq_ignore_ascii_case(check))
        .map(|i| i + 1)
}

// ---------------------------------------------------------------------------
// numbers

/// The longest prefix of `s` (after leading whitespace) that C `strtod`
/// accepts, and its value. Decimal only (no hex floats / inf / nan).
fn strtod_prefix(s: &[u8]) -> (f64, usize) {
    let mut i = 0;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    let start = i;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        i += 1;
    }
    let mut digits = false;
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
        digits = true;
    }
    if i < s.len() && s[i] == b'.' {
        i += 1;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
            digits = true;
        }
    }
    if !digits {
        return (0.0, 0);
    }
    if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
        let mut e = i + 1;
        if e < s.len() && (s[e] == b'+' || s[e] == b'-') {
            e += 1;
        }
        let ds = e;
        while e < s.len() && s[e].is_ascii_digit() {
            e += 1;
        }
        if e > ds {
            i = e;
        }
    }
    let text = std::str::from_utf8(&s[start..i]).unwrap_or("0");
    (text.parse::<f64>().unwrap_or(0.0), i)
}

/// C `atof`: the value of the longest numeric prefix, as a `double`.
/// Assign to `f32` with `as f32` where C assigns to a `vec_t`.
pub fn atof(s: &str) -> f64 {
    strtod_prefix(s.as_bytes()).0
}

/// C `atoi`.
pub fn atoi(s: &str) -> i32 {
    q3_shared::strings::atoi(s)
}

/// C `sscanf(s, "%lf %lf %lf", ...)` into `out`: parses up to `out.len()`
/// numbers, stopping at the first that fails. Returns how many were read;
/// the remaining entries of `out` are left untouched.
pub fn scan_doubles(s: &str, out: &mut [f64]) -> usize {
    let mut b = s.as_bytes();
    let mut n = 0;
    for o in out.iter_mut() {
        let (v, used) = strtod_prefix(b);
        if used == 0 {
            break;
        }
        *o = v;
        n += 1;
        b = &b[used..];
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qdir_from_path() {
        let d = GameDirs::set_qdir_from_path("/games/Quake3/baseq3/maps/x.map", None).unwrap();
        assert_eq!(d.qdir, "/games/Quake3/");
        assert_eq!(d.gamedir, "/games/Quake3/baseq3/");
        assert_eq!(d.writedir, d.gamedir);
        // the C quirk: the last "quake" anywhere wins
        let d = GameDirs::set_qdir_from_path("/src/Quake-III-Arena/build/baseq3/maps/x.map", None)
            .unwrap();
        assert_eq!(d.gamedir, "/src/Quake-III-Arena/build/");
        assert!(GameDirs::set_qdir_from_path("/a/b/c.map", None).is_err());
        assert!(GameDirs::set_qdir_from_path("/a/quake3", None).is_err());
        let d = GameDirs::from_path_game("/src/Quake-III-Arena/build/baseq3/maps/x.map", "baseq3")
            .unwrap();
        assert_eq!(d.gamedir, "/src/Quake-III-Arena/build/baseq3/");
        assert_eq!(d.qdir, "/src/Quake-III-Arena/build/");
        assert_eq!(
            d.expand_game_path("scripts/a.shader"),
            "/src/Quake-III-Arena/build/baseq3/scripts/a.shader"
        );
        assert_eq!(d.expand_path("/abs"), "/abs");
    }

    #[test]
    fn path_helpers() {
        assert_eq!(
            default_extension("textures/a/b", ".tga"),
            "textures/a/b.tga"
        );
        assert_eq!(
            default_extension("textures/a/b.jpg", ".tga"),
            "textures/a/b.jpg"
        );
        assert_eq!(default_extension("tex.dir/b", ".tga"), "tex.dir/b.tga");
        assert_eq!(strip_extension("maps/x.map"), "maps/x");
        assert_eq!(strip_extension("a.b/x"), "a.b/x");
        assert_eq!(extract_file_base("/a/b/x.y.map"), "x");
        assert_eq!(extract_file_extension("/a/b/x.y.map"), "map");
    }

    #[test]
    fn numbers() {
        assert_eq!(atof("  12.5abc"), 12.5);
        assert_eq!(atof("-1e2"), -100.0);
        assert_eq!(atof("x"), 0.0);
        let mut v = [0.0; 3];
        assert_eq!(scan_doubles("1 2.5 -3", &mut v), 3);
        assert_eq!(v, [1.0, 2.5, -3.0]);
        let mut v = [0.0; 3];
        assert_eq!(scan_doubles("7 x 9", &mut v), 1);
        assert_eq!(v, [7.0, 0.0, 0.0]);
    }
}
