use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use serde_json::json;
use wittyplay_store::Db;

use super::{mock, param, path_of};
use crate::ctx::Ctx;
use crate::http::Response;
use crate::logos::console_photos::*;
use crate::logos::wikimedia::{WD_ENGLISH, WikimediaLogos};
use crate::logos::*;

fn png_of(m: &RgbaImage) -> Vec<u8> {
    let mut b = Vec::new();
    DynamicImage::ImageRgba8(m.clone()).write_to(&mut Cursor::new(&mut b), ImageFormat::Png).unwrap();
    b
}

fn decode(b: &[u8]) -> RgbaImage {
    image::load_from_memory(b).unwrap().to_rgba8()
}

// ---------------------------------------------------------------- cut-out

// A cream console (close to white) with a small white button on it, a black controller, and a cord
// making a loop of background the edge can't reach, all on white: the white round them and inside
// the loop goes; the cream plastic, the button and the controller stay whole.
#[test]
fn cut_out_white_background() {
    const W: u32 = 200;
    const H: u32 = 120;
    let mut img = RgbaImage::new(W, H);
    for y in 0..H {
        for x in 0..W {
            let mut c = Rgba([255, 255, 255, 255]);
            if (90..180).contains(&x) && (20..100).contains(&y) {
                c = Rgba([236, 232, 218, 255]); // the console's cream plastic
                if (130..136).contains(&x) && (50..56).contains(&y) {
                    c = Rgba([255, 255, 255, 255]); // a small white button on it
                }
            } else if (10..50).contains(&x) && (70..100).contains(&y) {
                c = Rgba([20, 20, 24, 255]); // a black controller
            } else if ((20..70).contains(&x) && matches!(y, 20 | 21 | 60 | 61)) || ((20..62).contains(&y) && matches!(x, 20 | 21 | 68 | 69))
            {
                c = Rgba([30, 30, 30, 255]); // a cord's loop, around a pocket of white
            }
            img.put_pixel(x, y, c);
        }
    }
    let mut src = Vec::new();
    let rgb = DynamicImage::ImageRgba8(img).to_rgb8();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut src, 92).encode_image(&rgb).unwrap();
    let out = cut_out(&src).expect("no error").expect("want a cut-out");
    let got = decode(&out);
    for (name, (x, y)) in [("top left", (2, 2)), ("bottom right", (197, 117)), ("between", (75, 90)), ("inside the cord's loop", (45, 40))]
    {
        assert_eq!(got.get_pixel(x, y)[3], 0, "background {name} at ({x}, {y})");
    }
    for (name, (x, y)) in
        [("cream plastic", (100, 30)), ("more cream", (170, 90)), ("the white button", (132, 52)), ("the controller", (30, 85))]
    {
        assert_eq!(got.get_pixel(x, y)[3], 255, "{name} at ({x}, {y})");
    }
}

// A photo taken in a room, its edge all sorts of colours, is left as it is.
#[test]
fn cut_out_leaves_a_busy_edge() {
    let mut img = RgbaImage::new(64, 64);
    for y in 0..64u32 {
        for x in 0..64u32 {
            img.put_pixel(x, y, Rgba([(x * 4) as u8, (y * 4) as u8, ((x + y) * 2) as u8, 255]));
        }
    }
    assert_eq!(cut_out(&png_of(&img)), Ok(None));
}

// A picture that's already see-through round its edge is left as it is.
#[test]
fn cut_out_leaves_a_transparent_one() {
    let mut img = RgbaImage::new(40, 40);
    img.put_pixel(20, 20, Rgba([10, 10, 10, 255]));
    assert_eq!(cut_out(&png_of(&img)), Ok(None), "cut a picture that was already see-through");
}

#[test]
fn cut_out_refuses_nonsense() {
    assert!(cut_out(b"not a picture").is_err());
}

// ---------------------------------------------------------------- variants

// A logo on a clear background keeps its shape, painted one colour.
#[test]
fn logo_variants_from_transparency() {
    let mut m = RgbaImage::new(40, 20);
    for y in 5..15 {
        for x in 10..30 {
            m.put_pixel(x, y, Rgba([200, 20, 20, 255]));
        }
    }
    let set = make_logo_variants(&png_of(&m)).unwrap();
    assert!(!set.opaque, "a transparent picture was treated as opaque");
    let w = decode(&set.white);
    assert_eq!((w.width(), w.height()), (20, 10), "the empty margin wasn't trimmed");
    let p = w.get_pixel(5, 5);
    assert!(p[3] != 0 && p[0] == 255 && p[1] == 255 && p[2] == 255, "the white version isn't white: {p:?}");
    let d = decode(&set.dark).get_pixel(5, 5).0;
    assert!(d[3] != 0 && d[0] <= 40, "the dark version isn't dark: {d:?}");
}

// Black letters on a white rectangle are cut out of the rectangle.
#[test]
fn logo_variants_from_plain_background() {
    let mut m = RgbaImage::from_pixel(40, 20, Rgba([255, 255, 255, 255]));
    for y in 5..15 {
        for x in 10..30 {
            m.put_pixel(x, y, Rgba([0, 0, 0, 255]));
        }
    }
    let set = make_logo_variants(&png_of(&m)).unwrap();
    assert!(!set.opaque, "a plain background should come off");
    let w = decode(&set.white);
    assert_eq!((w.width(), w.height()), (20, 10), "wanted only the letters");
}

// A photo has no background to take off: it stays whole.
#[test]
fn logo_variants_opaque_photo() {
    let mut m = RgbaImage::new(40, 40);
    for y in 0..40u32 {
        for x in 0..40u32 {
            m.put_pixel(x, y, Rgba([(x * 6) as u8, (y * 6) as u8, (x * y % 255) as u8, 255]));
        }
    }
    let set = make_logo_variants(&png_of(&m)).unwrap();
    assert!(set.opaque && set.white == set.original, "a picture that can't be cut out should stay as it is");
}

// Whatever comes in, only pixels come out; anything that isn't a picture is refused.
#[test]
fn logo_refuses_what_is_not_a_picture() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("svg", br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#.to_vec()),
        ("html", b"<html><script>alert(1)</script></html>".to_vec()),
        ("empty", vec![]),
        ("huge", vec![0; MAX_LOGO_BYTES + 1]),
    ];
    for (name, b) in cases {
        assert!(make_logo_variants(&b).is_err(), "{name} was accepted");
    }
    // A picture too many pixels wide is refused before it is decoded.
    let mut wide = png_of(&RgbaImage::new(8, 8));
    wide[16..20].copy_from_slice(&60000u32.to_be_bytes());
    wide[20..24].copy_from_slice(&60000u32.to_be_bytes());
    assert!(make_logo_variants(&wide).is_err());
    // Trailing data on a real picture doesn't survive being written again.
    let mut m = RgbaImage::new(8, 8);
    m.put_pixel(3, 3, Rgba([9, 9, 9, 255]));
    let mut evil = png_of(&m);
    evil.extend(b"<script>alert(1)</script>");
    let set = make_logo_variants(&evil).unwrap();
    for out in [&set.original, &set.white, &set.dark] {
        assert!(!out.windows(6).any(|w| w == b"script"), "trailing data survived");
    }
}

#[test]
fn free_logo_license_cases() {
    for (l, want) in [
        ("Public domain", true),
        ("PD-textlogo", true),
        ("CC0", true),
        ("CC BY 4.0", true),
        ("CC BY-SA 3.0", true),
        ("CC-BY-SA-4.0", true),
        ("CC BY-NC 4.0", false),
        ("CC BY-ND 4.0", false),
        ("CC BY-NC-SA 4.0", false),
        ("Fair use", false),
        ("Non-free logo", false),
        ("", false),
        ("All rights reserved", false),
    ] {
        assert_eq!(free_logo_license(l), want, "licence {l:?}");
    }
}

#[test]
fn brand_key_treats_spellings_alike() {
    assert_eq!(brand_key("Warner Bros."), brand_key("warner  bros"));
    assert_eq!(brand_key("Acme, Inc."), brand_key("ACME"));
    assert_eq!(brand_key("  --  "), "", "punctuation alone isn't a name");
}

// ---------------------------------------------------------------- Wikidata and Commons

#[test]
fn best_logo_file_cases() {
    const JAPANESE: &str = "Q5287";
    let c = LogoClaim::of;
    for (name, claims, want) in [
        // As Wikidata has them for the NES: the Japanese console's logo is listed last.
        (
            "English over another language",
            vec![c("normal", "NES logo.svg", WD_ENGLISH), c("normal", "Family Computer logo.svg", JAPANESE)],
            "NES logo.svg",
        ),
        ("no language over another language", vec![c("normal", "Plain.svg", ""), c("normal", "Super Famicom.svg", JAPANESE)], "Plain.svg"),
        ("preferred over everything", vec![c("preferred", "SNES logo.svg", ""), c("normal", "English.svg", WD_ENGLISH)], "SNES logo.svg"),
        ("the last among equals", vec![c("normal", "Old.svg", ""), c("normal", "New.svg", "")], "New.svg"),
        ("another language beats nothing", vec![c("normal", "Only.svg", JAPANESE)], "Only.svg"),
        ("deprecated is never used", vec![c("deprecated", "Wrong.svg", "")], ""),
    ] {
        assert_eq!(best_logo_file(&claims), want, "{name}");
    }
}

// An entity's claims come all together, and other properties' qualifiers hold strings. One of those
// must not stop its logos being read.
#[test]
fn logo_claims_read_beside_other_properties() {
    let claims: std::collections::HashMap<String, Vec<LogoClaim>> = serde_json::from_str(
        r#"{
        "P3984": [{"rank":"normal","mainsnak":{"datavalue":{"value":"a name"}},"qualifiers":{"P1810":[{"datavalue":{"value":"named as"}}]}}],
        "P625": [{"rank":"normal","mainsnak":{"datavalue":{"value":{"latitude":1}}},"qualifiers":{"P585":[{"datavalue":{"value":{"time":"+2020"}}}]}}],
        "P154": [
            {"rank":"normal","mainsnak":{"datavalue":{"value":"NES logo.svg"}},"qualifiers":{"P407":[{"datavalue":{"value":{"id":"Q1860"}}}],"P1810":[{"datavalue":{"value":"NES"}}]}},
            {"rank":"normal","mainsnak":{"datavalue":{"value":"Family Computer logo.svg"}},"qualifiers":{"P407":[{"datavalue":{"value":{"id":"Q5287"}}}]}}
        ]}"#,
    )
    .unwrap();
    assert_eq!(best_logo_file(&claims["P154"]), "NES logo.svg");
}

/// Answers as Wikidata and Commons do. Counts every request.
fn fake_wikimedia(license: &'static str) -> (WikimediaLogos, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let mut m = RgbaImage::new(40, 20);
    for y in 5..15 {
        for x in 10..30 {
            m.put_pixel(x, y, Rgba([10, 10, 10, 255]));
        }
    }
    let pic = png_of(&m);
    let http = mock(move |req| {
        c.fetch_add(1, Ordering::SeqCst);
        if path_of(&req.url) == "/acme.png" {
            return Response::new(200, pic.clone());
        }
        match param(req, "action").as_str() {
            "wbsearchentities" => Response::new(200, json!({"search":[{"id":"Q1"},{"id":"Q2"}]}).to_string()),
            "wbgetentities" => Response::new(
                200,
                json!({"entities":{
                    "Q1":{"labels":{"en":{"value":"Acme Studio"}},"descriptions":{"en":{"value":"home video game console"}},
                          "claims":{"P154":[{"rank":"normal","mainsnak":{"datavalue":{"value":"Acme logo.svg"}}}]}},
                    // A film with the same name: the right word is missing from what it is.
                    "Q2":{"labels":{"en":{"value":"Acme Studio"}},"descriptions":{"en":{"value":"1999 album"}},
                          "claims":{"P154":[{"rank":"normal","mainsnak":{"datavalue":{"value":"Album cover.png"}}}]}}}})
                .to_string(),
            ),
            "query" => Response::new(
                200,
                json!({"query":{"pages":{"1":{"title":"File:Acme logo.svg","imageinfo":[{
                    "thumburl":"https://upload.wikimedia.org/acme.png","descriptionurl":"https://commons.wikimedia.org/wiki/File:Acme_logo.svg",
                    "extmetadata":{"LicenseShortName":{"value":license},"Artist":{"value":"<a href='x'>Some Author</a>"}}}]}}}})
                .to_string(),
            ),
            _ => Response::new(404, ""),
        }
    });
    (WikimediaLogos::new(http).with_apis("http://wd.test/wd", "http://wd.test/c"), calls)
}

fn logo_db() -> (Arc<Db>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path()).unwrap();
    db.lock().execute_batch(LOGOS_SCHEMA).unwrap();
    (Arc::new(db), dir)
}

/// Waits for the background looking to end before the test's folder goes.
fn settle(l: &Logos) {
    let end = Instant::now() + Duration::from_secs(120);
    while l.is_running() {
        assert!(Instant::now() < end, "the logo service was still running when the test ended");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn logo_service_asks_nobody_without_consent() {
    let (src, calls) = fake_wikimedia("PD-textlogo");
    let (db, dir) = logo_db();
    let l = Logos::new(db, dir.path().join("logos")).with_source(Arc::new(src)).with_gap(Duration::from_millis(1)).with_allowed(|| false);
    l.ensure_logo(LOGO_CONSOLE, "Acme Studio").unwrap();
    l.work(&Ctx::background());
    assert_eq!(calls.load(Ordering::SeqCst), 0, "asked Wikimedia without the administrator agreeing");
    settle(&l);
}

#[test]
fn logo_service_downloads_a_console_logo_after_consent() {
    let (src, _) = fake_wikimedia("PD-textlogo");
    let (db, dir) = logo_db();
    let l = Logos::new(db, dir.path().join("logos")).with_source(Arc::new(src)).with_gap(Duration::from_millis(1)).with_allowed(|| true);
    l.ensure_logo(LOGO_CONSOLE, "Acme Studio").unwrap();
    let studio = l.ensure_logo(LOGO_GAME_STUDIO, "Acme Games").unwrap();
    l.work(&Ctx::background());
    let g = l.logo_for(LOGO_CONSOLE, "acme studio").unwrap().expect("a row");
    assert!(g.has && g.source == "wikimedia" && g.license == "PD-textlogo" && g.credit == "Some Author", "logo: {g:?}");
    for v in ["original", "white", "dark"] {
        assert!(l.image_path(&g, v).unwrap().exists(), "{v}");
    }
    // A game studio's is only looked for when an administrator chooses one.
    assert_eq!(l.logo_by_id(studio.id).unwrap().status, LOGO_PENDING, "a game studio's logo was looked for by itself");
    assert_eq!(l.forget_downloaded_kind(LOGO_CONSOLE).unwrap(), 1);
    assert!(!l.image_path(&g, "original").unwrap().exists(), "the file stayed");
    settle(&l);
}

#[test]
fn logo_service_refuses_a_licence_that_does_not_allow_it() {
    let (src, _) = fake_wikimedia("CC BY-NC 4.0");
    let (db, dir) = logo_db();
    let l = Logos::new(db, dir.path().join("logos")).with_source(Arc::new(src)).with_gap(Duration::from_millis(1)).with_allowed(|| true);
    l.ensure_logo(LOGO_CONSOLE, "Acme Studio").unwrap();
    l.work(&Ctx::background());
    assert_eq!(l.logo_for(LOGO_CONSOLE, "Acme Studio").unwrap().unwrap().status, LOGO_NONE);
}

#[test]
fn picking_by_hand_needs_consent_and_a_fresh_answer() {
    let (src, _) = fake_wikimedia("PD-textlogo");
    let (db, dir) = logo_db();
    let off = Logos::new(db.clone(), dir.path().join("a")).with_source(Arc::new(src)).with_allowed(|| false);
    let mut g = off.ensure_logo(LOGO_GAME_STUDIO, "Acme Studio").unwrap();
    assert_eq!(off.pick(&Ctx::background(), &mut g, "", "Acme logo.svg").unwrap_err(), LogoError::NotAgreed);
    let (src, _) = fake_wikimedia("PD-textlogo");
    let on = Logos::new(db, dir.path().join("b")).with_source(Arc::new(src)).with_allowed(|| true);
    assert_eq!(on.pick(&Ctx::background(), &mut g, "", "not offered.svg").unwrap_err(), LogoError::NotFound);
    let got = on.pick(&Ctx::background(), &mut g, "", "Acme logo.svg").unwrap();
    assert!(got.has && got.version == 1, "{got:?}");
    // An upload is the owner's, and survives forgetting what was downloaded.
    let mut other = on.ensure_logo(LOGO_GAME_STUDIO, "Mine").unwrap();
    let up = on.upload(&mut other, &png_of(&RgbaImage::from_pixel(8, 8, Rgba([1, 2, 3, 255])))).unwrap();
    assert!(up.has && up.source == "you");
    assert_eq!(on.forget_downloaded_kind("").unwrap(), 1);
    assert!(on.logo_by_id(other.id).unwrap().has);
}

#[test]
fn the_fetch_only_goes_to_wikimedia() {
    let (src, _) = fake_wikimedia("PD-textlogo");
    let c = LogoCandidate { image_url: "https://evil.example/x.png".into(), ..Default::default() };
    assert!(crate::logos::LogoSource::fetch(&src, &Ctx::background(), &c).is_err());
    assert!(
        is_logo_preview("https://upload.wikimedia.org/x.png")
            && !is_logo_preview("http://upload.wikimedia.org/x.png")
            && !is_logo_preview("https://wikimedia.org.evil.example/x.png")
    );
}

#[test]
fn console_photo_versions() {
    assert_eq!(console_photo_variants("md").len(), 3);
    assert_eq!(photo_variant_of("nes", "famicom").unwrap().label, "Famicom");
    assert_eq!(photo_variant_of("nes", "nonsense").unwrap().id, "nes", "the first when the id is unknown");
    assert!(photo_variant_of("gba", "").is_none());
    assert_eq!(console_wikidata_id("snes"), "Q183259");
    assert_eq!(console_wikidata_id("nosuch"), "");
}
