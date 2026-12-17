// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use std::collections::HashMap;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use wittyplay_engine::{AvInfo, DeviceType, Devices, Engine, EngineError, PortDevices, SystemInfo};

use crate::host::plug_in_devices;
use crate::runner::Runner;
use crate::sender::Out;

/// An engine that does nothing but offer controllers, or not.
struct DeviceEngine {
    ports: Vec<PortDevices>,
    set: HashMap<i32, u32>,
    offers: bool,
}

impl Engine for DeviceEngine {
    fn system_info(&self) -> SystemInfo {
        SystemInfo::default()
    }
    fn load_game(&mut self, _: &str) -> Result<AvInfo, EngineError> {
        Ok(AvInfo::default())
    }
    fn run(&mut self) {}
    fn reset(&mut self) {}
    fn save_state(&mut self) -> Vec<u8> {
        Vec::new()
    }
    fn load_state(&mut self, _: &[u8]) -> bool {
        false
    }
    fn save_ram(&mut self) -> Option<Vec<u8>> {
        None
    }
    fn close(&mut self) {}
    fn devices(&mut self) -> Option<&mut dyn Devices> {
        if self.offers { Some(self) } else { None }
    }
}

impl Devices for DeviceEngine {
    fn controller_ports(&self) -> Vec<PortDevices> {
        self.ports.clone()
    }
    fn set_device(&mut self, port: i32, id: u32) {
        self.set.insert(port, id);
    }
}

fn types(list: &[(u32, &str)]) -> Vec<DeviceType> {
    list.iter().map(|(id, name)| DeviceType { id: *id, name: (*name).into() }).collect()
}

#[test]
fn preferred_device_is_plugged_in() {
    let mut d = DeviceEngine {
        set: HashMap::new(),
        offers: true,
        ports: vec![
            PortDevices { port: 0, current: 1, types: types(&[(1, "Standard"), (261, "DualShock"), (517, "Analog Joystick")]) },
            PortDevices { port: 1, current: 1, types: types(&[(1, "Standard")]) },
        ],
    };
    let out = plug_in_devices(&mut d, &["dualshock".to_string(), "analog".to_string()]);
    assert!(out.len() == 2 && out[0].current == 261 && d.set.get(&0) == Some(&261), "{out:?} {:?}", d.set);
    assert!(!d.set.contains_key(&1) && out[1].current == 1, "a port with no such device stays as it is: {:?} {:?}", out[1], d.set);
    let mut none = DeviceEngine { set: HashMap::new(), offers: false, ports: Vec::new() };
    assert!(plug_in_devices(&mut none, &["dualshock".to_string()]).is_empty());
}

/// Counts what is written.
struct Counting(Arc<Mutex<usize>>);

impl Write for Counting {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        *self.0.lock().unwrap() += 1;
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn rumble_only_says_what_changed() {
    let sent = Arc::new(Mutex::new(0usize));
    let r = Runner::new(Out::new(Box::new(Counting(sent.clone()))));
    let mut h = r.handlers();
    let rumble = h.rumble.as_mut().unwrap();
    for _ in 0..5 {
        rumble(0, 0, 0xffff);
    }
    assert_eq!(*sent.lock().unwrap(), 1, "sent {} for one change", *sent.lock().unwrap());
    rumble(0, 1, 0xffff); // the other motor
    rumble(1, 0, 0xffff); // another player
    rumble(0, 0, 0); // stopped
    assert_eq!(*sent.lock().unwrap(), 4, "sent {}, want 4", *sent.lock().unwrap());
}
