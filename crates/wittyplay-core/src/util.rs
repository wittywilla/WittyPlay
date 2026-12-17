// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Small text helpers shared by the checks.

/// Whether a character is in Unicode category Cf (an invisible format character, such as the ones
/// that flip the direction of text), which can make text read as something else.
pub(crate) fn is_format_char(c: char) -> bool {
    let u = c as u32;
    matches!(u,
        0x00AD | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x0890..=0x0891 | 0x08E2 | 0x180E | 0x200B..=0x200F | 0x202A..=0x202E
        | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3
        | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}

/// A control or invisible format character.
pub(crate) fn is_control_or_format(c: char) -> bool {
    c.is_control() || is_format_char(c)
}
