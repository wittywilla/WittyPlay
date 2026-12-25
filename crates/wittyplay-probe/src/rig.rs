// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game and a page for a browser to measure it from. Every kind of test that uses a browser
//! starts with one of these: it plays the game through the real stream session, serves the test
//! page, takes the numbers the page posts back, and starts the browser itself when asked.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::Deserialize;
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};
use tokio::sync::mpsc;
use wittyplay_ipc as ipc;
use wittyplay_stream::connect::MAX_OFFER_SIZE;
use wittyplay_stream::{Config, Hello, Manager, Options, Session};

use crate::flags::{Parsed, Spec};
use crate::game::GameFlags;
use crate::http::{self, Head, MAX_BODY};
use crate::impair::{parse_impairment, point_at_relay};
use crate::relay::UdpRelay;
use crate::results::or_default;
use crate::screen::ScreenWatch;
use crate::tcprelay;
use crate::ws::PageSocket;

/// The test page and the script it runs, which `scripts/build-probe.mjs` makes from `probe.ts`.
const INDEX: &str = include_str!("../page/index.html");
const PROBE_JS: &str = include_str!("../page/probe.js");

/// The flags that set a game up in front of a real browser.
pub const RIG_FLAGS: &[Spec] = &[
    Spec::int("seconds", "30", "how long to measure"),
    Spec::text("browser", "", "the browser to start; empty to print the address and wait"),
    Spec::text("browser-args", "", "more arguments for it, separated by spaces"),
    Spec::text("listen", "127.0.0.1:0", "where to serve the test page"),
    Spec::text("url-host", "", "the name the browser should use for this machine, when it's another machine"),
    Spec::text("ffmpeg", "ffmpeg", "the FFmpeg program"),
    Spec::text("encoders", "h264_nvenc,libx264", "encoders to try, best first"),
    Spec::text("kind", "webrtc", "webrtc, ws-h264 or ws-jpeg"),
    Spec::text("label", "", "a name for this run, for the results file"),
    Spec::text("state", "", "a save state to start from"),
    Spec::on("loopback", "false", "keep WebRTC to the loopback address, as on Windows with no firewall rule"),
    Spec::text("profile", "", "the browser's profile folder; a new temporary one if empty"),
    Spec::text("latency", "", "auto, fastest, balanced or steady; empty for the player's default"),
    Spec::int("udp-port", "0", "the UDP port for WebRTC; with -impair, one is chosen if this isn't set"),
    Spec::text("impair", "", "a network to go through: delay=30,jitter=5,loss=2,kbps=3000,queue=100, in ms, percent and kilobits"),
    Spec::on("no-auto-run-ahead", "false", "leave automatic run-ahead off"),
    Spec::text("shots", "", "a folder for pictures of what the browser shows and what the core made, side by side"),
    Spec::on("watch-screen", "false", "count black pictures the browser puts on the screen, through its debugger"),
    Spec::text("swap", "", "how a new connection's picture replaces the old: empty for the player's way, 0.3.4 for the way it was"),
    Spec::int("reconnect-every", "0", "connect again this many seconds apart, to test the change between connections"),
];

/// How to set a game up in front of a real browser.
#[derive(Debug, Clone, Default)]
pub struct RigFlags {
    /// What to play.
    pub game: GameFlags,
    /// How long to measure.
    pub seconds: i64,
    /// The browser to start.
    pub browser: String,
    /// More arguments for it.
    pub browser_args: String,
    /// Where to serve the page.
    pub listen: String,
    /// The name the browser reaches this machine by.
    pub host: String,
    /// The FFmpeg program.
    pub ffmpeg: String,
    /// Encoders to try.
    pub encoders: String,
    /// How the page connects.
    pub kind: String,
    /// The run's name.
    pub label: String,
    /// A save state to start from.
    pub state: String,
    /// The browser's profile folder.
    pub profile: String,
    /// The latency mode.
    pub latency: String,
    /// The network to go through.
    pub impair: String,
    /// A folder for pictures.
    pub shots: String,
    /// How a new connection's picture replaces the old.
    pub swap: String,
    /// The UDP port for WebRTC; 0 for the system's choice.
    pub udp_port: u16,
    /// Seconds between connecting again.
    pub reconnect_every: i64,
    /// Keep WebRTC to loopback.
    pub loopback: bool,
    /// Leave automatic run-ahead off.
    pub no_auto_ahead: bool,
    /// Watch the screen through the debugger.
    pub watch_screen: bool,
}

impl RigFlags {
    /// Reads the game flags and the rig flags.
    pub fn from_parsed(p: &Parsed) -> Result<RigFlags, String> {
        Ok(RigFlags {
            game: GameFlags::from_parsed(p),
            seconds: p.int("seconds"),
            browser: p.text("browser"),
            browser_args: p.text("browser-args"),
            listen: p.text("listen"),
            host: p.text("url-host"),
            ffmpeg: p.text("ffmpeg"),
            encoders: p.text("encoders"),
            kind: p.text("kind"),
            label: p.text("label"),
            state: p.text("state"),
            profile: p.text("profile"),
            latency: p.text("latency"),
            impair: p.text("impair"),
            shots: p.text("shots"),
            swap: p.text("swap"),
            udp_port: u16::try_from(p.int("udp-port")).map_err(|_| "-udp-port must be from 0 to 65535".to_string())?,
            reconnect_every: p.int("reconnect-every"),
            loopback: p.is_on("loopback"),
            no_auto_ahead: p.is_on("no-auto-run-ahead"),
            watch_screen: p.is_on("watch-screen"),
        })
    }
}

/// What the page says every moment it is running. It says more; this is what the tests read.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct BeatInfo {
    /// Frames shown so far.
    #[serde(deserialize_with = "or_default")]
    pub frames: i64,
    /// How many times it connected again.
    #[serde(deserialize_with = "or_default")]
    pub reconnects: i64,
}

#[derive(Default)]
struct Beat {
    info: BeatInfo,
    /// When the frame count last changed.
    at: Option<Instant>,
}

/// What the page's server shares with the rig.
struct Shared {
    sess: Mutex<Arc<Session>>,
    relay: Option<Arc<UdpRelay>>,
    udp_port: u16,
    results: mpsc::Sender<Vec<u8>>,
    partial: mpsc::Sender<Vec<u8>>,
    beat: Mutex<Beat>,
    shots: String,
    label: String,
}

impl Shared {
    fn session(&self) -> Arc<Session> {
        self.sess.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// A game and a page for a browser to measure it from.
pub struct Rig {
    /// How it was set up.
    pub flags: RigFlags,
    mgr: Manager,
    shared: Arc<Shared>,
    /// The UDP network in between, when there is one.
    pub relay: Option<Arc<UdpRelay>>,
    /// The page's address.
    pub addr: String,
    /// What the page posts when it is done.
    pub results: tokio::sync::Mutex<mpsc::Receiver<Vec<u8>>>,
    /// What the page posts along the way.
    pub partial: tokio::sync::Mutex<mpsc::Receiver<Vec<u8>>>,
    /// What the browser's debugger saw of the screen.
    pub screen: Arc<ScreenWatch>,
    browser: tokio::sync::Mutex<Option<Child>>,
    watch: Mutex<Option<tokio::task::JoinHandle<()>>>,
    profiles: Mutex<Vec<tempfile::TempDir>>,
}

/// The last part of a path.
fn base_name(p: &str) -> String {
    Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Joins a host and a port, putting an address with colons in brackets.
pub fn join_host_port(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// Sets a query value, replacing one of that name.
fn set_query(pairs: &mut Vec<(String, String)>, k: &str, v: &str) {
    match pairs.iter_mut().find(|(n, _)| n == k) {
        Some(p) => p.1 = v.to_string(),
        None => pairs.push((k.to_string(), v.to_string())),
    }
}

/// What the page is asked, in its address.
pub fn page_query(f: &RigFlags, extra: &[(&str, &str)]) -> String {
    let mut q: Vec<(String, String)> = Vec::new();
    set_query(&mut q, "seconds", &f.seconds.to_string());
    set_query(&mut q, "kind", &f.kind);
    set_query(&mut q, "label", &f.label);
    if !f.latency.is_empty() {
        set_query(&mut q, "latency", &f.latency);
    }
    if !f.swap.is_empty() {
        set_query(&mut q, "swap", &f.swap);
    }
    if f.reconnect_every > 0 {
        set_query(&mut q, "reconnectEvery", &f.reconnect_every.to_string());
    }
    for (k, v) in extra {
        set_query(&mut q, k, v);
    }
    http::encode_query(&q)
}

/// The arguments a browser is started with: headless, with a profile of its own and nothing that
/// would stop to ask, and the page last.
pub fn browser_args(f: &RigFlags, profile: &str, page: &str) -> Vec<String> {
    let mut a: Vec<String> = [
        "--headless=new",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--disable-background-networking",
        "--disable-sync",
        "--disable-features=Translate,OptimizationHints,MediaRouter,DialMediaRouteProvider",
        "--autoplay-policy=no-user-gesture-required",
        "--disable-background-timer-throttling",
        "--disable-renderer-backgrounding",
        "--disable-backgrounding-occluded-windows",
        "--window-size=1280,960",
        "--enable-precise-memory-info",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    a.insert(1, format!("--user-data-dir={profile}"));
    if f.loopback {
        a.push("--allow-loopback-in-peer-connection".into());
    }
    if f.watch_screen {
        a.push("--remote-debugging-port=0".into());
    }
    a.extend(f.browser_args.split_whitespace().map(str::to_string));
    a.push(page.to_string());
    a
}

/// Gives a Windows browser started from WSL a folder it can read.
fn windows_path(browser: &str, dir: &Path) -> String {
    if cfg!(target_os = "linux")
        && browser.to_ascii_lowercase().ends_with(".exe")
        && let Ok(out) = std::process::Command::new("wslpath").arg("-w").arg(dir).output()
        && out.status.success()
    {
        return String::from_utf8_lossy(&out.stdout).trim().to_string();
    }
    dir.to_string_lossy().into_owned()
}

/// What the settings would say, with nobody having changed them.
fn control(f: &RigFlags) -> Option<ipc::Control> {
    if f.no_auto_ahead {
        return None;
    }
    Some(ipc::Control { run_ahead: Some(ipc::RUN_AHEAD_AUTO), ..ipc::Control::default() })
}

/// Starts the game, or starts it again after it has gone.
async fn launch(mgr: &Manager, f: &RigFlags) -> Result<Arc<Session>, String> {
    let g = &f.game;
    let (load, runner_args) = g.load();
    let resume = !f.state.is_empty() || Path::new(&g.save).join("auto.state").exists();
    let mut o = Options::default();
    o.control = control(f);
    o.user_id = 1;
    o.item_id = 1;
    o.title = base_name(&g.rom);
    o.console = g.console.clone();
    o.core = g.core.clone();
    o.rom = g.rom.clone();
    o.system_dir = g.system.clone();
    o.save_dir = g.save.clone();
    o.resume = resume;
    o.gpu = g.gpu_core();
    o.runner_args = runner_args;
    o.core_id = g.core_id.clone();
    o.core_options = load.options;
    o.core_assets = load.assets;
    o.load_limit = Some(Duration::from_secs(5 * 60));
    o.stamp = true;
    o.no_auto_save = true;
    let sess = mgr.start(o).await.map_err(|e| e.to_string())?;
    sess.set_auto_save(false);
    Ok(sess)
}

#[derive(Deserialize)]
struct Offer {
    hello: Hello,
    sdp: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Shot {
    png: String,
}

impl Rig {
    /// Starts the game, serves the page and, with a browser named, starts it. `extra` is more for
    /// the page's address.
    pub async fn start(mut flags: RigFlags, extra: &[(&str, &str)]) -> Result<Rig, String> {
        flags.game.check()?;
        let save = PathBuf::from(&flags.game.save);
        std::fs::create_dir_all(&save).map_err(|e| format!("{}: {e}", save.display()))?;
        if flags.game.core == ipc::TEST_CORE && flags.game.rom.is_empty() {
            // The test core draws the same from any file.
            let rom = save.join("test.rom");
            std::fs::write(&rom, b"WITTYPROBE").map_err(|e| format!("{}: {e}", rom.display()))?;
            flags.game.rom = rom.to_string_lossy().into_owned();
        }
        if !flags.state.is_empty() {
            let b = std::fs::read(&flags.state).map_err(|e| format!("{}: {e}", flags.state))?;
            std::fs::write(save.join("auto.state"), b).map_err(|e| e.to_string())?;
        }
        let names: Vec<String> = flags.encoders.split(',').map(str::to_string).collect();
        let hw: Vec<String> = names.iter().filter(|n| n.starts_with("h264_")).cloned().collect();
        let bind = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let im = parse_impairment(&flags.impair)?;
        if !flags.impair.is_empty() && flags.udp_port == 0 {
            // A network in between needs a port the relay can name.
            let l = std::net::UdpSocket::bind(SocketAddr::new(bind, 0)).map_err(|e| e.to_string())?;
            flags.udp_port = l.local_addr().map_err(|e| e.to_string())?.port();
        }
        crate::log::init(tracing::Level::INFO, None);
        let mgr = Manager::new(Config {
            rooms: Some(wittyplay_stream::direct::DirectRooms::new(flags.game.runner.clone())),
            ffmpeg: flags.ffmpeg.clone(),
            hw_encoders: hw.clone(),
            gpu_encoders: hw,
            have_encoder: Arc::new(move |n: &str| names.iter().any(|x| x == n)),
            loopback_only: flags.loopback,
            udp_ports: (flags.udp_port != 0).then_some((flags.udp_port, flags.udp_port)),
            ..Config::default()
        });
        let relay = if flags.udp_port != 0 && !flags.impair.is_empty() {
            Some(UdpRelay::start(bind, flags.udp_port, im).await.map_err(|e| e.to_string())?)
        } else {
            None
        };
        let sess = launch(&mgr, &flags).await?;

        let (results_tx, results_rx) = mpsc::channel(1);
        let (partial_tx, partial_rx) = mpsc::channel(16);
        let shared = Arc::new(Shared {
            sess: Mutex::new(sess),
            relay: relay.clone(),
            udp_port: flags.udp_port,
            results: results_tx,
            partial: partial_tx,
            beat: Mutex::new(Beat::default()),
            shots: flags.shots.clone(),
            label: flags.label.clone(),
        });
        let ln = TcpListener::bind(&flags.listen).await.map_err(|e| format!("{}: {e}", flags.listen))?;
        let at = ln.local_addr().map_err(|e| e.to_string())?;
        tokio::spawn(accept_loop(ln, shared.clone()));
        let mut port = at.port();
        if !flags.impair.is_empty() {
            // The page and the WebSocket modes go over TCP, through the same network.
            let back = if at.ip().is_unspecified() { SocketAddr::new(bind, port) } else { at };
            port = tcprelay::start(bind, back, im).await.map_err(|e| e.to_string())?.port();
        }
        let host = if flags.host.is_empty() { "127.0.0.1".to_string() } else { flags.host.clone() };
        let addr = format!("http://{}/?{}", join_host_port(&host, port), page_query(&flags, extra));
        println!("probe page: {addr}");
        let rig = Rig {
            flags,
            mgr,
            shared,
            relay,
            addr,
            results: tokio::sync::Mutex::new(results_rx),
            partial: tokio::sync::Mutex::new(partial_rx),
            screen: Arc::new(ScreenWatch::default()),
            browser: tokio::sync::Mutex::new(None),
            watch: Mutex::new(None),
            profiles: Mutex::new(Vec::new()),
        };
        if !rig.flags.browser.is_empty()
            && let Err(e) = rig.start_browser().await
        {
            rig.close().await;
            return Err(e);
        }
        Ok(rig)
    }

    /// The game being played.
    pub fn session(&self) -> Arc<Session> {
        self.shared.session()
    }

    /// Starts the game again, after it has gone, for the page to find at the same address.
    pub async fn restart_game(&self) -> Result<(), String> {
        let sess = launch(&self.mgr, &self.flags).await?;
        *self.shared.sess.lock().unwrap_or_else(|e| e.into_inner()) = sess;
        Ok(())
    }

    /// Starts the browser at the page.
    pub async fn start_browser(&self) -> Result<(), String> {
        let f = &self.flags;
        let dir: PathBuf = if f.profile.is_empty() {
            let t = tempfile::Builder::new().prefix("wittyplay-probe-").tempdir().map_err(|e| e.to_string())?;
            let p = t.path().to_path_buf();
            self.profiles.lock().unwrap_or_else(|e| e.into_inner()).push(t);
            p
        } else {
            PathBuf::from(&f.profile)
        };
        if f.watch_screen {
            let _ = std::fs::remove_file(dir.join("DevToolsActivePort"));
        }
        let args = browser_args(f, &windows_path(&f.browser, &dir), &self.addr);
        let child = Command::new(&f.browser)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("starting {}: {e}", f.browser))?;
        *self.browser.lock().await = Some(child);
        if f.watch_screen {
            let screen = self.screen.clone();
            let url = self.addr.clone();
            *self.watch.lock().unwrap_or_else(|e| e.into_inner()) = Some(tokio::spawn(async move { screen.watch(&dir, &url).await }));
        }
        Ok(())
    }

    /// Ends the browser, if there is one.
    pub async fn stop_browser(&self) {
        if let Some(h) = self.watch.lock().unwrap_or_else(|e| e.into_inner()).take() {
            h.abort();
        }
        if let Some(mut c) = self.browser.lock().await.take() {
            let _ = c.kill().await;
        }
    }

    /// Ends everything: the browser, the game, and the browser's temporary folders.
    pub async fn close(&self) {
        self.stop_browser().await;
        self.session().stop().await;
        let profiles: Vec<tempfile::TempDir> = std::mem::take(&mut *self.profiles.lock().unwrap_or_else(|e| e.into_inner()));
        if !profiles.is_empty() {
            // A browser takes a moment to let go of its folder.
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        drop(profiles);
    }

    /// What the page last said, and how long ago a frame was last new.
    pub fn beat_now(&self) -> (BeatInfo, Duration) {
        let b = self.shared.beat.lock().unwrap_or_else(|e| e.into_inner());
        (b.info.clone(), b.at.map_or(Duration::MAX, |t| t.elapsed()))
    }
}

async fn accept_loop(ln: TcpListener, shared: Arc<Shared>) {
    while let Ok((s, _)) = ln.accept().await {
        tokio::spawn(serve(shared.clone(), s));
    }
}

/// Answers one connection: a WebSocket for the stream, or one request.
async fn serve(shared: Arc<Shared>, mut s: TcpStream) {
    let Ok(Ok(head)) = tokio::time::timeout(Duration::from_secs(10), http::peek_head(&s)).await else { return };
    if head.method == "GET" && head.path == "/stream" && head.is_upgrade() {
        let Ok(ws) = tokio_tungstenite::accept_async(s).await else { return };
        shared.session().serve_stream(PageSocket(ws), false, None, 0).await;
        return;
    }
    let Ok(Ok(req)) = tokio::time::timeout(Duration::from_secs(60), http::read_request(&mut s)).await else { return };
    let (status, kind, body) = answer(&shared, &req.head, &req.body).await;
    let _ = http::respond(&mut s, status, kind, &body).await;
}

type Answer = (u16, &'static str, Vec<u8>);

fn plain(status: u16, text: &str) -> Answer {
    (status, "text/plain; charset=utf-8", text.as_bytes().to_vec())
}

/// What the page's server says to one request.
async fn answer(shared: &Shared, head: &Head, body: &[u8]) -> Answer {
    match head.path.as_str() {
        "/" | "/index.html" => (200, "text/html; charset=utf-8", INDEX.as_bytes().to_vec()),
        "/probe.js" => (200, "text/javascript", PROBE_JS.as_bytes().to_vec()),
        "/stream" if head.method == "POST" => connect(shared, body).await,
        "/results" => {
            let _ = shared.results.try_send(body[..body.len().min(1 << 20)].to_vec());
            plain(204, "")
        }
        "/partial" => {
            let _ = shared.partial.try_send(body[..body.len().min(1 << 20)].to_vec());
            plain(204, "")
        }
        "/beat" => {
            if let Ok(b) = serde_json::from_slice::<BeatInfo>(&body[..body.len().min(1 << 16)]) {
                let mut st = shared.beat.lock().unwrap_or_else(|e| e.into_inner());
                if b.frames != st.info.frames {
                    st.at = Some(Instant::now());
                }
                st.info = b;
            }
            plain(204, "")
        }
        "/shot" => {
            save_shot(shared, body);
            plain(204, "")
        }
        _ => plain(404, "not found"),
    }
}

/// Answers a WebRTC offer: the hello and the offer in, the stream's description and the answer out.
async fn connect(shared: &Shared, body: &[u8]) -> Answer {
    if body.len() > MAX_OFFER_SIZE + 8192 {
        return plain(400, "the offer is too large");
    }
    let offer: Offer = match serde_json::from_slice(body) {
        Ok(o) => o,
        Err(e) => return plain(400, &e.to_string()),
    };
    match shared.session().connect(offer.hello, &offer.sdp, false).await {
        Ok(mut got) => {
            if let Some(r) = &shared.relay {
                got.sdp = point_at_relay(&got.sdp, shared.udp_port, r.port());
            }
            match serde_json::to_vec(&got) {
                Ok(b) => (200, "application/json", b),
                Err(e) => plain(500, &e.to_string()),
            }
        }
        Err(e) => plain(500, &e.to_string()),
    }
}

/// Keeps a picture of what the browser shows, and what left the core at about the same moment.
fn save_shot(shared: &Shared, body: &[u8]) {
    if shared.shots.is_empty() || body.len() > MAX_BODY {
        return;
    }
    let Ok(shot) = serde_json::from_slice::<Shot>(body) else { return };
    let Some((_, data)) = shot.png.split_once(',') else { return };
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) else { return };
    let dir = Path::new(&shared.shots);
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(format!("{}-browser.png", shared.label)), bytes);
    // And what left the core at about the same moment, before any encoder.
    let (hdr, raw) = shared.session().raw_frame();
    if !raw.is_empty()
        && let Ok(png) = wittyplay_stream::frames::encode_png(hdr, &raw)
    {
        let _ = std::fs::write(dir.join(format!("{}-core.png", shared.label)), png);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flags::parse;
    use crate::game::GAME_FLAGS;

    fn flags(args: &[&str]) -> RigFlags {
        let a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        RigFlags::from_parsed(&parse("t", &[GAME_FLAGS, RIG_FLAGS], &a).unwrap()).unwrap()
    }

    #[test]
    fn the_page_is_asked_what_to_measure_and_how_to_connect() {
        let f = flags(&["-seconds", "45", "-kind", "ws-jpeg", "-label", "a b"]);
        assert_eq!(page_query(&f, &[]), "kind=ws-jpeg&label=a+b&seconds=45");
        let f = flags(&["-latency", "steady", "-swap", "0.3.4", "-reconnect-every", "20"]);
        assert_eq!(
            page_query(&f, &[("every", "60")]),
            "every=60&kind=webrtc&label=&latency=steady&reconnectEvery=20&seconds=30&swap=0.3.4"
        );
    }

    #[test]
    fn what_a_command_adds_to_the_query_replaces_what_is_there() {
        let f = flags(&["-seconds", "45"]);
        assert!(page_query(&f, &[("seconds", "1")]).contains("seconds=1"));
        assert!(!page_query(&f, &[("seconds", "1")]).contains("seconds=45"));
    }

    #[test]
    fn a_browser_is_started_headless_with_a_profile_of_its_own_and_the_page_last() {
        let f = flags(&["-loopback", "-watch-screen", "-browser-args", "--mute-audio  --foo=bar"]);
        let a = browser_args(&f, "/tmp/p", "http://127.0.0.1:1/");
        assert_eq!(a[0], "--headless=new");
        assert_eq!(a[1], "--user-data-dir=/tmp/p");
        assert!(a.contains(&"--autoplay-policy=no-user-gesture-required".to_string()));
        assert!(a.contains(&"--allow-loopback-in-peer-connection".to_string()));
        assert!(a.contains(&"--remote-debugging-port=0".to_string()));
        assert_eq!(&a[a.len() - 3..], ["--mute-audio", "--foo=bar", "http://127.0.0.1:1/"]);
        let bare = browser_args(&flags(&[]), "/p", "u");
        assert!(!bare.iter().any(|x| x.contains("loopback") || x.contains("remote-debugging")));
    }

    #[test]
    fn a_host_and_port_are_joined_with_brackets_for_a_v6_address() {
        assert_eq!(join_host_port("127.0.0.1", 80), "127.0.0.1:80");
        assert_eq!(join_host_port("fe80::1", 80), "[fe80::1]:80");
        assert_eq!(join_host_port("[::1]", 80), "[::1]:80");
        assert_eq!(join_host_port("pc.local", 5), "pc.local:5");
    }

    #[test]
    fn a_udp_port_out_of_range_is_refused() {
        let a: Vec<String> = ["-udp-port", "70000"].iter().map(|s| s.to_string()).collect();
        let p = parse("t", &[GAME_FLAGS, RIG_FLAGS], &a).unwrap();
        assert!(RigFlags::from_parsed(&p).unwrap_err().contains("-udp-port"));
    }

    #[test]
    fn the_page_and_its_script_are_built_in() {
        assert!(INDEX.contains("<script src=\"probe.js\">"));
        assert!(PROBE_JS.contains("/stream") && PROBE_JS.contains("/beat"));
    }

    #[test]
    fn what_the_page_says_each_second_reads_with_gaps_and_nulls() {
        let b: BeatInfo =
            serde_json::from_str(r#"{"frames": 120, "seq": 119, "forced": 1, "dropWhy": {"ice": 1}, "reconnects": null}"#).unwrap();
        assert_eq!((b.frames, b.reconnects), (120, 0));
        let none: BeatInfo = serde_json::from_str("{}").unwrap();
        assert_eq!(none.frames, 0);
    }
}
