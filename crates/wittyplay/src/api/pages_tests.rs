// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The tests of the settings and pages routes (Go's api_test, options_test, bezels_test,
//! cheats_test, patches_test, home_test, homespeed_test). A fake host answers as the person who is
//! "on": games 7 and 12 (the Kids profiles may not see 12), a film, and the accounts.

use super::{achievements, background, bezels, cheats, commands, controls, home, options, patches, profiles, setup};
use crate::app::App;
use crate::testhost::serve;
use crate::web::{Done, Who};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use witty::Problem;
use witty::host::{
    GetItemParams, HostApi, HostClient, Item, ItemFile, ItemPage, Libraries, Library, ListItemsParams, Settings, User, Users,
};

fn person(id: i64, name: &str, admin: bool, profile: &str) -> Who {
    Who { id, name: name.into(), admin, profile: profile.into(), limits: vec![], limited: profile == "kids" }
}
fn owner() -> Who {
    person(1, "owner", true, "adult")
}
fn alex() -> Who {
    person(2, "alex", false, "adult")
}
fn sam() -> Who {
    person(3, "sam", false, "adult")
}
fn kit() -> Who {
    person(4, "kit", false, "kids")
}
fn gus() -> Who {
    person(6, "gus", false, "guest")
}

fn game(id: i64, title: &str, console: &str, added: i64, library: &str) -> Item {
    Item {
        id: id.to_string(),
        library: library.into(),
        kind: "game".into(),
        title: title.into(),
        pictures: Some(witty::host::ItemPictures { poster: Some(id.to_string()), ..Default::default() }),
        added: jiff::Timestamp::from_second(added).ok(),
        files: vec![ItemFile { index: 0, name: "a.sfc".into(), path: "/games/a.sfc".into(), size: 1, mime: None, ..Default::default() }],
        fields: [("wittyplay.console".to_string(), json!(console))].into(),
        ..Default::default()
    }
}

/// The fake server: who is asking is whoever the test says.
#[derive(Clone)]
struct Fake {
    who: Arc<AtomicI64>,
    values: Arc<Mutex<BTreeMap<String, Value>>>,
    list_calls: Arc<AtomicUsize>,
    games: Arc<Vec<Item>>,
    /// Answers as the module itself, which sees every game.
    module: bool,
}

impl Fake {
    fn new() -> Self {
        Self {
            who: Arc::new(AtomicI64::new(2)),
            values: Default::default(),
            list_calls: Default::default(),
            module: false,
            games: Arc::new(vec![
                game(7, "A game", "snes", 1, "1"),
                game(12, "Grown-up game", "snes", 2, "1"),
                Item { id: "9".into(), kind: "movie".into(), title: "A film".into(), ..Default::default() },
            ]),
        }
    }
    fn sees(&self, it: &Item) -> bool {
        let who = self.who.load(Ordering::SeqCst);
        self.module || !(it.id == "12" && (who == 4 || who == 5))
    }
}

impl HostApi for Fake {
    type Ctx = ();
    async fn get_item(&self, (): (), id: String, _q: GetItemParams) -> Result<Item, Problem> {
        self.games.iter().find(|i| i.id == id && self.sees(i)).cloned().ok_or_else(|| Problem::new(404, "WM404", "no such item", ""))
    }
    async fn list_items(&self, (): (), q: ListItemsParams) -> Result<ItemPage, Problem> {
        self.list_calls.fetch_add(1, Ordering::SeqCst);
        let ids: Option<Vec<String>> = q.ids.as_ref().map(|s| s.split(',').map(str::to_string).collect());
        let items = self
            .games
            .iter()
            .filter(|i| self.sees(i) && q.kind.as_deref().is_none_or(|k| k == i.kind))
            .filter(|i| q.library.as_deref().is_none_or(|l| l == i.library))
            .filter(|i| ids.as_ref().is_none_or(|v| v.contains(&i.id)))
            .cloned()
            .collect();
        Ok(ItemPage { items, next: None })
    }
    async fn list_libraries(&self, (): ()) -> Result<Libraries, Problem> {
        Ok(Libraries { libraries: vec![Library { id: "1".into(), name: "Games".into(), kind: "games".into(), ..Default::default() }] })
    }
    async fn list_users(&self, (): ()) -> Result<Users, Problem> {
        let u = |id: i64, name: &str, admin| User { id: id.to_string(), name: name.into(), admin, avatar: None };
        Ok(Users {
            users: vec![
                u(1, "owner", true),
                u(2, "alex", false),
                u(3, "sam", false),
                u(4, "kit", false),
                u(5, "kira", false),
                u(6, "gus", false),
            ],
        })
    }
    async fn get_settings(&self, (): ()) -> Result<Settings, Problem> {
        Ok(Settings { values: self.values.lock().unwrap().clone(), ..Default::default() })
    }
}

struct World {
    app: App,
    host: HostClient,
    fake: Fake,
    _dir: tempfile::TempDir,
    _sock: tempfile::TempDir,
}

async fn world() -> World {
    world_with(|_| {}).await
}

async fn world_with(f: impl FnOnce(&Fake)) -> World {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::new();
    f(&fake);
    let (sock, host) = serve(fake.clone()).await;
    World { app: crate::engine::coretest::test_app(dir.path()), host, fake, _dir: dir, _sock: sock }
}

impl World {
    fn as_(&self, w: &Who) -> &Self {
        self.fake.who.store(w.id, Ordering::SeqCst);
        self
    }
}

/// The places for files read in at once are the whole process's, so the tests that read files in
/// take turns instead of running into each other's 503.
static UPLOADS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn ok(d: Done) -> Value {
    let (s, v) = d.unwrap_or_else(|e| panic!("{e:?}"));
    assert!(s == 200 || s == 201, "{s} {v}");
    v
}
fn status(d: Done) -> u16 {
    match d {
        Ok((s, _)) => s,
        Err(e) => e.status,
    }
}
fn body(v: Value) -> Vec<u8> {
    serde_json::to_vec(&v).unwrap()
}
fn q(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn a_png(w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![];
    image::codecs::png::PngEncoder::new(&mut out);
    let img = image::RgbaImage::new(w, h);
    image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

// ---------------------------------------------------------------- controls, profiles, background

#[tokio::test]
async fn controls_and_profiles() {
    let w = world().await;
    let (app, host) = (&w.app, &w.host);
    w.as_(&person(3, "sam", false, "adult"));
    assert_eq!(status(controls::do_get(app, host, host, &sam(), "nosuch", &[]).await), 404);
    let put = |who: &Who, v: Value| controls::do_put(app, who, "snes", &body(v));
    ok(put(&sam(), json!({"kind": "touch", "key": "phone", "orientation": "landscape", "data": null})));
    let c = ok(controls::do_get(app, host, host, &sam(), "snes", &q(&[("device", "phone"), ("game", "7")])).await);
    assert_eq!(c["console"], "snes");
    assert_eq!(c["game"], 7);
    assert!(c["pad"].is_object() || c["pad"].is_string(), "{}", c["pad"]);
    assert!(c["defaults"].is_object());
    // A gamepad's buttons are a profile's: the map once saved by a model's name is neither given nor taken.
    assert!(c["saved"].get("gamepad").is_none());
    assert_eq!(status(put(&sam(), json!({"kind": "gamepad", "key": "Some Pad", "data": {"8": {"b": 1}}}))), 400);
    // A profile for a game: its title comes from the server.
    let made = profiles::do_create(
        app,
        host,
        host,
        &sam(),
        &body(json!({"name": "Mine", "kind": "gamepad", "controller": "045e:028e", "console": "snes", "game": 7, "active": true})),
    )
    .await;
    let (s, p) = made.unwrap();
    assert_eq!(s, 201);
    assert_eq!(p["gameTitle"], "A game");
    let other =
        profiles::do_create(app, host, host, &sam(), &body(json!({"name": "Other", "kind": "gamepad", "console": "snes", "game": 8})))
            .await;
    assert_eq!(status(other), 400, "a game that isn't there");
    let id = p["id"].as_i64().unwrap().to_string();
    assert_eq!(status(profiles::do_get(app, host, &person(4, "k", false, "kids"), &id).await), 404, "someone else's profile");
    let r = ok(profiles::do_resolve(
        app,
        host,
        host,
        &sam(),
        &q(&[("kind", "gamepad"), ("controller", "045e:028e"), ("console", "snes"), ("game", "7")]),
    )
    .await);
    assert_eq!(r["profile"]["name"], "Mine");
    assert_eq!(status(profiles::do_controllers()), 200);
    assert_eq!(ok(background::do_get(app, &sam()))["fit"], "cover");
}

#[tokio::test]
async fn layouts_have_limits() {
    let w = world().await;
    let app = &w.app;
    let put = |v: Value| controls::do_put(app, &alex(), "snes", &body(v));
    assert_eq!(status(put(json!({"kind": "layout", "key": "tablet", "data": {}}))), 400, "not a shape of device");
    assert_eq!(
        status(put(
            json!({"kind": "layout", "key": "tv", "data": {"controls": {"nosuch": {"x": 0.5, "y": 0.5, "size": 0.2, "opacity": 1.0}}}})
        )),
        400
    );
    assert_eq!(
        status(put(
            json!({"kind": "layout", "key": "tv", "data": {"screens": [{"x": 0, "y": 0, "size": 1}, {"x": 0, "y": 0, "size": 1}, {"x": 0, "y": 0, "size": 1}]}})
        )),
        400
    );
    assert_eq!(status(put(json!({"kind": "layout", "key": "tv", "data": {"unknown": 1}}))), 400);
    assert_eq!(status(put(json!({"kind": "wat", "key": "tv", "data": {}}))), 400);
    ok(put(json!({"kind": "layout", "key": "tv", "data": {"screens": [{"x": 0.1, "y": 0.1, "size": 0.5}]}})));
    for n in 0..64 {
        let _ = controls::do_put(
            app,
            &alex(),
            "snes",
            &body(json!({"kind": "touch", "key": format!("d{n}"), "orientation": "landscape", "data": {}})),
        );
    }
    assert_eq!(status(put(json!({"kind": "touch", "key": "late", "orientation": "portrait", "data": {}}))), 409);
}

#[tokio::test]
async fn forget_takes_the_picture_away() {
    let w = world().await;
    let p = background::background_path(&w.app, 5).unwrap();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"jpeg").unwrap();
    background::forget_user(&w.app, 5);
    assert!(!p.exists(), "the picture stayed");
}

#[tokio::test]
async fn a_background_is_checked_and_remade() {
    let _turn = UPLOADS.lock().await;
    let w = world().await;
    let app = &w.app;
    assert_eq!(status(background::do_put(app, &alex(), &body(json!({"fit": "stretch", "x": 1, "y": 1, "dim": 1})))), 400);
    assert_eq!(status(background::do_put(app, &alex(), &body(json!({"fit": "cover", "x": 101, "y": 1, "dim": 1})))), 400);
    assert_eq!(status(background::do_put(app, &alex(), &body(json!({"fit": "contain", "x": 10, "y": 20, "dim": 90})))), 200);
    assert_eq!(status(background::do_upload(app, &gus(), &a_png(32, 32))), 403);
    assert_eq!(status(background::do_upload(app, &alex(), b"not a picture")), 400);
    assert_eq!(status(background::do_upload(app, &alex(), &a_png(4, 4))), 400, "too small");
    let v = ok(background::do_upload(app, &alex(), &a_png(64, 48)));
    assert!(v["version"].as_i64().unwrap() > 0);
    assert_eq!(v["fit"], "contain", "the choices stay when a picture is replaced");
    let got = std::fs::read(background::background_path(app, 2).unwrap()).unwrap();
    assert_eq!(image::guess_format(&got).unwrap(), image::ImageFormat::Jpeg);
    assert_eq!(background::do_image(app, &sam()).unwrap_err().status, 404);
    ok(background::do_delete(app, &alex()));
    assert_eq!(ok(background::do_get(app, &alex()))["version"], 0);
}

// ---------------------------------------------------------------- bezels

#[tokio::test]
async fn images_are_decoded_and_remade() {
    let _turn = UPLOADS.lock().await;
    let w = world().await;
    let app = &w.app;
    let good = a_png(16, 9);
    // Something extra hiding after the image's end must not survive.
    let mut trailer = good.clone();
    trailer.extend_from_slice(b"<script>alert(1)</script>");
    let added = ok(bezels::do_add(app, &alex(), &q(&[("name", "a.png")]), &trailer));
    assert_eq!((added["bezels"][0]["width"].as_i64(), added["bezels"][0]["height"].as_i64()), (Some(16), Some(9)));
    let bid = added["id"].as_i64().unwrap().to_string();
    let file = std::fs::read(bezels::bezel_dir(app, 2).unwrap().join(format!("b{bid}.png"))).unwrap();
    assert!(!file.windows(7).any(|w| w == b"<script"), "what was hiding in the file got through");
    assert!(image::load_from_memory_with_format(&file, image::ImageFormat::Png).is_ok());
    let served = bezels::do_image(app, &alex(), &bid).unwrap();
    assert_eq!(served.headers()["content-type"], "image/png");
    assert_eq!(served.headers()["x-content-type-options"], "nosniff");

    let hostile: [(&str, Vec<u8>); 6] = [
        ("svg", br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#.to_vec()),
        ("html", b"<!doctype html><script>alert(1)</script>".to_vec()),
        ("text", b"hello".to_vec()),
        ("empty", vec![]),
        ("cut in half", good[..good.len() / 2].to_vec()),
        ("gif", b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;".to_vec()),
    ];
    for (name, b) in &hostile {
        assert!(status(bezels::do_add(app, &alex(), &q(&[("name", "x.svg")]), b)) >= 400, "{name} was accepted");
    }
    // A tiny file claiming enormous pixels is refused from its header alone.
    let mut bomb = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = vec![0u8; 13];
    ihdr[..4].copy_from_slice(&60000u32.to_be_bytes());
    ihdr[4..8].copy_from_slice(&60000u32.to_be_bytes());
    ihdr[8] = 8;
    ihdr[9] = 6;
    bomb.extend_from_slice(&13u32.to_be_bytes());
    bomb.extend_from_slice(b"IHDR");
    bomb.extend_from_slice(&ihdr);
    let mut crc = b"IHDR".to_vec();
    crc.extend_from_slice(&ihdr);
    bomb.extend_from_slice(&crc32(&crc).to_be_bytes());
    assert_eq!(status(bezels::do_add(app, &alex(), &q(&[("name", "bomb.png")]), &bomb)), 422);
    assert_eq!(status(bezels::do_add(app, &alex(), &q(&[("name", "big.png")]), &vec![0; bezels::MAX_BEZEL_UPLOAD + 1])), 413);

    // Nobody reaches anyone else's.
    assert_eq!(bezels::do_image(app, &sam(), &bid).unwrap_err().status, 404);
    assert_eq!(status(bezels::do_delete(app, &sam(), &bid)), 404);
    assert!(!ok(bezels::do_list(app, &sam())).to_string().contains("a.png"));
    // A guest only looks; a Kids profile may bring its own.
    assert_eq!(status(bezels::do_add(app, &gus(), &q(&[("name", "x")]), &good)), 403);
    assert_eq!(status(bezels::do_add(app, &kit(), &q(&[("name", "x")]), &good)), 201);
    // There's a limit on how many a person keeps.
    for _ in 0..bezels::MAX_BEZELS {
        let _ = bezels::do_add(app, &alex(), &q(&[("name", "n.png")]), &good);
    }
    assert_eq!(status(bezels::do_add(app, &alex(), &q(&[("name", "n.png")]), &good)), 409);
    ok(bezels::do_delete(app, &alex(), &bid));
    assert!(!bezels::bezel_dir(app, 2).unwrap().join(format!("b{bid}.png")).exists(), "the file stayed");
    bezels::forget_user(app, 2);
    assert!(!bezels::bezel_dir(app, 2).unwrap().exists(), "an account's images stayed");
}

fn crc32(b: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &x in b {
        c ^= u32::from(x);
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

// ---------------------------------------------------------------- cheats

#[tokio::test]
async fn cheats_are_each_persons_own() {
    let _turn = UPLOADS.lock().await;
    let w = world().await;
    let (app, host) = (&w.app, &w.host);
    w.as_(&alex());
    ok(cheats::do_put(app, host, &alex(), "7", &body(json!({"cheats": [{"label": "x", "code": "ABC", "enabled": true}]}))).await);
    assert!(!ok(cheats::do_get(app, host, &sam(), "7").await).to_string().contains("ABC"), "another person read the cheats");
    assert!(ok(cheats::do_get(app, host, &alex(), "7").await).to_string().contains("ABC"));
    assert_eq!(status(cheats::do_put(app, host, &alex(), "7", &body(json!({"cheats": [{"code": "<script>"}]}))).await), 400);
    w.as_(&kit());
    assert_eq!(status(cheats::do_put(app, host, &kit(), "12", &body(json!({"cheats": []}))).await), 404, "a game the profile may not see");
}

#[tokio::test]
async fn cheat_files_are_read_not_kept() {
    let _turn = UPLOADS.lock().await;
    let w = world().await;
    let (app, host) = (&w.app, &w.host);
    let file = b"cheats = 1\ncheat0_desc = \"Lives\"\ncheat0_code = \"7E0DBE:09\"\ncheat0_enable = true\n";
    let got = ok(cheats::do_import(host, "7", file).await);
    assert!(got.to_string().contains("Lives"), "{got}");
    assert!(!ok(cheats::do_get(app, host, &alex(), "7").await).to_string().contains("Lives"), "an import was kept before it was saved");
    assert_eq!(status(cheats::do_import(host, "7", &vec![0; 3 << 20]).await), 413);
}

// ---------------------------------------------------------------- patches

/// An IPS patch that writes byte 'x' at offset 1.
fn an_ips() -> Vec<u8> {
    let mut v = b"PATCH".to_vec();
    v.extend_from_slice(&[0, 0, 1, 0, 1, b'x']);
    v.extend_from_slice(b"EOF");
    v
}

#[tokio::test]
async fn patches_are_for_grown_ups_and_their_own() {
    let _turn = UPLOADS.lock().await;
    let w = world().await;
    let (app, host) = (&w.app, &w.host);
    assert_eq!(status(patches::do_add(app, host, &gus(), "7", &q(&[("name", "x")]), &an_ips()).await), 403);
    assert_eq!(status(patches::do_add(app, host, &kit(), "7", &q(&[("name", "x")]), &an_ips()).await), 403);
    assert_eq!(status(patches::do_add(app, host, &alex(), "7", &[], b"not a patch").await), 422);
    let list = ok(patches::do_add(app, host, &alex(), "7", &q(&[("name", "../../evil.ips")]), &an_ips()).await);
    let p = &list[0];
    assert!(!p["name"].as_str().unwrap().contains(['/', '\\']) && p["enabled"] == true && p["kind"] == "ips", "{list}");
    let pid = p["id"].as_i64().unwrap();
    assert!(patches::patch_file(&patches::patch_dir(app, 2, 7).unwrap(), pid).exists());
    assert!(!ok(patches::do_list(app, host, &sam(), "7").await).to_string().contains("evil"));
    let ids = pid.to_string();
    assert_eq!(status(patches::do_put(app, host, &sam(), "7", &ids, &body(json!({"enabled": false}))).await), 404);
    assert_eq!(status(patches::do_delete(app, host, &sam(), "7", &ids).await), 404);

    // It applies to a copy of the game, never the game.
    let rom_dir = tempfile::tempdir().unwrap();
    let rom = rom_dir.path().join("game.sfc");
    std::fs::write(&rom, b"abcd").unwrap();
    let out = patches::patch_rom(app, 2, 7, &rom).await;
    assert_ne!(out.rom, rom);
    assert_eq!(std::fs::read(&out.rom).unwrap(), b"axcd");
    assert!(out.notices.is_empty(), "{:?}", out.notices);
    if let Some(c) = out.cleanup {
        std::fs::remove_dir_all(c).unwrap();
    }
    assert_eq!(std::fs::read(&rom).unwrap(), b"abcd", "the game itself changed");
    ok(patches::do_put(app, host, &alex(), "7", &ids, &body(json!({"enabled": false}))).await);
    assert_eq!(patches::patch_rom(app, 2, 7, &rom).await.rom, rom, "a patch that's off was applied");
    ok(patches::do_delete(app, host, &alex(), "7", &ids).await);
    assert!(!patches::patch_file(&patches::patch_dir(app, 2, 7).unwrap(), pid).exists(), "the file stayed");
}

#[tokio::test]
async fn patches_have_limits() {
    let _turn = UPLOADS.lock().await;
    let w = world().await;
    let (app, host) = (&w.app, &w.host);
    for i in 0..patches::MAX_GAME_PATCHES {
        assert_eq!(status(patches::do_add(app, host, &alex(), "7", &[], &an_ips()).await), 201, "{i}");
    }
    assert_eq!(status(patches::do_add(app, host, &alex(), "7", &[], &an_ips()).await), 409, "one too many");
    app.play.account_limit.store(10, Ordering::SeqCst);
    let e = patches::do_add(app, host, &alex(), "12", &[], &an_ips()).await;
    app.play.account_limit.store(crate::files::MAX_ACCOUNT_GAME_BYTES, Ordering::SeqCst);
    let e = e.unwrap_err();
    assert!(e.status == 409 && e.message.contains("GB"), "{e:?}");
    patches::forget_user(app, 2);
    let dir = patches::patch_dir(app, 2, 7).unwrap();
    assert!(!dir.exists(), "an account's patches stayed");
}

// ---------------------------------------------------------------- settings

async fn put_as(w: &World, who: &Who, v: Value) -> Done {
    options::do_put(&w.app, &w.host, who, &body(v)).await
}

async fn get_as(w: &World, who: &Who, qs: &[(&str, &str)]) -> Done {
    w.as_(who);
    options::do_get(&w.app, &w.host, who, &q(qs)).await
}

fn resolved(v: &Value, key: &str) -> Value {
    v["resolved"]["values"][key].clone()
}

#[tokio::test]
async fn game_settings_follow_their_levels() {
    let w = world().await;
    let (app, host) = (&w.app, &w.host);
    w.as_(&alex());
    let me = alex();
    let put = |level: &str, values: Value| put_as(&w, &me, json!({"level": level, "item": 7, "settings": values}));
    ok(put("person", json!({"display.scanlines": 0.2})).await);
    ok(put("console", json!({"display.scanlines": 0.3})).await);
    let v = ok(put("game", json!({"display.scanlines": 0.4, "made.up": 1, "display.curve": 42})).await);
    assert_eq!(v["ignored"].as_array().unwrap().len(), 2, "what wasn't used should be listed: {}", v["ignored"]);
    let s = ok(get_as(&w, &alex(), &[("item", "7")]).await);
    assert_eq!(resolved(&s, "display.scanlines"), 0.4);
    assert_eq!(s["resolved"]["sources"]["display.scanlines"], "game");
    // Taking the game's away shows the console's.
    w.as_(&alex());
    ok(put("game", json!({"display.scanlines": null})).await);
    assert_eq!(resolved(&ok(get_as(&w, &alex(), &[("item", "7")]).await), "display.scanlines"), 0.3);
    // Nothing of one person's is another's.
    assert_ne!(resolved(&ok(get_as(&w, &sam(), &[("item", "7")]).await), "display.scanlines"), 0.3);
    // Resetting clears a level.
    w.as_(&alex());
    ok(options::do_put(app, host, &alex(), &body(json!({"level": "console", "item": 7, "reset": true}))).await);
    assert_eq!(resolved(&ok(get_as(&w, &alex(), &[("console", "snes")]).await), "display.scanlines"), 0.2);
    // A game or a console that isn't there, or isn't theirs to see.
    for qs in [[("item", "8")], [("item", "12")], [("console", "nosuch")]] {
        assert_eq!(status(get_as(&w, &kit(), &qs).await), 404, "{qs:?}");
    }
    w.as_(&alex());
    assert_eq!(
        status(options::do_put(app, host, &alex(), &body(json!({"level": "game", "settings": {}}))).await),
        400,
        "a game level with no game"
    );
}

#[tokio::test]
async fn only_an_admin_sets_what_everyone_starts_with() {
    let w = world().await;
    let (app, host) = (&w.app, &w.host);
    assert_eq!(status(put_as(&w, &alex(), json!({"level": "server", "settings": {"display.scanlines": 0.9}})).await), 403);
    ok(put_as(&w, &owner(), json!({"level": "server", "settings": {"display.scanlines": 0.5, "osd.on": true}})).await);
    ok(put_as(&w, &owner(), json!({"level": "serverConsole", "console": "snes", "settings": {"display.glow": 0.25}})).await);
    let s = ok(options::do_get(app, host, &alex(), &q(&[("item", "7")])).await);
    assert_eq!(resolved(&s, "display.scanlines"), 0.5);
    assert_eq!(s["resolved"]["sources"]["display.scanlines"], "server");
    assert_eq!(resolved(&s, "display.glow"), 0.25);
    // And anyone can still choose otherwise for themselves.
    ok(put_as(&w, &alex(), json!({"level": "person", "settings": {"display.scanlines": 0.1}})).await);
    let s = ok(options::do_get(app, host, &alex(), &q(&[("item", "7")])).await);
    assert_eq!(resolved(&s, "display.scanlines"), 0.1);
}

#[tokio::test]
async fn what_the_server_allows_comes_from_its_settings() {
    let w = world_with(|f| {
        let mut v = f.values.lock().unwrap();
        v.insert("gamingMaxSpeed".into(), json!(3));
        v.insert("gamingRunAhead".into(), json!(false));
    })
    .await;
    let s = ok(options::do_get(&w.app, &w.host, &alex(), &[]).await);
    assert_eq!(s["limits"]["maxSpeed"], 3.0, "{}", s["limits"]);
    assert_eq!(s["limits"]["runAhead"], false);
}

#[tokio::test]
async fn a_settings_file_goes_through_the_api() {
    let w = world().await;
    let (app, host) = (&w.app, &w.host);
    let v = ok(options::do_validate(
        app,
        host,
        &alex(),
        &body(json!({"item": 7, "document": "{\n \"settings\": {\n  \"display.curve\": 42\n }\n}"})),
    )
    .await);
    assert_eq!(v["ok"], false);
    assert_eq!(v["report"]["errors"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["report"]["errors"][0]["line"], 3);
    // A bad file changes nothing.
    ok(options::do_put(app, host, &alex(), &body(json!({"level": "game", "item": 7, "settings": {"display.curve": 0.5}}))).await);
    let bad =
        options::do_put(app, host, &alex(), &body(json!({"level": "game", "item": 7, "document": r#"{"settings":{"display.curve":42}}"#})))
            .await;
    let (s, report) = bad.unwrap();
    assert_eq!(s, 422);
    assert_eq!(report["error"], "This settings file has mistakes, so nothing was changed.");
    let s = ok(options::do_get(app, host, &alex(), &q(&[("item", "7")])).await);
    assert_eq!(resolved(&s, "display.curve"), 0.5, "a bad file changed something");
    // A good one replaces the level.
    let s = ok(options::do_put(
        app,
        host,
        &alex(),
        &body(json!({"level": "game", "item": 7, "document": r#"{"wittyplay":1,"settings":{"display.glow":0.3},"exec":"rm -rf /"}"#})),
    )
    .await);
    assert_eq!(resolved(&s, "display.glow"), 0.3);
    assert_ne!(resolved(&s, "display.curve"), 0.5);
    assert!(s["ignored"].to_string().contains("exec"), "what was ignored wasn't said: {}", s["ignored"]);
    // Too large is refused without being read.
    let huge = " ".repeat(wittyplay_core::custom::MAX_CUSTOM_SIZE * 3);
    assert_ne!(status(options::do_validate(app, host, &alex(), &body(json!({"item": 7, "document": huge}))).await), 200);
}

#[tokio::test]
async fn settings_schema_and_core_options() {
    let w = world().await;
    let s = ok(options::do_schema());
    assert!(s["maxSlot"].is_number() && s["presets"].is_array() || s["presets"].is_object(), "{s}");
    assert_eq!(s["levels"], json!(["server", "serverConsole", "person", "console", "game"]));
    // With no core for the console, nothing is known, and nothing breaks.
    let co = ok(options::do_core_options(&w.app, &w.host, &alex(), "7").await);
    assert_eq!(co["known"], false);
    assert!(co["options"].is_array());
    // What a core said it offers is kept, and shown for its games.
    crate::engine::coretest::put_cores(&w.app, &["bsnes"]);
    let info: wittyplay_core::settings::OptionInfo =
        serde_json::from_value(json!({"key": "bsnes_region", "label": "Region", "choices": ["auto", "pal"], "default": "auto"})).unwrap();
    options::keep_core_options(&w.app, "bsnes", &[info]);
    let co = ok(options::do_core_options(&w.app, &w.host, &alex(), "7").await);
    assert_eq!(
        (co["core"].as_str(), co["known"].as_bool(), co["options"].as_array().map(Vec::len)),
        (Some("bsnes"), Some(true), Some(1)),
        "{co}"
    );
    w.as_(&kit());
    assert_eq!(status(options::do_core_options(&w.app, &w.host, &kit(), "12").await), 404, "a game the profile may not see");
}

#[tokio::test]
async fn setup_is_for_administrators() {
    let w = world().await;
    let app = &w.app;
    assert_eq!(setup::do_setup(app, &alex(), b"{}").unwrap_err().message, "Only an administrator sets up WittyPlay.");
    assert_eq!(setup::do_setup(app, &owner(), b"{\"skip\":1}").unwrap_err().message, "A step's end is {skip}.");
    assert_eq!(ok(setup::do_setup(app, &owner(), b"{\"skip\":true}")), json!({"ok": true, "skipped": true}));
    assert_eq!(ok(setup::do_setup(app, &owner(), b"")), json!({"ok": true, "skipped": false}));
}

// ---------------------------------------------------------------- the games home

fn note_played(app: &App, user: i64, item: i64, plays: i64, last: i64) {
    app.db()
        .unwrap()
        .lock()
        .execute(
            "INSERT INTO wittyplay_game_meta(user_id, item_id, plays, last_played) VALUES(?,?,?,?) ON CONFLICT(user_id, item_id) DO UPDATE SET plays = excluded.plays, last_played = excluded.last_played",
            rusqlite::params![user, item, plays, last],
        )
        .unwrap();
}

fn home_world() -> Fake {
    let mut f = Fake::new();
    f.games = Arc::new(vec![
        game(10, "Ten", "wittytest", 10, "1"),
        game(11, "Eleven", "nosuch", 11, "1"),
        game(12, "Twelve", "snes", 12, "1"),
        game(20, "Twenty", "snes", 20, "2"),
    ]);
    f
}

#[tokio::test]
async fn games_home() {
    let dir = tempfile::tempdir().unwrap();
    let fake = home_world();
    let (_sock, host) = serve(fake.clone()).await;
    let (_sock2, module) = serve(Fake { module: true, ..fake.clone() }).await;
    let app = App::new(Some(dir.path().to_path_buf()));
    assert_eq!(status(home::do_home(&app, &host, &module, &kit(), &q(&[("library", "99")])).await), 404, "no such library");
    assert_eq!(status(home::do_home(&app, &host, &module, &kit(), &[]).await), 200, "no library named: all of them");
    // User 4 plays 10 (with an automatic save) and favours 11; and 20, in another library, and 12,
    // which they may not see.
    fake.who.store(4, Ordering::SeqCst);
    for (id, at) in [(10, 100), (20, 90), (12, 80)] {
        note_played(&app, 4, id, 1, at);
    }
    crate::personal::set_game_meta_column(&app, 4, 11, "favourite", &1).unwrap();
    let saves = app.save_dir(4, 10).unwrap();
    std::fs::create_dir_all(&saves).unwrap();
    std::fs::write(saves.join("auto.state"), b"x").unwrap();
    let mine = ok(home::do_home(&app, &host, &module, &kit(), &q(&[("library", "1")])).await);
    for key in ["hero", "continue", "recent", "favourites", "favouriteIds", "mostPlayed", "shelves"] {
        assert!(mine.get(key).is_some(), "the answer has no {key}: {mine}");
    }
    assert_eq!(mine["shelves"], json!([]));
    let ids = |k: &str| mine[k].as_array().unwrap().iter().map(|i| i["id"].as_i64().unwrap()).collect::<Vec<_>>();
    assert_eq!(ids("recent"), [11, 10], "recent, newest first, only what they see");
    let cont = mine["continue"].as_array().unwrap();
    assert_eq!(cont.len(), 1, "{cont:?}");
    assert_eq!(
        (cont[0]["item"]["id"].as_i64(), cont[0]["plays"].as_i64(), cont[0]["save"]["hasThumb"].as_bool()),
        (Some(10), Some(1), Some(false))
    );
    // every game is in the shape the listing answers, with this person's own marks
    let fav = &mine["favourites"][0];
    assert_eq!(
        (fav["id"].clone(), fav["libraryId"].clone(), fav["favourite"].clone(), fav["plays"].clone()),
        (json!(11), json!(1), json!(true), json!(0))
    );
    assert_eq!(
        (cont[0]["item"]["plays"].clone(), cont[0]["item"]["lastPlayed"].clone(), cont[0]["item"]["favourite"].clone()),
        (json!(1), json!(100), json!(false))
    );
    assert_eq!(mine["mostPlayed"][0]["plays"], 1);
    assert_eq!(ids("favourites"), [11]);
    assert_eq!(mine["favouriteIds"], json!([11]));
    assert_eq!(ids("mostPlayed"), [10]);
    assert_eq!(ids("hero"), [10, 11], "what they play, then what they love");
    // Someone else sees none of user 4's own lists, and 12 is theirs to see.
    fake.who.store(3, Ordering::SeqCst);
    let theirs = ok(home::do_home(&app, &host, &module, &sam(), &q(&[("library", "1")])).await);
    assert!(theirs["favourites"].as_array().unwrap().is_empty() && theirs["continue"].as_array().unwrap().is_empty());
    assert_eq!(theirs["recent"].as_array().unwrap().len(), 3);
}

/// The home screen read a library one page at a time: the Go one asked the server about 17 times,
/// one shelf after another. Here it reads the library once and cuts the shelves from it.
#[tokio::test]
async fn games_home_asks_the_host_a_few_times() {
    let dir = tempfile::tempdir().unwrap();
    let mut fake = Fake::new();
    let mut games = vec![];
    for i in 0..60 {
        let mut g = game(100 + i, &format!("Game {i}"), "snes", i, "1");
        g.detail = Some(witty::host::ItemDetail {
            genres: vec![format!("Genre {}", i % 6)],
            score: Some(5.0 + (i % 5) as f64),
            ..Default::default()
        });
        games.push(g);
    }
    fake.games = Arc::new(games);
    let (_sock, host) = serve(fake.clone()).await;
    let (_sock2, module) = serve(Fake { module: true, ..fake.clone() }).await;
    let app = App::new(Some(dir.path().to_path_buf()));
    let v = ok(home::do_home(&app, &host, &module, &sam(), &q(&[("library", "1")])).await);
    let shelves = v["shelves"].as_array().unwrap();
    assert_eq!(shelves.len(), 6, "six genres of ten games each");
    assert!(v.to_string().contains("Genre 5"));
    let calls = fake.list_calls.load(Ordering::SeqCst);
    assert!(calls <= 2, "{calls} questions to the host");
    // the library is in the index now: the next home asks the host for no games
    ok(home::do_home(&app, &host, &module, &sam(), &q(&[("library", "1")])).await);
    assert_eq!(fake.list_calls.load(Ordering::SeqCst), calls);
}

#[tokio::test]
async fn game_check_says_what_the_console_has() {
    let w = world().await;
    let c = ok(home::do_check(&w.app, &w.host, "7").await);
    assert_eq!(c["ready"], false);
    assert_eq!(c["reason"], "core", "no core is installed for it");
    w.as_(&kit());
    assert_eq!(status(home::do_check(&w.app, &w.host, "12").await), 404, "a game they may not see");
    assert_eq!(status(home::do_check(&w.app, &w.host, "999999").await), 404);
}

#[tokio::test]
async fn achievements_say_why_there_are_none() {
    let w = world().await;
    let a = ok(achievements::do_list(&w.app, &w.host, "7").await);
    assert_eq!(a["state"], "nokey");
    assert!(a["achievements"].as_array().unwrap().is_empty());
    assert_eq!(achievements::do_badge(&w.app, &w.host, "7", "../x").await.unwrap_err().message, "bad badge name");
    assert_eq!(achievements::do_badge(&w.app, &w.host, "7", "12345").await.unwrap_err().message, "no such badge");
    assert_eq!(achievements::do_badge(&w.app, &w.host, "9", "12345").await.unwrap_err().status, 404, "not a game");
}

/// A command as an app posts it.
fn command(item: Option<&str>, params: Value) -> witty::module::CommandRequest {
    witty::module::CommandRequest {
        screen: "wittyplay-test".into(),
        item: item.map(str::to_string),
        params: params.as_object().cloned().unwrap_or_default().into_iter().collect(),
        ..Default::default()
    }
}

/// Every command answers an Answer: `{refresh: true}` when it has nothing more to say, `errors` by control
/// name for what someone typed, and a Problem for a failure.
#[tokio::test]
async fn commands_answer_an_answer() {
    let w = world().await;
    async fn run(w: &World, who: Who, name: &str, r: witty::module::CommandRequest) -> Result<witty::Answer, crate::web::Fail> {
        commands::run(&w.app, &w.host, &who, name, &r).await
    }
    let refresh = json!({"refresh": true});

    let a = run(&w, owner(), "setup.later", command(None, json!({}))).await.unwrap();
    assert_eq!(json!(a), refresh);
    assert_eq!(run(&w, alex(), "setup.done", command(None, json!({}))).await.unwrap_err().status, 403, "an administrator's");

    // The choices a person makes for friends, one at a time or both.
    let a = run(&w, alex(), "online.share", command(None, json!({"value": false}))).await.unwrap();
    assert_eq!(json!(a), refresh);
    assert_eq!(ok(super::online::do_online_me(&w.app, &alex()))["sharePlaying"], false);
    let a = run(&w, alex(), "online.set", command(None, json!({"sharePlaying": true, "appearOnline": true}))).await.unwrap();
    assert_eq!(json!(a), refresh);
    assert_eq!(ok(super::online::do_online_me(&w.app, &alex()))["sharePlaying"], true);

    // A code that is no game's is the code field's error; the form stays open.
    let a = run(&w, alex(), "room.join", command(None, json!({"code": "nope"}))).await.unwrap();
    assert!(json!(a)["errors"]["code"].as_str().is_some_and(|m| !m.is_empty()), "{a:?}");
    assert_eq!(json!(a).as_object().map(|o| o.len()), Some(1));

    // What a command is about is its item; without it, a Problem.
    assert_eq!(run(&w, alex(), "memory.delete", command(None, json!({"name": "1.png"}))).await.unwrap_err().status, 400);
    assert_eq!(
        run(&w, alex(), "memory.delete", command(Some("7"), json!({"name": "1.png"}))).await.unwrap_err().status,
        404,
        "no such memory"
    );
    assert_eq!(run(&w, alex(), "state.delete", command(Some("7"), json!({"slot": 3}))).await.unwrap_err().status, 404, "no such save");
    assert_eq!(run(&w, alex(), "state.save", command(Some("nobody"), json!({}))).await.unwrap_err().status, 400, "a slot is a number");
    assert_eq!(run(&w, alex(), "nothing.at.all", command(None, json!({}))).await.unwrap_err().status, 404);
}

// ---------------------------------------------------------------- limits on profiles and bezels

#[tokio::test]
async fn a_profile_too_large_or_one_too_many_is_refused() {
    let w = world().await;
    let (app, host) = (&w.app, &w.host);
    w.as_(&person(3, "sam", false, "adult"));
    let profile = |name: &str| body(json!({"name": name, "kind": "gamepad", "console": "snes"}));
    // The route takes 32 KB at most (api.json); a profile itself is 16 KB at most.
    let mut large = profile("Large");
    large.resize(wittyplay_core::profiles::MAX_PROFILE_SIZE + 1, b' ');
    assert_eq!(status(profiles::do_create(app, host, host, &sam(), &large).await), 400, "more than a profile may be");
    large.truncate(wittyplay_core::profiles::MAX_PROFILE_SIZE);
    assert_eq!(status(profiles::do_create(app, host, host, &sam(), &large).await), 201, "16 KB is taken");
    for n in 1..200 {
        assert_eq!(status(profiles::do_create(app, host, host, &sam(), &profile(&format!("Profile {n}"))).await), 201, "{n}");
    }
    let more = profiles::do_create(app, host, host, &sam(), &profile("One more")).await;
    assert_eq!(status(more), 409, "200 is all a person keeps");
}

#[tokio::test]
async fn deleting_a_bezel_takes_it_out_of_the_settings_that_used_it() {
    let _turn = UPLOADS.lock().await;
    let w = world().await;
    let app = &w.app;
    let add = |who: &Who| {
        let added = ok(bezels::do_add(app, who, &q(&[("name", "frame.png")]), &a_png(16, 9)));
        added["id"].as_i64().unwrap()
    };
    let (gone, kept, others) = (add(&alex()), add(&alex()), add(&sam()));
    // The levels: the person's own ("", 0), a console's and a game's.
    let set = |user: i64, console: &str, item: i64, data: Value| {
        app.db()
            .unwrap()
            .lock()
            .execute(
                "INSERT INTO wittyplay_settings(user_id, console, item_id, data, updated_at) VALUES(?,?,?,?,0)",
                rusqlite::params![user, console, item, json!({ "settings": data }).to_string()],
            )
            .unwrap();
    };
    let user = alex().id;
    set(user, "", 0, json!({"display.bezel": "image", "display.bezelImage": gone, "audio.mute": true}));
    set(user, "snes", 0, json!({"display.bezel": "image", "display.bezelImage": kept}));
    set(user, "", 7, json!({"display.bezelImage": gone}));
    set(sam().id, "", 0, json!({"display.bezel": "image", "display.bezelImage": others}));

    ok(bezels::do_delete(app, &alex(), &gone.to_string()));

    let db = app.db().unwrap();
    let c = db.lock();
    let mut st = c.prepare("SELECT user_id, console, item_id, data FROM wittyplay_settings").unwrap();
    let rows: Vec<(i64, String, i64, Value)> = st
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                serde_json::from_str::<Value>(&r.get::<_, String>(3)?).unwrap_or_default()["settings"].clone(),
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .filter(|(_, _, _, d): &(i64, String, i64, Value)| d.as_object().is_some_and(|o| !o.is_empty()))
        .collect();
    let of = |who: i64, console: &str, item: i64| rows.iter().find(|r| r.0 == who && r.1 == console && r.2 == item).map(|r| r.3.clone());
    assert_eq!(of(user, "", 0), Some(json!({"audio.mute": true})), "back to none, the rest kept");
    assert_eq!(of(user, "snes", 0), Some(json!({"display.bezel": "image", "display.bezelImage": kept})), "another bezel stays");
    assert_eq!(of(user, "", 7), None, "{rows:?}");
    assert_eq!(of(sam().id, "", 0), Some(json!({"display.bezel": "image", "display.bezelImage": others})), "someone else's");
}
