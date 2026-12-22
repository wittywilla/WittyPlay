// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! WittyPlay's settings for the whole server, as Settings, Consoles & cores shows them (Go's
//! api/gaming_settings.go): which version of a game comes first, picture quality, how many games
//! at once, the limits on fast-forward and rewind, the runner, the room for unpacked games and the
//! network. They are `settings.json`'s: the server keeps them, and the module reads and writes
//! them through the host.
//!
//! `GET /gaming/settings` answers every one as text ("" when it isn't set); `PUT` takes some of
//! them, checks them all before keeping any, keeps "" as not set, and answers as GET does. Both
//! are for administrators.

use super::AppState;
use crate::app::App;
use crate::web::{Done, Fail, Who, body, done};
use bytes::Bytes;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;
use witty::host::{HostClient, SettingsPut};
use witty::web::{Response, Router, get};
use witty::{Cx, Problem};

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/gaming/settings", get(get_settings).put(put_settings))
}

/// The regions a version of a game can be put first for (`gamingRegionOrder`).
pub const GAME_REGIONS: [&str; 6] = ["usa", "europe", "australia", "japan", "asia", "brazil"];

/// How a setting is typed in `settings.json`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Int,
    Number,
    Bool,
    List,
}

/// What a setting may hold, as Go's `gamingSettings` checked it.
fn check(key: &str, v: &str) -> Option<(Kind, bool)> {
    let one_of = |vals: &[&str]| vals.contains(&v);
    let int_in = |lo: i64, hi: i64| v.parse::<i64>().is_ok_and(|n| n >= lo && n <= hi);
    Some(match key {
        "gamingRegionOrder" => (Kind::List, region_order_ok(v)),
        "gamingQuality" => (Kind::Text, one_of(&["low", "high"])),
        "gamingMaxSessions" | "gamingMaxGpuSessions" => (Kind::Int, int_in(1, 16)),
        "gamingResolution" => (Kind::Text, one_of(&["1", "2", "3", "4"])),
        "gamingMaxSpeed" => (Kind::Number, v.parse::<f64>().is_ok_and(|f| (1.0..=16.0).contains(&f))),
        "gamingRewindMB" => (Kind::Int, int_in(0, 512)),
        "gamingRunAhead" | "gamingGpuFrames" | "gamingCoreFixes" => (Kind::Bool, one_of(&["0", "1"])),
        crate::encoders::SETTING => (Kind::Text, crate::encoders::setting_ok(v)),
        "gamingRunner" => (Kind::Text, one_of(&["auto", "builtin", "retroarch"])),
        "gamingUnpackGB" => (Kind::Int, int_in(1, 100000)),
        "gamingUdpPort" => (Kind::Int, int_in(0, 65535)),
        "gamingPublicIp" => (Kind::List, list_of(v, |s| s.parse::<IpAddr>().is_ok())),
        "gamingStun" => (Kind::List, list_of(v, stun_ok)),
        _ => return None,
    })
}

/// Every setting this route holds.
const KEYS: [&str; 16] = [
    "gamingRegionOrder",
    "gamingQuality",
    "gamingMaxSessions",
    "gamingMaxGpuSessions",
    "gamingResolution",
    "gamingMaxSpeed",
    "gamingRewindMB",
    "gamingRunAhead",
    "gamingGpuFrames",
    "gamingCoreFixes",
    "gamingRunner",
    "gamingUnpackGB",
    "gamingUdpPort",
    "gamingPublicIp",
    "gamingStun",
    crate::encoders::SETTING,
];

/// A STUN server's address as a WebRTC peer is given it: `stun:host:port`.
fn stun_ok(s: &str) -> bool {
    s.starts_with("stun:") && s.len() <= 256 && !s.contains([' ', '\t', '\r', '\n'])
}

/// The non-empty, trimmed parts of a list with commas between (Go's splitNonEmpty).
pub fn split_non_empty(v: &str) -> Vec<String> {
    v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// A list with commas between, 1 to 16 long, each passing `ok`.
fn list_of(v: &str, ok: impl Fn(&str) -> bool) -> bool {
    let parts = split_non_empty(v);
    !parts.is_empty() && parts.len() <= 16 && parts.iter().all(|p| ok(p))
}

fn region_order_ok(v: &str) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    for r in v.split(',') {
        let r = r.trim();
        if !GAME_REGIONS.contains(&r) || seen.contains(&r) {
            return false;
        }
        seen.push(r);
    }
    true
}

/// A setting's value as text: a list with commas between, true and false as "1" and "0".
fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(","),
        other => crate::settings::as_text(other).unwrap_or_default(),
    }
}

/// Every setting as text ("" when it isn't set).
pub async fn view(app: &App, host: &HostClient) -> Result<Map<String, Value>, Fail> {
    let values = app.settings.values(host).await?;
    Ok(KEYS.iter().map(|k| (k.to_string(), Value::String(text_of(values.get(*k))))).collect())
}

/// `GET /gaming/settings`.
pub async fn do_get(app: &App, host: &HostClient, who: &Who) -> Done {
    who.admin_only()?;
    Ok((200, Value::Object(view(app, host).await?)))
}

/// `PUT /gaming/settings`.
pub async fn do_put(app: &App, host: &HostClient, who: &Who, raw: &[u8]) -> Done {
    who.admin_only()?;
    let input: BTreeMap<String, String> = body(raw, 1 << 20).map_err(|_| Fail::bad("send the settings as an object of text"))?;
    let mut put: BTreeMap<String, Value> = BTreeMap::new();
    for (k, v) in &input {
        let Some((kind, _)) = check(k, v.trim()) else {
            return Err(Fail::bad(format!("WittyPlay has no setting {}", json!(k))));
        };
        let v = v.trim();
        if !v.is_empty() && !check(k, v).is_some_and(|c| c.1) {
            return Err(Fail::bad(format!("that value is not valid for {k}")));
        }
        put.insert(k.clone(), if v.is_empty() { Value::Null } else { typed(kind, v) });
    }
    if !put.is_empty() {
        let was = app.settings.text(host, "gamingRegionOrder", "").await;
        host.put_settings(&SettingsPut { values: put }).await.map_err(|e| Fail::failed("the settings could not be kept", e.detail))?;
        app.settings.forget();
        if app.settings.text(host, "gamingRegionOrder", "").await != was {
            crate::api::library::regions::server_order_changed(app, host).await;
        }
    }
    Ok((200, Value::Object(view(app, host).await?)))
}

/// The text as the setting's own type.
fn typed(kind: Kind, v: &str) -> Value {
    match kind {
        Kind::Text => json!(v),
        Kind::Int => v.parse::<i64>().map_or(Value::Null, |n| json!(n)),
        Kind::Number => v.parse::<f64>().map_or(Value::Null, |n| json!(n)),
        Kind::Bool => json!(v == "1"),
        Kind::List => json!(split_non_empty(v)),
    }
}

async fn get_settings(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_get(&app, cx.host(), &who).await))
}

async fn put_settings(witty::web::State(app): AppState, cx: Cx, raw: Bytes) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_put(&app, cx.host(), &who, &raw).await))
}

#[cfg(test)]
mod tests {
    use super::{do_get, do_put};
    use crate::app::App;
    use crate::testhost::serve;
    use crate::web::Who;
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    use witty::Problem;
    use witty::host::{HostApi, Settings, SettingsPut};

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

    fn admin() -> Who {
        Who { id: 1, admin: true, ..Default::default() }
    }

    /// Settings, Consoles & cores keeps WittyPlay's server-wide settings, for administrators only,
    /// checked before any is kept, and the engine reads them back as the server holds them.
    #[tokio::test]
    async fn gaming_settings_are_wittyplays() {
        let kept = Keeps::default();
        let (_dir, host) = serve(kept.clone()).await;
        let app = App::new(None);
        let person = Who { id: 2, ..Default::default() };
        assert_eq!(do_get(&app, &host, &person).await.unwrap_err().status, 403);
        assert_eq!(do_put(&app, &host, &person, br#"{"gamingQuality":"low"}"#).await.unwrap_err().status, 403);

        let put = json!({"gamingRegionOrder": "japan,europe", "gamingQuality": "high", "gamingMaxSpeed": "2.5", "gamingRunAhead": "0", "gamingStun": "stun:stun.example.org:3478"});
        let (status, got) = do_put(&app, &host, &admin(), put.to_string().as_bytes()).await.unwrap();
        assert_eq!(status, 200);
        assert_eq!(got["gamingQuality"], "high");
        assert_eq!(got["gamingRegionOrder"], "japan,europe");
        assert_eq!(got["gamingUnpackGB"], "");
        assert_eq!(got["gamingRunAhead"], "0");
        let m = kept.0.lock().unwrap().clone();
        assert_eq!(m["gamingMaxSpeed"], json!(2.5));
        assert_eq!(m["gamingRunAhead"], json!(false));
        assert_eq!(m["gamingRegionOrder"], json!(["japan", "europe"]));
        assert_eq!(app.settings.text(&host, "gamingQuality", "").await, "high");

        // Anything refused leaves everything as it was.
        for (name, bad) in [
            ("an unknown setting", json!({"gamingQuality": "low", "brandName": "x"})),
            ("a region twice", json!({"gamingRegionOrder": "japan,japan"})),
            ("too many at once", json!({"gamingQuality": "low", "gamingMaxSessions": "99"})),
            ("not an address", json!({"gamingPublicIp": "example.org"})),
            ("an encoder no stream has settings for", json!({"hwEncoders": "libx264"})),
            ("not a runner", json!({"gamingRunner": "/bin/sh"})),
        ] {
            assert_eq!(do_put(&app, &host, &admin(), bad.to_string().as_bytes()).await.unwrap_err().status, 400, "{name}");
        }
        assert_eq!(app.settings.text(&host, "gamingQuality", "").await, "high", "a refused change was kept in part");
        assert_eq!(do_put(&app, &host, &admin(), b"[1]").await.unwrap_err().message, "send the settings as an object of text");

        // Which hardware encoders games may use.
        for v in ["h264_nvenc,h264_qsv", "none", "auto"] {
            let (_, got) = do_put(&app, &host, &admin(), json!({"hwEncoders": v}).to_string().as_bytes()).await.unwrap();
            assert_eq!(got["hwEncoders"], v);
        }

        // "" is not set.
        assert_eq!(do_put(&app, &host, &admin(), br#"{"gamingQuality": ""}"#).await.unwrap().0, 200);
        assert!(!kept.0.lock().unwrap().contains_key("gamingQuality"), "an empty setting was kept");
    }
}
