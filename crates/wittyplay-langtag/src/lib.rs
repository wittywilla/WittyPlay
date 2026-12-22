//! Reads language codes in every form media carries them: ISO 639-1 ("de"), ISO 639-2 in both its
//! bibliographic and terminology forms ("ger", "deu"), ISO 639-3 and BCP 47 tags with a script or
//! region ("pt-BR", "zh-Hant-TW", "sr_Latn"). It knows every ISO 639-1 language and the
//! three-letter codes media most often has without a two-letter one. A code it doesn't know but
//! that is well formed is kept as it is: a tag is never refused for being rare.
//!
//! It is the same package as WittyMediaServer's `pkg/langtag`, so that WittyPlay reads language
//! tags exactly as the server does. Change both together.

use std::collections::HashMap;
use std::sync::OnceLock;

/// One language: its two-letter code (or three-letter, for one with none), its other codes, and
/// its English name.
pub struct Lang {
    /// The short code.
    pub code: &'static str,
    /// Other codes (ISO 639-2 /T and /B, and legacy ones).
    pub other: &'static [&'static str],
    /// The English name.
    pub name: &'static str,
}

const fn l(code: &'static str, other: &'static [&'static str], name: &'static str) -> Lang {
    Lang { code, other, name }
}

/// Every ISO 639-1 language, with its ISO 639-2/T code and, where different, /B, then the
/// three-letter codes with no two-letter one that media often carries.
pub static TABLE: &[Lang] = &[
    l("aa", &["aar"], "Afar"),
    l("ab", &["abk"], "Abkhazian"),
    l("ae", &["ave"], "Avestan"),
    l("af", &["afr"], "Afrikaans"),
    l("ak", &["aka"], "Akan"),
    l("am", &["amh"], "Amharic"),
    l("an", &["arg"], "Aragonese"),
    l("ar", &["ara"], "Arabic"),
    l("as", &["asm"], "Assamese"),
    l("av", &["ava"], "Avaric"),
    l("ay", &["aym"], "Aymara"),
    l("az", &["aze"], "Azerbaijani"),
    l("ba", &["bak"], "Bashkir"),
    l("be", &["bel"], "Belarusian"),
    l("bg", &["bul"], "Bulgarian"),
    l("bh", &["bih"], "Bihari"),
    l("bi", &["bis"], "Bislama"),
    l("bm", &["bam"], "Bambara"),
    l("bn", &["ben"], "Bangla"),
    l("bo", &["bod", "tib"], "Tibetan"),
    l("br", &["bre"], "Breton"),
    l("bs", &["bos"], "Bosnian"),
    l("ca", &["cat"], "Catalan"),
    l("ce", &["che"], "Chechen"),
    l("ch", &["cha"], "Chamorro"),
    l("co", &["cos"], "Corsican"),
    l("cr", &["cre"], "Cree"),
    l("cs", &["ces", "cze"], "Czech"),
    l("cu", &["chu"], "Church Slavic"),
    l("cv", &["chv"], "Chuvash"),
    l("cy", &["cym", "wel"], "Welsh"),
    l("da", &["dan"], "Danish"),
    l("de", &["deu", "ger"], "German"),
    l("dv", &["div"], "Divehi"),
    l("dz", &["dzo"], "Dzongkha"),
    l("ee", &["ewe"], "Ewe"),
    l("el", &["ell", "gre"], "Greek"),
    l("en", &["eng"], "English"),
    l("eo", &["epo"], "Esperanto"),
    l("es", &["spa"], "Spanish"),
    l("et", &["est"], "Estonian"),
    l("eu", &["eus", "baq"], "Basque"),
    l("fa", &["fas", "per"], "Persian"),
    l("ff", &["ful"], "Fula"),
    l("fi", &["fin"], "Finnish"),
    l("fj", &["fij"], "Fijian"),
    l("fo", &["fao"], "Faroese"),
    l("fr", &["fra", "fre"], "French"),
    l("fy", &["fry"], "Western Frisian"),
    l("ga", &["gle"], "Irish"),
    l("gd", &["gla"], "Scottish Gaelic"),
    l("gl", &["glg"], "Galician"),
    l("gn", &["grn"], "Guarani"),
    l("gu", &["guj"], "Gujarati"),
    l("gv", &["glv"], "Manx"),
    l("ha", &["hau"], "Hausa"),
    l("he", &["heb", "iw"], "Hebrew"),
    l("hi", &["hin"], "Hindi"),
    l("ho", &["hmo"], "Hiri Motu"),
    l("hr", &["hrv"], "Croatian"),
    l("ht", &["hat"], "Haitian Creole"),
    l("hu", &["hun"], "Hungarian"),
    l("hy", &["hye", "arm"], "Armenian"),
    l("hz", &["her"], "Herero"),
    l("ia", &["ina"], "Interlingua"),
    l("id", &["ind", "in"], "Indonesian"),
    l("ie", &["ile"], "Interlingue"),
    l("ig", &["ibo"], "Igbo"),
    l("ii", &["iii"], "Sichuan Yi"),
    l("ik", &["ipk"], "Inupiaq"),
    l("io", &["ido"], "Ido"),
    l("is", &["isl", "ice"], "Icelandic"),
    l("it", &["ita"], "Italian"),
    l("iu", &["iku"], "Inuktitut"),
    l("ja", &["jpn"], "Japanese"),
    l("jv", &["jav"], "Javanese"),
    l("ka", &["kat", "geo"], "Georgian"),
    l("kg", &["kon"], "Kongo"),
    l("ki", &["kik"], "Kikuyu"),
    l("kj", &["kua"], "Kuanyama"),
    l("kk", &["kaz"], "Kazakh"),
    l("kl", &["kal"], "Kalaallisut"),
    l("km", &["khm"], "Khmer"),
    l("kn", &["kan"], "Kannada"),
    l("ko", &["kor"], "Korean"),
    l("kr", &["kau"], "Kanuri"),
    l("ks", &["kas"], "Kashmiri"),
    l("ku", &["kur"], "Kurdish"),
    l("kv", &["kom"], "Komi"),
    l("kw", &["cor"], "Cornish"),
    l("ky", &["kir"], "Kyrgyz"),
    l("la", &["lat"], "Latin"),
    l("lb", &["ltz"], "Luxembourgish"),
    l("lg", &["lug"], "Ganda"),
    l("li", &["lim"], "Limburgish"),
    l("ln", &["lin"], "Lingala"),
    l("lo", &["lao"], "Lao"),
    l("lt", &["lit"], "Lithuanian"),
    l("lu", &["lub"], "Luba-Katanga"),
    l("lv", &["lav"], "Latvian"),
    l("mg", &["mlg"], "Malagasy"),
    l("mh", &["mah"], "Marshallese"),
    l("mi", &["mri", "mao"], "Māori"),
    l("mk", &["mkd", "mac"], "Macedonian"),
    l("ml", &["mal"], "Malayalam"),
    l("mn", &["mon"], "Mongolian"),
    l("mr", &["mar"], "Marathi"),
    l("ms", &["msa", "may"], "Malay"),
    l("mt", &["mlt"], "Maltese"),
    l("my", &["mya", "bur"], "Burmese"),
    l("na", &["nau"], "Nauru"),
    l("nb", &["nob"], "Norwegian Bokmål"),
    l("nd", &["nde"], "North Ndebele"),
    l("ne", &["nep"], "Nepali"),
    l("ng", &["ndo"], "Ndonga"),
    l("nl", &["nld", "dut"], "Dutch"),
    l("nn", &["nno"], "Norwegian Nynorsk"),
    l("no", &["nor"], "Norwegian"),
    l("nr", &["nbl"], "South Ndebele"),
    l("nv", &["nav"], "Navajo"),
    l("ny", &["nya"], "Nyanja"),
    l("oc", &["oci"], "Occitan"),
    l("oj", &["oji"], "Ojibwa"),
    l("om", &["orm"], "Oromo"),
    l("or", &["ori"], "Odia"),
    l("os", &["oss"], "Ossetic"),
    l("pa", &["pan"], "Punjabi"),
    l("pi", &["pli"], "Pali"),
    l("pl", &["pol"], "Polish"),
    l("ps", &["pus"], "Pashto"),
    l("pt", &["por"], "Portuguese"),
    l("qu", &["que"], "Quechua"),
    l("rm", &["roh"], "Romansh"),
    l("rn", &["run"], "Rundi"),
    l("ro", &["ron", "rum", "mo", "mol"], "Romanian"),
    l("ru", &["rus"], "Russian"),
    l("rw", &["kin"], "Kinyarwanda"),
    l("sa", &["san"], "Sanskrit"),
    l("sc", &["srd"], "Sardinian"),
    l("sd", &["snd"], "Sindhi"),
    l("se", &["sme"], "Northern Sami"),
    l("sg", &["sag"], "Sango"),
    l("si", &["sin"], "Sinhala"),
    l("sk", &["slk", "slo"], "Slovak"),
    l("sl", &["slv"], "Slovenian"),
    l("sm", &["smo"], "Samoan"),
    l("sn", &["sna"], "Shona"),
    l("so", &["som"], "Somali"),
    l("sq", &["sqi", "alb"], "Albanian"),
    l("sr", &["srp"], "Serbian"),
    l("ss", &["ssw"], "Swati"),
    l("st", &["sot"], "Southern Sotho"),
    l("su", &["sun"], "Sundanese"),
    l("sv", &["swe"], "Swedish"),
    l("sw", &["swa"], "Swahili"),
    l("ta", &["tam"], "Tamil"),
    l("te", &["tel"], "Telugu"),
    l("tg", &["tgk"], "Tajik"),
    l("th", &["tha"], "Thai"),
    l("ti", &["tir"], "Tigrinya"),
    l("tk", &["tuk"], "Turkmen"),
    l("tl", &["tgl"], "Tagalog"),
    l("tn", &["tsn"], "Tswana"),
    l("to", &["ton"], "Tongan"),
    l("tr", &["tur"], "Turkish"),
    l("ts", &["tso"], "Tsonga"),
    l("tt", &["tat"], "Tatar"),
    l("tw", &["twi"], "Twi"),
    l("ty", &["tah"], "Tahitian"),
    l("ug", &["uig"], "Uyghur"),
    l("uk", &["ukr"], "Ukrainian"),
    l("ur", &["urd"], "Urdu"),
    l("uz", &["uzb"], "Uzbek"),
    l("ve", &["ven"], "Venda"),
    l("vi", &["vie"], "Vietnamese"),
    l("vo", &["vol"], "Volapük"),
    l("wa", &["wln"], "Walloon"),
    l("wo", &["wol"], "Wolof"),
    l("xh", &["xho"], "Xhosa"),
    l("yi", &["yid", "ji"], "Yiddish"),
    l("yo", &["yor"], "Yoruba"),
    l("za", &["zha"], "Zhuang"),
    l("zh", &["zho", "chi"], "Chinese"),
    l("zu", &["zul"], "Zulu"),
    l("ast", &[], "Asturian"),
    l("ceb", &[], "Cebuano"),
    l("cmn", &[], "Mandarin Chinese"),
    l("fil", &[], "Filipino"),
    l("gsw", &[], "Swiss German"),
    l("haw", &[], "Hawaiian"),
    l("hmn", &[], "Hmong"),
    l("kab", &[], "Kabyle"),
    l("mni", &[], "Manipuri"),
    l("nan", &[], "Min Nan Chinese"),
    l("nds", &[], "Low German"),
    l("sco", &[], "Scots"),
    l("tlh", &[], "Klingon"),
    l("yue", &[], "Cantonese"),
    l("wuu", &[], "Wu Chinese"),
    l("mul", &[], "Multiple languages"),
    l("zxx", &[], "No language"),
    l("und", &[], "Undetermined"),
    l("mis", &[], "Uncoded language"),
];

struct Index {
    by_code: HashMap<&'static str, &'static Lang>,
    short: HashMap<&'static str, &'static str>,
}

fn index() -> &'static Index {
    static IDX: OnceLock<Index> = OnceLock::new();
    IDX.get_or_init(|| {
        let mut by_code = HashMap::new();
        let mut short = HashMap::new();
        for lang in TABLE {
            by_code.insert(lang.code, lang);
            short.insert(lang.code, lang.code);
            for o in lang.other {
                short.insert(*o, lang.code);
            }
        }
        Index { by_code, short }
    })
}

/// `^[A-Za-z]{2,8}([-_][A-Za-z0-9]{1,8})*$`
fn tag_shape_ok(tag: &str) -> bool {
    let mut parts = tag.split(['-', '_']);
    let Some(first) = parts.next() else { return false };
    if !(2..=8).contains(&first.len()) || !first.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    // A separator is one `-` or `_`; the first part must be followed directly by one.
    parts.all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// A tag in its usual form: the shortest code for the language, a script in title case and a
/// region in capitals ("GER" is "de", "pt_br" is "pt-BR", "chi-hant" is "zh-Hant"). `None` for
/// something that isn't a language tag at all; a well formed one this package doesn't know is
/// kept, lower-cased.
pub fn canonical(tag: &str) -> Option<String> {
    let tag = tag.trim();
    if tag.is_empty() || tag.len() > 35 || !tag_shape_ok(tag) {
        return None;
    }
    let parts: Vec<&str> = tag.split(['-', '_']).filter(|p| !p.is_empty()).collect();
    let mut base = parts[0].to_ascii_lowercase();
    if base.len() > 3 && parts.len() == 1 {
        return None; // a word, not a code
    }
    if let Some(s) = index().short.get(base.as_str()) {
        base = (*s).to_string();
    }
    let mut out = vec![base];
    for p in &parts[1..] {
        let alpha = p.bytes().all(|b| b.is_ascii_alphabetic());
        if p.len() == 4 && alpha {
            out.push(format!("{}{}", p[..1].to_ascii_uppercase(), p[1..].to_ascii_lowercase()));
        } else if (p.len() == 2 && alpha) || (p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit())) {
            out.push(p.to_ascii_uppercase());
        } else {
            out.push(p.to_ascii_lowercase());
        }
    }
    Some(out.join("-"))
}

/// Says whether `tag` is a language tag.
pub fn valid(tag: &str) -> bool {
    canonical(tag).is_some()
}

/// The language alone, in its shortest code: "pt-BR" is "pt", "ger" is "de". Empty for something
/// that isn't a tag.
pub fn base(tag: &str) -> String {
    let Some(c) = canonical(tag) else { return String::new() };
    match c.find('-') {
        Some(i) if i > 0 => c[..i].to_string(),
        _ => c,
    }
}

/// Says whether the language is one this package can name.
pub fn known(tag: &str) -> bool {
    index().by_code.contains_key(base(tag).as_str())
}

/// The language's English name, empty when it isn't known.
pub fn name(tag: &str) -> &'static str {
    index().by_code.get(base(tag).as_str()).map_or("", |l| l.name)
}

/// Says whether two tags are the same language (whatever the region or script): "ger", "de" and
/// "de-AT" are.
pub fn same(a: &str, b: &str) -> bool {
    let (x, y) = (base(a), base(b));
    !x.is_empty() && x != "und" && x == y
}

/// Picks the tag in `have` that suits `want`: the same tag, else the same language and script,
/// else the same language. Empty when none does.
pub fn best(want: &str, have: &[String]) -> String {
    let Some(w) = canonical(want) else { return String::new() };
    let wb = base(&w);
    let score = |h: &str| -> u8 {
        let Some(c) = canonical(h) else { return 0 };
        if c.eq_ignore_ascii_case(&w) {
            3
        } else if base(&c) != wb {
            0
        } else if c == base(&c) {
            2 // the plain language: a fair answer for any region
        } else {
            1
        }
    };
    let (mut best, mut best_score) = (String::new(), 0);
    for h in have {
        let s = score(h);
        if s > best_score {
            best = h.clone();
            best_score = s;
        }
    }
    best
}

/// Lists every language this package knows by its short code, in code order.
pub fn all() -> Vec<String> {
    let mut out: Vec<String> = TABLE.iter().map(|l| l.code.to_string()).collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_forms() {
        for (i, want) in [
            ("de", "de"),
            ("GER", "de"),
            ("deu", "de"),
            ("pt_br", "pt-BR"),
            ("chi-hant", "zh-Hant"),
            ("zh-Hant-TW", "zh-Hant-TW"),
            ("yue", "yue"),
            ("sr_latn", "sr-Latn"),
            ("es-419", "es-419"),
            ("iw", "he"),
            ("fil", "fil"),
            ("kat", "ka"),
            ("geo", "ka"),
            ("qaa", "qaa"),
            ("tlh", "tlh"),
            ("en-gb", "en-GB"),
        ] {
            assert_eq!(canonical(i).as_deref(), Some(want), "{i}");
        }
        for bad in ["", "english", "e", "de--AT", "de AT", "../x", "a1", "toolongtagvalue"] {
            assert!(canonical(bad).is_none(), "{bad:?} taken as a tag");
        }
    }

    #[test]
    fn every_iso6391_language_is_known() {
        assert!(all().len() >= 184 + 15, "only {} languages", all().len());
        let mut seen = std::collections::HashSet::new();
        for l in TABLE {
            assert!(seen.insert(l.code), "{} twice", l.code);
            for o in l.other {
                assert_eq!(base(o), l.code, "{o} doesn't come back to {}", l.code);
            }
            assert!(!l.name.is_empty(), "{} has no name", l.code);
        }
    }

    #[test]
    fn same_and_best() {
        assert!(same("ger", "de-AT") && !same("und", "und") && !same("pt", "es"));
        let have: Vec<String> = ["pt-PT", "pt", "en", "pt-BR"].iter().map(|s| s.to_string()).collect();
        assert_eq!(best("pt-BR", &have), "pt-BR");
        assert_eq!(best("pt-AO", &have), "pt");
        assert_eq!(best("por", &have), "pt");
        assert_eq!(best("ja", &have), "");
        assert!(name("chi") == "Chinese" && name("yue") == "Cantonese" && name("xx").is_empty());
    }
}
