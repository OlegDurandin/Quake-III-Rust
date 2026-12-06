//! Lexical scanner for bot configuration files.
//!
//! Port of `code/botlib/l_script.c` / `l_script.h`. A [`Script`] owns a
//! byte buffer and splits it into C-like [`Token`]s: strings, literals,
//! numbers (decimal, hex, octal, binary, floating point), names and
//! punctuation. The preprocessor in [`crate::precomp`] sits on top of it.
//!
//! Notes on the port:
//! - Script text is raw bytes (Quake's Latin-1); token strings are decoded
//!   byte-for-char into `String`s, so they round-trip with
//!   [`q3_shared::latin1`].
//! - Bytes are compared as C `char`, which is signed on the retail x86
//!   builds: bytes `>= 0x80` outside strings count as white space, as they
//!   did in 1.32.
//! - `intvalue` is `u32`: the retail `unsigned long` was 32 bits on both
//!   Win32 and x86 Linux, so arithmetic wraps at 32 bits and hex constants
//!   such as `0xffffffff` keep their bit pattern. `floatvalue` is `f64`
//!   (the C `long double`, which MSVC made a plain double).
//! - The base folder (`basefolder`, set by `PS_SetBaseFolder`) is
//!   per-thread state: the botlib runs on one thread, and tests in parallel
//!   threads don't disturb each other.
//! - The BSPC/MEQCC variants (`fopen`, cd-dir lookups) are not ported.

use std::cell::RefCell;

use q3_shared::latin1;

use crate::{BotImport, PRT_ERROR, PRT_WARNING, bot_print};

/// `MAX_TOKEN`: longest token, including the terminating NUL of the C
/// buffer (so at most `MAX_TOKEN - 1` characters).
pub const MAX_TOKEN: usize = 1024;

// script flags (`SCFL_*`)
pub const SCFL_NOERRORS: i32 = 0x0001;
pub const SCFL_NOWARNINGS: i32 = 0x0002;
pub const SCFL_NOSTRINGWHITESPACES: i32 = 0x0004;
pub const SCFL_NOSTRINGESCAPECHARS: i32 = 0x0008;
pub const SCFL_PRIMITIVE: i32 = 0x0010;
pub const SCFL_NOBINARYNUMBERS: i32 = 0x0020;
pub const SCFL_NONUMBERVALUES: i32 = 0x0040;

// token types (`TT_*`)
pub const TT_STRING: i32 = 1;
pub const TT_LITERAL: i32 = 2;
pub const TT_NUMBER: i32 = 3;
pub const TT_NAME: i32 = 4;
pub const TT_PUNCTUATION: i32 = 5;

// number subtype flags
pub const TT_DECIMAL: i32 = 0x0008;
pub const TT_HEX: i32 = 0x0100;
pub const TT_OCTAL: i32 = 0x0200;
pub const TT_BINARY: i32 = 0x0400;
pub const TT_FLOAT: i32 = 0x0800;
pub const TT_INTEGER: i32 = 0x1000;
pub const TT_LONG: i32 = 0x2000;
pub const TT_UNSIGNED: i32 = 0x4000;

// punctuation subtypes (`P_*`)
pub const P_RSHIFT_ASSIGN: i32 = 1;
pub const P_LSHIFT_ASSIGN: i32 = 2;
pub const P_PARMS: i32 = 3;
pub const P_PRECOMPMERGE: i32 = 4;
pub const P_LOGIC_AND: i32 = 5;
pub const P_LOGIC_OR: i32 = 6;
pub const P_LOGIC_GEQ: i32 = 7;
pub const P_LOGIC_LEQ: i32 = 8;
pub const P_LOGIC_EQ: i32 = 9;
pub const P_LOGIC_UNEQ: i32 = 10;
pub const P_MUL_ASSIGN: i32 = 11;
pub const P_DIV_ASSIGN: i32 = 12;
pub const P_MOD_ASSIGN: i32 = 13;
pub const P_ADD_ASSIGN: i32 = 14;
pub const P_SUB_ASSIGN: i32 = 15;
pub const P_INC: i32 = 16;
pub const P_DEC: i32 = 17;
pub const P_BIN_AND_ASSIGN: i32 = 18;
pub const P_BIN_OR_ASSIGN: i32 = 19;
pub const P_BIN_XOR_ASSIGN: i32 = 20;
pub const P_RSHIFT: i32 = 21;
pub const P_LSHIFT: i32 = 22;
pub const P_POINTERREF: i32 = 23;
pub const P_CPP1: i32 = 24;
pub const P_CPP2: i32 = 25;
pub const P_MUL: i32 = 26;
pub const P_DIV: i32 = 27;
pub const P_MOD: i32 = 28;
pub const P_ADD: i32 = 29;
pub const P_SUB: i32 = 30;
pub const P_ASSIGN: i32 = 31;
pub const P_BIN_AND: i32 = 32;
pub const P_BIN_OR: i32 = 33;
pub const P_BIN_XOR: i32 = 34;
pub const P_BIN_NOT: i32 = 35;
pub const P_LOGIC_NOT: i32 = 36;
pub const P_LOGIC_GREATER: i32 = 37;
pub const P_LOGIC_LESS: i32 = 38;
pub const P_REF: i32 = 39;
pub const P_COMMA: i32 = 40;
pub const P_SEMICOLON: i32 = 41;
pub const P_COLON: i32 = 42;
pub const P_QUESTIONMARK: i32 = 43;
pub const P_PARENTHESESOPEN: i32 = 44;
pub const P_PARENTHESESCLOSE: i32 = 45;
pub const P_BRACEOPEN: i32 = 46;
pub const P_BRACECLOSE: i32 = 47;
pub const P_SQBRACKETOPEN: i32 = 48;
pub const P_SQBRACKETCLOSE: i32 = 49;
pub const P_BACKSLASH: i32 = 50;
pub const P_PRECOMP: i32 = 51;
pub const P_DOLLAR: i32 = 52;

/// `punctuation_t`: one punctuation string and its `P_*` number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Punctuation {
    pub p: &'static str,
    pub n: i32,
}

const fn punc(p: &'static str, n: i32) -> Punctuation {
    Punctuation { p, n }
}

/// `default_punctuations`: the C/C++ operator set (plus `$`), longest
/// first.
pub static DEFAULT_PUNCTUATIONS: &[Punctuation] = &[
    punc(">>=", P_RSHIFT_ASSIGN),
    punc("<<=", P_LSHIFT_ASSIGN),
    punc("...", P_PARMS),
    punc("##", P_PRECOMPMERGE),
    punc("&&", P_LOGIC_AND),
    punc("||", P_LOGIC_OR),
    punc(">=", P_LOGIC_GEQ),
    punc("<=", P_LOGIC_LEQ),
    punc("==", P_LOGIC_EQ),
    punc("!=", P_LOGIC_UNEQ),
    punc("*=", P_MUL_ASSIGN),
    punc("/=", P_DIV_ASSIGN),
    punc("%=", P_MOD_ASSIGN),
    punc("+=", P_ADD_ASSIGN),
    punc("-=", P_SUB_ASSIGN),
    punc("++", P_INC),
    punc("--", P_DEC),
    punc("&=", P_BIN_AND_ASSIGN),
    punc("|=", P_BIN_OR_ASSIGN),
    punc("^=", P_BIN_XOR_ASSIGN),
    punc(">>", P_RSHIFT),
    punc("<<", P_LSHIFT),
    punc("->", P_POINTERREF),
    punc("::", P_CPP1),
    punc(".*", P_CPP2),
    punc("*", P_MUL),
    punc("/", P_DIV),
    punc("%", P_MOD),
    punc("+", P_ADD),
    punc("-", P_SUB),
    punc("=", P_ASSIGN),
    punc("&", P_BIN_AND),
    punc("|", P_BIN_OR),
    punc("^", P_BIN_XOR),
    punc("~", P_BIN_NOT),
    punc("!", P_LOGIC_NOT),
    punc(">", P_LOGIC_GREATER),
    punc("<", P_LOGIC_LESS),
    punc(".", P_REF),
    punc(",", P_COMMA),
    punc(";", P_SEMICOLON),
    punc(":", P_COLON),
    punc("?", P_QUESTIONMARK),
    punc("(", P_PARENTHESESOPEN),
    punc(")", P_PARENTHESESCLOSE),
    punc("{", P_BRACEOPEN),
    punc("}", P_BRACECLOSE),
    punc("[", P_SQBRACKETOPEN),
    punc("]", P_SQBRACKETCLOSE),
    punc("\\", P_BACKSLASH),
    punc("#", P_PRECOMP),
    punc("$", P_DOLLAR),
];

/// `token_t`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Token {
    /// The token text. Strings and literals keep their quotes.
    pub string: String,
    /// `TT_*`.
    pub kind: i32,
    /// Strings and names: the length; literals: the character; numbers:
    /// `TT_*` flags; punctuation: `P_*`.
    pub subtype: i32,
    /// Integer value of a number (32-bit, see the module notes).
    pub intvalue: u32,
    /// Floating point value of a number.
    pub floatvalue: f64,
    /// Line the token is on.
    pub line: i32,
    /// Lines crossed in the white space before the token.
    pub linescrossed: i32,
    /// Bytes of white space (and comments) before the token: the C
    /// `endwhitespace_p - whitespace_p`.
    pub whitespace: usize,
}

impl Token {
    /// `PC_WhiteSpaceBeforeToken`.
    pub fn whitespace_before(&self) -> bool {
        self.whitespace > 0
    }

    /// `PC_ClearTokenWhiteSpace`.
    pub fn clear_whitespace(&mut self) {
        self.whitespace = 0;
        self.linescrossed = 0;
    }
}

thread_local! {
    /// `basefolder`.
    static BASE_FOLDER: RefCell<String> = const { RefCell::new(String::new()) };
}

/// `PS_SetBaseFolder`: folder prepended to the names given to
/// [`Script::load_file`]. ioq3 fix: the path is no longer used as a
/// format string (not an issue here, there is no format string).
pub fn set_base_folder(path: &str) {
    BASE_FOLDER.with(|b| *b.borrow_mut() = path.to_string());
}

/// The current base folder.
pub fn base_folder() -> String {
    BASE_FOLDER.with(|b| b.borrow().clone())
}

/// Whole-file reads, as needed by the script loaders. Lets the
/// preprocessor work with or without a [`BotImport`].
pub(crate) trait FileLoader {
    fn load(&mut self, qpath: &str) -> Option<Vec<u8>>;
}

/// Adapter from [`BotImport::read_file`].
pub(crate) struct ImportLoader<'a>(pub &'a mut dyn BotImport);

impl FileLoader for ImportLoader<'_> {
    fn load(&mut self, qpath: &str) -> Option<Vec<u8>> {
        self.0.read_file(qpath)
    }
}

/// A loader with no files (for defines built from strings).
pub(crate) struct NoFiles;

impl FileLoader for NoFiles {
    fn load(&mut self, _qpath: &str) -> Option<Vec<u8>> {
        None
    }
}

/// `char` comparisons in C were signed: `c <= ' '` is true for every byte
/// with the high bit set.
fn is_space(c: u8) -> bool {
    (c as i8) <= b' ' as i8
}

/// `PS_CreatePunctuationTable`: for each first byte, the indices of the
/// punctuations starting with it, longest first (equal lengths keep table
/// order).
fn punctuation_table(puncs: &[Punctuation]) -> Vec<Vec<usize>> {
    let mut table: Vec<Vec<usize>> = vec![Vec::new(); 256];
    for (i, p) in puncs.iter().enumerate() {
        let Some(&first) = p.p.as_bytes().first() else { continue };
        let slot = &mut table[first as usize];
        let pos = slot.iter().position(|&j| puncs[j].p.len() < p.p.len()).unwrap_or(slot.len());
        slot.insert(pos, i);
    }
    table
}

/// `script_t`.
#[derive(Debug, Clone)]
pub struct Script {
    /// Name of the script (without the base folder).
    pub filename: String,
    buffer: Vec<u8>,
    /// `script_p`: read position.
    pos: usize,
    /// `lastscript_p`: read position before the last token.
    lastpos: usize,
    /// `whitespace_p` / `endwhitespace_p`.
    whitespace: usize,
    endwhitespace: usize,
    /// Current line.
    pub line: i32,
    /// Line before the last token was read.
    pub lastline: i32,
    tokenavailable: bool,
    /// `SCFL_*`.
    pub flags: i32,
    punctuations: &'static [Punctuation],
    punctuationtable: Vec<Vec<usize>>,
    /// Last token read.
    token: Token,
}

impl Script {
    /// `LoadScriptMemory`: a script over a copy of `buffer` (raw bytes).
    pub fn load_memory(buffer: impl AsRef<[u8]>, name: &str) -> Script {
        let mut script = Script {
            filename: name.to_string(),
            buffer: buffer.as_ref().to_vec(),
            pos: 0,
            lastpos: 0,
            whitespace: 0,
            endwhitespace: 0,
            line: 1,
            lastline: 1,
            tokenavailable: false,
            flags: 0,
            punctuations: DEFAULT_PUNCTUATIONS,
            punctuationtable: Vec::new(),
            token: Token::default(),
        };
        script.set_punctuations(None);
        script
    }

    /// `LoadScriptFile`: reads `basefolder/filename` through the engine.
    /// The script keeps `filename` as its name.
    ///
    /// ioq3 fix: the buffer is not run through `COM_Compress`, which in
    /// 1.32 collapsed blank lines and so made error line numbers wrong;
    /// comments are skipped by the scanner either way.
    pub fn load_file(imp: &mut dyn BotImport, filename: &str) -> Option<Script> {
        Self::load_file_with(&mut ImportLoader(imp), filename)
    }

    pub(crate) fn load_file_with(loader: &mut dyn FileLoader, filename: &str) -> Option<Script> {
        let base = base_folder();
        let pathname = if base.is_empty() { filename.to_string() } else { format!("{base}/{filename}") };
        let data = loader.load(&pathname)?;
        Some(Self::load_memory(data, filename))
    }

    /// Byte at `i`, 0 past the end (the C buffer's terminator).
    fn at(&self, i: usize) -> u8 {
        self.buffer.get(i).copied().unwrap_or(0)
    }

    fn cur(&self) -> u8 {
        self.at(self.pos)
    }

    /// `ScriptError`: "file %s, line %d: ..." unless `SCFL_NOERRORS`.
    pub fn script_error(&self, text: &str) {
        if self.flags & SCFL_NOERRORS != 0 {
            return;
        }
        bot_print!(PRT_ERROR, "file {}, line {}: {}\n", self.filename, self.line, text);
    }

    /// `ScriptWarning`: like [`Script::script_error`], unless
    /// `SCFL_NOWARNINGS`.
    pub fn script_warning(&self, text: &str) {
        if self.flags & SCFL_NOWARNINGS != 0 {
            return;
        }
        bot_print!(PRT_WARNING, "file {}, line {}: {}\n", self.filename, self.line, text);
    }

    /// `SetScriptPunctuations`: `None` restores the default set.
    pub fn set_punctuations(&mut self, p: Option<&'static [Punctuation]>) {
        self.punctuations = p.unwrap_or(DEFAULT_PUNCTUATIONS);
        self.punctuationtable = punctuation_table(self.punctuations);
    }

    /// `PunctuationFromNum`.
    pub fn punctuation_from_num(&self, num: i32) -> &'static str {
        self.punctuations.iter().find(|p| p.n == num).map_or("unknown punctuation", |p| p.p)
    }

    /// `SetScriptFlags`.
    pub fn set_flags(&mut self, flags: i32) {
        self.flags = flags;
    }

    /// `GetScriptFlags`.
    pub fn get_flags(&self) -> i32 {
        self.flags
    }

    /// `ResetScript`: back to the start of the buffer.
    pub fn reset(&mut self) {
        self.pos = 0;
        self.lastpos = 0;
        self.whitespace = 0;
        self.endwhitespace = 0;
        self.tokenavailable = false;
        self.line = 1;
        self.lastline = 1;
        self.token = Token::default();
    }

    /// `EndOfScript`.
    pub fn end_of_script(&self) -> bool {
        self.pos >= self.buffer.len()
    }

    /// `NumLinesCrossed`: lines crossed by the last token read.
    pub fn num_lines_crossed(&self) -> i32 {
        self.line - self.lastline
    }

    /// `PS_ReadWhiteSpace`: skips white space and `//` and `/* */`
    /// comments, counting lines. False at the end of the buffer.
    fn read_white_space(&mut self) -> bool {
        loop {
            while is_space(self.cur()) {
                if self.cur() == 0 {
                    return false;
                }
                if self.cur() == b'\n' {
                    self.line += 1;
                }
                self.pos += 1;
            }
            if self.cur() == b'/' {
                if self.at(self.pos + 1) == b'/' {
                    self.pos += 1;
                    loop {
                        self.pos += 1;
                        if self.cur() == 0 {
                            return false;
                        }
                        if self.cur() == b'\n' {
                            break;
                        }
                    }
                    self.line += 1;
                    self.pos += 1;
                    if self.cur() == 0 {
                        return false;
                    }
                    continue;
                } else if self.at(self.pos + 1) == b'*' {
                    self.pos += 1;
                    loop {
                        self.pos += 1;
                        if self.cur() == 0 {
                            return false;
                        }
                        if self.cur() == b'\n' {
                            self.line += 1;
                        }
                        if self.cur() == b'*' && self.at(self.pos + 1) == b'/' {
                            break;
                        }
                    }
                    self.pos += 1;
                    if self.cur() == 0 {
                        return false;
                    }
                    self.pos += 1;
                    if self.cur() == 0 {
                        return false;
                    }
                    continue;
                }
            }
            return true;
        }
    }

    /// `PS_ReadEscapeCharacter`: at a backslash; returns the character.
    /// Numeric escapes are decimal (not octal) or `\x` hex, clamped to 255.
    fn read_escape_character(&mut self) -> u8 {
        self.pos += 1;
        let c: i32 = match self.cur() {
            b'\\' => b'\\' as i32,
            b'n' => b'\n' as i32,
            b'r' => b'\r' as i32,
            b't' => b'\t' as i32,
            b'v' => 0x0b,
            b'b' => 0x08,
            b'f' => 0x0c,
            b'a' => 0x07,
            b'\'' => b'\'' as i32,
            b'"' => b'"' as i32,
            b'?' => b'?' as i32,
            b'x' => {
                self.pos += 1;
                let mut val: i32 = 0;
                loop {
                    let c = self.cur();
                    // any letter counts as a digit here, as in C
                    let d = match c {
                        b'0'..=b'9' => c - b'0',
                        b'A'..=b'Z' => c - b'A' + 10,
                        b'a'..=b'z' => c - b'a' + 10,
                        _ => break,
                    };
                    val = (val << 4).wrapping_add(d as i32);
                    self.pos += 1;
                }
                self.pos -= 1;
                if val > 0xff {
                    self.script_warning("too large value in escape character");
                    val = 0xff;
                }
                val
            }
            _ => {
                if !self.cur().is_ascii_digit() {
                    self.script_error("unknown escape char");
                }
                let mut val: i32 = 0;
                while self.cur().is_ascii_digit() {
                    val = val.wrapping_mul(10).wrapping_add((self.cur() - b'0') as i32);
                    self.pos += 1;
                }
                self.pos -= 1;
                if val > 0xff {
                    self.script_warning("too large value in escape character");
                    val = 0xff;
                }
                val
            }
        };
        // step over the escape letter or the last digit
        self.pos += 1;
        c as u8
    }

    /// `PS_ReadString`: a `"` string or `'` literal with its quotes.
    /// Escapes are interpreted and adjacent strings separated only by
    /// white space are joined.
    fn read_string(&mut self, token: &mut Token, buf: &mut Vec<u8>, quote: u8) -> bool {
        token.kind = if quote == b'"' { TT_STRING } else { TT_LITERAL };
        buf.push(self.cur());
        self.pos += 1;
        loop {
            // room is needed for the closing quote and the NUL
            if buf.len() >= MAX_TOKEN - 2 {
                self.script_error(&format!("string longer than MAX_TOKEN = {MAX_TOKEN}"));
                return false;
            }
            let c = self.cur();
            if c == b'\\' && self.flags & SCFL_NOSTRINGESCAPECHARS == 0 {
                let ch = self.read_escape_character();
                buf.push(ch);
            } else if c == quote {
                self.pos += 1;
                if self.flags & SCFL_NOSTRINGWHITESPACES != 0 {
                    break;
                }
                let (savepos, saveline) = (self.pos, self.line);
                if !self.read_white_space() || self.cur() != quote {
                    self.pos = savepos;
                    self.line = saveline;
                    break;
                }
                // step over the opening quote of the next string
                self.pos += 1;
            } else {
                if c == 0 {
                    self.script_error("missing trailing quote");
                    return false;
                }
                if c == b'\n' {
                    let s = latin1::decode_cstr(buf);
                    self.script_error(&format!("newline inside string {s}"));
                    return false;
                }
                buf.push(c);
                self.pos += 1;
            }
        }
        buf.push(quote);
        token.subtype = buf.len() as i32;
        true
    }

    /// `PS_ReadName`: letters, digits and underscores.
    fn read_name(&mut self, token: &mut Token, buf: &mut Vec<u8>) -> bool {
        token.kind = TT_NAME;
        loop {
            buf.push(self.cur());
            self.pos += 1;
            if buf.len() >= MAX_TOKEN {
                self.script_error(&format!("name longer than MAX_TOKEN = {MAX_TOKEN}"));
                return false;
            }
            let c = self.cur();
            if !(c.is_ascii_alphanumeric() || c == b'_') {
                break;
            }
        }
        token.subtype = buf.len() as i32;
        true
    }

    /// `PS_ReadNumber`.
    ///
    /// ioq3 fix: hex digits `B`-`F` are accepted (1.32 tested
    /// `c <= 'A'`, so `0xFF` split into `0x` and a name).
    fn read_number(&mut self, token: &mut Token, buf: &mut Vec<u8>) -> bool {
        token.kind = TT_NUMBER;
        let next = self.at(self.pos + 1);
        if self.cur() == b'0' && (next == b'x' || next == b'X') {
            buf.push(self.cur());
            buf.push(next);
            self.pos += 2;
            while self.cur().is_ascii_hexdigit() {
                buf.push(self.cur());
                self.pos += 1;
                if buf.len() >= MAX_TOKEN {
                    self.script_error(&format!("hexadecimal number longer than MAX_TOKEN = {MAX_TOKEN}"));
                    return false;
                }
            }
            token.subtype |= TT_HEX;
        } else if self.cur() == b'0' && (next == b'b' || next == b'B') {
            buf.push(self.cur());
            buf.push(next);
            self.pos += 2;
            while self.cur() == b'0' || self.cur() == b'1' {
                buf.push(self.cur());
                self.pos += 1;
                if buf.len() >= MAX_TOKEN {
                    self.script_error(&format!("binary number longer than MAX_TOKEN = {MAX_TOKEN}"));
                    return false;
                }
            }
            token.subtype |= TT_BINARY;
        } else {
            // decimal, octal (leading zero) or floating point
            let mut octal = self.cur() == b'0';
            let mut dot = false;
            loop {
                let c = self.cur();
                if c == b'.' {
                    dot = true;
                } else if c == b'8' || c == b'9' {
                    octal = false;
                } else if !c.is_ascii_digit() {
                    break;
                }
                buf.push(c);
                self.pos += 1;
                if buf.len() >= MAX_TOKEN - 1 {
                    self.script_error(&format!("number longer than MAX_TOKEN = {MAX_TOKEN}"));
                    return false;
                }
            }
            token.subtype |= if octal { TT_OCTAL } else { TT_DECIMAL };
            if dot {
                token.subtype |= TT_FLOAT;
            }
        }
        // up to two suffix letters: l/L and u/U (no u on floats)
        for _ in 0..2 {
            let c = self.cur();
            if (c == b'l' || c == b'L') && token.subtype & TT_LONG == 0 {
                self.pos += 1;
                token.subtype |= TT_LONG;
            } else if (c == b'u' || c == b'U') && token.subtype & (TT_UNSIGNED | TT_FLOAT) == 0 {
                self.pos += 1;
                token.subtype |= TT_UNSIGNED;
            }
        }
        let (i, f) = number_value(buf, token.subtype);
        token.intvalue = i;
        token.floatvalue = f;
        if token.subtype & TT_FLOAT == 0 {
            token.subtype |= TT_INTEGER;
        }
        true
    }

    /// `PS_ReadPunctuation`: the longest punctuation at the read position.
    fn read_punctuation(&mut self, token: &mut Token, buf: &mut Vec<u8>) -> bool {
        let first = self.cur() as usize;
        for &i in &self.punctuationtable[first] {
            let p = self.punctuations[i];
            let bytes = p.p.as_bytes();
            let end = self.pos + bytes.len();
            if end <= self.buffer.len() && &self.buffer[self.pos..end] == bytes {
                buf.extend_from_slice(bytes);
                self.pos = end;
                token.kind = TT_PUNCTUATION;
                token.subtype = p.n;
                return true;
            }
        }
        false
    }

    /// `PS_ReadPrimitive`: everything up to white space or `;`.
    ///
    /// ioq3 fix: the length limit leaves room for the terminator.
    fn read_primitive(&mut self, buf: &mut Vec<u8>) -> bool {
        while !is_space(self.cur()) && self.cur() != b';' {
            if buf.len() >= MAX_TOKEN - 1 {
                self.script_error(&format!("primitive token longer than MAX_TOKEN = {MAX_TOKEN}"));
                return false;
            }
            buf.push(self.cur());
            self.pos += 1;
        }
        true
    }

    /// `PS_ReadToken`: the next token, or `None` at the end of the script
    /// or on an error (which has been printed).
    pub fn read_token(&mut self) -> Option<Token> {
        if self.tokenavailable {
            self.tokenavailable = false;
            return Some(self.token.clone());
        }
        self.lastpos = self.pos;
        self.lastline = self.line;
        let mut token = Token::default();
        self.whitespace = self.pos;
        if !self.read_white_space() {
            return None;
        }
        self.endwhitespace = self.pos;
        token.whitespace = self.endwhitespace - self.whitespace;
        token.line = self.line;
        token.linescrossed = self.line - self.lastline;

        let mut buf = Vec::new();
        let c = self.cur();
        let ok = if c == b'"' {
            self.read_string(&mut token, &mut buf, b'"')
        } else if c == b'\'' {
            // literals are read like strings, as in 1.32
            self.read_string(&mut token, &mut buf, b'\'')
        } else if c.is_ascii_digit() || (c == b'.' && self.at(self.pos + 1).is_ascii_digit()) {
            self.read_number(&mut token, &mut buf)
        } else if self.flags & SCFL_PRIMITIVE != 0 {
            self.read_primitive(&mut buf)
        } else if c.is_ascii_alphabetic() || c == b'_' {
            self.read_name(&mut token, &mut buf)
        } else if self.read_punctuation(&mut token, &mut buf) {
            true
        } else {
            self.script_error("can't read token");
            false
        };
        if !ok {
            return None;
        }
        token.string = latin1::decode_cstr(&buf);
        self.token = token.clone();
        Some(token)
    }

    /// `PS_ExpectTokenString`: reads a token that must be `string`.
    pub fn expect_token_string(&mut self, string: &str) -> bool {
        let Some(token) = self.read_token() else {
            self.script_error(&format!("couldn't find expected {string}"));
            return false;
        };
        if token.string != string {
            self.script_error(&format!("expected {string}, found {}", token.string));
            return false;
        }
        true
    }

    /// `PS_ExpectTokenType`: reads a token of type `kind`; numbers must
    /// have all the `subtype` flags, punctuation must be `subtype`.
    pub fn expect_token_type(&mut self, kind: i32, subtype: i32) -> Option<Token> {
        let Some(token) = self.read_token() else {
            self.script_error("couldn't read expected token");
            return None;
        };
        if let Some(msg) = token_type_mismatch(&token, kind, subtype, |n| self.punctuation_from_num(n)) {
            self.script_error(&msg);
            return None;
        }
        Some(token)
    }

    /// `PS_ExpectAnyToken`.
    pub fn expect_any_token(&mut self) -> Option<Token> {
        let token = self.read_token();
        if token.is_none() {
            self.script_error("couldn't read expected token");
        }
        token
    }

    /// Puts the read position back before the last token. The C code
    /// only restored the pointer; the line counter is restored too so the
    /// token is not counted twice.
    fn rewind_last(&mut self) {
        self.pos = self.lastpos;
        self.line = self.lastline;
    }

    /// `PS_CheckTokenString`: reads the next token if it is `string`.
    pub fn check_token_string(&mut self, string: &str) -> bool {
        let Some(tok) = self.read_token() else { return false };
        if tok.string == string {
            return true;
        }
        self.rewind_last();
        false
    }

    /// `PS_CheckTokenType`: reads the next token if it has type `kind`
    /// and all the `subtype` flags.
    pub fn check_token_type(&mut self, kind: i32, subtype: i32) -> Option<Token> {
        let tok = self.read_token()?;
        if tok.kind == kind && (tok.subtype & subtype) == subtype {
            return Some(tok);
        }
        self.rewind_last();
        None
    }

    /// `PS_SkipUntilString`: reads tokens up to and including `string`.
    pub fn skip_until_string(&mut self, string: &str) -> bool {
        while let Some(token) = self.read_token() {
            if token.string == string {
                return true;
            }
        }
        false
    }

    /// `PS_UnreadLastToken`: the next read returns the last token again.
    pub fn unread_last_token(&mut self) {
        self.tokenavailable = true;
    }

    /// `PS_UnreadToken`: the next read returns `token`.
    pub fn unread_token(&mut self, token: &Token) {
        self.token = token.clone();
        self.tokenavailable = true;
    }

    /// `PS_NextWhiteSpaceChar`: the white space before the last token,
    /// one byte per call; 0 when exhausted.
    pub fn next_white_space_char(&mut self) -> u8 {
        if self.whitespace < self.endwhitespace {
            let c = self.at(self.whitespace);
            self.whitespace += 1;
            c
        } else {
            0
        }
    }

    /// `ReadSignedFloat`: a number with an optional leading `-`.
    ///
    /// ioq3 fix: a missing value after `-` and a non-number are errors
    /// that return 0 instead of using a stale token.
    pub fn read_signed_float(&mut self) -> f64 {
        let Some(mut token) = self.expect_any_token() else { return 0.0 };
        let mut sign = 1.0;
        if token.string == "-" {
            let Some(t) = self.expect_any_token() else {
                self.script_error("Missing float value");
                return 0.0;
            };
            token = t;
            sign = -1.0;
        }
        if token.kind != TT_NUMBER {
            self.script_error(&format!("expected float value, found {}", token.string));
            return 0.0;
        }
        sign * token.floatvalue
    }

    /// `ReadSignedInt`: an integer with an optional leading `-`, wrapping
    /// at 32 bits like the retail `long`.
    ///
    /// ioq3 fix: as for [`Script::read_signed_float`].
    pub fn read_signed_int(&mut self) -> i32 {
        let Some(mut token) = self.expect_any_token() else { return 0 };
        let mut sign: i32 = 1;
        if token.string == "-" {
            let Some(t) = self.expect_any_token() else {
                self.script_error("Missing integer value");
                return 0;
            };
            token = t;
            sign = -1;
        }
        // the subtype of a float is never exactly TT_FLOAT (it also has
        // TT_DECIMAL), so floats pass and are truncated, as in C
        if token.kind != TT_NUMBER || token.subtype == TT_FLOAT {
            self.script_error(&format!("expected integer value, found {}", token.string));
            return 0;
        }
        sign.wrapping_mul(token.intvalue as i32)
    }

    /// `ScriptSkipTo`: moves the read position to the next occurrence of
    /// `value` (outside white space and comments).
    pub fn skip_to(&mut self, value: &str) -> bool {
        let v = value.as_bytes();
        loop {
            if !self.read_white_space() {
                return false;
            }
            let end = self.pos + v.len();
            if end <= self.buffer.len() && &self.buffer[self.pos..end] == v {
                return true;
            }
            self.pos += 1;
        }
    }
}

/// The error message for a token that doesn't match `kind`/`subtype`
/// (shared by `PS_ExpectTokenType` and `PC_ExpectTokenType`); `None` if
/// it matches.
///
/// ioq3 fix: the punctuation name is a string (1.32 passed the table
/// entry itself to `%s`); here it is looked up by number.
pub(crate) fn token_type_mismatch(
    token: &Token,
    kind: i32,
    subtype: i32,
    punctuation: impl Fn(i32) -> &'static str,
) -> Option<String> {
    if token.kind != kind {
        let name = match kind {
            TT_STRING => "string",
            TT_LITERAL => "literal",
            TT_NUMBER => "number",
            TT_NAME => "name",
            TT_PUNCTUATION => "punctuation",
            _ => "",
        };
        return Some(format!("expected a {name}, found {}", token.string));
    }
    if token.kind == TT_NUMBER {
        if (token.subtype & subtype) != subtype {
            return Some(format!("expected {}, found {}", number_type_name(subtype), token.string));
        }
    } else if token.kind == TT_PUNCTUATION {
        if subtype < 0 {
            return Some("BUG: wrong punctuation subtype".to_string());
        }
        if token.subtype != subtype {
            return Some(format!("expected {}, found {}", punctuation(subtype), token.string));
        }
    }
    None
}

/// Describes number subtype flags for error messages. ioq3 fix: starts
/// from an empty string instead of an uninitialised buffer.
pub(crate) fn number_type_name(subtype: i32) -> String {
    let mut s = String::new();
    for (flag, name) in [(TT_DECIMAL, "decimal"), (TT_HEX, "hex"), (TT_OCTAL, "octal"), (TT_BINARY, "binary")] {
        if subtype & flag != 0 {
            s = name.to_string();
        }
    }
    for (flag, name) in [(TT_LONG, " long"), (TT_UNSIGNED, " unsigned"), (TT_FLOAT, " float"), (TT_INTEGER, " integer")] {
        if subtype & flag != 0 {
            s.push_str(name);
        }
    }
    s
}

/// `NumberValue`: integer and floating point value of number text.
///
/// Integers wrap at 32 bits. The fraction divisor is kept as `f64`; the
/// C `unsigned long` divisor wrapped after ten decimals, which only
/// changed digits far below float precision (and would divide by zero
/// after 32 decimals).
fn number_value(s: &[u8], subtype: i32) -> (u32, f64) {
    let mut intvalue: u32 = 0;
    let mut floatvalue: f64 = 0.0;
    let digit = |c: u8| c.wrapping_sub(b'0') as u32;
    if subtype & TT_FLOAT != 0 {
        let mut dotfound: f64 = 0.0;
        let mut i = 0;
        while i < s.len() {
            if s[i] == b'.' {
                if dotfound != 0.0 {
                    // a second dot ends the number; C returns before
                    // setting the integer value
                    return (0, floatvalue);
                }
                dotfound = 10.0;
                i += 1;
                if i >= s.len() {
                    break;
                }
            }
            let d = s[i] as f64 - b'0' as f64;
            if dotfound != 0.0 {
                floatvalue += d / dotfound;
                dotfound *= 10.0;
            } else {
                floatvalue = floatvalue * 10.0 + d;
            }
            i += 1;
        }
        intvalue = floatvalue as u32;
    } else if subtype & TT_DECIMAL != 0 {
        for &c in s {
            intvalue = intvalue.wrapping_mul(10).wrapping_add(digit(c));
        }
        floatvalue = intvalue as f64;
    } else if subtype & TT_HEX != 0 {
        for &c in &s[2.min(s.len())..] {
            let d = match c {
                b'a'..=b'f' => (c - b'a' + 10) as u32,
                b'A'..=b'F' => (c - b'A' + 10) as u32,
                _ => digit(c),
            };
            intvalue = (intvalue << 4).wrapping_add(d);
        }
        floatvalue = intvalue as f64;
    } else if subtype & TT_OCTAL != 0 {
        for &c in &s[1.min(s.len())..] {
            intvalue = (intvalue << 3).wrapping_add(digit(c));
        }
        floatvalue = intvalue as f64;
    } else if subtype & TT_BINARY != 0 {
        for &c in &s[2.min(s.len())..] {
            intvalue = (intvalue << 1).wrapping_add(digit(c));
        }
        floatvalue = intvalue as f64;
    }
    (intvalue, floatvalue)
}

/// `StripDoubleQuotes`: drops a leading and a trailing `"`.
pub fn strip_double_quotes(s: &mut String) {
    strip_quotes(s, '"');
}

/// `StripSingleQuotes`: drops a leading and a trailing `'`.
pub fn strip_single_quotes(s: &mut String) {
    strip_quotes(s, '\'');
}

fn strip_quotes(s: &mut String, q: char) {
    if s.starts_with(q) {
        s.remove(0);
    }
    if s.ends_with(q) {
        s.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(text: &str) -> Vec<Token> {
        let mut s = Script::load_memory(text, "test");
        std::iter::from_fn(|| s.read_token()).collect()
    }

    fn strings(text: &str) -> Vec<String> {
        tokens(text).into_iter().map(|t| t.string).collect()
    }

    #[test]
    fn punctuation_longest_match() {
        assert_eq!(strings("a>>=b...c##d->e"), ["a", ">>=", "b", "...", "c", "##", "d", "->", "e"]);
        assert_eq!(strings(">>> <<= <<"), [">>", ">", "<<=", "<<"]);
        let t = tokens(">>=");
        assert_eq!((t[0].kind, t[0].subtype), (TT_PUNCTUATION, P_RSHIFT_ASSIGN));
        let t = tokens("...");
        assert_eq!(t[0].subtype, P_PARMS);
        let s = Script::load_memory("", "x");
        assert_eq!(s.punctuation_from_num(P_DOLLAR), "$");
    }

    #[test]
    fn numbers() {
        let t = tokens("0x1f 0XfF 017 0b101 42 3.25 .5 10u 7L 0xffffffff 4294967296 1.2.3");
        assert_eq!(t[0].intvalue, 31);
        assert_eq!(t[0].subtype, TT_HEX | TT_INTEGER);
        assert_eq!(t[1].intvalue, 255);
        assert_eq!(t[1].string, "0XfF");
        assert_eq!(t[2].intvalue, 15);
        assert_eq!(t[2].subtype, TT_OCTAL | TT_INTEGER);
        assert_eq!(t[3].intvalue, 5);
        assert_eq!(t[3].subtype, TT_BINARY | TT_INTEGER);
        assert_eq!((t[4].intvalue, t[4].floatvalue), (42, 42.0));
        assert_eq!(t[4].subtype, TT_DECIMAL | TT_INTEGER);
        assert_eq!(t[5].floatvalue, 3.25);
        assert_eq!(t[5].intvalue, 3);
        assert_eq!(t[5].subtype, TT_DECIMAL | TT_FLOAT);
        assert_eq!(t[6].floatvalue, 0.5);
        assert_eq!(t[7].subtype, TT_DECIMAL | TT_UNSIGNED | TT_INTEGER);
        assert_eq!(t[7].string, "10");
        assert_eq!(t[8].subtype, TT_DECIMAL | TT_LONG | TT_INTEGER);
        assert_eq!(t[9].intvalue, 0xffff_ffff);
        assert_eq!(t[9].intvalue as i32, -1);
        // 32-bit wrap, as with the retail unsigned long
        assert_eq!(t[10].intvalue, 0);
        assert_eq!(t[11].string, "1.2.3");
        assert_eq!(t[11].floatvalue, 1.2);
        assert_eq!(t.len(), 12);
    }

    #[test]
    fn strings_and_escapes() {
        let t = tokens(r#""a\tb\n" "c" 'x' "\x41\65\\" "#);
        assert_eq!(t[0].string, "\"a\tb\nc\"");
        assert_eq!(t[0].kind, TT_STRING);
        assert_eq!(t[0].subtype, 7);
        assert_eq!(t[1].string, "'x'");
        assert_eq!(t[1].kind, TT_LITERAL);
        assert_eq!(t[2].string, "\"AA\\\"");
        let mut s = Script::load_memory("\"a\" \"b\"", "x");
        s.set_flags(SCFL_NOSTRINGWHITESPACES);
        assert_eq!(s.read_token().unwrap().string, "\"a\"");
        assert_eq!(s.read_token().unwrap().string, "\"b\"");
        let mut s = Script::load_memory(r#""c:\maps\x""#, "x");
        s.set_flags(SCFL_NOSTRINGESCAPECHARS);
        assert_eq!(s.read_token().unwrap().string, r#""c:\maps\x""#);
        // errors
        assert!(Script::load_memory("\"abc", "x").read_token().is_none());
        assert!(Script::load_memory("\"ab\ncd\"", "x").read_token().is_none());
    }

    #[test]
    fn comments_and_lines() {
        let t = tokens("a // one\n/* two\nthree */ b\n\n c");
        assert_eq!(t.len(), 3);
        assert_eq!((t[0].line, t[0].linescrossed), (1, 0));
        assert_eq!((t[1].line, t[1].linescrossed), (3, 2));
        assert_eq!((t[2].line, t[2].linescrossed), (5, 2));
        assert!(t[1].whitespace_before());
        assert!(!t[0].whitespace_before());
        // high-bit bytes outside strings are white space (signed char)
        let mut s = Script::load_memory(b"a\xe9b \"\xe9\"", "x");
        assert_eq!(s.read_token().unwrap().string, "a");
        assert_eq!(s.read_token().unwrap().string, "b");
        assert_eq!(s.read_token().unwrap().string, "\"\u{e9}\"");
    }

    #[test]
    fn check_unread_expect() {
        let mut s = Script::load_memory("{ name 12 - 3 -4.5 }", "x");
        assert!(!s.check_token_string("}"));
        assert!(s.check_token_string("{"));
        assert!(s.check_token_type(TT_NUMBER, 0).is_none());
        let n = s.expect_token_type(TT_NAME, 0).unwrap();
        assert_eq!(n.string, "name");
        s.unread_token(&n);
        assert_eq!(s.expect_any_token().unwrap().string, "name");
        assert_eq!(s.read_signed_int(), 12);
        assert_eq!(s.read_signed_int(), -3);
        assert_eq!(s.read_signed_float(), -4.5);
        assert!(s.expect_token_type(TT_PUNCTUATION, P_BRACECLOSE).is_some());
        s.unread_last_token();
        assert!(s.expect_token_string("}"));
        assert!(s.read_token().is_none());
        assert!(s.end_of_script());

        let mut s = Script::load_memory("a b c d", "x");
        assert!(s.skip_until_string("c"));
        assert_eq!(s.read_token().unwrap().string, "d");
        assert!(!s.skip_until_string("zz"));
    }

    #[test]
    fn whitespace_chars_and_primitive() {
        let mut s = Script::load_memory("a \t b", "x");
        s.read_token();
        s.read_token();
        assert_eq!(s.next_white_space_char(), b' ');
        assert_eq!(s.next_white_space_char(), b'\t');
        assert_eq!(s.next_white_space_char(), b' ');
        assert_eq!(s.next_white_space_char(), 0);

        let mut s = Script::load_memory("foo/bar.tga;x", "x");
        s.set_flags(SCFL_PRIMITIVE);
        assert_eq!(s.read_token().unwrap().string, "foo/bar.tga");
    }

    #[test]
    fn strip_quotes() {
        let mut a = "\"abc\"".to_string();
        strip_double_quotes(&mut a);
        assert_eq!(a, "abc");
        let mut b = "'x'".to_string();
        strip_single_quotes(&mut b);
        assert_eq!(b, "x");
        let mut c = String::new();
        strip_double_quotes(&mut c);
        assert_eq!(c, "");
    }

    #[test]
    fn skip_to() {
        let mut s = Script::load_memory("junk // x\n more {target} y", "x");
        assert!(s.skip_to("{target}"));
        assert!(s.check_token_string("{"));
    }
}
