//! Console photos: a picture of each console's hardware for WittyPlay's Consoles tab, from
//! Wikimedia Commons by way of the console's Wikidata entity (its "image", P18). Wikidata is CC0;
//! Commons states each file's licence and author, and only files whose licence allows this use are
//! taken ([`free_logo_license`](super::free_logo_license)), with the author and licence kept to be
//! shown beside the picture.

use serde::Serialize;

use super::wikimedia::{
    Entities, LOGO_NOT_WORDS, WD_IMAGE, WikimediaLogos, best_logo_file, contains_any, logo_kind_words, normal_file_title,
};
use super::{LOGO_CONSOLE, LogoCandidate, LogoError, brand_key};
use crate::ctx::Ctx;

/// Each console's Wikidata entity, by the console ids of WittyPlay's tables. A console missing here
/// is looked for by its name; an entity whose description isn't a console's is never used.
pub const CONSOLE_WIKIDATA: &[(&str, &str)] = &[
    ("nes", "Q172742"),
    ("snes", "Q183259"),
    ("n64", "Q184839"),
    ("gc", "Q182172"),
    ("wii", "Q8079"),
    ("gb", "Q186437"),
    ("gbc", "Q203992"),
    ("gba", "Q188642"),
    ("nds", "Q170323"),
    ("3ds", "Q203597"),
    ("vb", "Q164651"),
    ("ps1", "Q10677"),
    ("ps2", "Q10680"),
    ("psp", "Q170325"),
    ("md", "Q10676"),
    ("sms", "Q209868"),
    ("gg", "Q751719"),
    ("saturn", "Q200912"),
    ("dc", "Q184198"),
    ("a2600", "Q206261"),
    ("lynx", "Q753600"),
    ("pce", "Q1057377"),
];

/// One of the versions of a console sold under another name or shape in another part of the world
/// (an NES and a Famicom), with the Commons photo of that one. A console with versions shows the
/// one an administrator chose for its library, the first to begin with.
///
/// `name` and `short` are what the console is called when that version is chosen (and the
/// console's names follow it, which they do unless an administrator keeps its usual names).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PhotoVariant {
    /// Its id.
    pub id: &'static str,
    /// What it's called in a list.
    pub label: &'static str,
    /// Its Commons file.
    #[serde(skip)]
    pub file: &'static str,
    /// The console's name when it's chosen.
    pub name: &'static str,
    /// The console's short name when it's chosen.
    pub short: &'static str,
}

const fn v(id: &'static str, label: &'static str, file: &'static str, name: &'static str, short: &'static str) -> PhotoVariant {
    PhotoVariant { id, label, file, name, short }
}

/// The consoles whose versions look different enough to choose between, and the consoles with one
/// fixed photo. Each file is a free photo on Commons (checked 2026-11-16: all public domain).
static CONSOLE_PHOTO_VARIANTS: &[(&str, &[PhotoVariant])] = &[
    (
        "nes",
        &[
            v("nes", "NES", "NES-Console-Set.jpg", "Nintendo Entertainment System", "NES"),
            v("famicom", "Famicom", "Nintendo-Famicom-Console-Set-FL.jpg", "Family Computer", "Famicom"),
        ],
    ),
    (
        "snes",
        &[
            v("snes", "SNES", "SNES-Mod1-Console-Set.jpg", "Super Nintendo", "SNES"),
            v("superfamicom", "Super Famicom", "Nintendo-Super-Famicom-Set-FL.jpg", "Super Famicom", "Super Famicom"),
        ],
    ),
    (
        "md",
        &[
            v("genesis", "Genesis", "Sega-Genesis-Mod1-Set.jpg", "Sega Genesis", "Genesis"),
            v("megadrive", "Mega Drive", "Sega-Mega-Drive-EU-Mk1-wController-FL.jpg", "Sega Mega Drive", "Mega Drive"),
            v("megadrivejp", "Mega Drive (Japan)", "Sega-Mega-Drive-JP-Mk1-Console-Set.jpg", "Sega Mega Drive", "Mega Drive"),
        ],
    ),
    (
        "pce",
        &[
            v("pcengine", "PC Engine", "PC-Engine-Console-Set.png", "PC Engine", "PC Engine"),
            v("turbografx", "TurboGrafx-16", "TurboGrafx16-Console-Set.png", "TurboGrafx-16", "TurboGrafx-16"),
        ],
    ),
    // One fixed photo, for a console whose Wikidata photo can't be cut out or that has none to
    // find: no choice, and no renaming.
    ("wii", &[v("wii", "Wii", "Wii-Console.png", "", "")]),
    ("switch", &[v("switch", "Switch", "Nintendo-Switch-Console-Docked-wJoyConRB.jpg", "", "")]),
    ("switch2", &[v("switch2", "Switch 2", "Nintendo Switch 2 console in handheld mode.png", "", "")]),
];

/// A console's versions to choose a photo from, or none.
pub fn console_photo_variants(console: &str) -> &'static [PhotoVariant] {
    CONSOLE_PHOTO_VARIANTS.iter().find(|(c, _)| *c == console).map(|(_, v)| *v).unwrap_or(&[])
}

/// The version with that id, or the console's first; `None` for a console with no versions.
pub fn photo_variant_of(console: &str, id: &str) -> Option<PhotoVariant> {
    let vs = console_photo_variants(console);
    vs.iter().find(|v| v.id == id).or(vs.first()).cloned()
}

/// A console's Wikidata entity, or "".
pub fn console_wikidata_id(console: &str) -> &'static str {
    CONSOLE_WIKIDATA.iter().find(|(c, _)| *c == console).map(|(_, q)| *q).unwrap_or("")
}

impl WikimediaLogos {
    /// Finds the picture of a console: for a console with versions, the chosen version's own photo
    /// (`variant`, or its first); otherwise its Wikidata entity's image. Either way with Commons'
    /// licence and author. `name` is used to search when the console has no entity in the table.
    pub fn console_photo(&self, ctx: &Ctx, console: &str, name: &str, variant: &str) -> Result<LogoCandidate, LogoError> {
        if let Some(v) = photo_variant_of(console, variant) {
            let title = format!("File:{}", v.file);
            let info = self.file_info(ctx, std::slice::from_ref(&title))?;
            if let Some(c) = info.get(&normal_file_title(&title)) {
                let mut c = c.clone();
                c.name = v.label.to_string();
                c.exact = true;
                return Ok(c);
            }
            return Err(LogoError::NoPhoto);
        }
        let api = self.wikidata_api.clone();
        let mut ids: Vec<String> = Vec::new();
        let q = console_wikidata_id(console);
        if !q.is_empty() {
            ids.push(q.to_string());
        } else if !name.is_empty() {
            #[derive(serde::Deserialize, Default)]
            #[serde(default)]
            struct S {
                search: Vec<H>,
            }
            #[derive(serde::Deserialize, Default)]
            #[serde(default)]
            struct H {
                id: String,
            }
            let s: S = self.get(
                ctx,
                &api,
                &[("action", "wbsearchentities"), ("search", name), ("language", "en"), ("type", "item"), ("limit", "6")],
            )?;
            ids.extend(s.search.into_iter().map(|h| h.id));
        }
        if ids.is_empty() {
            return Err(LogoError::NoPhoto);
        }
        let joined = ids.join("|");
        let ents: Entities = self.get(
            ctx,
            &api,
            &[("action", "wbgetentities"), ("ids", &joined), ("props", "labels|aliases|descriptions|claims"), ("languages", "en")],
        )?;
        let key = brand_key(name);
        for id in &ids {
            let Some(e) = ents.entities.get(id) else { continue };
            let en_desc = e.descriptions.get("en").map(|v| v.value.clone()).unwrap_or_default();
            let desc = en_desc.to_lowercase();
            if contains_any(&desc, LOGO_NOT_WORDS) || !contains_any(&desc, logo_kind_words(LOGO_CONSOLE)) {
                continue;
            }
            let label = e.labels.get("en").map(|v| v.value.clone()).unwrap_or_default();
            // Found by a search, the entity must be called what was asked.
            if console_wikidata_id(console).is_empty() {
                let mut exact = brand_key(&label) == key;
                for a in e.aliases.get("en").into_iter().flatten() {
                    exact = exact || brand_key(&a.value) == key;
                }
                if !exact {
                    continue;
                }
            }
            let file = e.claims.get(WD_IMAGE).map(|c| best_logo_file(c)).unwrap_or_default();
            if file.is_empty() {
                continue;
            }
            let title = format!("File:{file}");
            let info = self.file_info(ctx, std::slice::from_ref(&title))?;
            if let Some(c) = info.get(&normal_file_title(&title)) {
                let mut c = c.clone();
                c.name = label;
                c.note = en_desc;
                c.exact = true;
                return Ok(c);
            }
        }
        Err(LogoError::NoPhoto)
    }
}
