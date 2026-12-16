// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use super::*;
use windows_sys::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;

/// Says whether dir carries the low-integrity label.
fn labelled(dir: &Path) -> bool {
    let path = wide_path(dir);
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: path is NUL-terminated; sd receives a system-allocated descriptor.
    let r = unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    assert_eq!(r, 0, "reading the label");
    let _sd = Local(sd);
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: sd is valid; text receives a system-allocated string.
    let ok = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            SDDL_REVISION_1,
            LABEL_SECURITY_INFORMATION,
            &mut text,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(ok, 0, "writing the label as text");
    let _text = Local(text.cast());
    let mut len = 0;
    // SAFETY: text is NUL-terminated.
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: len code units were just read from text.
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
    s.contains("(ML;OICI;NW;;;LW)")
}

/// A folder in the account's own profile takes the label as it is.
#[test]
fn folder_labels_a_folder_of_the_accounts_own() {
    let dir = tempfile::tempdir().unwrap();
    folder(dir.path()).unwrap();
    assert!(labelled(dir.path()), "no low-integrity label on the folder");
}

/// A folder where the account may change files but not the label, as on a data drive (Modify from
/// "Authenticated Users" and nothing of its own), is still labelled: the runner there used to be
/// left at normal integrity, with "Access is denied" in the log.
#[test]
fn folder_labels_where_the_account_only_has_modify() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("saves");
    std::fs::create_dir(&dir).unwrap();
    // What a folder on another drive has: nothing inherited from the profile, Modify for everyone signed in.
    match std::process::Command::new("icacls").arg(&dir).args(["/inheritance:r", "/grant:r", "*S-1-5-11:(OI)(CI)M"]).output() {
        Ok(o) if o.status.success() => {}
        other => {
            eprintln!("icacls couldn't set the folder up: {other:?}");
            return;
        }
    }
    // Is the label refused for this account as it stands?
    let sddl = wide(LABEL);
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: sddl is NUL-terminated; sd receives a descriptor freed by Local.
    let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) };
    assert_ne!(ok, 0);
    let _sd = Local(sd);
    let (mut present, mut defaulted) = (0, 0);
    let mut sacl: *mut ACL = std::ptr::null_mut();
    // SAFETY: sd is valid and the outputs are valid places.
    unsafe { GetSecurityDescriptorSacl(sd, &mut present, &mut sacl, &mut defaulted) };
    let path = wide_path(&dir);
    // SAFETY: path is NUL-terminated and sacl lives as long as sd.
    let direct = unsafe {
        SetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
            sacl,
        )
    };
    if direct == 0 {
        eprintln!("this account may label the folder anyway (an administrator's token), so there is nothing to show");
        return;
    }
    folder(&dir).expect("the folder wasn't labelled");
    assert!(labelled(&dir), "no low-integrity label on the folder");
}
