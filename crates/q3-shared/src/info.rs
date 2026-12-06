//! Info strings: `\key\value\key\value` (`Info_*` in `q_shared.c`).

use crate::{BIG_INFO_STRING, MAX_INFO_STRING};

/// Iterates over the `(key, value)` pairs of an info string
/// (`Info_NextPair`).
pub fn pairs(s: &str) -> impl Iterator<Item = (&str, &str)> {
    let s = s.strip_prefix('\\').unwrap_or(s);
    let mut parts = s.split('\\');
    std::iter::from_fn(move || {
        let key = parts.next()?;
        if key.is_empty() {
            // a trailing backslash or an empty string ends the iteration
            return None;
        }
        let value = parts.next().unwrap_or("");
        Some((key, value))
    })
}

/// `Info_ValueForKey`: case-insensitive lookup, `""` when missing.
pub fn value_for_key<'a>(s: &'a str, key: &str) -> &'a str {
    let s = s.strip_prefix('\\').unwrap_or(s);
    let mut parts = s.split('\\');
    while let Some(k) = parts.next() {
        let Some(v) = parts.next() else { return "" };
        if k.eq_ignore_ascii_case(key) {
            return v;
        }
    }
    ""
}

/// Removes the first pair whose key matches exactly.
fn remove_key_impl(s: &mut String, key: &str) {
    if key.contains('\\') {
        return;
    }
    let mut start = 0;
    loop {
        let rest = &s[start..];
        let mut p = 0;
        if rest.starts_with('\\') {
            p = 1;
        }
        let Some(kend) = rest[p..].find('\\').map(|i| p + i) else { return };
        let k = &rest[p..kend];
        let vstart = kend + 1;
        let vend = rest[vstart..].find('\\').map_or(rest.len(), |i| vstart + i);
        if k == key {
            s.replace_range(start..start + vend, "");
            return;
        }
        if vend == rest.len() {
            return;
        }
        start += vend;
    }
}

/// Error from a set operation, matching the console messages of the C code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InfoError {
    Backslash,
    Semicolon,
    Quote,
    Overflow,
}

impl std::fmt::Display for InfoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            InfoError::Backslash => "Can't use keys or values with a \\",
            InfoError::Semicolon => "Can't use keys or values with a semicolon",
            InfoError::Quote => "Can't use keys or values with a \"",
            InfoError::Overflow => "Info string length exceeded",
        })
    }
}

fn check_chars(key: &str, value: &str) -> Result<(), InfoError> {
    if key.contains('\\') || value.contains('\\') {
        return Err(InfoError::Backslash);
    }
    if key.contains(';') || value.contains(';') {
        return Err(InfoError::Semicolon);
    }
    if key.contains('"') || value.contains('"') {
        return Err(InfoError::Quote);
    }
    Ok(())
}

/// `Info_RemoveKey`.
pub fn remove_key(s: &mut String, key: &str) {
    remove_key_impl(s, key);
}

/// `Info_SetValueForKey`: the new pair is placed at the front.
pub fn set_value_for_key(s: &mut String, key: &str, value: &str) -> Result<(), InfoError> {
    check_chars(key, value)?;
    remove_key_impl(s, key);
    if value.is_empty() {
        return Ok(());
    }
    let new = format!("\\{key}\\{value}");
    if new.len() + s.len() > MAX_INFO_STRING {
        return Err(InfoError::Overflow);
    }
    s.insert_str(0, &new);
    Ok(())
}

/// `Info_SetValueForKey_Big`: the new pair is appended.
pub fn set_value_for_key_big(s: &mut String, key: &str, value: &str) -> Result<(), InfoError> {
    check_chars(key, value)?;
    remove_key_impl(s, key);
    if value.is_empty() {
        return Ok(());
    }
    let new = format!("\\{key}\\{value}");
    if new.len() + s.len() > BIG_INFO_STRING {
        return Err(InfoError::Overflow);
    }
    s.push_str(&new);
    Ok(())
}

/// `Info_Validate`: info strings may not contain `"` or `;`.
pub fn validate(s: &str) -> bool {
    !s.contains('"') && !s.contains(';')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup() {
        let s = "\\name\\Sarge\\model\\sarge/default";
        assert_eq!(value_for_key(s, "NAME"), "Sarge");
        assert_eq!(value_for_key(s, "model"), "sarge/default");
        assert_eq!(value_for_key(s, "x"), "");
        let p: Vec<_> = pairs(s).collect();
        assert_eq!(p, vec![("name", "Sarge"), ("model", "sarge/default")]);
    }

    #[test]
    fn set_remove() {
        let mut s = String::from("\\a\\1\\b\\2");
        set_value_for_key(&mut s, "a", "3").unwrap();
        assert_eq!(s, "\\a\\3\\b\\2");
        remove_key(&mut s, "b");
        assert_eq!(s, "\\a\\3");
        set_value_for_key_big(&mut s, "c", "4").unwrap();
        assert_eq!(s, "\\a\\3\\c\\4");
        assert_eq!(set_value_for_key(&mut s, "k", "a;b"), Err(InfoError::Semicolon));
        set_value_for_key(&mut s, "a", "").unwrap();
        assert_eq!(s, "\\c\\4");
    }
}
