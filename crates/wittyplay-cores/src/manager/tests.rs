use sha2::{Digest, Sha256};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use wittyplay_core::pins::Pins;

use super::*;
use crate::builds::Builds;
use crate::fetch::Fetched;
use crate::testutil::*;

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

fn touch(dir: &Path, id: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(file_name(id)), b"x").unwrap();
}

/// `witty.json` names what the package carries, and this core isn't in it.
fn core_is_never_packaged(id: &str) -> bool {
    !include_str!("../../../../witty.json").contains(id)
}

#[test]
fn no_non_commercial_core_offered() {
    for c in CONSOLES.iter() {
        for core in &c.cores {
            assert!(!consoles::is_non_commercial(&core.id), "{} is non-commercial and must not be offered", core.id);
            // Two have a part with such terms. They come from their makers alone, and that is said before the download.
            let part = wittyplay_core::terms::non_commercial_part(&core.id);
            assert_eq!(core.license.to_lowercase().contains("non"), part, "{} has licence {:?}", core.id, core.license);
            assert!(!part || core_is_never_packaged(&core.id), "{} is in the package", core.id);
            assert!(valid_id(&core.id), "{:?} is not a valid core name", core.id);
        }
    }
    for id in ["snes9x", "genesis_plus_gx", "picodrive", "fbneo", "mame2003_plus", "../../evil", ""] {
        assert!(download_url(id).is_err(), "download_url({id:?}) should refuse");
    }
}

#[test]
fn download_url_is_fixed_host() {
    if !can_download() {
        return; // no prebuilt cores for this platform
    }
    let u = download_url("fceumm").unwrap();
    assert!(u.starts_with("https://buildbot.libretro.com/"), "{u}");
}

#[test]
fn extract_one_takes_only_the_named_file() {
    let data = zip_of(&[("../../evil.dll", "bad"), ("other.txt", "no"), ("x_libretro.dll", "good")]);
    assert_eq!(extract_one(&data, "x_libretro.dll").unwrap(), b"good");
    assert!(extract_one(&data, "missing.dll").is_err(), "a missing file should be an error");
}

#[test]
fn redirect_away_is_refused() {
    // Stands in for a client that is sent to another host and asks before following.
    let mut m = Manager::new(tempfile::tempdir().unwrap().path());
    m.fetch = Some(Arc::new(FakeFetch(Box::new(|req| match (req.redirect)("https://elsewhere.example/evil.zip", 1) {
        Ok(()) => Ok(answer(200, "https://elsewhere.example/evil.zip", vec![1])),
        Err(e) => Err(FetchError::Refused(e)),
    }))));
    let e = m.fetch_bytes("https://buildbot.libretro.com/x.zip", None, &no_cancel()).unwrap_err();
    assert!(e.0.contains("somewhere else"), "{e}");
    // Staying on the host and on https is fine, up to three hops.
    let check_ok = Arc::new(Mutex::new(Vec::new()));
    let seen = check_ok.clone();
    m.fetch = Some(Arc::new(FakeFetch(Box::new(move |req| {
        for (to, via) in [
            ("https://buildbot.libretro.com/y.zip", 1),
            ("http://buildbot.libretro.com/y.zip", 1),
            ("https://buildbot.libretro.com/y.zip", 4),
        ] {
            seen.lock().unwrap().push((req.redirect)(to, via).is_ok());
        }
        Ok(answer(200, req.url, vec![1]))
    }))));
    m.fetch_bytes("https://buildbot.libretro.com/x.zip", None, &no_cancel()).unwrap();
    assert_eq!(*check_ok.lock().unwrap(), vec![true, false, false]);
}

#[test]
fn list_and_for_console() {
    let dir = tempfile::tempdir().unwrap();
    touch(dir.path(), "nestopia");
    touch(dir.path(), "fceumm");
    touch(dir.path(), "snes9x");
    fs::write(dir.path().join("readme.txt"), b"x").unwrap();
    let mut m = Manager::new(dir.path());
    m.pins = all_listed(&["nestopia", "fceumm", "snes9x"], b"x");
    let all = m.list();
    assert_eq!(all.len(), 3, "got {all:?}");
    let nes = consoles::by_id("nes").unwrap();
    let got = m.for_console(&nes, "").expect("a core");
    assert_eq!(got.id, "fceumm", "expected the first core in the console's list, got {got:?}");
    let got = m.for_console(&nes, "nestopia").expect("a core");
    assert_eq!(got.id, "nestopia", "expected the preferred core");
    let got = m.find("snes9x").expect("a core");
    assert!(got.non_commercial, "a non-commercial core someone supplied should be labelled: {got:?}");
    assert!(m.remove("../nope").is_err(), "a bad name should be refused");
    // Both are offered for the console, and the one asked for comes first.
    let ids: Vec<String> = m.all_for_console(&nes, "nestopia").into_iter().map(|c| c.id).collect();
    assert_eq!(ids, vec!["nestopia", "fceumm"]);
}

/// A release list that pins this download of a core's support files.
fn support(name: &str, body: &[u8]) -> Builds {
    let (sum, size) = (hex(&Sha256::digest(body)), body.len());
    Builds::parse(&format!(r#"{{"builds": [], "support": [{{"name":"{name}","sha256":"{sum}","size":{size}}}]}}"#)).unwrap()
}

/// A core with support files gets them too, kept inside the system folder.
#[test]
fn assets_refuse_to_escape() {
    let body = zip_of(&[("../outside.txt", "x")]);
    let dir = tempfile::tempdir().unwrap();
    let mut m = Manager::new(dir.path().join("cores"));
    m.system = Some(dir.path().join("system"));
    m.builds = support("PPSSPP", &body);
    m.fetch = Some(Arc::new(FakeFetch(Box::new(move |req| Ok(answer(200, req.url, body.clone()))))));
    assert!(m.install_assets("PPSSPP", None, &no_cancel()).is_err(), "an archive naming a path outside its folder should be refused");
    assert!(!dir.path().join("outside.txt").exists(), "a file escaped");
}

#[test]
fn assets_install() {
    let body = make_zip(vec![entry("PPSSPP/", b""), entry("PPSSPP/font.ttf", b"glyphs")]);
    let dir = tempfile::tempdir().unwrap();
    let mut m = Manager::new(dir.path().join("cores"));
    m.system = Some(dir.path().join("system"));
    m.builds = support("PPSSPP", &body);
    m.fetch = Some(Arc::new(FakeFetch(Box::new(move |req| Ok(answer(200, req.url, body.clone()))))));
    m.install_assets("PPSSPP", None, &no_cancel()).unwrap();
    assert_eq!(fs::read(dir.path().join("system/PPSSPP/font.ttf")).unwrap(), b"glyphs");
}

/// The package's copy is used without a download, and only when it is the pinned one.
#[test]
fn assets_come_from_the_package_first() {
    let body = make_zip(vec![entry("PPSSPP/font.ttf", b"glyphs")]);
    let dir = tempfile::tempdir().unwrap();
    let packaged = dir.path().join("support");
    fs::create_dir(&packaged).unwrap();
    let mut m = Manager::new(dir.path().join("cores"));
    m.system = Some(dir.path().join("system"));
    m.builds = support("PPSSPP", &body);
    m.packaged = Some(packaged.clone());
    // No way to download at all.
    fs::write(packaged.join("PPSSPP.zip"), b"something else").unwrap();
    assert!(m.install_assets("PPSSPP", None, &no_cancel()).is_err());
    assert!(!dir.path().join("system").exists());
    fs::write(packaged.join("PPSSPP.zip"), &body).unwrap();
    m.install_assets("PPSSPP", None, &no_cancel()).unwrap();
    assert_eq!(fs::read(dir.path().join("system/PPSSPP/font.ttf")).unwrap(), b"glyphs");
    // A package without this one downloads it.
    fs::remove_file(packaged.join("PPSSPP.zip")).unwrap();
    m.fetch = Some(Arc::new(FakeFetch(Box::new(move |req| Ok(answer(200, req.url, body.clone()))))));
    m.install_assets("PPSSPP", None, &no_cancel()).unwrap();
}

fn pins(json_entries: &str) -> Builds {
    Builds::parse(&format!(r#"{{"builds": [{json_entries}]}}"#)).unwrap()
}

fn pin_for_here(id: &str, extra: &str) -> Builds {
    let (os, arch) = crate::builds::platform().expect("a platform with builds");
    pins(&format!(r#"{{"name":"{id}","os":"{os}","arch":"{arch}","kind":"core"{extra}}}"#))
}

/// A `native.json` that lists these cores' files for this system, all with the same body.
fn all_listed(ids: &[&str], body: &[u8]) -> Pins {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let (sum, size) = (hex(&Sha256::digest(body)), body.len());
    let entries: Vec<String> = ids
        .iter()
        .map(|id| format!(r#"{{"name":"{}","sha256":"{sum}","os":"{os}","arch":"{arch}","kind":"library","size":{size}}}"#, file_name(id)))
        .collect();
    Pins::parse(&format!("[{}]", entries.join(","))).unwrap()
}

fn listed(id: &str, body: &[u8]) -> Pins {
    all_listed(&[id], body)
}

/// A body that gives half, waits to be told, then gives the rest.
struct Halves {
    first: Cursor<Vec<u8>>,
    rest: Cursor<Vec<u8>>,
    half_sent: Option<mpsc::Sender<()>>,
    go: mpsc::Receiver<()>,
}

impl Read for Halves {
    fn read(&mut self, p: &mut [u8]) -> io::Result<usize> {
        let n = self.first.read(p)?;
        if n > 0 {
            return Ok(n);
        }
        if let Some(tx) = self.half_sent.take() {
            let _ = tx.send(());
            let _ = self.go.recv();
        }
        self.rest.read(p)
    }
}

/// While a core downloads, another call can see how far it has got, and nothing once it's done.
#[test]
fn install_progress() {
    if !can_download() {
        return; // no prebuilt cores for this platform
    }
    let body = make_zip(vec![entry(&file_name("fceumm"), &vec![1u8; 64 << 10])]);
    let (half_tx, half_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel();
    let slot = Mutex::new(Some((half_tx, go_rx)));
    let total = body.len();
    let body2 = body.clone();
    let tmp = tempfile::tempdir().unwrap();
    let mut m = Manager::new(tmp.path().join("native"));
    m.data = Some(tmp.path().join("data"));
    m.builds = pin_for_here("fceumm", "");
    m.pins = listed("fceumm", &vec![1u8; 64 << 10]);
    m.native = Some(Arc::new(MoveInto(tmp.path().join("native"))));
    m.fetch = Some(Arc::new(FakeFetch(Box::new(move |_| {
        let (tx, go) = slot.lock().unwrap().take().expect("one fetch");
        let (a, b) = body2.split_at(body2.len() / 2);
        Ok(Fetched {
            status: 200,
            final_url: String::new(),
            content_length: Some(total as u64),
            body: Box::new(Halves { first: Cursor::new(a.to_vec()), rest: Cursor::new(b.to_vec()), half_sent: Some(tx), go }),
        })
    }))));
    assert!(m.install_progress("fceumm").is_none(), "nothing is being installed yet");
    let m = Arc::new(m);
    let m2 = m.clone();
    let done = std::thread::spawn(move || m2.install("fceumm", &no_cancel()));
    half_rx.recv_timeout(Duration::from_secs(5)).expect("half the download");
    let (got, tot) = m.install_progress("fceumm").expect("under way");
    assert_eq!(tot, total as i64);
    assert!(got >= (total / 2) as i64 && got < tot, "halfway: {got} of {tot}");
    let other = Manager::new(tempfile::tempdir().unwrap().path());
    assert!(other.install_progress("fceumm").is_none(), "another folder's install is its own");
    go_tx.send(()).unwrap();
    done.join().unwrap().unwrap();
    assert!(m.install_progress("fceumm").is_none(), "a finished install should no longer be in progress");
    let core = m.find("fceumm").expect("installed");
    assert_eq!(core.source, "installed");
    assert!(!core.sha256.is_empty() && core.installed > 0, "the record of the install is read back: {core:?}");
}

fn installing(builds: Builds, lib: &[u8]) -> (Manager, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let body = make_zip(vec![entry(&file_name("fceumm"), lib)]);
    let mut m = Manager::new(tmp.path().join("native"));
    m.data = Some(tmp.path().join("data"));
    m.builds = builds;
    m.pins = listed("fceumm", lib);
    m.native = Some(Arc::new(MoveInto(tmp.path().join("native"))));
    m.fetch = Some(Arc::new(FakeFetch(Box::new(move |req| Ok(answer(200, req.url, body.clone()))))));
    (m, tmp)
}

#[test]
fn a_build_that_is_not_listed_is_refused() {
    if !can_download() {
        return;
    }
    let (m, tmp) = installing(pins(""), b"core");
    let e = m.install("fceumm", &no_cancel()).unwrap_err();
    assert!(e.0.contains("doesn't list a build"), "{e}");
    assert!(!tmp.path().join("native").exists(), "nothing was handed to the host");
}

#[test]
fn a_download_that_does_not_match_its_pin_is_thrown_away() {
    if !can_download() {
        return;
    }
    let sum = hex(&Sha256::digest(b"core"));
    for (what, extra, ok) in [
        ("the right hash and size", format!(r#","sha256":"{}","size":4"#, sum.to_uppercase()), true),
        ("no pin yet", String::new(), true),
        ("another hash", format!(r#","sha256":"{}""#, "0".repeat(64)), false),
        ("another size", r#","size":5"#.to_string(), false),
    ] {
        let (m, tmp) = installing(pin_for_here("fceumm", &extra), b"core");
        let got = m.install("fceumm", &no_cancel());
        assert_eq!(got.is_ok(), ok, "{what}: {got:?}");
        if ok {
            assert_eq!(m.find("fceumm").unwrap().sha256, sum, "{what}");
            assert!(tmp.path().join("native").join(file_name("fceumm")).exists(), "{what}");
            assert!(!tmp.path().join("data").join(file_name("fceumm")).exists(), "{what}: the download is moved, not copied");
        } else {
            assert_eq!(got.unwrap_err().0, CHANGED_AT_SOURCE, "{what}");
            assert!(!tmp.path().join("native").exists(), "{what}: nothing reached the host");
            assert!(!tmp.path().join("data").join(file_name("fceumm")).exists(), "{what}: the download is not kept");
        }
    }
}

/// A download put there by hand is used without the source, and only when it is the one that is listed.
#[test]
fn a_core_put_there_by_hand_needs_no_download() {
    if !can_download() {
        return;
    }
    let (mut m, tmp) = installing(pin_for_here("fceumm", ""), b"core");
    let source = m.fetch.take();
    let folder = tmp.path().join("data").join(DOWNLOADED);
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join(format!("{}.zip", file_name("fceumm")));
    for other in [b"no archive".to_vec(), make_zip(vec![entry(&file_name("fceumm"), b"evil")])] {
        fs::write(&file, other).unwrap();
        assert!(m.install("fceumm", &no_cancel()).unwrap_err().0.contains("no way to download"), "another file isn't used");
        assert!(!tmp.path().join("native").exists());
    }
    fs::write(&file, make_zip(vec![entry("../x", b"evil"), entry(&file_name("fceumm"), b"core")])).unwrap();
    m.install("fceumm", &no_cancel()).unwrap();
    assert_eq!(fs::read(tmp.path().join("native").join(file_name("fceumm"))).unwrap(), b"core");
    assert!(file.exists(), "it stays for the next time");
    // Where another file is there, the source still has its turn.
    fs::write(&file, b"no archive").unwrap();
    m.fetch = source;
    m.install("fceumm", &no_cancel()).unwrap();
}

#[test]
fn install_refuses_what_it_should_not_download() {
    let (m, _tmp) = installing(Builds::embedded(), b"core");
    for id in ["snes9x", "../../evil", ""] {
        assert!(m.install(id, &no_cancel()).is_err(), "{id:?}");
    }
    let (mut m, _tmp) = installing(pin_for_here("fceumm", ""), b"core");
    m.native = None;
    if can_download() {
        assert!(m.install("fceumm", &no_cancel()).unwrap_err().0.contains("no way to place"));
    }
}

#[test]
fn a_host_that_refuses_a_core_keeps_nothing() {
    if !can_download() {
        return;
    }
    struct Refuse;
    impl NativeVerify for Refuse {
        fn verify(&self, _: &Path) -> std::result::Result<PathBuf, String> {
            Err("not signed".into())
        }
    }
    let (mut m, tmp) = installing(pin_for_here("fceumm", ""), b"core");
    m.native = Some(Arc::new(Refuse));
    let e = m.install("fceumm", &no_cancel()).unwrap_err();
    assert!(e.0.contains("not signed"), "{e}");
    assert!(!tmp.path().join("data").join(file_name("fceumm")).exists());
    assert!(m.find("fceumm").is_none());
}

#[test]
fn a_server_that_says_no_is_reported() {
    let mut m = Manager::new(tempfile::tempdir().unwrap().path());
    m.fetch = Some(Arc::new(FakeFetch(Box::new(|req| Ok(answer(404, req.url, vec![]))))));
    let e = m.fetch_bytes("https://buildbot.libretro.com/x.zip", None, &no_cancel()).unwrap_err();
    assert_eq!(e.0, "the download server answered 404 Not Found");
    m.fetch = None;
    assert!(m.fetch_bytes("https://buildbot.libretro.com/x.zip", None, &no_cancel()).is_err());
}

#[test]
fn a_cancelled_download_stops() {
    let mut m = Manager::new(tempfile::tempdir().unwrap().path());
    m.fetch = Some(Arc::new(FakeFetch(Box::new(|req| Ok(answer(200, req.url, vec![0; 100]))))));
    let cancel = AtomicBool::new(true);
    assert!(m.fetch_bytes("https://buildbot.libretro.com/x.zip", None, &cancel).unwrap_err().0.contains("canceled"));
}

#[test]
fn playable_skips_a_core_missing_its_bios() {
    let dir = tempfile::tempdir().unwrap();
    for id in ["pcsx2", "play"] {
        touch(dir.path(), id);
    }
    let system = tempfile::tempdir().unwrap();
    let mut m = Manager::new(dir.path());
    let ps2 = consoles::by_id("ps2").unwrap();
    let (ok, _) = m.playable(&ps2, "", system.path());
    assert_eq!(ok.expect("a core").id, "play", "with no BIOS the core that needs none should play");
    let (ok, blocked) = m.playable(&ps2, "pcsx2", system.path());
    assert!(
        ok.is_none() && blocked.as_ref().is_some_and(|b| b.id == "pcsx2"),
        "asking for the core that needs one should say so: {ok:?} {blocked:?}"
    );
    let bios = system.path().join("pcsx2").join("bios");
    fs::create_dir_all(&bios).unwrap();
    fs::write(bios.join("scph39001.bin"), vec![0u8; 4 << 20]).unwrap();
    let (ok, _) = m.playable(&ps2, "", system.path());
    assert_eq!(ok.expect("a core").id, "pcsx2", "with a BIOS the first core should play");
}

#[test]
fn is_local_keeps_paths_inside() {
    for good in ["a", "a/b.txt", "./a", "a/../b", "PPSSPP/"] {
        assert!(is_local(good), "{good}");
    }
    for bad in ["", "..", "../x", "a/../../x", "/etc/passwd"] {
        assert!(!is_local(bad), "{bad}");
    }
}

#[test]
fn only_listed_cores_are_found() {
    let dir = tempfile::tempdir().unwrap();
    touch(dir.path(), "fceumm");
    touch(dir.path(), "not_listed");
    let mut m = Manager::new(dir.path());
    m.pins = listed("fceumm", b"x");
    assert_eq!(m.list().iter().map(|c| c.id.clone()).collect::<Vec<_>>(), ["fceumm"]);
    // With no folder from the host there are no cores.
    assert!(Manager::new("").list().is_empty());
}

#[test]
fn support_files_need_their_pin() {
    let dir = tempfile::tempdir().unwrap();
    let mut m = Manager::new(dir.path().join("native"));
    m.system = Some(dir.path().join("system"));
    m.builds = pins("");
    m.fetch = Some(Arc::new(FakeFetch(Box::new(|req| Ok(answer(200, req.url, make_zip(vec![entry("a", b"x")])))))));
    assert!(m.install_assets("PPSSPP", None, &no_cancel()).is_err());
    assert!(!dir.path().join("system").exists());
}
