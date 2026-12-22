// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The table of keys: every physical key of a US keyboard this package can map, named every way the
//! injectors and the emulators name it.

use std::collections::HashMap;
use std::sync::LazyLock;

/// One physical key on a US keyboard, named every way the injectors and the emulators name it. The
/// injectors press it (xdotool by X keysym on Linux, `CGEventPostToPid` by kVK code on macOS,
/// `SendInput` by virtual-key code on Windows) and each emulator's settings must name the same key
/// in its own notation, so both sides read from this one table and can't disagree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKeyInfo {
    /// X11 keysym; also what GTK hands Cemu as the raw key code on Linux.
    pub sym: i32,
    /// Dolphin's XInput2 name: `XKeysymToString` of the key's level-0 keysym, letters upper-cased
    /// (a keypad digit is its navigation keysym, because level 0 is the one without NumLock).
    pub xname: String,
    /// macOS virtual key code, `kVK_*` in HIToolbox/Events.h.
    pub mac: i32,
    /// Dolphin's Quartz name; empty for "Key <code>".
    pub mac_name: String,
    /// Windows virtual-key code, `VK_*`.
    pub vk: i32,
    /// Dolphin's DInput name.
    pub dik: String,
    /// SDL scancode, the USB HID usage.
    pub sdl: i32,
    /// `Qt::Key`.
    pub qt: i32,
    /// Qt reports it with `Qt::KeypadModifier`.
    pub pad: bool,
    /// PCSX2's name for `qt`.
    pub qt_name: String,
    /// `QKeySequence(qt).toString(NativeText)` on Linux and Windows, as RPCS3 names keys.
    pub seq: String,
    /// PPSSPP's NKCODE from its SDL frontend.
    pub nk_sdl: i32,
    /// PPSSPP's NKCODE from its Windows frontend.
    pub nk_win: i32,
}

pub(crate) const QT_ESCAPE: i32 = 0x0100_0000;
pub(crate) const QT_TAB: i32 = 0x0100_0001;
pub(crate) const QT_BACKSPACE: i32 = 0x0100_0003;
pub(crate) const QT_RETURN: i32 = 0x0100_0004;
pub(crate) const QT_ENTER: i32 = 0x0100_0005;
pub(crate) const QT_INSERT: i32 = 0x0100_0006;
pub(crate) const QT_DELETE: i32 = 0x0100_0007;
pub(crate) const QT_HOME: i32 = 0x0100_0010;
pub(crate) const QT_END: i32 = 0x0100_0011;
pub(crate) const QT_LEFT: i32 = 0x0100_0012;
pub(crate) const QT_UP: i32 = 0x0100_0013;
pub(crate) const QT_RIGHT: i32 = 0x0100_0014;
pub(crate) const QT_DOWN: i32 = 0x0100_0015;
pub(crate) const QT_PAGE_UP: i32 = 0x0100_0016;
pub(crate) const QT_PAGE_DOWN: i32 = 0x0100_0017;
pub(crate) const QT_F1: i32 = 0x0100_0030;
pub(crate) const QT_HELP: i32 = 0x0100_0058;

/// `Qt::KeypadModifier`.
pub(crate) const QT_KEYPAD_MODIFIER: i32 = 0x2000_0000;

/// What [`host_key`] gives for the keypad's Enter on Windows: `VK_RETURN` with 0x100 set, so the
/// Windows injector can tell it from Return and send it with `KEYEVENTF_EXTENDEDKEY`.
const VK_KP_ENTER: i32 = 0x10D;

#[allow(clippy::too_many_arguments)]
fn k(
    sym: i32,
    xname: &str,
    mac: i32,
    mac_name: &str,
    vk: i32,
    dik: &str,
    sdl: i32,
    qt: i32,
    pad: bool,
    qt_name: &str,
    seq: &str,
    nk_sdl: i32,
    nk_win: i32,
) -> HostKeyInfo {
    HostKeyInfo {
        sym,
        xname: xname.into(),
        mac,
        mac_name: mac_name.into(),
        vk,
        dik: dik.into(),
        sdl,
        qt,
        pad,
        qt_name: qt_name.into(),
        seq: seq.into(),
        nk_sdl,
        nk_win,
    }
}

/// Every key this package can map, by X keysym name.
static KEYS: LazyLock<HashMap<String, HostKeyInfo>> = LazyLock::new(build);

/// Other X names for the same keysym.
const ALIASES: [(&str, &str); 2] = [("Page_Up", "Prior"), ("Page_Down", "Next")];

fn build() -> HashMap<String, HostKeyInfo> {
    let mut keys: HashMap<String, HostKeyInfo> = HashMap::new();
    // Letters: X names them lower case (the unshifted keysym); Dolphin's XInput2 upper-cases them.
    let mac_letters: [(u8, i32); 26] = [
        (b'a', 0x00),
        (b's', 0x01),
        (b'd', 0x02),
        (b'f', 0x03),
        (b'h', 0x04),
        (b'g', 0x05),
        (b'z', 0x06),
        (b'x', 0x07),
        (b'c', 0x08),
        (b'v', 0x09),
        (b'b', 0x0B),
        (b'q', 0x0C),
        (b'w', 0x0D),
        (b'e', 0x0E),
        (b'r', 0x0F),
        (b'y', 0x10),
        (b't', 0x11),
        (b'o', 0x1F),
        (b'u', 0x20),
        (b'i', 0x22),
        (b'p', 0x23),
        (b'l', 0x25),
        (b'j', 0x26),
        (b'k', 0x28),
        (b'n', 0x2D),
        (b'm', 0x2E),
    ];
    for c in b'a'..=b'z' {
        let up = (c as char).to_ascii_uppercase().to_string();
        let nk = 29 + i32::from(c - b'a'); // NKCODE_A = 29
        let mac = mac_letters.iter().find(|(l, _)| *l == c).map_or(0, |(_, m)| *m);
        keys.insert(
            (c as char).to_string(),
            k(i32::from(c), &up, mac, &up, i32::from(c - 32), &up, 4 + i32::from(c - b'a'), i32::from(c - 32), false, &up, &up, nk, nk),
        );
    }
    // The digit row. kVK codes for it aren't in order.
    let mac_digits = [0x1D, 0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19];
    for d in 0..=9i32 {
        let s = d.to_string();
        let sdl = if d == 0 { 39 } else { 30 + d - 1 }; // SDL_SCANCODE_1 = 30 ... SDL_SCANCODE_0 = 39
        keys.insert(
            s.clone(),
            k(
                i32::from(b'0') + d,
                &s,
                mac_digits[d as usize],
                &s,
                i32::from(b'0') + d,
                &s,
                sdl,
                i32::from(b'0') + d,
                false,
                &s,
                &s,
                7 + d,
                7 + d,
            ),
        );
    }
    // F1 to F12.
    let mac_f = [0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F];
    for (i, mac) in mac_f.iter().enumerate() {
        let i = i as i32;
        let n = format!("F{}", i + 1);
        keys.insert(n.clone(), k(0xFFBE + i, &n, *mac, &n, 0x70 + i, &n, 58 + i, QT_F1 + i, false, &n, &n, 131 + i, 131 + i));
    }
    // The keypad's digits. Qt reports Qt::Key_0..9 with the keypad modifier.
    let kp_x = ["KP_Insert", "KP_End", "KP_Down", "KP_Next", "KP_Left", "KP_Begin", "KP_Right", "KP_Home", "KP_Up", "KP_Prior"];
    let kp_mac = [0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5B, 0x5C];
    for d in 0..=9i32 {
        let s = d.to_string();
        let sdl = if d == 0 { 98 } else { 89 + d - 1 }; // SDL_SCANCODE_KP_1 = 89 ... SDL_SCANCODE_KP_0 = 98
        keys.insert(
            format!("KP_{s}"),
            k(
                0xFFB0 + d,
                kp_x[d as usize],
                kp_mac[d as usize],
                &format!("Keypad {s}"),
                0x60 + d,
                &format!("NUMPAD{s}"),
                sdl,
                i32::from(b'0') + d,
                true,
                &s,
                &s,
                144 + d,
                144 + d,
            ),
        );
    }
    let others = [
        ("Up", k(0xFF52, "Up", 0x7E, "Up Arrow", 0x26, "UP", 82, QT_UP, false, "Up", "Up", 19, 19)),
        ("Down", k(0xFF54, "Down", 0x7D, "Down Arrow", 0x28, "DOWN", 81, QT_DOWN, false, "Down", "Down", 20, 20)),
        ("Left", k(0xFF51, "Left", 0x7B, "Left Arrow", 0x25, "LEFT", 80, QT_LEFT, false, "Left", "Left", 21, 21)),
        ("Right", k(0xFF53, "Right", 0x7C, "Right Arrow", 0x27, "RIGHT", 79, QT_RIGHT, false, "Right", "Right", 22, 22)),
        ("Home", k(0xFF50, "Home", 0x73, "Home", 0x24, "HOME", 74, QT_HOME, false, "Home", "Home", 122, 122)),
        ("End", k(0xFF57, "End", 0x77, "End", 0x23, "END", 77, QT_END, false, "End", "End", 123, 123)),
        // XKeysymToString gives a keysym's first name in keysymdef.h: Prior, not Page_Up.
        ("Prior", k(0xFF55, "Prior", 0x74, "Page Up", 0x21, "PRIOR", 75, QT_PAGE_UP, false, "PageUp", "PgUp", 92, 92)),
        ("Next", k(0xFF56, "Next", 0x79, "Page Down", 0x22, "NEXT", 78, QT_PAGE_DOWN, false, "PageDown", "PgDown", 93, 93)),
        // A Mac keyboard has Help where Insert is; Qt reports it as Qt::Key_Help, and Dolphin's
        // Quartz table has no name for it, so it is "Key 114" there.
        ("Insert", k(0xFF63, "Insert", 0x72, "", 0x2D, "INSERT", 73, QT_INSERT, false, "Insert", "Ins", 124, 124)),
        ("Delete", k(0xFFFF, "Delete", 0x75, "Delete", 0x2E, "DELETE", 76, QT_DELETE, false, "Delete", "Del", 112, 112)),
        ("Return", k(0xFF0D, "Return", 0x24, "Return", 0x0D, "RETURN", 40, QT_RETURN, false, "Return", "Return", 66, 66)),
        ("BackSpace", k(0xFF08, "BackSpace", 0x33, "Backspace", 0x08, "BACK", 42, QT_BACKSPACE, false, "Backspace", "Backspace", 67, 67)),
        ("Tab", k(0xFF09, "Tab", 0x30, "Tab", 0x09, "TAB", 43, QT_TAB, false, "Tab", "Tab", 61, 61)),
        ("Escape", k(0xFF1B, "Escape", 0x35, "Escape", 0x1B, "ESCAPE", 41, QT_ESCAPE, false, "Escape", "Esc", 111, 111)),
        ("space", k(0x20, "space", 0x31, "Space", 0x20, "SPACE", 44, 0x20, false, "Space", "Space", 62, 62)),
        ("minus", k(0x2D, "minus", 0x1B, "-", 0xBD, "MINUS", 45, 0x2D, false, "Minus", "-", 69, 69)),
        // PPSSPP's Windows table sends VK_OEM_PLUS to NKCODE_PLUS, its SDL one SDLK_EQUALS to NKCODE_EQUALS.
        ("equal", k(0x3D, "equal", 0x18, "=", 0xBB, "EQUALS", 46, 0x3D, false, "Equal", "=", 70, 81)),
        ("bracketleft", k(0x5B, "bracketleft", 0x21, "[", 0xDB, "LBRACKET", 47, 0x5B, false, "BracketLeft", "[", 71, 71)),
        ("bracketright", k(0x5D, "bracketright", 0x1E, "]", 0xDD, "RBRACKET", 48, 0x5D, false, "BracketRight", "]", 72, 72)),
        ("backslash", k(0x5C, "backslash", 0x2A, "\\", 0xDC, "BACKSLASH", 49, 0x5C, false, "Backslash", "\\", 73, 73)),
        ("semicolon", k(0x3B, "semicolon", 0x29, ";", 0xBA, "SEMICOLON", 51, 0x3B, false, "Semicolon", ";", 74, 74)),
        ("apostrophe", k(0x27, "apostrophe", 0x27, "'", 0xDE, "APOSTROPHE", 52, 0x27, false, "Apostrophe", "'", 75, 75)),
        ("grave", k(0x60, "grave", 0x32, "Tilde", 0xC0, "GRAVE", 53, 0x60, false, "QuoteLeft", "`", 68, 68)),
        ("comma", k(0x2C, "comma", 0x2B, ",", 0xBC, "COMMA", 54, 0x2C, false, "Comma", ",", 55, 55)),
        ("period", k(0x2E, "period", 0x2F, ".", 0xBE, "PERIOD", 55, 0x2E, false, "Period", ".", 56, 56)),
        ("slash", k(0x2F, "slash", 0x2C, "/", 0xBF, "SLASH", 56, 0x2F, false, "Slash", "/", 76, 76)),
        // The keypad's other keys. Their X names are their own at level 0.
        ("KP_Add", k(0xFFAB, "KP_Add", 0x45, "Keypad +", 0x6B, "ADD", 87, 0x2B, true, "Plus", "+", 157, 157)),
        ("KP_Subtract", k(0xFFAD, "KP_Subtract", 0x4E, "Keypad -", 0x6D, "SUBTRACT", 86, 0x2D, true, "Minus", "-", 156, 156)),
        ("KP_Multiply", k(0xFFAA, "KP_Multiply", 0x43, "Keypad *", 0x6A, "MULTIPLY", 85, 0x2A, true, "Asterisk", "*", 155, 155)),
        ("KP_Divide", k(0xFFAF, "KP_Divide", 0x4B, "Keypad /", 0x6F, "DIVIDE", 84, 0x2F, true, "Slash", "/", 154, 154)),
        // KP_Decimal's key is [KP_Delete, KP_Decimal] in xkb, so Dolphin's XInput2 calls it KP_Delete.
        ("KP_Decimal", k(0xFFAE, "KP_Delete", 0x41, "Keypad .", 0x6E, "DECIMAL", 99, 0x2E, true, "Period", ".", 158, 158)),
        // Windows has no virtual key of its own for the keypad's Enter: it is VK_RETURN with the
        // extended flag, which PPSSPP's RawInput table can't tell from Return, and Cemu sees VK_RETURN.
        (
            "KP_Enter",
            k(0xFF8D, "KP_Enter", 0x4C, "Keypad Enter", VK_KP_ENTER, "NUMPADENTER", 88, QT_ENTER, true, "Enter", "Enter", 160, 66),
        ),
    ];
    for (name, key) in others {
        keys.insert(name.to_string(), key);
    }
    keys
}

/// Every key in the table, with its name.
#[cfg(test)]
pub(crate) fn all() -> &'static HashMap<String, HostKeyInfo> {
    &KEYS
}

/// Finds a key by its X keysym name.
pub(crate) fn lookup(keysym: &str) -> Option<&'static HostKeyInfo> {
    let name = ALIASES.iter().find(|(a, _)| *a == keysym).map_or(keysym, |(_, to)| to);
    KEYS.get(name)
}

/// Says which key code the injector for `goos` presses for an X keysym name, so mapping and
/// injection agree: on `darwin` a macOS virtual key code (`kVK_*`), on `windows` a virtual-key code
/// (`VK_*`; the keypad's Enter is 0x10D, `VK_RETURN` marked as extended), on `linux` the keysym's
/// value. Only unshifted keys of a US keyboard are known: a keysym that needs Shift (an upper-case
/// letter, `exclam`) would press a modifier the emulator then sees too.
pub fn host_key(goos: &str, keysym: &str) -> Option<i32> {
    let k = lookup(keysym)?;
    match goos {
        "darwin" => Some(k.mac),
        "windows" => Some(k.vk),
        "linux" => Some(k.sym),
        _ => None,
    }
}

/// The SDL scancode (USB HID usage) of the key an X keysym names, the same on every host since SDL
/// reads scancodes.
pub fn sdl_scancode(keysym: &str) -> Option<i32> {
    lookup(keysym).map(|k| k.sdl)
}

/// The value a Qt program reads from `QKeyEvent::key() | modifiers` for the key an X keysym names
/// on `goos`: the `Qt::Key`, with `Qt::KeypadModifier` for the keypad's keys and, on macOS, for the
/// arrow keys too (macOS marks arrows as keypad keys, and Qt passes that on).
pub fn qt_key(goos: &str, keysym: &str) -> Option<i32> {
    lookup(keysym).map(|k| k.qt_value(goos))
}

impl HostKeyInfo {
    /// The `Qt::Key` on `goos`: a Mac's Help key, where Insert would be, is `Qt::Key_Help`.
    pub(crate) fn qt_for(&self, goos: &str) -> i32 {
        if goos == "darwin" && self.qt == QT_INSERT { QT_HELP } else { self.qt }
    }

    /// Whether Qt marks it as a keypad key on `goos`.
    pub(crate) fn pad_for(&self, goos: &str) -> bool {
        if goos == "darwin" && matches!(self.qt, QT_UP | QT_DOWN | QT_LEFT | QT_RIGHT) && !self.pad {
            return true;
        }
        self.pad
    }

    /// `Qt::Key` with the keypad modifier where Qt reports it.
    pub(crate) fn qt_value(&self, goos: &str) -> i32 {
        let q = self.qt_for(goos);
        if self.pad_for(goos) { q | QT_KEYPAD_MODIFIER } else { q }
    }
}
