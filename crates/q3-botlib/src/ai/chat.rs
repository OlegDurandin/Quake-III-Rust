//! Bot chat AI: console message queues, match templates, synonyms, random
//! strings, initial chats and reply chats.
//!
//! Port of `code/botlib/be_ai_chat.c`. The C linked lists and two-pass
//! hunk allocations become `Vec`s owned by [`ChatState`]; list order is
//! kept identical to C (the C loaders prepend, so do we), because the
//! random message choice walks the lists in that order.
//!
//! Chat text is handled as bytes (the C strings), and converted to Rust
//! strings only at the API edges. Message buffers keep the C limit of
//! `MAX_MESSAGE_SIZE - 1` bytes.
//!
//! Randomness: C uses `random()` (`rand() & 0x7fff` scaled to `[0, 1]`).
//! [`ChatState`] carries its own small deterministic generator (the MSVC
//! `rand()` LCG, seed 0 by default) so chat choices are reproducible.

use crate::precomp::{self, Source};
use crate::script::{strip_double_quotes, Token, TT_INTEGER, TT_NAME, TT_NUMBER, TT_PUNCTUATION, TT_STRING};
use crate::{BotImport, Botlib, BLERR_CANNOTLOADICHAT, BLERR_NOERROR, MAX_CLIENTS};
use crate::{PRT_ERROR, PRT_FATAL, PRT_MESSAGE, PRT_WARNING};

/// `MAX_MESSAGE_SIZE`.
pub const MAX_MESSAGE_SIZE: usize = 256;
/// `MAX_CHATTYPE_NAME`.
pub const MAX_CHATTYPE_NAME: usize = 32;
/// `MAX_MATCHVARIABLES`.
pub const MAX_MATCHVARIABLES: usize = 8;

/// `CHAT_GENDERLESS`.
pub const CHAT_GENDERLESS: i32 = 0;
/// `CHAT_GENDERFEMALE`.
pub const CHAT_GENDERFEMALE: i32 = 1;
/// `CHAT_GENDERMALE`.
pub const CHAT_GENDERMALE: i32 = 2;

/// `CHAT_ALL`.
pub const CHAT_ALL: i32 = 0;
/// `CHAT_TEAM`.
pub const CHAT_TEAM: i32 = 1;
/// `CHAT_TELL`.
pub const CHAT_TELL: i32 = 2;

/// `BOTFILESBASEFOLDER`.
const BOTFILESBASEFOLDER: &str = "botfiles";

/// Marks variables (`\x01v0\x01`) and random strings (`\x01rname\x01`)
/// inside stored chat messages.
const ESCAPE_CHAR: u8 = 0x01;

// reply chat key flags (`RCKFL_*`)
const RCKFL_AND: i32 = 1;
const RCKFL_NOT: i32 = 2;
const RCKFL_NAME: i32 = 4;
const RCKFL_STRING: i32 = 8;
const RCKFL_VARIABLES: i32 = 16;
const RCKFL_BOTNAMES: i32 = 32;
const RCKFL_GENDERFEMALE: i32 = 64;
const RCKFL_GENDERMALE: i32 = 128;
const RCKFL_GENDERLESS: i32 = 256;

/// `CHATMESSAGE_RECENTTIME`: seconds a used chat message is avoided.
const CHATMESSAGE_RECENTTIME: f32 = 20.0;

/// `bot_matchvariable_t`. The C `char offset` is a signed byte, so
/// offsets past 127 wrap negative and read as "variable not set", as in
/// retail; the game reads `offset` directly, so the layout is kept.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MatchVariable {
    pub offset: i8,
    /// The C struct's alignment padding, made explicit.
    pub pad: [u8; 3],
    pub length: i32,
}

/// `bot_match_t`: a message matched against a template, as the game sees
/// it (328 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotMatch {
    pub string: [u8; MAX_MESSAGE_SIZE],
    pub kind: i32,
    pub subtype: i32,
    pub variables: [MatchVariable; MAX_MATCHVARIABLES],
}

impl Default for BotMatch {
    fn default() -> Self {
        BotMatch {
            string: [0; MAX_MESSAGE_SIZE],
            kind: 0,
            subtype: 0,
            variables: [MatchVariable::default(); MAX_MATCHVARIABLES],
        }
    }
}

// SAFETY: repr(C) aggregate of integers with explicit padding, valid for
// any bit pattern.
unsafe impl q3_shared::state::Pod for BotMatch {}

impl BotMatch {
    /// The matched string, up to its terminator.
    pub fn text(&self) -> &[u8] {
        cstr(&self.string)
    }

    /// Replaces the string, truncated to `MAX_MESSAGE_SIZE - 1` bytes
    /// (`Q_strncpyz`).
    fn set_text(&mut self, s: &[u8]) {
        let n = s.len().min(MAX_MESSAGE_SIZE - 1);
        self.string = [0; MAX_MESSAGE_SIZE];
        self.string[..n].copy_from_slice(&s[..n]);
    }

    /// Bytes of variable `v`, clamped to the string.
    fn variable_bytes(&self, v: usize) -> Option<&[u8]> {
        let var = self.variables[v];
        if var.offset < 0 {
            return None;
        }
        let text = self.text();
        let start = (var.offset as usize).min(text.len());
        let end = start.saturating_add(var.length.max(0) as usize).min(text.len());
        Some(&text[start..end])
    }

    /// Appends the caller's variables after the current string, as
    /// `BotInitialChat` / `BotReplyChat` do. Own fix: C `strcat`s them
    /// into the 256-byte buffer without a bound; here they are cut off at
    /// the buffer end.
    fn append_variables(&mut self, vars: &[Option<&str>]) {
        let mut len = self.text().len();
        for (i, var) in vars.iter().take(MAX_MATCHVARIABLES).enumerate() {
            let Some(var) = var else { continue };
            let b = var.as_bytes();
            let n = b.len().min(MAX_MESSAGE_SIZE - 1 - len);
            self.string[len..len + n].copy_from_slice(&b[..n]);
            // same wrap-around as the C `char` assignment
            self.variables[i].offset = len as i8;
            self.variables[i].length = n as i32;
            len += n;
        }
    }
}

/// `bot_consolemessage_t` as copied to the game (276 bytes in the 32-bit
/// VM layout). The list pointers are not used by the game; they are
/// 32-bit placeholders here and always 0.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BotConsoleMessage {
    pub handle: i32,
    pub time: f32,
    pub kind: i32,
    pub message: [u8; MAX_MESSAGE_SIZE],
    pub prev: i32,
    pub next: i32,
}

impl Default for BotConsoleMessage {
    fn default() -> Self {
        BotConsoleMessage { handle: 0, time: 0.0, kind: 0, message: [0; MAX_MESSAGE_SIZE], prev: 0, next: 0 }
    }
}

// SAFETY: repr(C) aggregate of i32/f32/u8 without padding, valid for any
// bit pattern.
unsafe impl q3_shared::state::Pod for BotConsoleMessage {}

impl BotConsoleMessage {
    /// The message text, up to its terminator.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(cstr(&self.message)).into_owned()
    }
}

/// `bot_chatmessage_t`.
#[derive(Debug, Clone)]
struct ChatMessage {
    message: Vec<u8>,
    /// Last time used (`AAS_Time` based).
    time: f32,
}

/// `bot_chattype_t`.
#[derive(Debug, Clone, Default)]
struct ChatType {
    name: String,
    messages: Vec<ChatMessage>,
}

/// `bot_chat_t`: the initial chats of one bot.
#[derive(Debug, Clone, Default)]
struct Chat {
    types: Vec<ChatType>,
}

/// `bot_randomlist_t`.
#[derive(Debug, Clone)]
struct RandomList {
    name: Vec<u8>,
    strings: Vec<Vec<u8>>,
}

/// `bot_synonym_t`.
#[derive(Debug, Clone)]
struct Synonym {
    string: Vec<u8>,
    weight: f32,
}

/// `bot_synonymlist_t`. The first synonym is the canonical one.
#[derive(Debug, Clone)]
struct SynonymList {
    context: u32,
    totalweight: f32,
    synonyms: Vec<Synonym>,
}

/// `bot_matchpiece_t`.
#[derive(Debug, Clone)]
enum MatchPiece {
    /// `MT_VARIABLE`.
    Variable(usize),
    /// `MT_STRING`: alternatives.
    Strings(Vec<Vec<u8>>),
}

/// `bot_matchtemplate_t`.
#[derive(Debug, Clone)]
struct MatchTemplate {
    context: u32,
    kind: i32,
    subtype: i32,
    pieces: Vec<MatchPiece>,
}

/// `bot_replychatkey_t`.
#[derive(Debug, Clone, Default)]
struct ReplyChatKey {
    flags: i32,
    string: Vec<u8>,
    pieces: Vec<MatchPiece>,
}

/// `bot_replychat_t`.
#[derive(Debug, Clone, Default)]
struct ReplyChat {
    keys: Vec<ReplyChatKey>,
    priority: f32,
    messages: Vec<ChatMessage>,
}

/// A queued console message (the C heap node).
#[derive(Debug, Clone)]
struct ConsoleMessage {
    handle: i32,
    time: f32,
    kind: i32,
    message: Vec<u8>,
}

/// `bot_chatstate_t`.
#[derive(Debug, Clone, Default)]
struct BotChatState {
    gender: i32,
    client: i32,
    name: Vec<u8>,
    chatmessage: Vec<u8>,
    /// Last console message handle handed out.
    handle: i32,
    /// Oldest first.
    messages: Vec<ConsoleMessage>,
    /// Index into [`ChatState::chats`].
    chat: Option<usize>,
}

/// `bot_ichatdata_t`: a loaded chat kept for reuse.
#[derive(Debug, Clone)]
struct IChatData {
    chat: usize,
    filename: String,
    chatname: String,
}

/// All chat AI state: the C globals of `be_ai_chat.c`.
#[derive(Default)]
pub struct ChatState {
    /// `botchatstates`, indexed by handle (1..=MAX_CLIENTS).
    states: Vec<Option<Box<BotChatState>>>,
    /// `ichatdata`.
    ichat: Vec<Option<IChatData>>,
    /// Loaded initial chats; chat states and the cache refer to them by
    /// index. A cached chat is shared by all bots using it (so are the
    /// "recently used" times, as in C).
    chats: Vec<Option<Chat>>,
    /// Free slots of the console message heap (`max_messages`, shared by
    /// all chat states; 0 until setup, like the missing C heap).
    free_console_messages: usize,
    matchtemplates: Vec<MatchTemplate>,
    synonyms: Vec<SynonymList>,
    randomstrings: Vec<RandomList>,
    replychats: Vec<ReplyChat>,
    /// State of the `rand()` replacement.
    seed: u32,
}

/// The bytes of a NUL-terminated buffer before the terminator.
fn cstr(b: &[u8]) -> &[u8] {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    &b[..n]
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Truncates `s` to at most `n` bytes on a char boundary.
fn truncate_str(s: &mut String, n: usize) {
    if s.len() > n {
        let mut i = n;
        while !s.is_char_boundary(i) {
            i -= 1;
        }
        s.truncate(i);
    }
}

/// `IsWhiteSpace`: everything outside a small set of printable characters
/// counts as white space.
fn is_white_space(c: u8) -> bool {
    !(c.is_ascii_alphanumeric()
        || matches!(c, b'(' | b')' | b'?' | b':' | b'\'' | b'/' | b',' | b'.' | b'[' | b']' | b'-' | b'_' | b'+' | b'='))
}

/// `BotRemoveTildes`.
fn remove_tildes(message: &mut Vec<u8>) {
    message.retain(|&c| c != b'~');
}

/// `UnifyWhiteSpaces` on bytes. Emulates the C buffer exactly, including
/// its quirk of not rewinding the scan pointer after a `memmove`, which
/// sometimes leaves a run of white space uncollapsed; the result is what
/// retail produces.
fn unify_white_spaces_bytes(s: &mut Vec<u8>) {
    let mut b = std::mem::take(s);
    b.push(0);
    let strlen = |b: &[u8], p: usize| b[p..].iter().position(|&c| c == 0).unwrap_or(b.len() - p);
    let mut ptr = 0;
    let mut old = 0;
    while b[ptr] != 0 {
        while b[ptr] != 0 && is_white_space(b[ptr]) {
            ptr += 1;
        }
        if ptr > old {
            // one space between words, none at either end
            if old > 0 && b[ptr] != 0 {
                b[old] = b' ';
                old += 1;
            }
            if ptr > old {
                let n = strlen(&b, ptr) + 1;
                b.copy_within(ptr..ptr + n, old);
            }
        }
        while b[ptr] != 0 && !is_white_space(b[ptr]) {
            ptr += 1;
        }
        old = ptr;
    }
    let n = strlen(&b, 0);
    b.truncate(n);
    *s = b;
}

/// `StringContains` on bytes: index of `str2` in `str1`, or -1.
fn string_contains_bytes(str1: &[u8], str2: &[u8], casesensitive: bool) -> i32 {
    let len = str1.len() as isize - str2.len() as isize;
    let mut i = 0isize;
    while i <= len {
        let s = &str1[i as usize..];
        let eq = if casesensitive {
            s[..str2.len()] == *str2
        } else {
            s[..str2.len()].eq_ignore_ascii_case(str2)
        };
        if eq {
            return i as i32;
        }
        i += 1;
    }
    -1
}

fn is_word_end(c: u8) -> bool {
    matches!(c, 0 | b' ' | b'.' | b',' | b'!')
}

/// `StringContainsWord`: offset in `str1` where `str2` occurs as a whole
/// word (case insensitive here, as all callers ask).
fn string_contains_word(str1: &[u8], str2: &[u8], casesensitive: bool) -> Option<usize> {
    let at = |i: usize| str1.get(i).copied().unwrap_or(0);
    let len = str1.len() as isize - str2.len() as isize;
    let mut p = 0usize;
    let mut i = 0isize;
    while i <= len {
        if i != 0 {
            // move to the start of the next word
            while at(p) != 0 && !is_word_end(at(p)) {
                p += 1;
            }
            if at(p) == 0 {
                break;
            }
            p += 1;
        }
        let mut j = 0;
        while j < str2.len() {
            let (a, b) = (at(p + j), str2[j]);
            let same = if casesensitive { a == b } else { a.eq_ignore_ascii_case(&b) };
            if !same {
                break;
            }
            j += 1;
        }
        if j == str2.len() && is_word_end(at(p + j)) {
            return Some(p);
        }
        i += 1;
        p += 1;
    }
    None
}

/// `StringReplaceWords`: replaces whole-word occurrences of `synonym` by
/// `replacement`, except where the occurrence is already inside an
/// occurrence of the replacement (abbreviations).
fn string_replace_words(string: &mut Vec<u8>, synonym: &[u8], replacement: &[u8]) {
    let mut found = string_contains_word(string, synonym, false);
    while let Some(pos) = found {
        let mut rep = string_contains_word(string, replacement, false);
        while let Some(r) = rep {
            if r <= pos && pos < r + replacement.len() {
                break;
            }
            let from = (r + 1).min(string.len());
            rep = string_contains_word(&string[from..], replacement, false).map(|o| o + from);
        }
        if rep.is_none() {
            string.splice(pos..pos + synonym.len(), replacement.iter().copied());
        }
        let from = (pos + replacement.len()).min(string.len());
        found = string_contains_word(&string[from..], synonym, false).map(|o| o + from);
    }
}

/// `StringsMatch`: matches `pieces` against `m.string`, filling in the
/// variable offsets and lengths.
fn strings_match(pieces: &[MatchPiece], m: &mut BotMatch) -> bool {
    let text = m.text().to_vec();
    let mut lastvariable: Option<usize> = None;
    let mut sp = 0usize;
    for piece in pieces {
        match piece {
            MatchPiece::Strings(list) => {
                let mut newsp = None;
                for ms in list {
                    if ms.is_empty() {
                        // an empty alternative matches right here
                        newsp = Some((sp, 0));
                        break;
                    }
                    let index = string_contains_bytes(&text[sp..], ms, false);
                    if index >= 0 {
                        let n = sp + index as usize;
                        if let Some(v) = lastvariable.take() {
                            m.variables[v].length = n as i32 - i32::from(m.variables[v].offset);
                            newsp = Some((n, ms.len()));
                            break;
                        } else if index == 0 {
                            newsp = Some((n, ms.len()));
                            break;
                        }
                    }
                }
                let Some((n, l)) = newsp else { return false };
                sp = n + l;
            }
            MatchPiece::Variable(v) => {
                m.variables[*v].offset = sp as i8;
                lastvariable = Some(*v);
            }
        }
    }
    if lastvariable.is_some() || sp >= text.len() {
        if let Some(v) = lastvariable {
            let off = m.variables[v].offset;
            // own fix: C indexes with the (possibly wrapped negative)
            // offset here; a negative one gets length 0
            m.variables[v].length = if off >= 0 { text.len().saturating_sub(off as usize) as i32 } else { 0 };
        }
        return true;
    }
    false
}

/// `BotLoadChatMessage`: one message (strings, variable numbers and
/// random string names separated by `,`, ending in `;`) in the escaped
/// storage form.
fn load_chat_message(source: &mut Source, imp: &mut dyn BotImport) -> Option<Vec<u8>> {
    let mut msg = Vec::new();
    loop {
        let mut token = source.expect_any_token(imp)?;
        if token.kind == TT_STRING {
            strip_double_quotes(&mut token.string);
            if msg.len() + token.string.len() + 1 > MAX_MESSAGE_SIZE {
                source.source_error("chat message too long");
                return None;
            }
            msg.extend_from_slice(token.string.as_bytes());
        } else if token.kind == TT_NUMBER && token.subtype & TT_INTEGER != 0 {
            if msg.len() + 7 > MAX_MESSAGE_SIZE {
                source.source_error("chat message too long");
                return None;
            }
            msg.push(ESCAPE_CHAR);
            msg.extend_from_slice(format!("v{}", token.intvalue).as_bytes());
            msg.push(ESCAPE_CHAR);
        } else if token.kind == TT_NAME {
            // own fix: C assumes 7 bytes for any name and so could
            // overflow its buffer with long random names
            let need = (token.string.len() + 4).max(7);
            if msg.len() + need > MAX_MESSAGE_SIZE {
                source.source_error("chat message too long");
                return None;
            }
            msg.push(ESCAPE_CHAR);
            msg.push(b'r');
            msg.extend_from_slice(token.string.as_bytes());
            msg.push(ESCAPE_CHAR);
        } else {
            source.source_error(&format!("unknown message component {}", token.string));
            return None;
        }
        if source.check_token_string(imp, ";") {
            break;
        }
        if !source.expect_token_string(imp, ",") {
            return None;
        }
    }
    Some(msg)
}

/// Opens a file from the bot files folder, with the C error message.
fn open_botfile(imp: &mut dyn BotImport, filename: &str) -> Option<Source> {
    precomp::set_base_folder(BOTFILESBASEFOLDER);
    let source = Source::load_file(imp, filename);
    if source.is_none() {
        // ioq3 fix: spelling of the message
        bot_print!(PRT_ERROR, "couldn't load {}\n", filename);
    }
    source
}

/// `BotLoadSynonyms`: context blocks (`NUMBER { ... }`, nestable, the
/// contexts OR together) of synonym lists `[("a", w), ("b", w), ...]`.
fn load_synonyms(imp: &mut dyn BotImport, filename: &str) -> Option<Vec<SynonymList>> {
    let mut source = open_botfile(imp, filename)?;
    let mut context = 0u32;
    let mut contextstack = [0u32; 32];
    let mut contextlevel = 0usize;
    let mut list = Vec::new();
    while let Some(token) = source.read_token(imp) {
        if token.kind == TT_NUMBER {
            context |= token.intvalue;
            contextstack[contextlevel] = token.intvalue;
            contextlevel += 1;
            if contextlevel >= 32 {
                source.source_error("more than 32 context levels");
                return None;
            }
            if !source.expect_token_string(imp, "{") {
                return None;
            }
        } else if token.kind == TT_PUNCTUATION {
            if token.string == "}" {
                if contextlevel == 0 {
                    source.source_error("too many }");
                    return None;
                }
                contextlevel -= 1;
                context &= !contextstack[contextlevel];
            } else if token.string == "[" {
                let mut syn = SynonymList { context, totalweight: 0.0, synonyms: Vec::new() };
                loop {
                    if !source.expect_token_string(imp, "(") {
                        return None;
                    }
                    let mut tok = source.expect_token_type(imp, TT_STRING, 0)?;
                    strip_double_quotes(&mut tok.string);
                    if tok.string.is_empty() {
                        source.source_error("empty string");
                        return None;
                    }
                    if !source.expect_token_string(imp, ",") {
                        return None;
                    }
                    let num = source.expect_token_type(imp, TT_NUMBER, 0)?;
                    if !source.expect_token_string(imp, ")") {
                        return None;
                    }
                    let weight = num.floatvalue as f32;
                    syn.totalweight += weight;
                    syn.synonyms.push(Synonym { string: tok.string.into_bytes(), weight });
                    if source.check_token_string(imp, "]") {
                        break;
                    }
                    if !source.expect_token_string(imp, ",") {
                        return None;
                    }
                }
                if syn.synonyms.len() < 2 {
                    source.source_error("synonym must have at least two entries");
                    return None;
                }
                list.push(syn);
            } else {
                source.source_error(&format!("unexpected {}", token.string));
                return None;
            }
        }
    }
    if contextlevel > 0 {
        // C reports this through the already freed source
        source.source_error("missing }");
        return None;
    }
    bot_print!(PRT_MESSAGE, "loaded {}\n", filename);
    Some(list)
}

/// `BotLoadRandomStrings`: `name = { message; message; ... }` entries.
fn load_random_strings(imp: &mut dyn BotImport, filename: &str) -> Option<Vec<RandomList>> {
    let mut source = open_botfile(imp, filename)?;
    let mut list = Vec::new();
    while let Some(token) = source.read_token(imp) {
        if token.kind != TT_NAME {
            source.source_error(&format!("unknown random {}", token.string));
            return None;
        }
        let mut random = RandomList { name: token.string.into_bytes(), strings: Vec::new() };
        if !source.expect_token_string(imp, "=") || !source.expect_token_string(imp, "{") {
            return None;
        }
        while !source.check_token_string(imp, "}") {
            let msg = load_chat_message(&mut source, imp)?;
            random.strings.insert(0, msg);
        }
        list.push(random);
    }
    bot_print!(PRT_MESSAGE, "loaded {}\n", filename);
    Some(list)
}

/// `BotLoadMatchPieces`: a comma separated template of strings (with `|`
/// alternatives) and variable numbers, up to `endtoken`. `None` on error
/// or when empty.
fn load_match_pieces(source: &mut Source, imp: &mut dyn BotImport, endtoken: &str) -> Option<Vec<MatchPiece>> {
    let mut pieces = Vec::new();
    let mut lastwasvariable = false;
    while let Some(mut token) = source.read_token(imp) {
        if token.kind == TT_NUMBER && token.subtype & TT_INTEGER != 0 {
            // ioq3: the value is unsigned, so only the upper bound counts
            if token.intvalue as usize >= MAX_MATCHVARIABLES {
                source.source_error(&format!("can't have more than {MAX_MATCHVARIABLES} match variables"));
                return None;
            }
            if lastwasvariable {
                source.source_error("not allowed to have adjacent variables");
                return None;
            }
            lastwasvariable = true;
            pieces.push(MatchPiece::Variable(token.intvalue as usize));
        } else if token.kind == TT_STRING {
            let mut strings = Vec::new();
            let mut emptystring = false;
            loop {
                if !strings.is_empty() {
                    token = source.expect_token_type(imp, TT_STRING, 0)?;
                }
                strip_double_quotes(&mut token.string);
                if token.string.is_empty() {
                    emptystring = true;
                }
                strings.push(std::mem::take(&mut token.string).into_bytes());
                if !source.check_token_string(imp, "|") {
                    break;
                }
            }
            // an optional (possibly empty) string can't separate variables
            if !emptystring {
                lastwasvariable = false;
            }
            pieces.push(MatchPiece::Strings(strings));
        } else {
            source.source_error(&format!("invalid token {}", token.string));
            return None;
        }
        if source.check_token_string(imp, endtoken) {
            break;
        }
        if !source.expect_token_string(imp, ",") {
            return None;
        }
    }
    if pieces.is_empty() {
        None
    } else {
        Some(pieces)
    }
}

/// `BotLoadMatchTemplates`: `CONTEXT { template = (type, subtype); ... }`.
fn load_match_templates(imp: &mut dyn BotImport, matchfile: &str) -> Option<Vec<MatchTemplate>> {
    let mut source = open_botfile(imp, matchfile)?;
    let mut matches = Vec::new();
    while let Some(token) = source.read_token(imp) {
        if token.kind != TT_NUMBER || token.subtype & TT_INTEGER == 0 {
            source.source_error(&format!("expected integer, found {}", token.string));
            return None;
        }
        let context = token.intvalue;
        if !source.expect_token_string(imp, "{") {
            return None;
        }
        while let Some(token) = source.read_token(imp) {
            if token.string == "}" {
                break;
            }
            source.unread_token(&token);
            let pieces = load_match_pieces(&mut source, imp, "=")?;
            let expect_int = |source: &mut Source, imp: &mut dyn BotImport, before: &str| -> Option<Token> {
                if !source.expect_token_string(imp, before) {
                    return None;
                }
                source.expect_token_type(imp, TT_NUMBER, TT_INTEGER)
            };
            let kind = expect_int(&mut source, imp, "(")?.intvalue as i32;
            let subtype = expect_int(&mut source, imp, ",")?.intvalue as i32;
            if !source.expect_token_string(imp, ")") || !source.expect_token_string(imp, ";") {
                return None;
            }
            matches.push(MatchTemplate { context, kind, subtype, pieces });
        }
    }
    bot_print!(PRT_MESSAGE, "loaded {}\n", matchfile);
    Some(matches)
}

/// `BotCheckValidReplyChatKeySet`: warnings about key combinations that
/// can never (or not reliably) work.
fn check_valid_reply_chat_key_set(source: &Source, keys: &[ReplyChatKey]) {
    let mut allprefixed = true;
    let mut hasvariableskey = false;
    let mut hasstringkey = false;
    for (ki, key) in keys.iter().enumerate() {
        if key.flags & (RCKFL_AND | RCKFL_NOT) == 0 {
            allprefixed = false;
            if key.flags & RCKFL_VARIABLES != 0 {
                if key.pieces.iter().any(|m| matches!(m, MatchPiece::Variable(_))) {
                    hasvariableskey = true;
                }
            } else if key.flags & RCKFL_STRING != 0 {
                hasstringkey = true;
            }
        } else if key.flags & RCKFL_AND != 0 && key.flags & RCKFL_STRING != 0 {
            for (k2, key2) in keys.iter().enumerate() {
                if k2 == ki || key2.flags & RCKFL_NOT != 0 || key2.flags & RCKFL_VARIABLES == 0 {
                    continue;
                }
                // the template must have a piece where the key can show up
                let room = key2.pieces.iter().any(|m| match m {
                    MatchPiece::Strings(list) => {
                        list.iter().any(|ms| string_contains_bytes(ms, &key.string, false) != -1)
                    }
                    MatchPiece::Variable(_) => true,
                });
                if !room {
                    source.source_warning(&format!(
                        "one of the match templates does not leave space for the key {} with the & prefix",
                        lossy(&key.string)
                    ));
                }
            }
        }
        if key.flags & RCKFL_NOT != 0 && key.flags & RCKFL_STRING != 0 {
            for (k2, key2) in keys.iter().enumerate() {
                if k2 == ki || key2.flags & RCKFL_NOT != 0 {
                    continue;
                }
                if key2.flags & RCKFL_STRING != 0 {
                    if string_contains_bytes(&key2.string, &key.string, false) != -1 {
                        source.source_warning(&format!(
                            "the key {} with prefix ! is inside the key {}",
                            lossy(&key.string),
                            lossy(&key2.string)
                        ));
                    }
                } else if key2.flags & RCKFL_VARIABLES != 0 {
                    for m in &key2.pieces {
                        if let MatchPiece::Strings(list) = m {
                            for ms in list {
                                if string_contains_bytes(ms, &key.string, false) != -1 {
                                    source.source_warning(&format!(
                                        "the key {} with prefix ! is inside the match template string {}",
                                        lossy(&key.string),
                                        lossy(ms)
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if allprefixed {
        source.source_warning("all keys have a & or ! prefix");
    }
    if hasvariableskey && hasstringkey {
        source.source_warning(
            "variables from the match template(s) could be invalid when outputting one of the chat messages",
        );
    }
}

/// `BotLoadReplyChat`: `[key, key, ...] = priority { message; ... }`.
fn load_reply_chat(imp: &mut dyn BotImport, filename: &str) -> Option<Vec<ReplyChat>> {
    let mut source = open_botfile(imp, filename)?;
    let mut list: Vec<ReplyChat> = Vec::new();
    while let Some(token) = source.read_token(imp) {
        if token.string != "[" {
            source.source_error(&format!("expected [, found {}", token.string));
            return None;
        }
        let mut replychat = ReplyChat::default();
        loop {
            let mut key = ReplyChatKey::default();
            if source.check_token_string(imp, "&") {
                key.flags |= RCKFL_AND;
            } else if source.check_token_string(imp, "!") {
                key.flags |= RCKFL_NOT;
            }
            if source.check_token_string(imp, "name") {
                key.flags |= RCKFL_NAME;
            } else if source.check_token_string(imp, "female") {
                key.flags |= RCKFL_GENDERFEMALE;
            } else if source.check_token_string(imp, "male") {
                key.flags |= RCKFL_GENDERMALE;
            } else if source.check_token_string(imp, "it") {
                key.flags |= RCKFL_GENDERLESS;
            } else if source.check_token_string(imp, "(") {
                key.flags |= RCKFL_VARIABLES;
                key.pieces = load_match_pieces(&mut source, imp, ")")?;
            } else if source.check_token_string(imp, "<") {
                // bot names, joined with backslashes
                key.flags |= RCKFL_BOTNAMES;
                let mut names = Vec::new();
                loop {
                    let mut tok = source.expect_token_type(imp, TT_STRING, 0)?;
                    strip_double_quotes(&mut tok.string);
                    if !names.is_empty() {
                        names.push(b'\\');
                    }
                    names.extend_from_slice(tok.string.as_bytes());
                    if !source.check_token_string(imp, ",") {
                        break;
                    }
                }
                if !source.expect_token_string(imp, ">") {
                    return None;
                }
                key.string = names;
            } else {
                key.flags |= RCKFL_STRING;
                let mut tok = source.expect_token_type(imp, TT_STRING, 0)?;
                strip_double_quotes(&mut tok.string);
                key.string = tok.string.into_bytes();
            }
            replychat.keys.insert(0, key);
            source.check_token_string(imp, ",");
            if source.check_token_string(imp, "]") {
                break;
            }
        }
        check_valid_reply_chat_key_set(&source, &replychat.keys);
        if !source.expect_token_string(imp, "=") {
            return None;
        }
        replychat.priority = source.expect_token_type(imp, TT_NUMBER, 0)?.floatvalue as f32;
        if !source.expect_token_string(imp, "{") {
            return None;
        }
        while !source.check_token_string(imp, "}") {
            let message = load_chat_message(&mut source, imp)?;
            replychat.messages.insert(0, ChatMessage { message, time: -2.0 * CHATMESSAGE_RECENTTIME });
        }
        list.insert(0, replychat);
    }
    bot_print!(PRT_MESSAGE, "loaded {}\n", filename);
    if list.is_empty() {
        bot_print!(PRT_MESSAGE, "no rchats\n");
    }
    Some(list)
}

/// `BotLoadInitialChat`: the `chat "name" { type "t" { message; ... } }`
/// block for `chatname` from `chatfile`.
fn load_initial_chat(imp: &mut dyn BotImport, chatfile: &str, chatname: &str) -> Option<Chat> {
    let mut source = open_botfile(imp, chatfile)?;
    let mut chat = Chat::default();
    let mut foundchat = false;
    while let Some(token) = source.read_token(imp) {
        if token.string != "chat" {
            source.source_error(&format!("unknown definition {}", token.string));
            return None;
        }
        let mut name = source.expect_token_type(imp, TT_STRING, 0)?;
        strip_double_quotes(&mut name.string);
        if !source.expect_token_string(imp, "{") {
            return None;
        }
        if name.string.eq_ignore_ascii_case(chatname) {
            foundchat = true;
            loop {
                let token = source.expect_any_token(imp)?;
                if token.string == "}" {
                    break;
                }
                if token.string != "type" {
                    source.source_error(&format!("expected type found {}", token.string));
                    return None;
                }
                let mut tname = source.expect_token_type(imp, TT_STRING, 0)?;
                if !source.expect_token_string(imp, "{") {
                    return None;
                }
                strip_double_quotes(&mut tname.string);
                // ioq3 fix: Q_strncpyz keeps the name terminated
                truncate_str(&mut tname.string, MAX_CHATTYPE_NAME - 1);
                let mut chattype = ChatType { name: tname.string, messages: Vec::new() };
                while !source.check_token_string(imp, "}") {
                    let message = load_chat_message(&mut source, imp)?;
                    chattype.messages.insert(0, ChatMessage { message, time: -2.0 * CHATMESSAGE_RECENTTIME });
                }
                chat.types.insert(0, chattype);
            }
        } else {
            // skip another bot's chat
            let mut indent = 1;
            while indent > 0 {
                let token = source.expect_any_token(imp)?;
                if token.string == "{" {
                    indent += 1;
                } else if token.string == "}" {
                    indent -= 1;
                }
            }
        }
    }
    if !foundchat {
        bot_print!(PRT_ERROR, "couldn't find chat {} in {}\n", chatname, chatfile);
        return None;
    }
    bot_print!(PRT_MESSAGE, "loaded {} from {}\n", chatname, chatfile);
    Some(chat)
}

impl ChatState {
    /// `rand()` replacement (MSVC LCG), 15 bits.
    fn rand(&mut self) -> u32 {
        self.seed = self.seed.wrapping_mul(214013).wrapping_add(2531011);
        (self.seed >> 16) & 0x7fff
    }

    /// `random()`: in `[0, 1]` (1 included, as in C).
    fn random(&mut self) -> f32 {
        self.rand() as f32 / 0x7fff as f32
    }

    /// `BotChatStateFromHandle`.
    fn cs(&self, handle: i32) -> Option<&BotChatState> {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            bot_print!(PRT_FATAL, "chat state handle {} out of range\n", handle);
            return None;
        }
        match self.states.get(handle as usize).and_then(|s| s.as_deref()) {
            Some(cs) => Some(cs),
            None => {
                bot_print!(PRT_FATAL, "invalid chat state {}\n", handle);
                None
            }
        }
    }

    /// `BotChatStateFromHandle`, mutable.
    fn cs_mut(&mut self, handle: i32) -> Option<&mut BotChatState> {
        self.cs(handle)?;
        self.states[handle as usize].as_deref_mut()
    }

    /// `BotFreeChatFile`. Own fix: C frees the chat even when the reuse
    /// cache still points at it; here a cached chat is only detached.
    fn free_chat_file(&mut self, handle: i32) {
        let Some(cs) = self.cs_mut(handle) else { return };
        let Some(idx) = cs.chat.take() else { return };
        let cached = self.ichat.iter().flatten().any(|d| d.chat == idx);
        if let (false, Some(slot)) = (cached, self.chats.get_mut(idx)) {
            *slot = None;
        }
    }

    /// Stores a loaded chat, returning its index.
    fn store_chat(&mut self, chat: Chat) -> usize {
        if let Some(i) = self.chats.iter().position(Option::is_none) {
            self.chats[i] = Some(chat);
            i
        } else {
            self.chats.push(Some(chat));
            self.chats.len() - 1
        }
    }

    /// `RandomString`: a random message of the random list `name`.
    fn random_string(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        for i in 0..self.randomstrings.len() {
            if self.randomstrings[i].name != name {
                continue;
            }
            let n = self.randomstrings[i].strings.len();
            let r = (self.random() * n as f32) as usize;
            if let Some(s) = self.randomstrings[i].strings.get(r) {
                return Some(s.clone());
            }
        }
        None
    }

    /// `BotReplaceSynonyms` on bytes: every synonym in `context` becomes
    /// its list's first (canonical) entry.
    fn replace_synonyms(&self, string: &mut Vec<u8>, context: u32) {
        for syn in &self.synonyms {
            if syn.context & context == 0 {
                continue;
            }
            for synonym in &syn.synonyms[1..] {
                string_replace_words(string, &synonym.string, &syn.synonyms[0].string);
            }
        }
    }

    /// `BotReplaceWeightedSynonyms`: per list, picks a replacement by
    /// weight and substitutes it for all the other entries.
    fn replace_weighted_synonyms(&mut self, string: &mut Vec<u8>, context: u32) {
        for i in 0..self.synonyms.len() {
            if self.synonyms[i].context & context == 0 {
                continue;
            }
            let weight = self.random() * self.synonyms[i].totalweight;
            if weight == 0.0 {
                continue;
            }
            let syn = &self.synonyms[i];
            let mut curweight = 0.0;
            let Some(r) = syn.synonyms.iter().position(|s| {
                curweight += s.weight;
                weight < curweight
            }) else {
                continue;
            };
            for (k, synonym) in syn.synonyms.iter().enumerate() {
                if k != r {
                    string_replace_words(string, &synonym.string, &syn.synonyms[r].string);
                }
            }
        }
    }

    /// `BotReplaceReplySynonyms`: canonicalizes synonyms that start a
    /// word, at most one per word.
    fn replace_reply_synonyms(&self, string: &mut Vec<u8>, context: u32) {
        // C compares signed chars, so bytes >= 0x80 count as blanks too
        let blank = |c: u8| (c as i8) <= b' ' as i8;
        let mut p = 0;
        loop {
            while p < string.len() && blank(string[p]) {
                p += 1;
            }
            if p >= string.len() {
                break;
            }
            'lists: for syn in &self.synonyms {
                if syn.context & context == 0 {
                    continue;
                }
                let replacement = &syn.synonyms[0].string;
                for synonym in &syn.synonyms[1..] {
                    if string_contains_word(&string[p..], &synonym.string, false) != Some(0) {
                        continue;
                    }
                    if string_contains_word(&string[p..], replacement, false) == Some(0) {
                        continue;
                    }
                    string.splice(p..p + synonym.string.len(), replacement.iter().copied());
                    break 'lists;
                }
            }
            while p < string.len() && !blank(string[p]) {
                p += 1;
            }
            if p >= string.len() {
                break;
            }
        }
    }

    /// `BotCheckChatMessageIntegrety`: reports random string names that
    /// are not defined, once each. Deviation: botlib has no log file
    /// here, so the report goes to the console; and the existence check
    /// does not consume random numbers.
    fn check_chat_message_integrity(&self, message: &[u8], reported: &mut Vec<Vec<u8>>) {
        let mut p = 0;
        while p < message.len() {
            if message[p] != ESCAPE_CHAR {
                p += 1;
                continue;
            }
            p += 1;
            match message.get(p) {
                Some(b'v') => {
                    p += 1;
                    while p < message.len() && message[p] != ESCAPE_CHAR {
                        p += 1;
                    }
                    if p < message.len() {
                        p += 1;
                    }
                }
                Some(b'r') => {
                    p += 1;
                    let start = p;
                    while p < message.len() && message[p] != ESCAPE_CHAR {
                        p += 1;
                    }
                    let name = message[start..p].to_vec();
                    if p < message.len() {
                        p += 1;
                    }
                    let known = self.randomstrings.iter().any(|r| r.name == name && !r.strings.is_empty());
                    if !known && !reported.contains(&name) {
                        bot_print!(PRT_MESSAGE, "{} = {{\"{}\"}} //MISSING RANDOM\n", lossy(&name), lossy(&name));
                        reported.push(name);
                    }
                }
                _ => {
                    bot_print!(
                        PRT_FATAL,
                        "BotCheckChatMessageIntegrety: message \"{}\" invalid escape char\n",
                        lossy(message)
                    );
                }
            }
        }
    }

    /// `BotCheckInitialChatIntegrety`.
    fn check_initial_chat_integrity(&self, chat: &Chat) {
        let mut reported = Vec::new();
        for t in &chat.types {
            for m in &t.messages {
                self.check_chat_message_integrity(&m.message, &mut reported);
            }
        }
    }

    /// `BotCheckReplyChatIntegrety`.
    fn check_reply_chat_integrity(&self) {
        let mut reported = Vec::new();
        for rp in &self.replychats {
            for m in &rp.messages {
                self.check_chat_message_integrity(&m.message, &mut reported);
            }
        }
    }

    /// `BotExpandChatMessage`: substitutes variables (with synonyms
    /// applied in `vcontext`) and random strings, then weighted synonyms
    /// in `mcontext`. Returns whether a random string was expanded (it may
    /// contain further escapes) and the output.
    fn expand_chat_message(
        &mut self,
        message: &[u8],
        mcontext: u32,
        m: &BotMatch,
        vcontext: u32,
        reply: bool,
    ) -> (bool, Vec<u8>) {
        let mut expansion = false;
        let mut out: Vec<u8> = Vec::new();
        let mut p = 0;
        while p < message.len() {
            if message[p] != ESCAPE_CHAR {
                out.push(message[p]);
                p += 1;
                if out.len() >= MAX_MESSAGE_SIZE {
                    bot_print!(PRT_ERROR, "BotConstructChat: message \"{}\" too long\n", lossy(message));
                    break;
                }
                continue;
            }
            p += 1;
            match message.get(p) {
                Some(b'v') => {
                    p += 1;
                    let mut num: i64 = 0;
                    while p < message.len() && message[p] != ESCAPE_CHAR {
                        num = num.wrapping_mul(10).wrapping_add(i64::from(message[p]) - i64::from(b'0'));
                        p += 1;
                    }
                    if p < message.len() {
                        p += 1;
                    }
                    // own fix: C accepted num == MAX_MATCHVARIABLES and read
                    // past the variables array
                    if !(0..MAX_MATCHVARIABLES as i64).contains(&num) {
                        bot_print!(
                            PRT_ERROR,
                            "BotConstructChat: message {} variable {} out of range\n",
                            lossy(message),
                            num
                        );
                        return (false, out);
                    }
                    if let Some(var) = m.variable_bytes(num as usize) {
                        let mut temp = var.to_vec();
                        if reply {
                            self.replace_reply_synonyms(&mut temp, vcontext);
                        } else {
                            self.replace_synonyms(&mut temp, vcontext);
                        }
                        if out.len() + temp.len() >= MAX_MESSAGE_SIZE {
                            bot_print!(PRT_ERROR, "BotConstructChat: message {} too long\n", lossy(message));
                            return (false, out);
                        }
                        out.extend_from_slice(&temp);
                    }
                }
                Some(b'r') => {
                    p += 1;
                    let start = p;
                    while p < message.len() && message[p] != ESCAPE_CHAR {
                        p += 1;
                    }
                    let name = &message[start..p];
                    if p < message.len() {
                        p += 1;
                    }
                    let Some(s) = self.random_string(name) else {
                        bot_print!(PRT_ERROR, "BotConstructChat: unknown random string {}\n", lossy(name));
                        return (false, out);
                    };
                    if out.len() + s.len() >= MAX_MESSAGE_SIZE {
                        bot_print!(PRT_ERROR, "BotConstructChat: message \"{}\" too long\n", lossy(message));
                        return (false, out);
                    }
                    out.extend_from_slice(&s);
                    expansion = true;
                }
                _ => {
                    bot_print!(PRT_FATAL, "BotConstructChat: message \"{}\" invalid escape char\n", lossy(message));
                }
            }
        }
        // own fix: C wrote the terminator one past its buffer after the
        // "too long" break, and synonym replacement could grow the
        // message past the buffer; keep the C limit instead
        out.truncate(MAX_MESSAGE_SIZE - 1);
        self.replace_weighted_synonyms(&mut out, mcontext);
        out.truncate(MAX_MESSAGE_SIZE - 1);
        (expansion, out)
    }

    /// `BotConstructChatMessage`: expands up to 10 times (random strings
    /// can contain random strings).
    fn construct_chat_message(
        &mut self,
        message: &[u8],
        mcontext: u32,
        m: &BotMatch,
        vcontext: u32,
        reply: bool,
    ) -> Vec<u8> {
        let mut src = message.to_vec();
        let mut out = Vec::new();
        let mut i = 0;
        while i < 10 {
            let (expanded, o) = self.expand_chat_message(&src, mcontext, m, vcontext, reply);
            out = o;
            if !expanded {
                break;
            }
            src.clone_from(&out);
            i += 1;
        }
        if i >= 10 {
            bot_print!(PRT_WARNING, "too many expansions in chat message\n");
            bot_print!(PRT_WARNING, "{}\n", lossy(&out));
        }
        out
    }

    /// `BotChooseInitialChatMessage`: a random message of `kind` not used
    /// in the last `CHATMESSAGE_RECENTTIME` seconds, else the least
    /// recently used one.
    fn choose_initial_chat_message(&mut self, chat: usize, kind: &str, now: f32) -> Option<Vec<u8>> {
        let c = self.chats.get(chat)?.as_ref()?;
        let ti = c.types.iter().position(|t| t.name.eq_ignore_ascii_case(kind))?;
        let t = &c.types[ti];
        let numchatmessages = t.messages.iter().filter(|m| m.time <= now).count();
        if numchatmessages == 0 {
            let mut besttime = 0.0;
            let mut best = None;
            for m in &t.messages {
                if besttime == 0.0 || m.time < besttime {
                    best = Some(m);
                    besttime = m.time;
                }
            }
            return best.map(|m| m.message.clone());
        }
        let mut n = (self.random() * numchatmessages as f32) as i32;
        let t = &mut self.chats[chat].as_mut()?.types[ti];
        for m in &mut t.messages {
            if m.time > now {
                continue;
            }
            n -= 1;
            if n < 0 {
                m.time = now + CHATMESSAGE_RECENTTIME;
                return Some(m.message.clone());
            }
        }
        None
    }
}

impl Botlib {
    /// `BotSetupChatAI`: loads synonyms, random strings, match templates
    /// and (unless `nochat`) reply chats, and sizes the console message
    /// heap.
    pub fn bot_setup_chat_ai(&mut self, imp: &mut dyn BotImport) -> i32 {
        let file = self.libvars.string("synfile", "syn.c");
        self.chat.synonyms = load_synonyms(imp, &file).unwrap_or_default();
        let file = self.libvars.string("rndfile", "rnd.c");
        self.chat.randomstrings = load_random_strings(imp, &file).unwrap_or_default();
        let file = self.libvars.string("matchfile", "match.c");
        self.chat.matchtemplates = load_match_templates(imp, &file).unwrap_or_default();
        if self.libvars.value("nochat", "0") == 0.0 {
            let file = self.libvars.string("rchatfile", "rchat.c");
            self.chat.replychats = load_reply_chat(imp, &file).unwrap_or_default();
            if self.libvars.get_value("bot_developer") != 0.0 {
                self.chat.check_reply_chat_integrity();
            }
        }
        // InitConsoleMessageHeap
        self.chat.free_console_messages = self.libvars.value("max_messages", "1024").max(0.0) as usize;
        BLERR_NOERROR
    }

    /// `BotShutdownChatAI`: frees all chat states and loaded data. (C
    /// skipped handle `MAX_CLIENTS` when freeing states; all go here.)
    pub fn bot_shutdown_chat_ai(&mut self) {
        let seed = self.chat.seed;
        self.chat = ChatState { seed, ..Default::default() };
    }

    /// `BotResetChatAI`: forgets when reply chat messages were used.
    pub fn bot_reset_chat_ai(&mut self) {
        for rchat in &mut self.chat.replychats {
            for m in &mut rchat.messages {
                m.time = 0.0;
            }
        }
    }

    /// `BotAllocChatState`: a free handle (1..=MAX_CLIENTS), 0 if none.
    pub fn bot_alloc_chat_state(&mut self) -> i32 {
        let states = &mut self.chat.states;
        if states.len() < MAX_CLIENTS + 1 {
            states.resize_with(MAX_CLIENTS + 1, || None);
        }
        for (i, slot) in states.iter_mut().enumerate().skip(1) {
            if slot.is_none() {
                *slot = Some(Box::default());
                return i as i32;
            }
        }
        0
    }

    /// `BotFreeChatState`: returns its console messages to the heap.
    pub fn bot_free_chat_state(&mut self, handle: i32) {
        if self.chat.cs(handle).is_none() {
            return;
        }
        if self.libvars.get_value("bot_reloadcharacters") != 0.0 {
            self.chat.free_chat_file(handle);
        }
        if let Some(cs) = self.chat.states[handle as usize].take() {
            self.chat.free_console_messages += cs.messages.len();
        }
    }

    /// `BotQueueConsoleMessage`. ioq3 fix: the message is truncated to a
    /// terminated `MAX_MESSAGE_SIZE` buffer (C `strncpy` could leave it
    /// unterminated).
    pub fn bot_queue_console_message(&mut self, chatstate: i32, kind: i32, message: &str) {
        let time = self.aas.time();
        if self.chat.cs(chatstate).is_none() {
            return;
        }
        if self.chat.free_console_messages == 0 {
            bot_print!(PRT_ERROR, "empty console message heap\n");
            return;
        }
        self.chat.free_console_messages -= 1;
        let Some(cs) = self.chat.cs_mut(chatstate) else { return };
        cs.handle += 1;
        if cs.handle <= 0 || cs.handle > 8192 {
            cs.handle = 1;
        }
        let b = message.as_bytes();
        let b = cstr(&b[..b.len().min(MAX_MESSAGE_SIZE - 1)]);
        cs.messages.push(ConsoleMessage { handle: cs.handle, time, kind, message: b.to_vec() });
    }

    /// `BotRemoveConsoleMessage`.
    pub fn bot_remove_console_message(&mut self, chatstate: i32, handle: i32) {
        let Some(cs) = self.chat.cs_mut(chatstate) else { return };
        if let Some(i) = cs.messages.iter().position(|m| m.handle == handle) {
            cs.messages.remove(i);
            self.chat.free_console_messages += 1;
        }
    }

    /// `BotNextConsoleMessage`: the oldest queued message, if any (its
    /// `handle` is the C return value). ioq3 fix: the list pointers are
    /// not copied (they are 0), since VM pointers are a different size.
    pub fn bot_next_console_message(&self, chatstate: i32) -> Option<BotConsoleMessage> {
        let m = self.chat.cs(chatstate)?.messages.first()?;
        let mut cm = BotConsoleMessage { handle: m.handle, time: m.time, kind: m.kind, ..Default::default() };
        cm.message[..m.message.len()].copy_from_slice(&m.message);
        Some(cm)
    }

    /// `BotNumConsoleMessages`.
    pub fn bot_num_console_messages(&self, chatstate: i32) -> i32 {
        self.chat.cs(chatstate).map_or(0, |cs| cs.messages.len() as i32)
    }

    /// `BotLoadChatFile`: loads (or reuses from the cache, unless
    /// `bot_reloadcharacters`) chat `chatname` of `chatfile`.
    pub fn bot_load_chat_file(&mut self, imp: &mut dyn BotImport, chatstate: i32, chatfile: &str, chatname: &str) -> i32 {
        if self.chat.cs(chatstate).is_none() {
            return BLERR_CANNOTLOADICHAT;
        }
        self.chat.free_chat_file(chatstate);
        let reload = self.libvars.get_value("bot_reloadcharacters") != 0.0;
        let mut avail = None;
        if !reload {
            if self.chat.ichat.len() < MAX_CLIENTS {
                self.chat.ichat.resize_with(MAX_CLIENTS, || None);
            }
            for n in 0..MAX_CLIENTS {
                match &self.chat.ichat[n] {
                    None => {
                        if avail.is_none() {
                            avail = Some(n);
                        }
                    }
                    Some(d) if d.filename == chatfile && d.chatname == chatname => {
                        let idx = d.chat;
                        if let Some(cs) = self.chat.cs_mut(chatstate) {
                            cs.chat = Some(idx);
                        }
                        return BLERR_NOERROR;
                    }
                    Some(_) => {}
                }
            }
            if avail.is_none() {
                bot_print!(PRT_FATAL, "ichatdata table full; couldn't load chat {} from {}\n", chatname, chatfile);
                return BLERR_CANNOTLOADICHAT;
            }
        }
        let Some(chat) = load_initial_chat(imp, chatfile, chatname) else {
            bot_print!(PRT_FATAL, "couldn't load chat {} from {}\n", chatname, chatfile);
            return BLERR_CANNOTLOADICHAT;
        };
        if self.libvars.get_value("bot_developer") != 0.0 {
            self.chat.check_initial_chat_integrity(&chat);
        }
        let idx = self.chat.store_chat(chat);
        if let Some(cs) = self.chat.cs_mut(chatstate) {
            cs.chat = Some(idx);
        }
        if let Some(n) = avail {
            self.chat.ichat[n] =
                Some(IChatData { chat: idx, filename: chatfile.to_string(), chatname: chatname.to_string() });
        }
        BLERR_NOERROR
    }

    /// `BotNumInitialChats`: number of messages of chat type `kind`. (C
    /// crashes when no chat file is loaded; 0 here.)
    pub fn bot_num_initial_chats(&self, chatstate: i32, kind: &str) -> i32 {
        let Some(cs) = self.chat.cs(chatstate) else { return 0 };
        let Some(chat) = cs.chat.and_then(|i| self.chat.chats.get(i)).and_then(Option::as_ref) else { return 0 };
        for t in &chat.types {
            if t.name.eq_ignore_ascii_case(kind) {
                if self.libvars.get_value("bot_testichat") != 0.0 {
                    bot_print!(PRT_MESSAGE, "{} has {} chat lines\n", kind, t.messages.len());
                    bot_print!(PRT_MESSAGE, "-------------------\n");
                }
                return t.messages.len() as i32;
            }
        }
        0
    }

    /// `BotInitialChat`: builds a message of chat type `kind` into the
    /// chat state, with `vars` (var0..var7) as the match variables.
    pub fn bot_initial_chat(&mut self, chatstate: i32, kind: &str, mcontext: u32, vars: &[Option<&str>]) {
        let now = self.aas.time();
        let Some(cs) = self.chat.cs(chatstate) else { return };
        let Some(chat) = cs.chat else { return };
        let Some(message) = self.chat.choose_initial_chat_message(chat, kind, now) else { return };
        let mut m = BotMatch::default();
        m.append_variables(vars);
        let out = self.chat.construct_chat_message(&message, mcontext, &m, 0, false);
        if let Some(cs) = self.chat.cs_mut(chatstate) {
            cs.chatmessage = out;
        }
    }

    /// `BotReplyChat`: finds the best reply chat for `message` and builds
    /// one of its messages into the chat state. Returns whether a reply
    /// was made.
    pub fn bot_reply_chat(
        &mut self,
        chatstate: i32,
        message: &str,
        mcontext: u32,
        vcontext: u32,
        vars: &[Option<&str>],
    ) -> bool {
        let now = self.aas.time();
        let Some(cs) = self.chat.cs(chatstate) else { return false };
        let (name, gender) = (cs.name.clone(), cs.gender);
        let msg = message.as_bytes();
        let mut m = BotMatch::default();
        // own fix: C strcpy'd the message into the 256-byte match buffer
        m.set_text(msg);
        let mut bestpriority = -1i32;
        let mut best: Option<(usize, usize, BotMatch)> = None;
        for ri in 0..self.chat.replychats.len() {
            let rchat = &self.chat.replychats[ri];
            let mut found = false;
            for key in &rchat.keys {
                let res = if key.flags & RCKFL_NAME != 0 {
                    string_contains_bytes(msg, &name, false) != -1
                } else if key.flags & RCKFL_BOTNAMES != 0 {
                    string_contains_bytes(&key.string, &name, false) != -1
                } else if key.flags & RCKFL_GENDERFEMALE != 0 {
                    gender == CHAT_GENDERFEMALE
                } else if key.flags & RCKFL_GENDERMALE != 0 {
                    gender == CHAT_GENDERMALE
                } else if key.flags & RCKFL_GENDERLESS != 0 {
                    gender == CHAT_GENDERLESS
                } else if key.flags & RCKFL_VARIABLES != 0 {
                    strings_match(&key.pieces, &mut m)
                } else if key.flags & RCKFL_STRING != 0 {
                    string_contains_word(msg, &key.string, false).is_some()
                } else {
                    false
                };
                if key.flags & RCKFL_AND != 0 {
                    if !res {
                        found = false;
                        break;
                    }
                } else if key.flags & RCKFL_NOT != 0 {
                    if res {
                        found = false;
                        break;
                    }
                } else if res {
                    found = true;
                }
            }
            if !found || rchat.priority <= bestpriority as f32 {
                continue;
            }
            let numchatmessages = rchat.messages.iter().filter(|cm| cm.time <= now).count();
            let num = (self.chat.random() * numchatmessages as f32) as usize;
            // C's walk here ignores the recent-use times, so this simply
            // picks message `num`
            let rchat = &self.chat.replychats[ri];
            if num < rchat.messages.len() {
                best = Some((ri, num, m));
                bestpriority = rchat.priority as i32;
            }
        }
        let Some((ri, mi, mut bestmatch)) = best else { return false };
        bestmatch.append_variables(vars);
        if self.libvars.get_value("bot_testrchat") != 0.0 {
            for k in 0..self.chat.replychats[ri].messages.len() {
                let text = self.chat.replychats[ri].messages[k].message.clone();
                let mut out = self.chat.construct_chat_message(&text, mcontext, &bestmatch, vcontext, true);
                remove_tildes(&mut out);
                bot_print!(PRT_MESSAGE, "{}\n", lossy(&out));
                if let Some(cs) = self.chat.cs_mut(chatstate) {
                    cs.chatmessage = out;
                }
            }
        } else {
            let cm = &mut self.chat.replychats[ri].messages[mi];
            cm.time = now + CHATMESSAGE_RECENTTIME;
            let text = cm.message.clone();
            let out = self.chat.construct_chat_message(&text, mcontext, &bestmatch, vcontext, true);
            if let Some(cs) = self.chat.cs_mut(chatstate) {
                cs.chatmessage = out;
            }
        }
        true
    }

    /// `BotChatLength`.
    pub fn bot_chat_length(&self, chatstate: i32) -> i32 {
        self.chat.cs(chatstate).map_or(0, |cs| cs.chatmessage.len() as i32)
    }

    /// `BotEnterChat`: sends the pending message as `say`, `say_team` or
    /// `tell` (by `sendto`, `CHAT_*`) and clears it.
    pub fn bot_enter_chat(&mut self, imp: &mut dyn BotImport, chatstate: i32, clientto: i32, sendto: i32) {
        let testichat = self.libvars.get_value("bot_testichat") != 0.0;
        let Some(cs) = self.chat.cs_mut(chatstate) else { return };
        if cs.chatmessage.is_empty() {
            return;
        }
        remove_tildes(&mut cs.chatmessage);
        let text = lossy(&std::mem::take(&mut cs.chatmessage));
        let client = cs.client;
        if testichat {
            bot_print!(PRT_MESSAGE, "{}\n", text);
        } else {
            let cmd = match sendto {
                CHAT_TEAM => format!("say_team {text}"),
                CHAT_TELL => format!("tell {clientto} {text}"),
                _ => format!("say {text}"),
            };
            self.ea_command(imp, client, &cmd);
        }
    }

    /// `BotGetChatMessage`: takes the pending message (tildes removed),
    /// truncated to `size - 1` bytes (ioq3 fix: `Q_strncpyz`).
    pub fn bot_get_chat_message(&mut self, chatstate: i32, size: usize) -> String {
        let Some(cs) = self.chat.cs_mut(chatstate) else { return String::new() };
        remove_tildes(&mut cs.chatmessage);
        let mut msg = std::mem::take(&mut cs.chatmessage);
        msg.truncate(size.saturating_sub(1));
        lossy(&msg)
    }

    /// `BotSetChatGender`.
    pub fn bot_set_chat_gender(&mut self, chatstate: i32, gender: i32) {
        let Some(cs) = self.chat.cs_mut(chatstate) else { return };
        cs.gender = match gender {
            CHAT_GENDERFEMALE | CHAT_GENDERMALE => gender,
            _ => CHAT_GENDERLESS,
        };
    }

    /// `BotSetChatName`: the name is kept to 31 bytes, as in the C
    /// `name[32]` (ioq3: `Q_strncpyz`).
    pub fn bot_set_chat_name(&mut self, chatstate: i32, name: &str, client: i32) {
        let Some(cs) = self.chat.cs_mut(chatstate) else { return };
        cs.client = client;
        let b = name.as_bytes();
        cs.name = b[..b.len().min(31)].to_vec();
    }

    /// `StringContains`: byte index of `str2` in `str1`, or -1.
    pub fn string_contains(&self, str1: &str, str2: &str, casesensitive: bool) -> i32 {
        string_contains_bytes(str1.as_bytes(), str2.as_bytes(), casesensitive)
    }

    /// `UnifyWhiteSpaces`: collapses runs of "white space" (anything but
    /// letters, digits and a few punctuation characters) to one space
    /// and trims both ends.
    pub fn unify_white_spaces(&self, string: &mut String) {
        let mut b = std::mem::take(string).into_bytes();
        unify_white_spaces_bytes(&mut b);
        *string = lossy(&b);
    }

    /// `BotReplaceSynonyms`: replaces synonyms of `context` by their
    /// canonical form. C edits the game's buffer in place without a
    /// bound; the caller must cut the result to its buffer size.
    pub fn bot_replace_synonyms(&self, string: &mut String, context: u32) {
        let mut b = std::mem::take(string).into_bytes();
        self.chat.replace_synonyms(&mut b, context);
        *string = lossy(&b);
    }

    /// `BotFindMatch`: matches `str` against the templates of `context`.
    /// Returns whether one matched and the match (filled in either way,
    /// as the C out-parameter). ioq3 fix: the string is copied with
    /// `Q_strncpyz`.
    pub fn bot_find_match(&self, str: &str, context: u32) -> (bool, BotMatch) {
        let mut m = BotMatch::default();
        let b = str.as_bytes();
        m.set_text(cstr(b));
        let mut len = m.text().len();
        while len > 0 && m.string[len - 1] == b'\n' {
            len -= 1;
            m.string[len] = 0;
        }
        for ms in &self.chat.matchtemplates {
            if ms.context & context == 0 {
                continue;
            }
            for v in &mut m.variables {
                v.offset = -1;
            }
            if strings_match(&ms.pieces, &mut m) {
                m.kind = ms.kind;
                m.subtype = ms.subtype;
                return (true, m);
            }
        }
        (false, m)
    }

    /// `BotMatchVariable`: the text of `variable` in `m`, at most
    /// `size - 1` bytes (ioq3 fix: `Q_strncpyz`).
    pub fn bot_match_variable(&self, m: &BotMatch, variable: i32, size: usize) -> String {
        if !(0..MAX_MATCHVARIABLES as i32).contains(&variable) {
            bot_print!(PRT_FATAL, "BotMatchVariable: variable out of range\n");
            return String::new();
        }
        match m.variable_bytes(variable as usize) {
            Some(v) => lossy(&v[..v.len().min(size.saturating_sub(1))]),
            None => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aas::file::tests::pak_import;
    use crate::precomp::testimport::MemImport;

    fn unify(s: &str) -> String {
        let mut s = s.to_string();
        Botlib::default().unify_white_spaces(&mut s);
        s
    }

    #[test]
    fn layouts() {
        assert_eq!(size_of::<BotMatch>(), 328);
        assert_eq!(size_of::<BotConsoleMessage>(), 276);
        assert_eq!(size_of::<MatchVariable>(), 8);
    }

    #[test]
    fn unify_white_spaces_cases() {
        assert_eq!(unify("  hello   world  "), "hello world");
        assert_eq!(unify("a\tb\nc"), "a b c");
        assert_eq!(unify("Sarge: hi!"), "Sarge: hi");
        assert_eq!(unify(""), "");
        // the C scan quirk leaves the second run alone
        assert_eq!(unify("a   b  c"), "a b  c");
    }

    #[test]
    fn string_contains_cases() {
        let b = Botlib::default();
        assert_eq!(b.string_contains("Hello World", "world", false), 6);
        assert_eq!(b.string_contains("Hello World", "world", true), -1);
        assert_eq!(b.string_contains("abc", "abcd", false), -1);
        assert_eq!(b.string_contains("abc", "", false), 0);
        assert_eq!(string_contains_word(b"give me the rl now", b"RL", false), Some(12));
        assert_eq!(string_contains_word(b"girl", b"rl", false), None);
    }

    #[test]
    fn replace_words() {
        let mut s = b"get the rl and the rl".to_vec();
        string_replace_words(&mut s, b"rl", b"Rocket Launcher");
        assert_eq!(s, b"get the Rocket Launcher and the Rocket Launcher");
    }

    fn mem_botlib(files: &[(&str, &str)]) -> (Botlib, MemImport) {
        let imp = MemImport::with(files);
        (Botlib::default(), imp)
    }

    #[test]
    fn small_files() {
        let (mut bl, mut imp) = mem_botlib(&[
            ("botfiles/syn.c", "1 { [(\"Rocket Launcher\", 1), (\"rl\", 0)] }"),
            ("botfiles/rnd.c", "greet = { \"hi\"; \"hey\"; }"),
            ("botfiles/match.c", "2 { 0, \" entered the game\" = (2, 0); 4 { \"(\", 0, \"): \", 1 = (3, 1); }"),
            ("botfiles/rchat.c", "[&\"hello\", name] = 5 { greet, \" \", 0; }"),
            ("botfiles/c.c", "chat \"x\" { type \"game_enter\" { greet, \" \", 0, \"! want the rl?\"; } }"),
        ]);
        // the match file above is broken on purpose: context 4 nested
        assert_eq!(bl.bot_setup_chat_ai(&mut imp), BLERR_NOERROR);
        assert_eq!(bl.chat.synonyms.len(), 1);
        assert_eq!(bl.chat.randomstrings.len(), 1);
        assert_eq!(bl.chat.replychats.len(), 1);
        imp.files.insert(
            "botfiles/match.c".into(),
            b"2 { 0, \" entered the game\" = (2, 0); } 4 { \"(\", 0, \"): \", 1 = (3, 1); }".to_vec(),
        );
        bl.chat.matchtemplates = load_match_templates(&mut imp, "match.c").unwrap();
        let (ok, m) = bl.bot_find_match("Sarge entered the game\n", 2);
        assert!(ok);
        assert_eq!((m.kind, m.subtype), (2, 0));
        assert_eq!(bl.bot_match_variable(&m, 0, 256), "Sarge");
        let (ok, m) = bl.bot_find_match("(Bones): help me", 4);
        assert!(ok);
        assert_eq!(bl.bot_match_variable(&m, 0, 256), "Bones");
        assert_eq!(bl.bot_match_variable(&m, 1, 3), "he");
        assert!(!bl.bot_find_match("(Bones): help me", 2).0);

        let cs = bl.bot_alloc_chat_state();
        assert_eq!(cs, 1);
        bl.bot_set_chat_name(cs, "Sarge", 3);
        assert_eq!(bl.bot_load_chat_file(&mut imp, cs, "c.c", "x"), BLERR_NOERROR);
        assert_eq!(bl.bot_num_initial_chats(cs, "GAME_ENTER"), 1);
        bl.bot_initial_chat(cs, "game_enter", 0, &[Some("Bones")]);
        let msg = bl.bot_get_chat_message(cs, 256);
        assert!(msg == "hi Bones! want the rl?" || msg == "hey Bones! want the rl?", "{msg}");
        assert_eq!(bl.bot_chat_length(cs), 0);

        assert!(bl.bot_reply_chat(cs, "hello sarge", 0, 1, &[Some("x")]));
        let msg = bl.bot_get_chat_message(cs, 256);
        assert!(msg.ends_with(" x"), "{msg}");
        assert!(!bl.bot_reply_chat(cs, "hello bones", 0, 1, &[]));

        let mut s = "fire the rl".to_string();
        bl.bot_replace_synonyms(&mut s, 1);
        assert_eq!(s, "fire the Rocket Launcher");

        // console messages
        bl.bot_queue_console_message(cs, 1, "one");
        bl.bot_queue_console_message(cs, 2, "two");
        assert_eq!(bl.bot_num_console_messages(cs), 2);
        let m = bl.bot_next_console_message(cs).unwrap();
        assert_eq!((m.handle, m.kind, m.text().as_str()), (1, 1, "one"));
        bl.bot_remove_console_message(cs, m.handle);
        assert_eq!(bl.bot_next_console_message(cs).unwrap().text(), "two");
        bl.bot_free_chat_state(cs);
        assert_eq!(bl.chat.free_console_messages, 1024);
        assert_eq!(bl.bot_num_console_messages(cs), 0);
        bl.bot_shutdown_chat_ai();
    }

    #[test]
    fn retail_chat() {
        let Some(imp) = pak_import() else { return };
        let mut imp = imp;
        let mut bl = Botlib::default();
        assert_eq!(bl.bot_setup_chat_ai(&mut imp), BLERR_NOERROR);
        assert!(!bl.chat.synonyms.is_empty());
        assert!(!bl.chat.randomstrings.is_empty());
        assert!(!bl.chat.matchtemplates.is_empty());
        assert!(!bl.chat.replychats.is_empty());

        // MTCONTEXT_ENTERGAME = 2, MSG_ENTERGAME = 2
        let (ok, m) = bl.bot_find_match("Sarge entered the game", 2);
        assert!(ok);
        assert_eq!(m.kind, 2);
        assert_eq!(bl.bot_match_variable(&m, 0, 256), "Sarge");
        // MTCONTEXT_INITIALTEAMCHAT = 4, MSG_HELP = 3
        let (ok, m) = bl.bot_find_match("(Bones): help Sarge", 4);
        assert!(ok, "help template");
        assert_eq!(m.kind, 3);

        let cs = bl.bot_alloc_chat_state();
        bl.bot_set_chat_name(cs, "Sarge", 0);
        bl.bot_set_chat_gender(cs, CHAT_GENDERMALE);
        assert_eq!(bl.bot_load_chat_file(&mut imp, cs, "bots/sarge_t.c", "sarge"), BLERR_NOERROR);
        assert!(bl.bot_num_initial_chats(cs, "game_enter") > 0);
        for _ in 0..20 {
            bl.bot_initial_chat(cs, "game_enter", 0, &[Some("Bones"), Some("Sarge"), Some("q3dm17")]);
            assert!(bl.bot_chat_length(cs) > 0);
            let msg = bl.bot_get_chat_message(cs, 256);
            assert!(!msg.is_empty() && !msg.contains('\u{1}') && !msg.contains('~'), "{msg}");
        }
        // a second state reuses the cached chat
        let cs2 = bl.bot_alloc_chat_state();
        assert_eq!(bl.bot_load_chat_file(&mut imp, cs2, "bots/sarge_t.c", "sarge"), BLERR_NOERROR);
        assert_eq!(bl.chat.chats.iter().flatten().count(), 1);
        bl.bot_shutdown_chat_ai();
    }
}
