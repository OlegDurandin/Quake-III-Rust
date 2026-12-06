//! Command buffer, tokenizer and command registry (`cmd.c`).
//!
//! The registry is generic over the handler type so the engine can store
//! closures that receive the whole engine state; lower layers only provide
//! the mechanics.

use q3_shared::{MAX_STRING_TOKENS, com_printf};

pub const MAX_CMD_BUFFER: usize = 16384;
pub const MAX_CMD_LINE: usize = 1024;

/// The command text buffer (`cmd_text`) and `wait` state.
#[derive(Debug, Default)]
pub struct CommandBuffer {
    text: String,
    wait: i32,
}

impl CommandBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Cbuf_AddText`: adds text at the end, no newline is added.
    pub fn add_text(&mut self, text: &str) {
        if self.text.len() + text.len() >= MAX_CMD_BUFFER {
            com_printf!("Cbuf_AddText: overflow\n");
            return;
        }
        self.text.push_str(text);
    }

    /// `Cbuf_InsertText`: adds text right after the current command,
    /// followed by a newline.
    pub fn insert_text(&mut self, text: &str) {
        if text.len() + 1 + self.text.len() > MAX_CMD_BUFFER {
            com_printf!("Cbuf_InsertText overflowed\n");
            return;
        }
        self.text.insert(0, '\n');
        self.text.insert_str(0, text);
    }

    /// `wait [n]`: delays the rest of the buffer by `n` frames.
    pub fn set_wait(&mut self, frames: i32) {
        self.wait = frames;
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Takes the next command line out of the buffer, honouring `wait`.
    /// This is the body of the `Cbuf_Execute` loop: the caller executes each
    /// line before asking for the next one, because commands such as `exec`
    /// insert text at the front of the buffer.
    pub fn next_line(&mut self) -> Option<String> {
        if self.text.is_empty() {
            return None;
        }
        if self.wait > 0 {
            // skip out while text still remains in buffer, leaving it for
            // the next frame
            self.wait -= 1;
            return None;
        }
        // find a \n or ; line break, not inside quotes
        let bytes = self.text.as_bytes();
        let mut quotes = 0;
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'"' => quotes += 1,
                b';' if quotes & 1 == 0 => break,
                b'\n' | b'\r' => break,
                _ => {}
            }
            i += 1;
        }
        let mut line_end = i.min(MAX_CMD_LINE - 1);
        while !self.text.is_char_boundary(line_end) {
            line_end -= 1;
        }
        let line = self.text[..line_end].to_owned();
        // delete the text and the separator
        let consumed = if i == self.text.len() { i } else { i + 1 };
        self.text.drain(..consumed);
        Some(line)
    }
}

/// A tokenized command line (`Cmd_TokenizeString`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CmdArgs {
    argv: Vec<String>,
    /// The original, untokenized text (`Cmd_Cmd`).
    raw: String,
}

impl CmdArgs {
    /// Parses `text` into tokens. Handles quoted strings and `//` and
    /// `/* */` comments; there is no escape for `"`.
    pub fn tokenize(text: &str) -> Self {
        let mut argv = Vec::new();
        let b = text.as_bytes();
        let at = |i: usize| b.get(i).copied().unwrap_or(0);
        let mut p = 0;
        'outer: loop {
            if argv.len() == MAX_STRING_TOKENS {
                break; // this is usually something malicious
            }
            loop {
                // skip whitespace
                while at(p) != 0 && at(p) <= b' ' {
                    p += 1;
                }
                if at(p) == 0 {
                    break 'outer;
                }
                if at(p) == b'/' && at(p + 1) == b'/' {
                    break 'outer;
                }
                if at(p) == b'/' && at(p + 1) == b'*' {
                    while at(p) != 0 && (at(p) != b'*' || at(p + 1) != b'/') {
                        p += 1;
                    }
                    if at(p) == 0 {
                        break 'outer;
                    }
                    p += 2;
                } else {
                    break;
                }
            }
            if at(p) == b'"' {
                p += 1;
                let start = p;
                while at(p) != 0 && at(p) != b'"' {
                    p += 1;
                }
                argv.push(text[start..p].to_owned());
                if at(p) == 0 {
                    break;
                }
                p += 1;
                continue;
            }
            let start = p;
            while at(p) > b' ' {
                if at(p) == b'"' || (at(p) == b'/' && (at(p + 1) == b'/' || at(p + 1) == b'*')) {
                    break;
                }
                p += 1;
            }
            argv.push(text[start..p].to_owned());
            if at(p) == 0 {
                break;
            }
        }
        let raw = q3_shared::strings::truncate(text, q3_shared::BIG_INFO_STRING - 1).to_owned();
        Self { argv, raw }
    }

    /// `Cmd_Argc`.
    pub fn argc(&self) -> usize {
        self.argv.len()
    }

    /// `Cmd_Argv`: `""` when out of range.
    pub fn argv(&self, i: usize) -> &str {
        self.argv.get(i).map_or("", String::as_str)
    }

    pub fn as_slice(&self) -> &[String] {
        &self.argv
    }

    /// `Cmd_Args`: arguments 1.. joined by spaces.
    pub fn args(&self) -> String {
        self.args_from(1)
    }

    /// `Cmd_ArgsFrom`.
    pub fn args_from(&self, from: usize) -> String {
        self.argv.get(from..).map(|a| a.join(" ")).unwrap_or_default()
    }

    /// `Cmd_Cmd`: the original command text.
    pub fn raw(&self) -> &str {
        &self.raw
    }
}

/// Registered commands. A `None` handler marks a command implemented by a
/// game module (cgame, game or ui): it is known for completion and passed on.
#[derive(Debug)]
pub struct CommandRegistry<H> {
    commands: Vec<(String, Option<H>)>,
}

impl<H> Default for CommandRegistry<H> {
    fn default() -> Self {
        Self { commands: Vec::new() }
    }
}

/// Result of looking up a command name.
pub enum Lookup<'a, H> {
    /// An engine command.
    Handler(&'a H),
    /// A command forwarded to a game module.
    Forward,
    /// Not a registered command.
    NotFound,
}

impl<H> CommandRegistry<H> {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Cmd_AddCommand`. Re-adding an existing name prints a warning, except
    /// for completion-only (`None`) commands which are silently doubled.
    pub fn add(&mut self, name: &str, handler: Option<H>) {
        if self.commands.iter().any(|(n, _)| n == name) {
            if handler.is_some() {
                com_printf!("Cmd_AddCommand: {} already defined\n", name);
            }
            return;
        }
        self.commands.push((name.to_owned(), handler));
    }

    /// `Cmd_RemoveCommand`.
    pub fn remove(&mut self, name: &str) {
        if let Some(i) = self.commands.iter().position(|(n, _)| n == name) {
            self.commands.remove(i);
        }
    }

    /// Case-insensitive lookup, as `Cmd_ExecuteString` does.
    pub fn lookup(&self, name: &str) -> Lookup<'_, H> {
        match self.commands.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
            Some((_, Some(h))) => Lookup::Handler(h),
            Some((_, None)) => Lookup::Forward,
            None => Lookup::NotFound,
        }
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.commands.iter().map(|(n, _)| n.as_str())
    }

    /// `cmdlist [filter]`.
    pub fn list(&self, filter: Option<&str>) {
        let mut n = 0;
        for name in self.names() {
            if let Some(f) = filter {
                if !q3_shared::strings::filter(f, name, false) {
                    continue;
                }
            }
            com_printf!("{}\n", name);
            n += 1;
        }
        com_printf!("{} commands\n", n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenize() {
        let a = CmdArgs::tokenize("bind g \"say hi there\" // comment");
        assert_eq!(a.as_slice(), &["bind", "g", "say hi there"]);
        assert_eq!(a.args(), "g say hi there");
        let a = CmdArgs::tokenize("a/*x*/b \"c");
        assert_eq!(a.as_slice(), &["a", "b", "c"]);
        assert_eq!(a.argv(9), "");
        let a = CmdArgs::tokenize("connect\"x\"");
        assert_eq!(a.as_slice(), &["connect", "x"]);
    }

    #[test]
    fn buffer() {
        let mut b = CommandBuffer::new();
        b.add_text("echo a; echo \"b;c\"\nwait\n");
        assert_eq!(b.next_line().as_deref(), Some("echo a"));
        b.insert_text("exec x");
        assert_eq!(b.next_line().as_deref(), Some("exec x"));
        assert_eq!(b.next_line().as_deref(), Some(" echo \"b;c\""));
        b.set_wait(1);
        assert_eq!(b.next_line(), None);
        assert_eq!(b.next_line().as_deref(), Some("wait"));
        assert_eq!(b.next_line(), None);
    }

    #[test]
    fn registry() {
        let mut r: CommandRegistry<u32> = CommandRegistry::new();
        r.add("quit", Some(1));
        r.add("+scores", None);
        assert!(matches!(r.lookup("QUIT"), Lookup::Handler(&1)));
        assert!(matches!(r.lookup("+scores"), Lookup::Forward));
        r.remove("quit");
        assert!(matches!(r.lookup("quit"), Lookup::NotFound));
    }
}
