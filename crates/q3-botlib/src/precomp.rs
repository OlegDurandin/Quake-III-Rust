//! C-like preprocessor for bot configuration files.
//!
//! Port of `code/botlib/l_precomp.c` / `l_precomp.h`. A [`Source`] reads
//! tokens from a stack of [`Script`]s (the file and the files it
//! `#include`s) and handles `#define` (with parameters, `#` and `##`),
//! `#undef`, `#if`/`#ifdef`/`#ifndef`/`#elif`/`#else`/`#endif` with
//! integer and float expressions, `#include`, `#error`, `#pragma`,
//! `#line` (rejected, as in 1.32), `#eval`/`#evalfloat` and
//! `$evalint(...)`/`$evalfloat(...)`.
//!
//! Notes on the port:
//! - The C token lists become `Vec`s; the pending-token list
//!   (`source->tokens`) is a stack whose last element is read first.
//! - Defines live in a `HashMap` instead of the 1024-bucket hash chains;
//!   lookups are exact-name as before.
//! - Global defines (`globaldefines`) are per-thread, like the base
//!   folder in [`crate::script`].
//! - `#include` reads files through [`BotImport::read_file`], so the
//!   public read functions take the import.
//! - Path separators are always `/` (engine paths), not the host's.
//! - The retail quirks that change how files parse are kept on purpose
//!   and marked "as in 1.32" below: macro arguments stop at the first
//!   nested `)`, `#elif` doesn't look at earlier branches, a macro that
//!   expands to nothing ends the token stream, and so on.

use std::collections::HashMap;
use std::sync::Arc;
use std::cell::{Cell, RefCell};

use q3_shared::latin1;

use crate::script::{
    FileLoader, ImportLoader, MAX_TOKEN, NoFiles, P_ADD, P_BIN_AND, P_BIN_NOT, P_BIN_OR, P_BIN_XOR, P_COLON, P_DEC,
    P_DIV, P_INC, P_LOGIC_AND, P_LOGIC_EQ, P_LOGIC_GEQ, P_LOGIC_GREATER, P_LOGIC_LEQ, P_LOGIC_LESS, P_LOGIC_NOT,
    P_LOGIC_OR, P_LOGIC_UNEQ, P_LSHIFT, P_MOD, P_MUL, P_PARENTHESESCLOSE, P_PARENTHESESOPEN, P_QUESTIONMARK,
    P_RSHIFT, P_SUB, Script, TT_DECIMAL, TT_FLOAT, TT_INTEGER, TT_LONG, TT_NAME, TT_NUMBER, TT_PUNCTUATION,
    TT_STRING, Token, strip_double_quotes, token_type_mismatch,
};
use crate::{BotImport, PRT_ERROR, PRT_WARNING, bot_print};

/// `MAX_DEFINEPARMS`.
pub const MAX_DEFINEPARMS: usize = 128;
/// `DEFINE_FIXED`: builtin defines can't be redefined or undefined.
pub const DEFINE_FIXED: i32 = 0x0001;

// builtin defines (`BUILTIN_*`)
pub const BUILTIN_LINE: i32 = 1;
pub const BUILTIN_FILE: i32 = 2;
pub const BUILTIN_DATE: i32 = 3;
pub const BUILTIN_TIME: i32 = 4;
pub const BUILTIN_STDC: i32 = 5;

// conditional types (`INDENT_*`)
pub const INDENT_IF: i32 = 0x0001;
pub const INDENT_ELSE: i32 = 0x0002;
pub const INDENT_ELIF: i32 = 0x0004;
pub const INDENT_IFDEF: i32 = 0x0008;
pub const INDENT_IFNDEF: i32 = 0x0010;

/// `MAX_VALUES` / `MAX_OPERATORS` of the expression evaluator.
const MAX_VALUES: usize = 64;
const MAX_OPERATORS: usize = 64;

/// `MAX_SOURCEFILES`: size of the handle table (handle 0 is unused).
pub const MAX_SOURCEFILES: usize = 64;
/// `MAX_TOKENLENGTH`: string size of [`PcToken`].
pub const MAX_TOKENLEN: usize = 1024;

/// `define_t`.
#[derive(Debug, Clone, PartialEq)]
struct Define {
    name: String,
    flags: i32,
    /// `BUILTIN_*`, 0 for ordinary defines.
    builtin: i32,
    /// Parameter names.
    parms: Vec<Token>,
    /// Replacement tokens (parameters appear by name).
    tokens: Vec<Token>,
}

impl Define {
    /// `PC_FindDefineParm`: index of the parameter called `name`.
    fn find_parm(&self, name: &str) -> Option<usize> {
        self.parms.iter().position(|p| p.string == name)
    }
}

/// `indent_t`: one open conditional.
#[derive(Debug, Clone, Copy)]
struct Indent {
    kind: i32,
    skip: bool,
    /// Id of the script the conditional was opened in.
    script: u32,
}

/// A script on the include stack, with an id standing in for the C
/// pointer comparisons between indents and scripts.
#[derive(Debug, Clone)]
struct Stacked {
    id: u32,
    script: Script,
}

thread_local! {
    /// `globaldefines`: newest last.
    static GLOBAL_DEFINES: RefCell<Vec<Arc<Define>>> = const { RefCell::new(Vec::new()) };
}

/// `source_t`.
#[derive(Debug, Clone)]
pub struct Source {
    /// Name the source was loaded with.
    pub filename: String,
    /// Prefix for `#include` files not found directly.
    pub includepath: String,
    /// Include stack; the last script is read.
    scriptstack: Vec<Stacked>,
    next_script_id: u32,
    /// Tokens to read before the scripts; the last one comes first.
    tokens: Vec<Token>,
    defines: HashMap<String, Arc<Define>>,
    indentstack: Vec<Indent>,
    /// Number of enclosing conditionals that are being skipped.
    skip: i32,
    /// Last token returned, for `PC_UnreadLastToken`.
    token: Token,
    /// Errors printed so far (not in C; lets callers and tests tell an
    /// error from the end of the file).
    errors: Cell<u32>,
}

/// Wall-clock date and time for `__DATE__`/`__TIME__`: `("Mmm dd yyyy",
/// "hh:mm:ss")`. UTC; C used `ctime`'s local time.
fn date_time_now() -> (String, String) {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    let days = secs.div_euclid(86400);
    let tod = secs.rem_euclid(86400);
    // days since 1970-01-01 to a civil date (proleptic Gregorian)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    (
        format!("{} {:2} {}", MONTHS[(m - 1) as usize], d, y),
        format!("{:02}:{:02}:{:02}", tod / 3600, tod / 60 % 60, tod % 60),
    )
}

/// `PC_ConvertPath`: collapses runs of path separators and makes them all
/// `/`.
fn convert_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut last_sep = false;
    for c in path.chars() {
        let sep = c == '/' || c == '\\';
        if sep && last_sep {
            continue;
        }
        out.push(if sep { '/' } else { c });
        last_sep = sep;
    }
    out
}

/// `PC_OperatorPriority`.
fn operator_priority(op: i32) -> i32 {
    match op {
        P_MUL | P_DIV | P_MOD => 15,
        P_ADD | P_SUB => 14,
        P_LOGIC_AND => 7,
        P_LOGIC_OR => 6,
        P_LOGIC_GEQ | P_LOGIC_LEQ | P_LOGIC_GREATER | P_LOGIC_LESS => 12,
        P_LOGIC_EQ | P_LOGIC_UNEQ => 11,
        P_LOGIC_NOT | P_BIN_NOT => 16,
        P_RSHIFT | P_LSHIFT => 13,
        P_BIN_AND => 10,
        P_BIN_OR => 8,
        P_BIN_XOR => 9,
        P_COLON | P_QUESTIONMARK => 5,
        _ => 0,
    }
}

/// `operator_t` of the evaluator.
#[derive(Debug, Clone, Copy)]
struct Operator {
    op: i32,
    priority: i32,
    parentheses: i32,
}

/// `value_t` of the evaluator; `signed long` was 32 bits in 1.32.
#[derive(Debug, Clone, Copy)]
struct Value {
    intvalue: i32,
    floatvalue: f64,
}

fn b2i(b: bool) -> i32 {
    i32::from(b)
}

fn b2f(b: bool) -> f64 {
    if b { 1.0 } else { 0.0 }
}

/// `PC_MergeTokens`: the `##` operator. Joins a name with a name or
/// number, or two strings. Results are cut at `MAX_TOKEN - 1` characters
/// (C overflowed the buffer).
fn merge_tokens(t1: &mut Token, t2: &Token) -> bool {
    if t1.kind == TT_NAME && (t2.kind == TT_NAME || t2.kind == TT_NUMBER) {
        t1.string.push_str(&t2.string);
    } else if t1.kind == TT_STRING && t2.kind == TT_STRING {
        t1.string.pop();
        t1.string.extend(t2.string.chars().skip(1));
    } else {
        return false;
    }
    truncate_chars(&mut t1.string, MAX_TOKEN - 1);
    true
}

fn truncate_chars(s: &mut String, max: usize) {
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
    }
}

/// `PC_StringizeTokens`: the `#` operator, the parameter tokens joined
/// inside quotes. ioq3 fix: bounded to `MAX_TOKEN - 1` characters.
fn stringize_tokens(tokens: &[Token], line: i32) -> Token {
    let mut s = String::from("\"");
    for t in tokens {
        s.push_str(&t.string);
    }
    truncate_chars(&mut s, MAX_TOKEN - 2);
    s.push('"');
    Token { subtype: s.chars().count() as i32, string: s, kind: TT_STRING, line, ..Token::default() }
}

impl Source {
    /// A source over `script`, without global defines.
    fn from_script(script: Script, filename: &str) -> Source {
        Source {
            filename: filename.to_string(),
            includepath: String::new(),
            scriptstack: vec![Stacked { id: 0, script }],
            next_script_id: 1,
            tokens: Vec::new(),
            defines: HashMap::new(),
            indentstack: Vec::new(),
            skip: 0,
            token: Token::default(),
            errors: Cell::new(0),
        }
    }

    /// `LoadSourceFile`: opens `filename` (under the base folder, see
    /// [`set_base_folder`]) and adds the global defines.
    pub fn load_file(imp: &mut dyn BotImport, filename: &str) -> Option<Source> {
        let script = Script::load_file(imp, filename)?;
        let mut source = Self::from_script(script, filename);
        source.add_global_defines();
        Some(source)
    }

    /// `LoadSourceMemory`: a source over `buffer` (raw bytes) named `name`,
    /// with the global defines.
    pub fn load_memory(buffer: impl AsRef<[u8]>, name: &str) -> Source {
        let mut source = Self::from_script(Script::load_memory(buffer, name), name);
        source.add_global_defines();
        source
    }

    fn top(&self) -> &Script {
        &self.scriptstack.last().expect("source without script").script
    }

    fn top_id(&self) -> u32 {
        self.scriptstack.last().map_or(u32::MAX, |s| s.id)
    }

    /// Name and line of the script being read.
    pub fn current_file_and_line(&self) -> (String, i32) {
        let s = self.top();
        (s.filename.clone(), s.line)
    }

    /// Number of errors printed by [`Source::source_error`].
    pub fn num_errors(&self) -> u32 {
        self.errors.get()
    }

    /// `SourceError`: "file %s, line %d: ..." for the current script.
    pub fn source_error(&self, text: &str) {
        self.errors.set(self.errors.get() + 1);
        let s = self.top();
        bot_print!(PRT_ERROR, "file {}, line {}: {}\n", s.filename, s.line, text);
    }

    /// `SourceWarning`.
    pub fn source_warning(&self, text: &str) {
        let s = self.top();
        bot_print!(PRT_WARNING, "file {}, line {}: {}\n", s.filename, s.line, text);
    }

    /// `PC_SetIncludePath`: adds a trailing `/` if missing. ioq3 fix: an
    /// empty path stays empty instead of indexing before the string.
    pub fn set_include_path(&mut self, path: &str) {
        self.includepath = path.to_string();
        if !self.includepath.is_empty() && !self.includepath.ends_with(['/', '\\']) {
            self.includepath.push('/');
        }
    }

    /// `PC_SetBaseFolder`: see [`crate::script::set_base_folder`].
    pub fn set_base_folder(path: &str) {
        crate::script::set_base_folder(path);
    }

    /// `PC_PushIndent`.
    fn push_indent(&mut self, kind: i32, skip: bool) {
        let script = self.top_id();
        self.indentstack.push(Indent { kind, skip, script });
        self.skip += i32::from(skip);
    }

    /// `PC_PopIndent`: `(type, skip)` of the innermost conditional of the
    /// current script, `(0, false)` if there is none.
    fn pop_indent(&mut self) -> (i32, bool) {
        match self.indentstack.last() {
            Some(i) if i.script == self.top_id() => {
                let i = self.indentstack.pop().unwrap_or(Indent { kind: 0, skip: false, script: 0 });
                self.skip -= i32::from(i.skip);
                (i.kind, i.skip)
            }
            _ => (0, false),
        }
    }

    /// `PC_PushScript`: refuses files already on the include stack.
    fn push_script(&mut self, script: Script) {
        if self.scriptstack.iter().any(|s| s.script.filename.eq_ignore_ascii_case(&script.filename)) {
            self.source_error(&format!("{} recursively included", script.filename));
            return;
        }
        let id = self.next_script_id;
        self.next_script_id += 1;
        self.scriptstack.push(Stacked { id, script });
    }

    /// `PC_ReadSourceToken`: the next raw token, from the pending tokens or
    /// the scripts; finished include files are popped.
    fn read_source_token(&mut self) -> Option<Token> {
        while self.tokens.is_empty() {
            let top = self.scriptstack.last_mut()?;
            if let Some(t) = top.script.read_token() {
                return Some(t);
            }
            if self.top().end_of_script() {
                let id = self.top_id();
                while self.indentstack.last().is_some_and(|i| i.script == id) {
                    self.source_warning("missing #endif");
                    self.pop_indent();
                }
            }
            if self.scriptstack.len() <= 1 {
                return None;
            }
            self.scriptstack.pop();
        }
        self.tokens.pop()
    }

    /// `PC_UnreadSourceToken`.
    fn unread_source_token(&mut self, token: Token) {
        self.tokens.push(token);
    }

    /// Pushes `list` so that its first token is read next.
    fn push_tokens(&mut self, list: Vec<Token>) {
        self.tokens.extend(list.into_iter().rev());
    }

    fn find_define(&self, name: &str) -> Option<Arc<Define>> {
        self.defines.get(name).cloned()
    }

    fn add_define_entry(&mut self, define: Arc<Define>) {
        self.defines.insert(define.name.clone(), define);
    }

    /// `PC_ReadDefineParms`: the arguments of a macro call, one token list
    /// per parameter.
    ///
    /// As in 1.32, a `(` inside an argument is dropped and the next `)`
    /// ends the call, so arguments can't contain parentheses.
    fn read_define_parms(&mut self, define: &Define) -> Option<Vec<Vec<Token>>> {
        let Some(token) = self.read_source_token() else {
            self.source_error(&format!("define {} missing parms", define.name));
            return None;
        };
        let numdefparms = define.parms.len();
        if numdefparms > MAX_DEFINEPARMS {
            self.source_error(&format!("define with more than {MAX_DEFINEPARMS} parameters"));
            return None;
        }
        let mut parms: Vec<Vec<Token>> = vec![Vec::new(); numdefparms];
        if token.string != "(" {
            self.unread_source_token(token);
            self.source_error(&format!("define {} missing parms", define.name));
            return None;
        }
        let mut done = false;
        let mut numparms = 0usize;
        let mut indent = 0i32;
        while !done {
            if numparms >= MAX_DEFINEPARMS {
                self.source_error(&format!("define {} with too many parms", define.name));
                return None;
            }
            if numparms >= numdefparms {
                self.source_warning(&format!("define {} has too many parms", define.name));
                return None;
            }
            let mut lastcomma = true;
            while !done {
                let Some(token) = self.read_source_token() else {
                    self.source_error(&format!("define {} incomplete", define.name));
                    return None;
                };
                if token.string == "," && indent <= 0 {
                    if lastcomma {
                        self.source_warning("too many comma's");
                    }
                    break;
                }
                lastcomma = false;
                if token.string == "(" {
                    indent += 1;
                    continue;
                } else if token.string == ")" {
                    indent -= 1;
                    if indent <= 0 {
                        if parms[numdefparms - 1].is_empty() {
                            self.source_warning("too few define parms");
                        }
                        done = true;
                        break;
                    }
                }
                parms[numparms].push(token);
            }
            numparms += 1;
        }
        Some(parms)
    }

    /// `PC_ExpandBuiltinDefine`.
    fn expand_builtin_define(&self, deftoken: &Token, define: &Define) -> Vec<Token> {
        let mut token = deftoken.clone();
        match define.builtin {
            BUILTIN_LINE => {
                token.string = deftoken.line.to_string();
                token.intvalue = deftoken.line as u32;
                token.floatvalue = deftoken.line as f64;
                token.kind = TT_NUMBER;
                token.subtype = TT_DECIMAL | TT_INTEGER;
            }
            BUILTIN_FILE => {
                // a name, not a string, as in 1.32
                token.string = self.top().filename.clone();
                token.kind = TT_NAME;
                token.subtype = token.string.chars().count() as i32;
            }
            BUILTIN_DATE | BUILTIN_TIME => {
                // C freed the static ctime buffer here; no such problem
                let (date, time) = date_time_now();
                let v = if define.builtin == BUILTIN_DATE { date } else { time };
                token.string = format!("\"{v}\"");
                token.kind = TT_NAME;
                token.subtype = token.string.chars().count() as i32;
            }
            _ => return Vec::new(),
        }
        vec![token]
    }

    /// `PC_ExpandDefine`: the tokens a use of `define` turns into, reading
    /// its arguments if it has parameters. `None` on error.
    fn expand_define(&mut self, deftoken: &Token, define: &Define) -> Option<Vec<Token>> {
        if define.builtin != 0 {
            return Some(self.expand_builtin_define(deftoken, define));
        }
        let parms = if define.parms.is_empty() { Vec::new() } else { self.read_define_parms(define)? };
        let mut list: Vec<Token> = Vec::new();
        let mut i = 0;
        while i < define.tokens.len() {
            let dt = &define.tokens[i];
            let parmnum = if dt.kind == TT_NAME { define.find_parm(&dt.string) } else { None };
            if let Some(p) = parmnum {
                list.extend(parms[p].iter().cloned());
            } else if dt.string == "#" {
                // must be followed by a parameter name
                let next = define.tokens.get(i + 1).and_then(|n| define.find_parm(&n.string));
                match next {
                    Some(p) => {
                        i += 1;
                        list.push(stringize_tokens(&parms[p], dt.line));
                    }
                    None => {
                        self.source_warning("stringizing operator without define parameter");
                    }
                }
            } else {
                list.push(dt.clone());
            }
            i += 1;
        }
        // the merge operator
        let mut i = 0;
        while i < list.len() {
            if i + 2 < list.len() && list[i + 1].string.starts_with("##") {
                let t2 = list[i + 2].clone();
                if !merge_tokens(&mut list[i], &t2) {
                    self.source_error(&format!("can't merge {} with {}", list[i].string, t2.string));
                    return None;
                }
                list.drain(i + 1..i + 3);
                continue;
            }
            i += 1;
        }
        Some(list)
    }

    /// `PC_ExpandDefineIntoSource`: pushes the expansion so it is read
    /// next. False for an empty expansion, which makes the caller fail, as
    /// in 1.32.
    fn expand_define_into_source(&mut self, deftoken: &Token, define: &Define) -> bool {
        match self.expand_define(deftoken, define) {
            Some(list) if !list.is_empty() => {
                self.push_tokens(list);
                true
            }
            _ => false,
        }
    }

    /// `PC_Directive_include`: `#include "file"` (tried as given, then
    /// under the include path) or `#include <file>` (under the include
    /// path). ioq3 bounded the path buffer; Rust strings need no bound.
    fn directive_include(&mut self, loader: &mut dyn FileLoader) -> bool {
        if self.skip > 0 {
            return true;
        }
        let Some(mut token) = self.read_source_token() else {
            self.source_error("#include without file name");
            return false;
        };
        if token.linescrossed > 0 {
            self.source_error("#include without file name");
            return false;
        }
        let mut path = String::new();
        let script;
        if token.kind == TT_STRING {
            strip_double_quotes(&mut token.string);
            let name = convert_path(&token.string);
            match Script::load_file_with(loader, &name) {
                Some(s) => script = Some(s),
                None => {
                    path = format!("{}{}", self.includepath, name);
                    script = Script::load_file_with(loader, &path);
                }
            }
        } else if token.kind == TT_PUNCTUATION && token.string.starts_with('<') {
            path = self.includepath.clone();
            while let Some(t) = self.read_source_token() {
                token = t;
                if token.linescrossed > 0 {
                    self.unread_source_token(token.clone());
                    break;
                }
                if token.kind == TT_PUNCTUATION && token.string.starts_with('>') {
                    break;
                }
                path.push_str(&token.string);
            }
            if !token.string.starts_with('>') {
                self.source_warning("#include missing trailing >");
            }
            if path.is_empty() {
                self.source_error("#include without file name between < >");
                return false;
            }
            path = convert_path(&path);
            script = Script::load_file_with(loader, &path);
        } else {
            self.source_error("#include without file name");
            return false;
        }
        match script {
            Some(s) => {
                self.push_script(s);
                true
            }
            None => {
                self.source_error(&format!("file {path} not found"));
                false
            }
        }
    }

    /// `PC_ReadLine`: the next token if it is on the current line; a `\`
    /// at the end of a line continues onto the next.
    pub fn read_line(&mut self) -> Option<Token> {
        let mut crossline = 0;
        loop {
            let token = self.read_source_token()?;
            if token.linescrossed > crossline {
                self.unread_source_token(token);
                return None;
            }
            crossline = 1;
            if token.string != "\\" {
                return Some(token);
            }
        }
    }

    /// `PC_Directive_undef`.
    fn directive_undef(&mut self) -> bool {
        if self.skip > 0 {
            return true;
        }
        let Some(token) = self.read_line() else {
            self.source_error("undef without name");
            return false;
        };
        if token.kind != TT_NAME {
            let s = token.string.clone();
            self.unread_source_token(token);
            self.source_error(&format!("expected name, found {s}"));
            return false;
        }
        if let Some(d) = self.defines.get(&token.string) {
            if d.flags & DEFINE_FIXED != 0 {
                self.source_warning(&format!("can't undef {}", token.string));
            } else {
                self.defines.remove(&token.string);
            }
        }
        true
    }

    /// `PC_Directive_define`.
    fn directive_define(&mut self, loader: &mut dyn FileLoader) -> bool {
        if self.skip > 0 {
            return true;
        }
        let Some(token) = self.read_line() else {
            self.source_error("#define without name");
            return false;
        };
        if token.kind != TT_NAME {
            let s = token.string.clone();
            self.unread_source_token(token);
            self.source_error(&format!("expected name after #define, found {s}"));
            return false;
        }
        if let Some(d) = self.find_define(&token.string) {
            if d.flags & DEFINE_FIXED != 0 {
                self.source_error(&format!("can't redefine {}", token.string));
                return false;
            }
            self.source_warning(&format!("redefinition of {}", token.string));
            // let #undef read the name again
            self.unread_source_token(token.clone());
            if !self.directive_undef() {
                return false;
            }
        }
        let mut define = Define { name: token.string.clone(), flags: 0, builtin: 0, parms: Vec::new(), tokens: Vec::new() };
        // registered before the body is read, as in C
        self.add_define_entry(Arc::new(define.clone()));
        let result = self.read_define_body(&mut define, loader);
        self.add_define_entry(Arc::new(define));
        result
    }

    /// The parameter list and replacement tokens of a `#define`.
    fn read_define_body(&mut self, define: &mut Define, loader: &mut dyn FileLoader) -> bool {
        let Some(mut token) = self.read_line() else { return true };
        // a ( right after the name starts the parameter list
        if !token.whitespace_before() && token.string == "(" {
            // this goes through full token reading, as in C
            if !self.check_token_string_with(")", loader) {
                loop {
                    let Some(t) = self.read_line() else {
                        self.source_error("expected define parameter");
                        return false;
                    };
                    if t.kind != TT_NAME {
                        self.source_error("invalid define parameter");
                        return false;
                    }
                    if define.find_parm(&t.string).is_some() {
                        self.source_error("two the same define parameters");
                        return false;
                    }
                    let mut p = t;
                    p.clear_whitespace();
                    define.parms.push(p);
                    let Some(t) = self.read_line() else {
                        self.source_error("define parameters not terminated");
                        return false;
                    };
                    if t.string == ")" {
                        break;
                    }
                    if t.string != "," {
                        self.source_error("define not terminated");
                        return false;
                    }
                }
            }
            match self.read_line() {
                Some(t) => token = t,
                None => return true,
            }
        }
        loop {
            if token.kind == TT_NAME && token.string == define.name {
                self.source_error("recursive define (removed recursion)");
            } else {
                let mut t = token;
                t.clear_whitespace();
                define.tokens.push(t);
            }
            match self.read_line() {
                Some(t) => token = t,
                None => break,
            }
        }
        if let (Some(first), Some(last)) = (define.tokens.first(), define.tokens.last())
            && (first.string == "##" || last.string == "##")
        {
            self.source_error("define with misplaced ##");
            return false;
        }
        true
    }

    /// `PC_AddDefine`: adds a define given as the text after `#define`.
    pub fn add_define(&mut self, string: &str) -> bool {
        match define_from_string(string) {
            Some(d) => {
                self.add_define_entry(Arc::new(d));
                true
            }
            None => false,
        }
    }

    /// `PC_AddBuiltinDefines`: `__LINE__`, `__FILE__`, `__DATE__` and
    /// `__TIME__`. The botlib never called this, so loaded sources don't
    /// have them unless a caller asks.
    pub fn add_builtin_defines(&mut self) {
        for (name, builtin) in
            [("__LINE__", BUILTIN_LINE), ("__FILE__", BUILTIN_FILE), ("__DATE__", BUILTIN_DATE), ("__TIME__", BUILTIN_TIME)]
        {
            self.add_define_entry(Arc::new(Define {
                name: name.to_string(),
                flags: DEFINE_FIXED,
                builtin,
                parms: Vec::new(),
                tokens: Vec::new(),
            }));
        }
    }

    /// `PC_AddGlobalDefinesToSource`. Oldest global wins on duplicate
    /// names, as with the C hash chains.
    fn add_global_defines(&mut self) {
        let globals = GLOBAL_DEFINES.with(|g| g.borrow().clone());
        for d in globals.into_iter().rev() {
            self.add_define_entry(d);
        }
    }

    /// `PC_Directive_if_def`: `#ifdef` / `#ifndef`.
    fn directive_if_def(&mut self, kind: i32) -> bool {
        let Some(token) = self.read_line() else {
            self.source_error("#ifdef without name");
            return false;
        };
        if token.kind != TT_NAME {
            let s = token.string.clone();
            self.unread_source_token(token);
            self.source_error(&format!("expected name after #ifdef, found {s}"));
            return false;
        }
        let defined = self.defines.contains_key(&token.string);
        let skip = (kind == INDENT_IFDEF) != defined;
        self.push_indent(kind, skip);
        true
    }

    /// `PC_Directive_else`.
    fn directive_else(&mut self) -> bool {
        let (kind, skip) = self.pop_indent();
        if kind == 0 {
            self.source_error("misplaced #else");
            return false;
        }
        if kind == INDENT_ELSE {
            self.source_error("#else after #else");
            return false;
        }
        self.push_indent(INDENT_ELSE, !skip);
        true
    }

    /// `PC_Directive_endif`.
    fn directive_endif(&mut self) -> bool {
        let (kind, _) = self.pop_indent();
        if kind == 0 {
            self.source_error("misplaced #endif");
            return false;
        }
        true
    }

    /// `PC_EvaluateTokens`: evaluates an expression of numbers,
    /// `defined(name)` and operators, in integer or float mode. Returns
    /// `(intvalue, floatvalue)`, `None` on error.
    fn evaluate_tokens(&self, tokens: &[Token], integer: bool) -> Option<(i32, f64)> {
        let mut values: Vec<(Value, i32)> = Vec::new(); // value, parentheses
        let mut operators: Vec<Operator> = Vec::new();
        let mut parentheses = 0i32;
        let mut lastwasvalue = false;
        let mut negativevalue = false;
        let mut error = false;

        let mut ti = 0;
        while ti < tokens.len() && !error {
            let t = &tokens[ti];
            match t.kind {
                TT_NAME => {
                    if lastwasvalue || negativevalue {
                        self.source_error("syntax error in #if/#elif");
                        error = true;
                    } else if t.string != "defined" {
                        self.source_error(&format!("undefined name {} in #if/#elif", t.string));
                        error = true;
                    } else {
                        ti += 1;
                        let mut brace = false;
                        if tokens.get(ti).is_some_and(|n| n.string == "(") {
                            brace = true;
                            ti += 1;
                        }
                        match tokens.get(ti) {
                            Some(n) if n.kind == TT_NAME => {
                                if values.len() >= MAX_VALUES {
                                    self.source_error("out of value space");
                                    error = true;
                                } else {
                                    let d = self.defines.contains_key(&n.string);
                                    values.push((Value { intvalue: b2i(d), floatvalue: b2f(d) }, parentheses));
                                    if brace {
                                        ti += 1;
                                        if tokens.get(ti).is_none_or(|n| n.string != ")") {
                                            self.source_error("defined without ) in #if/#elif");
                                            error = true;
                                        }
                                    }
                                    lastwasvalue = true;
                                }
                            }
                            _ => {
                                self.source_error("defined without name in #if/#elif");
                                error = true;
                            }
                        }
                    }
                }
                TT_NUMBER => {
                    if lastwasvalue {
                        self.source_error("syntax error in #if/#elif");
                        error = true;
                    } else if values.len() >= MAX_VALUES {
                        self.source_error("out of value space");
                        error = true;
                    } else {
                        let v = if negativevalue {
                            Value { intvalue: (t.intvalue as i32).wrapping_neg(), floatvalue: -t.floatvalue }
                        } else {
                            Value { intvalue: t.intvalue as i32, floatvalue: t.floatvalue }
                        };
                        values.push((v, parentheses));
                        lastwasvalue = true;
                        negativevalue = false;
                    }
                }
                TT_PUNCTUATION => 'punc: {
                    if negativevalue {
                        self.source_error("misplaced minus sign in #if/#elif");
                        error = true;
                        break 'punc;
                    }
                    if t.subtype == P_PARENTHESESOPEN {
                        parentheses += 1;
                        break 'punc;
                    }
                    if t.subtype == P_PARENTHESESCLOSE {
                        parentheses -= 1;
                        if parentheses < 0 {
                            self.source_error("too many ) in #if/#elsif");
                            error = true;
                        }
                        break 'punc;
                    }
                    if !integer
                        && matches!(t.subtype, P_BIN_NOT | P_MOD | P_RSHIFT | P_LSHIFT | P_BIN_AND | P_BIN_OR | P_BIN_XOR)
                    {
                        self.source_error(&format!("illigal operator {} on floating point operands", t.string));
                        error = true;
                        break 'punc;
                    }
                    match t.subtype {
                        P_LOGIC_NOT | P_BIN_NOT => {
                            if lastwasvalue {
                                self.source_error("! or ~ after value in #if/#elif");
                                error = true;
                            }
                        }
                        P_INC | P_DEC => {
                            // reported but not treated as an error, as in C
                            self.source_error("++ or -- used in #if/#elif");
                        }
                        P_SUB if !lastwasvalue => negativevalue = true,
                        P_SUB | P_MUL | P_DIV | P_MOD | P_ADD | P_LOGIC_AND | P_LOGIC_OR | P_LOGIC_GEQ | P_LOGIC_LEQ
                        | P_LOGIC_EQ | P_LOGIC_UNEQ | P_LOGIC_GREATER | P_LOGIC_LESS | P_RSHIFT | P_LSHIFT
                        | P_BIN_AND | P_BIN_OR | P_BIN_XOR | P_COLON | P_QUESTIONMARK => {
                            if !lastwasvalue {
                                self.source_error(&format!("operator {} after operator in #if/#elif", t.string));
                                error = true;
                            }
                        }
                        _ => {
                            self.source_error(&format!("invalid operator {} in #if/#elif", t.string));
                            error = true;
                        }
                    }
                    if !error && !negativevalue {
                        if operators.len() >= MAX_OPERATORS {
                            self.source_error("out of operator space");
                            error = true;
                            break 'punc;
                        }
                        operators.push(Operator {
                            op: t.subtype,
                            priority: operator_priority(t.subtype),
                            parentheses,
                        });
                        lastwasvalue = false;
                    }
                }
                _ => {
                    self.source_error(&format!("unknown {} in #if/#elif", t.string));
                    error = true;
                }
            }
            ti += 1;
        }
        if !error {
            if !lastwasvalue {
                self.source_error("trailing operator in #if/#elif");
                error = true;
            } else if parentheses != 0 {
                self.source_error("too many ( in #if/#elif");
                error = true;
            }
        }

        let mut gotquestmarkvalue = false;
        let mut questmarkintvalue = 0i32;
        let mut questmarkfloatvalue = 0f64;
        while !error && !operators.is_empty() {
            // find the operator to apply first and its left value
            let mut v = 0usize;
            let mut o = 0usize;
            while o + 1 < operators.len() {
                let (cur, next) = (operators[o], operators[o + 1]);
                if cur.parentheses > next.parentheses {
                    break;
                }
                if cur.parentheses == next.parentheses && cur.priority >= next.priority {
                    break;
                }
                if cur.op != P_LOGIC_NOT && cur.op != P_BIN_NOT {
                    v += 1;
                }
                if v >= values.len() {
                    self.source_error("mising values in #if/#elif");
                    error = true;
                    break;
                }
                o += 1;
            }
            if error {
                break;
            }
            let op = operators[o].op;
            let unary = op == P_LOGIC_NOT || op == P_BIN_NOT;
            let Some(&(mut v1, _)) = values.get(v) else {
                self.source_error("mising values in #if/#elif");
                error = true;
                break;
            };
            let v2 = values.get(v + 1).map(|x| x.0);
            if !unary && v2.is_none() {
                self.source_error("mising values in #if/#elif");
                error = true;
                break;
            }
            let v2 = v2.unwrap_or(Value { intvalue: 0, floatvalue: 0.0 });
            match op {
                P_LOGIC_NOT => {
                    v1.intvalue = b2i(v1.intvalue == 0);
                    v1.floatvalue = b2f(v1.floatvalue == 0.0);
                }
                P_BIN_NOT => v1.intvalue = !v1.intvalue,
                P_MUL => {
                    v1.intvalue = v1.intvalue.wrapping_mul(v2.intvalue);
                    v1.floatvalue *= v2.floatvalue;
                }
                P_DIV => {
                    if v2.intvalue == 0 || v2.floatvalue == 0.0 {
                        self.source_error("divide by zero in #if/#elif");
                        error = true;
                    } else {
                        v1.intvalue = v1.intvalue.wrapping_div(v2.intvalue);
                        v1.floatvalue /= v2.floatvalue;
                    }
                }
                P_MOD => {
                    if v2.intvalue == 0 {
                        self.source_error("divide by zero in #if/#elif");
                        error = true;
                    } else {
                        v1.intvalue = v1.intvalue.wrapping_rem(v2.intvalue);
                    }
                }
                P_ADD => {
                    v1.intvalue = v1.intvalue.wrapping_add(v2.intvalue);
                    v1.floatvalue += v2.floatvalue;
                }
                P_SUB => {
                    v1.intvalue = v1.intvalue.wrapping_sub(v2.intvalue);
                    v1.floatvalue -= v2.floatvalue;
                }
                P_LOGIC_AND => {
                    v1.intvalue = b2i(v1.intvalue != 0 && v2.intvalue != 0);
                    v1.floatvalue = b2f(v1.floatvalue != 0.0 && v2.floatvalue != 0.0);
                }
                P_LOGIC_OR => {
                    v1.intvalue = b2i(v1.intvalue != 0 || v2.intvalue != 0);
                    v1.floatvalue = b2f(v1.floatvalue != 0.0 || v2.floatvalue != 0.0);
                }
                P_LOGIC_GEQ => {
                    v1.intvalue = b2i(v1.intvalue >= v2.intvalue);
                    v1.floatvalue = b2f(v1.floatvalue >= v2.floatvalue);
                }
                P_LOGIC_LEQ => {
                    v1.intvalue = b2i(v1.intvalue <= v2.intvalue);
                    v1.floatvalue = b2f(v1.floatvalue <= v2.floatvalue);
                }
                P_LOGIC_EQ => {
                    v1.intvalue = b2i(v1.intvalue == v2.intvalue);
                    v1.floatvalue = b2f(v1.floatvalue == v2.floatvalue);
                }
                P_LOGIC_UNEQ => {
                    v1.intvalue = b2i(v1.intvalue != v2.intvalue);
                    v1.floatvalue = b2f(v1.floatvalue != v2.floatvalue);
                }
                P_LOGIC_GREATER => {
                    v1.intvalue = b2i(v1.intvalue > v2.intvalue);
                    v1.floatvalue = b2f(v1.floatvalue > v2.floatvalue);
                }
                P_LOGIC_LESS => {
                    v1.intvalue = b2i(v1.intvalue < v2.intvalue);
                    v1.floatvalue = b2f(v1.floatvalue < v2.floatvalue);
                }
                P_RSHIFT => v1.intvalue = v1.intvalue.wrapping_shr(v2.intvalue as u32),
                P_LSHIFT => v1.intvalue = v1.intvalue.wrapping_shl(v2.intvalue as u32),
                P_BIN_AND => v1.intvalue &= v2.intvalue,
                P_BIN_OR => v1.intvalue |= v2.intvalue,
                P_BIN_XOR => v1.intvalue ^= v2.intvalue,
                P_COLON => {
                    if !gotquestmarkvalue {
                        self.source_error(": without ? in #if/#elif");
                        error = true;
                    } else {
                        if integer {
                            if questmarkintvalue == 0 {
                                v1.intvalue = v2.intvalue;
                            }
                        } else if questmarkfloatvalue == 0.0 {
                            v1.floatvalue = v2.floatvalue;
                        }
                        gotquestmarkvalue = false;
                    }
                }
                P_QUESTIONMARK => {
                    if gotquestmarkvalue {
                        self.source_error("? after ? in #if/#elif");
                        error = true;
                    } else {
                        questmarkintvalue = v1.intvalue;
                        questmarkfloatvalue = v1.floatvalue;
                        gotquestmarkvalue = true;
                    }
                }
                _ => {}
            }
            if error {
                break;
            }
            values[v].0 = v1;
            if !unary {
                // `?` drops its condition, the others their right operand
                let remove = if op == P_QUESTIONMARK { v } else { v + 1 };
                if remove < values.len() {
                    values.remove(remove);
                }
            }
            operators.remove(o);
        }
        if error {
            return None;
        }
        Some(values.first().map_or((0, 0.0), |v| (v.0.intvalue, v.0.floatvalue)))
    }

    /// Adds a token of an `#if`/`$eval` expression; names other than
    /// `defined` and its argument are expanded as macros. False on error.
    fn collect_eval_token(&mut self, token: Token, defined: &mut bool, list: &mut Vec<Token>) -> bool {
        if token.kind == TT_NAME {
            if *defined {
                *defined = false;
                list.push(token);
            } else if token.string == "defined" {
                *defined = true;
                list.push(token);
            } else {
                let Some(define) = self.find_define(&token.string) else {
                    self.source_error(&format!("can't evaluate {}, not defined", token.string));
                    return false;
                };
                if !self.expand_define_into_source(&token, &define) {
                    return false;
                }
            }
        } else if token.kind == TT_NUMBER || token.kind == TT_PUNCTUATION {
            list.push(token);
        } else {
            self.source_error(&format!("can't evaluate {}", token.string));
            return false;
        }
        true
    }

    /// `PC_Evaluate`: evaluates the rest of the line.
    fn evaluate(&mut self, integer: bool) -> Option<(i32, f64)> {
        let Some(mut token) = self.read_line() else {
            self.source_error("no value after #if/#elif");
            return None;
        };
        let mut list = Vec::new();
        let mut defined = false;
        loop {
            if !self.collect_eval_token(token, &mut defined, &mut list) {
                return None;
            }
            match self.read_line() {
                Some(t) => token = t,
                None => break,
            }
        }
        self.evaluate_tokens(&list, integer)
    }

    /// `PC_DollarEvaluate`: evaluates up to the `)` matching the one after
    /// `$evalint`/`$evalfloat` (which is skipped unchecked, as in C).
    fn dollar_evaluate(&mut self, integer: bool) -> Option<(i32, f64)> {
        if self.read_source_token().is_none() {
            self.source_error("no leading ( after $evalint/$evalfloat");
            return None;
        }
        let Some(mut token) = self.read_source_token() else {
            self.source_error("nothing to evaluate");
            return None;
        };
        let mut indent = 1;
        let mut list = Vec::new();
        let mut defined = false;
        loop {
            if token.kind == TT_NUMBER || token.kind == TT_PUNCTUATION {
                if token.string.starts_with('(') {
                    indent += 1;
                } else if token.string.starts_with(')') {
                    indent -= 1;
                }
                if indent <= 0 {
                    break;
                }
            }
            if !self.collect_eval_token(token, &mut defined, &mut list) {
                return None;
            }
            match self.read_source_token() {
                Some(t) => token = t,
                None => break,
            }
        }
        self.evaluate_tokens(&list, integer)
    }

    /// `PC_Directive_elif`. As in 1.32 the branch is taken whenever the
    /// condition holds, even if an earlier branch was.
    fn directive_elif(&mut self) -> bool {
        let (kind, _) = self.pop_indent();
        if kind == 0 || kind == INDENT_ELSE {
            self.source_error("misplaced #elif");
            return false;
        }
        let Some((value, _)) = self.evaluate(true) else { return false };
        self.push_indent(INDENT_ELIF, value == 0);
        true
    }

    /// `PC_Directive_if`.
    fn directive_if(&mut self) -> bool {
        let Some((value, _)) = self.evaluate(true) else { return false };
        self.push_indent(INDENT_IF, value == 0);
        true
    }

    /// `PC_Directive_line`: not supported.
    fn directive_line(&mut self) -> bool {
        self.source_error("#line directive not supported");
        false
    }

    /// `PC_Directive_error`: prints the next token and fails.
    fn directive_error(&mut self) -> bool {
        let s = self.read_source_token().map(|t| t.string).unwrap_or_default();
        self.source_error(&format!("#error directive: {s}"));
        false
    }

    /// `PC_Directive_pragma`: ignored, with a warning.
    fn directive_pragma(&mut self) -> bool {
        self.source_warning("#pragma directive not supported");
        while self.read_line().is_some() {}
        true
    }

    /// A number token placed at the current position.
    fn result_token(&self, string: String, subtype: i32, intvalue: u32, floatvalue: f64) -> Token {
        Token {
            string,
            kind: TT_NUMBER,
            subtype,
            intvalue,
            floatvalue,
            line: self.top().line,
            linescrossed: 0,
            whitespace: 0,
        }
    }

    /// `UnreadSignToken`: a `-` to read before an evaluated number.
    fn unread_sign_token(&mut self) {
        let token = Token {
            string: "-".to_string(),
            kind: TT_PUNCTUATION,
            subtype: P_SUB,
            line: self.top().line,
            ..Token::default()
        };
        self.unread_source_token(token);
    }

    /// Pushes an integer result as a number token, with a separate `-`
    /// token when negative.
    fn unread_int_result(&mut self, value: i32) {
        let abs = value.unsigned_abs();
        let t = self.result_token(abs.to_string(), TT_INTEGER | TT_LONG | TT_DECIMAL, abs, abs as f64);
        self.unread_source_token(t);
        if value < 0 {
            self.unread_sign_token();
        }
    }

    /// Pushes a float result ("%1.2f" of its magnitude), with a separate
    /// `-` token when negative.
    fn unread_float_result(&mut self, value: f64) {
        let abs = value.abs();
        let t = self.result_token(format!("{abs:.2}"), TT_FLOAT | TT_LONG | TT_DECIMAL, abs as u32, abs);
        self.unread_source_token(t);
        if value < 0.0 {
            self.unread_sign_token();
        }
    }

    /// `PC_Directive_eval`. The C token's values were left uninitialised;
    /// they are set to the magnitude here, like the ioq3 `$evalint` fix.
    fn directive_eval(&mut self) -> bool {
        let Some((value, _)) = self.evaluate(true) else { return false };
        self.unread_int_result(value);
        true
    }

    /// `PC_Directive_evalfloat`. Values set as for `#eval`.
    fn directive_evalfloat(&mut self) -> bool {
        let Some((_, value)) = self.evaluate(false) else { return false };
        self.unread_float_result(value);
        true
    }

    /// `PC_DollarDirective_evalint`. ioq3 fix: the token's values are the
    /// magnitude, since the sign is a separate token.
    fn dollar_directive_evalint(&mut self) -> bool {
        let Some((value, _)) = self.dollar_evaluate(true) else { return false };
        self.unread_int_result(value);
        true
    }

    /// `PC_DollarDirective_evalfloat`. ioq3 fix: as for `$evalint`.
    fn dollar_directive_evalfloat(&mut self) -> bool {
        let Some((_, value)) = self.dollar_evaluate(false) else { return false };
        self.unread_float_result(value);
        true
    }

    /// `PC_ReadDirective`: handles the directive after a `#`.
    fn read_directive(&mut self, loader: &mut dyn FileLoader) -> bool {
        let Some(token) = self.read_source_token() else {
            self.source_error("found # without name");
            return false;
        };
        if token.linescrossed > 0 {
            self.unread_source_token(token);
            self.source_error("found # at end of line");
            return false;
        }
        if token.kind == TT_NAME {
            match token.string.as_str() {
                "if" => return self.directive_if(),
                "ifdef" => return self.directive_if_def(INDENT_IFDEF),
                "ifndef" => return self.directive_if_def(INDENT_IFNDEF),
                "elif" => return self.directive_elif(),
                "else" => return self.directive_else(),
                "endif" => return self.directive_endif(),
                "include" => return self.directive_include(loader),
                "define" => return self.directive_define(loader),
                "undef" => return self.directive_undef(),
                "line" => return self.directive_line(),
                "error" => return self.directive_error(),
                "pragma" => return self.directive_pragma(),
                "eval" => return self.directive_eval(),
                "evalfloat" => return self.directive_evalfloat(),
                _ => {}
            }
        }
        self.source_error(&format!("unknown precompiler directive {}", token.string));
        false
    }

    /// `PC_ReadDollarDirective`: handles the directive after a `$`.
    fn read_dollar_directive(&mut self) -> bool {
        let Some(token) = self.read_source_token() else {
            self.source_error("found $ without name");
            return false;
        };
        if token.linescrossed > 0 {
            self.unread_source_token(token);
            self.source_error("found $ at end of line");
            return false;
        }
        if token.kind == TT_NAME {
            match token.string.as_str() {
                "evalint" => return self.dollar_directive_evalint(),
                "evalfloat" => return self.dollar_directive_evalfloat(),
                _ => {}
            }
        }
        let s = token.string.clone();
        self.unread_source_token(token);
        self.source_error(&format!("unknown precompiler directive {s}"));
        false
    }

    /// `PC_ReadToken`: the next token after preprocessing, or `None` at the
    /// end of the source or on an error (already printed).
    pub fn read_token(&mut self, imp: &mut dyn BotImport) -> Option<Token> {
        self.read_token_with(&mut ImportLoader(imp))
    }

    pub(crate) fn read_token_with(&mut self, loader: &mut dyn FileLoader) -> Option<Token> {
        loop {
            let mut token = self.read_source_token()?;
            // `##` also starts a directive here, as in C
            if token.kind == TT_PUNCTUATION && token.string.starts_with('#') {
                if !self.read_directive(loader) {
                    return None;
                }
                continue;
            }
            if token.kind == TT_PUNCTUATION && token.string.starts_with('$') {
                if !self.read_dollar_directive() {
                    return None;
                }
                continue;
            }
            // join following strings, with their macros expanded
            if token.kind == TT_STRING
                && let Some(newtoken) = self.read_token_with(loader)
            {
                if newtoken.kind == TT_STRING {
                    token.string.pop();
                    if token.string.chars().count() + newtoken.string.chars().count() >= MAX_TOKEN {
                        self.source_error(&format!("string longer than MAX_TOKEN {MAX_TOKEN}"));
                        return None;
                    }
                    token.string.extend(newtoken.string.chars().skip(1));
                } else {
                    self.unread_source_token(newtoken);
                }
            }
            if self.skip > 0 {
                continue;
            }
            if token.kind == TT_NAME
                && let Some(define) = self.find_define(&token.string)
            {
                if !self.expand_define_into_source(&token, &define) {
                    return None;
                }
                continue;
            }
            self.token = token.clone();
            return Some(token);
        }
    }

    /// `PC_ExpectTokenString`.
    pub fn expect_token_string(&mut self, imp: &mut dyn BotImport, string: &str) -> bool {
        let Some(token) = self.read_token(imp) else {
            self.source_error(&format!("couldn't find expected {string}"));
            return false;
        };
        if token.string != string {
            self.source_error(&format!("expected {string}, found {}", token.string));
            return false;
        }
        true
    }

    /// `PC_ExpectTokenType`: a token of type `kind`; numbers must have all
    /// the `subtype` flags and punctuation must be `subtype`.
    pub fn expect_token_type(&mut self, imp: &mut dyn BotImport, kind: i32, subtype: i32) -> Option<Token> {
        let Some(token) = self.read_token(imp) else {
            self.source_error("couldn't read expected token");
            return None;
        };
        if token.kind == TT_PUNCTUATION && token.kind == kind && token.subtype != subtype {
            self.source_error(&format!("found {}", token.string));
            return None;
        }
        if let Some(msg) = token_type_mismatch(&token, kind, subtype, |_| "") {
            self.source_error(&msg);
            return None;
        }
        Some(token)
    }

    /// `PC_ExpectAnyToken`.
    pub fn expect_any_token(&mut self, imp: &mut dyn BotImport) -> Option<Token> {
        let token = self.read_token(imp);
        if token.is_none() {
            self.source_error("couldn't read expected token");
        }
        token
    }

    /// `PC_CheckTokenString`: reads the next token if it is `string`.
    pub fn check_token_string(&mut self, imp: &mut dyn BotImport, string: &str) -> bool {
        self.check_token_string_with(string, &mut ImportLoader(imp))
    }

    fn check_token_string_with(&mut self, string: &str, loader: &mut dyn FileLoader) -> bool {
        let Some(tok) = self.read_token_with(loader) else { return false };
        if tok.string == string {
            return true;
        }
        self.unread_source_token(tok);
        false
    }

    /// `PC_CheckTokenType`: reads the next token if it has type `kind` and
    /// all the `subtype` flags.
    pub fn check_token_type(&mut self, imp: &mut dyn BotImport, kind: i32, subtype: i32) -> Option<Token> {
        let tok = self.read_token(imp)?;
        if tok.kind == kind && (tok.subtype & subtype) == subtype {
            return Some(tok);
        }
        self.unread_source_token(tok);
        None
    }

    /// `PC_SkipUntilString`: reads tokens up to and including `string`.
    pub fn skip_until_string(&mut self, imp: &mut dyn BotImport, string: &str) -> bool {
        while let Some(token) = self.read_token(imp) {
            if token.string == string {
                return true;
            }
        }
        false
    }

    /// `PC_UnreadLastToken`.
    pub fn unread_last_token(&mut self) {
        let t = self.token.clone();
        self.unread_source_token(t);
    }

    /// `PC_UnreadToken`.
    pub fn unread_token(&mut self, token: &Token) {
        self.unread_source_token(token.clone());
    }
}

/// `PC_DefineFromString`: parses `string` as the text after `#define`.
fn define_from_string(string: &str) -> Option<Define> {
    let script = Script::load_memory(string, "*extern");
    let mut src = Source::from_script(script, "*extern");
    let res = src.directive_define(&mut NoFiles);
    if !res {
        return None;
    }
    let define = src.defines.into_values().next()?;
    Some(Arc::try_unwrap(define).unwrap_or_else(|d| (*d).clone()))
}

/// `PC_AddGlobalDefine`: a define (text after `#define`) added to every
/// source loaded afterwards on this thread.
pub fn add_global_define(string: &str) -> bool {
    match define_from_string(string) {
        Some(d) => {
            GLOBAL_DEFINES.with(|g| g.borrow_mut().push(Arc::new(d)));
            true
        }
        None => false,
    }
}

/// `PC_RemoveGlobalDefine`. The C version freed the define but left it
/// linked in the list; here it is unlinked.
pub fn remove_global_define(name: &str) -> bool {
    GLOBAL_DEFINES.with(|g| {
        let mut g = g.borrow_mut();
        match g.iter().rposition(|d| d.name == name) {
            Some(i) => {
                g.remove(i);
                true
            }
            None => false,
        }
    })
}

/// `PC_RemoveAllGlobalDefines`.
pub fn remove_all_global_defines() {
    GLOBAL_DEFINES.with(|g| g.borrow_mut().clear());
}

/// `PC_SetBaseFolder`.
pub fn set_base_folder(path: &str) {
    crate::script::set_base_folder(path);
}

/// `pc_token_t`: the token the game modules read through the
/// `BOTLIB_PC_READ_TOKEN` syscall. Same layout as the C struct.
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct PcToken {
    pub kind: i32,
    pub subtype: i32,
    pub intvalue: i32,
    pub floatvalue: f32,
    /// NUL-terminated Latin-1 text.
    pub string: [u8; MAX_TOKENLEN],
}

// SAFETY: repr(C), i32/f32 fields and a byte array, no padding.
unsafe impl q3_shared::state::Pod for PcToken {}

impl Default for PcToken {
    fn default() -> Self {
        PcToken { kind: 0, subtype: 0, intvalue: 0, floatvalue: 0.0, string: [0; MAX_TOKENLEN] }
    }
}

impl std::fmt::Debug for PcToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PcToken")
            .field("kind", &self.kind)
            .field("subtype", &self.subtype)
            .field("intvalue", &self.intvalue)
            .field("floatvalue", &self.floatvalue)
            .field("string", &self.text())
            .finish()
    }
}

impl PcToken {
    /// Size of the C struct in bytes.
    pub const SIZE: usize = 16 + MAX_TOKENLEN;

    /// Builds the game's view of `token` (as `PC_ReadTokenHandle`):
    /// values narrowed to 32 bits and strings without their quotes.
    pub fn from_token(token: &Token) -> PcToken {
        let mut text = token.string.clone();
        if token.kind == TT_STRING {
            strip_double_quotes(&mut text);
        }
        let mut pc = PcToken {
            kind: token.kind,
            subtype: token.subtype,
            intvalue: token.intvalue as i32,
            floatvalue: token.floatvalue as f32,
            ..PcToken::default()
        };
        latin1::encode_into(&text, &mut pc.string);
        pc
    }

    /// The string as text.
    pub fn text(&self) -> String {
        latin1::decode_cstr(&self.string)
    }

    /// The struct as little-endian bytes, for writing into VM memory.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::SIZE);
        out.extend_from_slice(&self.kind.to_le_bytes());
        out.extend_from_slice(&self.subtype.to_le_bytes());
        out.extend_from_slice(&self.intvalue.to_le_bytes());
        out.extend_from_slice(&self.floatvalue.to_le_bytes());
        out.extend_from_slice(&self.string);
        out
    }
}

/// `sourceFiles`: sources opened by handle for the game modules.
#[derive(Debug, Clone)]
pub struct SourceHandles {
    files: Vec<Option<Source>>,
}

impl Default for SourceHandles {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceHandles {
    pub fn new() -> Self {
        SourceHandles { files: vec![None; MAX_SOURCEFILES] }
    }

    /// `PC_LoadSourceHandle`: opens `filename` (no base folder) and returns
    /// its handle, 0 if the table is full or the file can't be read.
    pub fn load_source(&mut self, imp: &mut dyn BotImport, filename: &str) -> i32 {
        let Some(i) = (1..MAX_SOURCEFILES).find(|&i| self.files[i].is_none()) else { return 0 };
        crate::script::set_base_folder("");
        match Source::load_file(imp, filename) {
            Some(s) => {
                self.files[i] = Some(s);
                i as i32
            }
            None => 0,
        }
    }

    fn get_mut(&mut self, handle: i32) -> Option<&mut Source> {
        if handle < 1 || handle as usize >= MAX_SOURCEFILES {
            return None;
        }
        self.files[handle as usize].as_mut()
    }

    /// The source behind `handle`.
    pub fn get(&self, handle: i32) -> Option<&Source> {
        if handle < 1 || handle as usize >= MAX_SOURCEFILES {
            return None;
        }
        self.files[handle as usize].as_ref()
    }

    /// `PC_FreeSourceHandle`.
    pub fn free_source(&mut self, handle: i32) -> bool {
        if self.get(handle).is_none() {
            return false;
        }
        self.files[handle as usize] = None;
        true
    }

    /// `PC_ReadTokenHandle`: the next token, `None` at the end, on an
    /// error or for a bad handle. (C still filled in the struct on
    /// failure, usually with an empty token: write `PcToken::default()`
    /// to get the same effect.)
    pub fn read_token_handle(&mut self, imp: &mut dyn BotImport, handle: i32) -> Option<PcToken> {
        let source = self.get_mut(handle)?;
        let token = source.read_token(imp)?;
        Some(PcToken::from_token(&token))
    }

    /// `PC_SourceFileAndLine`: the source's file name and the line of the
    /// script being read (which may be an included file).
    pub fn source_file_and_line(&self, handle: i32) -> Option<(String, i32)> {
        let source = self.get(handle)?;
        let line = source.scriptstack.last().map_or(0, |s| s.script.line);
        Some((source.filename.clone(), line))
    }

    /// `PC_CheckOpenSourceHandles`: reports sources still open.
    pub fn check_open_source_handles(&self) {
        for s in self.files.iter().flatten() {
            bot_print!(PRT_ERROR, "file {} still open in precompiler\n", s.top().filename);
        }
    }
}

/// A [`BotImport`] over in-memory files, for tests.
#[cfg(test)]
pub(crate) mod testimport {
    use std::collections::HashMap;

    use q3_shared::math::Vec3;

    use crate::{BotImport, BspTrace};

    pub type Reader = Box<dyn FnMut(&str) -> Option<Vec<u8>>>;

    #[derive(Default)]
    pub struct MemImport {
        pub files: HashMap<String, Vec<u8>>,
        pub written: HashMap<String, Vec<u8>>,
        /// Fallback reader (e.g. a pk3).
        pub reader: Option<Reader>,
    }

    impl MemImport {
        pub fn with(files: &[(&str, &str)]) -> Self {
            MemImport {
                files: files.iter().map(|(n, d)| (n.to_string(), d.as_bytes().to_vec())).collect(),
                ..Default::default()
            }
        }
    }

    impl BotImport for MemImport {
        fn trace(&mut self, _: Vec3, _: Vec3, _: Vec3, _: Vec3, _: i32, _: i32) -> BspTrace {
            BspTrace::default()
        }
        fn entity_trace(&mut self, _: Vec3, _: Vec3, _: Vec3, _: Vec3, _: i32, _: i32) -> BspTrace {
            BspTrace::default()
        }
        fn point_contents(&mut self, _: Vec3) -> i32 {
            0
        }
        fn in_pvs(&mut self, _: Vec3, _: Vec3) -> bool {
            false
        }
        fn bsp_entity_data(&mut self) -> String {
            String::new()
        }
        fn bsp_model_mins_maxs_origin(&mut self, _: i32, _: Vec3) -> (Vec3, Vec3, Vec3) {
            Default::default()
        }
        fn bot_client_command(&mut self, _: i32, _: &str) {}
        fn read_file(&mut self, qpath: &str) -> Option<Vec<u8>> {
            if let Some(d) = self.files.get(qpath) {
                return Some(d.clone());
            }
            self.reader.as_mut().and_then(|r| r(qpath))
        }
        fn write_file(&mut self, qpath: &str, data: &[u8]) -> bool {
            self.written.insert(qpath.to_string(), data.to_vec());
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testimport::MemImport;
    use super::*;
    use crate::script::{P_BRACEOPEN, TT_HEX, TT_LITERAL};

    fn read_all(src: &mut Source, imp: &mut MemImport) -> Vec<Token> {
        std::iter::from_fn(|| src.read_token(imp)).collect()
    }

    fn strings_of(text: &str) -> Vec<String> {
        let mut imp = MemImport::default();
        let mut src = Source::load_memory(text, "test");
        read_all(&mut src, &mut imp).into_iter().map(|t| t.string).collect()
    }

    #[test]
    fn simple_defines() {
        assert_eq!(strings_of("#define A 1\n#define B A + 2\nB A"), ["1", "+", "2", "1"]);
        // redefinition and undef
        assert_eq!(strings_of("#define X 1\n#define X 2\nX\n#undef X\nX"), ["2", "X"]);
        // continuation lines
        assert_eq!(strings_of("#define L a \\\n b\nL c"), ["a", "b", "c"]);
        // a vector define as used by weapons.c
        assert_eq!(strings_of("#define VEC_ORIGIN {0, 0, 0}\nVEC_ORIGIN"), ["{", "0", ",", "0", ",", "0", "}"]);
    }

    #[test]
    fn macros_with_args() {
        assert_eq!(strings_of("#define ADD(a, b) a + b\nADD(1, x)"), ["1", "+", "x"]);
        assert_eq!(strings_of("#define STR(x) #x\nSTR(hello world)"), ["\"helloworld\""]);
        assert_eq!(strings_of("#define CAT(a, b) a ## b\nCAT(foo, bar) CAT(x, 1)"), ["foobar", "x1"]);
        assert_eq!(strings_of("#define F (x) x\nF"), ["(", "x", ")", "x"]);
        // nested parentheses end the argument early, as in 1.32
        assert_eq!(strings_of("#define ID(a) a\nID((b)) c"), ["b", ")", "c"]);
    }

    #[test]
    fn conditionals() {
        let text = "#define A 3\n\
            #if A * 2 == 6 && defined(A)\nyes1\n#else\nno1\n#endif\n\
            #ifdef B\nno2\n#elif (1 << 4) - 0x10\nno3\n#else\nyes2\n#endif\n\
            #ifndef B\nyes3\n#endif\n\
            #if A > 5 ? 0 : 1\nyes4\n#endif\n\
            #if -A < 0 && !defined B\nyes5\n#endif\n\
            #if 7 / 2 == 3 && 7 % 4 == 3 && (5 & 6 | 1) == 5 && ~0 == -1\nyes6\n#endif";
        assert_eq!(strings_of(text), ["yes1", "yes2", "yes3", "yes4", "yes5", "yes6"]);
        // nested skipping
        assert_eq!(strings_of("#if 0\n#if 1\na\n#endif\nb\n#endif\nc"), ["c"]);
    }

    #[test]
    fn eval_directives() {
        let mut imp = MemImport::default();
        let mut src = Source::load_memory("#define A 10\n$evalint(A * 3 - 40) $evalfloat(1.5 * 3) $evalint(7)", "t");
        let t = read_all(&mut src, &mut imp);
        assert_eq!(t.iter().map(|t| t.string.as_str()).collect::<Vec<_>>(), ["-", "10", "4.50", "7"]);
        assert_eq!(t[1].intvalue, 10);
        assert_eq!(t[2].floatvalue, 4.5);
        assert_eq!(t[3].kind, TT_NUMBER);
        assert_eq!(strings_of("#eval 2 + 3\n"), ["5"]);
    }

    #[test]
    fn errors_stop_reading() {
        let mut imp = MemImport::default();
        let mut src = Source::load_memory("a\n#error stop\nb", "t");
        assert_eq!(src.read_token(&mut imp).unwrap().string, "a");
        assert!(src.read_token(&mut imp).is_none());
        assert_eq!(src.num_errors(), 1);
        let mut src = Source::load_memory("#if 1 +\n#endif", "t");
        assert!(src.read_token(&mut imp).is_none());
        assert!(src.num_errors() > 0);
        let mut src = Source::load_memory("#bogus\n", "t");
        assert!(src.read_token(&mut imp).is_none());
        // an empty macro ends the stream, as in 1.32
        assert_eq!(strings_of("#define E\na E b"), ["a"]);
    }

    #[test]
    fn strings_concatenate_through_macros() {
        // (a string right after the define's string on the next line would be
        // joined into the define by the scanner, as in C)
        assert_eq!(strings_of("#define S \"b\"\nx \"a\" S \"c\" y"), ["x", "\"abc\"", "y"]);
        let t = strings_of("'q' 0x1F");
        assert_eq!(t, ["'q'", "0x1F"]);
        let mut imp = MemImport::default();
        let mut src = Source::load_memory("'q' 0x1F", "t");
        let t = read_all(&mut src, &mut imp);
        assert_eq!(t[0].kind, TT_LITERAL);
        assert_eq!(t[1].subtype & TT_HEX, TT_HEX);
        assert_eq!(t[1].intvalue, 31);
    }

    #[test]
    fn includes() {
        set_base_folder("botfiles");
        let mut imp = MemImport::with(&[
            ("botfiles/main.c", "#include \"inc.h\"\nstart X end\n#include <sub/other.h>\nOTHER"),
            ("botfiles/inc.h", "#define X 42 // comment\n"),
            ("botfiles/lib/sub/other.h", "#define OTHER \"o\"\n"),
        ]);
        let mut src = Source::load_file(&mut imp, "main.c").unwrap();
        src.set_include_path("lib");
        let t = read_all(&mut src, &mut imp);
        assert_eq!(t.iter().map(|t| t.string.as_str()).collect::<Vec<_>>(), ["start", "42", "end", "\"o\""]);
        assert_eq!(src.num_errors(), 0);

        // missing and recursive includes
        let mut imp = MemImport::with(&[("botfiles/r.c", "#include \"r.c\"\nx"), ("botfiles/m.c", "#include \"nope.h\"")]);
        let mut src = Source::load_file(&mut imp, "r.c").unwrap();
        assert_eq!(src.read_token(&mut imp).unwrap().string, "x");
        assert_eq!(src.num_errors(), 1);
        let mut src = Source::load_file(&mut imp, "m.c").unwrap();
        assert!(src.read_token(&mut imp).is_none());
        assert!(Source::load_file(&mut imp, "missing.c").is_none());
        set_base_folder("");
    }

    #[test]
    fn builtins_and_globals() {
        let mut imp = MemImport::default();
        let mut src = Source::load_memory("\n__LINE__ __FILE__", "file.c");
        src.add_builtin_defines();
        let t = read_all(&mut src, &mut imp);
        assert_eq!(t[0].string, "2");
        assert_eq!(t[0].intvalue, 2);
        assert_eq!(t[1].string, "file.c");
        let mut src = Source::load_memory("__DATE__ __TIME__", "file.c");
        src.add_builtin_defines();
        let t = read_all(&mut src, &mut imp);
        assert_eq!(t[0].string.len(), 13);
        assert_eq!(t[1].string.len(), 10);

        assert!(add_global_define("GLOBAL 7"));
        assert!(add_global_define("SQ(x) x*x"));
        assert_eq!(strings_of("GLOBAL SQ(3)"), ["7", "3", "*", "3"]);
        assert!(remove_global_define("GLOBAL"));
        assert!(!remove_global_define("GLOBAL"));
        assert_eq!(strings_of("GLOBAL"), ["GLOBAL"]);
        remove_all_global_defines();
        assert_eq!(strings_of("SQ"), ["SQ"]);
        let mut src = Source::load_memory("Z", "t");
        assert!(src.add_define("Z 9"));
        assert_eq!(read_all(&mut src, &mut imp)[0].string, "9");
    }

    #[test]
    fn source_api() {
        let mut imp = MemImport::default();
        let mut src = Source::load_memory("{ name \"x\" 5 } tail", "t");
        assert!(src.check_token_type(&mut imp, TT_NAME, 0).is_none());
        assert!(src.expect_token_type(&mut imp, TT_PUNCTUATION, P_BRACEOPEN).is_some());
        assert!(!src.check_token_string(&mut imp, "}"));
        assert_eq!(src.expect_any_token(&mut imp).unwrap().string, "name");
        src.unread_last_token();
        assert!(src.expect_token_string(&mut imp, "name"));
        assert!(src.expect_token_type(&mut imp, TT_STRING, 0).is_some());
        assert!(src.expect_token_type(&mut imp, TT_NUMBER, TT_INTEGER).is_some());
        assert!(src.skip_until_string(&mut imp, "}"));
        assert_eq!(src.read_token(&mut imp).unwrap().string, "tail");
        assert!(src.read_token(&mut imp).is_none());
        assert_eq!(src.num_errors(), 0);
    }

    #[test]
    fn handles_and_pc_token() {
        let mut imp = MemImport::with(&[("ui/menus.txt", "#define W 640\n{ \"text\" W 1.5 }")]);
        let mut h = SourceHandles::new();
        let n = h.load_source(&mut imp, "ui/menus.txt");
        assert_eq!(n, 1);
        assert_eq!(h.load_source(&mut imp, "missing"), 0);
        let mut got = Vec::new();
        while let Some(t) = h.read_token_handle(&mut imp, n) {
            got.push(t);
        }
        assert_eq!(got.len(), 5);
        assert_eq!(got[1].text(), "text");
        assert_eq!(got[1].kind, TT_STRING);
        assert_eq!((got[2].intvalue, got[2].text().as_str()), (640, "640"));
        assert_eq!(got[3].floatvalue, 1.5);
        let (f, line) = h.source_file_and_line(n).unwrap();
        assert_eq!((f.as_str(), line), ("ui/menus.txt", 2));
        let bytes = got[2].to_bytes();
        assert_eq!(bytes.len(), PcToken::SIZE);
        assert_eq!(std::mem::size_of::<PcToken>(), PcToken::SIZE);
        assert_eq!(&bytes[0..4], &TT_NUMBER.to_le_bytes());
        assert_eq!(&bytes[8..12], &640i32.to_le_bytes());
        assert_eq!(&bytes[16..20], b"640\0");
        assert!(h.free_source(n));
        assert!(!h.free_source(n));
        assert!(h.read_token_handle(&mut imp, n).is_none());
        assert!(h.read_token_handle(&mut imp, 99).is_none());
    }

    #[test]
    fn convert_paths() {
        assert_eq!(convert_path("a//b\\\\c\\d"), "a/b/c/d");
    }

    /// Reads every retail botfile that the botlib loads through the
    /// preprocessor, straight from pak0.pk3.
    #[test]
    fn retail_botfiles() {
        let pak = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build/baseq3/pak0.pk3");
        let Ok(zip) = q3_common::fs::pk3::ZipArchive::open(&pak) else { return };
        let zip = std::rc::Rc::new(zip);
        let z = zip.clone();
        let mut imp = MemImport {
            reader: Some(Box::new(move |name: &str| z.find(name).and_then(|e| z.read(e).ok()))),
            ..Default::default()
        };

        let mut names: Vec<String> = zip
            .entries()
            .iter()
            .map(|e| e.name.clone())
            .filter(|n| n.starts_with("botfiles/") && n.ends_with(".c"))
            // only included by bots/*_i.c and bots/*_w.c, which define
            // their constants first
            .filter(|n| !n.starts_with("botfiles/fw_"))
            .collect();
        names.sort();
        assert!(names.iter().any(|n| n == "botfiles/weapons.c"));
        set_base_folder("botfiles");
        for name in &names {
            let rel = name.strip_prefix("botfiles/").unwrap();
            let mut src = Source::load_file(&mut imp, rel).unwrap();
            let mut count = 0;
            while src.read_token(&mut imp).is_some() {
                count += 1;
            }
            assert_eq!(src.num_errors(), 0, "{name}");
            assert!(src.tokens.is_empty() && src.scriptstack.len() == 1 && src.top().end_of_script(), "{name}");
            assert!(count > 0, "{name}");
        }

        // weapons.c: defines from inv.h resolve to numbers
        let mut src = Source::load_file(&mut imp, "weapons.c").unwrap();
        let mut toks = Vec::new();
        while let Some(t) = src.read_token(&mut imp) {
            toks.push(t);
        }
        let s: Vec<&str> = toks.iter().map(|t| t.string.as_str()).collect();
        let i = s.iter().position(|&x| x == "\"Gauntlet\"").unwrap();
        assert_eq!(&s[i + 1..i + 3], ["number", "1"]);
        assert!(!s.iter().any(|x| x.starts_with("WEAPONINDEX_") || x.starts_with("INVENTORY_")));
        set_base_folder("");
    }
}
