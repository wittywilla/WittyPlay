// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GENERIC_ALL, HANDLE, HLOCAL, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetEntriesInAclW, SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorSacl, GetTokenInformation, LABEL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    SUB_CONTAINERS_AND_OBJECTS_INHERIT, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The label that marks a folder, and what's made in it, writable at low integrity.
pub(super) const LABEL: &str = "S:(ML;OICI;NW;;;LW)";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Owns memory the system allocated, and frees it with `LocalFree`.
struct Local(*mut core::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from a call that allocates with LocalAlloc and is freed once.
            unsafe { LocalFree(self.0 as HLOCAL) };
        }
    }
}

fn win32(code: u32) -> io::Result<()> {
    if code == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(code as i32)) }
}

/// Labels `dir`, and what's made in it, writable at low integrity.
///
/// Windows only lets an account change a label where it holds WRITE_OWNER. An account has that in
/// its own profile, but a data folder on another drive usually gives it Modify and no more, and
/// the label is refused there ("Access is denied"). The folder's owner may always change who is
/// allowed what, so when the label is refused this account is given full control of the folder
/// first, and the label is tried once more.
pub fn folder(dir: &Path) -> io::Result<()> {
    let sddl = wide(LABEL);
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: sddl is NUL-terminated; sd receives a system-allocated descriptor freed below.
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _sd = Local(sd);
    let mut present = 0;
    let mut defaulted = 0;
    let mut sacl: *mut ACL = std::ptr::null_mut();
    // SAFETY: sd is a valid descriptor; the outputs are valid places. The SACL points inside sd.
    if unsafe { GetSecurityDescriptorSacl(sd, &mut present, &mut sacl, &mut defaulted) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let path = wide_path(dir);
    let set = || {
        // SAFETY: path is NUL-terminated and sacl stays valid while sd lives.
        win32(unsafe {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                LABEL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
                sacl,
            )
        })
    };
    let err = match set() {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    if err.raw_os_error() != Some(ERROR_ACCESS_DENIED as i32) {
        return Err(err);
    }
    if grant_self(&path).is_err() {
        return Err(err); // what the label said: the reason it can't be done
    }
    set()
}

/// Gives this process's account full control of dir and what's made in it, keeping everything
/// else the folder allows. It works for the folder's owner, which is who made it.
fn grant_self(path: &[u16]) -> io::Result<()> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo handle is valid and token is a valid place.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let result = grant_to_token(path, token);
    // SAFETY: token was opened above and is not used again.
    unsafe { CloseHandle(token) };
    result
}

fn grant_to_token(path: &[u16], token: HANDLE) -> io::Result<()> {
    let mut len = 0u32;
    // SAFETY: a size query: no buffer is given.
    unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len) };
    let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
    // SAFETY: buf is at least len bytes, 8-aligned, and len is what the system asked for.
    if unsafe { GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the buffer now holds a TOKEN_USER whose SID points inside it.
    let user = unsafe { &*(buf.as_ptr().cast::<TOKEN_USER>()) };
    let mut old_dacl: *mut ACL = std::ptr::null_mut();
    let mut old_sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: path is NUL-terminated; the outputs are valid places, with sd freed by Local.
    win32(unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut old_dacl,
            std::ptr::null_mut(),
            &mut old_sd,
        )
    })?;
    let _old = Local(old_sd);
    // SAFETY: a zeroed EXPLICIT_ACCESS_W is valid; every field used is set below.
    let mut access: EXPLICIT_ACCESS_W = unsafe { std::mem::zeroed() };
    access.grfAccessPermissions = GENERIC_ALL;
    access.grfAccessMode = GRANT_ACCESS;
    access.grfInheritance = SUB_CONTAINERS_AND_OBJECTS_INHERIT;
    access.Trustee = TRUSTEE_W {
        pMultipleTrustee: std::ptr::null_mut(),
        MultipleTrusteeOperation: 0,
        TrusteeForm: TRUSTEE_IS_SID,
        TrusteeType: TRUSTEE_IS_USER,
        ptstrName: user.User.Sid.cast(),
    };
    let mut new_acl: *mut ACL = std::ptr::null_mut();
    // SAFETY: one valid entry, and the old ACL belongs to old_sd, which is alive.
    win32(unsafe { SetEntriesInAclW(1, &access, old_dacl, &mut new_acl) })?;
    let _new = Local(new_acl.cast());
    // SAFETY: path is NUL-terminated and new_acl is the ACL just built.
    win32(unsafe {
        SetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            new_acl,
            std::ptr::null(),
        )
    })
}

#[cfg(test)]
mod tests;
