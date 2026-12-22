use super::*;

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

/// A folder of files in memory, as a caller has them.
#[derive(Default, Clone)]
struct Dir(BTreeMap<String, Vec<u8>>);

impl Dir {
    fn put(&mut self, name: &str, b: &[u8]) {
        self.0.insert(name.into(), b.into());
    }
    fn entry(&self, file: &str) -> Option<String> {
        split_gamelist(self.0.get(GAMELIST)?)?.into_iter().find(|(f, _)| f.eq_ignore_ascii_case(file)).map(|(_, e)| e)
    }
    fn beside(&self, file: &str) -> Beside {
        Beside::of(&Names::new(self.0.keys().map(String::as_str)), file, base(file), self.entry(file).as_deref())
    }
    fn gather(&self, file: &str) -> (Option<Doc>, Found) {
        gather(base(file), &self.beside(file), self.entry(file).as_deref(), &self.0).unwrap()
    }
    /// Writes a document out, over nothing that's there but what is merged.
    fn write_out(&mut self, file: &str, d: &Doc, opt: &Options) -> Vec<String> {
        let parts = write_out(base(file), d, "snes", opt, |n| self.0.get(n).cloned()).unwrap();
        let mut pictures = BTreeMap::new();
        let mut wrote = Vec::new();
        for p in parts {
            if !p.role.is_empty() {
                pictures.insert(p.role.clone(), p.name.clone());
            }
            if p.merged || !self.0.contains_key(&p.name) {
                wrote.push(p.name.clone());
                self.0.insert(p.name, p.data);
            }
        }
        let list = update_gamelist(self.0.get(GAMELIST).map(Vec::as_slice), file, d, &pictures).unwrap();
        self.put(GAMELIST, &list);
        wrote
    }
}

fn base(file: &str) -> &str {
    file.rsplit_once('.').unwrap().0
}

const GAMELIST_XML: &str = r#"<?xml version="1.0"?>
<gameList>
	<provider><System>Super</System></provider>
	<game id="7">
		<path>./Made Up Quest (USA).sfc</path>
		<name>Made Up Quest</name>
		<desc>An adventure.</desc>
		<image>./Quest shot.png</image>
		<thumbnail>Made up quest (USA)-thumb.png</thumbnail>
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
    let game = "Made Up Quest (USA).sfc";
    let mut dir = Dir::default();
    dir.put(game, b"rom");
    dir.put(GAMELIST, GAMELIST_XML.as_bytes());
    dir.put("Quest shot.png", &pic(8));
    dir.put("Made Up Quest (USA)-thumb.png", &pic(9));
    dir.put("Made Up Quest (USA)-boxback.PNG", &pic(10));
    dir.put("outside.png", &pic(4)); // named by ../../, so not this one
    dir.put("Made Up Quest (USA).rmp", b"input_player1_btn_a = \"0\"\ninput_player1_btn_b = \"8\"\ninput_libretro_device_p2 = \"0\"\n");
    dir.put(
        "Made Up Quest (USA).cfg",
        b"video_shader = \"x\"\ninput_player1_a = \"x\"\ninput_player1_b_btn = \"0\"\ninput_player1_l_x_minus_axis = \"-0\"\ninput_save_state = \"f2\"\ninput_enable_hotkey_btn = \"8\"\ninput_analog_deadzone = \"0.150000\"\ninput_turbo_period = \"6\"\n",
    );

    let beside = dir.beside(game);
    assert!(beside.standard() && beside.wittyplay.is_none(), "{beside:?}");
    assert_eq!(beside.picture("boxfront"), Some("Made Up Quest (USA)-thumb.png"));
    let (d, found) = dir.gather(game);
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
    let mut out = Dir::default();
    let wrote = out.write_out(game, &d, &Options::default());
    for want in [
        "Made Up Quest (USA)-boxart.png",
        "Made Up Quest (USA)-boxback.png",
        "Made Up Quest (USA)-screenshot.png",
        "Made Up Quest (USA).nfo",
        "Made Up Quest (USA).rmp",
        "Made Up Quest (USA).cfg",
    ] {
        assert!(wrote.iter().any(|w| w == want), "didn't write {want}: {wrote:?}");
    }
    let (back, _) = out.gather(game);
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
    dir.write_out(game, &d, &Options::default());
    let gl = String::from_utf8(dir.0[GAMELIST].clone()).unwrap();
    for want in ["<playcount>3</playcount>", "<name>Other</name>", "<System>Super</System>", "id=\"7\""] {
        assert!(gl.contains(want), "gamelist lost {want}:\n{gl}");
    }
    assert_eq!(gl.matches("Made Up Quest (USA).sfc").count(), 1, "the game's entry is updated, not added again:\n{gl}");
    let cfg = String::from_utf8(dir.0["Made Up Quest (USA).cfg"].clone()).unwrap();
    assert!(cfg.contains("video_shader = \"x\""), "other lines are kept:\n{cfg}");
    assert!(update_gamelist(Some(b"not a list"), game, &d, &BTreeMap::new()).is_err(), "a list that can't be read was replaced");
}

#[test]
fn nothing_beside() {
    let mut dir = Dir::default();
    dir.put("Lonely.sfc", b"rom");
    dir.put("Lonely Two.nfo", b"<game><title>Two</title></game>");
    let (d, found) = dir.gather("Lonely.sfc");
    assert!(d.is_none() && !found.any() && !dir.beside("Lonely.sfc").standard(), "found something");
}

/// A gamelist.xml that isn't one, or names pictures outside the folder, gives nothing harmful.
#[test]
fn hostile_files() {
    let mut dir = Dir::default();
    dir.put("G.sfc", b"rom");
    dir.put("x.png", &pic(4));
    dir.put(
        GAMELIST,
        br#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY e SYSTEM "file:///etc/passwd">]><gameList><game><path>./G.sfc</path><name>&e;</name><image>C:\Windows\x.png</image><thumbnail>/etc/x.png</thumbnail></game></gameList>"#,
    );
    dir.put("G.nfo", format!("<game><title>{}</title></game>", "x".repeat(300)).as_bytes());
    let (d, _) = dir.gather("G.sfc");
    let mut d = d.expect("the .nfo's title");
    assert!(d.game.as_ref().unwrap().artwork.is_empty(), "pictures outside the folder");
    assert!(d.encode_any().is_err(), "an over-long title should be refused when written");
    for rel in ["../x", "/abs", r"C:\x", r"..\..\x", "http://example.org/x.png", "a/../../x", "..", "", "media/a.png"] {
        assert!(beside_name(rel).is_none(), "{rel} accepted");
    }
    assert_eq!(beside_name("./a.png").as_deref(), Some("a.png"), "an ordinary path");
}

/// Several pictures of one kind: numbered extras are gathered after the first, and written back
/// numbered.
#[test]
fn several_pictures_gathered() {
    let game = "Quest (Europe).sfc";
    let mut dir = Dir::default();
    dir.put("Quest (Europe).png", &pic(4));
    dir.put("Quest (Europe)-2.png", &pic(5)); // the box of another game, for all anyone knows
    dir.put("Quest (Europe)-boxart.png", &pic(7));
    dir.put("Quest (Europe)-boxart-02.png", &pic(8));
    dir.put("Quest (Europe)-boxart-4.png", &pic(9)); // after a gap: not read
    dir.put("Quest (Europe)-fanart-2.png", &pic(10)); // no first: not read
    let mut d = dir.gather(game).0.expect("a document");
    let art = &d.game.as_ref().unwrap().artwork;
    assert!(art.get("boxfront").map_or(0, |p| p.len()) == 3 && art.get("fanart").is_none_or(|p| p.is_empty()), "gathered {art:?}");
    Doc::parse(&d.encode_any().unwrap()).unwrap();

    let mut out = Dir::default();
    let wrote = out.write_out(game, &d, &Options { skip: ["nfo".to_string()].into() });
    assert_eq!(wrote, ["Quest (Europe)-boxart.png", "Quest (Europe)-boxart-2.png", "Quest (Europe)-boxart-3.png"]);
    assert_eq!(out.gather(game).0.unwrap().game.unwrap().artwork["boxfront"].len(), 3);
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
}
