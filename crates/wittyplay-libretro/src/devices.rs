// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Kinds of controller a core offers per port, from `SET_CONTROLLER_INFO`. A game's DualShock, say,
//! is one of these, and is what turns its sticks and rumble on.

use crate::core::{Core, DEVICE_JOYPAD};
use crate::ffi::{c_string, ccall};
use std::ffi::{c_char, c_void};
use wittyplay_engine::{DeviceType, MAX_PORTS, PortDevices};

/// Bounds on what's read of a core's list. It's the core's own memory, in a process that can only
/// hurt itself, and these are well above any real core.
const MAX_DEVICE_PORTS: usize = MAX_PORTS;
const MAX_DEVICE_TYPES: usize = 32;
/// How many ports are counted.
const MAX_COUNTED_PORTS: usize = 16;

/// `retro_controller_description`.
#[repr(C)]
pub(crate) struct KindC {
    pub desc: *const c_char,
    pub id: u32,
}

/// `retro_controller_info`.
#[repr(C)]
pub(crate) struct PortC {
    pub types: *const KindC,
    pub count: u32,
}

/// Reads `retro_controller_info`: one `{types, count}` per port, ended by a null, each type being
/// `{description, id}`.
///
/// # Safety
/// `data` is null or the core's list of ports, ended by a null entry.
pub(crate) unsafe fn read_controller_info(data: *const c_void) -> Vec<PortDevices> {
    if data.is_null() {
        return Vec::new();
    }
    let ports = data as *const PortC;
    let mut out = Vec::new();
    for n in 0..MAX_DEVICE_PORTS {
        // SAFETY: the list is ended by a null entry.
        let p = unsafe { &*ports.add(n) };
        if p.types.is_null() {
            break;
        }
        let mut d = PortDevices { port: n as i32, types: Vec::new(), current: DEVICE_JOYPAD };
        for i in 0..(p.count as usize).min(MAX_DEVICE_TYPES) {
            // SAFETY: the port says it has `count` types.
            let k = unsafe { &*p.types.add(i) };
            d.types.push(DeviceType { id: k.id, name: unsafe { c_string(k.desc) } });
        }
        out.push(d);
    }
    out
}

/// Counts the ports in `retro_controller_info`: one `{types, count}` per port, ending with a null
/// entry.
///
/// # Safety
/// `data` is null or the core's list of ports, ended by a null entry.
pub(crate) unsafe fn count_controller_ports(data: *mut c_void) -> usize {
    if data.is_null() {
        return 0;
    }
    let ports = data as *const PortC;
    let mut n = 0;
    // SAFETY: the list is ended by a null entry.
    while n < MAX_COUNTED_PORTS && !unsafe { &*ports.add(n) }.types.is_null() {
        n += 1;
    }
    n
}

impl wittyplay_engine::Devices for Core {
    /// What the core offers.
    fn controller_ports(&self) -> Vec<PortDevices> {
        self.st_ref().devices.clone()
    }

    /// Plugs a kind of controller into a port. The list holds what the core offered, and anything
    /// else is ignored.
    fn set_device(&mut self, port: i32, id: u32) {
        let set = {
            let s = self.st_ref();
            let Some(d) = s.devices.iter_mut().find(|d| d.port == port) else { return };
            if !d.types.iter().any(|t| t.id == id) {
                return;
            }
            d.current = id;
            s.fn_set_ctrl
        };
        // SAFETY: `retro_set_controller_port_device(port, device)`.
        unsafe { ccall(set, &[port as usize, id as usize]) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::analog_button;
    use wittyplay_engine::{BUTTON_A, BUTTON_B, BUTTON_L2, BUTTON_R2, PadState};

    #[test]
    fn read_controller_info_reads_ports_and_types() {
        let name = |s: &'static str| -> *const c_char { Box::leak(std::ffi::CString::new(s).unwrap().into_boxed_c_str()).as_ptr() };
        let first = [KindC { desc: name("Standard"), id: DEVICE_JOYPAD }, KindC { desc: name("DualShock"), id: 261 }];
        let second = [KindC { desc: name("Standard"), id: DEVICE_JOYPAD }];
        let ports = [
            PortC { types: first.as_ptr(), count: 2 },
            PortC { types: second.as_ptr(), count: 1 },
            PortC { types: std::ptr::null(), count: 0 },
        ];
        // SAFETY: a list ended by a null entry.
        let got = unsafe { read_controller_info(ports.as_ptr().cast()) };
        assert!(
            got.len() == 2
                && got[0].types.len() == 2
                && got[0].types[1].name == "DualShock"
                && got[0].types[1].id == 261
                && got[1].port == 1,
            "{got:?}"
        );
        // SAFETY: null reads as nothing.
        assert!(unsafe { read_controller_info(std::ptr::null()) }.is_empty(), "nothing should read as nothing");
    }

    #[test]
    fn analog_button_is_pressure_or_all_or_nothing() {
        let st = PadState { buttons: 1 << BUTTON_L2 | 1 << BUTTON_A, l2: 128, ..Default::default() };
        let v = analog_button(&st, BUTTON_L2);
        assert!((16000..=17000).contains(&v), "half a trigger: {v}");
        assert_eq!(analog_button(&st, BUTTON_A), 0x7fff, "a pressed button");
        assert_eq!(analog_button(&st, BUTTON_B), 0, "a button let go");
        // A client that can't tell how far: pressed is all the way.
        assert_eq!(analog_button(&PadState { buttons: 1 << BUTTON_R2, ..Default::default() }, BUTTON_R2), 0x7fff);
        assert_eq!(analog_button(&PadState { r2: 255, ..Default::default() }, BUTTON_R2), 0x7fff, "a full trigger");
    }
}
