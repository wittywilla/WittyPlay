// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Downloads come from an in-memory [`Fetcher`]; nothing touches the network.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

use crate::catalog::*;
use crate::configfile;
use crate::error::Error;
use crate::install::*;
use crate::manual::*;
use crate::own::*;
use crate::schemas::*;
use crate::settings::*;

// ------------------------------------------------------------------ helpers

fn hash(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// A body served from memory, with the Range and cut-short behaviour the install code carries on
/// from.
struct Mock {
    body: Vec<u8>,
    cut: AtomicBool,
    ranges: AtomicI32,
}

struct Cut {
    data: Cursor<Vec<u8>>,
}
impl Read for Cut {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.data.read(buf)?;
        if n == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "the connection was cut"));
        }
        Ok(n)
    }
}

impl Fetcher for Mock {
    fn get(&self, req: &FetchRequest) -> crate::Result<FetchResponse> {
        if req.url.ends_with("/redirect") {
            check_redirect("https://evil.example/x", &req.hosts, 0)?;
        }
        if req.range_from.is_some() {
            self.ranges.fetch_add(1, Ordering::Relaxed);
        }
        let len = self.body.len() as u64;
        if self.cut.load(Ordering::Relaxed) {
            // Say how much is coming, send a part, and hang up.
            return Ok(FetchResponse {
                status: 200,
                reason: "OK".into(),
                content_length: Some(len),
                content_range: None,
                final_url: req.url.clone(),
                body: Box::new(Cut { data: Cursor::new(self.body[..20000.min(self.body.len())].to_vec()) }),
            });
        }
        match req.range_from {
            Some(n) if n < len => Ok(FetchResponse {
                status: 206,
                reason: "Partial Content".into(),
                content_length: Some(len - n),
                content_range: Some(format!("bytes {n}-{}/{len}", len - 1)),
                final_url: req.url.clone(),
                body: Box::new(Cursor::new(self.body[n as usize..].to_vec())),
            }),
            Some(_) => Ok(FetchResponse {
                status: 416,
                reason: "Range Not Satisfiable".into(),
                content_length: Some(0),
                content_range: None,
                final_url: req.url.clone(),
                body: Box::new(Cursor::new(Vec::new())),
            }),
            None => Ok(FetchResponse {
                status: 200,
                reason: "OK".into(),
                content_length: Some(len),
                content_range: None,
                final_url: req.url.clone(),
                body: Box::new(Cursor::new(self.body.clone())),
            }),
        }
    }
}

const BASE: &str = "https://127.0.0.1:4443";

/// An installer serving one body, and a folder for it.
fn server(body: &[u8]) -> (Installer, tempfile::TempDir, Arc<Mock>) {
    let dir = tempfile::tempdir().unwrap();
    let mock = Arc::new(Mock { body: body.to_vec(), cut: AtomicBool::new(false), ranges: AtomicI32::new(0) });
    let mut inst = Installer::with_fetcher(dir.path(), mock.clone());
    inst.hosts = Some(vec!["127.0.0.1".into()]);
    inst.goos = "linux".into();
    inst.goarch = "amd64".into();
    (inst, dir, mock)
}

fn emu(url: &str, sum: &str, archive: &str, entry: &str) -> Emulator {
    Emulator {
        id: "test".into(),
        name: "Test".into(),
        version: "1.0".into(),
        artifacts: vec![Artifact {
            os: "linux".into(),
            arch: "amd64".into(),
            url: url.into(),
            sha256: sum.into(),
            archive: archive.into(),
            entry: entry.into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn zip_of(files: &[(&str, &str)], links: &[(&str, &str)]) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).unix_permissions(0o755);
    for (name, body) in files {
        zw.start_file(*name, opts).unwrap();
        zw.write_all(body.as_bytes()).unwrap();
    }
    for (name, target) in links {
        zw.add_symlink(*name, *target, opts).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

/// A tar header written byte by byte, so names the tar crate would refuse can be tested.
fn tar_raw(buf: &mut Vec<u8>, name: &str, kind: u8, mode: u32, body: &[u8], link: &str) {
    let mut h = tar::Header::new_old();
    {
        let old = h.as_old_mut();
        old.name[..name.len()].copy_from_slice(name.as_bytes());
        old.linkname[..link.len()].copy_from_slice(link.as_bytes());
    }
    h.set_mode(mode);
    h.set_size(body.len() as u64);
    h.set_entry_type(tar::EntryType::new(kind));
    h.set_cksum();
    buf.extend_from_slice(h.as_bytes());
    buf.extend_from_slice(body);
    let pad = (512 - body.len() % 512) % 512;
    buf.extend(std::iter::repeat_n(0u8, pad));
}

fn tar_end(buf: &mut Vec<u8>) {
    buf.extend(std::iter::repeat_n(0u8, 1024));
}

fn gz(b: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(b).unwrap();
    e.finish().unwrap()
}

fn vals(list: &[(&str, Json)]) -> Values {
    list.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

fn file_target(f: FileTarget) -> Setting {
    Setting {
        key: "a".into(),
        kind: KIND_TEXT.into(),
        label: "A".into(),
        default: json!(""),
        scope: SCOPE_USER.into(),
        apply: Some(Apply { file: Some(f), ..Default::default() }),
        ..Default::default()
    }
}

fn ft(file: &str, format: &str, path: &[&str]) -> FileTarget {
    FileTarget { file: file.into(), format: format.into(), path: path.iter().map(|s| s.to_string()).collect(), ..Default::default() }
}

// ------------------------------------------------------------------ catalog

#[test]
fn builtin_manifest_is_valid() {
    let m = builtin().unwrap();
    for id in ["pcsx2", "dolphin", "duckstation", "ppsspp", "xemu", "cemu", "rpcs3", "melonds", "flycast"] {
        assert!(find(id).is_some(), "{id} is missing from the built-in list");
    }
    for e in &m.emulators {
        for a in &e.artifacts {
            // A hash is either checked or plainly a placeholder: nothing in between that looks real.
            assert!(a.sha256 == PLACEHOLDER || VALID_HASH.is_match(&a.sha256), "{}: sha256 {:?}", e.id, a.sha256);
        }
        assert!(
            !e.image.pinned().is_empty() || e.image.digest == PLACEHOLDER,
            "{}: an image digest that's neither pinned nor a placeholder",
            e.id
        );
    }
    // No Switch or Switch 2 emulator is ever offered for download: each is added by hand, and
    // has no download at all.
    for e in &m.emulators {
        if e.systems.iter().any(|s| s == "switch" || s == "switch2") {
            assert!(e.manual.is_some() && e.artifacts.is_empty(), "{} plays the Switch and must be added by hand", e.id);
        }
    }
    for id in ["ryujinx", "lichii"] {
        let e = find(id).filter(|e| e.manual.is_some()).unwrap_or_else(|| panic!("{id} isn't in the list to add by hand"));
        let inst = Installer::new(tempfile::tempdir().unwrap().path());
        assert!(matches!(inst.install(&Cancel::new(), &e), Err(Error::Manual)), "{id} could be installed");
        let man = e.manual.as_ref().unwrap();
        for goos in ["linux", "windows", "darwin"] {
            assert!(man.programs.get(goos).is_some_and(|p| !p.is_empty()), "{id} says nothing for {goos}");
            assert!(man.place.get(goos).is_some_and(|p| !p.is_empty()), "{id} places nothing for {goos}");
        }
    }
    // Every platform with a download that runs natively plays here: a Mac and Windows have
    // downloads of every emulator whose project publishes one.
    for id in ["pcsx2", "dolphin", "ppsspp", "xemu", "cemu", "rpcs3", "melonds", "flycast"] {
        let e = find(id).unwrap();
        for (os, arch) in [("darwin", "arm64"), ("windows", "amd64")] {
            assert!(e.for_platform(os, arch).is_some(), "{id} has no download for {os}/{arch}");
        }
    }
}

/// Each emulator: its version, licence, builds and
/// the number of entries in its settings schema.
#[test]
fn builtin_emulator_rows() {
    type Row = (&'static str, &'static str, &'static str, &'static [&'static str], Option<usize>);
    let rows: [Row; 11] = [
        ("pcsx2", "2.8.2", "GPL-3.0-or-later", &["darwin/amd64", "linux/amd64", "windows/amd64"], Some(346)),
        ("dolphin", "2609b", "GPL-2.0-or-later", &["darwin/universal", "windows/amd64", "windows/arm64"], Some(405)),
        ("duckstation", "0.1-12442", "CC-BY-NC-ND-4.0", &["linux/amd64"], None),
        (
            "ppsspp",
            "1.20.4",
            "GPL-2.0-or-later",
            &["darwin/universal", "linux/amd64", "linux/arm64", "windows/amd64", "windows/arm64"],
            Some(335),
        ),
        (
            "xemu",
            "0.8.139",
            "GPL-2.0-or-later",
            &["darwin/universal", "linux/amd64", "linux/arm64", "windows/amd64", "windows/arm64"],
            Some(59),
        ),
        ("cemu", "2.6", "MPL-2.0", &["darwin/amd64", "linux/amd64", "windows/amd64"], Some(70)),
        (
            "rpcs3",
            "0.0.43-20582",
            "GPL-2.0-only",
            &["darwin/amd64", "darwin/arm64", "linux/amd64", "linux/arm64", "windows/amd64", "windows/arm64"],
            Some(256),
        ),
        (
            "melonds",
            "1.1",
            "GPL-3.0-or-later",
            &["darwin/universal", "freebsd/amd64", "linux/amd64", "linux/arm64", "windows/amd64", "windows/arm64"],
            Some(103),
        ),
        ("flycast", "2.7", "GPL-2.0-only", &["darwin/universal", "linux/amd64", "windows/amd64"], Some(114)),
        ("ryujinx", "1.3.3", "MIT", &[], Some(78)),
        ("lichii", "build-160", "GPL-3.0-or-later", &[], Some(428)),
    ];
    for (id, version, licence, builds, schema) in rows {
        let e = find(id).unwrap_or_else(|| panic!("{id} is missing"));
        assert_eq!(e.version, version, "{id}");
        assert_eq!(e.license, licence, "{id}");
        let mut got: Vec<String> = e.artifacts.iter().map(|a| format!("{}/{}", a.os, a.arch)).collect();
        got.sort();
        assert_eq!(got, builds, "{id}");
        assert_eq!(generated_settings(id).len(), schema.unwrap_or(0), "{id} schema entries");
        // Installed only by an administrator who accepts its licence: the licence's text is
        // there to show first, and the entry has the address of one.
        assert!(!e.license_url.is_empty(), "{id}: no licence address");
    }
}

#[test]
fn manifest_rejects_bad_entries() {
    let base = r#"{"id":"x","name":"X","systems":["s"],"license":"MIT","upstream":"https://example.org","version":"1.0","display":"x11","stream":"pipe","image":{"ref":"ghcr.io/a/b:1","digest":"TODO"},"artifacts":[%s]}"#;
    let art = |url: &str, sum: &str, archive: &str, entry: &str| {
        format!(r#"{{"os":"linux","arch":"amd64","url":"{url}","sha256":"{sum}","archive":"{archive}","entry":"{entry}"}}"#)
    };
    let cases = [
        ("http", art("http://github.com/a", "TODO", "zip", "x")),
        ("bad host", art("https://evil.example/a", "TODO", "zip", "x")),
        ("short hash", art("https://github.com/a", "abc", "zip", "x")),
        ("upper hash", art("https://github.com/a", &"A".repeat(64), "zip", "x")),
        ("bad archive", art("https://github.com/a", "TODO", "rar", "x")),
        ("entry out", art("https://github.com/a", "TODO", "zip", "../x")),
    ];
    for (name, a) in cases {
        let doc = format!(r#"{{"schema":1,"emulators":[{}]}}"#, base.replacen("%s", &a, 1));
        assert!(parse(doc.as_bytes()).is_err(), "{name}: accepted");
    }
    let good = format!(r#"{{"schema":1,"emulators":[{}]}}"#, base.replacen("%s", &art("https://github.com/a", "TODO", "zip", "x"), 1));
    parse(good.as_bytes()).unwrap_or_else(|e| panic!("a good entry was refused: {e}"));
    assert!(
        parse(good.replacen(r#""digest":"TODO""#, r#""digest":"sha256:1234""#, 1).as_bytes()).is_err(),
        "a short image digest was accepted"
    );
    assert!(
        parse(good.replacen(r#""stream":"pipe""#, r#""stream":"kasmvnc","display":"wayland""#, 1).as_bytes()).is_err(),
        "KasmVNC on Wayland was accepted"
    );
    // The list is read strictly: a field nobody knows is an error.
    assert!(parse(good.replacen(r#""id":"x""#, r#""id":"x","surprise":1"#, 1).as_bytes()).is_err());
}

/// An emulator draws to X11, to Wayland or to nothing, and its picture goes out through the input agent
/// (`pipe`) or as a desktop (`kasmvnc`, which shows an X display and so needs X11).
#[test]
fn each_display_and_stream_kind_is_taken_or_refused() {
    let entry = |display: &str, stream: &str| {
        format!(
            r#"{{"schema":1,"emulators":[{{"id":"x","name":"X","systems":["s"],"license":"MIT","upstream":"https://example.org","version":"1.0","display":"{display}","stream":"{stream}","image":{{"ref":"ghcr.io/a/b:1","digest":"TODO"}},"artifacts":[{{"os":"linux","arch":"amd64","url":"https://github.com/a","sha256":"TODO","archive":"zip","entry":"x"}}]}}]}}"#
        )
    };
    for display in [DISPLAY_X11, DISPLAY_WAYLAND, DISPLAY_HEADLESS] {
        let m = parse(entry(display, STREAM_PIPE).as_bytes()).unwrap_or_else(|e| panic!("{display}: {e}"));
        assert_eq!((m.emulators[0].display.as_str(), m.emulators[0].stream.as_str()), (display, STREAM_PIPE));
        let desktop = parse(entry(display, STREAM_KASMVNC).as_bytes());
        assert_eq!(desktop.is_ok(), display == DISPLAY_X11, "{display} as a desktop: {desktop:?}");
    }
    for (display, stream) in [("x12", STREAM_PIPE), ("", STREAM_PIPE), (DISPLAY_X11, "vnc"), (DISPLAY_X11, "")] {
        assert!(parse(entry(display, stream).as_bytes()).is_err(), "{display:?} {stream:?} was taken");
    }
}

#[test]
fn urls_lose_logins_and_queries() {
    let raw = "http://me:pw@example.com/x.zip?token=abc#f";
    assert_eq!(safe_url(raw), "http://example.com/x.zip");
    let hosts = vec!["example.com".to_string()];
    let errs = [
        check_url(raw, &hosts).unwrap_err().to_string(),
        check_url("https://me:pw@example.com/x?token=abc", &hosts).unwrap_err().to_string(),
        clean_url_error(&format!("Get \"{raw}\": refused"), raw),
    ];
    for err in errs {
        assert!(!err.contains("token") && !err.contains("pw"), "an error kept the login or query: {err}");
    }
}

#[test]
fn builtin_downloads_are_pinned() {
    let m = builtin().unwrap();
    for e in &m.emulators {
        assert!(
            !(e.license.is_empty() || e.license_url.is_empty() || e.requires.memory_mb == 0 || e.requires.cpus == 0.0),
            "{}: no licence address or no requirements",
            e.id
        );
        assert!(e.version != PLACEHOLDER || e.artifacts.is_empty(), "{}: a download without a version", e.id);
        for a in &e.artifacts {
            assert!(
                !a.placeholder() && VALID_HASH.is_match(&a.sha256),
                "{} {}/{}: the download isn't pinned to a hash",
                e.id,
                a.os,
                a.arch
            );
            assert!(a.size > 0 && a.size <= DEFAULT_MAX_DOWNLOAD, "{} {}/{}: size {}", e.id, a.os, a.arch, a.size);
            assert!(
                ["linux", "darwin", "windows", "freebsd"].contains(&a.os.as_str())
                    && ["amd64", "arm64", ARCH_UNIVERSAL].contains(&a.arch.as_str())
                    && !(a.arch == ARCH_UNIVERSAL && a.os != "darwin"),
                "{}: a download for {}/{}, where nothing runs an emulator",
                e.id,
                a.os,
                a.arch
            );
            // Pinned to a release by its tag (or Dolphin's numbered builds), never "latest": a
            // moving address would only ever fail its hash.
            let tagged = a.url.starts_with("https://github.com/") && a.url.contains("/releases/download/");
            let dolphin = a.url.starts_with("https://dl.dolphin-emu.org/releases/");
            assert!((tagged || dolphin) && !a.url.contains("/latest/"), "{}: {} isn't a tagged release asset", e.id, a.url);
        }
        check_settings(&e.settings).unwrap_or_else(|err| panic!("{}: {err}", e.id));
    }
}

// ------------------------------------------------------------------ install

#[test]
fn install_zip_and_uninstall() {
    let body = zip_of(&[("bin/emu", "#!/bin/sh\n"), ("share/readme", "hi")], &[("emu", "bin/emu")]);
    let (inst, dir, _) = server(&body);
    let got = inst.install(&Cancel::new(), &emu(&format!("{BASE}/emu.zip"), &hash(&body), ARCHIVE_ZIP, "bin/emu")).unwrap();
    assert_eq!(got.dir, dir.path().join("emulators").join("test").join("1.0"));
    let prog = got.dir.join("bin").join("emu");
    assert!(prog.is_file(), "the program isn't there");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(fs::metadata(&prog).unwrap().permissions().mode() & 0o100 != 0, "the program isn't executable");
    }
    let list = inst.list().unwrap();
    assert!(list.len() == 1 && list[0].sha256 == hash(&body), "installed state: {list:?}");
    // Nothing is left staged.
    let left: Vec<_> = fs::read_dir(dir.path().join("emulators").join("test")).unwrap().collect();
    assert_eq!(left.len(), 1, "left behind: {left:?}");
    inst.uninstall("test").unwrap();
    assert!(!got.dir.exists(), "still there after uninstalling");
    assert!(matches!(inst.uninstall("test"), Err(Error::NotInstalled)), "uninstalling twice");
}

#[test]
fn install_app_image() {
    let body = b"\x7fELF pretend AppImage".to_vec();
    let (inst, _d, _) = server(&body);
    let got = inst.install(&Cancel::new(), &emu(&format!("{BASE}/e.AppImage"), &hash(&body), ARCHIVE_APPIMAGE, "Emu.AppImage")).unwrap();
    let p = got.dir.join("Emu.AppImage");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(fs::metadata(&p).unwrap().permissions().mode() & 0o111 != 0, "the AppImage isn't executable");
    }
    assert!(p.is_file());
}

#[test]
fn install_tar_gz() {
    let mut t = Vec::new();
    tar_raw(&mut t, "emu/", b'5', 0o755, b"", "");
    tar_raw(&mut t, "emu/run", b'0', 0o4755, b"hi", "");
    tar_end(&mut t);
    let body = gz(&t);
    let (inst, _d, _) = server(&body);
    let got = inst.install(&Cancel::new(), &emu(&format!("{BASE}/e.tgz"), &hash(&body), ARCHIVE_TAR_GZ, "emu/run")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(got.dir.join("emu").join("run")).unwrap().permissions().mode();
        assert_eq!(mode & 0o7000, 0, "a setuid bit came through");
    }
    assert!(got.dir.join("emu").join("run").is_file());
}

#[test]
fn install_refusals() {
    let body = zip_of(&[("emu", "x")], &[]);
    let (mut inst, _d, _) = server(&body);
    let c = Cancel::new();
    let url = |p: &str| format!("{BASE}{p}");

    let err = inst.install(&c, &emu(&url("/e.zip"), &"0".repeat(64), ARCHIVE_ZIP, "emu")).unwrap_err();
    assert!(matches!(err, Error::Hash { .. }), "bad hash: {err}");
    let err = inst.install(&c, &emu(&url("/e.zip"), PLACEHOLDER, ARCHIVE_ZIP, "emu")).unwrap_err();
    assert!(matches!(err, Error::Placeholder), "placeholder: {err}");
    let err = inst.install(&c, &emu("https://evil.example/e.zip", &hash(&body), ARCHIVE_ZIP, "emu")).unwrap_err();
    assert!(matches!(err, Error::Host(_)), "host off the list: {err}");
    assert!(
        inst.install(&c, &emu(&format!("http{}", &url("/e.zip")[5..]), &hash(&body), ARCHIVE_ZIP, "emu")).is_err(),
        "plain http was accepted"
    );
    let err = inst.install(&c, &emu(&url("/redirect"), &hash(&body), ARCHIVE_ZIP, "emu")).unwrap_err();
    assert!(err.to_string().contains("somewhere else"), "a redirect off the list: {err}");
    let mut nc = emu(&url("/e.zip"), &hash(&body), ARCHIVE_ZIP, "emu");
    nc.non_commercial = true;
    assert!(matches!(inst.install(&c, &nc), Err(Error::NonCommercial)), "non-commercial");
    // A .tar.xz is opened now; one that isn't really xz is refused, and nothing is installed.
    let err = inst.install(&c, &emu(&url("/e.txz"), &hash(&body), ARCHIVE_TAR_XZ, "emu")).unwrap_err();
    assert!(err.to_string().contains("xz"), "not really xz: {err}");
    assert!(
        inst.install(&c, &emu(&url("/e.zip"), &hash(&body), ARCHIVE_ZIP, "missing")).is_err(),
        "an archive without its program was accepted"
    );
    assert!(inst.list().unwrap().is_empty(), "a refused install left state");

    // A developer may allow a placeholder, and the result says it wasn't checked.
    inst.allow_placeholders = true;
    let got = inst.install(&c, &emu(&url("/e.zip"), PLACEHOLDER, ARCHIVE_ZIP, "emu")).unwrap();
    assert!(got.unverified && got.sha256 == hash(&body), "an allowed placeholder: {got:?}");
}

#[test]
fn install_oversize() {
    let body = vec![b'a'; 4096];
    let (mut inst, _d, _) = server(&body);
    inst.max_download = 1024;
    let err = inst.install(&Cancel::new(), &emu(&format!("{BASE}/e"), &hash(&body), ARCHIVE_APPIMAGE, "e")).unwrap_err();
    assert!(matches!(err, Error::TooLarge), "oversize download: {err}");
    // Small to download, large unpacked.
    let z = zip_of(&[("emu", &"z".repeat(1 << 20))], &[]);
    let (mut inst2, _d2, _) = server(&z);
    inst2.max_unpacked = 1 << 10;
    let err = inst2.install(&Cancel::new(), &emu(&format!("{BASE}/e.zip"), &hash(&z), ARCHIVE_ZIP, "emu")).unwrap_err();
    assert!(matches!(err.root(), Error::TooLarge), "oversize unpacked: {err}");
}

#[test]
fn zip_slip_and_links() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("dotdot", zip_of(&[("../evil", "x"), ("emu", "x")], &[])),
        ("deep dotdot", zip_of(&[("a/../../evil", "x"), ("emu", "x")], &[])),
        ("absolute", zip_of(&[("/etc/evil", "x"), ("emu", "x")], &[])),
        ("backslash", zip_of(&[("..\\evil", "x"), ("emu", "x")], &[])),
        ("link out", zip_of(&[("emu", "x")], &[("l", "../../etc")])),
        ("link absolute", zip_of(&[("emu", "x")], &[("l", "/etc/passwd")])),
        ("through a link", zip_of(&[("emu", "x")], &[("l", "d"), ("l/x", "x")])),
    ];
    for (name, body) in cases {
        let (inst, dir, _) = server(&body);
        let r = inst.install(&Cancel::new(), &emu(&format!("{BASE}/e.zip"), &hash(&body), ARCHIVE_ZIP, "emu"));
        assert!(r.is_err(), "{name}: accepted");
        assert!(!dir.path().join("evil").exists(), "{name}: wrote outside");
    }

    // The same rules for tar.
    let mut t = Vec::new();
    tar_raw(&mut t, "../evil", b'0', 0o644, b"x", "");
    tar_end(&mut t);
    let body = gz(&t);
    let (inst, _d, _) = server(&body);
    assert!(
        inst.install(&Cancel::new(), &emu(&format!("{BASE}/e.tgz"), &hash(&body), ARCHIVE_TAR_GZ, "emu")).is_err(),
        "tar slip accepted"
    );
    let mut t = Vec::new();
    tar_raw(&mut t, "hard", b'1', 0o644, b"", "/etc/passwd");
    tar_end(&mut t);
    let body = gz(&t);
    let (inst, _d, _) = server(&body);
    assert!(
        inst.install(&Cancel::new(), &emu(&format!("{BASE}/e.tgz"), &hash(&body), ARCHIVE_TAR_GZ, "emu")).is_err(),
        "a hard link was accepted"
    );
}

#[test]
fn install_carries_on() {
    let body = "0123456789abcdef".repeat(4096).into_bytes(); // 64 KiB
    let (mut inst, dir, mock) = server(&body);
    mock.cut.store(true, Ordering::Relaxed);
    let last = Arc::new(Mutex::new(Progress::default()));
    let l2 = last.clone();
    inst.on_progress = Some(Box::new(move |_, p| {
        if p.phase == PHASE_DOWNLOADING {
            *l2.lock().unwrap() = p.clone();
        }
    }));
    let mut e = emu(&format!("{BASE}/e.AppImage"), &hash(&body), ARCHIVE_APPIMAGE, "Emu.AppImage");
    e.artifacts[0].size = body.len() as i64;

    assert!(inst.install(&Cancel::new(), &e).is_err(), "a download that was cut short installed");
    let part = dir.path().join("emulators").join("test").join(format!(".partial-{}", &hash(&body)[..16]));
    let kept = fs::metadata(&part).expect("what arrived wasn't kept").len();
    assert!(kept > 0 && kept < body.len() as u64, "kept {kept}");
    mock.cut.store(false, Ordering::Relaxed);
    let got = inst.install(&Cancel::new(), &e).unwrap();
    assert_eq!(mock.ranges.load(Ordering::Relaxed), 1, "range requests");
    assert_eq!(last.lock().unwrap().resumed, kept as i64, "resumed");
    assert_eq!(got.sha256, hash(&body));
    assert_eq!(fs::read(got.dir.join("Emu.AppImage")).unwrap(), body, "the installed file isn't the download");
    assert!(!part.exists(), "the partial download was left behind");

    // A part someone changed between tries: the whole file fails its hash, and none of it is kept.
    inst.uninstall("test").unwrap();
    fs::create_dir_all(part.parent().unwrap()).unwrap();
    fs::write(&part, "X".repeat(1000)).unwrap();
    let err = inst.install(&Cancel::new(), &e).unwrap_err();
    assert!(matches!(err, Error::Hash { .. }), "a tampered part: {err}");
    assert!(!part.exists(), "a download that failed its hash was kept");
    assert!(inst.list().unwrap().is_empty(), "something was installed from a download that failed its hash");
}

#[test]
fn install_holds_the_size() {
    let body = b"\x7fELF pretend AppImage, somewhat longer than it should be".to_vec();
    let (inst, _d, _) = server(&body);
    let mut e = emu(&format!("{BASE}/e.AppImage"), &hash(&body), ARCHIVE_APPIMAGE, "Emu.AppImage");
    e.artifacts[0].size = 10;
    let err = inst.install(&Cancel::new(), &e).unwrap_err();
    assert!(matches!(err, Error::TooLarge), "a file larger than the list says: {err}");
    assert!(inst.list().unwrap().is_empty(), "it was installed");
}

#[test]
fn install_for_where_emulators_run() {
    let body = b"\x7fELF".to_vec();
    let (mut inst, _d, _) = server(&body);
    inst.goos = "darwin".into();
    inst.goarch = "arm64".into(); // the server's own machine
    let e = emu(&format!("{BASE}/e.AppImage"), &hash(&body), ARCHIVE_APPIMAGE, "Emu.AppImage");
    let err = inst.install(&Cancel::new(), &e).unwrap_err();
    assert!(matches!(err, Error::NoArtifact), "on a Mac with no word from Docker: {err}");
    inst.platform = Some(Box::new(|| ("linux".into(), "amd64".into()))); // Docker's virtual machine
    inst.install(&Cancel::new(), &e).unwrap();
}

#[test]
fn install_stops_when_cancelled() {
    let body = vec![b'a'; 4096];
    let (inst, _d, _) = server(&body);
    let c = Cancel::new();
    c.cancel();
    let err = inst.install(&c, &emu(&format!("{BASE}/e"), &hash(&body), ARCHIVE_APPIMAGE, "e")).unwrap_err();
    assert!(matches!(err, Error::Cancelled), "{err}");
}

#[test]
fn install_refuses_an_address_the_fetcher_strays_from() {
    struct Strays;
    impl Fetcher for Strays {
        fn get(&self, _req: &FetchRequest) -> crate::Result<FetchResponse> {
            Ok(FetchResponse {
                status: 200,
                reason: "OK".into(),
                content_length: Some(1),
                content_range: None,
                final_url: "https://evil.example/x".into(),
                body: Box::new(Cursor::new(vec![0u8])),
            })
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let mut inst = Installer::with_fetcher(dir.path(), Arc::new(Strays));
    inst.hosts = Some(vec!["127.0.0.1".into()]);
    inst.goos = "linux".into();
    inst.goarch = "amd64".into();
    let err = inst.install(&Cancel::new(), &emu(&format!("{BASE}/e"), &"0".repeat(64), ARCHIVE_APPIMAGE, "e")).unwrap_err();
    assert!(err.to_string().contains("somewhere else"), "{err}");
}

#[test]
fn proxy_comes_from_the_environment_only() {
    // Only reads: nothing is set here, so whatever the host has is what comes back.
    let got = proxy_from_env();
    let want =
        ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    assert_eq!(got, want);
}

// ------------------------------------------------------------------ other archive kinds

#[test]
fn install_tar_xz() {
    let mut t = Vec::new();
    tar_raw(&mut t, "emu/run", b'0', 0o755, b"hello", "");
    tar_end(&mut t);
    let mut w = lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
    w.write_all(&t).unwrap();
    let body = w.finish().unwrap();
    let (inst, _d, _) = server(&body);
    let got = inst.install(&Cancel::new(), &emu(&format!("{BASE}/e.txz"), &hash(&body), ARCHIVE_TAR_XZ, "emu/run")).unwrap();
    assert_eq!(fs::read(got.dir.join("emu").join("run")).unwrap(), b"hello");
}

fn sevenz_of(files: &[(&str, &str, u32)], links: &[(&str, &str)]) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a.7z");
    let mut w = sevenz_rust2::ArchiveWriter::create(&p).unwrap();
    for (name, body, mode) in files {
        let mut e = sevenz_rust2::ArchiveEntry::new_file(name);
        e.has_windows_attributes = true;
        e.windows_attributes = 0x8000 | ((0o100000 | mode) << 16);
        w.push_archive_entry(e, Some(Cursor::new(body.as_bytes().to_vec()))).unwrap();
    }
    for (name, target) in links {
        let mut e = sevenz_rust2::ArchiveEntry::new_file(name);
        e.has_windows_attributes = true;
        e.windows_attributes = 0x8000 | ((0o120000 | 0o777) << 16);
        w.push_archive_entry(e, Some(Cursor::new(target.as_bytes().to_vec()))).unwrap();
    }
    w.finish().unwrap();
    fs::read(&p).unwrap()
}

#[test]
fn install_7z_and_its_refusals() {
    let body = sevenz_of(&[("bin/emu", "#!/bin/sh\n", 0o755), ("share/readme", "hi", 0o644)], &[]);
    let (inst, _d, _) = server(&body);
    let got = inst.install(&Cancel::new(), &emu(&format!("{BASE}/e.7z"), &hash(&body), ARCHIVE_7Z, "bin/emu")).unwrap();
    assert_eq!(fs::read(got.dir.join("share").join("readme")).unwrap(), b"hi");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(fs::metadata(got.dir.join("bin").join("emu")).unwrap().permissions().mode() & 0o100 != 0);
    }
    for (name, body) in [
        ("dotdot", sevenz_of(&[("../evil", "x", 0o644), ("emu", "x", 0o755)], &[])),
        ("link out", sevenz_of(&[("emu", "x", 0o755)], &[("l", "../../etc")])),
        ("backslash", sevenz_of(&[("..\\evil", "x", 0o644), ("emu", "x", 0o755)], &[])),
    ] {
        let (inst, dir, _) = server(&body);
        assert!(inst.install(&Cancel::new(), &emu(&format!("{BASE}/e.7z"), &hash(&body), ARCHIVE_7Z, "emu")).is_err(), "{name}: accepted");
        assert!(!dir.path().join("evil").exists(), "{name}: wrote outside");
    }
    let big = sevenz_of(&[("emu", &"z".repeat(1 << 20), 0o755)], &[]);
    let (mut inst, _d, _) = server(&big);
    inst.max_unpacked = 1 << 10;
    let err = inst.install(&Cancel::new(), &emu(&format!("{BASE}/e.7z"), &hash(&big), ARCHIVE_7Z, "emu")).unwrap_err();
    assert!(matches!(err.root(), Error::TooLarge), "{err}");
}

#[test]
fn a_disk_image_outside_a_mac_is_refused() {
    if cfg!(target_os = "macos") {
        return;
    }
    let body = b"not an image".to_vec();
    let (inst, _d, _) = server(&body);
    let mut e = emu(&format!("{BASE}/e.dmg"), &hash(&body), ARCHIVE_DMG, "x");
    e.artifacts[0].os = "linux".into();
    assert!(inst.install(&Cancel::new(), &e).is_err());
}

#[test]
fn copy_tree_holds_a_folder_to_the_archive_rules() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    fs::create_dir_all(src.path().join("App.app/bin")).unwrap();
    fs::write(src.path().join("App.app/bin/run"), b"x").unwrap();
    fs::write(src.path().join(".background"), b"furniture").unwrap();
    crate::unpack::copy_tree(src.path(), dst.path(), "App.app/bin/run", 1 << 20).unwrap();
    assert!(dst.path().join("App.app/bin/run").is_file());
    assert!(!dst.path().join(".background").exists());
    let dst2 = tempfile::tempdir().unwrap();
    assert!(matches!(crate::unpack::copy_tree(src.path(), dst2.path(), "App.app/bin/run", 0), Err(Error::TooLarge)));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../../outside", src.path().join("App.app/out")).unwrap();
        let dst3 = tempfile::tempdir().unwrap();
        assert!(crate::unpack::copy_tree(src.path(), dst3.path(), "App.app/bin/run", 1 << 20).is_err());
    }
}

// ------------------------------------------------------------------ settings

#[test]
fn settings_are_checked() {
    let list = find("pcsx2").unwrap().settings;
    assert!(!list.is_empty(), "pcsx2 has no settings");
    clean_values(&list, SCOPE_USER, &vals(&[("scale", json!("2")), ("widescreen", json!(true))])).unwrap();
    let err = clean_values(&list, SCOPE_USER, &vals(&[("renderer", json!("vulkan"))])).unwrap_err();
    assert!(matches!(err, Error::Scope { .. }), "a person set an administrator's setting: {err}");
    for bad in [
        vals(&[("scale", json!("5"))]),
        vals(&[("scale", json!(2.0))]),
        vals(&[("widescreen", json!("yes"))]),
        vals(&[("nope", json!(1.0))]),
        vals(&[("biosFolder", json!("/etc"))]),
    ] {
        assert!(clean_values(&list, SCOPE_ADMIN, &bad).is_err(), "{bad:?} was accepted");
    }
    // A file can't raise a person's layer over an administrator's setting.
    let eff = effective(
        &list,
        &vals(&[("renderer", json!("vulkan"))]),
        &vals(&[("renderer", json!("software")), ("scale", json!("3"))]),
        &vals(&[("scale", json!("4"))]),
    );
    assert_eq!(eff["renderer"], json!("vulkan"));
    assert_eq!(eff["scale"], json!("4"));
    assert_eq!(eff["biosFolder"], json!("/bios"));
    // A value that no longer fits (the list changed) falls back rather than reaching the emulator.
    let eff = effective(&list, &vals(&[("scale", json!("99"))]), &Values::new(), &Values::new());
    assert_eq!(eff["scale"], json!("1"), "a stale value was used");
    // Bad schemas don't get into a manifest.
    let ini = |f: &str, key: &str| Apply {
        ini: Some(IniTarget { file: f.into(), section: "s".into(), key: key.into(), values: None }),
        ..Default::default()
    };
    let with = |apply: Option<Apply>, scope: &str| Setting {
        key: "a".into(),
        kind: KIND_TEXT.into(),
        label: "A".into(),
        default: json!(""),
        scope: scope.into(),
        apply,
        ..Default::default()
    };
    let cases: Vec<(&str, Setting)> = vec![
        ("a path out", with(Some(ini("../../etc/passwd", "k")), SCOPE_USER)),
        ("an absolute path", with(Some(ini("/etc/passwd", "k")), SCOPE_USER)),
        ("the loader", with(Some(Apply { env: "LD_PRELOAD".into(), ..Default::default() }), SCOPE_USER)),
        ("the sandbox's", with(Some(Apply { env: "WITTYPLAY_INPUT_TOKEN".into(), ..Default::default() }), SCOPE_USER)),
        ("no scope", with(None, "")),
        (
            "a bad default",
            Setting {
                key: "a".into(),
                kind: KIND_CHOICE.into(),
                label: "A".into(),
                default: json!("z"),
                scope: SCOPE_USER.into(),
                choices: vec![Choice::new("x", "X")],
                ..Default::default()
            },
        ),
        ("a key with =", with(Some(ini("a.ini", "k=v\nx")), SCOPE_USER)),
    ];
    for (name, s) in cases {
        assert!(check_settings(&[s]).is_err(), "{name}: accepted");
    }
}

#[test]
fn setting_values_clean_each_kind() {
    let num = Setting { kind: KIND_NUMBER.into(), min: 1.0, max: 4.0, ..Default::default() };
    assert_eq!(num.clean(&json!(2)), Ok(json!(2.0)));
    assert_eq!(num.clean(&json!(5)), Err("is between 1 and 4".to_string()));
    assert!(num.clean(&json!("2")).is_err());
    let txt = Setting { kind: KIND_TEXT.into(), ..Default::default() };
    assert!(txt.clean(&json!("a\nb")).is_err());
    assert!(txt.clean(&json!("x".repeat(257))).is_err());
    let map = Setting { kind: KIND_MAP.into(), map_of: KIND_TOGGLE.into(), map_keys: vec![Choice::new("a", "A")], ..Default::default() };
    assert_eq!(map.clean(&json!({"a": true})), Ok(json!({"a": true})));
    assert!(map.clean(&json!({"b": true})).is_err());
    assert_eq!(map.clean(&Json::Null), Ok(json!({})));
    // Maps merge across layers.
    let list = vec![Setting { key: "m".into(), label: "M".into(), scope: SCOPE_USER.into(), default: json!({"a": false}), ..map.clone() }];
    let eff = effective(&list, &vals(&[("m", json!({"a": true}))]), &Values::new(), &Values::new());
    assert_eq!(eff["m"], json!({"a": true}));
}

#[test]
fn edit_ini_keeps_the_file() {
    let old = "; PCSX2's own file\r\n[UI]\nTheme = dark\n\n[EmuCore/GS]\nRenderer = 12\nVsyncEnable = 1\n\n[Folders]\nBios = bios\n";
    let got = edit_ini(
        old.as_bytes(),
        &[
            IniEdit::new("EmuCore/GS", "Renderer", "14"),
            IniEdit::new("EmuCore/GS", "upscale_multiplier", "3"),
            IniEdit::new("Folders", "Bios", "/bios"),
            IniEdit::new("New", "Key", "v"),
        ],
    );
    let want = "; PCSX2's own file\n[UI]\nTheme = dark\n\n[EmuCore/GS]\nRenderer = 14\nVsyncEnable = 1\nupscale_multiplier = 3\n\n[Folders]\nBios = /bios\n\n[New]\nKey = v\n";
    assert_eq!(String::from_utf8(got).unwrap(), want);
    assert_eq!(String::from_utf8(edit_ini(b"", &[IniEdit::new("A", "k", "v")])).unwrap(), "[A]\nk = v\n");
}

/// The emulator can write to its settings folder, and an emulator is treated as something that
/// may have been taken over. A link it leaves there must not turn WittyPlay's next write into a
/// write anywhere else.
#[cfg(unix)]
#[test]
fn settings_files_stay_in_their_folder() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join("victim.ini");
    fs::write(&victim, "untouched\n").unwrap();
    let mut plan = Applied::default();
    plan.files.insert("PCSX2/inis/PCSX2.ini".into(), vec![IniEdit::new("EmuCore/GS", "Renderer", "14")]);
    plan.write_files(&folder(dir.path())).unwrap();
    let ini = dir.path().join("PCSX2").join("inis").join("PCSX2.ini");
    assert!(fs::read_to_string(&ini).unwrap().contains("Renderer = 14"));
    // The file itself becomes a link out.
    fs::remove_file(&ini).unwrap();
    symlink(&victim, &ini).unwrap();
    assert!(plan.write_files(&folder(dir.path())).is_err(), "a link in place of the settings file was written through");
    // A folder on the way becomes a link out.
    fs::remove_dir_all(dir.path().join("PCSX2")).unwrap();
    symlink(outside.path(), dir.path().join("PCSX2")).unwrap();
    assert!(plan.write_files(&folder(dir.path())).is_err(), "a link in place of the settings folder was followed");
    assert_eq!(fs::read_to_string(&victim).unwrap(), "untouched\n", "a file outside the settings folder was changed");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1, "something was made outside the settings folder");
}

#[test]
fn settings_store() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("s.json");
    let st = Store::new(Some(p.clone()));
    st.set("pcsx2", SCOPE_ADMIN, 1, 0, &vals(&[("renderer", json!("vulkan"))])).unwrap();
    st.set("pcsx2", SCOPE_USER, 5, 0, &vals(&[("scale", json!("2"))])).unwrap();
    st.set("pcsx2", SCOPE_GAME, 5, 42, &vals(&[("scale", json!("3"))])).unwrap();
    assert!(st.set("pcsx2", SCOPE_GAME, 5, 0, &vals(&[("scale", json!("3"))])).is_err(), "a game's settings without a game");
    let again = Store::new(Some(p.clone()));
    let (a, u, g) = again.layers("pcsx2", 5, 42);
    assert!(a["renderer"] == json!("vulkan") && u["scale"] == json!("2") && g["scale"] == json!("3"), "read back: {a:?} {u:?} {g:?}");
    let (_, u, g) = again.layers("pcsx2", 6, 42);
    assert!(u.is_empty() && g.is_empty(), "one person's settings are another's");
    again.forget_user(5).unwrap();
    let (_, u, g) = Store::new(Some(p.clone())).layers("pcsx2", 5, 42);
    assert!(u.is_empty() && g.is_empty(), "a forgotten account's settings are still there");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600, "the file's mode");
    }
    // A null clears a key, and a game's layer that empties goes away.
    st.set("pcsx2", SCOPE_GAME, 7, 1, &vals(&[("scale", json!("3"))])).unwrap();
    st.set("pcsx2", SCOPE_GAME, 7, 1, &vals(&[("scale", Json::Null)])).unwrap();
    assert!(st.layers("pcsx2", 7, 1).2.is_empty());
    // A store with no file keeps to memory.
    let mem = Store::new(None);
    mem.set("x", SCOPE_USER, 1, 0, &vals(&[("k", json!(true))])).unwrap();
    assert_eq!(mem.layers("x", 1, 0).1["k"], json!(true));
}

// ------------------------------------------------------------------ schemas

/// Every generated schema holds up as the manifest's own settings do, has as many options as the
/// emulator's source declares (at least these many offered), and can be written into an empty
/// settings folder and read back. Every row of every schema is checked.
#[test]
fn generated_schemas() {
    let wants: [(&str, usize); 10] = [
        ("dolphin", 150),
        ("pcsx2", 150),
        ("ppsspp", 150),
        ("rpcs3", 150),
        ("xemu", 30),
        ("melonds", 30),
        ("flycast", 50),
        ("cemu", 30),
        ("ryujinx", 60),
        ("lichii", 180),
    ];
    for (id, min) in wants {
        let list = generated_settings(id);
        check_settings(&list).unwrap_or_else(|e| panic!("{id}: {e}"));
        let n = offered(&list).len();
        assert!(n >= min, "{id}: {n} settings offered, want at least {min}");
        assert!(!generated_version(id).is_empty(), "{id}: no version");
        for s in offered(&list) {
            let f = s.apply.as_ref().and_then(|a| a.file.as_ref()).unwrap_or_else(|| panic!("{id}: {}: no file target", s.key));
            let mut names = f.path.clone();
            names.push(s.group.clone());
            assert!(!sensitive(&names), "{id}: {} ({:?}) looks like a path or the network but is offered", s.key, f.path);
        }
        // Every default, written to a new folder, reads back as written.
        let dir = tempfile::tempdir().unwrap();
        let p = plan(&list, &effective(&list, &Values::new(), &Values::new(), &Values::new()));
        p.write_files(&folder(dir.path())).unwrap_or_else(|e| panic!("{id}: {e}"));
        for (file, fe) in &p.edits {
            let b = fs::read(dir.path().join(file)).unwrap();
            let got = configfile::entries(&fe.format, &b).unwrap_or_else(|e| panic!("{id} {file}: {e}"));
            for e in &fe.edits {
                let ok = got.iter().find(|en| en.path == e.path).is_some_and(|en| configfile::same_value(&fe.format, &en.value, &e.value));
                assert!(ok, "{id} {file} {:?}: wrote {:?}", e.path, e.value);
            }
        }
    }
    for id in schema_ids() {
        assert!(!generated_settings(id).is_empty(), "{id} has an empty schema");
    }
    assert!(generated_settings("nothing").is_empty(), "a schema for an emulator that has none");
}

#[test]
fn full_schema_lays_curated_over_generated() {
    let gen_list = generated_settings("pcsx2");
    let renderer = gen_list
        .iter()
        .find(|s| s.apply.as_ref().and_then(|a| a.file.as_ref()).is_some_and(|f| f.path == ["EmuCore/GS", "Renderer"]))
        .expect("PCSX2's renderer isn't in its schema")
        .clone();
    let curated = vec![
        // The same value, by another key and another kind of target: the curated one stands.
        Setting {
            key: "renderer".into(),
            kind: KIND_CHOICE.into(),
            label: "Graphics backend".into(),
            default: json!("vulkan"),
            scope: SCOPE_ADMIN.into(),
            choices: vec![Choice::new("vulkan", "Vulkan")],
            apply: Some(Apply {
                ini: Some(IniTarget {
                    file: renderer.apply.as_ref().unwrap().file.as_ref().unwrap().file.clone(),
                    section: "EmuCore/GS".into(),
                    key: "Renderer".into(),
                    values: Some(BTreeMap::from([("vulkan".to_string(), "14".to_string())])),
                }),
                ..Default::default()
            }),
            ..Default::default()
        },
        // The same key as a generated one: the curated one stands.
        Setting {
            key: gen_list[0].key.clone(),
            kind: KIND_TOGGLE.into(),
            label: "Mine".into(),
            default: json!(true),
            scope: SCOPE_USER.into(),
            ..Default::default()
        },
    ];
    let full = full_schema(&curated, "pcsx2");
    check_settings(&full).unwrap();
    assert_eq!(full.len(), gen_list.len() - 2 + 2);
    assert!(!full.iter().any(|s| s.key == renderer.key), "the generated renderer is offered beside the curated one");
    let i = full.iter().position(|s| s.key == gen_list[0].key).unwrap();
    assert_eq!(full[i].label, "Mine", "a generated setting replaced a curated one");
}

#[test]
fn discover_finds_what_the_list_lacks() {
    let known = vec![Setting {
        key: "a".into(),
        kind: KIND_TOGGLE.into(),
        label: "A".into(),
        default: json!(false),
        scope: SCOPE_USER.into(),
        apply: Some(Apply { file: Some(ft("Config/GFX.ini", "ini", &["Settings", "Known"])), ..Default::default() }),
        ..Default::default()
    }];
    let ini = "[Settings]\nKnown = True\nNewHack = True\nScale = 2.5\nShaderName = crt\nDumpPath = /tmp/x\nList = [1, 2]\n";
    let got = discover("ini", ini.as_bytes(), &known);
    let by_path: BTreeMap<String, Setting> =
        got.iter().map(|s| (s.apply.as_ref().unwrap().file.as_ref().unwrap().path.join("/"), s.clone())).collect();
    assert!(!by_path.contains_key("Settings/Known"), "a known setting was found again");
    let s = &by_path["Settings/NewHack"];
    let vals = s.apply.as_ref().unwrap().file.as_ref().unwrap().values.clone().unwrap();
    assert!(
        s.kind == KIND_TOGGLE
            && s.default == json!(true)
            && vals["true"] == "True"
            && s.label == "New hack"
            && s.group == "Settings"
            && s.scope == SCOPE_USER
            && s.apply.as_ref().unwrap().file.as_ref().unwrap().file == "Config/GFX.ini",
        "a toggle: {s:?}"
    );
    let s = &by_path["Settings/Scale"];
    assert!(s.kind == KIND_NUMBER && s.default == json!(2.5), "a number: {s:?}");
    let s = &by_path["Settings/ShaderName"];
    assert!(s.kind == KIND_TEXT && !s.fixed, "text: {s:?}");
    assert!(by_path["Settings/DumpPath"].fixed, "a path is offered");
    assert!(!by_path.contains_key("Settings/List"), "a list was offered as text");
    let mut all = known.clone();
    all.extend(got.clone());
    check_settings(&all).unwrap();
    // TOML: typed values, and a list that can't be written back is left out.
    let tknown = vec![Setting {
        key: "b".into(),
        kind: KIND_NUMBER.into(),
        label: "B".into(),
        default: json!(1.0),
        scope: SCOPE_USER.into(),
        apply: Some(Apply { file: Some(ft("xemu.toml", "toml", &["display", "quality", "surface_scale"])), ..Default::default() }),
        ..Default::default()
    }];
    let toml = "[display.quality]\nsurface_scale = 2\nnew_option = true\n[net]\nforward = [1]\nremote_addr = '1.2.3.4'\n";
    let tgot = discover("toml", toml.as_bytes(), &tknown);
    assert!(tgot.len() == 2 && tgot[0].kind == KIND_TOGGLE && tgot[1].fixed, "toml: {tgot:?}");
    // With no known file in that format, nothing can be written back: nothing is found.
    assert!(discover("yaml", b"A: 1\n", &known).is_empty(), "found with nowhere to write");
}

#[test]
fn file_targets_write_each_format() {
    let t = |file: &str, format: &str, path: &[&str], ty: &str, values: Option<BTreeMap<String, String>>| FileTarget {
        file: file.into(),
        format: format.into(),
        path: path.iter().map(|s| s.to_string()).collect(),
        values,
        type_: ty.into(),
    };
    let st = |key: &str, kind: &str, def: Json, step: f64, scope: &str, choices: Vec<Choice>, target: FileTarget| Setting {
        key: key.into(),
        kind: kind.into(),
        label: key.to_uppercase(),
        default: def,
        step,
        scope: scope.into(),
        choices,
        apply: Some(Apply { file: Some(target), ..Default::default() }),
        ..Default::default()
    };
    let list = vec![
        st("res", KIND_NUMBER, json!(100.0), 1.0, SCOPE_USER, vec![], t("config.yml", "yaml", &["Video", "Resolution Scale"], "", None)),
        st("rate", KIND_NUMBER, json!(60.0), 0.0, SCOPE_USER, vec![], t("config.yml", "yaml", &["Video", "Rate"], "", None)),
        st(
            "renderer",
            KIND_CHOICE,
            json!("Vulkan"),
            0.0,
            SCOPE_ADMIN,
            vec![Choice::new("Vulkan", "Vulkan"), Choice::new("OpenGL", "OpenGL")],
            t("config.yml", "yaml", &["Video", "Renderer"], "", None),
        ),
        st(
            "mem",
            KIND_CHOICE,
            json!("64"),
            0.0,
            SCOPE_ADMIN,
            vec![Choice::new("64", "64 MB"), Choice::new("128", "128 MB")],
            t("xemu.toml", "toml", &["sys", "mem_limit"], "string", None),
        ),
        st(
            "level",
            KIND_CHOICE,
            json!("2"),
            0.0,
            SCOPE_USER,
            vec![Choice::new("1", "One"), Choice::new("2", "Two")],
            t("xemu.toml", "toml", &["sys", "level"], "", None),
        ),
        st(
            "wide",
            KIND_TOGGLE,
            json!(false),
            0.0,
            SCOPE_USER,
            vec![],
            t(
                "Config/GFX.ini",
                "ini",
                &["Settings", "wideScreenHack"],
                "",
                Some(BTreeMap::from([("true".to_string(), "True".to_string()), ("false".to_string(), "False".to_string())])),
            ),
        ),
        st("api", KIND_NUMBER, json!(1.0), 1.0, SCOPE_ADMIN, vec![], t("settings.xml", "xml", &["content", "Graphic", "api"], "", None)),
    ];
    check_settings(&list).unwrap();
    let eff =
        effective(&list, &vals(&[("renderer", json!("OpenGL"))]), &vals(&[("res", json!(150.0)), ("wide", json!(true))]), &Values::new());
    let p = plan(&list, &eff);
    let dir = tempfile::tempdir().unwrap();
    // An INI file the emulator wrote, with keys of its own.
    fs::create_dir_all(dir.path().join("Config")).unwrap();
    fs::write(dir.path().join("Config").join("GFX.ini"), "[Settings]\nMSAA = 4\n").unwrap();
    p.write_files(&folder(dir.path())).unwrap();
    for (file, want) in [
        ("config.yml", "Video:\n  Resolution Scale: 150\n  Rate: 60.0\n  Renderer: OpenGL\n"),
        ("xemu.toml", "[sys]\nmem_limit = \"64\"\nlevel = 2\n"),
        ("Config/GFX.ini", "[Settings]\nMSAA = 4\nwideScreenHack = True\n"),
        (
            "settings.xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<content>\n    <Graphic>\n        <api>1</api>\n    </Graphic>\n</content>\n",
        ),
    ] {
        assert_eq!(fs::read_to_string(dir.path().join(file)).unwrap(), want, "{file}");
    }
    // One value the file holds as a list: the others are still written.
    fs::write(dir.path().join("config.yml"), "Video:\n  Rate: [1, 2]\n").unwrap();
    p.write_files(&folder(dir.path())).unwrap();
    let b = fs::read_to_string(dir.path().join("config.yml")).unwrap();
    assert!(b.contains("Rate: [1, 2]") && b.contains("Renderer: OpenGL"), "a refused value stopped the rest: {b}");
    // A file this can't read at all is left as it is, and the start is refused.
    fs::write(dir.path().join("config.yml"), "Video:\n\t- what\n").unwrap();
    assert!(p.write_files(&folder(dir.path())).is_err(), "a file this can't read was written over");
    assert_eq!(fs::read_to_string(dir.path().join("config.yml")).unwrap(), "Video:\n\t- what\n");
    // A file named as two formats.
    let mut mixed = Applied::default();
    mixed.files.insert("a.cfg".into(), vec![IniEdit::new("S", "k", "v")]);
    mixed.edits.insert("a.cfg".into(), FileEdits { format: "toml".into(), edits: vec![configfile::Edit::new(&["k"], "v")] });
    assert!(mixed.write_files(&folder(tempfile::tempdir().unwrap().path())).is_err(), "a file written as both INI and TOML");
}

#[test]
fn plan_makes_env_and_args() {
    let list = vec![
        Setting {
            key: "v".into(),
            kind: KIND_TOGGLE.into(),
            label: "V".into(),
            default: json!(true),
            scope: SCOPE_USER.into(),
            apply: Some(Apply { env: "EMU_FAST".into(), ..Default::default() }),
            ..Default::default()
        },
        Setting {
            key: "w".into(),
            kind: KIND_NUMBER.into(),
            label: "W".into(),
            default: json!(3.0),
            scope: SCOPE_USER.into(),
            apply: Some(Apply { args: vec!["--scale".into(), "{value}".into()], ..Default::default() }),
            ..Default::default()
        },
        Setting {
            key: "off".into(),
            kind: KIND_TOGGLE.into(),
            label: "Off".into(),
            default: json!(false),
            scope: SCOPE_USER.into(),
            apply: Some(Apply { args: vec!["--never".into()], ..Default::default() }),
            ..Default::default()
        },
    ];
    let p = plan(&list, &effective(&list, &Values::new(), &Values::new(), &Values::new()));
    assert_eq!(p.env, ["EMU_FAST=true"]);
    assert_eq!(p.args, ["--scale", "3"]);
}

#[test]
fn file_targets_are_checked() {
    let cases: Vec<(&str, Setting)> = vec![
        ("a path out", file_target(ft("../x.ini", "ini", &["s", "k"]))),
        ("an absolute path", file_target(ft("/etc/x.ini", "ini", &["s", "k"]))),
        ("a strange name", file_target(ft("a;b.ini", "ini", &["s", "k"]))),
        ("no format", file_target(ft("a.ini", "", &["s", "k"]))),
        ("an unknown format", file_target(ft("a.csv", "csv", &["k"]))),
        ("no path", file_target(ft("a.toml", "toml", &[]))),
        ("an empty part", file_target(ft("a.toml", "toml", &["a", ""]))),
        ("a long part", file_target(ft("a.toml", "toml", &[&"a".repeat(129)]))),
        ("a line break", file_target(ft("a.toml", "toml", &["a\nb"]))),
        ("an INI path of 3", file_target(ft("a.ini", "ini", &["s", "k", "x"]))),
        ("an INI key with =", file_target(ft("a.ini", "ini", &["s", "k=v"]))),
        ("an XML name", file_target(ft("a.xml", "xml", &["content", "a b"]))),
        (
            "a value with a NUL",
            file_target(FileTarget {
                values: Some(BTreeMap::from([("x".to_string(), "a\0".to_string())])),
                ..ft("a.ini", "ini", &["s", "k"])
            }),
        ),
        ("an unknown type", file_target(FileTarget { type_: "date".into(), ..ft("a.toml", "toml", &["k"]) })),
        (
            "two targets",
            Setting {
                apply: Some(Apply { file: Some(ft("a.toml", "toml", &["k"])), env: "SOME_VAR".into(), ..Default::default() }),
                ..file_target(ft("a.toml", "toml", &["k"]))
            },
        ),
    ];
    for (name, s) in cases {
        assert!(check_settings(&[s]).is_err(), "{name}: accepted");
    }
    check_settings(&[file_target(ft("Config/GFX.ini", "ini", &["Settings", "Shader Name (x)"]))])
        .unwrap_or_else(|e| panic!("a good target: {e}"));
}

#[test]
fn setting_labels() {
    for (key, want) in [
        ("wideScreenHack", "Wide screen hack"),
        ("upscale_multiplier", "Upscale multiplier"),
        ("EFBAccessEnable", "EFB access enable"),
        ("SkipIPL", "Skip IPL"),
        ("MSAA", "MSAA"),
        ("PPU Decoder", "PPU decoder"),
        ("AdapterRumble1", "Adapter rumble 1"),
        ("3D", "3D"),
    ] {
        assert_eq!(setting_label(key), want, "{key}");
    }
}

#[test]
fn setting_keys() {
    let mut taken = std::collections::HashSet::new();
    let p = |parts: &[&str]| parts.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    for (prefix, path, want) in [
        ("gfx", p(&["Settings", "wideScreenHack"]), "gfx.settings.wideScreenHack"),
        ("", p(&["Video", "Resolution Scale"]), "video.resolutionScale"),
        ("", p(&["3D", "Renderer"]), "k3d.renderer"),
        ("", p(&["Video", "Resolution Scale"]), "video.resolutionScale2"),
    ] {
        assert_eq!(setting_key(prefix, &path, &mut taken), want, "{path:?}");
    }
    let long = setting_key("", &p(&[&"Very long name ".repeat(6)]), &mut taken);
    assert!(long.len() <= 48 && is_setting_key(&long), "a long key: {long:?}");
}

/// PCSX2's multitap is how players 3 and 4 plug in. Its setting is named for a port, which the
/// network filter once took for a network port and hid, so four players could never play.
#[test]
fn pcsx2_multitap_is_offered() {
    for key in ["pad.multitapPort1", "pad.multitapPort2"] {
        let list = offered(&generated_settings("pcsx2"));
        let s = list.iter().find(|s| s.key == key).unwrap_or_else(|| panic!("{key} isn't offered"));
        assert!(s.default == json!(false) && !s.help.is_empty(), "{key}: {s:?}");
    }
    assert!(!sensitive(&["Pad", "MultitapPort1"]), "a multitap's port taken for a network port");
    assert!(sensitive(&["Net", "Port"]) && sensitive(&["ServerPort"]), "a network port let through");
}

// ------------------------------------------------------------------ manual installs

fn stand_in() -> Emulator {
    Emulator {
        id: "standin".into(),
        name: "Stand-in".into(),
        manual: Some(Manual {
            download: "https://example.org/standin".into(),
            programs: BTreeMap::from([
                ("linux".to_string(), vec!["StandIn".to_string(), "standin-*.AppImage".to_string()]),
                ("darwin".to_string(), vec!["StandIn".to_string()]),
                ("windows".to_string(), vec!["StandIn.exe".to_string()]),
            ]),
            bundle_ids: vec!["org.example.standin".into()],
            version_from: r"^standin-([0-9][0-9.]*)-".into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn program(p: &Path) -> PathBuf {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, "#!/bin/sh\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
    }
    p.to_path_buf()
}

/// A program is that emulator by its name on the system it will run on, an AppImage's name gives
/// its version, and anything else is refused in words.
#[cfg(unix)]
#[test]
fn identify_by_name() {
    let e = stand_in();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let img = program(&dir.join("standin-1.4.2-x64.AppImage"));
    let id = identify_for(&e, &img, "linux").unwrap();
    assert!(id.version == "1.4.2" && id.entry == "standin-1.4.2-x64.AppImage" && id.dir == dir, "{id:?}");
    // A folder holding it: the program inside.
    let unpacked = dir.join("unpacked");
    program(&unpacked.join("StandIn"));
    let id = identify_for(&e, &unpacked, "linux").unwrap();
    assert_eq!(id.entry, "StandIn");
    for (name, p) in
        [("another program", program(&dir.join("SomethingElse"))), ("relative", PathBuf::from("StandIn")), ("missing", dir.join("nope"))]
    {
        assert!(identify_for(&e, &p, "linux").is_err(), "{name} was taken");
    }
    let data = dir.join("StandInData").join("StandIn");
    fs::create_dir_all(data.parent().unwrap()).unwrap();
    fs::write(&data, b"").unwrap();
    let err = identify_for(&e, &data, "linux").unwrap_err();
    assert!(err.to_string().contains("program"), "a file that can't run: {err}");
    // The Windows name doesn't count on Linux, where it would run in a container.
    assert!(identify_for(&e, &program(&dir.join("StandIn.exe")), "linux").is_err(), "a Windows program was taken for Linux");
}

/// A Mac app is recognised by its bundle identifier, not its name, and gives its version.
#[test]
fn identify_mac_app() {
    let e = stand_in();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    let app = dir.join("Whatever.app");
    program(&app.join("Contents").join("MacOS").join("StandIn"));
    let plist = r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>StandIn</string>
<key>CFBundleIdentifier</key><string>org.example.standin</string>
<key>CFBundleShortVersionString</key><string>2.0.1</string></dict></plist>"#;
    fs::write(app.join("Contents").join("Info.plist"), plist).unwrap();
    for p in [app.clone(), app.join("Contents").join("MacOS").join("StandIn")] {
        let id = identify_for(&e, &p, "darwin").unwrap_or_else(|err| panic!("{}: {err}", p.display()));
        assert!(id.version == "2.0.1" && id.entry == "Whatever.app/Contents/MacOS/StandIn" && id.dir == dir, "{}: {id:?}", p.display());
    }
    let other = dir.join("Other.app");
    program(&other.join("Contents").join("MacOS").join("StandIn"));
    fs::write(other.join("Contents").join("Info.plist"), plist.replace("org.example.standin", "org.example.other")).unwrap();
    let err = identify_for(&e, &other, "darwin").unwrap_err();
    assert!(err.to_string().contains("org.example.other"), "another app: {err}");
}

/// What's found in the drop folder is added, an install by hand is never downloaded, and
/// forgetting it leaves the program where it is.
#[cfg(unix)]
#[test]
fn manual_installs() {
    let e = stand_in();
    let data = tempfile::tempdir().unwrap();
    let inst = Installer::new(data.path());
    assert!(matches!(inst.install(&Cancel::new(), &e), Err(Error::Manual)), "install");
    let drop = tempfile::tempdir().unwrap();
    let img = program(&drop.path().join("standin-3.0-x64.AppImage"));
    let id = detect(&e, Some(drop.path()), "linux").expect("detect");
    assert_eq!(id.program, img);
    let rec = inst.register_manual(&e, &id).unwrap();
    assert!(rec.source == SOURCE_MANUAL && rec.version == "3.0" && inst.get("standin").is_some(), "{rec:?}");
    inst.uninstall("standin").unwrap();
    assert!(img.exists(), "forgetting it removed the program");
    assert!(inst.get("standin").is_none(), "it's still recorded");
}

#[test]
fn manual_artifact_and_placements() {
    let mut e = stand_in();
    {
        let m = e.manual.as_mut().unwrap();
        m.args.insert("linux".into(), vec!["--x".into()]);
        m.config_dir.insert("linux".into(), "cfg".into());
        m.portable.push("windows".into());
        m.place.insert("linux".into(), vec![Placement { from: "keys".into(), to: "k".into(), note: String::new() }]);
    }
    e.place.push(Placement { from: "fw".into(), to: "f".into(), note: String::new() });
    let a = e.manual_artifact("linux").unwrap();
    assert!(a.args == ["--x"] && a.config_dir == "cfg" && !a.portable);
    assert!(e.manual_artifact("windows").unwrap().portable);
    assert_eq!(e.placements("linux").len(), 2);
    assert_eq!(e.placements("darwin").len(), 1);
    assert_eq!(a.settings_dir(), "cfg");
    assert_eq!(Artifact::default().settings_dir(), "config");
}

#[test]
fn manual_file_registers_what_it_names() {
    let data = tempfile::tempdir().unwrap();
    let inst = Installer::new(data.path());
    assert!(inst.load_manual_file("linux").is_empty(), "a missing file is none");
    fs::create_dir_all(inst.root()).unwrap();
    fs::write(inst.manual_file(), r#"{"nothing": "/x", "ryujinx": "/not/there"}"#).unwrap();
    let errs = inst.load_manual_file("linux");
    assert_eq!(errs.len(), 2, "{errs:?}");
    fs::write(inst.manual_file(), "not json").unwrap();
    assert_eq!(inst.load_manual_file("linux").len(), 1);
}

// ------------------------------------------------------------------ own programs

#[test]
fn own_programs() {
    assert_eq!(own_id("My Switch Emu!"), "own-my-switch-emu");
    assert_eq!(own_id("!!"), "own-emulator");
    let tmp = tempfile::tempdir().unwrap();
    let prog = program(&tmp.path().join("bin").join("emu"));
    let o = Own { name: "  My Emu ".into(), systems: vec!["switch".into()], program: prog.clone(), ..Default::default() };
    let got = check_own(o.clone(), Some(&|s: &str| s == "switch")).unwrap();
    assert_eq!(got.id, "own-my-emu");
    assert_eq!(got.name, "My Emu");
    assert!(got.added > 0);
    assert!(check_own(o.clone(), Some(&|s: &str| s == "gc")).is_err(), "a console the server lacks");
    let mut bad = o.clone();
    bad.program = PathBuf::from("relative/emu");
    assert!(check_own(bad, None).is_err());
    let mut bad = o.clone();
    bad.like = "nothing".into();
    assert!(check_own(bad, None).is_err());
    let mut bad = o.clone();
    bad.args = vec!["a\nb".into()];
    assert!(check_own(bad, None).is_err());
    let mut bad = o.clone();
    bad.name = String::new();
    assert!(check_own(bad, None).is_err());
    let mut bad = o.clone();
    bad.config_dir = "../x".into();
    assert!(check_own(bad, None).is_err());

    // A saved list comes back, and the first MAX_OWN are kept.
    let file = tmp.path().join("own.json");
    assert!(load_own(&file).unwrap().is_empty());
    let mut like = got.clone();
    like.like = "rpcs3".into();
    save_own(&file, &[like.clone()]).unwrap();
    assert_eq!(load_own(&file).unwrap(), vec![like.clone()]);

    set_own(&[like.clone()]);
    let e = find("own-my-emu").unwrap();
    assert!(e.own && e.base() == "rpcs3" && e.plays("switch"));
    assert_eq!(e.here().map(|a| a.entry.as_str()), Some("emu"));
    assert!(for_system("switch").iter().any(|e| e.id == "own-my-emu"));
    assert_eq!(own_list().len(), 1);
    assert_eq!(like.installed().entry, "emu");
    set_own(&[]);
    assert!(find("own-my-emu").is_none());
}

// ------------------------------------------------------------------ catalog helpers

#[test]
fn catalog_helpers() {
    let e = find("rpcs3").unwrap();
    assert!(e.for_platform("darwin", "arm64").is_some());
    assert!(e.plays("ps3") || !e.systems.is_empty());
    let first = e.systems[0].clone();
    assert!(e.plays(&first) && e.plays(&format!("{CUSTOM_PREFIX}{first}")) && !e.plays(""));
    // An Intel-only Mac build runs on Apple silicon through Rosetta 2 only when it says so.
    let mut m =
        Emulator { artifacts: vec![Artifact { os: "darwin".into(), arch: "amd64".into(), ..Default::default() }], ..Default::default() };
    assert!(m.for_platform("darwin", "arm64").is_none());
    m.artifacts[0].rosetta = true;
    assert!(m.for_platform("darwin", "arm64").is_some());
    let img = Image { ref_: "ghcr.io/a/b:1".into(), digest: format!("sha256:{}", "a".repeat(64)) };
    assert_eq!(img.pinned(), format!("ghcr.io/a/b:1@sha256:{}", "a".repeat(64)));
    assert_eq!(url_host("https://github.com/a/b"), "github.com");
    assert!(builtin().unwrap().placeholders().iter().all(|p| p.contains(':')));
    assert!(!for_system(&first).is_empty());
}

/// The folder as the settings writer takes it.
fn folder(p: &std::path::Path) -> wittyplay_core::folder::SafeDir {
    wittyplay_core::folder::SafeDir::open(p).unwrap()
}
