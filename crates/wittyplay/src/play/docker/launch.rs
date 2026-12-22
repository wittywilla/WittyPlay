// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Starting a standalone emulator for one person and watching it until it ends.

use super::host::{command_line, dump_root, emulator_encoder, host_paths, place_firmware, portable_copy, seed_firmware, write_input_map};
use super::schema::{number_of, size_of, text_of};
use super::{Docker, OFF, UNWATCHED_LIMIT, lock};
use serde::Serialize;
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wittyplay_core::folder::SafeDir;
use wittyplay_docker::{
    Backend, Container, GPU, Lifecycle, NetworkSpec, RUNTIME_DOCKER, RUNTIME_HOST, RUNTIME_LOCAL, Request, Runtime, Settings, Status,
    build, choose, new_secret,
};
use wittyplay_emulators::{Emulator, Installed, STREAM_KASMVNC, STREAM_PIPE, effective, plan};
use wittyplay_hostsandbox::host::{Host, encoders};
#[cfg(unix)]
use wittyplay_inputagent::KIND_VIDEO;
use wittyplay_inputagent::{Forwarder, bitrate_message};
use wittyplay_stream::Manager;
use wittyplay_stream::hello::{END_EVICTED, END_IDLE, END_QUIT, END_STOPPED};
use wittyplay_stream::relay::{Relay, RelayOptions};
use wittyplay_stream::sound::Sound;

/// This machine's own desktop, where an emulator can be run in its own window and captured.
pub struct Desktop {
    /// The runtime, which also takes the player's input.
    pub rt: Arc<Host>,
}

impl Desktop {
    /// The desktop runtime, keeping its logs in the module's folder; the encoder is the one the server gave.
    pub fn new(data_dir: Option<&Path>, mgr: &Manager) -> Option<Desktop> {
        let dir = data_dir.map_or_else(|| std::env::temp_dir().join("wittyplay-host"), |d| d.join("docker").join("host"));
        let mut h = Host::new(dir);
        let m = mgr.clone();
        h.ffmpeg = Some(Arc::new(move || m.ffmpeg_path()));
        Some(Desktop { rt: Arc::new(h) })
    }
}

/// Why the backend would not start a game, in words for the person. `busy` is the one to try again later.
#[derive(Debug, Clone, Serialize)]
pub struct Refusal {
    /// A code a program reads.
    pub code: String,
    /// What to tell the person.
    #[serde(rename = "error")]
    pub text: String,
    /// Every place is taken at the moment.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub busy: bool,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

pub(crate) fn refuse(code: &str, text: impl Into<String>) -> Refusal {
    Refusal { code: code.into(), text: text.into(), busy: false }
}

/// Why a start failed.
#[derive(Debug)]
pub enum LaunchError {
    /// The backend said no, with its reasons.
    Refused(Refusal),
    /// Something broke.
    Failed(String),
}

impl From<Refusal> for LaunchError {
    fn from(r: Refusal) -> Self {
        LaunchError::Refused(r)
    }
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LaunchError::Refused(r) => r.fmt(f),
            LaunchError::Failed(s) => f.write_str(s),
        }
    }
}

fn failed(e: impl std::fmt::Display) -> LaunchError {
    LaunchError::Failed(e.to_string())
}

/// What a start needs.
#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    /// Who plays.
    pub user_id: i64,
    /// What they play.
    pub item_id: i64,
    /// Its title.
    pub title: String,
    /// Its console.
    pub console: String,
    /// The game file, absolute.
    pub rom: PathBuf,
    /// The server's BIOS folder.
    pub system_dir: String,
    /// The emulator's id.
    pub emulator: String,
}

/// Where a person's input goes: down to the emulator, in order, from a thread of its own (the ways in can block).
pub struct Sender_ {
    tx: Mutex<Option<Sender<Vec<u8>>>>,
    close: Box<dyn Fn() + Send + Sync>,
}

impl Sender_ {
    fn new(send: impl Fn(Vec<u8>) + Send + 'static, close: impl Fn() + Send + Sync + 'static) -> Arc<Sender_> {
        let (tx, rx) = channel::<Vec<u8>>();
        std::thread::spawn(move || {
            while let Ok(p) = rx.recv() {
                send(p);
            }
        });
        Arc::new(Sender_ { tx: Mutex::new(Some(tx)), close: Box::new(close) })
    }

    /// Hands a message down; dropped when it can't be.
    pub fn send(&self, p: &[u8]) {
        if let Some(tx) = lock(&self.tx).as_ref() {
            let _ = tx.send(p.to_vec());
        }
    }

    /// Lets go of the way down.
    pub fn close(&self) {
        lock(&self.tx).take();
        (self.close)();
    }
}

/// The pages that have a desktop open, and since when there has been none.
#[derive(Debug)]
pub struct Watchers(Mutex<(usize, Instant)>);

impl Default for Watchers {
    fn default() -> Self {
        Watchers(Mutex::new((0, Instant::now())))
    }
}

impl Watchers {
    /// Counts one more page, until what this answers is dropped.
    pub fn enter(self: &Arc<Self>) -> Watching {
        lock(&self.0).0 += 1;
        Watching(self.clone())
    }

    /// How many pages there are.
    pub fn count(&self) -> usize {
        lock(&self.0).0
    }

    /// How long there has been no page; zero while there is one.
    pub fn unwatched(&self) -> Duration {
        let (n, since) = *lock(&self.0);
        if n > 0 { Duration::ZERO } else { since.elapsed() }
    }
}

/// One page that has the desktop open.
#[derive(Debug)]
pub struct Watching(Arc<Watchers>);

impl Drop for Watching {
    fn drop(&mut self) {
        let mut g = lock(&self.0.0);
        *g = (g.0.saturating_sub(1), Instant::now());
    }
}

/// One emulator being played.
pub struct Session {
    /// Its id.
    pub id: String,
    /// Who plays.
    pub user_id: i64,
    /// The game.
    pub item_id: i64,
    /// Its title.
    pub title: String,
    /// The emulator's id.
    pub emulator: String,
    /// The emulator's name.
    pub name: String,
    /// How it is shown.
    pub backend: Backend,
    /// For a desktop: the ticket that lets its player in.
    pub desktop: Mutex<String>,
    /// When it started, in seconds.
    pub started: i64,
    /// The picture's size.
    pub width: i32,
    /// The picture's size.
    pub height: i32,
    /// Frames a second.
    pub fps: i32,
    /// How many may play.
    pub players: i32,
    /// Things to tell the player.
    pub notices: Vec<String>,
    pub(crate) relay: Option<Arc<Relay>>,
    /// The desktop's sound, for one shown that way.
    pub(crate) sound: Option<Sound>,
    /// Who has the desktop open, for one shown that way.
    pub(crate) watchers: Arc<Watchers>,
    fwd: Option<Arc<Sender_>>,
    io_dir: Option<PathBuf>,
    /// The container.
    pub c: Arc<Container>,
}

impl Session {
    /// The session as the page is told of it, with paths relative to the module's routes.
    pub fn to_json(&self) -> Value {
        let base = format!("/docker/sessions/{}", self.id);
        let mut v = json!({
            "id": self.id, "backend": self.backend, "emulator": self.emulator, "name": self.name,
            "stop": base, "pause": format!("{base}/pause"), "resume": format!("{base}/resume"),
            "width": self.width, "height": self.height, "fps": self.fps, "players": self.players,
            "notices": self.notices,
        });
        if self.relay.is_some() {
            v["connect"] = json!(format!("{base}/connect"));
            v["socket"] = json!(format!("{base}/stream"));
        }
        let ticket = lock(&self.desktop).clone();
        if !ticket.is_empty() {
            v["desktop"] = json!(ticket);
        }
        v
    }

    /// Waits until the game ends.
    pub async fn done(&self) {
        self.c.done().await;
    }

    /// How many are connected to it.
    pub fn viewers(&self) -> usize {
        self.relay.as_ref().map_or_else(|| self.watchers.count(), |r| r.viewers())
    }

    /// How long nobody has been connected to it.
    fn unwatched(&self) -> Duration {
        self.relay.as_ref().map_or_else(|| self.watchers.unwatched(), |r| r.unwatched())
    }

    /// Passes a player's controllers on to the emulator. Only a shape the input agent reads goes, and only for a player
    /// this emulator has; the answer says whether it went.
    pub fn input(&self, p: &[u8]) -> bool {
        let ok = wittyplay_ipc::parse_input(p).is_some_and(|i| i.port >= 0 && i.port < self.players);
        if let Some(f) = self.fwd.as_ref().filter(|_| ok) {
            f.send(p);
        }
        ok
    }

    /// Lets go of every button, for a page that went away with some held.
    pub fn release_input(&self) {
        let Some(f) = &self.fwd else { return };
        for port in 0..self.players {
            let mut p = [0u8; wittyplay_ipc::INPUT_SIZE];
            p[0] = port as u8;
            f.send(&p);
        }
    }

    /// What to tell the person of a game that has ended.
    pub fn ended(&self) -> &'static str {
        match self.c.reason().as_str() {
            "idle" => "This game was stopped after sitting unplayed.",
            "lifetime" => "This game reached the longest time one may run here.",
            "exited" => "The emulator closed.",
            "replaced" => "You started another game, which ended this one.",
            _ => "",
        }
    }

    /// The relay the game's picture goes through, when it has one.
    pub fn relay(&self) -> Option<&Arc<Relay>> {
        self.relay.as_ref()
    }
}

/// What a machine's words about whether an emulator fits are: empty when it does.
pub fn fits(e: &Emulator, set: &Settings, m: &Status) -> String {
    let gb = |mb: i64| if mb % 1024 == 0 { format!("{} GB", mb / 1024) } else { format!("{:.1} GB", mb as f64 / 1024.0) };
    let need = if e.requires.memory_mb == 0 { 1024 } else { e.requires.memory_mb };
    let limit = if set.memory_mb <= 0 { wittyplay_docker::DEFAULT_MEMORY_MB } else { set.memory_mb };
    if m.memory_mb > 0 && need > m.memory_mb {
        format!("{} needs about {} of memory, and this server has {}. It can't run here.", e.name, gb(need), gb(m.memory_mb))
    } else if need > limit {
        format!(
            "{} needs about {} of memory, and each emulator is given {}. An administrator can raise that in Settings, Standalone emulators.",
            e.name,
            gb(need),
            gb(limit)
        )
    } else if m.cpus > 0 && e.requires.cpus > m.cpus as f64 {
        format!("{} needs {} processor cores, and this server has {}. It can't run here.", e.name, e.requires.cpus, m.cpus)
    } else {
        String::new()
    }
}

/// What a start has settled before it begins.
pub(crate) struct Ready {
    pub rt: Arc<dyn Runtime>,
    pub st: Status,
    pub inst: Option<Installed>,
    pub image: String,
}

impl Docker {
    /// Everything a start needs to have, or the reason it can't.
    pub(crate) async fn ready(&self, e: &Emulator, console: &str) -> Result<Ready, Refusal> {
        let set = self.settings();
        if !set.enabled {
            return Err(refuse("off", OFF));
        }
        if !console.is_empty() && !e.plays(console) {
            return Err(refuse("wrong-console", format!("{} doesn't play that console's games.", e.name)));
        }
        if set.overrides.get(&e.id) == Some(&Backend::Process) {
            return Err(refuse("turned-off", format!("An administrator has turned {} off.", e.name)));
        }
        if e.own && set.runtime == RUNTIME_DOCKER {
            return Err(refuse(
                "own-in-container",
                format!(
                    "{} is a program on this server, which runs only on this computer, not in a container. An administrator can choose where emulators run in Settings, Standalone emulators.",
                    e.name
                ),
            ));
        }
        let inst = if self.inst.is_some() { self.installed(e) } else { None };
        let image = set.images.get(&e.id).filter(|i| !i.is_empty()).cloned().unwrap_or_else(|| e.image.pinned());
        let local = set.runtime == RUNTIME_LOCAL || set.runtime == RUNTIME_HOST;
        if inst.is_none() && (local || image.is_empty()) {
            return Err(refuse(
                "not-installed",
                format!("{} isn't installed. An administrator can install it in Settings, Standalone emulators.", e.name),
            ));
        }
        if inst.as_ref().is_some_and(|i| i.unverified) {
            return Err(refuse(
                "unverified",
                format!("{} was installed from a download nobody had checked, so it isn't run. Install it again.", e.name),
            ));
        }
        if !local && image.is_empty() {
            return Err(refuse(
                "no-image",
                format!(
                    "{} has no container image pinned yet. An administrator sets one in Settings, Standalone emulators (see docker/images in WittyPlay for how to build it).",
                    e.name
                ),
            ));
        }
        let (rt, st) = match self.runtime().await {
            Ok(x) => x,
            Err(b) => {
                let st = b.0;
                let what = if local { "This server can't run emulators itself" } else { "Docker isn't reachable on this server" };
                return Err(refuse("unavailable", format!("{what}: {}", st.error)));
            }
        };
        let why = fits(e, &set, &st);
        if !why.is_empty() {
            return Err(refuse("too-small", why));
        }
        Ok(Ready { rt, st, inst, image })
    }

    /// Starts `o.emulator` for a person, or says why it can't. The same person's same game in the same emulator is
    /// the session already running.
    pub async fn launch(self: &Arc<Self>, o: LaunchOptions) -> Result<Arc<Session>, LaunchError> {
        let Some(e) = wittyplay_emulators::find(&o.emulator) else {
            return Err(refuse("no-emulator", "There's no emulator by that name.").into());
        };
        if o.user_id <= 0 || o.rom.as_os_str().is_empty() || !o.rom.is_absolute() {
            return Err(failed("a start needs an account and a game"));
        }
        self.note_system_dir(&o.system_dir);
        let existing =
            lock(&self.st).sessions.values().find(|s| s.user_id == o.user_id && s.item_id == o.item_id && s.emulator == e.id).cloned();
        if let Some(s) = existing {
            if s.backend == Backend::DockerKasmVNC
                && let Some(t) = self.proxy.ticket(&s.id)
            {
                *lock(&s.desktop) = t;
            }
            return Ok(s);
        }
        let ready = self.ready(&e, &o.console).await?;
        let set = self.settings();
        let bios = self.bios_status(&e);
        if !bios.is_empty() {
            let (present, missing): (Vec<_>, Vec<_>) = bios.iter().partition(|f| f.present);
            let names = |v: &[&catalog_bios::BiosStatus]| v.iter().map(|f| f.name.as_str()).collect::<Vec<_>>().join(",");
            tracing::debug!(cat = "emulators", topic = "firmware", emulator = %e.id, present = %names(&present), missing = %names(&missing), "firmware for an emulator");
            if e.needs_bios && present.is_empty() {
                tracing::warn!(cat = "emulators", emulator = %e.id, missing = %names(&missing), "an emulator needs firmware that isn't there");
            }
        }
        if e.needs_bios && !bios.is_empty() && !bios.iter().any(|f| f.present) {
            return Err(refuse(
                "needs-bios",
                format!("{} needs firmware of your own before it can start a game, and none was found in this server's BIOS folder. WittyPlay never downloads it.", e.name),
            )
            .into());
        }
        let backend = choose(&set, true, &e.id, &e.stream).map_err(|er| refuse("turned-off", er.to_string()))?;
        match self.start(ready, set, backend, e, o).await {
            Err(LaunchError::Failed(m))
                if m == wittyplay_docker::Error::Busy.to_string() || m == wittyplay_stream::Error::Busy.to_string() =>
            {
                Err(LaunchError::Refused(Refusal { code: "busy".into(), text: wittyplay_docker::Error::Busy.to_string(), busy: true }))
            }
            r => r,
        }
    }

    #[allow(clippy::too_many_lines)]
    async fn start(
        self: &Arc<Self>,
        r: Ready,
        set: Settings,
        backend: Backend,
        emu: Emulator,
        o: LaunchOptions,
    ) -> Result<Arc<Session>, LaunchError> {
        let Ready { rt, st, inst, image } = r;
        let local_rt = backend == Backend::LocalWebRTC;
        let host_rt = backend == Backend::HostWebRTC;
        let art = self.artifact_of(&emu);
        let net = rt.ensure_network(&NetworkSpec { name: set.network.clone(), internal: set.internal }).await.map_err(failed)?;
        let sid = new_secret()[..32].to_string();
        let saves = match &self.data_dir {
            Some(d) => d.join("docker").join("saves").join(o.user_id.to_string()).join(&emu.id),
            None => std::env::temp_dir().join("wittyplay-saves").join(o.user_id.to_string()).join(&emu.id),
        };
        let saved = SafeDir::create(&saves).map_err(failed)?;
        let schema = self.person_schema(&emu, o.user_id);
        let (admin, own, game) = self.store.layers(&emu.id, o.user_id, o.item_id);
        let mut eff = effective(&schema, &admin, &own, &game);
        if host_rt {
            eff = host_paths(&eff, &saves, &o.system_dir);
        }
        let applied = plan(&schema, &eff);
        let within = art.as_ref().map_or("config", |a| a.settings_dir()).replace('/', std::path::MAIN_SEPARATOR_STR);
        let settings_dir = saves.join(&within);
        // Some emulators ignore a data folder that isn't there.
        let settings = saved.descend(Path::new(&within), true).map_err(failed)?;
        applied.write_files(&settings).map_err(|e| failed(format!("writing {}'s settings: {e}", emu.name)))?;
        let (w, h) = size_of(&eff);
        let fps: i32 = text_of(&eff, "stream.fps").parse().unwrap_or(0);
        let kbps = number_of(&eff, "stream.kbps") as i32;
        let mut limits = set.limits();
        if st.memory_mb > 0
            && ((limits.memory_mb == 0 && wittyplay_docker::DEFAULT_MEMORY_MB > st.memory_mb) || limits.memory_mb > st.memory_mb)
        {
            limits.memory_mb = st.memory_mb * 3 / 4; // never promise more than the machine has
        }
        let goos = self.platform().0;
        place_firmware(&emu, &goos, &o.system_dir, &saves)
            .map_err(|e| failed(format!("copying {}'s keys and firmware for this person: {e}", emu.name)))?;
        seed_firmware(&emu, &o.system_dir, &saves).map_err(|e| failed(format!("copying {}'s firmware for this person: {e}", emu.name)))?;
        if let Err(e) = write_input_map(&emu, &settings, &eff, std::env::consts::OS, host_rt) {
            tracing::warn!(cat = "emulators", session = %sid, emulator = %emu.id, dir = %settings_dir.display(), err = %e, "the controllers couldn't be set up in the emulator's own settings");
        }
        let (rom, in_game) = dump_root(&o.rom);
        let cmd = match &inst {
            Some(i) => {
                let base = rom.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let name = if in_game.is_empty() { base } else { format!("{base}/{in_game}") };
                command_line(&emu, art.as_ref(), &i.entry, &applied.args, &name)
            }
            None => Vec::new(),
        };
        let hw_working = self.mgr.switched_on_encoders();
        let mut req = Request {
            session_id: sid.clone(),
            user_id: o.user_id,
            emulator: emu.id.clone(),
            image: image.clone(),
            rom: rom.to_string_lossy().into_owned(),
            save_dir: saves.to_string_lossy().into_owned(),
            cmd,
            env: applied.env.clone(),
            network: net.name.clone(),
            publish_loopback: set.publish_loopback,
            input_token: new_secret(),
            limits,
            gpu: set.gpu,
            width: i64::from(w),
            height: i64::from(h),
            fps: i64::from(fps),
            kbps: i64::from(kbps),
            encoder: emulator_encoder(&text_of(&eff, "stream.encoder"), &hw_working, &encoders(), host_rt),
            keys: super::schema::keys_json(&eff),
            ..Request::default()
        };
        if let Some(i) = &inst {
            req.program_dir = i.dir.to_string_lossy().into_owned();
            req.app_image = i.entry.to_lowercase().ends_with(".appimage");
            if host_rt && art.as_ref().is_some_and(|a| a.portable) {
                let dir = portable_copy(i, &saves).map_err(|e| failed(format!("making {}'s own copy for this person: {e}", emu.name)))?;
                req.program_dir = dir.to_string_lossy().into_owned();
            }
        }
        if req.encoder == "vaapi" && !set.gpu.dri {
            req.encoder = "x264".into();
        }
        if emu.needs_bios && !o.system_dir.is_empty() {
            req.bios_dir = wittyplay_docker::clean_path(&o.system_dir);
        }
        let players = if emu.players <= 0 { 1 } else { emu.players };
        let mut notices = Vec::new();
        if emu.requires.gpu && !set.gpu.dri && !set.gpu.nvidia {
            notices.push(format!("{} is drawing without a graphics card here, so it may be slow. An administrator can pass one through in Settings, Standalone emulators.", emu.name));
        }
        let lc = self.lifecycle(&rt);
        let fwd_slot: Arc<Mutex<Option<Arc<Sender_>>>> = Arc::new(Mutex::new(None));
        let mut relay: Option<Arc<Relay>> = None;
        #[cfg(unix)]
        let mut io_dir: Option<PathBuf> = None;
        #[cfg(not(unix))]
        let io_dir: Option<PathBuf> = None;
        let undo = |relay: &Option<Arc<Relay>>, fwd: &Arc<Mutex<Option<Arc<Sender_>>>>, io: &Option<PathBuf>| {
            if let Some(r) = relay {
                r.stop();
            }
            if let Some(f) = lock(fwd).take() {
                f.close();
            }
            if let Some(d) = io {
                let _ = std::fs::remove_dir_all(d);
            }
        };
        let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let (bind, rtp_host) = match net.gateway {
            _ if host_rt => (loopback, "127.0.0.1".to_string()),
            Some(gateway) if !local_rt && !set.publish_loopback => (gateway, gateway.to_string()),
            _ => (loopback, "host.docker.internal".to_string()),
        };
        req.rtp_host = rtp_host;
        let mut sound = None;
        if backend == Backend::DockerKasmVNC {
            req.stream = STREAM_KASMVNC.into();
            req.kasm_token = new_secret();
            let to = fwd_slot.clone();
            let heard = Sound::open(bind, move |want| {
                if let Some(f) = lock(&to).as_ref() {
                    f.send(&wittyplay_ipc::sound_message(want));
                }
            });
            let heard = heard.await.map_err(failed)?;
            req.rtp_audio = i64::from(heard.port());
            sound = Some(heard);
        } else {
            req.stream = STREAM_PIPE.into();
            let (f1, f2, lc2, sid2) = (fwd_slot.clone(), fwd_slot.clone(), lc.clone(), sid.clone());
            let opt = RelayOptions {
                user_id: o.user_id,
                item_id: o.item_id,
                title: o.title.clone(),
                console: o.console.clone(),
                emulator: emu.id.clone(),
                width: w,
                height: h,
                fps: f64::from(fps),
                bind: Some(bind),
                kbps,
                input: Some(Arc::new(move |p: Vec<u8>| {
                    lc2.touch(&sid2);
                    if let Some(f) = lock(&f1).as_ref() {
                        f.send(&p);
                    }
                })),
                set_bitrate: Some(Arc::new(move |k: i32| {
                    if let Some(f) = lock(&f2).as_ref() {
                        f.send(&bitrate_message(k));
                    }
                })),
                from: None,
            };
            let rl = self.mgr.start_relay(opt).await.map_err(failed)?;
            req.rtp_video = i64::from(rl.video_port());
            req.rtp_audio = i64::from(rl.audio_port());
            tracing::info!(cat = "emulators", session = %sid, emulator = %emu.id, backend = %backend, size = %format!("{w}x{h}"), fps, kbps, bind = %bind, "stream relay started");
            relay = Some(rl);
        }
        #[cfg(unix)]
        if local_rt {
            let dir = std::env::temp_dir().join(format!("wp-io-{}", &new_secret()[..16]));
            if let Err(e) = std::fs::create_dir_all(&dir) {
                undo(&relay, &fwd_slot, &io_dir);
                return Err(failed(e));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            }
            io_dir = Some(dir.clone());
            let target = relay.clone();
            let bridge = Arc::new(wittyplay_inputagent::Host::new(req.input_token.clone(), move |kind: u8, p: &[u8]| {
                if let Some(r) = &target {
                    r.push(kind == KIND_VIDEO, p);
                }
            }));
            if let Err(e) = bridge.listen(&dir.join("host.sock")) {
                undo(&relay, &fwd_slot, &io_dir);
                return Err(failed(e));
            }
            let (b1, b2) = (bridge.clone(), bridge);
            let handle = tokio::runtime::Handle::current();
            let closer = handle.clone();
            let tx = Sender_::new(
                move |p| handle.block_on(b1.send(&p)),
                move || {
                    let b = b2.clone();
                    closer.spawn(async move { b.close().await });
                },
            );
            *lock(&fwd_slot) = Some(tx);
            req.local = true;
            req.io_dir = dir.to_string_lossy().into_owned();
            req.image.clear();
            req.publish_loopback = false;
        }
        #[cfg(not(unix))]
        if local_rt {
            // The machine's own sandbox (a Unix socket to its bridge) is Linux's and the Mac's.
            undo(&relay, &fwd_slot, &io_dir);
            return Err(failed("this machine's own sandbox isn't available on Windows"));
        }
        if host_rt {
            req.host = true;
            req.image.clear();
            req.publish_loopback = false;
            req.gpu = GPU::default();
            if req.encoder == "vaapi" {
                req.encoder = "x264".into();
            }
        }
        let mut spec = match build(req.clone()) {
            Ok(s) => s,
            Err(e) => {
                undo(&relay, &fwd_slot, &io_dir);
                return Err(failed(e));
            }
        };
        if !local_rt && !host_rt {
            for m in &mut spec.mounts {
                m.source = set.host_path(&m.source);
            }
            if req.rtp_host == "host.docker.internal" {
                spec.extra_hosts = vec!["host.docker.internal:host-gateway".into()];
            }
        }
        let c = match lc.start(&spec).await {
            Ok(c) => c,
            Err(e) => {
                undo(&relay, &fwd_slot, &io_dir);
                return Err(failed(e));
            }
        };
        if host_rt {
            let Some(d) = &self.desktop else {
                let _ = lc.stop(&sid).await;
                undo(&relay, &fwd_slot, &io_dir);
                return Err(failed("this machine's runtime isn't the one that takes input"));
            };
            let (rt1, rt2, id1, id2) = (d.rt.clone(), d.rt.clone(), c.info.id.clone(), c.info.id.clone());
            *lock(&fwd_slot) = Some(Sender_::new(
                move |p| {
                    let _ = rt1.input(&id1, &p);
                },
                move || rt2.release_input(&id2),
            ));
        } else if !local_rt {
            let addr = if set.publish_loopback {
                format!("127.0.0.1:{}", c.info.host_ports.get(&format!("{}/tcp", wittyplay_docker::INPUT_PORT)).copied().unwrap_or(0))
            } else {
                match c.info.ip {
                    Some(ip) => std::net::SocketAddr::new(ip, wittyplay_docker::INPUT_PORT).to_string(),
                    None => format!(":{}", wittyplay_docker::INPUT_PORT),
                }
            };
            let f = Arc::new(Forwarder::new(addr, req.input_token.clone()));
            let f2 = f.clone();
            *lock(&fwd_slot) = Some(Sender_::new(move |p| f.send(&p), move || f2.close()));
            if let Some(ip) = c.info.ip.filter(|_| !set.publish_loopback) {
                if let Some(r) = &relay {
                    r.allow_from(ip);
                }
                if let Some(s) = &sound {
                    s.allow_from(ip);
                }
            }
        }
        let mut desktop = String::new();
        if backend == Backend::DockerKasmVNC {
            let up = if set.publish_loopback {
                wittyplay_docker::loopback_url(c.info.host_ports.get(&format!("{}/tcp", wittyplay_docker::KASM_PORT)).copied().unwrap_or(0))
            } else {
                format!(
                    "http://{}",
                    std::net::SocketAddr::new(c.info.ip.unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)), wittyplay_docker::KASM_PORT)
                )
            };
            let ttl = if set.max_hours > 0 { Duration::from_secs(set.max_hours as u64 * 3600) } else { wittyplay_docker::DEFAULT_LIFETIME };
            match self.proxy.register(&sid, &up, &req.kasm_token, ttl) {
                Ok(ticket) => desktop = ticket,
                Err(e) => {
                    let _ = lc.stop(&sid).await;
                    undo(&relay, &fwd_slot, &io_dir);
                    return Err(failed(e));
                }
            }
        }
        let fwd = lock(&fwd_slot).clone();
        let ds = Arc::new(Session {
            id: sid.clone(),
            user_id: o.user_id,
            item_id: o.item_id,
            title: o.title,
            emulator: emu.id.clone(),
            name: emu.name.clone(),
            backend,
            desktop: Mutex::new(desktop),
            started: now_secs(),
            width: w,
            height: h,
            fps,
            players,
            notices,
            relay,
            sound,
            watchers: Arc::default(),
            fwd,
            io_dir,
            c,
        });
        lock(&self.st).sessions.insert(sid, ds.clone());
        let me = self.clone();
        let (watched, lc) = (ds.clone(), lc);
        tokio::spawn(async move { me.watch(watched, lc).await });
        Ok(ds)
    }

    /// Follows a game until it ends, stopping it when nobody is connected for too long or its stream is closed, and
    /// tidying up after it.
    async fn watch(&self, ds: Arc<Session>, lc: Arc<Lifecycle>) {
        let stop = |why: &'static str| {
            let (lc, id) = (lc.clone(), ds.id.clone());
            async move {
                let _ = tokio::time::timeout(Duration::from_secs(60), lc.stop_because(&id, why)).await;
            }
        };
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        tick.tick().await;
        let relay_done = async {
            match &ds.relay {
                Some(r) => r.done().await,
                None => std::future::pending().await,
            }
        };
        tokio::pin!(relay_done);
        loop {
            tokio::select! {
                () = ds.c.done() => break,
                () = &mut relay_done => { stop("stopped").await; break }
                _ = tick.tick() => {
                    if !ds.c.paused() && ds.unwatched() > UNWATCHED_LIMIT {
                        tracing::info!(cat = "emulators", session = %ds.id, "docker: stopping a game nobody is connected to");
                        stop("unwatched").await;
                        break;
                    }
                }
            }
        }
        ds.c.done().await;
        let why = ds.c.reason();
        if why == "exited" {
            tracing::warn!(cat = "emulators", session = %ds.id, emulator = %ds.emulator, stderr = %ds.c.last_log(), "docker: an emulator ended by itself");
        }
        if let Some(r) = &ds.relay {
            let reason = match why.as_str() {
                "idle" | "lifetime" | "unwatched" => END_IDLE,
                "exited" => END_QUIT,
                "replaced" => END_EVICTED,
                _ => END_STOPPED,
            };
            r.end(reason, ds.ended()).await;
        }
        if let Some(f) = &ds.fwd {
            f.close();
        }
        if let Some(d) = &ds.io_dir {
            let _ = std::fs::remove_dir_all(d);
        }
        self.proxy.forget(&ds.id);
        lock(&self.st).sessions.remove(&ds.id);
    }
}

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub(crate) use super::catalog as catalog_bios;
