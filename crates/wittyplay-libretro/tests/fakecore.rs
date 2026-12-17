//! Loads the small fake core (`wittyplay-fakecore`) as a real shared library and drives it through
//! the engine traits: the whole path a game runner takes, with nothing else in the way.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use wittyplay_engine::{BUTTON_A, Engine, FORMAT_XRGB8888, Handlers, MAX_PORTS, PadState};
use wittyplay_libretro::{Core, Paths};

/// A frame: data, width, height, stride, format.
type Frame = (Vec<u8>, i32, i32, i32, i32);

/// Where cargo put the fake core: beside the test program, or (with cargo's newer build-dir
/// layout) in `deps` of a folder above it.
fn fake_core() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let name = if cfg!(windows) {
        "wittyplay_fakecore.dll"
    } else if cfg!(target_os = "macos") {
        "libwittyplay_fakecore.dylib"
    } else {
        "libwittyplay_fakecore.so"
    };
    for dir in exe.ancestors().skip(1) {
        for p in [dir.join(name), dir.join("deps").join(name)] {
            if p.exists() {
                return p;
            }
        }
        // Cargo's build-dir layout: build/<crate>/<hash>/out/<library>. The newest one is ours.
        if let Ok(hashes) = std::fs::read_dir(dir.join("build").join("wittyplay-fakecore")) {
            let newest = hashes
                .flatten()
                .map(|h| h.path().join("out").join(name))
                .filter(|p| p.exists())
                .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok());
            if let Some(p) = newest {
                return p;
            }
        }
    }
    panic!("the fake core isn't built beside {} or above it", exe.display());
}

#[test]
fn a_real_core_loads_runs_saves_and_closes() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game.fake");
    std::fs::write(&game, b"a game").unwrap();
    let bad = dir.path().join("bad.fake");
    std::fs::write(&bad, b"bad game").unwrap();

    let frames: Rc<RefCell<Vec<Frame>>> = Rc::default();
    let samples = Rc::new(Cell::new(0usize));
    let pressed = Rc::new(Cell::new(false));
    let (f, s, p) = (frames.clone(), samples.clone(), pressed.clone());
    let h = Handlers {
        video: Some(Box::new(move |d, w, h, st, fm| f.borrow_mut().push((d.to_vec(), w, h, st, fm)))),
        audio: Some(Box::new(move |a| s.set(s.get() + a.len()))),
        input: Some(Box::new(move || {
            let mut pads = [PadState::default(); MAX_PORTS];
            if p.get() {
                pads[0].buttons = 1 << BUTTON_A;
            }
            pads
        })),
        ..Handlers::default()
    };
    let paths = Paths {
        system: dir.path().join("system").to_string_lossy().into_owned(),
        save: dir.path().to_string_lossy().into_owned(),
        assets: String::new(),
    };
    let mut core = Core::load(fake_core().to_str().unwrap(), paths.clone(), BTreeMap::new(), h).expect("the fake core should load");

    // A second core in the same process is refused: the callbacks are global.
    assert!(Core::load(fake_core().to_str().unwrap(), paths, BTreeMap::new(), Handlers::default()).is_err());

    let info = core.system_info();
    assert_eq!(info.name, "WittyPlay fake core");
    assert_eq!(info.extensions, vec!["fake".to_string(), "wittytest".to_string()]);
    assert!(!info.need_full_path);

    // A game the core refuses says so, and the core stays usable.
    assert!(core.try_load_game(bad.to_str().unwrap()).is_err());
    assert!(core.try_load_game(dir.path().join("missing.fake").to_str().unwrap()).is_err());

    let av = core.try_load_game(game.to_str().unwrap()).expect("the game should load");
    assert_eq!((av.base_width, av.base_height, av.max_width, av.max_height), (64, 48, 64, 48));
    assert_eq!(av.fps, 60.0);
    assert_eq!(av.sample_rate, 44100.0);

    for _ in 0..3 {
        core.run();
    }
    {
        let fr = frames.borrow();
        assert_eq!(fr.len(), 3);
        let (data, w, h, stride, format) = &fr[0];
        assert_eq!((*w, *h, *stride, *format), (64, 48, 256, FORMAT_XRGB8888));
        assert_eq!(data.len(), 256 * 48);
    }
    assert_eq!(samples.get(), 3 * 735 * 2);

    // The button the game reads changes what it draws.
    let square = |d: &[u8]| -> u32 { u32::from_ne_bytes(d[(20 * 64 + 10) * 4..][..4].try_into().unwrap()) };
    frames.borrow_mut().clear();
    core.reset();
    core.run();
    let before = frames.borrow()[0].0.clone();
    pressed.set(true);
    core.reset();
    core.run();
    let after = frames.borrow()[1].0.clone();
    assert_ne!(before, after, "pressing the button should change the picture");
    let _ = square(&before);

    // State round trip.
    let state = core.save_state();
    assert_eq!(state.len(), 8);
    core.run();
    core.run();
    let later = core.save_state();
    assert_ne!(state, later);
    assert!(core.load_state(&state));
    assert_eq!(core.save_state(), state);
    assert!(!core.load_state(&[1, 2]), "a state of the wrong size is refused");

    // Save memory.
    let ram = core.save_ram().expect("the core has save memory");
    assert_eq!(ram.len(), 16);

    // Options the core listed.
    let opts = wittyplay_engine::Engine::options(&mut core).expect("a core with options");
    let list = opts.options();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].key, "fake_speed");
    assert_eq!(list[0].choices, vec!["1", "2", "4"]);
    assert!(opts.set_option("fake_speed", "4"));
    assert!(!opts.set_option("fake_speed", "7"), "a value the core didn't list is refused");
    assert!(!opts.set_option("nothing", "1"));

    core.close();
}
