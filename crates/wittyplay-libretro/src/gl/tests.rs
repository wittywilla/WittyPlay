use super::*;
use std::cell::RefCell;
use std::rc::Rc;

/// A frame goes through the same framebuffer, pixel buffer and fence a core's does. These need a
/// graphics card, and skip without one.
fn make(req: GlRequest) -> Option<GlOut> {
    match GlOut::new(req, true, true, true) {
        Ok(o) => Some(o),
        Err(e) if e.is_no_gpu() => {
            eprintln!("skipped: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

const REQ33: GlRequest = GlRequest { major: 3, minor: 3, core: true, es: false, debug: false };

type Frame = Rc<RefCell<Option<(Vec<u8>, i32, i32, i32, i32)>>>;

fn capture(flipped: bool, ready: bool) -> (Handlers, Frame) {
    let got: Frame = Rc::new(RefCell::new(None));
    let g = got.clone();
    let f: wittyplay_engine::VideoFn = Box::new(move |d, w, h, s, fm| *g.borrow_mut() = Some((d.to_vec(), w, h, s, fm)));
    let mut h = Handlers::default();
    if ready {
        h.video_ready = Some(f);
    } else if flipped {
        h.video_flipped = Some(f);
    } else {
        h.video = Some(f);
    }
    (h, got)
}

fn paint(o: &GlOut, w: usize, h: usize) {
    // Red in the bottom row as OpenGL counts rows, blue in the rest.
    let sub = o.proc_address("glTexSubImage2D");
    assert_ne!(sub, 0, "no glTexSubImage2D");
    let mut pixels = vec![0u8; w * h * 4];
    for i in (0..pixels.len()).step_by(4) {
        if i < w * 4 {
            pixels[i] = 0xff;
            pixels[i + 3] = 0xff;
        } else {
            pixels[i + 2] = 0xff;
            pixels[i + 3] = 0xff;
        }
    }
    // SAFETY: the driver's functions, given a buffer of the size they read.
    unsafe {
        call(o.f.bind_texture, &[GL_TEXTURE_2D, o.color as usize]);
        call(sub, &[GL_TEXTURE_2D, 0, 0, 0, w, h, GL_RGBA, GL_UNSIGNED_BYTE, pixels.as_ptr() as usize]);
    }
}

#[test]
fn hardware_frame_comes_back() {
    let _lock = crate::tests_support::exclusive();
    let Some(mut o) = make(REQ33) else { return };
    eprintln!("drawing with {}", o.renderer);
    o.resize(16, 8).unwrap();
    let fbo = o.fbo;
    o.resize(32, 8).unwrap();
    assert_eq!(o.fbo, fbo, "a larger frame should keep the framebuffer's name");
    paint(&o, 32, 8);

    o.start_read(&mut Handlers::default(), 16, 8);
    let (mut h, got) = capture(true, false);
    o.collect(&mut h, Duration::from_secs(2));
    let (d, w, ht, stride, format) = got.borrow_mut().take().expect("no frame came back");
    assert_eq!((w, ht, stride, format), (16, 8, 64, FORMAT_XRGB8888));
    // BGRA in memory, first row first: the bottom of the picture, in red.
    assert!(d[0] == 0 && d[1] == 0 && d[2] == 0xff, "first row = {:?}, want red", &d[..4]);
    let p = &d[stride as usize * 7..];
    assert!(p[0] == 0xff && p[2] == 0, "last row = {:?}, want blue", &p[..4]);
    // SAFETY: the driver's `glGetError`.
    assert_eq!(unsafe { call(o.f.get_error, &[]) }, 0, "OpenGL reported an error");

    // Where the driver won't map the pixel buffer, as a Mac's won't once one core's OpenGL
    // renderer has run, the frame is copied out of it instead, the same.
    o.copy_only = true;
    o.start_read(&mut Handlers::default(), 16, 8);
    let (mut h, got) = capture(true, false);
    o.collect(&mut h, Duration::from_secs(2));
    let (d, w, ht, stride, _) = got.borrow_mut().take().expect("copied: no frame");
    assert_eq!((w, ht, stride), (16, 8, 64));
    assert!(d[0] == 0 && d[1] == 0 && d[2] == 0xff, "copied: first row = {:?}, want red", &d[..4]);
    let p = &d[stride as usize * 7..];
    assert!(p[0] == 0xff && p[2] == 0, "copied: last row = {:?}, want blue", &p[..4]);
    // SAFETY: as above.
    assert_eq!(unsafe { call(o.f.get_error, &[]) }, 0, "copying: OpenGL reported an error");

    // A frame asked for while the one before is still waiting goes after it: the first is handed
    // over before the second is read.
    o.copy_only = false;
    let order = Rc::new(RefCell::new(Vec::<i32>::new()));
    let mk = |order: &Rc<RefCell<Vec<i32>>>| {
        let o2 = order.clone();
        Handlers { video_flipped: Some(Box::new(move |_, w, _, _, _| o2.borrow_mut().push(w))), ..Handlers::default() }
    };
    let mut keep = mk(&order);
    o.start_read(&mut keep, 16, 8);
    o.start_read(&mut keep, 8, 8);
    assert_eq!(*order.borrow(), vec![16], "handed over before the second read");
    o.collect(&mut keep, Duration::from_secs(2));
    assert_eq!(*order.borrow(), vec![16, 8]);
    assert!(!o.collect(&mut keep, Duration::ZERO) && order.borrow().len() == 2, "nothing should be left to hand over");
    // A size the framebuffer doesn't have is ignored, not read out of bounds.
    o.start_read(&mut Handlers::default(), 4096, 4096);
    assert!(o.pending.is_none(), "an impossible read should be refused");
    o.destroy();
}

#[test]
fn software_renderer_spotted() {
    for (name, want) in [
        ("GDI Generic", true),
        ("llvmpipe (LLVM 19.1, 256 bits)", true),
        ("softpipe", true),
        ("", true),
        ("NVIDIA GeForce RTX 3070 Laptop GPU/PCIe/SSE2", false),
        ("Intel(R) Iris(R) Xe Graphics", false),
        ("D3D12 (NVIDIA GeForce RTX 3070 Laptop GPU)", false),
    ] {
        assert_eq!(software_renderer(name), want, "{name:?}");
    }
}

/// A frame drawn with OpenGL comes back as NV12 when it's wanted, the right way up, with BT.709
/// limited-range values, and the core's own state as it left it.
#[test]
fn hardware_frame_as_nv12() {
    let _lock = crate::tests_support::exclusive();
    crate::flags::want_nv12(true);
    let made = make(REQ33);
    let Some(mut o) = made else {
        crate::flags::want_nv12(false);
        return;
    };
    o.resize(16, 8).unwrap();
    paint(&o, 16, 8);
    // SAFETY: the driver's `glViewport`.
    unsafe { call(o.f.viewport, &[1, 2, 3, 4]) };
    o.start_read(&mut Handlers::default(), 16, 8);
    crate::flags::want_nv12(false);
    assert!(o.nv12.is_some(), "no conversion: {}", o.nv12_problem);
    let (mut h, got) = capture(false, true);
    o.collect(&mut h, Duration::from_secs(2));
    let (d, w, ht, _, format) = got.borrow_mut().take().expect("no frame");
    assert!(
        format == FORMAT_NV12 && w == 16 && ht == 8 && d.len() == frame_size(FORMAT_NV12, 16, 8),
        "format {format}, {w}x{ht}, {} bytes",
        d.len()
    );
    let near = |v: u8, want: i32| (i32::from(v) - want).abs() <= 2;
    assert!(near(d[0], 32), "the top row's luma {}, want blue's 32", d[0]);
    assert!(near(d[7 * 16], 63), "the bottom row's luma {}, want red's 63", d[7 * 16]);
    assert!(
        near(d[16 * 8], 240) && near(d[16 * 8 + 1], 118),
        "the top block's chroma {},{}, want blue's 240,118",
        d[16 * 8],
        d[16 * 8 + 1]
    );
    let mut vp = [0i32; 4];
    // SAFETY: the driver's `glGetIntegerv`, given room for four.
    unsafe { call(o.f.get_integerv, &[0x0BA2, vp.as_mut_ptr() as usize]) };
    assert_eq!(vp, [1, 2, 3, 4], "the core's viewport changed");
    // SAFETY: as above.
    assert_eq!(unsafe { call(o.f.get_error, &[]) }, 0, "OpenGL reported an error");
    o.destroy();
}
