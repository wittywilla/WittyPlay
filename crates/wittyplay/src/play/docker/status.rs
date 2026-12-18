// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What the backend says about itself: its status, a look over everything it depends on, and the short summary
//! other pages show (Go's rpc/docker.go status and diagnostics, rpc/docker_summary.go).

use super::{Docker, OFF, is_off, lock};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Duration;
use wittyplay_docker::{DEFAULT_MAX_CONTAINERS, DEFAULT_MEMORY_MB, RUNTIME_DOCKER, RUNTIME_HOST, RUNTIME_LOCAL, Status};
use wittyplay_emulators::{SOURCE_MANUAL, find};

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

/// The short view other pages show.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    /// `docker`, `local`, `host` or `off`.
    pub backend: String,
    /// It works.
    pub available: bool,
    /// Why not.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    /// What the native host lacks, in words.
    pub missing: Vec<String>,
    /// A Mac's permissions, for the native host only.
    pub permissions: Vec<Value>,
    /// What is installed.
    pub installed: Vec<Value>,
    /// Games being played.
    pub sessions: usize,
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
            Err((st, e)) => (st, is_off(&e)),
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

    /// The short view: which way of running is chosen, whether it works, what's installed.
    pub async fn summary(&self) -> Summary {
        let set = self.settings();
        let mut out = Summary {
            backend: "off".into(),
            available: false,
            error: String::new(),
            missing: vec![],
            permissions: vec![],
            installed: vec![],
            sessions: self.count(),
        };
        if set.enabled {
            out.backend = super::runtime_name(&set).to_string();
            match out.backend.as_str() {
                RUNTIME_HOST => {
                    let st = self.host_status();
                    (out.available, out.error) = (st.available, st.why);
                    if let Some(d) = &self.desktop {
                        out.missing.extend(d.rt.missing());
                        out.permissions = d.rt.permissions().iter().map(|p| json!({"name": p.name, "granted": p.granted})).collect();
                    }
                }
                RUNTIME_LOCAL => {
                    let st = self.local_status();
                    (out.available, out.error) = (st.available, st.why);
                }
                _ => match tokio::time::timeout(Duration::from_secs(2), self.runtime()).await {
                    Ok(Ok(_)) => out.available = true,
                    Ok(Err((st, e))) => out.error = if is_off(&e) { String::new() } else { st.error },
                    Err(_) => out.error = "it didn't answer in time".into(),
                },
            }
        }
        if let Some(inst) = &self.inst
            && let Ok(list) = inst.list()
        {
            for i in list {
                let source = if i.source == SOURCE_MANUAL { "manual" } else { "catalogue" };
                out.installed.push(json!({"id": i.id, "version": i.version, "source": source}));
            }
        }
        for o in wittyplay_emulators::own_list() {
            let i = o.installed();
            out.installed.push(json!({"id": i.id, "version": i.version, "source": "own"}));
        }
        let _ = RUNTIME_DOCKER;
        out
    }
}
