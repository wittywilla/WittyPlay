// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The server's game settings: what each takes, and what it does to the games started under it.

use super::games::archive_settings;
use super::gaming::core_fixes_on;
use super::gaming_settings::do_put;
use super::options::game_limits;
use crate::app::App;
use crate::engine::coretest::test_app;
use crate::testhost::serve;
use crate::web::Who;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use witty::Problem;
use witty::host::{HostApi, HostClient, Settings, SettingsPut};

/// A server that keeps the settings it is given.
#[derive(Default, Clone)]
struct Keeps(Arc<Mutex<BTreeMap<String, Value>>>);

impl HostApi for Keeps {
    type Ctx = ();
    async fn get_settings(&self, (): ()) -> Result<Settings, Problem> {
        Ok(Settings { values: self.0.lock().unwrap().clone(), ..Default::default() })
    }
    async fn put_settings(&self, (): (), body: SettingsPut) -> Result<(), Problem> {
        let mut m = self.0.lock().unwrap();
        for (k, v) in body.values {
            if v.is_null() {
                m.remove(&k);
            } else {
                m.insert(k, v);
            }
        }
        Ok(())
    }
}

struct Server {
    _data: tempfile::TempDir,
    _sock: tempfile::TempDir,
    app: App,
    host: HostClient,
    kept: Keeps,
}

async fn server() -> Server {
    let data = tempfile::tempdir().unwrap();
    let kept = Keeps::default();
    let (sock, host) = serve(kept.clone()).await;
    Server { app: test_app(data.path()), host, kept, _data: data, _sock: sock }
}

impl Server {
    /// An administrator saves one setting; the status answered.
    async fn save(&self, key: &str, value: &str) -> u16 {
        let admin = Who { id: 1, admin: true, ..Default::default() };
        let body = json!({ key: value }).to_string();
        match do_put(&self.app, &self.host, &admin, body.as_bytes()).await {
            Ok((s, _)) => s,
            Err(e) => e.status,
        }
    }

    fn kept(&self, key: &str) -> Option<Value> {
        self.kept.0.lock().unwrap().get(key).cloned()
    }
}

/// A setting, the texts it takes with what is kept for each, and the texts it refuses.
type Range<'a> = (&'a str, &'a [(&'a str, Value)], &'a [&'a str]);

/// Each setting takes its whole range, keeps it as its own type, and refuses what lies outside it, leaving
/// what was there.
#[tokio::test]
async fn each_game_setting_takes_only_its_range() {
    let s = server().await;
    let rows: [Range<'_>; 5] = [
        ("gamingResolution", &[("1", json!("1")), ("2", json!("2")), ("3", json!("3")), ("4", json!("4"))], &["0", "5", "1.5", "x"]),
        ("gamingRewindMB", &[("0", json!(0)), ("512", json!(512))], &["-1", "513", "1.5", "x"]),
        ("gamingGpuFrames", &[("0", json!(false)), ("1", json!(true))], &["2", "true"]),
        ("gamingCoreFixes", &[("0", json!(false)), ("1", json!(true))], &["2", "off"]),
        ("gamingUnpackGB", &[("1", json!(1)), ("100000", json!(100_000))], &["0", "100001", "-1"]),
    ];
    for (key, good, bad) in rows {
        for (value, kept) in good {
            assert_eq!(s.save(key, value).await, 200, "{key}={value}");
            assert_eq!(s.kept(key).as_ref(), Some(kept), "{key}={value}");
        }
        let before = s.kept(key);
        for value in bad {
            assert_eq!(s.save(key, value).await, 400, "{key}={value}");
            assert_eq!(s.kept(key), before, "{key}={value} changed it");
        }
    }
}

#[tokio::test]
async fn the_rewind_memory_is_the_administrators_or_the_machines_default() {
    let s = server().await;
    let small = std::thread::available_parallelism().map_or(1, |n| n.get()) < 4;
    let default: i64 = if small { 16 } else { 32 };
    assert_eq!(game_limits(&s.app, &s.host).await.rewind_bytes, default << 20);
    for (mb, bytes) in [("0", 0), ("1", 1 << 20), ("512", 512 << 20)] {
        assert_eq!(s.save("gamingRewindMB", mb).await, 200);
        assert_eq!(game_limits(&s.app, &s.host).await.rewind_bytes, bytes, "{mb} MB");
    }
    assert_eq!(s.save("gamingRewindMB", "").await, 200);
    assert_eq!(game_limits(&s.app, &s.host).await.rewind_bytes, default << 20);
}

#[tokio::test]
async fn frames_drawn_on_the_card_are_converted_there_unless_turned_off() {
    let s = server().await;
    s.app.play.manager.configure(|c| c.runner = "a-runner".into());
    for (value, on) in [("", true), ("0", false), ("1", true)] {
        assert_eq!(s.save("gamingGpuFrames", value).await, 200);
        crate::planner::configure(&s.app, &s.host).await.unwrap();
        assert_eq!(s.app.play.manager.config().frames_on_card, on, "gamingGpuFrames={value:?}");
    }
}

#[tokio::test]
async fn core_fixes_are_on_unless_turned_off() {
    let s = server().await;
    for (value, on) in [("", true), ("0", false), ("1", true)] {
        assert_eq!(s.save("gamingCoreFixes", value).await, 200);
        assert_eq!(core_fixes_on(&s.app, &s.host).await, on, "gamingCoreFixes={value:?}");
    }
}

#[tokio::test]
async fn unpacked_games_may_take_the_administrators_gigabytes_and_16_unless_said() {
    let s = server().await;
    let limit = async || {
        archive_settings(&s.app, &s.host).await;
        s.app.play.unpack_limit.load(Ordering::Relaxed)
    };
    assert_eq!(limit().await, 16 << 30);
    assert_eq!(s.save("gamingUnpackGB", "3").await, 200);
    assert_eq!(limit().await, 3 << 30);
}

/// The server's region order says which of an archive's versions plays. The order is the whole process's, and other
/// tests start games, which set it as their own server says: so it is set again until the choice was made under it.
#[tokio::test]
async fn the_region_order_chooses_which_version_of_a_game_plays() {
    let s = server().await;
    crate::play::testkit::archive_worker();
    let dir = tempfile::tempdir().unwrap();
    let zip = dir.path().join("Game.zip");
    crate::play::testkit::write_zip_of(&zip, &["Game (USA).sfc", "Game (Japan).sfc", "Game (Europe).sfc"]);
    let list = wittyplay_archive::list(&zip).unwrap();
    let console = wittyplay_core::consoles::by_id("snes").unwrap();
    for (order, plays) in [("japan,europe,usa", "Game (Japan).sfc"), ("europe,usa", "Game (Europe).sfc"), ("usa", "Game (USA).sfc")] {
        assert_eq!(s.save("gamingRegionOrder", order).await, 200);
        let mut chosen = String::new();
        for _ in 0..50 {
            s.app.settings.forget();
            archive_settings(&s.app, &s.host).await;
            chosen = wittyplay_archive::choose(&list, &console, "Game.zip").unwrap().want[0].name.clone();
            if chosen == plays {
                break;
            }
        }
        assert_eq!(chosen, plays, "{order}");
    }
}

/// PLAY-561: the same archive plays the version its library puts first, and the server's where the library has no
/// order of its own; a new order plays the new first one although the old one is still unpacked.
#[tokio::test]
async fn a_librarys_region_order_chooses_what_plays_in_it() {
    use crate::play::prepare::{Held, prepare_rom};
    let s = server().await;
    crate::play::testkit::archive_worker();
    let dir = tempfile::tempdir().unwrap();
    let zip = dir.path().join("Game.zip");
    crate::play::testkit::write_zip_of(&zip, &["Game (USA).sfc", "Game (Japan).sfc", "Game (Europe).sfc"]);
    let console = wittyplay_core::consoles::by_id("snes").unwrap();
    let plays = async |library: i64| {
        archive_settings(&s.app, &s.host).await;
        let held = Held::default();
        let rom = prepare_rom(&s.app, &Default::default(), zip.to_str().unwrap(), &console, "", library, &held).await.unwrap();
        // Each file of the archive holds its own name.
        let what = std::fs::read_to_string(rom).unwrap();
        held.finish();
        what
    };
    assert_eq!(s.save("gamingRegionOrder", "europe").await, 200);
    s.app.set_config("libraryRegions", Some(&json!({"4": ["japan"]}))).unwrap();
    assert_eq!((plays(4).await.as_str(), plays(5).await.as_str()), ("Game (Japan).sfc", "Game (Europe).sfc"));
    s.app.set_config("libraryRegions", Some(&json!({"4": ["usa"]}))).unwrap();
    assert_eq!((plays(4).await.as_str(), plays(5).await.as_str()), ("Game (USA).sfc", "Game (Europe).sfc"));
    s.app.set_config("libraryRegions", Some(&json!({}))).unwrap();
    assert_eq!(plays(4).await, "Game (Europe).sfc");
}
