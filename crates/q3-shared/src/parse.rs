//! Text tokenizer (`COM_Parse`, `COM_ParseExt` and friends).
//!
//! Used for shader scripts, entity strings, configs and menu files.

use crate::MAX_TOKEN_CHARS;

/// A parse session over a text buffer.
///
/// Mirrors the C `char **data_p` cursor: once the end of the text is
/// reached the cursor becomes "null" and [`Parser::at_end`] returns true.
#[derive(Debug, Clone)]
pub struct Parser<'a> {
    data: &'a str,
    pos: Option<usize>,
    /// Number of newlines consumed so far (`com_lines`).
    pub lines: usize,
    name: String,
}

impl<'a> Parser<'a> {
    /// `COM_BeginParseSession` + cursor at the start of `data`.
    pub fn new(name: &str, data: &'a str) -> Self {
        Self { data, pos: Some(0), lines: 0, name: name.to_owned() }
    }

    /// True once the cursor has run off the end (`*data_p == NULL`).
    pub fn at_end(&self) -> bool {
        self.pos.is_none()
    }

    /// The not-yet-parsed remainder of the text.
    pub fn remaining(&self) -> &'a str {
        match self.pos {
            Some(p) => &self.data[p..],
            None => "",
        }
    }

    /// Current byte offset, if not at the end.
    pub fn position(&self) -> Option<usize> {
        self.pos
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// `COM_Parse`: next token, crossing line breaks.
    pub fn parse(&mut self) -> &'a str {
        self.parse_ext(true)
    }

    /// `COM_ParseExt`. Never fails; returns `""` at the end of the data
    /// or, when `allow_line_breaks` is false, at the end of the line.
    pub fn parse_ext(&mut self, allow_line_breaks: bool) -> &'a str {
        let Some(mut p) = self.pos else { return "" };
        let b = self.data.as_bytes();
        let at = |i: usize| b.get(i).copied().unwrap_or(0);
        let mut has_newlines = false;

        let c = loop {
            // skip whitespace
            loop {
                let c = at(p);
                if c > b' ' {
                    break;
                }
                if c == 0 {
                    self.pos = None;
                    return "";
                }
                if c == b'\n' {
                    self.lines += 1;
                    has_newlines = true;
                }
                p += 1;
            }
            if has_newlines && !allow_line_breaks {
                self.pos = Some(p);
                return "";
            }
            let c = at(p);
            if c == b'/' && at(p + 1) == b'/' {
                p += 2;
                while at(p) != 0 && at(p) != b'\n' {
                    p += 1;
                }
            } else if c == b'/' && at(p + 1) == b'*' {
                p += 2;
                while at(p) != 0 && (at(p) != b'*' || at(p + 1) != b'/') {
                    p += 1;
                }
                if at(p) != 0 {
                    p += 2;
                }
            } else {
                break c;
            }
        };

        // quoted string
        if c == b'"' {
            p += 1;
            let start = p;
            while at(p) != b'"' && at(p) != 0 {
                p += 1;
            }
            let tok = limit_token(&self.data[start..p]);
            if at(p) == b'"' {
                p += 1;
            }
            self.pos = Some(p);
            return tok;
        }

        // regular word
        let start = p;
        loop {
            p += 1;
            let c = at(p);
            if c == b'\n' {
                self.lines += 1;
            }
            if c <= 32 {
                break;
            }
        }
        // the C code counts the terminating newline here and again when
        // skipping whitespace on the next call; keep that behaviour so
        // line numbers in error messages match the original
        let tok = &self.data[start..p];
        self.pos = Some(p);
        if tok.len() >= MAX_TOKEN_CHARS { "" } else { tok }
    }

    /// `COM_MatchToken`: the next token must equal `expected`.
    pub fn match_token(&mut self, expected: &str) -> Result<(), String> {
        let tok = self.parse();
        if tok == expected {
            Ok(())
        } else {
            Err(format!("MatchToken: {tok} != {expected}"))
        }
    }

    /// `SkipBracedSection`: the next token should be `{`; skips to the
    /// matching `}`.
    pub fn skip_braced_section(&mut self) {
        let mut depth = 0i32;
        loop {
            match self.parse_ext(true) {
                "{" => depth += 1,
                "}" => depth -= 1,
                _ => {}
            }
            if depth == 0 || self.at_end() {
                break;
            }
        }
    }

    /// `SkipRestOfLine`.
    pub fn skip_rest_of_line(&mut self) {
        let Some(mut p) = self.pos else { return };
        let b = self.data.as_bytes();
        while p < b.len() {
            let c = b[p];
            p += 1;
            if c == 0 {
                break;
            }
            if c == b'\n' {
                self.lines += 1;
                break;
            }
        }
        self.pos = Some(p);
    }

    /// `Parse1DMatrix`: `( a b c ... )`.
    pub fn parse_1d_matrix(&mut self, out: &mut [f32]) -> Result<(), String> {
        self.match_token("(")?;
        for v in out.iter_mut() {
            *v = crate::strings::atof(self.parse());
        }
        self.match_token(")")
    }

    /// `Parse2DMatrix`: `( ( ... ) ( ... ) )`, `out` is `y` rows of `x`.
    pub fn parse_2d_matrix(&mut self, y: usize, x: usize, out: &mut [f32]) -> Result<(), String> {
        self.match_token("(")?;
        for row in out.chunks_mut(x).take(y) {
            self.parse_1d_matrix(row)?;
        }
        self.match_token(")")
    }

    /// `Parse3DMatrix`.
    pub fn parse_3d_matrix(
        &mut self,
        z: usize,
        y: usize,
        x: usize,
        out: &mut [f32],
    ) -> Result<(), String> {
        self.match_token("(")?;
        for plane in out.chunks_mut(x * y).take(z) {
            self.parse_2d_matrix(y, x, plane)?;
        }
        self.match_token(")")
    }

    /// `COM_ParseError`.
    pub fn error(&self, msg: &str) {
        crate::com_printf!("ERROR: {}, line {}: {}\n", self.name, self.lines, msg);
    }

    /// `COM_ParseWarning`.
    pub fn warning(&self, msg: &str) {
        crate::com_printf!("WARNING: {}, line {}: {}\n", self.name, self.lines, msg);
    }
}

/// Quoted tokens keep only their first `MAX_TOKEN_CHARS - 1` bytes.
fn limit_token(s: &str) -> &str {
    if s.len() < MAX_TOKEN_CHARS {
        return s;
    }
    let mut end = MAX_TOKEN_CHARS - 1;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// `COM_Compress`: strips comments and collapses whitespace, keeping
/// quoted strings intact.
pub fn compress(data: &str) -> String {
    let b = data.as_bytes();
    let at = |i: usize| b.get(i).copied().unwrap_or(0);
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let (mut newline, mut whitespace) = (false, false);
    let mut i = 0;
    while i < b.len() && b[i] != 0 {
        let c = b[i];
        if c == b'/' && at(i + 1) == b'/' {
            while at(i) != 0 && at(i) != b'\n' {
                i += 1;
            }
        } else if c == b'/' && at(i + 1) == b'*' {
            while at(i) != 0 && (at(i) != b'*' || at(i + 1) != b'/') {
                i += 1;
            }
            if at(i) != 0 {
                i += 2;
            }
        } else if c == b'\n' || c == b'\r' {
            newline = true;
            i += 1;
        } else if c == b' ' || c == b'\t' {
            whitespace = true;
            i += 1;
        } else {
            if newline {
                out.push(b'\n');
                newline = false;
                whitespace = false;
            }
            if whitespace {
                out.push(b' ');
                whitespace = false;
            }
            if c == b'"' {
                out.push(c);
                i += 1;
                while at(i) != 0 && at(i) != b'"' {
                    out.push(b[i]);
                    i += 1;
                }
                if at(i) == b'"' {
                    out.push(b'"');
                    i += 1;
                }
            } else {
                out.push(c);
                i += 1;
            }
        }
    }
    // only ASCII bytes were removed, so the result is still valid UTF-8
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens() {
        let mut p = Parser::new("t", "  foo \"bar baz\" // c\n /* x */ qux\nlast");
        assert_eq!(p.parse(), "foo");
        assert_eq!(p.parse(), "bar baz");
        assert_eq!(p.parse(), "qux");
        assert_eq!(p.parse_ext(false), "");
        assert!(!p.at_end());
        assert_eq!(p.parse(), "last");
        assert_eq!(p.parse(), "");
        assert!(p.at_end());
    }

    #[test]
    fn braces() {
        let mut p = Parser::new("t", "{ a { b } c } next");
        p.skip_braced_section();
        assert_eq!(p.parse(), "next");
    }

    #[test]
    fn matrix() {
        let mut p = Parser::new("t", "( ( 1 2 ) ( 3 4 ) )");
        let mut m = [0.0; 4];
        p.parse_2d_matrix(2, 2, &mut m).unwrap();
        assert_eq!(m, [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn compress_text() {
        assert_eq!(compress("a  b // x\n\n c \"q  q\""), "a b\nc \"q  q\"");
    }
}
