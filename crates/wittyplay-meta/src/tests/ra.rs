use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{mock, param, path_of};
use crate::ctx::Ctx;
use crate::error::Error;
use crate::http::{Response, mock::MockHttp};
use crate::retroachievements::RetroAchievements;
use crate::types::*;

const KEY: &str = "secret-web-api-key";
const HASH: &str = "0123456789abcdef0123456789abcdef";

type Calls = Arc<Mutex<HashMap<String, usize>>>;

/// Stands in for the Web API and its picture host.
fn fake() -> (Arc<MockHttp>, Calls, Arc<std::sync::atomic::AtomicBool>) {
    let calls: Arc<Mutex<HashMap<String, usize>>> = Default::default();
    let c = calls.clone();
    let down: Arc<std::sync::atomic::AtomicBool> = Default::default();
    let d = down.clone();
    let m = mock(move |req| {
        let p = path_of(&req.url);
        *c.lock().unwrap().entry(format!("{p}?{}", param(req, "i"))).or_default() += 1;
        if d.load(Ordering::SeqCst) {
            return Response::new(503, "down");
        }
        if p.starts_with("/Badge/") {
            if p != "/Badge/12345_lock.png" {
                return Response::new(404, "");
            }
            let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
            b.extend(b"fake picture");
            return Response::new(200, b);
        }
        if param(req, "y") != KEY {
            return Response::new(401, r#"{"message":"Unauthenticated."}"#);
        }
        match p.as_str() {
            "/API/API_GetConsoleIDs.php" => Response::new(200, r#"[{"ID":7,"Name":"NES/Famicom"}]"#),
            "/API/API_GetGameList.php" => {
                assert_eq!(param(req, "h"), "1", "list asked for without checksums: {}", req.url);
                match param(req, "i").as_str() {
                    "7" => Response::new(
                        200,
                        r#"[{"Title":"Made Up <b>Quest</b>","ID":1234,"ConsoleID":7,"NumAchievements":2,"Points":15,"Hashes":["0123456789abcdef0123456789abcdef","NOT-A-HASH"]}]"#,
                    ),
                    "6" => Response::new(
                        200,
                        r#"[{"Title":"Colour Game","ID":55,"ConsoleID":6,"NumAchievements":1,"Points":5,"Hashes":["fedcba9876543210fedcba9876543210"]}]"#,
                    ),
                    _ => Response::new(200, "[]"),
                }
            }
            "/API/API_GetGameExtended.php" => {
                if param(req, "i") != "1234" {
                    return Response::new(200, r#"{"ID":null,"Title":null,"Achievements":[]}"#);
                }
                Response::new(
                    200,
                    r#"{"ID":1234,"Title":"Made Up Quest","ConsoleID":7,"Achievements":{
                    "9":{"ID":9,"Title":"Second","Description":"Do the <i>second</i> thing","Points":10,"BadgeName":"12345","DisplayOrder":2},
                    "3":{"ID":3,"Title":"First","Description":"Do the first thing","Points":5,"BadgeName":"../../etc","DisplayOrder":1}}}"#,
                )
            }
            _ => Response::new(404, ""),
        }
    });
    (m, calls, down)
}

fn ra(m: &Arc<MockHttp>, dir: &std::path::Path, key: &str) -> RetroAchievements {
    RetroAchievements::new(m.clone(), key, dir).with_bases("http://ra.test/API", "http://ra.test").with_gap(Duration::from_millis(1))
}

fn count(c: &Mutex<HashMap<String, usize>>, k: &str) -> usize {
    c.lock().unwrap().get(k).copied().unwrap_or(0)
}

#[test]
fn retro_achievements_finds_a_game_and_its_achievements() {
    let (m, calls, down) = fake();
    let dir = tempfile::tempdir().unwrap();
    let r = ra(&m, dir.path(), KEY);
    let ctx = Ctx::background();
    let a = r.about();
    assert!(a.id == "retroachievements" && a.fields[0].setting == "retroAchievementsKey" && r.sidecar(), "{a:?}");
    assert!(
        matches!(r.lookup(&ctx, &Query { console: "nes".into(), title: "x".into(), ..Default::default() }), Err(Error::NotFound)),
        "asked during lookups"
    );
    let (id, title) = r.find_game(&ctx, &[7], HASH).unwrap();
    assert_eq!((id, title.as_str()), (1234, "Made Up Quest"));
    // Game Boy is two consoles there: both lists are looked in.
    assert_eq!(r.find_game(&ctx, &[4, 6], "fedcba9876543210fedcba9876543210").unwrap().0, 55);
    assert!(matches!(r.find_game(&ctx, &[7], "00000000000000000000000000000000"), Err(Error::NotFound)), "unknown checksum");
    let g = r.game(&ctx, 1234).unwrap();
    assert!(g.points == 15 && g.achievements.len() == 2 && g.achievements[0].id == 3 && g.achievements[1].title == "Second", "{g:?}");
    assert!(
        g.achievements[1].description == "Do the second thing" && g.achievements[1].badge == "12345",
        "not cleaned: {:?}",
        g.achievements[1]
    );
    assert!(g.achievements[0].badge.is_empty() && !g.has_badge("../../etc"), "a badge name that isn't a number was kept");
    assert_eq!(g.url(), "https://retroachievements.org/game/1234");
    assert!(matches!(r.game(&ctx, 99), Err(Error::NotFound)), "unknown game");

    // Kept: asking again, or after a restart, doesn't ask the service.
    r.find_game(&ctx, &[7], HASH).unwrap();
    r.game(&ctx, 1234).unwrap();
    let again = ra(&m, dir.path(), KEY);
    assert_eq!(again.find_game(&ctx, &[7], HASH).unwrap().0, 1234);
    again.game(&ctx, 1234).unwrap();
    assert_eq!(count(&calls, "/API/API_GetGameList.php?7"), 1, "list asked for again");
    assert_eq!(count(&calls, "/API/API_GetGameExtended.php?1234"), 1, "game asked for again");

    // Old lists are asked for again; if the service is down, the old one does.
    let old = dir.path().join("lists").join("7.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&old).unwrap()).unwrap();
    let then = time::OffsetDateTime::now_utc() - time::Duration::days(30);
    v["fetched"] = serde_json::Value::String(then.format(&time::format_description::well_known::Rfc3339).unwrap());
    std::fs::write(&old, serde_json::to_vec(&v).unwrap()).unwrap();
    down.store(true, Ordering::SeqCst);
    let third = ra(&m, dir.path(), KEY);
    assert_eq!(third.find_game(&ctx, &[7], HASH).expect("stale list not used").0, 1234);
    assert_eq!(count(&calls, "/API/API_GetGameList.php?7"), 2, "stale list not refreshed");
}

#[test]
fn retro_achievements_badges() {
    let (m, calls, _) = fake();
    let dir = tempfile::tempdir().unwrap();
    let r = ra(&m, dir.path(), KEY);
    let ctx = Ctx::background();
    let b = r.badge(&ctx, "12345").unwrap();
    assert!(b.ends_with(b"fake picture"));
    assert!(dir.path().join("badges").join("12345_lock.png").exists(), "not kept on disk");
    r.badge(&ctx, "12345").unwrap();
    assert_eq!(count(&calls, "/Badge/12345_lock.png?"), 1, "fetched again");
    for bad in ["../x", "12a", "", "123456789012"] {
        assert!(r.badge(&ctx, bad).is_err(), "{bad:?} fetched");
    }
    assert!(r.badge(&ctx, "777").is_err(), "a missing badge was served");
}

#[test]
fn retro_achievements_keys() {
    let (m, _, _) = fake();
    let ctx = Ctx::background();
    let none = ra(&m, tempfile::tempdir().unwrap().path(), "");
    assert!(matches!(none.find_game(&ctx, &[7], HASH), Err(Error::NotSet)), "no key");
    assert!(matches!(none.test(&ctx), Err(Error::NotSet)), "no key");
    let wrong = ra(&m, tempfile::tempdir().unwrap().path(), "wrong-key-value");
    assert!(matches!(wrong.find_game(&ctx, &[7], HASH), Err(Error::Key)), "wrong key");
    assert!(matches!(wrong.test(&ctx), Err(Error::Key)), "wrong key");
    assert!(!ra(&m, tempfile::tempdir().unwrap().path(), KEY).test(&ctx).unwrap().is_empty());
    // An address with the key in it never shows up in an error.
    m.down.store(true, Ordering::SeqCst);
    let e = ra(&m, tempfile::tempdir().unwrap().path(), KEY).find_game(&ctx, &[7], HASH).unwrap_err();
    assert!(!e.to_string().contains(KEY), "{e}");
}
