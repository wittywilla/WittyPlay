// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The video and sound encoders: FFmpeg child processes fed raw frames, read as FLV (H.264), IVF
//! (VP8) and Ogg (Opus); and the JPEG last resort, made here.

use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;
use tokio::sync::{Notify, mpsc};
use wittyplay_engine as engine;
use wittyplay_ipc as ipc;

use crate::frames::{
    self, Au, bitrate, encoder_args, encoder_pix_fmt, is_hardware, nv12_filter, pix_fmt, read_flv, read_ivf, read_ogg, scale_for,
};
use crate::session::{Session, ViewState};
use crate::timing::{FrameTrace, TraceRing, frame_index};
use crate::unix_nanos;

/// How long an encoder can sit on a frame before it's thought to have stopped.
pub(crate) const ENCODER_STALL: Duration = Duration::from_secs(3);
/// How long the first frame may take: a graphics card's encoder can take a while.
pub(crate) const ENCODER_START: Duration = Duration::from_secs(30);
/// How long a running game can go without a frame before the last one is sent again, as a paused
/// game's is.
pub(crate) const QUIET_REPEAT: Duration = Duration::from_millis(500);
/// How often it's sent then.
pub(crate) const SLOW_REPEAT: Duration = Duration::from_millis(250);
/// How many times running an encoder may stop without lasting [`ENCODER_TRUSTED`].
pub(crate) const ENCODER_LIVES: u32 = 3;
/// How long an encoder has to have run to be forgiven what it did before.
pub(crate) const ENCODER_TRUSTED: Duration = Duration::from_secs(60);

/// Keeps the end of an error stream for the log.
#[derive(Debug)]
pub struct TailWriter {
    max: usize,
    b: Mutex<Vec<u8>>,
}

impl TailWriter {
    /// Keeps at most `max` bytes.
    pub fn new(max: usize) -> TailWriter {
        TailWriter { max, b: Mutex::new(Vec::new()) }
    }

    /// Adds what was said; the end is what's kept.
    pub fn write(&self, p: &[u8]) {
        let mut b = self.b.lock().unwrap_or_else(|e| e.into_inner());
        b.extend_from_slice(p);
        if b.len() > self.max {
            let cut = b.len() - self.max;
            b.drain(..cut);
        }
    }

    /// What's kept, as text.
    pub fn string(&self) -> String {
        String::from_utf8_lossy(&self.b.lock().unwrap_or_else(|e| e.into_inner())).into_owned()
    }
}

/// How many frames an encoder keeps before it gives the first of them back. Apple's gives nothing
/// for the newest four until more come (nine without its low-delay mode), so one that's fed one at a time never says another word.
fn held_back(name: &str) -> usize {
    if name.ends_with("_videotoolbox") { 4 } else { 0 }
}

/// One FFmpeg process turning raw frames into encoded ones.
pub(crate) struct VideoEncoder {
    pub name: String,
    pub codec: String,
    pub hdr: ipc::VideoHeader,
    pid: u32,
    /// Where frames go; closing it ends the encoder's input.
    tx: Mutex<Option<mpsc::Sender<Arc<Vec<u8>>>>>,
    /// The first frame is out.
    pub got: AtomicBool,
    /// The frames that have gone in and not come out.
    pub inside: TraceRing,
    /// Stop was called, so ending without a frame is no failure.
    pub asked: AtomicBool,
    pub started: Instant,
    /// It stopped answering and has been told to go.
    pub killed: AtomicBool,
    /// When a frame last came out, in Unix nanoseconds.
    pub last_out: AtomicI64,
    /// The newest picture given to it; only the video loop touches this.
    pub fed_gen: AtomicU64,
    /// It was started to take over from another.
    pub replacing: AtomicBool,
    kill: Notify,
    rt: tokio::runtime::Handle,
}

impl VideoEncoder {
    /// An encoder with no process behind it, for tests of what a session does when one is lost.
    #[cfg(test)]
    pub(crate) fn bare(name: &str, codec: &str) -> Arc<VideoEncoder> {
        Arc::new(VideoEncoder {
            name: name.to_string(),
            codec: codec.to_string(),
            hdr: ipc::VideoHeader::default(),
            pid: 0,
            tx: Mutex::new(None),
            got: AtomicBool::new(false),
            inside: TraceRing::default(),
            asked: AtomicBool::new(false),
            started: Instant::now(),
            killed: AtomicBool::new(false),
            last_out: AtomicI64::new(0),
            fed_gen: AtomicU64::new(0),
            replacing: AtomicBool::new(false),
            kill: Notify::new(),
            rt: tokio::runtime::Handle::current(),
        })
    }

    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    /// Whether a frame has come out of it yet.
    pub(crate) fn begun(&self) -> bool {
        self.got.load(Ordering::Acquire)
    }

    /// Says whether it can take a frame now. FFmpeg has queues of its own between its threads,
    /// which hold many frames if it's given them faster than it can encode, and every one of those
    /// frames is delay. So it holds one at a time. A frame that arrives meanwhile replaces the one
    /// waiting here, and the newest goes in as soon as there's room. FFmpeg reads a few frames
    /// before it starts anything, so until the first comes out it gets what it needs to begin.
    pub(crate) fn room_for_frame(&self) -> bool {
        if self.begun() { self.inside.len() <= held_back(&self.name) } else { self.inside.len() < 16 }
    }

    /// Says the encoder has a frame and has stopped answering.
    pub(crate) fn stalled(&self, now: Instant) -> bool {
        if self.inside.is_empty() {
            return false;
        }
        if self.begun() {
            let last = self.last_out.load(Ordering::Relaxed);
            Duration::from_nanos((unix_nanos() - last).max(0) as u64) > ENCODER_STALL
        } else {
            now.duration_since(self.started) > ENCODER_START
        }
    }

    /// Gives it a frame; one that doesn't fit is dropped.
    pub(crate) fn feed(&self, frame: Arc<Vec<u8>>) {
        if let Some(tx) = self.tx.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.try_send(frame);
        }
    }

    pub(crate) fn kill_now(&self) {
        self.kill.notify_one();
    }

    pub(crate) fn stop(self: &Arc<Self>) {
        self.asked.store(true, Ordering::Release);
        *self.tx.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let e = self.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            e.kill.notify_one();
        });
    }
}

/// Turns PCM into Opus packets for WebRTC.
pub(crate) struct AudioEncoder {
    pid: u32,
    tx: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
    kill: Notify,
    stopped: AtomicBool,
}

impl AudioEncoder {
    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    pub(crate) fn feed(&self, b: Vec<u8>) {
        if let Some(tx) = self.tx.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.try_send(b);
        }
    }
}

/// The JPEG last resort, encoded here: no FFmpeg needed.
pub(crate) struct JpegEncoder {
    slot: Mutex<(ipc::VideoHeader, Vec<u8>)>,
    wake: Notify,
    quit: AtomicBool,
}

impl JpegEncoder {
    fn new(s: &Arc<Session>) -> Arc<JpegEncoder> {
        let j = Arc::new(JpegEncoder {
            slot: Mutex::new((ipc::VideoHeader::default(), Vec::new())),
            wake: Notify::new(),
            quit: AtomicBool::new(false),
        });
        let (j2, s2) = (j.clone(), s.clone());
        s.rt().spawn(async move {
            loop {
                j2.wake.notified().await;
                if j2.quit.load(Ordering::Acquire) {
                    return;
                }
                let (hdr, data) = {
                    let g = j2.slot.lock().unwrap_or_else(|e| e.into_inner());
                    (g.0, g.1.clone())
                };
                let rgba = tokio::task::spawn_blocking(move || {
                    let rgba = frames::to_rgba(hdr, &data);
                    frames::encode_jpeg(&rgba, hdr.width, hdr.height)
                })
                .await;
                if let Ok(Some(out)) = rgba {
                    s2.deliver_jpeg(&out);
                }
            }
        });
        j
    }

    fn offer(&self, hdr: ipc::VideoHeader, data: &[u8]) {
        {
            let mut g = self.slot.lock().unwrap_or_else(|e| e.into_inner());
            g.0 = hdr;
            g.1.clear();
            g.1.extend_from_slice(data);
        }
        self.wake.notify_one();
    }

    fn stop(&self) {
        self.quit.store(true, Ordering::Release);
        self.wake.notify_one();
    }
}

fn encoder_command(program: &str, args: &[String]) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(crate::machine::encoder_flags());
    }
    cmd
}

impl Session {
    /// The encoders to try for a codec, best first.
    pub(crate) fn chain(&self, codec: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let cfg = &self.cfg;
        let add = |out: &mut Vec<String>, name: &str| {
            let bad = self.m.bad_enc.lock().unwrap_or_else(|e| e.into_inner()).contains(name);
            if !bad && (cfg.have_encoder)(name) {
                out.push(name.to_string());
            }
        };
        if codec == "vp8" {
            add(&mut out, "libvpx");
            return out;
        }
        // A game on the graphics card makes frames too large to encode on the CPU, and its card is
        // already awake, so it uses a hardware encoder whatever the transcoder's setting says.
        if self.opt.gpu {
            for n in &cfg.gpu_encoders {
                add(&mut out, n);
            }
        }
        // Apple's coder keeps four frames before it gives the first back, 70 ms at 60 a second,
        // and a picture the processor draws costs it next to nothing to encode: it goes to libx264 first.
        let slow = |n: &String| n.ends_with("_videotoolbox");
        for n in cfg.hw_encoders.iter().filter(|n| !slow(n)) {
            if !out.contains(n) {
                add(&mut out, n);
            }
        }
        add(&mut out, "libx264");
        for n in cfg.hw_encoders.iter().filter(|n| slow(n)) {
            if !out.contains(n) {
                add(&mut out, n);
            }
        }
        add(&mut out, "libopenh264");
        out
    }

    pub(crate) fn mark_bad_encoder(&self, name: &str) {
        self.m.bad_enc.lock().unwrap_or_else(|e| e.into_inner()).insert(name.to_string());
    }

    fn start_video_encoder(
        &self,
        st: &ViewState,
        codec: &str,
        name: &str,
        hdr: ipc::VideoHeader,
        fps: f64,
    ) -> std::io::Result<Arc<VideoEncoder>> {
        let this = self.me();
        let _g = self.rt().enter();
        let hardware = is_hardware(name);
        let scale = scale_for(hdr.width, hardware);
        let mut bps = (bitrate(&self.opt.quality, hdr.width * scale, hdr.height * scale) as f64 * self.rates.rate()) as i64;
        let cap = self.cap_bps_locked(st);
        if cap > 0 && bps > cap {
            bps = cap; // a limit someone watching chose
        }
        let gop = ((fps + 0.5) as i64).max(10);
        let ea = encoder_args(name, bps, gop);
        // The matrix used to make the frame has to be the one the browser undoes. Left unsaid, a
        // browser assumes BT.709, FFmpeg's scaler uses BT.601, and red comes out orange. VP8 has
        // only the one: BT.601.
        let (matrix, tag) = if codec == "vp8" { ("bt601", "smpte170m") } else { ("bt709", "bt709") };
        let mut vf = format!(
            "scale=trunc(iw*{scale}/2)*2:trunc(ih*{scale}/2)*2:flags=neighbor:out_color_matrix={matrix}:out_range=tv,format={}",
            encoder_pix_fmt(name)
        );
        if hdr.format == engine::FORMAT_NV12 {
            vf = nv12_filter(name, codec, scale);
        }
        if !ea.upload.is_empty() {
            vf.push(',');
            vf.push_str(&ea.upload);
        }
        let mut args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin"].iter().map(|s| s.to_string()).collect();
        args.extend(ea.input_args.iter().cloned());
        for a in ["-fflags", "+nobuffer", "-flags", "+low_delay", "-f", "rawvideo", "-pix_fmt", pix_fmt(hdr.format)] {
            args.push(a.into());
        }
        args.extend([
            "-video_size".into(),
            format!("{}x{}", hdr.width, hdr.height),
            "-framerate".into(),
            format!("{fps:.4}"),
            "-i".into(),
            "pipe:0".into(),
            "-an".into(),
        ]);
        // NVENC would convert colours by itself on the graphics card, but only ever with BT.601,
        // and browsers show unmarked frames as BT.709 and don't all read the mark. So it gets
        // frames that are already right.
        args.extend(["-vf".into(), vf, "-c:v".into(), name.to_string()]);
        args.extend(ea.args.iter().cloned());
        for a in [
            "-colorspace",
            tag,
            "-color_primaries",
            tag,
            "-color_trc",
            tag,
            "-color_range",
            "tv",
            "-fps_mode",
            "passthrough",
            "-flush_packets",
            "1",
        ] {
            args.push(a.into());
        }
        if codec == "vp8" {
            args.extend(["-f".into(), "ivf".into(), "pipe:1".into()]);
        } else {
            args.extend(["-f", "flv", "-flvflags", "no_duration_filesize", "pipe:1"].map(String::from));
        }
        let mut child = encoder_command(&self.cfg.ffmpeg, &args).spawn()?;
        let pid = child.id().unwrap_or(0);
        let (Some(mut stdin), Some(mut stdout), Some(mut err)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return Err(std::io::Error::other("no pipes"));
        };
        let (tx, mut rx) = mpsc::channel::<Arc<Vec<u8>>>(16);
        let e = Arc::new(VideoEncoder {
            name: name.to_string(),
            codec: codec.to_string(),
            hdr,
            pid,
            tx: Mutex::new(Some(tx)),
            got: AtomicBool::new(false),
            inside: TraceRing::default(),
            asked: AtomicBool::new(false),
            started: Instant::now(),
            killed: AtomicBool::new(false),
            last_out: AtomicI64::new(0),
            fed_gen: AtomicU64::new(0),
            replacing: AtomicBool::new(false),
            kill: Notify::new(),
            rt: self.rt(),
        });
        let tail = Arc::new(TailWriter::new(500));
        // What goes into it: one frame at a time, from a task of its own, so that an encoder still
        // starting, which reads nothing, holds up nobody.
        let s = this.clone();
        tokio::spawn(async move {
            while let Some(f) = rx.recv().await {
                if let Err(er) = stdin.write_all(&f).await {
                    tracing::debug!(session = %s.id, "writing to the encoder: {er}");
                    break;
                }
            }
            // Dropping stdin ends its input, and it finishes what it has.
        });
        let t2 = tail.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut buf = [0u8; 1024];
            while let Ok(n) = err.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                t2.write(&buf[..n]);
            }
        });
        let (s, e2) = (this.clone(), e.clone());
        tokio::spawn(async move {
            let e = e2;
            let emit_e = e.clone();
            let emit_s = s.clone();
            let emit_codec = codec_owned(&e.codec);
            let emit = move |au: Au| {
                emit_e.got.store(true, Ordering::Release);
                let now = unix_nanos();
                let tr = emit_e.inside.take(frame_index(au.pts, fps));
                emit_e.last_out.store(now, Ordering::Relaxed);
                if emit_s.sends(&emit_e, au.key) {
                    let mut trace = tr.unwrap_or_default();
                    if tr.is_some() {
                        trace.enc_out = now;
                        emit_s.stats.encoded(Duration::from_nanos((now - trace.enc_in).max(0) as u64));
                    }
                    if au.key {
                        emit_s.last_key.store(now, Ordering::Relaxed);
                    }
                    emit_s.deliver_video(&emit_codec, au, &mut trace);
                }
                emit_s.signal_frame(); // there's room for whatever has been waiting
            };
            let is_vp8 = e.codec == "vp8";
            let result = {
                let mut reader: std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<()>> + Send>> = if is_vp8 {
                    Box::pin(async move { read_ivf(&mut stdout, emit).await })
                } else {
                    Box::pin(async move { read_flv(&mut stdout, emit).await })
                };
                let mut signalled = false;
                loop {
                    tokio::select! {
                        r = &mut reader => break r,
                        _ = e.kill.notified(), if !signalled => {
                            signalled = true;
                            let _ = child.start_kill();
                        }
                    }
                }
            };
            let werr = child.wait().await;
            if !e.begun() {
                if e.asked.load(Ordering::Acquire) {
                    return;
                }
                if e.replacing.load(Ordering::Acquire) {
                    // Two at once may be more than a graphics card allows. That's no fault in the
                    // encoder, and the one in use carries on.
                    tracing::warn!(session = %s.id, encoder = %e.name, err = ?result.err(), stderr = %tail.string(), "a second video encoder couldn't start beside the first; keeping the first");
                    s.replacement_failed(&e);
                } else {
                    // it never produced a frame, and nobody stopped it
                    tracing::warn!(session = %s.id, encoder = %e.name, err = ?result.err(), stderr = %tail.string(), "video encoder failed to start; trying the next");
                    s.mark_bad_encoder(&e.name);
                    s.encoder_died(&e);
                }
            } else if !e.asked.load(Ordering::Acquire) {
                tracing::warn!(session = %s.id, encoder = %e.name, err = ?werr, stderr = %tail.string(), "the video encoder stopped during the game");
                s.encoder_lost(&e);
            }
        });
        Ok(e)
    }

    /// Starts one encoder, for a test.
    #[cfg(test)]
    pub(crate) fn start_video_encoder_for_test(
        &self,
        st: &ViewState,
        codec: &str,
        name: &str,
        hdr: ipc::VideoHeader,
        fps: f64,
    ) -> std::io::Result<Arc<VideoEncoder>> {
        self.start_video_encoder(st, codec, name, hdr, fps)
    }

    /// Feeds the newest frame to whatever needs it. A slow encoder blocks only its own writer: the
    /// frames that arrive in the meantime replace each other, so a queue can never build up and add
    /// delay.
    pub(crate) async fn video_loop(self: Arc<Self>) {
        let mut generation: u64 = 0; // counts pictures to send, so that each goes to each encoder once
        let mut trace = FrameTrace::default();
        let mut repeated: Option<Instant> = None;
        let mut done = self.done.subscribe();
        loop {
            let mut repeat = false;
            // A paused game makes no frames, but encoders hold on to their output until they have
            // seen a few, and a viewer arriving now still needs a picture. So the last frame is
            // repeated, slowly; it compresses to almost nothing. With nobody here nothing is
            // woken for.
            let watched = !self.view().viewers.is_empty();
            if watched {
                tokio::select! {
                    _ = done.wait_for(|v| *v) => return,
                    _ = self.frame_ready.notified() => {}
                    _ = tokio::time::sleep(Duration::from_millis(50)) => {
                        let now = Instant::now();
                        // Loading, a game can go a long time without a frame too, and a viewer's
                        // player takes a picture that has stopped for one that has stuck.
                        let last = self.last_frame.load(Ordering::Relaxed);
                        let quiet = Duration::from_nanos((unix_nanos() - last).max(0) as u64) > QUIET_REPEAT;
                        let (rep, starting) = {
                            let v = self.view();
                            let mut starting = [&v.h264, &v.vp8, &v.h264_next, &v.vp8_next].iter().any(|e| e.as_ref().is_some_and(|e| !e.begun()));
                            for w in &v.viewers {
                                // One to start: a viewer arriving stops the encoder for a keyframe.
                                starting = starting || (w.codec == "h264" && v.h264.is_none()) || (w.codec == "vp8" && v.vp8.is_none());
                            }
                            ((v.paused || quiet) && !v.viewers.is_empty(), starting)
                        };
                        // Every repeat is a whole frame converted and encoded again, and a game can
                        // sit in its menu for an hour. Quickly only while an encoder is starting.
                        if !rep || (!starting && repeated.is_some_and(|r| now.duration_since(r) < SLOW_REPEAT)) {
                            continue;
                        }
                        repeated = Some(now);
                        repeat = true;
                    }
                }
            } else {
                tokio::select! {
                    _ = done.wait_for(|v| *v) => return,
                    _ = self.frame_ready.notified() => {}
                    _ = self.wake_view.notified() => {}
                }
            }
            // A new frame swaps with the old one rather than being copied. A repeat sends what was
            // shown last. Nothing changes a shown frame until the next swap, which only happens
            // here, so it can be read after unlocking.
            let (feed, hdr) = {
                let mut f = self.frames();
                if f.fresh {
                    let fresh = std::mem::take(&mut f.frame);
                    let old = std::mem::replace(&mut f.shown, Arc::new(fresh));
                    f.frame = Arc::try_unwrap(old).unwrap_or_default();
                    f.shown_hdr = f.frame_hdr;
                    f.fresh = false;
                    repeat = true;
                } else if f.dupe {
                    repeat = true;
                }
                f.dupe = false;
                if repeat {
                    generation += 1;
                    trace = f.trace;
                }
                (f.shown.clone(), f.shown_hdr)
            };
            if feed.is_empty() {
                continue;
            }
            let (h264, vp8, jp, h264_next, vp8_next) = {
                let mut v = self.view();
                let (a, b, j) = self.sync_encoders_locked(&mut v, hdr);
                (a, b, j, v.h264_next.clone(), v.vp8_next.clone())
            };
            for e in [h264, vp8, h264_next, vp8_next].into_iter().flatten() {
                if e.fed_gen.load(Ordering::Relaxed) == generation || !e.room_for_frame() {
                    continue;
                }
                e.fed_gen.store(generation, Ordering::Relaxed);
                self.ctl.frame_pend.store(false, Ordering::Relaxed);
                self.ctl.frames_fed.fetch_add(1, Ordering::Relaxed);
                trace.enc_in = unix_nanos();
                e.inside.push(trace);
                e.feed(feed.clone());
            }
            if let Some(j) = jp
                && repeat
            {
                self.ctl.frame_pend.store(false, Ordering::Relaxed);
                self.ctl.frames_fed.fetch_add(1, Ordering::Relaxed);
                j.offer(hdr, &feed);
            }
        }
    }

    /// Ends an encoder that has stopped answering. Everything that happens when one ends by itself
    /// then starts another, and the picture carries on from a keyframe. It's a task of its own
    /// because what's stuck may be the video loop, writing to that encoder. It only ticks while an
    /// encoder runs.
    pub(crate) async fn watch_encoders(self: Arc<Self>) {
        let mut done = self.done.subscribe();
        loop {
            let any = {
                let v = self.view();
                [&v.h264, &v.vp8, &v.h264_next, &v.vp8_next].iter().any(|e| e.is_some())
            };
            if !any {
                tokio::select! {
                    _ = done.wait_for(|v| *v) => return,
                    _ = self.wake_view.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {}
                }
                continue;
            }
            tokio::select! {
                _ = done.wait_for(|v| *v) => return,
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
            let now = Instant::now();
            let encoders: Vec<Arc<VideoEncoder>> = {
                let v = self.view();
                [&v.h264, &v.vp8, &v.h264_next, &v.vp8_next].into_iter().flatten().cloned().collect()
            };
            for e in encoders {
                if e.stalled(now) && !e.killed.swap(true, Ordering::AcqRel) {
                    tracing::warn!(session = %self.id, encoder = %e.name, "the video encoder has stopped answering; starting another");
                    e.kill_now();
                }
            }
        }
    }

    /// Starts what the viewers need and restarts anything whose frame size has changed. Consoles
    /// change resolution now and then; a restart costs a moment, and the decoder picks up the new
    /// size at the next keyframe.
    #[allow(clippy::type_complexity)]
    fn sync_encoders_locked(
        &self,
        st: &mut ViewState,
        hdr: ipc::VideoHeader,
    ) -> (Option<Arc<VideoEncoder>>, Option<Arc<VideoEncoder>>, Option<Arc<JpegEncoder>>) {
        let want = |c: &str| st.viewers.iter().any(|v| v.codec == c);
        let (want_h264, want_vp8, want_jpeg) = (want("h264"), want("vp8"), want("jpeg"));
        for (codec, wanted) in [("h264", want_h264), ("vp8", want_vp8)] {
            let (cur, next) = slots(st, codec);
            if next.as_ref().is_some_and(|n| !wanted || n.hdr != hdr)
                && let Some(n) = next.take()
            {
                n.stop();
            }
            if cur.as_ref().is_some_and(|c| !wanted || c.hdr != hdr)
                && let Some(c) = cur.take()
            {
                c.stop();
            }
            if !wanted || slots(st, codec).0.is_some() {
                continue;
            }
            let fps = st.info.fps;
            let mut started = None;
            for name in self.chain(codec) {
                match self.start_video_encoder(st, codec, &name, hdr, fps) {
                    Ok(e) => {
                        st.enc_name = name.clone();
                        st.video_starts += 1;
                        tracing::info!(session = %self.id, encoder = %name, size = %format!("{}x{}", hdr.width, hdr.height), "encoding video");
                        started = Some(e);
                        break;
                    }
                    Err(er) => {
                        tracing::warn!(session = %self.id, encoder = %name, "starting encoder: {er}");
                        self.mark_bad_encoder(&name);
                    }
                }
            }
            if started.is_none() && st.last_no_enc.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
                st.last_no_enc = Some(Instant::now());
                tracing::warn!(session = %self.id, codec, "no working encoder for this codec");
            }
            *slots(st, codec).0 = started;
        }
        if want_jpeg && st.jpeg.is_none() {
            st.jpeg = Some(JpegEncoder::new(&self.me()));
        } else if !want_jpeg && let Some(j) = st.jpeg.take() {
            j.stop();
        }
        (st.h264.clone(), st.vp8.clone(), st.jpeg.clone())
    }

    /// For one that was working and went away: the next frame starts another. One that keeps doing
    /// that isn't to be trusted, and isn't started again.
    pub(crate) fn encoder_lost(&self, e: &Arc<VideoEncoder>) {
        let lost = {
            let mut st = self.view();
            if e.started.elapsed() > ENCODER_TRUSTED {
                st.enc_lost.insert(e.name.clone(), 0); // it had been fine for a good while
            }
            let n = st.enc_lost.entry(e.name.clone()).or_insert(0);
            *n += 1;
            *n
        };
        if lost >= ENCODER_LIVES {
            tracing::warn!(session = %self.id, encoder = %e.name, "this video encoder keeps stopping; trying the next");
            self.mark_bad_encoder(&e.name);
        }
        self.encoder_died(e);
    }

    /// Clears a failed encoder so the next frame tries the next one.
    fn encoder_died(&self, e: &Arc<VideoEncoder>) {
        let mut st = self.view();
        let (cur, next) = slots(&mut st, &e.codec);
        if next.as_ref().is_some_and(|n| Arc::ptr_eq(n, e)) {
            *next = None;
        }
        if cur.as_ref().is_some_and(|c| Arc::ptr_eq(c, e)) {
            *cur = next.take(); // one already starting carries on in its place
        }
        drop(st);
        self.signal_frame();
    }

    /// Gets a keyframe out soon, at a bitrate that may have changed, without the picture stopping.
    /// FFmpeg's command line can be told neither, so another encoder is started, which begins with a
    /// keyframe, and the one in use carries on until then. Stopping it first left the picture still
    /// for as long as FFmpeg takes to start: a quarter of a second on a quiet machine, seconds on a
    /// busy one. `force` is for a viewer that has just arrived and can show nothing before a
    /// keyframe; otherwise an encoder that has only just begun, with one, is left alone.
    pub(crate) fn replace_encoder_locked(&self, st: &mut ViewState, codec: &str, now: Instant, force: bool) {
        let (cur, next) = slots(st, codec);
        // One that hasn't made a frame yet will begin with a keyframe anyway.
        let Some(c) = cur.clone() else { return };
        if next.is_some() || !c.begun() || (!force && now.duration_since(c.started) < crate::feedback::KEY_MIN_GAP) {
            return;
        }
        let fps = st.info.fps;
        match self.start_video_encoder(st, codec, &c.name, c.hdr, fps) {
            Err(e) => {
                // the one in use carries on, as in replacement_failed
                tracing::warn!(session = %self.id, encoder = %c.name, "starting a second video encoder: {e}");
            }
            Ok(e) => {
                e.replacing.store(true, Ordering::Release);
                st.video_starts += 1;
                *slots(st, codec).1 = Some(e);
                self.signal_frame();
            }
        }
    }

    /// Says whether what `e` makes now goes to viewers. A replacement takes over at its first
    /// keyframe, which is its first frame, and the encoder it replaces stops then.
    fn sends(&self, e: &Arc<VideoEncoder>, key: bool) -> bool {
        let mut st = self.view();
        let (cur, next) = slots(&mut st, &e.codec);
        if cur.as_ref().is_some_and(|c| Arc::ptr_eq(c, e)) {
            return true;
        }
        if !next.as_ref().is_some_and(|n| Arc::ptr_eq(n, e)) || !key {
            return false;
        }
        if let Some(c) = cur.take() {
            c.stop();
        }
        *cur = next.take();
        true
    }

    /// For a replacement that never made a frame. The one in use carries on: its own keyframe,
    /// every second, serves anyone waiting for one. Stopping it to start another could find the
    /// graphics card still busy with the old one, and mark its encoder broken.
    fn replacement_failed(&self, e: &Arc<VideoEncoder>) {
        let mut st = self.view();
        let (_, next) = slots(&mut st, &e.codec);
        if next.as_ref().is_some_and(|n| Arc::ptr_eq(n, e)) {
            *next = None;
        }
    }

    pub(crate) fn stop_encoders_locked(&self, st: &mut ViewState) {
        for codec in ["h264", "vp8"] {
            let (cur, next) = slots(st, codec);
            for e in [cur, next] {
                if let Some(e) = e.take() {
                    e.stop();
                }
            }
        }
        if let Some(j) = st.jpeg.take() {
            j.stop();
        }
        self.stop_opus_locked(st);
    }

    pub(crate) fn start_opus_locked(&self, st: &mut ViewState) {
        if st.opus.is_some() || st.rate <= 0.0 {
            return;
        }
        if !(self.cfg.have_encoder)("libopus") {
            tracing::warn!(session = %self.id, "this FFmpeg has no Opus encoder; WebRTC will have no sound");
            return;
        }
        let this = self.me();
        let _g = self.rt().enter();
        let rate = (self.pcm_rate_locked(st) + 0.5) as i64;
        let args: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-fflags", "+nobuffer", "-f", "s16le", "-ar"]
            .iter()
            .map(|s| s.to_string())
            .chain([rate.to_string()])
            .chain(
                [
                    "-ac",
                    "2",
                    "-i",
                    "pipe:0",
                    "-vn",
                    "-c:a",
                    "libopus",
                    "-ar",
                    "48000",
                    "-b:a",
                    "96k",
                    "-application",
                    "lowdelay",
                    "-frame_duration",
                    "10",
                    "-flush_packets",
                    "1",
                    "-page_duration",
                    "10000",
                    "-f",
                    "ogg",
                    "pipe:1",
                ]
                .iter()
                .map(|s| s.to_string()),
            )
            .collect();
        let mut child = match encoder_command(&self.cfg.ffmpeg, &args).spawn() {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(session = %self.id, "starting the audio encoder: {e}");
                return;
            }
        };
        let (Some(mut stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else { return };
        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(32);
        let me = Arc::new(AudioEncoder {
            pid: child.id().unwrap_or(0),
            tx: Mutex::new(Some(tx)),
            kill: Notify::new(),
            stopped: AtomicBool::new(false),
        });
        self.opus_started.store(unix_nanos(), Ordering::Relaxed);
        st.opus = Some(me.clone());
        tokio::spawn(async move {
            while let Some(b) = rx.recv().await {
                if stdin.write_all(&b).await.is_err() {
                    break;
                }
            }
        });
        let s = this.clone();
        tokio::spawn(async move {
            let s2 = s.clone();
            let mut reader = Box::pin(async move { read_ogg(&mut stdout, |p| s2.deliver_opus(p)).await });
            let mut signalled = false;
            loop {
                tokio::select! {
                    _ = &mut reader => break,
                    _ = me.kill.notified(), if !signalled => { signalled = true; let _ = child.start_kill(); }
                }
            }
            let err = child.wait().await;
            if me.stopped.load(Ordering::Acquire) {
                return;
            }
            tracing::warn!(session = %s.id, err = ?err, "the audio encoder stopped during the game; starting another");
            let mut st = s.view();
            if !st.opus.as_ref().is_some_and(|o| Arc::ptr_eq(o, &me)) {
                return;
            }
            st.opus = None;
            st.opus_lost += 1;
            if st.opus_lost <= ENCODER_LIVES * 2 && s.any_opus_locked(&st) {
                s.start_opus_locked(&mut st);
            }
        });
    }

    pub(crate) fn stop_opus_locked(&self, st: &mut ViewState) {
        if let Some(o) = st.opus.take() {
            o.stopped.store(true, Ordering::Release);
            *o.tx.lock().unwrap_or_else(|e| e.into_inner()) = None;
            o.kill.notify_one();
        }
    }

    /// Hands the game's sound to the encoder and to WebSocket viewers.
    pub(crate) async fn audio_loop(self: Arc<Self>) {
        let Some(mut rx) = self.audio_rx.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        let mut done = self.done.subscribe();
        loop {
            let b = tokio::select! {
                _ = done.wait_for(|v| *v) => return,
                b = rx.recv() => match b { Some(b) => b, None => return },
            };
            let enc = self.view().opus.clone();
            self.deliver_pcm(&b);
            if let Some(e) = enc {
                e.feed(b);
            }
        }
    }

    /// Starts the tasks that run for as long as the game does.
    pub(crate) fn spawn_loops(self: &Arc<Self>) {
        let rt = self.rt();
        rt.spawn(self.clone().audio_loop());
        rt.spawn(self.clone().video_loop());
        rt.spawn(self.clone().watch_encoders());
        rt.spawn(self.clone().opus_sender());
        self.spawn_log_stats();
    }
}

fn codec_owned(c: &str) -> String {
    c.to_string()
}

/// Where a codec's encoder in use, and the one starting to take over, are kept.
fn slots<'a>(st: &'a mut ViewState, codec: &str) -> (&'a mut Option<Arc<VideoEncoder>>, &'a mut Option<Arc<VideoEncoder>>) {
    if codec == "vp8" { (&mut st.vp8, &mut st.vp8_next) } else { (&mut st.h264, &mut st.h264_next) }
}

#[cfg(test)]
mod held_tests {
    use super::*;

    // Apple's coder says nothing about a frame until four more are behind it: fed one at a time it went
    // silent, was taken for stuck and killed, three times over.
    #[tokio::test]
    async fn an_encoder_that_holds_frames_back_is_given_more() {
        for (name, holds) in [("h264_videotoolbox", 4), ("libx264", 0)] {
            let e = VideoEncoder::bare(name, "h264");
            e.got.store(true, Ordering::Release);
            for _ in 0..holds {
                e.inside.push(Default::default());
                assert!(e.room_for_frame(), "{name}");
            }
            e.inside.push(Default::default());
            assert!(!e.room_for_frame(), "{name}");
        }
    }
}
