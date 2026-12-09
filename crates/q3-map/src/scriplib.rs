//! Port of `common/scriplib.c`, the tokenizer q3map uses for .map files,
//! shader scripts and the BSP entity string.
//!
//! The C globals (`token`, `scriptline`, `endofscript`, the include stack)
//! live in a [`Script`]. Token rules, exactly as in C:
//!
//! - Whitespace is any byte `<= 32` *as a signed `char`*, so bytes
//!   `0x80..=0xFF` count as whitespace too (char is signed on the platforms
//!   the tools were built for, including Apple arm64).
//! - `;`, `#` and `//` start a line comment; `/* ... */` a block comment.
//!   A comment or a newline while `crossline` is false is an error
//!   ("Line N is incomplete").
//! - C quirk kept: the block comment loop is
//!   `while (p[0] != '*' && p[1] != '/')`, so it also ends at a `/`
//!   following any character, or at a lone `*`; the two characters there
//!   are then skipped.
//! - A quoted token runs to the next `"` (newlines included) and may be
//!   empty. A plain token runs to whitespace or `;` (other comment
//!   starters inside a token do not end it).
//! - The token `$include` reads the next token as a file name (qdir-relative
//!   through `ExpandPath`) and continues in that file; at its end parsing
//!   returns to the including file.
//! - `scriptline` is updated to the line number *before* the newline
//!   (`scriptline = script->line++`), so error messages lag by one, as in C.
//!
//! Tokens are bytes; [`Script::token`] decodes them as Latin-1 so they
//! round-trip losslessly (`q3_shared::latin1::encode`).

use crate::cmdlib::{Error, GameDirs, Result, load_file};

/// `MAXTOKEN`.
pub const MAXTOKEN: usize = 1024;
/// `MAX_INCLUDES` (the stack has 8 slots, slot 0 unused, so 7 levels).
pub const MAX_INCLUDES: usize = 8;

/// The C name of a memory buffer script; `EndOfScript` tests for it.
const MEMORY_BUFFER: &str = "memory buffer";

#[derive(Debug, Clone)]
struct ScriptFile {
    filename: String,
    buf: Vec<u8>,
    pos: usize,
    line: i32,
}

impl ScriptFile {
    /// `*p`: the byte at `i`, 0 past the end (C buffers are NUL terminated).
    #[inline]
    fn at(&self, i: usize) -> u8 {
        self.buf.get(i).copied().unwrap_or(0)
    }
    #[inline]
    fn end(&self) -> usize {
        self.buf.len()
    }
}

/// `char` comparisons in C use signed chars.
#[inline]
fn sc(b: u8) -> i8 {
    b as i8
}

/// A tokenizer: the `script_t` stack plus `token`, `scriptline`,
/// `endofscript` and `tokenready`.
#[derive(Debug, Clone)]
pub struct Script {
    stack: Vec<ScriptFile>,
    token: Vec<u8>,
    token_str: String,
    /// `scriptline`, used in error messages.
    pub scriptline: i32,
    /// `endofscript`.
    pub endofscript: bool,
    tokenready: bool,
    /// Directories for `ExpandPath` of `$include` (and of `load_file`).
    /// Without them, include paths are used as given.
    pub dirs: Option<GameDirs>,
    /// Print "entering"/"returning to" like C when files are pushed/popped.
    pub verbose_includes: bool,
}

impl Script {
    fn empty() -> Self {
        Script {
            stack: Vec::new(),
            token: Vec::new(),
            token_str: String::new(),
            scriptline: 0,
            endofscript: false,
            tokenready: false,
            dirs: None,
            verbose_includes: true,
        }
    }

    /// `ParseFromMemory`: tokenizes `buffer`. Like C, the whole slice is the
    /// script (a trailing NUL inside it acts as whitespace).
    pub fn from_memory(buffer: impl Into<Vec<u8>>) -> Self {
        let mut s = Script::empty();
        s.stack.push(ScriptFile {
            filename: MEMORY_BUFFER.into(),
            buf: buffer.into(),
            pos: 0,
            line: 1,
        });
        s
    }

    /// `LoadScriptFile`: loads `filename` (through `ExpandPath` when `dirs`
    /// is given).
    pub fn load_file(filename: &str, dirs: Option<&GameDirs>) -> Result<Self> {
        let mut s = Script::empty();
        s.dirs = dirs.cloned();
        s.add_script_to_stack(filename)?;
        Ok(s)
    }

    /// `AddScriptToStack`.
    fn add_script_to_stack(&mut self, filename: &str) -> Result<()> {
        if self.stack.len() + 1 >= MAX_INCLUDES {
            return Err(Error::new("script file exceeded MAX_INCLUDES"));
        }
        let path = match &self.dirs {
            Some(d) => d.expand_path(filename),
            None => filename.to_owned(),
        };
        let buf = load_file(&path)?;
        if self.verbose_includes {
            crate::printf!("entering {}\n", path);
        }
        self.stack.push(ScriptFile {
            filename: path,
            buf,
            pos: 0,
            line: 1,
        });
        Ok(())
    }

    /// The current token (`token`), Latin-1 decoded.
    #[inline]
    pub fn token(&self) -> &str {
        &self.token_str
    }

    /// The current token's raw bytes.
    #[inline]
    pub fn token_bytes(&self) -> &[u8] {
        &self.token
    }

    /// `script->line` of the current file (1-based; counts newlines read).
    pub fn line(&self) -> i32 {
        self.stack.last().map_or(0, |s| s.line)
    }

    /// The current file name (`"memory buffer"` for memory scripts).
    pub fn filename(&self) -> &str {
        self.stack.last().map_or("", |s| s.filename.as_str())
    }

    /// `UnGetToken`: the next `get_token` returns the current token again.
    /// Note (as in C) that `get_token(true); unget_token(); get_token(false)`
    /// can cross a line.
    pub fn unget_token(&mut self) {
        self.tokenready = true;
    }

    fn incomplete(&self) -> Error {
        Error(format!("Line {} is incomplete", self.scriptline))
    }

    /// `EndOfScript`.
    fn end_of_script(&mut self, crossline: bool) -> Result<bool> {
        if !crossline {
            return Err(self.incomplete());
        }
        let top = self.stack.last().expect("script stack");
        if top.filename == MEMORY_BUFFER {
            self.endofscript = true;
            return Ok(false);
        }
        if self.stack.len() == 1 {
            self.endofscript = true;
            return Ok(false);
        }
        self.stack.pop();
        let top = self.stack.last().expect("script stack");
        self.scriptline = top.line;
        if self.verbose_includes {
            crate::printf!("returning to {}\n", top.filename);
        }
        self.get_token(crossline)
    }

    /// `GetToken`: reads the next token into [`Script::token`]. Returns
    /// `Ok(false)` at the end of the script. With `crossline == false`, a
    /// newline, comment or end of script before the token is an error.
    pub fn get_token(&mut self, crossline: bool) -> Result<bool> {
        if self.tokenready {
            // is a token already waiting?
            self.tokenready = false;
            return Ok(true);
        }
        {
            let s = self.stack.last().expect("script stack");
            if s.pos >= s.end() {
                return self.end_of_script(crossline);
            }
        }

        // skip space and comments
        loop {
            loop {
                let s = self.stack.last_mut().expect("script stack");
                if sc(s.at(s.pos)) > 32 {
                    break;
                }
                if s.pos >= s.end() {
                    return self.end_of_script(crossline);
                }
                let c = s.at(s.pos);
                s.pos += 1;
                if c == b'\n' {
                    if !crossline {
                        return Err(self.incomplete());
                    }
                    self.scriptline = s.line;
                    s.line += 1;
                }
            }
            let s = self.stack.last_mut().expect("script stack");
            if s.pos >= s.end() {
                return self.end_of_script(crossline);
            }
            let (c0, c1) = (s.at(s.pos), s.at(s.pos + 1));
            // ; # // comments
            if c0 == b';' || c0 == b'#' || (c0 == b'/' && c1 == b'/') {
                if !crossline {
                    return Err(self.incomplete());
                }
                let s = self.stack.last_mut().expect("script stack");
                loop {
                    let c = s.at(s.pos);
                    s.pos += 1;
                    if c == b'\n' {
                        break;
                    }
                    if s.pos >= s.end() {
                        return self.end_of_script(crossline);
                    }
                }
                self.scriptline = s.line;
                s.line += 1;
                continue;
            }
            // /* */ comments
            if c0 == b'/' && c1 == b'*' {
                if !crossline {
                    return Err(self.incomplete());
                }
                let s = self.stack.last_mut().expect("script stack");
                s.pos += 2;
                while s.at(s.pos) != b'*' && s.at(s.pos + 1) != b'/' {
                    if s.at(s.pos) == b'\n' {
                        self.scriptline = s.line;
                        s.line += 1;
                    }
                    s.pos += 1;
                    if s.pos >= s.end() {
                        return self.end_of_script(crossline);
                    }
                }
                s.pos += 2;
                continue;
            }
            break;
        }

        // copy token
        self.token.clear();
        let s = self.stack.last_mut().expect("script stack");
        if s.at(s.pos) == b'"' {
            // quoted token
            s.pos += 1;
            while s.at(s.pos) != b'"' {
                self.token.push(s.at(s.pos));
                s.pos += 1;
                if s.pos == s.end() {
                    break;
                }
                if self.token.len() == MAXTOKEN {
                    return Err(Error(format!(
                        "Token too large on line {}",
                        self.scriptline
                    )));
                }
            }
            s.pos += 1;
        } else {
            // regular token
            while sc(s.at(s.pos)) > 32 && s.at(s.pos) != b';' {
                self.token.push(s.at(s.pos));
                s.pos += 1;
                if s.pos == s.end() {
                    break;
                }
                if self.token.len() == MAXTOKEN {
                    return Err(Error(format!(
                        "Token too large on line {}",
                        self.scriptline
                    )));
                }
            }
        }
        self.token_str = q3_shared::latin1::decode(&self.token);

        if self.token == b"$include" {
            self.get_token(false)?;
            let name = self.token_str.clone();
            self.add_script_to_stack(&name)?;
            return self.get_token(crossline);
        }
        Ok(true)
    }

    /// `TokenAvailable`: true if another token follows on the same line.
    /// (It reads ahead with `GetToken(qtrue)` and ungets.)
    pub fn token_available(&mut self) -> Result<bool> {
        let old_line = self.line();
        if !self.get_token(true)? {
            return Ok(false);
        }
        self.unget_token();
        Ok(old_line == self.line())
    }

    /// `MatchToken`: the next token (crossing lines) must be `m`.
    pub fn match_token(&mut self, m: &str) -> Result<()> {
        self.get_token(true)?;
        if self.token_str != m {
            return Err(Error(format!(
                "MatchToken( \"{}\" ) failed at line {}",
                m, self.scriptline
            )));
        }
        Ok(())
    }

    /// `Parse1DMatrix`: `( v0 v1 ... )` with `x` numbers (`atof`, stored as
    /// float).
    pub fn parse_1d_matrix(&mut self, x: usize) -> Result<Vec<f32>> {
        self.match_token("(")?;
        let mut m = Vec::with_capacity(x);
        for _ in 0..x {
            self.get_token(false)?;
            m.push(crate::cmdlib::atof(&self.token_str) as f32);
        }
        self.match_token(")")?;
        Ok(m)
    }

    /// `Parse2DMatrix`: `( (row) (row) ... )`, `y` rows of `x`; row-major.
    pub fn parse_2d_matrix(&mut self, y: usize, x: usize) -> Result<Vec<f32>> {
        self.match_token("(")?;
        let mut m = Vec::with_capacity(x * y);
        for _ in 0..y {
            m.extend(self.parse_1d_matrix(x)?);
        }
        self.match_token(")")?;
        Ok(m)
    }

    /// `Parse3DMatrix`: `z` blocks of `y` rows of `x`; row-major.
    pub fn parse_3d_matrix(&mut self, z: usize, y: usize, x: usize) -> Result<Vec<f32>> {
        self.match_token("(")?;
        let mut m = Vec::with_capacity(x * y * z);
        for _ in 0..z {
            m.extend(self.parse_2d_matrix(y, x)?);
        }
        self.match_token(")")?;
        Ok(m)
    }
}

/// One number as `Write1DMatrix` prints it: `%i` when integral, else `%f`.
fn write_number(out: &mut String, v: f32) {
    use std::fmt::Write;
    if v == (v as i32) as f32 {
        let _ = write!(out, "{} ", v as i32);
    } else {
        let _ = write!(out, "{:.6} ", v);
    }
}

/// `Write1DMatrix`: `( a b c )`.
pub fn write_1d_matrix(out: &mut String, m: &[f32]) {
    out.push_str("( ");
    for &v in m {
        write_number(out, v);
    }
    out.push(')');
}

/// `Write2DMatrix`: `y` rows of `x` (row-major `m`).
pub fn write_2d_matrix(out: &mut String, y: usize, x: usize, m: &[f32]) {
    out.push_str("( ");
    for i in 0..y {
        write_1d_matrix(out, &m[i * x..(i + 1) * x]);
        out.push(' ');
    }
    out.push_str(")\n");
}

/// `Write3DMatrix`.
pub fn write_3d_matrix(out: &mut String, z: usize, y: usize, x: usize, m: &[f32]) {
    out.push_str("(\n");
    for i in 0..z {
        write_2d_matrix(out, y, x, &m[i * x * y..(i + 1) * x * y]);
    }
    out.push_str(")\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_tokens(s: &mut Script) -> Vec<String> {
        let mut v = Vec::new();
        while s.get_token(true).unwrap() {
            v.push(s.token().to_owned());
        }
        v
    }

    const MAP: &str = "// Game: Quake 3\n{\n\"classname\" \"worldspawn\"\n\"message\" \"A \\\"test\\\"\"\n// brush 0\n{\n( 0 0 64 ) ( 64 0 64 ) ( 0 64 64 ) base_wall/concrete 0 0 0 0.5 0.5 0 0 0\n}\n{\npatchDef2\n{\ntextures/a/b\n( 3 3 0 0 0 )\n(\n( ( -64 -64 0 0 0 ) ( 0 -64 0 0.5 0 ) ( 64 -64 0 1 0 ) )\n)\n}\n}\n}\n";

    #[test]
    fn map_tokens() {
        let mut s = Script::from_memory(MAP.as_bytes());
        assert!(s.get_token(true).unwrap());
        assert_eq!(s.token(), "{");
        assert!(s.get_token(true).unwrap());
        assert_eq!(s.token(), "classname");
        assert!(s.get_token(false).unwrap());
        assert_eq!(s.token(), "worldspawn");
        // no further token on this line
        assert!(!s.token_available().unwrap());
        // the key reads normally, the quoted value stops at the first quote
        s.get_token(true).unwrap();
        assert_eq!(s.token(), "message");
        s.get_token(false).unwrap();
        assert_eq!(s.token(), "A \\");
        s.get_token(false).unwrap();
        assert_eq!(s.token(), "test\\\"\"");
        let rest = all_tokens(&mut s);
        assert_eq!(&rest[..4], &["{", "(", "0", "0"]);
        assert!(rest.contains(&"base_wall/concrete".to_owned()));
        assert!(rest.contains(&"patchDef2".to_owned()));
        assert_eq!(rest.last().unwrap(), "}");
        assert!(s.endofscript);
        assert!(!s.get_token(true).unwrap());
    }

    #[test]
    fn brush_plane_line() {
        let mut s = Script::from_memory(
            &b"( 0 0 64 ) ( 64 0 64 ) ( 0 64 64 ) base_wall/concrete 0 0 0 0.5 0.5 0 0 0\nnext"[..],
        );
        let mut n = 0;
        s.get_token(true).unwrap();
        n += 1;
        while s.token_available().unwrap() {
            s.get_token(false).unwrap();
            n += 1;
        }
        assert_eq!(n, 24);
        // TokenAvailable read ahead across the newline and ungot "next", so
        // GetToken(qfalse) returns it without an error (C behaviour)
        assert!(s.get_token(false).unwrap());
        assert_eq!(s.token(), "next");
        let mut s = Script::from_memory(&b"a\nb"[..]);
        s.get_token(true).unwrap();
        assert!(s.get_token(false).is_err());
    }

    #[test]
    fn matrices() {
        let mut s = Script::from_memory(&b"( ( 1 2 3 ) ( 4.5 5 6 ) )"[..]);
        assert_eq!(
            s.parse_2d_matrix(2, 3).unwrap(),
            vec![1.0, 2.0, 3.0, 4.5, 5.0, 6.0]
        );
        let mut out = String::new();
        write_1d_matrix(&mut out, &[1.0, 4.5]);
        assert_eq!(out, "( 1 4.500000 )");
    }

    const SHADER: &str = "textures/base_wall/glass01\n{\n\tqer_editorimage textures/base_wall/glass01.tga\n\tsurfaceparm trans\t// glass\n\tcull none /* both\n sides */\n\t{\n\t\tmap $lightmap\n\t\trgbGen identity\n\t\tblendFunc GL_DST_COLOR GL_ZERO\n\t}\n}\n";

    #[test]
    fn shader_tokens() {
        let mut s = Script::from_memory(SHADER.as_bytes());
        let t = all_tokens(&mut s);
        assert_eq!(
            t,
            [
                "textures/base_wall/glass01",
                "{",
                "qer_editorimage",
                "textures/base_wall/glass01.tga",
                "surfaceparm",
                "trans",
                "cull",
                "none",
                "{",
                "map",
                "$lightmap",
                "rgbGen",
                "identity",
                "blendFunc",
                "GL_DST_COLOR",
                "GL_ZERO",
                "}",
                "}"
            ]
        );
        assert_eq!(s.line(), 13);
    }

    #[test]
    fn quirks() {
        // ';' ends a plain token and starts a comment
        let mut s = Script::from_memory(&b"abc;def\nghi"[..]);
        assert_eq!(all_tokens(&mut s), ["abc", "ghi"]);
        // block comment ends early at "x/" (C loop condition)
        let mut s = Script::from_memory(&b"a /* x/y */ b"[..]);
        assert_eq!(all_tokens(&mut s), ["a", "y", "*/", "b"]);
        // high bytes are whitespace (signed char)
        let mut s = Script::from_memory(&b"a\xe9b \"q\xe9\""[..]);
        assert_eq!(all_tokens(&mut s), ["a", "b", "q\u{e9}"]);
        // empty quoted token
        let mut s = Script::from_memory(&b"\"\" x"[..]);
        assert_eq!(all_tokens(&mut s), ["", "x"]);
        // unget
        let mut s = Script::from_memory(&b"one two"[..]);
        s.get_token(true).unwrap();
        s.unget_token();
        s.get_token(true).unwrap();
        assert_eq!(s.token(), "one");
        assert!(s.match_token("three").is_err());
        // a trailing NUL in the buffer (the BSP entity lump) is whitespace
        let mut s = Script::from_memory(&b"{ }\n\0"[..]);
        assert_eq!(all_tokens(&mut s), ["{", "}"]);
    }

    #[test]
    fn include() {
        let dir = std::env::temp_dir().join(format!("q3map-scriplib-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let inc = dir.join("inc.txt");
        std::fs::write(&inc, "b c\n").unwrap();
        let main = dir.join("main.txt");
        std::fs::write(&main, format!("a $include {} d\n", inc.display())).unwrap();
        let mut s = Script::load_file(main.to_str().unwrap(), None).unwrap();
        s.verbose_includes = false;
        assert_eq!(all_tokens(&mut s), ["a", "b", "c", "d"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
