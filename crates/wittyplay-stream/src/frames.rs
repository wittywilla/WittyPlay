// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! What FFmpeg is told and what it says back: the command lines for each encoder, and readers for
//! the three containers its output comes in (FLV, IVF and Ogg), which give frames with exact
//! boundaries so a finished frame never waits. Also the pictures made here without FFmpeg: JPEG for
//! the last-resort stream, PNG for thumbnails.

use std::io;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use wittyplay_engine as engine;
use wittyplay_ipc as ipc;

/// Au is one encoded frame in Annex B form (H.264) or as a VP8 frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Au {
    /// The frame.
    pub data: Vec<u8>,
    /// A keyframe.
    pub key: bool,
    /// From the first frame the encoder was given.
    pub pts: Duration,
}

/// The pixel format name FFmpeg calls a runner's frame format.
pub fn pix_fmt(format: i32) -> &'static str {
    match format {
        engine::FORMAT_XRGB8888 => "bgr0",
        engine::FORMAT_NV12 => "nv12",
        engine::FORMAT_RGB565 => "rgb565le",
        _ => "rgb555le",
    }
}

/// The bitrate for a quality setting, by how many pixels are being sent, in bits a second.
pub fn bitrate(quality: &str, w: i32, h: i32) -> i64 {
    let px = i64::from(w) * i64::from(h);
    let kbps = match quality {
        "low" => 400 + px / 500,
        "high" => 5000 + px / 40,
        // Small, sharp-edged pictures need more for their size than a film does. A network that
        // can't carry this says so within a couple of seconds, and it comes down.
        _ => 3000 + px / 80,
    };
    kbps * 1000
}

/// How many processors this machine has.
pub fn num_cpu() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// Doubles small frames with nearest-neighbour: it keeps pixel art sharp through 4:2:0 chroma. A
/// machine with little to spare sends them as they are, unless a hardware encoder is doing the work.
pub fn scale_for(w: i32, hardware: bool) -> i32 {
    if w > 400 {
        return 1;
    }
    if !hardware && num_cpu() < 4 {
        return 1;
    }
    2
}

/// Says whether an encoder is a hardware one.
pub fn is_hardware(name: &str) -> bool {
    name.starts_with("h264_")
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

/// What an encoder is given: its settings, the arguments before the input, and the filter that
/// uploads frames to the card.
pub struct EncoderArgs {
    /// After `-c:v`.
    pub args: Vec<String>,
    /// Before `-i`.
    pub input_args: Vec<String>,
    /// A filter to add at the end, or "".
    pub upload: String,
}

/// The low-latency settings for each encoder: no B-frames, no lookahead, its fastest preset, and a
/// keyframe every second so a lost packet heals quickly. What a frame may use up is held to a
/// quarter of a second's worth: left alone, encoders allow a keyframe a second's worth of bits or
/// more, which is a burst that a slow network drops, and then the browser asks for another one, and
/// so on for good. Much less than this and a keyframe of pixel art turns to blocks.
pub fn encoder_args(name: &str, bps: i64, gop: i64) -> EncoderArgs {
    let b = bps.to_string();
    let g = gop.to_string();
    let half = (bps / 2).to_string();
    let vbv = (bps / 4).to_string();
    let mut input_args = Vec::new();
    let mut upload = String::new();
    let mut args = match name {
        // -delay 0: left alone, NVENC keeps several finished frames in a queue.
        "h264_nvenc" => s(&[
            "-preset",
            "p1",
            "-tune",
            "ull",
            "-zerolatency",
            "1",
            "-delay",
            "0",
            "-rc",
            "cbr",
            "-b:v",
            &b,
            "-maxrate",
            &b,
            "-bufsize",
            &vbv,
            "-bf",
            "0",
            "-profile:v",
            "baseline",
        ]),
        "h264_qsv" => s(&[
            "-preset",
            "veryfast",
            "-async_depth",
            "1",
            "-look_ahead",
            "0",
            "-b:v",
            &b,
            "-maxrate",
            &b,
            "-bufsize",
            &vbv,
            "-bf",
            "0",
            "-profile:v",
            "baseline",
        ]),
        "h264_amf" => s(&[
            "-usage",
            "ultralowlatency",
            "-quality",
            "speed",
            "-rc",
            "cbr",
            "-b:v",
            &b,
            "-maxrate",
            &b,
            "-bufsize",
            &vbv,
            "-bf",
            "0",
            "-profile:v",
            "constrained_baseline",
        ]),
        "h264_vaapi" => {
            input_args = s(&["-vaapi_device", "/dev/dri/renderD128"]);
            upload = "hwupload".to_string();
            s(&["-rc_mode", "CBR", "-b:v", &b, "-maxrate", &b, "-bufsize", &vbv, "-bf", "0", "-profile:v", "constrained_baseline"])
        }
        "h264_videotoolbox" => {
            s(&["-realtime", "1", "-prio_speed", "1", "-b:v", &b, "-bf", "0", "-profile:v", "baseline", "-allow_sw", "1", "-flags", "+low_delay"])
        }
        // Sliced threads, a few at most: frame threads hold back a frame per thread, which came to a
        // quarter of a second on a machine with many cores.
        "libx264" => {
            let threads = num_cpu().min(4).to_string();
            let x = format!("scenecut=0:rc-lookahead=0:sync-lookahead=0:sliced-threads=1:threads={threads}");
            s(&[
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-profile:v",
                "baseline",
                "-b:v",
                &b,
                "-maxrate",
                &b,
                "-bufsize",
                &vbv,
                "-x264-params",
                &x,
            ])
        }
        "libopenh264" => s(&["-b:v", &b, "-profile:v", "constrained_baseline", "-rc_mode", "bitrate"]),
        "libvpx" => s(&[
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-lag-in-frames",
            "0",
            "-error-resilient",
            "1",
            "-b:v",
            &b,
            "-maxrate",
            &b,
            "-minrate",
            &half,
            "-bufsize",
            &vbv,
            "-threads",
            "2",
        ]),
        _ => Vec::new(),
    };
    args.extend(s(&["-g", &g, "-keyint_min", &g]));
    EncoderArgs { args, input_args, upload }
}

/// The filter for a frame the graphics card already turned into NV12, BT.709, limited range: nothing
/// at all where the encoder takes NV12 and nothing needs scaling, which is the point. Where it's
/// scaled, it stays BT.709; VP8 has only BT.601, so for it the matrix changes.
pub fn nv12_filter(name: &str, codec: &str, scale: i32) -> String {
    let out = if name == "libopenh264" || codec == "vp8" { "yuv420p" } else { "nv12" };
    let matrix = if codec == "vp8" { "bt601" } else { "bt709" };
    if scale == 1 && out == "nv12" && matrix == "bt709" {
        return "null".to_string();
    }
    format!(
        "scale=trunc(iw*{scale}/2)*2:trunc(ih*{scale}/2)*2:flags=neighbor:in_color_matrix=bt709:in_range=tv:out_color_matrix={matrix}:out_range=tv,format={out}"
    )
}

/// The pixel format the encoder takes.
pub fn encoder_pix_fmt(name: &str) -> &'static str {
    if name == "h264_vaapi" || name == "h264_qsv" { "nv12" } else { "yuv420p" }
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

/// Reads FLV tags: frames with exact boundaries, so a finished frame never waits. Calls `emit` with
/// each as Annex B, a keyframe with its parameter sets in front.
pub async fn read_flv<R: AsyncRead + Unpin>(r: &mut R, mut emit: impl FnMut(Au)) -> io::Result<()> {
    let mut head = [0u8; 13]; // the file header and the first "previous tag size"
    r.read_exact(&mut head).await?;
    let mut sps: Vec<Vec<u8>> = Vec::new();
    let mut pps: Vec<Vec<u8>> = Vec::new();
    let mut len_size = 4usize;
    let mut tag = [0u8; 11];
    let mut buf: Vec<u8> = Vec::new();
    loop {
        r.read_exact(&mut tag).await?;
        let n = (tag[1] as usize) << 16 | (tag[2] as usize) << 8 | tag[3] as usize;
        buf.resize(n + 4, 0);
        r.read_exact(&mut buf).await?;
        if tag[0] != 9 || n < 5 || buf[0] & 0x0f != 7 {
            continue; // not AVC video
        }
        let mut d = &buf[5..n];
        match buf[1] {
            0 => (sps, pps, len_size) = parse_avcc(d),
            1 => {
                let key = buf[0] >> 4 == 1;
                let mut out: Vec<u8> = Vec::with_capacity(d.len() + 128);
                if key {
                    for set in [&sps, &pps] {
                        for nal in set {
                            out.extend_from_slice(&[0, 0, 0, 1]);
                            out.extend_from_slice(nal);
                        }
                    }
                }
                while d.len() >= len_size {
                    let mut l = 0usize;
                    for &b in &d[..len_size] {
                        l = l << 8 | b as usize;
                    }
                    d = &d[len_size..];
                    if l > d.len() {
                        return Err(bad("flv: a NAL unit runs past its frame"));
                    }
                    out.extend_from_slice(&[0, 0, 0, 1]);
                    out.extend_from_slice(&d[..l]);
                    d = &d[l..];
                }
                // The tag's time is in milliseconds, with the composition offset beside it.
                let ms = (tag[4] as i64) << 16 | (tag[5] as i64) << 8 | tag[6] as i64 | (tag[7] as i64) << 24;
                let cts = (((buf[2] as u32) << 24 | (buf[3] as u32) << 16 | (buf[4] as u32) << 8) as i32 >> 8) as i64;
                let pts = (ms + cts).max(0) as u64;
                emit(Au { data: out, key, pts: Duration::from_millis(pts) });
            }
            _ => {}
        }
    }
}

/// Reads an AVCDecoderConfigurationRecord: the stream's parameter sets.
pub fn parse_avcc(d: &[u8]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>, usize) {
    let mut sps = Vec::new();
    let mut pps = Vec::new();
    if d.len() < 6 {
        return (sps, pps, 4);
    }
    let len_size = (d[4] & 3) as usize + 1;
    let mut n = (d[5] & 0x1f) as usize;
    let mut d = &d[6..];
    fn read(count: usize, d: &mut &[u8], into: &mut Vec<Vec<u8>>) -> bool {
        for _ in 0..count {
            if d.len() < 2 {
                return false;
            }
            let l = u16::from_be_bytes([d[0], d[1]]) as usize;
            if d.len() < 2 + l {
                return false;
            }
            into.push(d[2..2 + l].to_vec());
            *d = &d[2 + l..];
        }
        true
    }
    if !read(n, &mut d, &mut sps) || d.is_empty() {
        return (sps, pps, len_size);
    }
    n = d[0] as usize;
    d = &d[1..];
    read(n, &mut d, &mut pps);
    (sps, pps, len_size)
}

/// Reads an IVF stream: VP8 frames.
pub async fn read_ivf<R: AsyncRead + Unpin>(r: &mut R, mut emit: impl FnMut(Au)) -> io::Result<()> {
    let mut head = [0u8; 32];
    r.read_exact(&mut head).await?;
    let rate = u32::from_le_bytes(head[16..20].try_into().expect("4"));
    let scale = u32::from_le_bytes(head[20..24].try_into().expect("4"));
    let mut fh = [0u8; 12];
    loop {
        r.read_exact(&mut fh).await?;
        let n = u32::from_le_bytes(fh[..4].try_into().expect("4"));
        if n > 64 << 20 {
            return Err(bad("ivf: frame too large"));
        }
        let mut b = vec![0u8; n as usize];
        r.read_exact(&mut b).await?;
        if n > 0 {
            let mut pts = Duration::ZERO;
            if rate > 0 {
                let t = u64::from_le_bytes(fh[4..12].try_into().expect("8")) as f64;
                pts = Duration::from_secs_f64(t * f64::from(scale) / f64::from(rate));
            }
            let key = b[0] & 1 == 0;
            emit(Au { data: b, key, pts });
        }
    }
}

/// Reads an Ogg stream and calls `emit` with each Opus packet, skipping the two header packets.
pub async fn read_ogg<R: AsyncRead + Unpin>(r: &mut R, mut emit: impl FnMut(Vec<u8>)) -> io::Result<()> {
    let mut hdr = [0u8; 27];
    let mut packet: Vec<u8> = Vec::new();
    let mut seen = 0;
    loop {
        r.read_exact(&mut hdr).await?;
        if &hdr[..4] != b"OggS" {
            return Err(bad("ogg: lost sync"));
        }
        let mut lacing = [0u8; 255];
        let segs = &mut lacing[..hdr[26] as usize];
        r.read_exact(segs).await?;
        for &l in segs.iter() {
            let start = packet.len();
            packet.resize(start + l as usize, 0);
            r.read_exact(&mut packet[start..]).await?;
            if l < 255 {
                if seen >= 2 {
                    emit(std::mem::take(&mut packet));
                }
                seen += 1;
                packet.clear();
            }
        }
    }
}

/// Converts a raw frame to RGBA. The header and size have already been checked.
pub fn to_rgba(hdr: ipc::VideoHeader, data: &[u8]) -> Vec<u8> {
    let (w, h) = (hdr.width.max(0) as usize, hdr.height.max(0) as usize);
    let mut p = vec![0u8; w * h * 4];
    match hdr.format {
        engine::FORMAT_NV12 => nv12_to_rgba(&mut p, data, w, h),
        engine::FORMAT_XRGB8888 => {
            for (px, src) in p.as_chunks_mut::<4>().0.iter_mut().zip(data.as_chunks::<4>().0) {
                px.copy_from_slice(&[src[2], src[1], src[0], 0xff]);
            }
        }
        engine::FORMAT_RGB565 => {
            for (px, src) in p.as_chunks_mut::<4>().0.iter_mut().zip(data.as_chunks::<2>().0) {
                let v = u16::from(src[0]) | u16::from(src[1]) << 8;
                let (r, g, b) = ((v >> 11) as u8, ((v >> 5) as u8) & 0x3f, (v as u8) & 0x1f);
                px.copy_from_slice(&[r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2, 0xff]);
            }
        }
        _ => {
            for (px, src) in p.as_chunks_mut::<4>().0.iter_mut().zip(data.as_chunks::<2>().0) {
                let v = u16::from(src[0]) | u16::from(src[1]) << 8;
                let (r, g, b) = (((v >> 10) as u8) & 0x1f, ((v >> 5) as u8) & 0x1f, (v as u8) & 0x1f);
                px.copy_from_slice(&[r << 3 | r >> 2, g << 3 | g >> 2, b << 3 | b >> 2, 0xff]);
            }
        }
    }
    p
}

/// Converts a frame from NV12, BT.709, limited range. It's for pictures (the JPEG stream some
/// viewers fall back on, thumbnails), not every frame of a stream.
fn nv12_to_rgba(p: &mut [u8], data: &[u8], w: usize, h: usize) {
    if data.len() < engine::frame_size(engine::FORMAT_NV12, w, h) || p.len() < w * h * 4 {
        return;
    }
    let uv = &data[w * h..];
    let clamp = |v: f64| -> u8 {
        if v < 0.0 {
            0
        } else if v > 255.0 {
            255
        } else {
            (v + 0.5) as u8
        }
    };
    for y in 0..h {
        for x in 0..w {
            let yy = (f64::from(data[y * w + x]) - 16.0) * 255.0 / 219.0;
            let c = &uv[(y / 2) * w + (x / 2) * 2..];
            let u = (f64::from(c[0]) - 128.0) * 255.0 / 224.0;
            let v = (f64::from(c[1]) - 128.0) * 255.0 / 224.0;
            let i = (y * w + x) * 4;
            p[i] = clamp(yy + 1.5748 * v);
            p[i + 1] = clamp(yy - 0.1873 * u - 0.4681 * v);
            p[i + 2] = clamp(yy + 1.8556 * u);
            p[i + 3] = 0xff;
        }
    }
}

/// Encodes RGBA pixels as a JPEG of quality 75, for the last-resort stream.
pub fn encode_jpeg(rgba: &[u8], w: i32, h: i32) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(rgba.len() / 8);
    let enc = jpeg_encoder::Encoder::new(&mut out, 75);
    enc.encode(rgba, u16::try_from(w).ok()?, u16::try_from(h).ok()?, jpeg_encoder::ColorType::Rgba).ok()?;
    Some(out)
}

/// Encodes a raw frame as a PNG, as thumbnails and screenshots are.
pub fn encode_png(hdr: ipc::VideoHeader, data: &[u8]) -> io::Result<Vec<u8>> {
    let rgba = to_rgba(hdr, data);
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, hdr.width.max(1) as u32, hdr.height.max(1) as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(io::Error::other)?;
        w.write_image_data(&rgba).map_err(io::Error::other)?;
    }
    Ok(out)
}

/// FrameRGBA turns a raw frame into a picture (RGBA bytes), for tools that save or compare them.
pub fn frame_rgba(hdr: ipc::VideoHeader, data: &[u8]) -> Vec<u8> {
    to_rgba(hdr, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flv_tag(typ: u8, data: &[u8]) -> Vec<u8> {
        let mut out = vec![typ, (data.len() >> 16) as u8, (data.len() >> 8) as u8, data.len() as u8, 0, 0, 0, 0, 0, 0, 0];
        out.extend_from_slice(data);
        let n = out.len() as u32;
        out.extend_from_slice(&n.to_be_bytes());
        out
    }

    #[tokio::test]
    async fn read_flv_gives_annex_b() {
        let mut s: Vec<u8> = vec![0; 13];
        s.extend(flv_tag(18, b"metadata"));
        let avcc = [1, 0x42, 0xe0, 0x1f, 0xff, 0xe1, 0, 2, 0x67, 0xaa, 1, 0, 2, 0x68, 0xbb];
        s.extend(flv_tag(9, &[&[0x17, 0, 0, 0, 0][..], &avcc].concat()));
        s.extend(flv_tag(9, &[0x17, 1, 0, 0, 0, 0, 0, 0, 2, 0x65, 0xcc]));
        s.extend(flv_tag(9, &[0x27, 1, 0, 0, 0, 0, 0, 0, 1, 0x41]));
        let mut got = Vec::new();
        let _ = read_flv(&mut &s[..], |a| got.push(a)).await;
        assert_eq!(got.len(), 2, "got {} frames", got.len());
        let want = [0, 0, 0, 1, 0x67, 0xaa, 0, 0, 0, 1, 0x68, 0xbb, 0, 0, 0, 1, 0x65, 0xcc];
        assert!(got[0].key && got[0].data == want, "keyframe {:x?}", got[0].data);
        assert!(!got[1].key && got[1].data == [0, 0, 0, 1, 0x41], "delta {:x?}", got[1].data);
    }

    #[tokio::test]
    async fn read_flv_rejects_lies() {
        let mut s: Vec<u8> = vec![0; 13];
        s.extend(flv_tag(9, &[0x27, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0x41]));
        let r = read_flv(&mut &s[..], |_| panic!("no frame should come out")).await;
        assert!(r.is_err(), "a NAL length past the frame should be an error");
        assert!(r.unwrap_err().to_string().contains("runs past"));
    }

    fn ogg_page(segments: &[&[u8]]) -> Vec<u8> {
        let mut out = b"OggS".to_vec();
        out.extend(std::iter::repeat_n(0, 22));
        out.push(segments.len() as u8);
        for s in segments {
            out.push(s.len() as u8);
        }
        for s in segments {
            out.extend_from_slice(s);
        }
        out
    }

    #[tokio::test]
    async fn read_ogg_skips_the_headers() {
        let mut s = Vec::new();
        s.extend(ogg_page(&[b"OpusHead"]));
        s.extend(ogg_page(&[b"OpusTags"]));
        s.extend(ogg_page(&[b"one", b"two"]));
        let mut got = Vec::new();
        let _ = read_ogg(&mut &s[..], |p| got.push(String::from_utf8(p).unwrap())).await;
        assert_eq!(got, vec!["one", "two"]);
    }

    #[test]
    fn nv12_filter_is_null_only_where_nothing_needs_doing() {
        assert_eq!(nv12_filter("h264_nvenc", "h264", 1), "null", "NVENC at its own size needs nothing done");
        assert_eq!(nv12_filter("libx264", "h264", 1), "null", "libx264 takes NV12 too");
        assert_ne!(nv12_filter("libvpx", "vp8", 1), "null", "VP8 needs BT.601 and yuv420p");
        assert_ne!(nv12_filter("h264_nvenc", "h264", 2), "null", "a doubled frame needs scaling");
    }

    /// NV12 from the graphics card comes back to the colours it was made from, for pictures.
    #[test]
    fn nv12_to_rgba_comes_back_to_the_colours() {
        // Red above, blue below, as the shader makes them (BT.709, limited range).
        let data = [63u8, 63, 63, 63, 32, 32, 32, 32, 102, 240, 102, 240];
        let img = to_rgba(ipc::VideoHeader { width: 4, height: 2, format: engine::FORMAT_NV12 }, &data);
        let (r, g, b) = (img[0], img[1], img[2]);
        assert!(r >= 200 && g <= 60 && b <= 60, "top = {r},{g},{b}, want red");
    }

    #[test]
    fn bitrate_and_scale() {
        assert_eq!(bitrate("", 512, 480), (3000 + 512 * 480 / 80) * 1000);
        assert_eq!(bitrate("low", 100, 100), (400 + 20) * 1000);
        assert_eq!(bitrate("high", 1000, 1000), (5000 + 25000) * 1000);
        assert_eq!(scale_for(1000, true), 1);
        assert_eq!(scale_for(256, true), 2);
    }
}
