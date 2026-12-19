// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use super::*;
use std::path::PathBuf;

#[test]
fn is_pe_by_content_not_name() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("notes.dll");
    fs::write(&text, b"MZ but not really a program, just words that go on for a while").unwrap();
    assert!(!is_pe(&text), "a text file named .dll was taken for a program");
    let exe = std::env::current_exe().unwrap();
    let ext_is_exe = exe.extension().is_some_and(|e| e == "exe");
    assert_eq!(is_pe(&exe), ext_is_exe, "is_pe(this test program)");
}

/// A tiny file that is a Windows program by its first bytes: MZ, an offset to the PE signature at
/// 0x3c, and the signature there.
fn tiny_pe() -> Vec<u8> {
    let mut b = vec![0u8; 128];
    b[0] = b'M';
    b[1] = b'Z';
    b[0x3c] = 0x40;
    b[0x40..0x44].copy_from_slice(b"PE\0\0");
    b
}

#[test]
fn is_pe_reads_the_signature_the_header_points_to() {
    let dir = tempfile::tempdir().unwrap();
    let ok = dir.path().join("a.data");
    fs::write(&ok, tiny_pe()).unwrap();
    assert!(is_pe(&ok));
    let mut bad = tiny_pe();
    bad[0x40] = b'X';
    let p = dir.path().join("b.dll");
    fs::write(&p, bad).unwrap();
    assert!(!is_pe(&p));
    let mut far = tiny_pe();
    far[0x3c..0x40].copy_from_slice(&(2u32 << 20).to_le_bytes());
    fs::write(&p, far).unwrap();
    assert!(!is_pe(&p), "an offset past 1 MiB is refused");
    fs::write(&p, b"MZ").unwrap();
    assert!(!is_pe(&p), "a short file is not a program");
    assert!(!is_pe(&dir.path().join("missing")));
}

/// The test program was just built here, so nobody signed it: on Windows it's listed, wherever it
/// is and whatever it's called.
#[test]
fn unsigned_lists_what_is_not_signed() {
    if !sys::CAN_VERIFY {
        assert!(unsigned(tempfile::tempdir().unwrap().path()).unwrap().is_empty(), "listed something where there's nothing to check");
        return; // signatures are Windows' own
    }
    let exe = std::env::current_exe().unwrap();
    let b = fs::read(exe).unwrap();
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("bin")).unwrap();
    fs::write(dir.path().join("bin").join("helper.data"), b).unwrap();
    fs::write(dir.path().join("readme.txt"), b"words").unwrap();
    let got = unsigned(dir.path()).unwrap();
    assert_eq!(got, vec!["bin/helper.data".to_string()]);

    // With Smart App Control on, that's refused before anything is installed, naming the file. In
    // evaluation it blocks nothing, and neither does the check.
    match check_install_in(ON, dir.path(), "this module", "Ask its publisher.") {
        Err(CheckError::Blocked(b)) => {
            assert_eq!(b.files[0], "bin/helper.data");
            assert!(!b.ran);
        }
        other => panic!("check_install with it on = {other:?}"),
    }
    if let Err(e) = check_install_in(EVALUATION, dir.path(), "this module", "") {
        panic!("refused in evaluation: {e}");
    }
}

#[test]
fn blocked_words() {
    let b = Blocked {
        what: "this module".into(),
        files: ["a.exe", "b.dll", "c.dll", "d.dll"].map(String::from).to_vec(),
        ran: false,
        fix: "Ask its publisher for a signed build.".into(),
    };
    let s = b.to_string();
    for want in [
        "Smart App Control is on",
        "a.exe, b.dll, c.dll and 1 more",
        "in this module",
        "Nothing was installed",
        "Ask its publisher",
        "can't turn it back on",
    ] {
        assert!(s.contains(want), "{s:?} is missing {want:?}");
    }
    assert!(!s.to_lowercase().contains("turn it off"), "suggests turning it off: {s:?}");
    assert!(!s.to_lowercase().contains("turn smart app control off"), "suggests turning it off: {s:?}");
    let plain = std::io::Error::other("file not found");
    assert!(explain(&plain, &PathBuf::from(r"C:\x\helper.exe"), "").is_none(), "an ordinary error was taken for a block");
    let empty = tempfile::tempdir().unwrap();
    if state() != ON {
        assert!(check_install(empty.path(), "this module", "").is_ok(), "refused while Smart App Control isn't on");
    }
    let w = words(state());
    assert!(state().is_empty() || !w.is_empty(), "no words for {:?}", state());
}

#[test]
fn blocked_words_for_a_start_that_was_refused() {
    let b = Blocked { files: vec!["helper.exe".into()], ran: true, fix: "Ask for a signed build.".into(), ..Blocked::default() };
    let s = b.to_string();
    assert!(s.starts_with("Windows' Smart App Control blocked helper.exe: it isn't signed by a publisher Windows trusts."), "{s}");
    assert!(s.contains("Ask for a signed build."));
    let one = Blocked { what: "this core".into(), files: vec!["x.dll".into()], ..Blocked::default() };
    assert!(one.to_string().contains("x.dll in this core isn't signed by a publisher Windows trusts, so Windows would block it."));
}

#[test]
fn words_for_each_state() {
    assert_eq!(words(ON), "On");
    assert_eq!(words(OFF), "Off");
    assert!(words(EVALUATION).starts_with("Evaluation: Windows is watching"));
    assert_eq!(words(""), "");
}

#[cfg(windows)]
mod windows_only {
    use super::*;

    #[test]
    fn policy_block_names_a_refused_start() {
        let name = r"C:\data\modules\wittydvd\bin\wittydvd.exe";
        let blocked = io::Error::from_raw_os_error(4551);
        let err = explain(&blocked, Path::new(name), "Ask its publisher for a signed build.").expect("a 4551 wasn't named as a block");
        assert!(err.ran);
        assert_eq!(err.files[0], "wittydvd.exe");
        let other = io::Error::from_raw_os_error(2); // ERROR_FILE_NOT_FOUND
        assert!(explain(&other, Path::new(name), "").is_none());
        assert!(explain(&io::Error::other("4551"), Path::new(name), "").is_none());
    }

    /// This computer's state reads as one of the three, or nothing on a Windows without it.
    #[test]
    fn state_reads_as_one_of_three() {
        let s = state();
        assert!(["", OFF, ON, EVALUATION].contains(&s), "state() = {s:?}");
    }

    /// A program signed by its publisher passes. Git for Windows' is, here and on CI's runners.
    /// (Windows' own files are mostly signed through catalogs instead, which this check doesn't
    /// read: nothing of ours is.)
    #[test]
    fn signed_passes() {
        let Some(git) = std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("git.exe")).find(|c| c.is_file()))
        else {
            return; // no git here to try
        };
        if !is_pe(&git) || sys::verify(&git).is_err() {
            return; // not signed in this installation
        }
        assert!(unsigned(&git).unwrap().is_empty());
    }
}
