// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use super::{PENDING, SOCKETS, for_players, refused, router, router_for};
use crate::app::App;
use std::collections::BTreeSet;
use std::sync::Arc;
use tower::ServiceExt;
use witty::web::{Body, StatusCode};

/// The module's `api.json`.
const API: &str = include_str!("../../../../api.json");

/// A path from `api.json` with something standing in each parameter: `{id}` is 1, and a rest
/// parameter (`{rest...}`) is two segments.
fn concrete(path: &str) -> String {
    path.split('/')
        .map(|seg| match seg.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            Some(p) if p.ends_with("...") => "a/b".to_string(),
            Some(_) => "1".to_string(),
            None => seg.to_string(),
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Every operation in `api.json` has a route (or a socket), except those still on [`PENDING`],
/// and nothing is on [`PENDING`] that has one: the list is exactly what's left to port.
#[tokio::test]
async fn every_operation_has_a_route() {
    let api: serde_json::Value = serde_json::from_str(API).unwrap();
    let r = router(Arc::new(App::new(None)));
    let mut missing = BTreeSet::new();
    for (path, methods) in api["paths"].as_object().unwrap() {
        for (method, op) in methods.as_object().unwrap() {
            let Some(id) = op.get("operationId").and_then(|v| v.as_str()) else { continue };
            let routed = if op.get("x-witty-socket").and_then(|v| v.as_bool()) == Some(true) {
                SOCKETS.contains(&id)
            } else {
                let req = http::Request::builder().method(method.to_uppercase().as_str()).uri(concrete(path)).body(Body::empty()).unwrap();
                let res = r.clone().oneshot(req).await.unwrap();
                !(res.status() == StatusCode::METHOD_NOT_ALLOWED || res.headers().contains_key("x-wittyplay-no-route"))
            };
            if !routed {
                missing.insert((method.to_uppercase(), path.clone(), id.to_string()));
            }
        }
    }
    let pending: BTreeSet<_> = PENDING.iter().map(|(m, p, i)| (m.to_string(), p.to_string(), i.to_string())).collect();
    let ported_but_listed: Vec<_> = pending.difference(&missing).collect();
    let unlisted: Vec<_> = missing.difference(&pending).collect();
    assert!(ported_but_listed.is_empty(), "these have a route now: take them off PENDING: {ported_but_listed:?}");
    assert!(unlisted.is_empty(), "these have no route and aren't on PENDING: {unlisted:?}");
}

#[test]
fn concrete_fills_parameters() {
    assert_eq!(concrete("/games/{id}/prepare"), "/games/1/prepare");
    assert_eq!(concrete("/files/{sid}/{rest...}"), "/files/1/a/b");
}

/// With games turned off a person has no route of a game's left, but can still stop one. A route added to `api.json` for
/// everyone who signs in is held to it too, unless it is named here.
#[test]
fn games_turned_off_closes_every_players_route() {
    let open = [("delete", "/play/{sid}"), ("delete", "/docker/sessions/{sid}"), ("get", "/libraries"), ("get", "/libraries/{id}/scan")];
    let api: serde_json::Value = serde_json::from_str(API).unwrap();
    let mut seen = 0;
    for (path, methods) in api["paths"].as_object().unwrap() {
        for (method, op) in methods.as_object().unwrap().iter().filter(|(_, op)| op["x-witty-auth"] == "user") {
            // Sockets ask `refused` themselves.
            if op["x-witty-socket"] == true {
                continue;
            }
            let held = for_players(&method.to_uppercase(), &concrete(path));
            assert_eq!(held, !open.contains(&(method.as_str(), path.as_str())), "{method} {path}");
            seen += 1;
        }
    }
    assert!(seen > 60, "{seen}");
    for path in ["/gaming", "/docker/settings", "/libraries/1/games/review", "/setup/games", "/gamemeta/status"] {
        assert!(!for_players("GET", path), "{path} is an administrator's");
    }
    let limits = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(refused(&limits(&["wittyplay.games"])).map(|f| f.status), Some(403));
    assert_eq!(refused(&limits(&["games", "music"])).map(|f| f.status), Some(403));
    assert_eq!(refused(&limits(&["music"])), None);
}

/// The router itself refuses play, saves, invites and streams to a person with games turned off, and lets the same
/// calls through for anyone else. Stopping a game goes through for both.
#[tokio::test]
async fn the_router_refuses_a_person_with_games_turned_off() {
    #[derive(Clone)]
    struct Off(Vec<String>);
    let r = router_for(Arc::new(App::new(None)), |req| req.extensions().get::<Off>().map(|o| o.0.clone()));
    let ask = async |method: &str, path: &str, off: &[&str]| {
        let mut req = http::Request::builder().method(method).uri(path).body(Body::empty()).unwrap();
        req.extensions_mut().insert(Off(off.iter().map(|s| s.to_string()).collect()));
        r.clone().oneshot(req).await.unwrap().status()
    };
    let players = [
        ("GET", "/games/recent"),
        ("GET", "/games/7"),
        ("POST", "/games/7/play"),
        ("POST", "/games/7/play/emulator"),
        ("GET", "/games/7/saves"),
        ("GET", "/games/7/saves/1/file"),
        ("PUT", "/games/7/battery"),
        ("GET", "/games/online/invites"),
        ("POST", "/games/online/invites/a/accept"),
        ("POST", "/play/join"),
        ("GET", "/play/a"),
        ("POST", "/play/a/stream"),
        ("POST", "/play/a/action"),
        ("POST", "/docker/sessions/a/connect"),
    ];
    for (method, path) in players {
        assert_eq!(ask(method, path, &["games"]).await, StatusCode::FORBIDDEN, "{method} {path}");
        assert_ne!(ask(method, path, &["music"]).await, StatusCode::FORBIDDEN, "{method} {path} with games on");
    }
    for path in ["/play/a", "/docker/sessions/a"] {
        assert_ne!(ask("DELETE", path, &["games"]).await, StatusCode::FORBIDDEN, "stopping {path}");
    }
}
