// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the backend says about itself: its status, a look over everything it depends on, and the short summary
//! other pages show (Go's rpc/docker.go status and diagnostics, rpc/docker_summary.go).

use super::{Docker, OFF, is_off, lock};
use crate::app::App;
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Duration;
use witty::module::{DoctorAnswer, DoctorCheck, DoctorCheckStatus};
use wittyplay_docker::{DEFAULT_MAX_CONTAINERS, DEFAULT_MEMORY_MB, RUNTIME_DOCKER, RUNTIME_HOST, RUNTIME_LOCAL, Status};
use wittyplay_emulators::find;

/// Whether a way of running is there, and why not.
#[derive(Debug, Clone, Serialize)]
pub struct Availability {
    /// It is.
    pub available: bool,
    /// Why not.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// One thing looked at.
#[derive(Debug, Clone, Serialize)]
pub struct Check {
    /// Which.
    pub id: String,
    /// Its name.
    pub label: String,
    /// `ok`, `warn`, `fail` or `off`.
    pub state: String,
    /// What was found.
    pub detail: String,
}

/// One thing that keeps standalone emulators from running here, for the server's diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// `Warn`, or `Fail` when a person has to do something first.
    pub status: DoctorCheckStatus,
    /// A short name for it.
    pub title: String,
    /// What it means.
    pub what: String,
    /// What to do about it, in order.
    pub steps: Vec<String>,
}

/// The most a doctor's answer may take: the server waits five seconds.
const DOCTOR_WITHIN: Duration = Duration::from_secs(4);

/// The doctor's question about standalone emulators, answered from what was found: each thing in
/// the way is a check of its own, and with none there is one that says why all is well.
pub fn checks(enabled: bool, found: Vec<Finding>) -> Vec<DoctorCheck> {
    if found.is_empty() {
        let detail = if enabled {
            "Yes. Everything they need on this server is here."
        } else {
            "They're turned off, so nothing here depends on them."
        };
        return vec![DoctorCheck {
            id: "emulators".into(),
            title: "Can standalone emulators run here?".into(),
            status: DoctorCheckStatus::Pass,
            detail: Some(detail.into()),
            fix: None,
        }];
    }
    found
        .into_iter()
        .enumerate()
        .map(|(i, f)| DoctorCheck {
            id: format!("emulators-{}", i + 1),
            title: f.title,
            status: f.status,
            detail: Some(f.what),
            fix: (!f.steps.is_empty()).then(|| f.steps.join(" ")),
        })
        .collect()
}

/// What the server's diagnostics show for WittyPlay: whether standalone emulators can run here.
pub async fn doctor(app: &App) -> DoctorAnswer {
    let Ok(d) = app.play.docker(app) else { return DoctorAnswer { checks: checks(false, Vec::new()) } };
    let found = tokio::time::timeout(DOCTOR_WITHIN, d.doctor()).await.unwrap_or_else(|_| {
        vec![Finding {
            status: DoctorCheckStatus::Warn,
            title: "It isn't known whether standalone emulators can run here".into(),
            what: "Looking at this server took too long.".into(),
            steps: vec!["Try again in a moment.".into()],
        }]
    });
    DoctorAnswer { checks: checks(d.settings().enabled, found) }
}

/// What standalone emulators can't do here, from how they stand: a Mac's permissions for the desktop runtime, and the
/// backend itself (Go's `DockerBackend.Doctor`). Nothing is downloaded. `permissions` are (name, granted) pairs.
pub fn findings(backend: &str, available: bool, error: &str, missing: &[String], permissions: &[(String, bool)]) -> Vec<Finding> {
    let mut out = Vec::new();
    if backend.is_empty() || backend == "off" {
        return out;
    }
    for (name, granted) in permissions {
        if *granted {
            continue;
        }
        let (what, pane, short) = if name == "accessibility" {
            ("send key presses and controller input to an emulator", "Accessibility", "send key presses")
        } else {
            ("record the screen, so it can't show an emulator's picture", "Screen & System Audio Recording", "record the screen")
        };
        out.push(Finding {
            status: DoctorCheckStatus::Fail,
            title: format!("macOS hasn't let the server {short}"),
            what: format!("Emulators run on this Mac need permission to {what}. Until it's given, games in these emulators won't start."),
            steps: vec![
                format!("Open System Settings, Privacy & Security, {pane}."),
                "Turn it on for the program that runs the server (WittyMediaServer, or the Terminal you started it from).".into(),
                "Start the server again: macOS only applies this to a program when it starts.".into(),
            ],
        });
    }
    if out.is_empty() && !available {
        let why = if !error.is_empty() {
            error.to_string()
        } else if !missing.is_empty() {
            missing.join("; ")
        } else {
            "it didn't say why".to_string()
        };
        out.push(Finding {
            status: DoctorCheckStatus::Warn,
            title: "Standalone emulators can't run here now".into(),
            what: format!("The {backend} way of running them isn't available: {why}."),
            steps: vec!["Open Settings, Games & emulators, Standalone emulators, and read what it says under how emulators run.".into()],
        });
    }
    out
}

impl Docker {
    /// Whether this machine's own sandbox is there.
    pub fn local_status(&self) -> Availability {
        let m = (self.local().1)();
        if m.is_empty() {
            Availability { available: true, why: String::new() }
        } else {
            Availability { available: false, why: m.join("; ") }
        }
    }

    /// Whether this machine's own desktop can run an emulator.
    pub fn host_status(&self) -> Availability {
        match &self.desktop {
            None => Availability { available: false, why: "not on this system".into() },
            Some(d) => {
                let m = d.rt.missing();
                if m.is_empty() {
                    Availability { available: true, why: String::new() }
                } else {
                    Availability { available: false, why: m.join("; ") }
                }
            }
        }
    }

    /// GET /docker/status.
    pub async fn status(&self) -> Value {
        let set = self.settings();
        let (st, off) = match self.runtime().await {
            Ok((_, st)) => (st, false),
            Err(b) => {
                let (st, e) = *b;
                (st, is_off(&e))
            }
        };
        let st = if off { Status { error: OFF.into(), ..Default::default() } } else { st };
        let mut v = serde_json::to_value(&st).unwrap_or_else(|_| json!({}));
        v["enabled"] = json!(set.enabled);
        v["runtime"] = json!(set.runtime);
        v["local"] = serde_json::to_value(self.local_status()).unwrap_or_default();
        v["desktop"] = serde_json::to_value(self.host_status()).unwrap_or_default();
        v["containers"] = json!(self.count());
        v
    }

    /// Checks that standalone emulators can run the way the owner chose (Go's `Doctor`). Answers at once: nothing is
    /// downloaded, and a Docker daemon is asked only whether it's there, briefly.
    pub async fn doctor(&self) -> Vec<Finding> {
        let set = self.settings();
        if !set.enabled {
            return Vec::new();
        }
        let backend = if set.runtime.is_empty() { RUNTIME_DOCKER } else { set.runtime.as_str() };
        let (mut missing, mut permissions) = (Vec::new(), Vec::new());
        let (available, error) = match backend {
            RUNTIME_HOST => {
                let st = self.host_status();
                if let Some(d) = &self.desktop {
                    missing = d.rt.missing();
                    permissions = d.rt.permissions().into_iter().map(|p| (p.name, p.granted)).collect();
                }
                (st.available, st.why)
            }
            RUNTIME_LOCAL => {
                let st = self.local_status();
                (st.available, st.why)
            }
            _ => match tokio::time::timeout(Duration::from_secs(2), self.runtime()).await {
                Ok(Ok(_)) => (true, String::new()),
                Ok(Err(b)) => (false, if is_off(&b.1) { String::new() } else { b.0.error }),
                Err(_) => (false, "Docker didn't answer in time".into()),
            },
        };
        findings(backend, available, &error, &missing, &permissions)
    }

    /// Looks over everything a game in a standalone emulator depends on, and says in plain words what it found.
    /// It changes nothing.
    #[allow(clippy::too_many_lines)]
    pub async fn diagnostics(&self) -> (Status, Vec<Check>) {
        let set = self.settings();
        let mut out = Vec::new();
        let mut add = |id: &str, label: &str, state: &str, detail: String| {
            out.push(Check { id: id.into(), label: label.into(), state: state.into(), detail });
        };
        if set.enabled {
            add("enabled", "Standalone emulators", "ok", "Turned on.".into());
        } else {
            add("enabled", "Standalone emulators", "off", "Turned off. Nothing below is used until an administrator turns them on.".into());
        }
        let mut st = Status::default();
        if set.runtime == RUNTIME_LOCAL {
            st = self.local().0.available().await;
            if st.available {
                add("runtime", "This machine's own sandbox", "ok", "bubblewrap, systemd-run and everything it starts are here.".into());
            } else {
                add("runtime", "This machine's own sandbox", "fail", st.error.clone());
            }
            add("isolation", "How strong the box is", "warn", "No network, no capabilities and its own view of processes and files, but no system-call filter, and the emulator runs on this machine's own libraries. A container is the stronger box.".into());
        } else if set.runtime == RUNTIME_HOST {
            st = Status { error: "this system has no way to run an emulator on its own desktop".into(), ..Default::default() };
            if let Some(d) = &self.desktop {
                st = wittyplay_docker::Runtime::available(&*d.rt).await;
            }
            if st.available {
                add(
                    "runtime",
                    "This machine's desktop",
                    "ok",
                    format!("Emulators run on {}, and each one's own window is captured.", st.host),
                );
            } else {
                add("runtime", "This machine's desktop", "fail", st.error.clone());
            }
        } else {
            let connect = lock(&self.connect).clone();
            let rt = connect.map(|c| c());
            match rt {
                Some(Ok(rt)) => {
                    st = tokio::time::timeout(Duration::from_secs(5), rt.available()).await.unwrap_or_default();
                    if st.available {
                        add("runtime", "Docker", "ok", format!("Answering at {}, API {}, {}/{}.", st.host, st.api_version, st.os, st.arch));
                        if st.rootless {
                            add(
                                "rootless",
                                "Who the daemon runs as",
                                "ok",
                                "A rootless daemon: reaching it isn't root on this machine.".into(),
                            );
                        } else {
                            add("rootless", "Who the daemon runs as", "warn", "The daemon runs as root, so whatever can reach its socket, this server included, can do anything on this machine. A rootless Docker or Podman is the safer way.".into());
                        }
                    } else {
                        add("runtime", "Docker", "fail", format!("Not answering at {}: {}", st.host, st.error));
                    }
                }
                Some(Err(e)) => add("runtime", "Docker", "fail", e.to_string()),
                None => add("runtime", "Docker", "fail", wittyplay_docker::Error::Unavailable.to_string()),
            }
            let l = self.local_status();
            if l.available {
                add("local", "This machine's own sandbox", "ok", "Available, if you'd rather not use Docker.".into());
            } else {
                add("local", "This machine's own sandbox", "off", l.why);
            }
        }
        if st.available {
            let limit = if set.memory_mb <= 0 { DEFAULT_MEMORY_MB } else { set.memory_mb };
            let n = if set.max_containers <= 0 { DEFAULT_MAX_CONTAINERS as i64 } else { set.max_containers };
            let detail =
                format!("{} processor cores and {} MB of memory; up to {} emulators at once, {} MB each.", st.cpus, st.memory_mb, n, limit);
            if st.memory_mb > 0 && st.memory_mb < 2048 {
                add(
                    "machine",
                    "This machine",
                    "fail",
                    format!("{detail} That's too little memory for any emulator in the list. Cores are the way to play here."),
                );
            } else if st.memory_mb > 0 && n * limit > st.memory_mb {
                add(
                    "machine",
                    "This machine",
                    "warn",
                    format!("{detail} Together that's more than the machine has, so two demanding games at once may run out."),
                );
            } else {
                add("machine", "This machine", "ok", detail);
            }
        }
        let (mut state, mut gpu) = (
            "off".to_string(),
            "Off. Emulators draw with the processor, which is enough for older consoles and slow for newer ones.".to_string(),
        );
        if set.runtime == RUNTIME_HOST {
            // Nothing to pass through: an emulator on this machine's desktop draws on its card as any program does.
            (state, gpu) = ("ok".into(), "An emulator on this machine's desktop draws with this machine's own graphics card.".into());
        } else if set.gpu.dri || set.gpu.nvidia {
            (state, gpu) = ("ok".into(), "Passed through.".into());
            if set.gpu.dri && set.runtime == RUNTIME_LOCAL && !std::path::Path::new("/dev/dri").exists() {
                (state, gpu) = ("fail".into(), "/dev/dri isn't there on this machine.".into());
            }
        }
        add("gpu", "Graphics card", &state, gpu);
        match &self.inst {
            None => add(
                "storage",
                "Where emulators are kept",
                "fail",
                "The server gave this module no folder of its own, so nothing can be installed.".into(),
            ),
            Some(inst) => match std::fs::create_dir_all(inst.root()) {
                Err(e) => add("storage", "Where emulators are kept", "fail", e.to_string()),
                Ok(()) => {
                    let list = inst.list().unwrap_or_default();
                    add("storage", "Where emulators are kept", "ok", format!("{}, with {} installed.", inst.root().display(), list.len()));
                    if set.runtime != RUNTIME_LOCAL && set.runtime != RUNTIME_HOST {
                        let missing: Vec<String> = list
                            .iter()
                            .filter_map(|i| find(&i.id))
                            .filter(|e| set.images.get(&e.id).is_none_or(String::is_empty) && e.image.pinned().is_empty())
                            .map(|e| e.name)
                            .collect();
                        if !missing.is_empty() {
                            add(
                                "images",
                                "Container images",
                                "warn",
                                format!(
                                    "No image is pinned for {}. Build one from docker/images in WittyPlay and set it under “Your own image for each”.",
                                    missing.join(", ")
                                ),
                            );
                        } else if !list.is_empty() {
                            add("images", "Container images", "ok", "Every installed emulator has an image pinned.".into());
                        }
                    }
                }
            },
        }
        let dir = self.system_dir();
        if !dir.is_empty() {
            add("bios", "BIOS folder", "ok", format!("{dir}, given to an emulator read-only. WittyPlay never downloads firmware."));
        }
        (st, out)
    }

    /// GET /docker/diagnostics.
    pub async fn diagnostics_json(&self) -> Value {
        let (st, checks) = self.diagnostics().await;
        let mut host = json!({"os": std::env::consts::OS, "arch": std::env::consts::ARCH, "cpus": std::thread::available_parallelism().map_or(1, usize::from), "memoryMB": st.memory_mb});
        if st.available {
            host["os"] = json!(st.os);
            host["arch"] = json!(st.arch);
            host["cpus"] = json!(st.cpus);
        }
        json!({"host": host, "checks": checks})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Mac's missing permissions are problems of their own, each with the steps to take; with none missing and the
    /// backend not answering, the backend is the finding; off, or fine, finds nothing (Go's `Doctor`).
    #[test]
    fn findings_say_what_to_do() {
        let perms = vec![("screen-recording".to_string(), false), ("accessibility".to_string(), true)];
        let f = findings("host", true, "", &[], &perms);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].status, DoctorCheckStatus::Fail);
        assert!(f[0].title.contains("record the screen") && f[0].steps.len() == 3, "{f:?}");
        let f = findings("host", true, "", &[], &[("accessibility".into(), false)]);
        assert!(f[0].title.contains("send key presses") && f[0].steps[0].contains("Accessibility"), "{f:?}");
        // Permissions come first; the backend only when none is missing.
        assert_eq!(findings("host", false, "no", &[], &perms).len(), 1);
        let f = findings("docker", false, "", &["a".to_string(), "b".to_string()], &[]);
        assert_eq!((f[0].title.as_str(), f[0].status), ("Standalone emulators can't run here now", DoctorCheckStatus::Warn));
        assert!(f[0].what.contains("The docker way of running them isn't available: a; b."), "{f:?}");
        assert!(findings("docker", false, "", &[], &[])[0].what.contains("it didn't say why"));
        assert!(findings("off", false, "x", &[], &perms).is_empty());
        assert!(findings("", false, "x", &[], &perms).is_empty());
        assert!(findings("docker", true, "", &[], &[]).is_empty());
    }

    /// The doctor passes with a reason when nothing is in the way, and otherwise has one check for
    /// each thing that is, with what to do.
    #[test]
    fn the_doctor_says_whether_emulators_can_run() {
        let fine = checks(true, Vec::new());
        assert_eq!(
            (fine.len(), fine[0].status, fine[0].title.as_str()),
            (1, DoctorCheckStatus::Pass, "Can standalone emulators run here?")
        );
        assert!(checks(false, Vec::new())[0].detail.as_deref().unwrap().contains("turned off"));
        let off = [("accessibility".to_string(), false), ("screen-recording".to_string(), false)];
        let bad = checks(true, findings("host", true, "", &[], &off));
        assert_eq!(
            bad.iter().map(|c| (c.id.as_str(), c.status)).collect::<Vec<_>>(),
            [("emulators-1", DoctorCheckStatus::Fail), ("emulators-2", DoctorCheckStatus::Fail)]
        );
        assert!(bad[0].fix.as_deref().unwrap().starts_with("Open System Settings"), "{bad:?}");
        let gone = checks(true, findings("docker", false, "gone", &[], &[]));
        assert!(gone[0].status == DoctorCheckStatus::Warn && gone[0].detail.as_deref().unwrap().contains("gone"), "{gone:?}");
    }

    /// The whole question, asked of an app: emulators are off until an administrator turns them on.
    #[tokio::test]
    async fn the_doctor_answers_for_the_app() {
        let d = tempfile::tempdir().unwrap();
        let a = doctor(&crate::engine::coretest::test_app(d.path())).await;
        assert_eq!((a.checks.len(), a.checks[0].id.as_str()), (1, "emulators"));
    }
}
