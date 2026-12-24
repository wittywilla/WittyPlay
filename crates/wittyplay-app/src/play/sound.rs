// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A game's sound: a short store that the system's own output takes from, at the output's rate. It opens nothing
//! until there is something to hear.

use cpal::{
    FromSample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{Sender, channel},
    },
    time::Duration,
};

/// Set, the app makes no sound at all: for trying it where nobody wants to hear it.
pub const SILENT: &str = "WITTYPLAY_SILENT";

struct Store {
    /// Left and right, one after the other.
    samples: VecDeque<[f32; 2]>,
    rate: u32,
    /// How much is held back so that a late piece isn't heard as a gap, in seconds.
    hold: f32,
    volume: f32,
    /// It ran out, and fills up to `hold` before it plays on.
    filling: bool,
    /// Where between two samples the output is.
    at: f32,
}

impl Store {
    fn next(&mut self, out: u32) -> [f32; 2] {
        let held = self.samples.len() as f32 / self.rate as f32;
        if self.filling && held < self.hold {
            return [0.0; 2];
        }
        self.filling = false;
        let Some(&one) = self.samples.front() else {
            self.filling = true;
            return [0.0; 2];
        };
        let two = self.samples.get(1).copied().unwrap_or(one);
        let sound = std::array::from_fn(|i| (one[i] + (two[i] - one[i]) * self.at) * self.volume);
        self.at += self.rate as f32 / out as f32;
        while self.at >= 1.0 {
            self.at -= 1.0;
            self.samples.pop_front();
        }
        sound
    }
}

/// The sound of a game. It stops when this is dropped.
pub struct Sound {
    store: Arc<Mutex<Store>>,
    /// Tells the thread that has the output that there is something to hear. Gone, the thread ends.
    wake: Option<Sender<()>>,
}

fn lock(s: &Mutex<Store>) -> MutexGuard<'_, Store> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

fn open(store: &Arc<Mutex<Store>>, broken: &Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let device = cpal::default_host().default_output_device().ok_or("this computer has no sound output")?;
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    let format = config.sample_format();
    let config = config.config();
    let stream = match format {
        SampleFormat::F32 => play::<f32>(&device, &config, store, broken),
        SampleFormat::I16 => play::<i16>(&device, &config, store, broken),
        SampleFormat::U16 => play::<u16>(&device, &config, store, broken),
        SampleFormat::I32 => play::<i32>(&device, &config, store, broken),
        other => return Err(format!("the sound output wants {other}, which the app doesn't make")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

fn play<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    store: &Arc<Mutex<Store>>,
    broken: &Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let (store, broken) = (store.clone(), broken.clone());
    let (channels, rate) = (usize::from(config.channels).max(1), config.sample_rate.0);
    device.build_output_stream(
        config,
        move |out: &mut [T], _| {
            let mut store = lock(&store);
            for frame in out.chunks_mut(channels) {
                let [left, right] = store.next(rate);
                for (i, sample) in frame.iter_mut().enumerate() {
                    // One speaker gets both sides, and those past the second are silent.
                    let v = match i {
                        0 if channels == 1 => (left + right) / 2.0,
                        0 => left,
                        1 => right,
                        _ => 0.0,
                    };
                    *sample = T::from_sample(v);
                }
            }
        },
        move |e| {
            log::warn!("The sound output stopped: {e}");
            broken.store(true, Ordering::Relaxed);
        },
        None,
    )
}

impl Sound {
    /// `hold` is how much is held back, in seconds. With `silent` nothing is opened.
    pub fn new(hold: f32, silent: bool) -> Self {
        let store = Store { samples: VecDeque::new(), rate: 48_000, hold, volume: 1.0, filling: true, at: 0.0 };
        let store = Arc::new(Mutex::new(store));
        if silent || cfg!(test) || std::env::var_os(SILENT).is_some() {
            return Self { store, wake: None };
        }
        let (wake, woken) = channel();
        let shared = store.clone();
        let made = std::thread::Builder::new().name("sound".into()).spawn(move || {
            let broken = Arc::new(AtomicBool::new(false));
            let mut stream = None;
            while woken.recv().is_ok() {
                while woken.try_recv().is_ok() {}
                if broken.swap(false, Ordering::Relaxed) {
                    // Headphones were taken out, or the system changed its output.
                    stream = None;
                }
                if stream.is_none() {
                    match open(&shared, &broken) {
                        Ok(s) => stream = Some(s),
                        Err(e) => {
                            log::warn!("No sound: {e}");
                            std::thread::sleep(Duration::from_secs(2));
                        }
                    }
                }
            }
        });
        Self { store, wake: made.is_ok().then_some(wake) }
    }

    /// 0 to 1.
    pub fn volume(&self, to: f32) {
        lock(&self.store).volume = to.clamp(0.0, 1.0);
    }

    /// Lets go of what waits: the game stands still, or another one starts.
    pub fn clear(&self) {
        let mut s = lock(&self.store);
        s.samples.clear();
        s.filling = true;
    }

    /// A piece of sound: signed 16-bit, left and right.
    pub fn add(&self, rate: u32, bytes: &[u8]) {
        let Some(wake) = &self.wake else { return };
        if !(4_000..=384_000).contains(&rate) {
            return;
        }
        {
            let mut s = lock(&self.store);
            if s.rate != rate {
                s.samples.clear();
                s.rate = rate;
            }
            let side = |b: &[u8]| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0;
            s.samples.extend(bytes.as_chunks::<4>().0.iter().map(|b| [side(b), side(&b[2..])]));
            // Later than this the sound would trail the picture: the oldest goes.
            let most = ((s.hold + 0.12) * rate as f32) as usize;
            if s.samples.len() > most {
                let keep = (s.hold * rate as f32) as usize + bytes.len() / 4;
                let over = s.samples.len().saturating_sub(keep);
                s.samples.drain(..over);
            }
        }
        // The thread only ends with this.
        let _ = wake.send(());
    }
}
