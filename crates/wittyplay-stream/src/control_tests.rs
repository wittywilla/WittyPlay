// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Saves, undo, speed, rewind, settings and slot names, through the real runner and its test core.
//! Nobody watches, so no encoder is needed: a state can be saved and loaded from a paused game.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use wittyplay_ipc as ipc;

use crate::control::*;
use crate::session::Session;
use crate::testkit::manager;
use crate::{Error, Options};

async fn game(m: &crate::Manager, save: &Path, mut o: Options) -> Option<(Arc<Session>, tempfile::TempDir)> {
    let dir = tempfile::tempdir().unwrap();
    let rom = dir.path().join("game.wittytest");
    std::fs::write(&rom, b"a test game").unwrap();
    if o.user_id == 0 {
        o.user_id = 1;
    }
    o.item_id = 7;
    o.title = "Test".into();
    o.core = ipc::TEST_CORE.into();
    o.rom = rom.to_string_lossy().into_owned();
    o.system_dir = dir.path().to_string_lossy().into_owned();
    o.save_dir = save.to_string_lossy().into_owned();
    Some((m.start(o).await.expect("the game starts"), dir))
}

fn save_dir() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().to_path_buf();
    (d, p)
}

/// Every slot has a name of its own, and the ones that don't exist are refused.
#[test]
fn slot_names() {
    let mut seen = std::collections::HashSet::new();
    for slot in [0, SLOT_UNDO, SLOT_PREV_AUTO, 1, MAX_SLOT] {
        let name = slot_name(slot).unwrap_or_else(|e| panic!("slot {slot}: {e}"));
        assert!(seen.insert(name.clone()), "slot {slot} shares the name {name}");
    }
    for bad in [-1, SLOT_PREV_AUTO_LAST + 1, SLOT_BATTERY_FIRST, i32::MAX] {
        assert!(slot_name(bad).is_err(), "slot {bad} became a name");
    }
}

/// An undo follows a load and goes both ways.
#[tokio::test(flavor = "multi_thread")]
async fn an_undo_follows_a_load_and_goes_both_ways() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let (s, _d) = game(&m, &dir, Options::default()).await.unwrap();
    s.save_state(5).await.unwrap();
    assert!(s.undo().await.is_err(), "there was nothing to undo, but it said there was");
    s.load_state(5).await.unwrap();
    assert!(dir.join("undo.state").exists(), "a load kept no undo");
    s.undo().await.unwrap();
    s.load_state(SLOT_UNDO).await.expect("loading the undo slot");
    s.stop().await;
}

/// Starting over keeps the old automatic save.
#[tokio::test(flavor = "multi_thread")]
async fn starting_over_keeps_the_old_automatic_save() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    std::fs::write(dir.join("auto.state"), b"the old one").unwrap();
    let (s, _d) = game(&m, &dir, Options::default()).await.unwrap(); // not resuming
    s.stop().await;
    assert_eq!(std::fs::read(dir.join("autoprev.state")).unwrap(), b"the old one", "the old save wasn't kept");
    assert_ne!(std::fs::read(dir.join("auto.state")).unwrap(), b"the old one", "the new automatic save wasn't written");
}

/// Resuming doesn't disturb the old save.
#[tokio::test(flavor = "multi_thread")]
async fn resuming_doesnt_disturb_the_old_save() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let (first, _d) = game(&m, &dir, Options::default()).await.unwrap();
    first.stop().await;
    let before = std::fs::read(dir.join("autoprev.state")).ok();
    let (s, _d2) = game(&m, &dir, Options { resume: true, ..Options::default() }).await.unwrap();
    s.stop().await;
    assert_eq!(before, std::fs::read(dir.join("autoprev.state")).ok(), "resuming replaced what starting over had kept");
}

/// The automatic save can be off, and can change while the game runs.
#[tokio::test(flavor = "multi_thread")]
async fn auto_save_can_be_off() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let (s, _d) = game(&m, &dir, Options { no_auto_save: true, ..Options::default() }).await.unwrap();
    s.stop().await;
    assert!(!dir.join("auto.state").exists(), "it saved anyway");
    let (s, _d2) = game(&m, &dir, Options { no_auto_save: true, ..Options::default() }).await.unwrap();
    s.set_auto_save(true);
    s.stop().await;
    assert!(dir.join("auto.state").exists(), "the change wasn't heard");
}

/// A save over its limit is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_save_over_its_limit_is_refused() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let (s, _d) = game(&m, &dir, Options::default()).await.unwrap();
    let f = std::fs::File::create(dir.join("big.bin")).unwrap();
    if f.set_len(MAX_SAVE_BYTES).is_err() {
        crate::testkit::skip("no sparse file here");
        s.stop().await;
        return;
    }
    drop(f);
    assert!(matches!(s.save_state(1).await, Err(Error::SaveFull)));
    let _ = std::fs::remove_file(dir.join("big.bin"));
    s.stop().await;
}

/// Speed is held to the limit given.
#[tokio::test(flavor = "multi_thread")]
async fn speed_is_held_to_the_limit_given() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let (s, _d) = game(&m, &dir, Options { max_speed: 3.0, ..Options::default() }).await.unwrap();
    for (ask, want) in [(100.0, 3.0), (2.0, 2.0), (1.0, 1.0), (0.0001, ipc::SPEED_MIN)] {
        assert_eq!(s.set_speed(ask).unwrap(), want, "asked for {ask}");
    }
    for bad in [0.0, -1.0] {
        assert!(s.set_speed(bad).is_err(), "{bad} was accepted as a speed");
    }
    // A session given no limit runs at normal speed and no faster.
    let (_t2, dir2) = save_dir();
    let (s2, _d2) = game(&m, &dir2, Options { user_id: 2, ..Options::default() }).await.unwrap();
    assert_eq!(s2.set_speed(8.0).unwrap(), 1.0, "no limit given");
    s.stop().await;
    s2.stop().await;
}

/// Rewind needs turning on first.
#[tokio::test(flavor = "multi_thread")]
async fn rewind_needs_turning_on_first() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let (s, _d) = game(&m, &dir, Options::default()).await.unwrap();
    assert!(s.set_rewinding(true).is_err(), "it should say rewind is off");
    let (_t2, dir2) = save_dir();
    let (s2, _d2) = game(
        &m,
        &dir2,
        Options {
            user_id: 2,
            control: Some(ipc::Control { rewind_bytes: Some(1 << 20), ..ipc::Control::default() }),
            ..Options::default()
        },
    )
    .await
    .unwrap();
    s2.set_rewinding(true).unwrap();
    s.stop().await;
    s2.stop().await;
}

/// The core's list arrives, start values take effect, and bad ones don't.
#[tokio::test(flavor = "multi_thread")]
async fn core_options_arrive_and_start_values_take_effect() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let opts = Options {
        core_options: [("test_colours", "inverted"), ("test_speed", "../../etc/passwd"), ("no_such", "x")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        on_core_options: Some(Arc::new(move |_, l| {
            let _ = tx.send(l.to_vec());
        })),
        ..Options::default()
    };
    let (s, _d) = game(&m, &dir, opts).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("the core's list never came");
    let values = |s: &Session| s.core_options().into_iter().map(|o| (o.key, o.value)).collect::<std::collections::BTreeMap<_, _>>();
    let o = values(&s);
    assert_eq!(o.get("test_colours").map(String::as_str), Some("inverted"), "a good value wasn't taken: {o:?}");
    assert_eq!(o.get("test_speed").map(String::as_str), Some("2"), "a value it doesn't list was taken: {o:?}");
    assert!(!o.contains_key("no_such"), "an option it doesn't offer appeared");
    s.set_option("test_speed", "4").unwrap();
    assert!(s.set_option("test_speed", "5").is_err(), "a value it doesn't list wasn't refused");
    assert!(s.set_option("no_such", "1").is_err(), "an option it doesn't offer wasn't refused");
    for o in s.core_options() {
        if o.key == "test_colours" {
            assert!(
                o.category == "Picture"
                    && !o.info.is_empty()
                    && o.default == "normal"
                    && o.labels.get(1).map(String::as_str) == Some("Inverted"),
                "what the core said about it didn't arrive: {o:?}"
            );
        }
    }
    // Settings that say nothing about an option put it back to the core's own default.
    s.apply(ipc::Control::default(), &[("test_speed".to_string(), "4".to_string())].into_iter().collect()).unwrap();
    let end = Instant::now() + Duration::from_secs(3);
    loop {
        let o = values(&s);
        if o.get("test_colours").map(String::as_str) == Some("normal") && o.get("test_speed").map(String::as_str) == Some("4") {
            break;
        }
        assert!(Instant::now() < end, "after applying: {o:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    s.stop().await;
}

/// Safe mode takes no settings.
#[tokio::test(flavor = "multi_thread")]
async fn safe_mode_takes_no_settings() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let on = Some(1 << 20);
    let opts = Options {
        safe_mode: true,
        control: Some(ipc::Control { rewind_bytes: on, ..ipc::Control::default() }),
        cheats: vec![ipc::Cheat { code: "x=1".into(), enabled: true }],
        ..Options::default()
    };
    let (s, _d) = game(&m, &dir, opts).await.unwrap();
    assert!(s.safe() && s.info().safe_mode, "it doesn't say it's in safe mode");
    s.apply(
        ipc::Control { rewind_bytes: on, ..ipc::Control::default() },
        &[("test_colours".to_string(), "inverted".to_string())].into_iter().collect(),
    )
    .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    for o in s.core_options() {
        assert!(!(o.key == "test_colours" && o.value != "normal"), "a setting reached a safe-mode game");
    }
    s.stop().await;
}

/// The settings of a core are listed without a game.
#[tokio::test(flavor = "multi_thread")]
async fn probe_lists_without_a_game() {
    let Some(m) = manager(false) else { return };
    let (_t, tmp) = save_dir();
    let (_s, sys) = save_dir();
    let list = m.probe_options(ipc::TEST_CORE, "", &sys.to_string_lossy(), &tmp).await.unwrap();
    assert!(list.len() == 2 && list[0].key == "test_colours", "got {list:?}");
}

/// What a runner says about its options is cut to size.
#[test]
fn what_a_runner_says_about_its_options_is_cut_to_size() {
    let long = "a".repeat(5000);
    let opt = |key: &str, choices: Vec<String>| ipc::CoreOption { key: key.into(), choices, ..ipc::CoreOption::default() };
    let big: Vec<_> = (0..1074).map(|_| opt("k", vec!["a".into()])).collect();
    assert!(clean_offered(big).len() <= 1024);
    let got = clean_offered(vec![
        opt("", vec!["a".into()]),
        opt(&long, vec!["a".into()]),
        opt("nothing", vec![]),
        opt("long-choice", vec![long.clone()]),
        ipc::CoreOption {
            key: "ok".into(),
            label: long.clone(),
            choices: vec!["a".into(), long.clone()],
            value: long.clone(),
            ..ipc::CoreOption::default()
        },
    ]);
    assert!(
        got.len() == 1
            && got[0].key == "ok"
            && got[0].label.len() <= 300
            && got[0].choices.len() == 1
            && got[0].value.len() <= ipc::MAX_OPTION_VALUE,
        "got {} {:?}",
        got.len(),
        got.first().map(|o| o.key.clone())
    );
}

/// Stats with nobody watching.
#[tokio::test(flavor = "multi_thread")]
async fn stats_with_nobody_watching() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let (s, _d) = game(&m, &dir, Options { max_speed: 2.0, ..Options::default() }).await.unwrap();
    let st = s.stats();
    assert!(!st.core.is_empty() && st.speed == 1.0 && st.paused && st.game_fps == 0.0, "{st:?}");
    assert_eq!(s.info().max_speed, 2.0);
    s.stop().await;
}

/// `for_user` finds only that person's game.
#[tokio::test(flavor = "multi_thread")]
async fn for_user_finds_only_that_persons_game() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let (s, _d) = game(&m, &dir, Options::default()).await.unwrap();
    assert!(m.for_user(1).is_some_and(|f| Arc::ptr_eq(&f, &s)), "didn't find it");
    assert!(m.for_user(2).is_none(), "found someone else's");
    s.stop().await;
}

/// Slot names are cleaned and counted in characters, not bytes.
#[test]
fn clean_slot_name_cleans() {
    let long = "ü".repeat(MAX_SLOT_NAME_RUNES);
    for (input, want) in [
        ("", ""),
        ("   ", ""),
        ("Before the boss", "Before the boss"),
        ("  two\tlines\nhere  ", "two lines here"),
        ("bell\x07 and  spaces", "bell and spaces"),
        (long.as_str(), long.as_str()),
    ] {
        assert_eq!(clean_slot_name(input).unwrap(), want, "{input:?}");
    }
    assert!(matches!(clean_slot_name(&format!("{long}x")), Err(Error::SlotNameTooLong)), "a name over the limit");
}

/// A slot's note takes a name, and only a slot that exists.
#[test]
fn name_slot_writes_the_note() {
    let (_t, dir) = save_dir();
    assert!(matches!(name_slot(&dir, 1, "x"), Err(Error::NoSlot)), "an empty slot");
    std::fs::write(dir.join("state-1.state"), b"s").unwrap();
    std::fs::write(dir.join("state-1.json"), br#"{"core":"snes9x","at":5}"#).unwrap();
    name_slot(&dir, 1, "Castle").unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("state-1.json")).unwrap(), r#"{"core":"snes9x","at":5,"name":"Castle"}"#);
    for slot in [0, SLOT_UNDO, SLOT_PREV_AUTO, MAX_SLOT + 1] {
        assert!(matches!(name_slot(&dir, slot, "x"), Err(Error::NoSlot)), "slot {slot} took a name");
    }
}

/// A stop returns once the saves are written, however slow the disk is: the runner has long gone by
/// then, and its pipes are only quiet because the save is still being written.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_disk_loses_no_save() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let (s, _d) = game(&m, &dir, Options::default()).await.unwrap();
    std::fs::write(dir.join(".slow-disk"), b"").unwrap();
    s.stop().await;
    assert!(dir.join("auto.state").exists(), "stop returned before the automatic save was written");
    assert!(dir.join("save.srm").exists(), "stop returned before the game's own save was written");
}

/// Starting over again and again keeps each automatic save it replaces, not only the last one.
#[tokio::test(flavor = "multi_thread")]
async fn starting_over_twice_keeps_both() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    for old in ["first", "second"] {
        std::fs::write(dir.join("auto.state"), old).unwrap();
        let (s, _d) = game(&m, &dir, Options::default()).await.unwrap();
        s.stop().await;
    }
    assert_eq!(std::fs::read(dir.join("autoprev.state")).unwrap(), b"second");
    assert_eq!(std::fs::read(dir.join("autoprev-2.state")).unwrap(), b"first");
}

/// Loading an older state sets the in-game save aside before the state's older one is written over it.
#[tokio::test(flavor = "multi_thread")]
async fn loading_a_state_keeps_the_battery_save() {
    let Some(m) = manager(false) else { return };
    let (_t, dir) = save_dir();
    let (s, _d) = game(&m, &dir, Options::default()).await.unwrap();
    s.save_state(5).await.unwrap();
    std::fs::write(dir.join("save.srm"), b"saved in the game since").unwrap();
    s.load_state(5).await.unwrap();
    assert_eq!(std::fs::read(dir.join("battery-200.srm")).unwrap(), b"saved in the game since");
    s.stop().await;
}

/// The kept battery saves are each different, and with all places taken only the oldest makes way.
#[test]
fn kept_battery_saves() {
    let (_t, dir) = save_dir();
    keep_battery(&dir).unwrap();
    assert!(!dir.join("battery-200.srm").exists(), "there was nothing to keep");
    for n in 0..12 {
        std::fs::write(dir.join("save.srm"), format!("save {n}")).unwrap();
        keep_battery(&dir).unwrap();
        keep_battery(&dir).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut kept: Vec<String> = (SLOT_BATTERY_FIRST..=SLOT_BATTERY_LAST)
        .filter_map(|n| std::fs::read_to_string(dir.join(battery_copy_name(n).unwrap())).ok())
        .collect();
    kept.sort();
    assert_eq!(kept.len(), 10);
    assert!(
        !kept.contains(&"save 0".to_string()) && !kept.contains(&"save 1".to_string()) && kept.contains(&"save 11".to_string()),
        "{kept:?}"
    );
}
