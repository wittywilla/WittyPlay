// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use super::{PENDING, SOCKETS, router};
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
    assert_eq!(concrete("/kasm/{sid}/{ticket}/{rest...}"), "/kasm/1/1/a/b");
}
