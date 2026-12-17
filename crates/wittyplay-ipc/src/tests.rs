use super::*;
use wittyplay_engine::FORMAT_NV12;

fn hdr(w: i32, h: i32, f: i32) -> Vec<u8> {
    VideoHeader { width: w, height: h, format: f }.append(Vec::new())
}
fn cat(mut a: Vec<u8>, n: usize) -> Vec<u8> {
    a.extend(std::iter::repeat_n(0, n));
    a
}

#[test]
fn round_trip() {
    let mut b = Vec::new();
    write(&mut b, MSG_AUDIO, &[&[1, 2], &[3, 4]]).unwrap();
    write(&mut b, MSG_SAVE_RAM, &[&vec![0u8; 2000]]).unwrap();
    let mut r = Reader::new(&b[..]);
    let (typ, p) = r.read_message().unwrap();
    assert_eq!((typ, p), (MSG_AUDIO, &[1u8, 2, 3, 4][..]));
    let (typ, p) = r.read_message().unwrap();
    assert_eq!((typ, p.len()), (MSG_SAVE_RAM, 2000));
}

#[test]
fn wire_format_is_type_then_u32_le_length() {
    let mut b = Vec::new();
    write(&mut b, MSG_DUPE, &[]).unwrap();
    assert_eq!(b, [3, 0, 0, 0, 0]);
    b.clear();
    write(&mut b, MSG_AUDIO, &[&[9, 8, 7]]).unwrap();
    assert_eq!(b, [4, 3, 0, 0, 0, 9, 8, 7]);
}

fn header(typ: u8, n: u32) -> Vec<u8> {
    let mut h = vec![typ, 0, 0, 0, 0];
    h[1..].copy_from_slice(&n.to_le_bytes());
    h
}

/// A runner that has been taken over can claim anything: the reader must refuse before setting any
/// memory aside.
#[test]
fn reader_refuses_lies() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("unknown type", header(200, 1)),
        ("huge audio", header(MSG_AUDIO, MAX_AUDIO as u32 + 1)),
        ("huge video", header(MSG_VIDEO, (MAX_VIDEO_FRAME + VIDEO_HEADER_SIZE) as u32 + 1)),
        ("huge json", header(MSG_READY, MAX_JSON as u32 + 1)),
        ("huge blob", header(MSG_STATE, MAX_BLOB as u32 + 1)),
        ("short body", [header(MSG_AUDIO, 100), vec![1, 2, 3]].concat()),
        ("blob that lies", [header(MSG_STATE, MAX_BLOB as u32), vec![1, 2, 3]].concat()),
    ];
    for (name, input) in cases {
        assert!(Reader::new(&input[..]).read_message().is_err(), "{name}: expected an error");
    }
}

#[test]
fn parse_video_cases() {
    let good = cat(hdr(2, 2, 1), 16);
    let (h, d) = parse_video(&good).unwrap();
    assert_eq!((h.width, d.len()), (2, 16));
    let bad: Vec<(&str, Vec<u8>)> = vec![
        ("short", vec![1, 2]),
        ("wrong size", cat(hdr(2, 2, 1), 15)),
        ("zero", hdr(0, 2, 1)),
        ("too wide", hdr(MAX_DIMENSION as i32 + 1, 1, 2)),
        ("bad format", cat(hdr(1, 1, 9), 2)),
    ];
    for (name, p) in bad {
        assert!(parse_video(&p).is_err(), "{name}: expected an error");
    }
}

#[test]
fn parse_input_cases() {
    let mut p = vec![0u8; INPUT_SIZE];
    p[0] = 2;
    p[1..3].copy_from_slice(&0x0108u16.to_le_bytes());
    p[3..5].copy_from_slice(&0xffffu16.to_le_bytes());
    let i = parse_input(&p).unwrap();
    assert_eq!((i.port, i.buttons, i.lx), (2, 0x0108, -1));
    assert!(parse_input(&p[..5]).is_none(), "a short message must fail");
}

#[test]
fn parse_pointer_cases() {
    let p = [POINTER_MARK, 1, 0x10, 0x27, 0xf0, 0xd8];
    assert_eq!(parse_pointer(&p), Some((10000, -10000, true)));
    let long = [&p[..], &[0u8]].concat();
    for bad in [&[][..], &p[..5], &long[..], &[0, 1, 0, 0, 0, 0][..]] {
        assert!(parse_pointer(bad).is_none(), "{bad:?} should be refused");
    }
}

#[test]
fn input_with_and_without_triggers() {
    let mut short = vec![0u8; INPUT_SIZE];
    short[0] = 2;
    short[1] = 1;
    let i = parse_input(&short).unwrap();
    assert_eq!((i.port, i.buttons), (2, 1));
    assert_eq!(parse_triggers(&short), (0, 0));
    let mut full = short.clone();
    full.extend([128, 255]);
    assert!(parse_input(&full).is_some(), "the longer state should be read");
    assert_eq!(parse_triggers(&full), (128, 255));
    for n in [0, 10, 12, 14, 64] {
        assert!(parse_input(&vec![0u8; n]).is_none(), "{n} bytes should be refused");
    }
}

#[test]
fn stamped_input_carries_its_number() {
    let mut p = vec![0u8; INPUT_SIZE_STAMPED];
    p[13..].copy_from_slice(&0xdeadbeefu32.to_le_bytes());
    assert_eq!(input_stamp(&p), 0xdeadbeef);
    assert_eq!(input_stamp(&p[..13]), 0);
    assert!(parse_input(&p).is_some());
}

/// An NV12 frame is a byte of luma a pixel and half that again of chroma, at a width that's a
/// multiple of 4 and an even height; anything else is refused.
#[test]
fn parse_video_nv12() {
    let frame = |w: i32, h: i32, n: usize| cat(hdr(w, h, FORMAT_NV12), n);
    let f = frame(8, 4, 8 * 4 + 8 * 2);
    let (_, data) = parse_video(&f).unwrap();
    assert_eq!(data.len(), 48);
    for (w, h, n) in [(8, 4, 8 * 4 * 4), (6, 4, 6 * 4 + 6 * 2), (8, 3, 8 * 3 + 8)] {
        assert!(parse_video(&frame(w, h, n)).is_err(), "{w}x{h} with {n} bytes should be refused");
    }
}

#[test]
fn touches_are_read_only_when_whole() {
    let good = [TOUCHES_MARK, 2, 7, 1, 0x10, 0x00, 0xF0, 0xFF, 9, 0, 0, 0, 0, 0];
    let list = parse_touches(&good).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0], Touch { id: 7, pressed: true, x: 16, y: -16 });
    assert!(!list[1].pressed);
    assert_eq!(parse_touches(&[TOUCHES_MARK, 0]).unwrap().len(), 0, "no fingers is a state too");
    let bads: [&[u8]; 6] =
        [&[], &[TOUCHES_MARK], &[TOUCHES_MARK, 1, 0], &[TOUCHES_MARK, 11], &good[..good.len() - 1], &[POINTER_MARK, 1, 0, 0, 0, 0, 0, 0]];
    for bad in bads {
        assert!(parse_touches(bad).is_none(), "{bad:?} should be refused");
    }
    assert_eq!(limit(CMD_TOUCHES), 2 + MAX_TOUCHES * TOUCH_SIZE, "the runner must take the largest list");
}

#[test]
fn motion_is_in_the_units_cores_take() {
    let mut p = vec![0u8; MOTION_SIZE];
    p[0] = MOTION_MARK;
    p[1] = 3;
    p[2..4].copy_from_slice(&4096u16.to_le_bytes()); // 1 g
    p[6..8].copy_from_slice(&((0x10000 - 2048) as u16).to_le_bytes()); // -0.5 g
    p[8..10].copy_from_slice(&(16u16 * 90).to_le_bytes()); // 90 degrees a second
    let m = parse_motion(&p).unwrap();
    assert_eq!(m.port, 3);
    let near = |a: f32, b: f64| (a as f64 - b).abs() < 1e-3;
    assert!(near(m.accel[0], 9.80665) && m.accel[1] == 0.0 && near(m.accel[2], -4.903325) && near(m.gyro[0], std::f64::consts::FRAC_PI_2));
    assert!(parse_motion(&p[..13]).is_none(), "short");
    p[0] = 0xE0;
    assert!(parse_motion(&p).is_none(), "wrong mark");
}

#[test]
fn frame_timing_round_trips() {
    let t = FrameTiming { seq: 1, input_seq: 2, input_at: -3, run_start: 4, run_end: 5 };
    let b = t.append(Vec::new());
    assert_eq!(b.len(), FRAME_TIMING_SIZE);
    assert_eq!(parse_frame_timing(&b), Some(t));
    assert!(parse_frame_timing(&b[..31]).is_none());
}

#[test]
fn json_shapes_match_the_go() {
    let l = Load { core: TEST_CORE.into(), rom: "r".into(), ..Load::default() };
    assert_eq!(serde_json::to_string(&l).unwrap(), r#"{"core":"builtin:test","rom":"r","system":"","save":""}"#);
    let c = Control { speed: Some(2.0), run_ahead: Some(0), ..Control::default() };
    assert_eq!(serde_json::to_string(&c).unwrap(), r#"{"speed":2.0,"runAhead":0}"#);
    let o: CoreOption = serde_json::from_str(r#"{"key":"k","label":"L","choices":null,"value":"v"}"#).unwrap();
    assert!(o.choices.is_empty());
    let e = Event { kind: "rumble".into(), port: 1, ..Event::default() };
    assert_eq!(serde_json::to_string(&e).unwrap(), r#"{"type":"rumble","port":1}"#);
    let r: Ready = serde_json::from_str(r#"{"name":"n","sampleRate":48000}"#).unwrap();
    assert_eq!(r.sample_rate, 48000.0);
}

/// Input arrives from people watching a game, over the network, and goes on to the runner. Every
/// reader of it must refuse what doesn't fit rather than panic, and never hand back a player or a
/// count out of range. (The Go fuzz test, run over fixed mutations.)
#[test]
fn input_messages_survive_mutations() {
    let seeds: Vec<Vec<u8>> = vec![
        vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        vec![3, 0xff, 0xff, 0x7f, 0xff, 0x80, 0, 0, 0, 0, 0, 200, 100],
        vec![0xFF, 1, 2, 3, 4, 1],
        vec![TOUCHES_MARK, 1, 0, 0, 0, 0, 0, 0],
        vec![MOTION_MARK, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    ];
    let check = |p: &[u8]| {
        if let Some(i) = parse_input(p) {
            assert!((0..=255).contains(&i.port) && p.len() >= INPUT_SIZE);
        }
        let _ = parse_triggers(p);
        let _ = input_stamp(p);
        if let Some(t) = parse_touches(p) {
            assert!(t.len() <= MAX_TOUCHES);
        }
        if let Some(m) = parse_motion(p) {
            assert!((0..=255).contains(&m.port));
        }
        if parse_pointer(p).is_some() {
            assert_eq!(p.len(), POINTER_SIZE);
        }
        let _ = parse_frame_timing(p);
        let _ = parse_video(p);
    };
    for s in &seeds {
        for len in 0..=s.len() + 3 {
            let mut p = s.clone();
            p.resize(len, 0xAA);
            check(&p);
            for i in 0..p.len() {
                for v in [0u8, 1, 0x7f, 0x80, 0xff, 0xfe, 0xe1, 11] {
                    let mut q = p.clone();
                    q[i] = v;
                    check(&q);
                }
            }
        }
    }
}

#[test]
fn version_names_the_protocol() {
    assert_eq!(VERSION, "1");
}
