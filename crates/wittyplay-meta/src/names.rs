//! Working out what a file name means, and how alike two names are.

use std::collections::HashMap;
use std::sync::LazyLock;

use unicode_general_category::{GeneralCategory as G, get_general_category};

use crate::lazy::lazy_re;

// White space and word ends are ASCII only: the white space written out here is `[\t\n\f\r ]`.
lazy_re!(TAG_RE, r"[\t\n\x0C\r ]*[(\[][^)\]]*[)\]]");
lazy_re!(
    DISC_RE,
    r"(?i)[\t\n\x0C\r _-]*(?-u:\b)(?:dis[ck]|cd|side)[\t\n\x0C\r _-]*(?:[0-9]+|[a-d])(?:[\t\n\x0C\r ]*of[\t\n\x0C\r ]*[0-9]+)?(?-u:\b)"
);
lazy_re!(DISC_NUM_RE, r"(?i)(?-u:\b)dis[ck][\t\n\x0C\r ]*([0-9]+)");
lazy_re!(SPACES_RE, r"[\t\n\x0C\r ]+");
// A Nintendo product code: KTR-P-CAFE, NTR-AZEE-USA.
lazy_re!(PRODUCT_CODE_RE, r"^(?:CTR|KTR|TWL|NTR|AGB|CGB|DMG|NUS)-[A-Z0-9]{1,4}-[A-Z0-9]{2,4}$");
// 000400000F700100 at the front of a name.
lazy_re!(TITLE_ID_RE, r"^[0-9A-Fa-f]{16}[\t\n\x0C\r ]+");
// "Mega Game Rev PRG1", "Mega Game v1.0".
lazy_re!(REVISION_TAIL_RE, r"[\t\n\x0C\r ]+(?:Rev\.?[\t\n\x0C\r ]*(?:PRG)?[0-9A-Z][0-9A-Za-z.]*|v[0-9]+\.[0-9]+[a-z]?)$");
// A product code left in a file name: SLUS-00594, scus_941.63, SLES 12345.
lazy_re!(
    SERIAL_NAME_RE,
    r"(?i)(?-u:\b)(SL[UEPK][SM]|SC[UEPK][SM]|SCED|SLED|SLPM|PAPX|PBPX|ULUS|ULES|ULJS|ULJM|UCUS|UCES|UCJS|NPUG|NPEG|NPJG)[-_ ]?([0-9]{3})[-_. ]?([0-9]{2})(?-u:\b)"
);
lazy_re!(NINTENDO_CODE_RE, r"(?-u:\b)(?:CTR|KTR|TWL|NTR)-[A-Z0-9]-[A-Z0-9]{4}(?-u:\b)");
lazy_re!(UNHELPFUL_RE, r"(?i)^(?:game|rom|disc|disk|image|dump|file|data|new|untitled|track)[\t\n\x0C\r _-]*[0-9]*$");
lazy_re!(DISC_TAG_RE, r"(?i)^dis[ck][\t\n\x0C\r ]*[0-9a-d]+$");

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
        let t = m.as_str().trim().trim_matches(['(', ')', '[', ']']);
        if PRODUCT_CODE_RE.is_match(t) {
            continue; // a serial says nothing to a person
        }
        let t = region_letters(t).unwrap_or(t);
        if !t.is_empty() && t != "!" {
            found.push(t.to_string());
        }
    }
    let mut title = TAG_RE.replace_all(base, "").trim().to_string();
    title = title.replace('_', " ").trim().to_string();
    // A 3DS title's id is often left at the front of its name.
    title = TITLE_ID_RE.replace(&title, "").to_string();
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
        let sep = format!(", {art} - ");
        if let Some((a, b)) = title.split_once(&sep) {
            title = format!("{art} {a} - {b}");
            break;
        }
    }
    if title.is_empty() {
        title = base.to_string();
    }
    (title, found.join(", "))
}

/// Says whether a name says nothing about which game this is.
pub fn unhelpful_name(s: &str) -> bool {
    s.len() < 3 || UNHELPFUL_RE.is_match(s)
}

/// Takes which disc this is out of a list of tags: it's a game with discs now.
pub fn drop_disc_tag(tags: &str) -> String {
    let keep: Vec<&str> = tags.split(',').map(str::trim).filter(|t| !t.is_empty() && !DISC_TAG_RE.is_match(t)).collect();
    keep.join(", ")
}

/// Takes off what no database calls a game: which disc this is, and a product code left in the
/// name. "Dashes-for-spaces" names become words.
pub fn search_title(title: &str) -> String {
    let t = DISC_RE.replace_all(title, "");
    let mut t = SERIAL_NAME_RE.replace_all(&t, "").to_string();
    if !t.contains(' ') && t.contains('-') {
        t = t.replace('-', " ");
    }
    let t = SPACES_RE.replace_all(&t, " ");
    let t = t.trim_matches([' ', '-', '_', '.', ',']);
    if t.is_empty() { title.to_string() } else { t.to_string() }
}

/// Says which disc of a set a name is, or 0.
pub fn disc_number(name: &str) -> i32 {
    let Some(m) = DISC_NUM_RE.captures(name) else { return 0 };
    let mut n = 0i32;
    for c in m[1].bytes() {
        n = n * 10 + (c - b'0') as i32;
        if n > 99 {
            return 0;
        }
    }
    n
}

/// Finds a product code in a file name, in the form databases use.
pub fn serial_in_name(name: &str) -> String {
    match SERIAL_NAME_RE.captures(name) {
        None => NINTENDO_CODE_RE.find(name).map(|m| m.as_str().to_string()).unwrap_or_default(),
        Some(m) => format!("{}-{}{}", m[1].to_uppercase(), &m[2], &m[3]),
    }
}

/// What game names actually use. Anything else is kept as it is, so a Japanese title still
/// matches itself.
fn fold(c: char) -> Option<&'static str> {
    Some(match c {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => "a",
        'æ' => "ae",
        'ç' => "c",
        'é' | 'è' | 'ê' | 'ë' | 'ē' => "e",
        'í' | 'ì' | 'î' | 'ï' | 'ī' => "i",
        'ñ' => "n",
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => "o",
        'œ' => "oe",
        'ß' => "ss",
        'ú' | 'ù' | 'û' | 'ü' | 'ū' => "u",
        'ý' | 'ÿ' => "y",
        '&' | '+' => " and ",
        '\'' | '’' | '`' | '.' => "",
        _ => return None,
    })
}

static ROMANS: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        ("ii", "2"),
        ("iii", "3"),
        ("iv", "4"),
        ("v", "5"),
        ("vi", "6"),
        ("vii", "7"),
        ("viii", "8"),
        ("ix", "9"),
        ("x", "10"),
        ("xi", "11"),
        ("xii", "12"),
        ("xiii", "13"),
        ("xiv", "14"),
        ("xv", "15"),
        ("xvi", "16"),
    ])
});

/// Says whether a character is a letter (Unicode L).
pub fn is_letter(c: char) -> bool {
    matches!(get_general_category(c), G::UppercaseLetter | G::LowercaseLetter | G::TitlecaseLetter | G::ModifierLetter | G::OtherLetter)
}

/// Says whether a character is a number (Unicode N).
pub fn is_number(c: char) -> bool {
    matches!(get_general_category(c), G::DecimalNumber | G::LetterNumber | G::OtherNumber)
}

/// A name's words in a form that doesn't care about punctuation, case, articles, or whether the
/// sequel is written II or 2.
pub fn words(name: &str) -> Vec<String> {
    let s = TAG_RE.replace_all(name, "").to_lowercase();
    let mut folded = String::with_capacity(s.len());
    for c in s.chars() {
        match fold(c) {
            Some(r) => folded.push_str(r),
            None => folded.push(c),
        }
    }
    let fields: Vec<&str> = folded.split(|r: char| !is_letter(r) && !is_number(r)).filter(|f| !f.is_empty()).collect();
    let n = fields.len();
    let mut out = Vec::with_capacity(n);
    for (i, w) in fields.iter().enumerate() {
        if (*w == "the" || *w == "a" || *w == "an") && (i == 0 || i == n - 1) && n > 1 {
            continue;
        }
        let mut w = w.to_string();
        if let Some(r) = ROMANS.get(w.as_str())
            && i > 0
        {
            w = r.to_string();
        }
        out.push(w);
    }
    out
}

/// What two names of the same game have in common.
pub fn name_key(name: &str) -> String {
    words(name).join(" ")
}

/// Counts a name's pairs of letters, ignoring spaces.
fn bigrams(s: &str) -> HashMap<(char, char), i32> {
    let r: Vec<char> = s.chars().filter(|c| *c != ' ').collect();
    let mut out = HashMap::with_capacity(r.len());
    for w in r.windows(2) {
        *out.entry((w[0], w[1])).or_insert(0) += 1;
    }
    out
}

fn numbers(ws: &[String]) -> Vec<&String> {
    ws.iter().filter(|w| w.as_bytes()[0].is_ascii_digit()).collect()
}

/// Says how alike two names are, from 0 to 100. Different numbers mean different games however
/// alike the rest is: Mega Game 2 isn't Mega Game 3.
pub fn name_score(a: &str, b: &str) -> i32 {
    let (wa, wb) = (words(a), words(b));
    if wa.is_empty() || wb.is_empty() {
        return 0;
    }
    let (ka, kb) = (wa.join(" "), wb.join(" "));
    if ka == kb {
        return 100;
    }
    let (ba, bb) = (bigrams(&ka), bigrams(&kb));
    let mut total = 0i32;
    let mut shared = 0i32;
    for (g, n) in &ba {
        total += n;
        shared += (*n).min(bb.get(g).copied().unwrap_or(0));
    }
    for n in bb.values() {
        total += n;
    }
    if total == 0 {
        return 0;
    }
    let mut score = 200 * shared / total;
    let same_numbers = numbers(&wa) == numbers(&wb);
    if !same_numbers {
        score = score.min(50);
    }
    // A subtitle one name leaves out: "Mega Game" and "Mega Game - The Quest". Close, but not close
    // enough to be sure, since sequels are named this way too.
    if kb.starts_with(&format!("{ka} ")) || ka.starts_with(&format!("{kb} ")) {
        score = score.max(76);
        if !same_numbers {
            score = 50;
        }
    }
    score
}

/// Picks the highest-scoring of a list of names. The index is -1 when none scores above 0.
pub fn best<S: AsRef<str>>(want: &str, names: &[S]) -> (i32, i32) {
    let (mut index, mut score) = (-1, 0);
    for (i, n) in names.iter().enumerate() {
        let s = name_score(want, n.as_ref());
        if s > score {
            index = i as i32;
            score = s;
        }
    }
    (index, score)
}

/// Orders a game's regions, by the owner's order.
pub fn region_rank(tags: &str) -> i32 {
    wittyplay_archive::rank_region(tags) as i32
}

/// Reads the year from a date in any of the forms sources use.
pub fn first_year(date: &str) -> i32 {
    let b = date.as_bytes();
    if b.len() < 4 {
        return 0;
    }
    let mut y = 0;
    for c in &b[..4] {
        if !c.is_ascii_digit() {
            return 0;
        }
        y = y * 10 + (c - b'0') as i32;
    }
    if !(1950..=2100).contains(&y) {
        return 0;
    }
    y
}

/// Reads the year from a Released date, or 0.
pub fn year(date: &str) -> i32 {
    first_year(date)
}

/// Turns how alike two names are into how sure a match is: an exact name can still be a
/// different game of the same name.
pub fn name_confidence(score: i32) -> i32 {
    if score >= 100 {
        return 92;
    }
    score * 9 / 10
}

/// Says whether a name is written, at least partly, in letters other than Latin ones: Japanese,
/// Chinese, Korean, Cyrillic, Greek and so on. Digits and punctuation don't count.
pub fn non_latin(s: &str) -> bool {
    s.chars().any(|r| is_letter(r) && unicode_script::Script::from(r) != unicode_script::Script::Latin)
}

/// A name worth keeping as a game's own: written in a script of its own.
pub fn native_name(s: &str) -> String {
    let s = crate::client::line(s);
    if !non_latin(&s) { String::new() } else { s }
}

/// A name worth keeping as a game's English one: Latin letters only.
pub fn english_name(s: &str) -> String {
    let s = crate::client::line(s);
    if s.is_empty() || non_latin(&s) { String::new() } else { s }
}
