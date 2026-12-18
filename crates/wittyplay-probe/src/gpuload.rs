// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Samples a graphics card's load, and its video encoder's, once a second while a game plays,
//! through the driver's own tool. Other cards aren't sampled, and say nothing.

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::stats::median;

/// What was sampled: the card's load and its encoder's, in percent.
#[derive(Default)]
struct Samples {
    gpu: Vec<f64>,
    encoder: Vec<f64>,
}

/// The sampling, running on a thread of its own until stopped.
pub struct GpuLoad {
    stop: Arc<AtomicBool>,
    samples: Arc<Mutex<Samples>>,
}

/// Reads what `nvidia-smi --query-gpu=utilization.gpu,utilization.encoder --format=csv,noheader,nounits`
/// says: two numbers with a comma between.
pub fn parse_smi(text: &str) -> Option<(f64, f64)> {
    let (a, b) = text.trim().split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// Waits a second, in short steps, and says whether it was stopped meanwhile.
fn pause(stop: &AtomicBool) -> bool {
    for _ in 0..10 {
        if stop.load(Ordering::Relaxed) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    stop.load(Ordering::Relaxed)
}

impl GpuLoad {
    /// Starts sampling. With no `nvidia-smi` here, it ends at once and has nothing.
    pub fn start() -> GpuLoad {
        let g = GpuLoad { stop: Arc::new(AtomicBool::new(false)), samples: Arc::new(Mutex::new(Samples::default())) };
        let stop = g.stop.clone();
        let samples = g.samples.clone();
        std::thread::spawn(move || {
            while !pause(&stop) {
                let out = Command::new("nvidia-smi")
                    .args(["--query-gpu=utilization.gpu,utilization.encoder", "--format=csv,noheader,nounits", "-i", "0"])
                    .output();
                match out {
                    Ok(o) if o.status.success() => {
                        if let Some((gpu, enc)) = parse_smi(&String::from_utf8_lossy(&o.stdout)) {
                            let mut s = samples.lock().unwrap_or_else(|e| e.into_inner());
                            s.gpu.push(gpu);
                            s.encoder.push(enc);
                        }
                    }
                    Ok(_) => {}
                    Err(_) => return,
                }
            }
        });
        g
    }

    /// Forgets what was sampled so far: the start of a game isn't what it plays like.
    pub fn reset(&self) {
        *self.samples.lock().unwrap_or_else(|e| e.into_inner()) = Samples::default();
    }

    /// Ends the sampling and gives the median load of the card and of its encoder, in percent, or
    /// -1 for a card that wasn't sampled.
    pub fn stop(&self) -> (f64, f64) {
        self.stop.store(true, Ordering::Relaxed);
        let s = self.samples.lock().unwrap_or_else(|e| e.into_inner());
        if s.gpu.is_empty() { (-1.0, -1.0) } else { (median(&s.gpu), median(&s.encoder)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drivers_two_numbers_are_read() {
        assert_eq!(parse_smi("37, 12\n"), Some((37.0, 12.0)));
        assert_eq!(parse_smi("5,0"), Some((5.0, 0.0)));
        assert_eq!(parse_smi("[N/A], 1"), None);
        assert_eq!(parse_smi("no comma"), None);
        assert_eq!(parse_smi(""), None);
    }

    #[test]
    fn a_card_that_was_never_sampled_says_so() {
        let g = GpuLoad { stop: Arc::new(AtomicBool::new(true)), samples: Arc::new(Mutex::new(Samples::default())) };
        assert_eq!(g.stop(), (-1.0, -1.0));
        g.samples.lock().unwrap().gpu.extend([10.0, 30.0, 20.0]);
        g.samples.lock().unwrap().encoder.extend([1.0, 3.0, 2.0]);
        assert_eq!(g.stop(), (20.0, 2.0));
        g.reset();
        assert_eq!(g.stop(), (-1.0, -1.0));
    }
}
