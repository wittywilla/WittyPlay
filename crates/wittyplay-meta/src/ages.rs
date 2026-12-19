//! Age rating boards. What each rating means comes from the boards' own definitions; where a
//! board's rating is a band, this is the bottom of it.

use crate::types::AgeRating;

fn table(sys: &str) -> Option<&'static [(&'static str, i32)]> {
    Some(match sys {
        "ESRB" => &[("EC", 3), ("E", 0), ("KA", 0), ("E10+", 10), ("E10", 10), ("T", 13), ("M", 17), ("AO", 18)],
        "CERO" => &[("A", 0), ("B", 12), ("C", 15), ("D", 17), ("Z", 18)],
        "ACB" => &[("G", 0), ("PG", 8), ("M", 15), ("MA15+", 15), ("MA15", 15), ("R18+", 18), ("R18", 18), ("RC", 18)],
        "GRAC" => &[("ALL", 0), ("12", 12), ("15", 15), ("18", 18), ("19", 19), ("TESTING", -1)],
        "CLASSIND" => &[("L", 0), ("AL", 0), ("10", 10), ("12", 12), ("14", 14), ("16", 16), ("18", 18)],
        "ELSPA" => &[
            ("3", 3),
            ("3+", 3),
            ("7", 7),
            ("7+", 7),
            ("11", 11),
            ("11+", 11),
            ("15", 15),
            ("15+", 15),
            ("18", 18),
            ("18+", 18),
            ("U", 0),
            ("PG", 8),
        ],
        _ => return None,
    })
}

/// Boards' names as we write them, by every way sources write them.
fn system_name(upper: &str) -> Option<&'static str> {
    Some(match upper {
        "ESRB" => "ESRB",
        "PEGI" => "PEGI",
        "CERO" => "CERO",
        "USK" => "USK",
        "ACB" => "ACB",
        "GRAC" => "GRAC",
        "CLASSIND" | "CLASS_IND" | "CLASSIFICATIONIND" => "ClassInd",
        "ELSPA" => "ELSPA",
        "OFLC" => "ACB",
        _ => return None,
    })
}

/// Says whether a name is an age rating board's. Film ratings are written the same way, so only
/// these names mean a game's rating.
pub fn is_system(name: &str) -> bool {
    system_name(&name.trim().to_uppercase()).is_some()
}

/// Says what a board's rating means, in years. None: unknown, or not decided yet (Rating
/// Pending), which is treated as having no rating at all.
pub fn age_for(system: &str, value: &str) -> Option<i32> {
    let mut sys = system.trim().to_uppercase();
    let mut v = value.trim().replace(' ', "").to_uppercase();
    match sys.as_str() {
        "CLASS_IND" | "CLASSIFICATIONIND" => sys = "CLASSIND".into(),
        "OFLC" => sys = "ACB".into(),
        _ => {}
    }
    if let Some(t) = table(&sys) {
        return match t.iter().find(|(k, _)| *k == v) {
            Some((_, a)) if *a >= 0 => Some(*a),
            _ => None,
        };
    }
    if sys == "PEGI" || sys == "USK" {
        if let Some(s) = v.strip_prefix("PEGI") {
            v = s.to_string();
        }
        if let Some(s) = v.strip_prefix("USK") {
            v = s.to_string();
        }
        if let Some(s) = v.strip_suffix('+') {
            v = s.to_string();
        }
        if let Ok(n) = v.parse::<i32>()
            && (0..=21).contains(&n)
        {
            return Some(n);
        }
    }
    None
}

/// Makes an `AgeRating` from a board's name and rating, or says it's no use.
pub fn new_age(system: &str, value: &str) -> Option<AgeRating> {
    let name = system_name(&system.trim().to_uppercase());
    let value = value.trim();
    let name = name?;
    if value.is_empty() || value.len() > 12 {
        return None;
    }
    let age = age_for(name, value)?;
    Some(AgeRating { system: name.to_string(), value: value.to_string(), age: Some(age) })
}

/// The rating that's kept for parental controls. Boards disagree, and someone setting a limit
/// has asked not to be surprised.
pub fn strictest(ages: &[AgeRating]) -> Option<&AgeRating> {
    let mut out: Option<&AgeRating> = None;
    for a in ages {
        if let Some(x) = a.age
            && out.is_none_or(|o| x > o.age.unwrap_or(0))
        {
            out = Some(a);
        }
    }
    out
}
