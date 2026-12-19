// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

use std::time::Duration;

use wittyplay_ipc as ipc;

use crate::control::Control;
use crate::host::frame_period;
use crate::runner::Runner;
use crate::sender::Out;

/// A game whose rate is close to its screen's keeps to the screen, so no frame is dropped or shown
/// twice; one that isn't keeps its own speed.
#[test]
fn a_frame_lasts_as_long_as_the_screen_wants_when_its_close() {
    for (game, screen, want) in [
        (60.0988, 60.0, 60.0),   // NES, SNES: 0.16% slower
        (59.8261, 59.94, 59.94), // DS on a TV
        (60.0988, 0.0, 60.0988), // no screen given
        (50.007, 60.0, 50.007),  // PAL on 60 Hz: far too far, so its own speed
        (60.0, 120.0, 60.0),     // a multiple is the display's business, not the game's
        (0.0, 60.0, 60.0),       // a core that said nothing is taken as 60
    ] {
        let got = frame_period(game, screen);
        let want = Duration::from_nanos((1e9 / want) as u64);
        assert_eq!(got, want, "game {game}, screen {screen}: {got:?}, want {want:?}");
    }
    assert_eq!(ipc::DISPLAY_PACE_LIMIT, 0.01, "the limit is documented as 1%");
}

#[test]
fn the_screen_is_set_and_cleared() {
    let mut c = Control::new(Runner::new(Out::new(Box::new(std::io::sink()))));
    c.apply(ipc::Control { display_hz: Some(59.94), ..ipc::Control::default() });
    assert_eq!(c.display_hz, 59.94, "display_hz {}", c.display_hz);
    for bad in [0.0, -1.0, 5000.0] {
        c.apply(ipc::Control { display_hz: Some(bad), ..ipc::Control::default() });
        assert_eq!(c.display_hz, 0.0, "{bad} should clear it, got {}", c.display_hz);
    }
}
