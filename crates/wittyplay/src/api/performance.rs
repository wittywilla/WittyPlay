// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Performance profiles: one standard for what every emulator starts
//! with, chosen for how strong this server is (`gamingProfile`). A profile only fills in the
//! server-wide settings an administrator hasn't set by hand ([`gaming_setting`]), so anything set
//! in Settings still wins.
//!
//! `GET /gaming/profiles` answers `{chosen, inUse, recommended, why, profiles}`; `PUT
//! /gaming/profiles/{id}` is the same for administrators, and `auto` clears the choice.

use super::AppState;
use crate::app::App;
use crate::web::{Done, Fail, Who, done};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use witty::host::HostClient;
use witty::web::{Path, Response, Router, get};
use witty::{Cx, Problem};
use wittyplay_core::traits::default_resolution;
use wittyplay_stream::gpu::GpuProbe;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/gaming/profiles", get(profiles_get)).route("/gaming/profiles/{id}", witty::web::put(profile_put))
}

/// The module's own value that holds the chosen profile.
pub const CFG_PROFILE: &str = "gamingProfile";
/// What no profile chosen means on a computer that isn't weak.
pub const DEFAULT_PROFILE: &str = "balanced";

/// One standard: who it's for and the settings it fills in.
#[derive(Debug, Clone, Serialize)]
pub struct Profile {
    pub id: &'static str,
    pub label: &'static str,
    /// Hardware like this, in a few words.
    #[serde(rename = "for")]
    pub for_: &'static str,
    /// Named machines and parts.
    pub examples: &'static str,
    /// What it changes, in a sentence.
    pub does: &'static str,
    /// The gaming settings it fills in.
    pub settings: BTreeMap<&'static str, &'static str>,
}

/// The profiles, lightest first. Resolution "native" is 1 for every console; "" is the console's
/// own default (2 for N64, PS1, PSP and Dreamcast); "up" is one step more than that.
pub fn profiles() -> Vec<Profile> {
    let p = |id, label, for_, examples, does, s: &[(&'static str, &'static str)]| Profile {
        id,
        label,
        for_,
        examples,
        does,
        settings: s.iter().copied().collect(),
    };
    vec![
        p(
            "lightest",
            "Very light",
            "Small, old or fanless computers, or no graphics card",
            "Raspberry Pi 4 or 5, Intel N100, Celeron or Atom mini PCs, dual-core laptops",
            "Native resolution, no run-ahead or rewind, a lighter picture, one game at a time. Best for consoles up to the PlayStation.",
            &[
                ("gamingResolution", "native"),
                ("gamingRunAhead", "0"),
                ("gamingRewindMB", "0"),
                ("gamingQuality", "low"),
                ("gamingMaxSessions", "1"),
                ("gamingMaxGpuSessions", "1"),
                ("gamingMaxSpeed", "2"),
            ],
        ),
        p(
            "light",
            "Light",
            "Four-core computers with built-in graphics",
            "Core i5-3470 or i5-7200U, Ryzen 3 2200G, Intel UHD 620/630 or Radeon Vega 8 graphics",
            "Native resolution, no run-ahead, a short rewind, a lighter picture, one game at a time.",
            &[
                ("gamingResolution", "native"),
                ("gamingRunAhead", "0"),
                ("gamingRewindMB", "16"),
                ("gamingQuality", "low"),
                ("gamingMaxSessions", "1"),
                ("gamingMaxGpuSessions", "1"),
                ("gamingMaxSpeed", "2"),
            ],
        ),
        p(
            "balanced",
            "Balanced",
            "Six cores and a mid-range graphics card",
            "Ryzen 5 3600 or Core i5-8400 with a GTX 1650, GTX 1060 or RX 570",
            "Each console's usual resolution, run-ahead and rewind on, two games at once.",
            &[],
        ),
        p(
            "high",
            "High quality",
            "Eight or more cores and a strong graphics card",
            "Ryzen 7 5800X or Core i7-12700 with an RTX 3060, RX 6700 XT or better",
            "One step sharper than each console's usual resolution, a better picture, more games at once.",
            &[
                ("gamingResolution", "up"),
                ("gamingQuality", "high"),
                ("gamingRewindMB", "64"),
                ("gamingMaxSessions", "4"),
                ("gamingMaxGpuSessions", "3"),
                ("gamingMaxSpeed", "8"),
            ],
        ),
    ]
}

/// A profile by its id.
pub fn profile_by_id(id: &str) -> Option<Profile> {
    profiles().into_iter().find(|p| p.id == id)
}

/// The id of the profile chosen, or "".
pub fn chosen_profile(app: &App) -> String {
    app.config::<String>(CFG_PROFILE).ok().flatten().unwrap_or_default()
}

/// The profile in use: the one chosen; else a lighter one on a weak computer, or balanced.
pub fn profile(app: &App) -> Profile {
    profile_by_id(&chosen_profile(app))
        .or_else(|| crate::weak::auto_profile(crate::weak::machine()).and_then(profile_by_id))
        .or_else(|| profile_by_id(DEFAULT_PROFILE))
        .expect("the default profile exists")
}

/// What `settings.json` gives a setting a profile fills in when nobody has set it. The server
/// hands these back as if set, so a value equal to its default counts as "not set by hand".
fn schema_default(key: &str) -> Option<&'static str> {
    match key {
        "gamingMaxSessions" | "gamingMaxGpuSessions" => Some("2"),
        "gamingRunAhead" => Some("1"),
        "gamingQuality" | "gamingResolution" => Some(""),
        _ => None,
    }
}

/// One of the gaming settings as games use it: what an administrator set, else what the profile
/// says, else `def`.
pub async fn gaming_setting(app: &App, host: &HostClient, key: &str, def: &str) -> String {
    let v = app.settings.text(host, key, "").await;
    if !v.is_empty() && schema_default(key) != Some(v.as_str()) {
        return v;
    }
    if let Some(p) = profile(app).settings.get(key) {
        return p.to_string();
    }
    if v.is_empty() { def.to_string() } else { v }
}

/// Turns the resolution setting into what a console's start options take: "" for its own default,
/// or "1" to "4".
pub fn resolution_for(setting: &str, console: &str) -> String {
    match setting {
        "native" => "1".into(),
        "up" => (default_resolution(console) + 1).min(4).to_string(),
        other => other.to_string(),
    }
}

/// Suggests a profile from the threads and graphics card here, and why.
pub fn recommend_profile(threads: usize, gpu: &GpuProbe, missing: &str) -> (&'static str, String) {
    let name = gpu.name.to_lowercase();
    if gpu.checking {
        return (DEFAULT_PROFILE, "Still checking the graphics card.".into());
    }
    if !missing.is_empty() || name.contains("llvmpipe") || name.contains("basic render") {
        if threads >= 8 {
            return ("light", "No graphics card games can use, so games draw on the processor.".into());
        }
        return ("lightest", format!("No graphics card games can use, and {threads} processor threads."));
    }
    if threads <= 2 {
        return ("lightest", format!("{threads} processor threads."));
    }
    if threads <= 4 {
        return ("light", format!("{threads} processor threads."));
    }
    if gpu.vram_mb > 0 && gpu.vram_mb < 2048 {
        return ("light", format!("{} has under 2 GB of its own memory.", gpu.name));
    }
    if threads >= 12 && gpu.vram_mb >= 6144 {
        return ("high", format!("{threads} processor threads and {}.", gpu.name));
    }
    let mut why = format!("{threads} processor threads");
    if !gpu.name.is_empty() {
        why.push_str(&format!(" and {}", gpu.name));
    }
    (DEFAULT_PROFILE, why + ".")
}

async fn view(app: &App, host: &HostClient) -> Value {
    let gpu = app.gpu_status(host).await;
    let missing = app.gpu_missing(host).await;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let (rec, why) = recommend_profile(threads, &gpu, &missing);
    json!({"chosen": chosen_profile(app), "inUse": profile(app).id, "recommended": rec, "why": why, "profiles": profiles()})
}

/// `GET /gaming/profiles`.
pub async fn do_profiles_get(app: &App, host: &HostClient, who: &Who) -> Done {
    who.admin_only()?;
    Ok((200, view(app, host).await))
}

/// `PUT /gaming/profiles/{id}`.
pub async fn do_profile_put(app: &App, host: &HostClient, who: &Who, id: &str) -> Done {
    who.admin_only()?;
    if id == "auto" {
        app.set_config::<String>(CFG_PROFILE, None).map_err(|_| Fail::new(500, "PLAY500", "the profile could not be kept"))?;
    } else if profile_by_id(id).is_some() {
        app.set_config(CFG_PROFILE, Some(&id.to_string())).map_err(|_| Fail::new(500, "PLAY500", "the profile could not be kept"))?;
    } else {
        return Err(Fail::bad(format!("WittyPlay has no profile {}", json!(id))));
    }
    tracing::info!(cat = "games", profile = id, user = who.id, "wittyplay: performance profile");
    Ok((200, view(app, host).await))
}

async fn profiles_get(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_profiles_get(&app, cx.host(), &who).await))
}

async fn profile_put(witty::web::State(app): AppState, cx: Cx, Path(id): Path<String>) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_profile_put(&app, cx.host(), &who, &id).await))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::coretest::test_app;
    use crate::testhost::serve;
    use std::sync::{Arc, Mutex};
    use witty::host::{HostApi, Settings, SettingsPut};

    #[derive(Default, Clone)]
    struct Keeps(Arc<Mutex<BTreeMap<String, Value>>>);

    impl HostApi for Keeps {
        type Ctx = ();
        async fn get_settings(&self, (): ()) -> Result<Settings, Problem> {
            Ok(Settings { values: self.0.lock().unwrap().clone(), ..Default::default() })
        }
        async fn put_settings(&self, (): (), b: SettingsPut) -> Result<(), Problem> {
            self.0.lock().unwrap().extend(b.values);
            Ok(())
        }
    }

    /// A performance profile fills in what an administrator hasn't set, what they set by hand still
    /// wins, and only an administrator chooses one.
    #[tokio::test]
    async fn performance_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let app = test_app(dir.path());
        crate::engine::coretest::set_card(&app, GpuProbe { name: "A test card".into(), ..GpuProbe::default() });
        let (_d, host) = serve(Keeps::default()).await;
        let admin = Who { id: 1, admin: true, ..Default::default() };
        assert_eq!(do_profile_put(&app, &host, &Who { id: 2, ..Default::default() }, "light").await.unwrap_err().status, 403);
        assert_eq!(do_profile_put(&app, &host, &admin, "turbo").await.unwrap_err().status, 400, "an unknown profile");

        // None chosen: balanced, which is how games started before profiles.
        assert_eq!(profile(&app).id, "balanced");
        assert_eq!(gaming_setting(&app, &host, "gamingMaxSessions", "2").await, "2");

        let (status, got) = do_profile_put(&app, &host, &admin, "lightest").await.unwrap();
        assert_eq!(status, 200);
        assert!(
            got["chosen"] == "lightest"
                && got["inUse"] == "lightest"
                && got["profiles"].as_array().unwrap().len() == 4
                && got["recommended"] != "",
            "{got}"
        );
        assert_eq!(gaming_setting(&app, &host, "gamingMaxSessions", "2").await, "1");
        assert_eq!(gaming_setting(&app, &host, "gamingQuality", "").await, "low");
        assert_eq!(gaming_setting(&app, &host, "gamingRunAhead", "1").await, "0");
        assert_eq!(gaming_setting(&app, &host, "gamingRewindMB", "").await, "0");

        // What an administrator set by hand wins over the profile.
        let put = br#"{"gamingMaxSessions":"3","gamingRunAhead":"1","gamingResolution":"2"}"#;
        assert_eq!(crate::api::gaming_settings::do_put(&app, &host, &admin, put).await.unwrap().0, 200);
        assert_eq!(gaming_setting(&app, &host, "gamingMaxSessions", "2").await, "3");
        assert_eq!(gaming_setting(&app, &host, "gamingResolution", "").await, "2");

        // "auto" goes back to none chosen.
        assert_eq!(do_profile_put(&app, &host, &admin, "auto").await.unwrap().0, 200);
        assert_eq!(chosen_profile(&app), "");
    }

    #[test]
    fn resolution_for_each_setting() {
        for (set, console, want) in [("", "gc", ""), ("3", "gc", "3"), ("native", "n64", "1"), ("up", "gc", "2"), ("up", "n64", "3")] {
            assert_eq!(resolution_for(set, console), want, "{set:?} on {console}");
        }
    }

    #[test]
    fn recommend_a_profile() {
        let card = GpuProbe { name: "NVIDIA GeForce RTX 3060".into(), vram_mb: 12288, ..GpuProbe::default() };
        let named = |n: &str, v: i32| GpuProbe { name: n.into(), vram_mb: v, ..GpuProbe::default() };
        for (name, threads, gpu, missing, want) in [
            ("a Raspberry Pi", 4, named("V3D 4.2", 0), "", "light"),
            ("two threads", 2, card.clone(), "", "lightest"),
            ("no card, few threads", 4, GpuProbe { error: "none".into(), ..GpuProbe::default() }, "no graphics card", "lightest"),
            ("no card, many threads", 16, named("llvmpipe (LLVM 15.0.7, 256 bits)", 0), "", "light"),
            ("a small card", 8, named("GeForce GT 710", 1024), "", "light"),
            ("a mid-range PC", 12, named("GeForce GTX 1650", 4096), "", "balanced"),
            ("a strong PC", 16, card, "", "high"),
            ("still checking", 16, GpuProbe { checking: true, ..GpuProbe::default() }, "", "balanced"),
        ] {
            let (got, why) = recommend_profile(threads, &gpu, missing);
            assert!(got == want && !why.is_empty(), "{name}: {got} ({why}), want {want}");
        }
    }
}
