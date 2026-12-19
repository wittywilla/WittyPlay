//! Small shared helpers: the hand-written matchers that stand in for the Go's regular expressions,
//! and serde helpers.

use serde::{Deserialize, Deserializer};

/// Reads `null` as the type's default, as Go's decoder leaves a field alone on `null`.
pub(crate) fn nn<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// True when the value is its type's default, to leave it out of the JSON (Go's `omitempty`).
pub(crate) fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

fn all(s: &str, f: impl Fn(u8) -> bool) -> bool {
    s.bytes().all(f)
}

/// `^[a-z0-9][a-z0-9-]{0,39}$`
pub(crate) fn is_case_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && all(&s[1..], |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// `^[a-z0-9][a-z0-9_-]{0,31}$`
pub(crate) fn is_console_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && all(&s[1..], |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

/// `^[A-Za-z0-9_.:-]{1,64}$`
pub(crate) fn is_id(s: &str) -> bool {
    (1..=64).contains(&s.len()) && all(s, |c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
}

/// Exactly `n` hexadecimal digits.
pub(crate) fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && all(s, |c| c.is_ascii_hexdigit())
}

/// `^\d{4}(-\d{2}(-\d{2})?)?$`
pub(crate) fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    let d = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    match b.len() {
        4 => d(0..4),
        7 => d(0..4) && b[4] == b'-' && d(5..7),
        10 => d(0..4) && b[4] == b'-' && d(5..7) && b[7] == b'-' && d(8..10),
        _ => false,
    }
}

/// `\d{1,2}(\.\d{1,3})?`
fn ratio_part(s: &str) -> bool {
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s, None),
    };
    (1..=2).contains(&int.len())
        && all(int, |c| c.is_ascii_digit())
        && frac.is_none_or(|f| (1..=3).contains(&f.len()) && all(f, |c| c.is_ascii_digit()))
}

/// `^(\d{1,2}(\.\d{1,3})?:\d{1,2}(\.\d{1,3})?|core|stretch|square)$`
pub(crate) fn is_aspect(s: &str) -> bool {
    if matches!(s, "core" | "stretch" | "square") {
        return true;
    }
    s.split_once(':').is_some_and(|(a, b)| ratio_part(a) && ratio_part(b))
}

/// `^[A-Za-z0-9_.-]{1,96}$`
pub(crate) fn is_option_key(s: &str) -> bool {
    (1..=96).contains(&s.len()) && all(s, |c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

/// `^[A-Za-z0-9][A-Za-z0-9 _.+-]{0,99}$`
pub(crate) fn is_simple_name(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 100 && b[0].is_ascii_alphanumeric() && all(&s[1..], |c| c.is_ascii_alphanumeric() || b" _.+-".contains(&c))
}

/// `^[A-Za-z][A-Za-z0-9]{0,31}$`
pub(crate) fn is_key(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 32 && b[0].is_ascii_alphabetic() && all(&s[1..], |c| c.is_ascii_alphanumeric())
}

/// Whether `v` is one of `list`.
pub(crate) fn one_of(v: &str, list: &[&str]) -> bool {
    list.contains(&v)
}
