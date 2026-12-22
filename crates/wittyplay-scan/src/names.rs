//! Working out what a file name means: a game's title, and what two names of one game have in
//! common. Moved from the server with the scan (its gamemeta names and library titles).

use std::sync::LazyLock;

use regex::Regex;
use unicode_general_category::{GeneralCategory as G, get_general_category};

use crate::detect::consoles;
use wittyplay_core::paths;

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap_or_else(|e| panic!("pattern {p}: {e}"))
}

static TAG_RE: LazyLock<Regex> = LazyLock::new(|| re(r"(?-u:\s)*[\(\[][^\)\]]*[\)\]]"));
static DISC_RE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)[\t\n\x0C\r _-]*(?-u:\b)(?:dis[ck]|cd|side)[\t\n\x0C\r _-]*(?:[0-9]+|[a-d])(?:(?-u:\s)*of(?-u:\s)*[0-9]+)?(?-u:\b)")
});
static SPACES_RE: LazyLock<Regex> = LazyLock::new(|| re(r"(?-u:\s)+"));
/// A Nintendo product code: KTR-P-CAFE, NTR-AZEE-USA.
static PRODUCT_CODE_RE: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:CTR|KTR|TWL|NTR|AGB|CGB|DMG|NUS)-[A-Z0-9]{1,4}-[A-Z0-9]{2,4}$"));
/// 000400000F700100 at the front of a name.
static TITLE_ID_RE: LazyLock<Regex> = LazyLock::new(|| re(r"^[0-9A-Fa-f]{16}(?-u:\s)+"));
/// "Mega Game Rev PRG1", "Mega Game v1.0".
static REVISION_TAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?-u:\s)+(?:Rev\.?(?-u:\s)*(?:PRG)?[0-9A-Z][0-9A-Za-z.]*|v[0-9]+\.[0-9]+[a-z]?)$"));
/// A product code left in a file name: SLUS-00594, scus_941.63, SLES 12345.
static SERIAL_NAME_RE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?-u:\b)(SL[UEPK][SM]|SC[UEPK][SM]|SCED|SLED|SLPM|PAPX|PBPX|ULUS|ULES|ULJS|ULJM|UCUS|UCES|UCJS|NPUG|NPEG|NPJG)[-_ ]?([0-9]{3})[-_. ]?([0-9]{2})(?-u:\b)",
    )
});

/// What sets of cartridges write for a region.
fn region_letters(t: &str) -> Option<&'static str> {
    Some(match t {
        "U" => "USA",
        "J" => "Japan",
        "E" => "Europe",
        "W" => "World",
        "G" => "Germany",
        "F" => "France",
        "S" => "Spain",
        "I" => "Italy",
        "JU" => "Japan, USA",
        "UE" => "USA, Europe",
        "JE" => "Japan, Europe",
        "JUE" => "Japan, USA, Europe",
        "A" => "Australia",
        "K" => "Korea",
        "C" => "China",
        _ => return None,
    })
}

/// Splits a file's base name into the game's title and what else the name says, e.g. "Mega Game,
/// The (USA) (Rev 1)" -> "The Mega Game", "USA, Rev 1".
pub fn clean_name(base: &str) -> (String, String) {
    let mut found: Vec<String> = Vec::new();
    for m in TAG_RE.find_iter(base) {
        let mut t = m.as_str().trim().trim_matches(|c| matches!(c, '(' | ')' | '[' | ']')).to_string();
        if PRODUCT_CODE_RE.is_match(&t) {
            continue; // a serial says nothing to a person
        }
        if let Some(long) = region_letters(&t) {
            t = long.to_string();
        }
        if !t.is_empty() && t != "!" {
            found.push(t);
        }
    }
    let mut title = TAG_RE.replace_all(base, "").trim().to_string();
    title = title.replace('_', " ").trim().to_string();
    // A 3DS title's id is often left at the front of its name.
    title = TITLE_ID_RE.replace(&title, "").into_owned();
    // Some lists write a revision after the name, with no brackets.
    if let Some(m) = REVISION_TAIL_RE.find(&title) {
        found.push(m.as_str().trim().to_string());
        title = title[..m.start()].trim().to_string();
    }
    for art in ["The", "A", "An"] {
        if let Some(s) = title.strip_suffix(&format!(", {art}")) {
            title = format!("{art} {s}");
            break;
        }
        if let Some((a, b)) = title.split_once(&format!(", {art} - ")) {
            title = format!("{art} {a} - {b}");
            break;
        }
    }
    if title.is_empty() {
        title = base.to_string();
    }
    (title, found.join(", "))
}

/// Takes off what no database calls a game: which disc this is, and a product code left in the
/// name. "Dashes-for-spaces" names become words.
pub fn search_title(title: &str) -> String {
    let mut t = DISC_RE.replace_all(title, "").into_owned();
    t = SERIAL_NAME_RE.replace_all(&t, "").into_owned();
    if !t.contains(' ') && t.matches('-').count() > 0 {
        t = t.replace('-', " ");
    }
    t = SPACES_RE.replace_all(&t, " ").into_owned();
    let t = t.trim_matches(|c| matches!(c, ' ' | '-' | '_' | '.' | ',')).to_string();
    if t.is_empty() { title.to_string() } else { t }
}

/// Covers what game names actually use. Anything else is kept as it is, so a Japanese title still
/// matches itself.
fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => out.push('a'),
            'æ' => out.push_str("ae"),
            'ç' => out.push('c'),
            'é' | 'è' | 'ê' | 'ë' | 'ē' => out.push('e'),
            'í' | 'ì' | 'î' | 'ï' | 'ī' => out.push('i'),
            'ñ' => out.push('n'),
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => out.push('o'),
            'œ' => out.push_str("oe"),
            'ß' => out.push_str("ss"),
            'ú' | 'ù' | 'û' | 'ü' | 'ū' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            '&' | '+' => out.push_str(" and "),
            '\'' | '’' | '`' | '.' => {}
            c => out.push(c),
        }
    }
    out
}

fn roman(w: &str) -> Option<&'static str> {
    Some(match w {
        "ii" => "2",
        "iii" => "3",
        "iv" => "4",
        "v" => "5",
        "vi" => "6",
        "vii" => "7",
        "viii" => "8",
        "ix" => "9",
        "x" => "10",
        "xi" => "11",
        "xii" => "12",
        "xiii" => "13",
        "xiv" => "14",
        "xv" => "15",
        "xvi" => "16",
        _ => return None,
    })
}

fn is_letter(c: char) -> bool {
    matches!(get_general_category(c), G::UppercaseLetter | G::LowercaseLetter | G::TitlecaseLetter | G::ModifierLetter | G::OtherLetter)
}

fn is_number(c: char) -> bool {
    matches!(get_general_category(c), G::DecimalNumber | G::LetterNumber | G::OtherNumber)
}

/// A name's words in a form that doesn't care about punctuation, case, articles, or whether the
/// sequel is written II or 2.
pub fn words(name: &str) -> Vec<String> {
    let s = fold(&TAG_RE.replace_all(name, "").to_lowercase());
    let fields: Vec<&str> = s.split(|c: char| !is_letter(c) && !is_number(c)).filter(|f| !f.is_empty()).collect();
    let mut out = Vec::new();
    for (i, w) in fields.iter().enumerate() {
        if matches!(*w, "the" | "a" | "an") && (i == 0 || i == fields.len() - 1) && fields.len() > 1 {
            continue;
        }
        match roman(w) {
            Some(r) if i > 0 => out.push(r.to_string()),
            _ => out.push(w.to_string()),
        }
    }
    out
}

/// What two names of the same game have in common.
pub fn name_key(name: &str) -> String {
    words(name).join(" ")
}

/// Splits a game's file name into its title and a short note made of its tags, e.g. "Mega Game,
/// The (USA) (Rev 1)" -> "The Mega Game", "USA, Rev 1".
pub fn parse_game_name(base: &str) -> (String, String) {
    clean_name(base)
}

/// Upper-cases the first letter of each word.
pub fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Strips leading articles.
pub fn sort_title(t: &str) -> String {
    let l = t.to_lowercase();
    for a in ["the ", "a ", "an "] {
        if l.starts_with(a) {
            return t.get(a.len()..).unwrap_or("").trim().to_string();
        }
    }
    t.to_string()
}

/// A game's file name without its extension. For an archive that's everything that makes it one,
/// and the game's own extension if the name carries it too: "Game (USA).sfc.7z" and "Game
/// (USA).tar.gz" are both "Game (USA)".
pub fn game_base_name(name: &str) -> String {
    if !wittyplay_archive::is_archive(name) {
        let x = paths::ext(name);
        return name[..name.len() - x.len()].to_string();
    }
    let base = wittyplay_archive::base_name(name);
    let x = paths::ext(&base).to_lowercase();
    if !x.is_empty() && consoles().known(&x) {
        return base[..base.len() - x.len()].to_string();
    }
    base
}
