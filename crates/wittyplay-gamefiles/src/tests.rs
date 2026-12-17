use super::*;
use std::fs;
use tempfile::tempdir;

/// A PNG with a valid header and checksums, `w` pixels across; only the header is ever read.
fn pic(w: u32) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut h = crc32fast_like::Hasher::new();
        h.update(kind);
        h.update(data);
        out.extend_from_slice(&h.finalize().to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &[0x78, 0x9c, 0x63, 0, 0, 0, 1, 0, 1]);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// A tiny CRC-32, so the tests need no extra crate.
mod crc32fast_like {
    pub struct Hasher(u32);
    impl Hasher {
        pub fn new() -> Self {
            Hasher(!0)
        }
        pub fn update(&mut self, b: &[u8]) {
            for &x in b {
                self.0 ^= u32::from(x);
                for _ in 0..8 {
                    self.0 = if self.0 & 1 != 0 { (self.0 >> 1) ^ 0xedb88320 } else { self.0 >> 1 };
                }
            }
        }
        pub fn finalize(self) -> u32 {
            !self.0
        }
    }
}

fn put(p: &Path, b: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, b).unwrap();
}

fn s(v: &[String], want: &str) -> bool {
    v.iter().any(|x| x == want)
}

const GAMELIST: &str = r#"<?xml version="1.0"?>
<gameList>
	<provider><System>Super</System></provider>
	<game id="7">
		<path>./Made Up Quest (USA).sfc</path>
		<name>Made Up Quest</name>
		<desc>An adventure.</desc>
		<image>./media/screenshot/Made Up Quest (USA).png</image>
		<thumbnail>./images/Made Up Quest (USA)-thumb.png</thumbnail>
		<marquee>../../outside.png</marquee>
		<rating>0.8</rating>
		<releasedate>19940815T000000</releasedate>
		<developer>Example Studio</developer>
		<publisher>Example Publisher</publisher>
		<genre>Adventure, Puzzle</genre>
		<players>1-2</players>
		<region>us</region>
		<md5>0123456789ABCDEF0123456789ABCDEF</md5>
		<playcount>3</playcount>
	</game>
	<game><path>./Other.sfc</path><name>Other</name></game>
</gameList>
"#;

#[test]
fn gather_and_write_out() {
    let root = tempdir().unwrap();
    let dir = root.path().join("games");
    let game = dir.join("Made Up Quest (USA).sfc");
    put(&game, b"rom");
    put(&dir.join("gamelist.xml"), GAMELIST.as_bytes());
    put(&dir.join("media/screenshot/Made Up Quest (USA).png"), &pic(8));
    put(&dir.join("images/Made Up Quest (USA)-thumb.png"), &pic(9));
    put(&dir.join("media/box2dback/Made Up Quest (USA).png"), &pic(10));
    put(&root.path().join("outside.png"), &pic(4)); // named by ../../, never read
    put(
        &dir.join("Made Up Quest (USA).rmp"),
        b"input_player1_btn_a = \"0\"\ninput_player1_btn_b = \"8\"\ninput_libretro_device_p2 = \"0\"\n",
    );
    put(
        &dir.join("Made Up Quest (USA).cfg"),
        b"video_shader = \"x\"\ninput_player1_a = \"x\"\ninput_player1_b_btn = \"0\"\ninput_player1_l_x_minus_axis = \"-0\"\ninput_save_state = \"f2\"\ninput_enable_hotkey_btn = \"8\"\ninput_analog_deadzone = \"0.150000\"\ninput_turbo_period = \"6\"\n",
    );

    assert!(has(&game), "has");
    let (d, found) = gather(&game).unwrap();
    let mut d = d.expect("a document");
    assert!(found.gamelist && found.remap && found.config, "found {found:?}");
    let g = d.game.as_ref().unwrap();
    let m = g.details.as_ref().unwrap();
    let (title, overview) = (m.title.clone(), m.overview.clone());
    assert!(
        m.title == "Made Up Quest"
            && m.overview == "An adventure."
            && m.year == Some(1994)
            && m.release_date == "1994-08-15"
            && m.rating == Some(8.0)
            && m.genres.len() == 2
            && m.players.as_ref().unwrap().max == 2
            && m.developer == "Example Studio"
            && g.identity.as_ref().unwrap().md5 == "0123456789abcdef0123456789abcdef",
        "details {m:?}"
    );
    assert!(
        g.artwork.contains_key("boxfront")
            && g.artwork.contains_key("boxback")
            && g.screenshots.len() == 1
            && !g.artwork.contains_key("logo"),
        "pictures {:?} {:?} (a picture named outside the folder is never read)",
        g.artwork,
        g.screenshots
    );
    let set = d.controls.as_ref().unwrap().for_console("snes");
    let p1 = set.player(1).unwrap();
    assert!(
        p1.remap["a"] == "b"
            && p1.remap["b"] == "a"
            && p1.keyboard["a"] == "KeyX"
            && p1.gamepad["b"] == "button:0"
            && p1.gamepad["lstick-left"] == "axis:0-",
        "player 1 {p1:?}"
    );
    assert!(
        set.player(2).unwrap().device == "none"
            && set.hotkeys.as_ref().unwrap().actions["saveState"].keyboard == "F2"
            && set.hotkeys.as_ref().unwrap().enable.as_ref().unwrap().gamepad == "button:8"
            && set.analog.as_ref().unwrap().deadzone == Some(0.15)
            && set.turbo.as_ref().unwrap().rate == 10.0,
        "set {set:?}"
    );
    // What was gathered is a good .wittyplay.
    let b = d.encode_any().unwrap();
    Doc::parse(&b).unwrap();

    // Written out to an empty folder, it reads back the same.
    let out = root.path().join("out");
    let game2 = out.join("Made Up Quest (USA).sfc");
    put(&game2, b"rom");
    let w = write_out(&game2, Some(&d), "snes", &Options::default()).unwrap();
    for want in [
        "media/box2dfront/Made Up Quest (USA).png",
        "media/box2dback/Made Up Quest (USA).png",
        "Made Up Quest (USA).nfo",
        "gamelist.xml",
        "Made Up Quest (USA).rmp",
        "Made Up Quest (USA).cfg",
    ] {
        assert!(s(&w.files, want), "didn't write {want}: {w:?}");
    }
    let (back, _) = gather(&game2).unwrap();
    let back = back.expect("read back");
    let bm = back.game.as_ref().unwrap().details.as_ref().unwrap();
    assert!(
        bm.title == title
            && bm.overview == overview
            && bm.year == Some(1994)
            && bm.rating == Some(8.0)
            && bm.players.as_ref().unwrap().max == 2
            && bm.players.as_ref().unwrap().min == 1,
        "back {bm:?}"
    );
    let bs = back.controls.as_ref().unwrap().for_console("snes");
    let bp = bs.player(1).unwrap();
    assert!(
        bp.remap["a"] == "b"
            && bp.keyboard["a"] == "KeyX"
            && bs.hotkeys.as_ref().unwrap().actions["saveState"].keyboard == "F2"
            && bs.turbo.as_ref().unwrap().rate == 10.0,
        "controls back {bp:?}"
    );
    let bg = back.game.as_ref().unwrap();
    assert!(bg.artwork.contains_key("boxback") && bg.screenshots.len() == 1, "pictures back {:?}", bg.artwork);

    // Into the first folder again: the other entries, unknown elements and other lines stay.
    write_out(&game, Some(&d), "snes", &Options::default()).unwrap();
    let gl = fs::read_to_string(dir.join("gamelist.xml")).unwrap();
    for want in ["<playcount>3</playcount>", "<name>Other</name>", "<System>Super</System>", "id=\"7\""] {
        assert!(gl.contains(want), "gamelist lost {want}:\n{gl}");
    }
    assert_eq!(gl.matches("Made Up Quest (USA).sfc").count(), 1, "the game's entry is updated, not added again:\n{gl}");
    let cfg = fs::read_to_string(dir.join("Made Up Quest (USA).cfg")).unwrap();
    assert!(cfg.contains("video_shader = \"x\""), "other lines are kept:\n{cfg}");
    assert_eq!(fs::read(dir.join("images/Made Up Quest (USA)-thumb.png")).unwrap(), pic(9), "a picture that was there is kept");
}

#[test]
fn nothing_beside() {
    let dir = tempdir().unwrap();
    let game = dir.path().join("Lonely.sfc");
    put(&game, b"rom");
    assert!(!has(&game), "has");
    let (d, found) = gather(&game).unwrap();
    assert!(d.is_none() && !found.any(), "found something");
}

/// A gamelist.xml that isn't one, or names pictures outside the folder, gives nothing harmful.
#[test]
fn hostile_files() {
    let dirh = tempdir().unwrap();
    let dir = dirh.path();
    let game = dir.join("G.sfc");
    put(&game, b"rom");
    put(
        &dir.join("gamelist.xml"),
        br#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY e SYSTEM "file:///etc/passwd">]><gameList><game><path>./G.sfc</path><name>&e;</name><image>C:\Windows\x.png</image><thumbnail>/etc/x.png</thumbnail></game></gameList>"#,
    );
    put(&dir.join("G.nfo"), format!("<game><title>{}</title></game>", "x".repeat(300)).as_bytes());
    let (d, _) = gather(&game).unwrap();
    if let Some(mut d) = d {
        assert!(d.game.as_ref().unwrap().artwork.is_empty(), "pictures outside the folder");
        assert!(d.encode_any().is_err(), "an over-long title should be refused when written");
    }
    for rel in ["../x", "/abs", r"C:\x", r"..\..\x", "http://example.org/x.png", "a/../../x"] {
        assert!(inside(dir, rel).is_none(), "{rel} accepted");
    }
    assert_eq!(inside(dir, "./media/a.png"), Some(dir.join("media").join("a.png")), "an ordinary path");
}

/// Several pictures of one kind: numbered extras in a media folder and beside the game are gathered
/// after the first, written back as Game-02.png..., and never written over a file already there.
#[test]
fn several_pictures_gathered() {
    let root = tempdir().unwrap();
    let dir = root.path().join("games");
    let game = dir.join("Quest (Europe).sfc");
    put(&game, b"rom");
    put(&dir.join("media/box2dfront/Quest (Europe).png"), &pic(4));
    put(&dir.join("media/box2dfront/Quest (Europe)-2.png"), &pic(5));
    put(&dir.join("media/box2dfront/Quest (Europe)-10.png"), &pic(6));
    put(&dir.join("Quest (Europe)-boxart.png"), &pic(7));
    put(&dir.join("Quest (Europe)-boxart-2.png"), &pic(8));
    put(&dir.join("Quest (Europe)-boxart-4.png"), &pic(9)); // after a gap: not read
    put(&dir.join("media/fanart/Quest (Europe)-02.png"), &pic(10)); // no first: not read
    let (d, _) = gather(&game).unwrap();
    let mut d = d.expect("a document");
    let art = &d.game.as_ref().unwrap().artwork;
    assert!(art.get("boxfront").map_or(0, |p| p.len()) == 5 && art.get("fanart").is_none_or(|p| p.is_empty()), "gathered {art:?}");
    Doc::parse(&d.encode_any().unwrap()).unwrap();

    let out = root.path().join("out");
    let game2 = out.join("Quest (Europe).sfc");
    put(&game2, b"rom");
    put(&out.join("media/box2dfront/Quest (Europe)-03.png"), &pic(11)); // the owner's own
    let opt = Options { skip: ["nfo".to_string(), "gamelist".to_string()].into(), ..Options::default() };
    let w = write_out(&game2, Some(&d), "snes", &opt).unwrap();
    for want in ["media/box2dfront/Quest (Europe).png", "media/box2dfront/Quest (Europe)-02.png", "media/box2dfront/Quest (Europe)-05.png"]
    {
        assert!(s(&w.files, want), "didn't write {want}: {w:?}");
    }
    assert!(s(&w.kept, "media/box2dfront/Quest (Europe)-03.png"), "wrote over the owner's picture: {w:?}");
    assert_eq!(fs::read(out.join("media/box2dfront/Quest (Europe)-03.png")).unwrap(), pic(11), "the owner's picture changed");
    let (back, _) = gather(&game2).unwrap();
    let back = back.expect("back");
    assert_eq!(back.game.as_ref().unwrap().artwork["boxfront"].len(), 5);
}

#[test]
fn helpers() {
    assert_eq!(game_title("Made Up Quest (USA) (Rev 1)"), "Made Up Quest");
    assert_eq!(release_date("19940815T000000"), (1994, "1994-08-15".to_string()));
    assert_eq!(release_date("1994-08-15"), (1994, "1994-08-15".to_string()));
    assert_eq!(release_date("1994"), (1994, String::new()));
    assert_eq!(release_date("12"), (0, String::new()));
    let p = players("1-4").unwrap();
    assert!(p.min == 1 && p.max == 4);
    assert!(players("0").is_none() && players("5-2").is_none());
    assert_eq!(players("2+").unwrap().max, 2);
    assert_eq!(base(Path::new("/g/Made Up Quest (USA).sfc")), "Made Up Quest (USA)");
    assert_eq!(sidecar_path(Path::new("/g/Game.sfc")), Path::new("/g/Game.wittyplay"));
}
