use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use super::*;
use crate::fetch::{FetchRequest, Fetched};
use crate::testutil::*;

fn test_store() -> (CustomStore, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    let st = CustomStore {
        dir: tmp.path().join("custom"),
        system: tmp.path().join("system"),
        placed: vec![tmp.path().join("cores")],
        limits: Limits { library: 1 << 24, package: 1 << 24, unpack: 1 << 24, entries: 200 },
        client: None,
    };
    (st, tmp)
}

fn lib_name(id: &str) -> String {
    format!("{id}_libretro{}", library_ext())
}

fn staging_count(st: &CustomStore) -> usize {
    fs::read_dir(st.staging_dir()).map(|d| d.count()).unwrap_or(0)
}

fn says(e: Result<Staged>, what: &str) {
    match e {
        Err(e) if e.0.contains(what) => {}
        Err(e) => panic!("wanted {what:?}, got {e}"),
        Ok(_) => panic!("wanted {what:?}, but it was accepted"),
    }
}

#[test]
fn stage_refuses_hostile_uploads() {
    let good = good_core_bytes();
    let cases: Vec<(&str, String, Vec<u8>, &str)> = vec![
        ("climbs out", format!("../../evil_libretro{}", library_ext()), good.clone(), "climb"),
        ("climbs out, Windows style", r"..\..\evil_libretro.dll".into(), good.clone(), "climb"),
        ("absolute", format!("/etc/evil{}", library_ext()), good.clone(), "climb"),
        ("drive letter", r"C:\Windows\evil.dll".into(), good.clone(), "climb"),
        ("stream name", "core.dll:hidden".into(), good.clone(), "climb"),
        ("device name", format!("nul{}", library_ext()), good.clone(), "can't be used"),
        ("hidden", format!(".evil{}", library_ext()), good.clone(), "can't be used"),
        ("not a core", "readme.txt".into(), b"hello".to_vec(), "neither"),
        ("text named as a core", lib_name("fake"), b"this is text".to_vec(), "isn't a program library"),
    ];
    for (name, file, body, want) in cases {
        let (st, _tmp) = test_store();
        let e = st.stage_reader(Cursor::new(body), &file);
        match e {
            Err(e) if e.0.contains(want) => {}
            other => panic!("{name}: got {other:?}"),
        }
        assert_eq!(staging_count(&st), 0, "{name}: a refused file left things behind");
    }
}

#[test]
fn stage_refuses_a_huge_file() {
    let (mut st, _tmp) = test_store();
    st.limits.package = 1 << 16;
    says(st.stage_reader(io::repeat(0).take(1 << 30), &lib_name("big")), "larger");
    assert_eq!(staging_count(&st), 0, "left things behind");
}

#[test]
fn stage_refuses_another_computers_core() {
    let (st, _tmp) = test_store();
    says(st.stage_reader(Cursor::new(foreign_core_bytes()), &format!("other_libretro{}", library_ext())), "built for");
}

fn info_text() -> &'static [u8] {
    b"display_name = \"Abc\"\nlicense = \"GPLv3\"\nsupported_extensions = \"abc|ABD\"\nfirmware_count = 1\nfirmware0_path = \"abc.rom\"\nfirmware0_desc = \"Abc BIOS\"\nfirmware0_opt = \"false\"\nrequired_hw_api = \"OpenGL\"\n"
}

#[test]
fn packages_a_full_package() {
    let good = good_core_bytes();
    let (st, _tmp) = test_store();
    let zip = make_zip(vec![
        entry(&lib_name("abc"), &good),
        entry("abc_libretro.info", info_text()),
        entry("README.md", b"hi"),
        entry("assets/shaders/a.txt", b"a"),
        entry("system/abc/b.bin", b"b"),
    ]);
    let s = st.stage_reader(Cursor::new(zip), "abc.zip").unwrap();
    let info = s.info.clone().expect("info");
    assert!(
        s.has_info && info.license == "GPLv3" && info.display_name == "Abc" && info.hw_render && s.assets == 1 && s.system == 1,
        "got {s:?}"
    );
    assert!(info.firmware.len() == 1 && info.firmware[0].file == "abc.rom" && info.firmware[0].required, "firmware = {:?}", info.firmware);
    assert_eq!(info.extensions.join(","), "abc,abd");
    assert_eq!(s.ignored, vec!["README.md".to_string()]);
    let (added, kept) = st.commit(&s, "abc").unwrap();
    assert!(added == vec!["abc/b.bin".to_string()] && kept.is_empty(), "added {added:?}, kept {kept:?}");
    assert!(
        st.assets_path("abc", &s.sha256).is_some() && st.read_version_info("abc", &s.sha256).is_some(),
        "the assets and info should be with the version"
    );
    assert_eq!(st.verify("abc", &s.sha256).state, "ok");
    assert!(st.system.join("abc").join("b.bin").exists());
}

#[test]
fn packages_a_bios_file_already_there_is_never_overwritten() {
    let good = good_core_bytes();
    let (st, _tmp) = test_store();
    fs::create_dir_all(&st.system).unwrap();
    let mine = st.system.join("bios.bin");
    fs::write(&mine, b"my own").unwrap();
    let zip = make_zip(vec![entry(&lib_name("abc"), &good), entry("system/bios.bin", b"theirs")]);
    let s = st.stage_reader(Cursor::new(zip), "abc.zip").unwrap();
    let (added, kept) = st.commit(&s, "abc").unwrap();
    assert!(added.is_empty() && kept.len() == 1, "added {added:?}, kept {kept:?}");
    assert_eq!(fs::read(&mine).unwrap(), b"my own", "the BIOS was overwritten");
    st.remove_core("abc", &added).unwrap();
    assert_eq!(fs::read(&mine).unwrap(), b"my own", "removing a core took a file that wasn't its");
}

#[test]
fn packages_refuse_anything_odd() {
    let good = good_core_bytes();
    let lib = lib_name("abc");
    let other = if library_ext() == ".so" { "abc_libretro.dll" } else { "abc_libretro.so" };
    let link = ZipEntry { name: "assets/link".into(), body: b"/etc/passwd".to_vec(), mode: 0o120777 };
    let cases: Vec<(&str, Vec<ZipEntry>, &str)> = vec![
        ("climbs out", vec![entry(&lib, &good), entry("assets/../../../evil.txt", b"x")], "climbs out"),
        ("absolute", vec![entry(&lib, &good), entry("/etc/passwd", b"x")], "climbs out"),
        ("backslashes", vec![entry(&lib, &good), entry(r"assets\..\..\evil.txt", b"x")], "climbs out"),
        ("drive letter", vec![entry(&lib, &good), entry("C:/evil.txt", b"x")], "climbs out"),
        // Windows itself counts a device name as not a local path, so there it climbs out first,
        // as the Go's filepath.IsLocal said; it is refused either way.
        (
            "device name",
            vec![entry(&lib, &good), entry("assets/CON.txt", b"x")],
            if cfg!(windows) { "climbs out" } else { "a name that can be used" },
        ),
        ("a link", vec![entry(&lib, &good), link], "link"),
        ("named twice", vec![entry(&lib, &good), entry("assets/a", b"x"), entry("ASSETS/A", b"y")], "twice"),
        ("no core", vec![entry("readme.txt", b"x")], "no core"),
        ("another computer's core", vec![entry(other, &good)], "another kind"),
        ("several cores", vec![entry(&lib, &good), entry(&lib_name("b"), &good)], "several"),
    ];
    for (name, entries, want) in cases {
        let (st, tmp) = test_store();
        let r = st.stage_reader(Cursor::new(make_zip(entries)), "p.zip");
        match r {
            Err(e) if e.0.contains(want) => {}
            other => panic!("{name}: got {other:?}"),
        }
        assert!(!tmp.path().join("evil.txt").exists(), "{name}: a file escaped");
        assert_eq!(staging_count(&st), 0, "{name}: left things behind");
    }
}

#[test]
fn packages_a_zip_bomb_stops_at_the_limit() {
    let good = good_core_bytes();
    let (mut st, _tmp) = test_store();
    st.limits.unpack = 1 << 16;
    let zip = make_zip(vec![entry(&lib_name("abc"), &good), entry("assets/bomb", &vec![0u8; 1 << 24])]);
    says(st.stage_reader(Cursor::new(zip), "p.zip"), "unpacks to more");
}

#[test]
fn packages_too_many_files() {
    let good = good_core_bytes();
    let (mut st, _tmp) = test_store();
    st.limits.entries = 3;
    let mut e = vec![entry(&lib_name("abc"), &good)];
    for i in 0..5 {
        e.push(entry(&format!("assets/{i}"), b"x"));
    }
    says(st.stage_reader(Cursor::new(make_zip(e)), "p.zip"), "more than 3");
}

#[test]
fn versions_and_tampering() {
    let good = good_core_bytes();
    let (st, _tmp) = test_store();
    let name = lib_name("abc");
    let first = st.stage_reader(Cursor::new(good.clone()), &name).unwrap();
    st.commit(&first, "abc").unwrap();
    let mut v2 = good.clone();
    v2.extend_from_slice(&[1, 2, 3, 4]);
    let second = st.stage_reader(Cursor::new(v2.clone()), &name).unwrap();
    assert_ne!(first.sha256, second.sha256, "the two versions should differ");
    st.commit(&second, "abc").unwrap();
    assert!(
        st.verify("abc", &first.sha256).state == "ok" && st.verify("abc", &second.sha256).state == "ok",
        "both versions should still be there"
    );
    let p = st.core_path("abc", &second.sha256);
    let mut changed = v2.clone();
    changed.push(9);
    fs::write(&p, &changed).unwrap();
    let got = st.verify("abc", &second.sha256);
    assert!(got.state == "changed" && !got.found.is_empty() && got.found != second.sha256, "a changed file: {got:?}");
    fs::remove_file(&p).unwrap();
    assert_eq!(st.verify("abc", &second.sha256).state, "missing", "a missing file should say so");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/bin/sh", &p).unwrap();
        assert_eq!(st.verify("abc", &second.sha256).state, "link", "a link should be refused");
    }
    let third = st.stage_reader(Cursor::new(good), &name).unwrap();
    fs::write(&third.library, b"swapped after the test").unwrap();
    let e = st.commit(&third, "abc").unwrap_err();
    assert!(e.0.contains("changed after"), "a file swapped after testing: {e}");
}

#[test]
fn the_same_file_again_keeps_what_came_with_it() {
    let good = good_core_bytes();
    let (st, _tmp) = test_store();
    let lib = lib_name("abc");
    let first = st.stage_reader(Cursor::new(make_zip(vec![entry(&lib, &good), entry("assets/one.txt", b"1")])), "p.zip").unwrap();
    st.commit(&first, "abc").unwrap();
    let again = st.stage_reader(Cursor::new(good), &lib).unwrap();
    st.commit(&again, "abc").unwrap();
    let assets = st.assets_path("abc", &first.sha256).expect("the assets went");
    assert!(assets.join("one.txt").exists(), "the assets went");
    assert_eq!(st.verify("abc", &first.sha256).state, "ok", "the file itself should still be right");
}

#[test]
fn placed_files() {
    let good = good_core_bytes();
    let (st, tmp) = test_store();
    let folder = st.placed[0].clone();
    fs::create_dir_all(&folder).unwrap();
    let name = lib_name("here");
    fs::write(folder.join(&name), &good).unwrap();
    fs::write(folder.join("here_libretro.info"), br#"license = "MIT""#).unwrap();
    let outside_dir = tempfile::tempdir().unwrap();
    let outside = outside_dir.path().join(format!("out_libretro{}", library_ext()));
    fs::write(&outside, &good).unwrap();
    let link = lib_name("link");
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&outside, folder.join(&link)).is_ok();
    #[cfg(not(unix))]
    let linked = false;
    let (mut key, mut link_key) = (String::new(), String::new());
    for p in st.list_placed() {
        if p.name == name {
            key = p.key;
        } else if p.name == link {
            link_key = p.key;
            assert!(!p.refuse.is_empty(), "a link should be listed as refused");
        }
    }
    assert!(!key.is_empty(), "the file wasn't listed");
    for bad in ["", "0/../../evil", &format!("0/{name}/.."), &format!("9/{name}"), &outside.to_string_lossy()] {
        assert!(st.stage_placed(bad).is_err(), "stage_placed({bad:?}) should fail");
    }
    if linked {
        let e = st.stage_placed(&link_key).unwrap_err();
        assert!(e.0.contains("link"), "a link out of the folder: {e}");
    }
    let s = st.stage_placed(&key).unwrap();
    assert!(s.has_info && s.info.as_ref().is_some_and(|i| i.license == "MIT"), "the info beside it should come along: {:?}", s.info);
    st.commit(&s, "here").unwrap();
    assert!(!folder.join(&name).exists(), "the placed file should have moved");
    assert!(!folder.join("here_libretro.info").exists(), "and its info with it");
    drop(tmp);
}

#[test]
fn suggest_id_names_a_core_from_its_file() {
    for (input, want) in [
        ("foo_libretro.dll", "foo"),
        ("Foo Bar_libretro.so", "foo_bar"),
        ("mgba_libretro.dll", "mgba-custom"), // our table's name
        ("snes9x_libretro.dll", "snes9x"),    // known, so it keeps its non-commercial label
        ("...weird...name.dll", "weird_name"),
        ("!!!.dll", "custom-core"),
    ] {
        assert_eq!(suggest_id(input, ""), want, "suggest_id({input:?})");
    }
    assert_eq!(suggest_id("core.dll", "My Core 2"), "my_core_2", "a file with no real name takes the core's");
}

#[test]
fn check_fetch_url_refuses_what_is_not_public() {
    for bad in [
        "",
        "not a url",
        "http://example.com/core.so",
        "ftp://example.com/core.so",
        "file:///etc/passwd",
        "gopher://example.com",
        "https://user:pw@example.com/x",
        "https://localhost/x",
        "https://LOCALHOST./x",
        "https://foo.localhost/x",
        "https://nas/x",
        "https://nas.local/x",
        "https://router.lan/x",
        "https://127.0.0.1/x",
        "https://10.0.0.1/x",
        "https://192.168.1.1/x",
        "https://172.16.0.1/x",
        "https://169.254.169.254/latest/meta-data",
        "https://[::1]/x",
        "https://[fe80::1]/x",
        "https://[::ffff:127.0.0.1]/x",
        "https://0.0.0.0/x",
    ] {
        assert!(check_fetch_url(bad).is_err(), "{bad:?} should be refused");
    }
    for good in ["https://example.com/core.so", "https://example.com:8443/a/b.zip?x=1"] {
        assert!(check_fetch_url(good).is_ok(), "{good:?}: {:?}", check_fetch_url(good).err());
    }
}

#[test]
fn check_file_name_refuses_what_means_a_path() {
    for bad in ["", "a/b", "a\\b", "c:x", "..", "a..b", ".hidden", "ends.", "ends ", "CON.txt", "lpt1", "a\x01b"] {
        assert!(check_file_name(bad).is_err(), "{bad:?}");
    }
    assert!(check_file_name("fine_libretro.so").is_ok());
    assert!(check_file_name(&"x".repeat(201)).is_err());
}

#[derive(Clone)]
enum Page {
    Body(Vec<u8>),
    Redirect(String),
    Huge,
    Endless,
}

/// A client that answers from a small site, whatever host it is asked for, as a real one would after
/// resolving to a machine: it follows redirects, asking the check before each.
fn site(pages: HashMap<String, Page>, requests: Arc<Mutex<Vec<String>>>) -> FakeFetch {
    FakeFetch(Box::new(move |req: &FetchRequest<'_>| {
        let mut url = Url::parse(req.url).unwrap();
        let mut via = 0;
        loop {
            via += 1;
            requests.lock().unwrap().push(url.to_string());
            match pages.get(url.path()) {
                Some(Page::Redirect(to)) => {
                    let next = url.join(to).unwrap();
                    (req.redirect)(next.as_str(), via).map_err(FetchError::Refused)?;
                    url = next;
                }
                Some(Page::Body(b)) => return Ok(answer(200, url.as_str(), b.clone())),
                Some(Page::Huge) => {
                    return Ok(Fetched {
                        status: 200,
                        final_url: url.to_string(),
                        content_length: Some(1 << 40),
                        body: Box::new(io::empty()),
                    });
                }
                Some(Page::Endless) => {
                    return Ok(Fetched { status: 200, final_url: url.to_string(), content_length: None, body: Box::new(io::repeat(0)) });
                }
                None => return Ok(answer(404, url.as_str(), vec![])),
            }
        }
    }))
}

#[test]
fn stage_url_fetches_what_is_public() {
    let good = good_core_bytes();
    let mut pages = HashMap::new();
    pages.insert(format!("/fine_libretro{}", library_ext()), Page::Body(good.clone()));
    pages.insert("/fine.zip".into(), Page::Body(make_zip(vec![entry(&lib_name("fine"), &good)])));
    pages.insert("/noname".into(), Page::Body(good.clone()));
    pages.insert("/page".into(), Page::Body(b"<!doctype html><html>not a core</html>".to_vec()));
    pages.insert("/big".into(), Page::Huge);
    pages.insert("/endless".into(), Page::Endless);
    pages.insert("/loop".into(), Page::Redirect("/loop".into()));
    pages.insert("/redirect-http".into(), Page::Redirect("http://cores.example.com/fine.zip".into()));
    pages.insert("/redirect-local".into(), Page::Redirect("https://127.0.0.1/secret".into()));
    pages.insert("/redirect-cloud".into(), Page::Redirect("https://169.254.169.254/latest".into()));
    pages.insert("/redirect-name".into(), Page::Redirect("https://nas.local/x".into()));
    pages.insert("/redirect-away".into(), Page::Redirect("https://other.example.com/fine.zip".into()));
    pages.insert("/fine-by-redirect".into(), Page::Redirect("/fine.zip".into()));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let (mut st, _tmp) = test_store();
    st.client = Some(Arc::new(site(pages, requests.clone())));
    let host = "https://cores.example.com";

    let s = st.stage_url(&format!("{host}/fine_libretro{}", library_ext())).unwrap();
    assert!(s.source == "url" && s.source_url.contains("cores.example.com") && suggest_id(&s.orig_name, "") == "fine", "got {s:?}");
    st.discard(&s);
    assert!(!s.dir.exists(), "discard removes a stage");
    st.discard(&st.stage_url(&format!("{host}/fine.zip")).unwrap());
    st.discard(&st.stage_url(&format!("{host}/noname")).unwrap());
    st.discard(&st.stage_url(&format!("{host}/fine-by-redirect")).unwrap());

    let cases = [
        ("not https", "http://cores.example.com/fine.zip", "https"),
        ("a private address", "https://192.168.1.10/x", "public internet"),
        ("redirect to http", "/redirect-http", "https"),
        ("redirect to this machine", "/redirect-local", "public internet"),
        ("redirect to the cloud's metadata address", "/redirect-cloud", "public internet"),
        ("redirect to a local name", "/redirect-name", "public internet"),
        ("redirect loop", "/loop", "too many"),
        ("a web page", "/page", "web page"),
        ("not found", "/missing", "404"),
        ("claims to be huge", "/big", "larger"),
    ];
    for (name, url, want) in cases {
        let url = if url.starts_with('/') { format!("{host}{url}") } else { url.to_string() };
        match st.stage_url(&url) {
            Err(e) if e.0.contains(want) => {}
            other => panic!("{name}: got {other:?}"),
        }
    }
    assert_eq!(staging_count(&st), 0, "refusals left things behind");

    let mut small = st.limits;
    small.package = 1 << 20;
    let (mut st2, _tmp2) = test_store();
    st2.client = st.client.clone();
    st2.limits = small;
    says(st2.stage_url(&format!("{host}/endless")), "larger");
    assert_eq!(staging_count(&st2), 0);

    // Nothing was asked of the local machine: the check came before any connection.
    let seen = requests.lock().unwrap().clone();
    assert!(
        !seen.iter().any(|u| u.contains("127.0.0.1") || u.contains("169.254") || u.contains("nas.local") || u.contains("192.168")),
        "{seen:?}"
    );
}

#[test]
fn stage_url_with_no_client_does_not_fetch() {
    let (st, _tmp) = test_store();
    assert!(st.stage_url("https://cores.example.com/x").is_err(), "a store with no client must not fall back to an unprotected one");
}

#[test]
fn stage_url_reports_a_download_that_stops_arriving() {
    struct Stalls;
    impl Read for Stalls {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::TimedOut, "idle"))
        }
    }
    let (mut st, _tmp) = test_store();
    st.client = Some(Arc::new(FakeFetch(Box::new(|req| {
        Ok(Fetched { status: 200, final_url: req.url.into(), content_length: None, body: Box::new(Stalls) })
    }))));
    says(st.stage_url("https://cores.example.com/x_libretro.so"), "stopped arriving");
    st.client = Some(Arc::new(FakeFetch(Box::new(|_| Err(FetchError::Other("dial: address is not on the internet".into()))))));
    says(st.stage_url("https://cores.example.com/x"), "public internet");
    st.client = Some(Arc::new(FakeFetch(Box::new(|_| Err(FetchError::Other("connection refused".into()))))));
    says(st.stage_url("https://cores.example.com/x"), "couldn't be reached: connection refused");
}

#[test]
fn clear_staging_removes_what_was_waiting() {
    let good = good_core_bytes();
    let (st, _tmp) = test_store();
    st.stage_reader(Cursor::new(good), &lib_name("abc")).unwrap();
    assert_eq!(staging_count(&st), 1);
    st.clear_staging();
    assert_eq!(staging_count(&st), 0);
}

#[test]
fn extras_add_info_and_files_to_an_approved_version() {
    let good = good_core_bytes();
    let (st, _tmp) = test_store();
    let s = st.stage_reader(Cursor::new(good), &lib_name("abc")).unwrap();
    st.commit(&s, "abc").unwrap();
    let sum = s.sha256.clone();
    assert!(st.read_version_info("abc", &sum).is_none());
    st.add_extras(Cursor::new(info_text()), "abc.info", "abc", &sum).unwrap();
    assert_eq!(st.read_version_info("abc", &sum).unwrap().license, "GPLv3");
    let (added, kept) = st
        .add_extras(Cursor::new(make_zip(vec![entry("assets/a.txt", b"a"), entry("system/s.bin", b"s")])), "more.zip", "abc", &sum)
        .unwrap();
    assert_eq!((added, kept), (vec!["s.bin".to_string()], vec![]));
    assert!(st.assets_path("abc", &sum).unwrap().join("a.txt").exists());
    let e = st.add_extras(Cursor::new(make_zip(vec![entry("readme.txt", b"x")])), "more.zip", "abc", &sum).unwrap_err();
    assert!(e.0.contains("holds nothing to add"), "{e}");
    let e = st.add_extras(Cursor::new(vec![0u8; 4]), "x.exe", "abc", &sum).unwrap_err();
    assert!(e.0.contains("add a core's .info file"), "{e}");
    let e = st.add_extras(io::repeat(b'x').take(MAX_INFO_SIZE as u64 + 10), "big.info", "abc", &sum).unwrap_err();
    assert!(e.0.contains("too long"), "{e}");
    // The core's own file never changes this way.
    assert_eq!(st.verify("abc", &sum).state, "ok");
    // Removing the core takes only what it added.
    st.remove_core("abc", &["s.bin".to_string(), "../escape".to_string()]).unwrap();
    assert!(!st.system.join("s.bin").exists());
    assert!(!st.dir.join("abc").exists());
    assert!(st.remove_core("../x", &[]).is_err());
}

#[test]
fn a_version_can_be_removed_alone() {
    let good = good_core_bytes();
    let (st, _tmp) = test_store();
    let s = st.stage_reader(Cursor::new(good), &lib_name("abc")).unwrap();
    st.commit(&s, "abc").unwrap();
    st.remove_version("abc", &s.sha256);
    assert_eq!(st.verify("abc", &s.sha256).state, "missing");
}

#[test]
fn hash_and_scan_sees_a_word_across_a_read_boundary() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("big.bin");
    let mut b = vec![0u8; (1 << 20) - 5];
    b.extend_from_slice(b"glCreateShader");
    b.extend_from_slice(&[0u8; 100]);
    fs::write(&p, &b).unwrap();
    let (sum, size, gpu) = hash_and_scan(&p).unwrap();
    assert!(gpu, "a word split by the end of a read is still found");
    assert_eq!(size, b.len() as u64);
    assert_eq!(sum, hash_file(&p).unwrap());
    fs::write(&p, vec![0u8; 3000]).unwrap();
    assert!(!hash_and_scan(&p).unwrap().2);
}
