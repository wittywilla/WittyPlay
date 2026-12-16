// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Windows: the registry's word on Smart App Control, and Authenticode checks.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::WinTrust::{
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO, WTD_CHOICE_FILE, WTD_REVOKE_NONE,
    WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE, WinVerifyTrust,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, REG_DWORD, REG_QWORD, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};

pub(crate) const CAN_VERIFY: bool = true;

/// Where Windows keeps Smart App Control's state: 0 off, 1 on, 2 evaluation, in Microsoft's "Test
/// your app with Smart App Control". Reading it needs no special rights.
const POLICY_KEY: &str = r"SYSTEM\CurrentControlSet\Control\CI\Policy";
const POLICY_VALUE: &str = "VerifiedAndReputablePolicyState";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub(crate) fn state() -> &'static str {
    let key = wide(POLICY_KEY);
    let mut hkey: HKEY = std::ptr::null_mut();
    // SAFETY: key is NUL-terminated and hkey is a valid place for the opened key.
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, key.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) } != ERROR_SUCCESS {
        return "";
    }
    let name = wide(POLICY_VALUE);
    let mut kind = 0u32;
    let mut data = [0u8; 8];
    let mut len = data.len() as u32;
    // SAFETY: hkey is open; name is NUL-terminated; data is len bytes.
    let r = unsafe { RegQueryValueExW(hkey, name.as_ptr(), std::ptr::null(), &mut kind, data.as_mut_ptr(), &mut len) };
    // SAFETY: hkey was opened above and is not used again.
    unsafe { RegCloseKey(hkey) };
    if r != ERROR_SUCCESS {
        return "";
    }
    let v = match kind {
        REG_DWORD if len >= 4 => u64::from(u32::from_le_bytes([data[0], data[1], data[2], data[3]])),
        REG_QWORD if len >= 8 => u64::from_le_bytes(data),
        _ => return "",
    };
    match v {
        0 => crate::OFF,
        1 => crate::ON,
        2 => crate::EVALUATION,
        _ => "",
    }
}

/// Asks Windows whether the file carries a valid Authenticode signature from a publisher it
/// trusts. Revocation isn't checked, so the answer never waits on the network.
pub(crate) fn verify(path: &Path) -> io::Result<()> {
    let p: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: p.as_ptr(),
        hFile: std::ptr::null_mut(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    // SAFETY: a zeroed WINTRUST_DATA is valid; the fields that matter are set below.
    let mut data: WINTRUST_DATA = unsafe { std::mem::zeroed() };
    data.cbStruct = size_of::<WINTRUST_DATA>() as u32;
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_NONE;
    data.dwUnionChoice = WTD_CHOICE_FILE;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    data.Anonymous = WINTRUST_DATA_0 { pFile: &mut file };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: data points at file and p, which outlive both calls; action is a valid GUID.
    let r = unsafe { WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action, (&raw mut data).cast()) };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: as above; this releases the state the first call may have kept.
    unsafe { WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action, (&raw mut data).cast()) };
    if r == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(r)) }
}

/// Windows' answers when application control refuses a file: 4551, "An Application Control policy
/// has blocked this file", is what starting a program blocked by Smart App Control returns. The
/// reputation answers are its other ways of saying no.
const POLICY_ERRORS: [i32; 7] = [
    4551, // ERROR_SYSTEM_INTEGRITY_POLICY_VIOLATION
    4553, 4554, // ERROR_SYSTEM_INTEGRITY_REPUTATION_MALICIOUS, _PUA
    4556, // ERROR_SYSTEM_INTEGRITY_REPUTATION_OFFLINE
    4580, 4581, 4582, // ERROR_SYSTEM_INTEGRITY_REPUTATION_UNFRIENDLY_FILE, _UNATTAINABLE, _EXPLICIT_DENY_FILE
];

pub(crate) fn is_policy_errno(code: i32) -> bool {
    POLICY_ERRORS.contains(&code)
}
