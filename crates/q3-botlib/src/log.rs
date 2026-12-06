//! The botlib log file.
//!
//! Port of `code/botlib/l_log.c`. Instead of a `FILE *` the log keeps its
//! text in memory and writes the whole file through
//! [`BotImport::write_file`] on [`BotLog::flush`] and [`BotLog::close`]
//! (the engine's file writes are whole-file). C flushed after every
//! write; here the caller decides when, since each flush rewrites the
//! file. `Log_FilePointer` has no equivalent; [`BotLog::is_open`] answers
//! the "is there a log" question it was used for.

use crate::libvar::LibVars;
use crate::{BotImport, PRT_ERROR, PRT_MESSAGE, bot_print};

/// `logfile_t`.
#[derive(Debug, Clone, Default)]
pub struct BotLog {
    /// Name of the open log, `None` when closed.
    filename: Option<String>,
    /// Everything written since the log was opened.
    text: String,
    /// Number of time-stamped writes.
    numwrites: i32,
}

impl BotLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Log_Open`: starts a log named `filename` if the `log` library
    /// variable is set.
    pub fn open(&mut self, libvars: &mut LibVars, filename: &str) {
        if libvars.value("log", "0") == 0.0 {
            return;
        }
        if filename.is_empty() {
            bot_print!(PRT_MESSAGE, "openlog <filename>\n");
            return;
        }
        if let Some(f) = &self.filename {
            bot_print!(PRT_ERROR, "log file {f} is already opened\n");
            return;
        }
        self.filename = Some(filename.to_string());
        self.text.clear();
        self.numwrites = 0;
        bot_print!(PRT_MESSAGE, "Opened log {filename}\n");
    }

    /// `Log_Close`: writes the log out and closes it.
    pub fn close(&mut self, imp: &mut dyn BotImport) {
        let Some(name) = self.filename.clone() else { return };
        if !imp.write_file(&name, self.text.as_bytes()) {
            bot_print!(PRT_ERROR, "can't close log file {name}\n");
            return;
        }
        self.filename = None;
        self.text.clear();
        bot_print!(PRT_MESSAGE, "Closed log {name}\n");
    }

    /// `Log_Shutdown`.
    pub fn shutdown(&mut self, imp: &mut dyn BotImport) {
        if self.is_open() {
            self.close(imp);
        }
    }

    /// Whether a log is open (`Log_FilePointer() != NULL`).
    pub fn is_open(&self) -> bool {
        self.filename.is_some()
    }

    /// The text written so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// `Log_Write`: appends `text` as is.
    pub fn write(&mut self, text: &str) {
        if self.is_open() {
            self.text.push_str(text);
        }
    }

    /// `Log_WriteTimeStamped`: appends `text` after the write count and
    /// the botlib time (`botlibglobals.time`, in seconds), ending the line
    /// with CR LF. As in C the hour, minute and second fields are totals,
    /// not wrapped.
    pub fn write_time_stamped(&mut self, time: f32, text: &str) {
        if !self.is_open() {
            return;
        }
        let centis = ((time * 100.0) as i32).wrapping_sub((time as i32).wrapping_mul(100));
        self.text.push_str(&format!(
            "{}   {:02}:{:02}:{:02}:{:02}   {}\r\n",
            self.numwrites,
            (time / 60.0 / 60.0) as i32,
            (time / 60.0) as i32,
            time as i32,
            centis,
            text
        ));
        self.numwrites += 1;
    }

    /// `Log_Flush`: writes the log file as it is now.
    pub fn flush(&mut self, imp: &mut dyn BotImport) {
        if let Some(name) = &self.filename {
            imp.write_file(name, self.text.as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::precomp::testimport::MemImport;

    #[test]
    fn log_lifecycle() {
        let mut imp = MemImport::default();
        let mut vars = LibVars::new();
        let mut log = BotLog::new();
        log.open(&mut vars, "bot.log");
        assert!(!log.is_open(), "log libvar is off");
        vars.set("log", "1");
        log.open(&mut vars, "bot.log");
        assert!(log.is_open());
        log.write("hello ");
        log.write_time_stamped(3725.5, "msg");
        log.flush(&mut imp);
        assert_eq!(imp.written["bot.log"], b"hello 0   01:62:3725:50   msg\r\n");
        log.write("x");
        log.close(&mut imp);
        assert!(!log.is_open());
        assert!(imp.written["bot.log"].ends_with(b"x"));
        log.write("ignored");
        assert_eq!(log.text(), "");
    }
}
