// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A [`Runtime`] in memory, for tests here and in crates that use this one.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use crate::{Error, Info, NetworkInfo, NetworkSpec, Runtime, Spec, Status, check};

/// One container in a [`Fake`].
#[derive(Debug, Clone, Default)]
pub struct FakeContainer {
    /// What it reports.
    pub info: Info,
    /// What it was made from.
    pub spec: Spec,
    /// Whether it has been removed.
    pub removed: bool,
}

#[derive(Default)]
struct State {
    down: bool,
    containers: BTreeMap<String, FakeContainer>,
    pulled: Vec<String>,
    specs: Vec<Spec>,
    seq: u64,
    create_err: Option<String>,
    start_err: Option<String>,
    machine: Option<Status>,
}

/// A [`Runtime`] in memory.
#[derive(Default)]
pub struct Fake {
    state: Mutex<State>,
}

impl Fake {
    /// A fake with nothing in it.
    pub fn new() -> Self {
        Self::default()
    }

    fn st(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes `available` say no, and every call fail.
    pub fn set_down(&self, down: bool) {
        self.st().down = down;
    }

    /// The next create fails with this.
    pub fn fail_next_create(&self, why: &str) {
        self.st().create_err = Some(why.to_string());
    }

    /// The next start fails with this.
    pub fn fail_next_start(&self, why: &str) {
        self.st().start_err = Some(why.to_string());
    }

    /// What `available` says of the machine: a small one, for a test.
    pub fn set_machine(&self, m: Status) {
        self.st().machine = Some(m);
    }

    /// Every ref pulled, in order.
    pub fn pulled(&self) -> Vec<String> {
        self.st().pulled.clone()
    }

    /// Every spec created, in order.
    pub fn specs(&self) -> Vec<Spec> {
        self.st().specs.clone()
    }

    /// One container, if it was ever made.
    pub fn container(&self, id: &str) -> Option<FakeContainer> {
        self.st().containers.get(id).cloned()
    }

    /// Puts a container in, as one left by an earlier run would be.
    pub fn add(&self, labels: BTreeMap<String, String>, running: bool) -> String {
        let mut st = self.st();
        st.seq += 1;
        let id = format!("{:064}", st.seq);
        let state = if running { "running" } else { "exited" };
        st.containers.insert(
            id.clone(),
            FakeContainer {
                info: Info { id: id.clone(), labels, running, state: state.into(), ..Info::default() },
                ..FakeContainer::default()
            },
        );
        id
    }

    /// Makes a container stop by itself.
    pub fn exit(&self, id: &str) {
        if let Some(c) = self.st().containers.get_mut(id) {
            c.info.running = false;
            c.info.state = "exited".into();
        }
    }

    /// Counts containers not removed.
    pub fn live(&self) -> usize {
        self.st().containers.values().filter(|c| !c.removed).count()
    }
}

fn err(st: &State) -> Result<(), Error> {
    if st.down { Err(Error::Unavailable) } else { Ok(()) }
}

fn get<'a>(st: &'a mut State, id: &str) -> Result<&'a mut FakeContainer, Error> {
    err(st)?;
    match st.containers.get_mut(id) {
        Some(c) if !c.removed => Ok(c),
        _ => Err(Error::msg("no such container")),
    }
}

#[async_trait::async_trait]
impl Runtime for Fake {
    async fn available(&self) -> Status {
        let st = self.st();
        if st.down {
            return Status { host: "fake".into(), error: "down".into(), ..Status::default() };
        }
        let mut s = Status {
            available: true,
            host: "fake".into(),
            api_version: "1.52".into(),
            os: "linux".into(),
            arch: "amd64".into(),
            cpus: 8,
            memory_mb: 16384,
            ..Status::default()
        };
        if let Some(m) = &st.machine {
            s.arch = m.arch.clone();
            s.cpus = m.cpus;
            s.memory_mb = m.memory_mb;
            s.rootless = m.rootless;
        }
        s
    }

    async fn pull(&self, reference: &str) -> Result<(), Error> {
        let mut st = self.st();
        err(&st)?;
        st.pulled.push(reference.to_string());
        Ok(())
    }

    async fn create(&self, s: &Spec) -> Result<String, Error> {
        let mut st = self.st();
        err(&st)?;
        if let Some(e) = st.create_err.take() {
            return Err(Error::Message(e));
        }
        check(s)?;
        st.seq += 1;
        let id = format!("{:064}", st.seq);
        let info = Info {
            id: id.clone(),
            name: s.name.clone(),
            image: s.image.clone(),
            state: "created".into(),
            labels: s.labels.clone(),
            created: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0),
            ip: Some(IpAddr::V4(Ipv4Addr::new(172, 30, 0, 2))),
            ..Info::default()
        };
        st.containers.insert(id.clone(), FakeContainer { info, spec: s.clone(), removed: false });
        st.specs.push(s.clone());
        Ok(id)
    }

    async fn start(&self, id: &str) -> Result<(), Error> {
        let mut st = self.st();
        get(&mut st, id)?;
        if let Some(e) = st.start_err.take() {
            return Err(Error::Message(e));
        }
        let c = get(&mut st, id)?;
        c.info.running = true;
        c.info.state = "running".into();
        Ok(())
    }

    async fn stop(&self, id: &str, _timeout: Duration) -> Result<(), Error> {
        let mut st = self.st();
        let c = get(&mut st, id)?;
        c.info.running = false;
        c.info.state = "exited".into();
        Ok(())
    }

    async fn pause(&self, id: &str) -> Result<(), Error> {
        let mut st = self.st();
        let c = get(&mut st, id)?;
        if !c.info.running {
            return Err(Error::msg("not running"));
        }
        c.info.paused = true;
        c.info.state = "paused".into();
        Ok(())
    }

    async fn unpause(&self, id: &str) -> Result<(), Error> {
        let mut st = self.st();
        let c = get(&mut st, id)?;
        c.info.paused = false;
        c.info.state = "running".into();
        Ok(())
    }

    async fn remove(&self, id: &str) -> Result<(), Error> {
        let mut st = self.st();
        get(&mut st, id)?.removed = true;
        Ok(())
    }

    async fn logs(&self, id: &str, _tail: usize) -> Result<String, Error> {
        let mut st = self.st();
        get(&mut st, id)?;
        Ok("fake logs\n".into())
    }

    async fn inspect(&self, id: &str) -> Result<Info, Error> {
        let mut st = self.st();
        Ok(get(&mut st, id)?.info.clone())
    }

    async fn list(&self, labels: &BTreeMap<String, String>) -> Result<Vec<Info>, Error> {
        let st = self.st();
        err(&st)?;
        Ok(st
            .containers
            .values()
            .filter(|c| !c.removed && labels.iter().all(|(k, v)| c.info.labels.get(k) == Some(v)))
            .map(|c| c.info.clone())
            .collect())
    }

    async fn ensure_network(&self, n: &NetworkSpec) -> Result<NetworkInfo, Error> {
        err(&self.st())?;
        Ok(NetworkInfo {
            id: "net".into(),
            name: n.name.clone(),
            internal: n.internal,
            gateway: Some(IpAddr::V4(Ipv4Addr::new(172, 30, 0, 1))),
        })
    }
}
