//! String helpers from `q_shared.c` and `common.c`.

/// The colour escape character.
pub const COLOR_ESCAPE: char = '^';

pub const S_COLOR_BLACK: &str = "^0";
pub const S_COLOR_RED: &str = "^1";
pub const S_COLOR_GREEN: &str = "^2";
pub const S_COLOR_YELLOW: &str = "^3";
pub const S_COLOR_BLUE: &str = "^4";
pub const S_COLOR_CYAN: &str = "^5";
pub const S_COLOR_MAGENTA: &str = "^6";
pub const S_COLOR_WHITE: &str = "^7";

/// `Q_IsColorString`: true if `s` starts with `^` followed by a non-`^`.
pub fn is_color_string(s: &[char]) -> bool {
    s.len() >= 2 && s[0] == COLOR_ESCAPE && s[1] != COLOR_ESCAPE
}

/// `ColorIndex`.
pub fn color_index(c: char) -> usize {
    ((c as u32).wrapping_sub('0' as u32) & 7) as usize
}

/// `Q_stricmp` as an equality test.
pub fn eq_nocase(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// `Q_stricmp`: case-insensitive ordering (ASCII case folding).
pub fn cmp_nocase(a: &str, b: &str) -> std::cmp::Ordering {
    let a = a.chars().map(|c| c.to_ascii_lowercase());
    let b = b.chars().map(|c| c.to_ascii_lowercase());
    a.cmp(b)
}

/// `Q_stricmpn` as an equality test of the first `n` characters.
pub fn eq_nocase_n(a: &str, b: &str, n: usize) -> bool {
    let a = a.chars().take(n).map(|c| c.to_ascii_lowercase());
    let b = b.chars().take(n).map(|c| c.to_ascii_lowercase());
    a.eq(b)
}

/// Truncates `s` to at most `max_chars` characters (`Q_strncpyz` with a
/// buffer of `max_chars + 1`).
pub fn truncate(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// `COM_SkipPath`: the part after the last `/`.
pub fn skip_path(path: &str) -> &str {
    match path.rfind('/') {
        Some(i) => &path[i + 1..],
        None => path,
    }
}

/// `COM_StripExtension`: everything before the *first* `.`.
pub fn strip_extension(path: &str) -> &str {
    match path.find('.') {
        Some(i) => &path[..i],
        None => path,
    }
}

/// `COM_DefaultExtension`: appends `ext` (including the dot) if the last
/// path component has no extension.
pub fn default_extension(path: &str, ext: &str) -> String {
    let last = skip_path(path);
    if last.contains('.') {
        path.to_owned()
    } else {
        format!("{path}{ext}")
    }
}

/// `Q_PrintStrlen`: length not counting colour escapes.
pub fn print_strlen(s: &str) -> usize {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut len = 0;
    while i < chars.len() {
        if is_color_string(&chars[i..]) {
            i += 2;
            continue;
        }
        i += 1;
        len += 1;
    }
    len
}

/// `Q_CleanStr`: removes colour escapes and non-printable characters.
pub fn clean_str(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if is_color_string(&chars[i..]) {
            i += 2;
            continue;
        }
        let c = chars[i];
        if (' '..='~').contains(&c) {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// `Com_StringContains`: index (in chars) of `needle` in `hay`.
fn string_contains(hay: &[char], needle: &[char], case_sensitive: bool) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| {
        needle.iter().zip(&hay[i..]).all(|(&n, &h)| {
            if case_sensitive {
                n == h
            } else {
                n.to_ascii_uppercase() == h.to_ascii_uppercase()
            }
        })
    })
}

/// `Com_Filter`: wildcard match supporting `*`, `?` and `[...]` sets.
pub fn filter(filter: &str, name: &str, case_sensitive: bool) -> bool {
    let f: Vec<char> = filter.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let eq = |a: char, b: char| {
        if case_sensitive {
            a == b
        } else {
            a.to_ascii_uppercase() == b.to_ascii_uppercase()
        }
    };
    let fc = |i: usize| f.get(i).copied().unwrap_or('\0');
    let nc = |i: usize| n.get(i).copied().unwrap_or('\0');
    let (mut fi, mut ni) = (0usize, 0usize);
    while fi < f.len() {
        match f[fi] {
            '*' => {
                fi += 1;
                let start = fi;
                while fi < f.len() && f[fi] != '*' && f[fi] != '?' {
                    fi += 1;
                }
                let lit = &f[start..fi];
                if !lit.is_empty() {
                    let rest = n.get(ni..).unwrap_or(&[]);
                    match string_contains(rest, lit, case_sensitive) {
                        Some(p) => ni += p + lit.len(),
                        None => return false,
                    }
                }
            }
            '?' => {
                fi += 1;
                ni += 1;
            }
            '[' if fc(fi + 1) == '[' => fi += 1,
            '[' => {
                fi += 1;
                let mut found = false;
                while fi < f.len() && !found {
                    if fc(fi) == ']' && fc(fi + 1) != ']' {
                        break;
                    }
                    if fc(fi + 1) == '-'
                        && fc(fi + 2) != '\0'
                        && (fc(fi + 2) != ']' || fc(fi + 3) == ']')
                    {
                        let (lo, hi, c) = if case_sensitive {
                            (fc(fi), fc(fi + 2), nc(ni))
                        } else {
                            (
                                fc(fi).to_ascii_uppercase(),
                                fc(fi + 2).to_ascii_uppercase(),
                                nc(ni).to_ascii_uppercase(),
                            )
                        };
                        if c >= lo && c <= hi {
                            found = true;
                        }
                        fi += 3;
                    } else {
                        if eq(fc(fi), nc(ni)) {
                            found = true;
                        }
                        fi += 1;
                    }
                }
                if !found {
                    return false;
                }
                while fi < f.len() {
                    if fc(fi) == ']' && fc(fi + 1) != ']' {
                        break;
                    }
                    fi += 1;
                }
                fi += 1;
                ni += 1;
            }
            c => {
                if !eq(c, nc(ni)) {
                    return false;
                }
                fi += 1;
                ni += 1;
            }
        }
    }
    true
}

/// `Com_FilterPath`: like [`filter`] with `\` and `:` treated as `/`.
pub fn filter_path(filt: &str, name: &str, case_sensitive: bool) -> bool {
    let norm = |s: &str| -> String {
        truncate(s, crate::MAX_QPATH - 1)
            .chars()
            .map(|c| if c == '\\' || c == ':' { '/' } else { c })
            .collect()
    };
    filter(&norm(filt), &norm(name), case_sensitive)
}

/// C `atoi`: leading whitespace, optional sign, digits; 0 on failure.
pub fn atoi(s: &str) -> i32 {
    let s = s.trim_start();
    let (neg, digits) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let mut v: i64 = 0;
    for b in digits.bytes() {
        if !b.is_ascii_digit() {
            break;
        }
        v = v * 10 + i64::from(b - b'0');
        if v > i64::from(u32::MAX) {
            break;
        }
    }
    let v = if neg { -v } else { v };
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// C `atof`: parses the longest valid floating point prefix; 0 on failure.
pub fn atof(s: &str) -> f32 {
    let s = s.trim_start();
    let b = s.as_bytes();
    let mut end = 0;
    if end < b.len() && (b[end] == b'+' || b[end] == b'-') {
        end += 1;
    }
    let mut seen_digit = false;
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
        seen_digit = true;
    }
    if end < b.len() && b[end] == b'.' {
        end += 1;
        while end < b.len() && b[end].is_ascii_digit() {
            end += 1;
            seen_digit = true;
        }
    }
    if !seen_digit {
        return 0.0;
    }
    if end < b.len() && (b[end] == b'e' || b[end] == b'E') {
        let mut e = end + 1;
        if e < b.len() && (b[e] == b'+' || b[e] == b'-') {
            e += 1;
        }
        let digits_start = e;
        while e < b.len() && b[e].is_ascii_digit() {
            e += 1;
        }
        if e > digits_start {
            end = e;
        }
    }
    s[..end].parse::<f64>().map(|v| v as f32).unwrap_or(0.0)
}

/// Formats a float the way `Cvar_SetValue` does: `%i` when integral,
/// otherwise `%f`.
pub fn float_to_cvar_string(v: f32) -> String {
    if v == (v as i32) as f32 {
        format!("{}", v as i32)
    } else {
        format!("{v:.6}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(skip_path("maps/q3dm1.bsp"), "q3dm1.bsp");
        assert_eq!(strip_extension("maps/q3dm1.bsp"), "maps/q3dm1");
        assert_eq!(default_extension("autoexec", ".cfg"), "autoexec.cfg");
        assert_eq!(default_extension("a.b/c", ".cfg"), "a.b/c.cfg");
        assert_eq!(default_extension("x.cfg", ".cfg"), "x.cfg");
    }

    #[test]
    fn filters() {
        assert!(filter("*.pk3", "pak0.pk3", false));
        assert!(!filter("*.pk3", "pak0.zip", false));
        assert!(filter("pak?.PK3", "pak3.pk3", false));
        assert!(filter("[a-c]x", "bx", true));
        assert!(!filter("[a-c]x", "dx", true));
        assert!(filter("cl_*", "cl_running", false));
    }

    #[test]
    fn numbers() {
        assert_eq!(atoi("  42abc"), 42);
        assert_eq!(atoi("-7"), -7);
        assert_eq!(atoi("x"), 0);
        assert_eq!(atof("1.5e2x"), 150.0);
        assert_eq!(atof(".5"), 0.5);
        assert_eq!(atof("abc"), 0.0);
        assert_eq!(float_to_cvar_string(3.0), "3");
        assert_eq!(float_to_cvar_string(0.25), "0.250000");
    }

    #[test]
    fn colors() {
        assert_eq!(clean_str("^1Red^7Name\x01"), "RedName");
        assert_eq!(print_strlen("^1ab"), 2);
    }
}
