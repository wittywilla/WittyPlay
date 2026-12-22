// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Which video encoders a game's picture may be made with. The server tries its FFmpeg's encoders
//! once and says which ones open (`getEncoders`); the `hwEncoders` setting says which of the
//! hardware ones games may use.

use crate::app::App;
use serde::Serialize;
use std::collections::BTreeSet;
use witty::host::{Encoder, EncoderApi, HostClient};

/// The setting that says which hardware encoders games may use.
pub const SETTING: &str = "hwEncoders";
/// It, until someone saves another: every hardware encoder that opens here.
pub const AUTO: &str = "auto";
/// It, when the processor should make every picture.
pub const NONE: &str = "none";

/// The hardware interfaces a game's stream has settings for. The stream is H.264 whenever a
/// graphics card makes it.
const HARDWARE: [(EncoderApi, &str, &str); 5] = [
    (EncoderApi::Nvenc, "h264_nvenc", "NVENC"),
    (EncoderApi::Videotoolbox, "h264_videotoolbox", "VideoToolbox"),
    (EncoderApi::Qsv, "h264_qsv", "Quick Sync"),
    (EncoderApi::Amf, "h264_amf", "AMF"),
    (EncoderApi::Vaapi, "h264_vaapi", "VA-API"),
];

/// The video encoders a stream can fall back on that the processor runs.
const SOFTWARE: [&str; 3] = ["libx264", "libopenh264", "libvpx"];

/// One hardware encoder as the Games & emulators page lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    /// Its name in FFmpeg, which is what the setting holds.
    pub name: String,
    /// What people call it.
    pub label: &'static str,
    /// Games may use it, as the setting stands.
    pub on: bool,
}

/// What the server can encode with, and what the setting makes of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Encoders {
    /// The hardware encoders that open here, best first.
    pub hardware: Vec<Row>,
    /// The processor's encoders that open here.
    pub software: BTreeSet<String>,
}

impl Encoders {
    /// Sorts the server's list, and reads the setting: "auto" for all, "none" for none, or names
    /// with commas between.
    pub fn of(list: &[Encoder], setting: &str) -> Self {
        let named: BTreeSet<&str> = setting.split(',').map(str::trim).collect();
        let hardware = HARDWARE
            .iter()
            .filter(|(api, name, _)| list.iter().any(|e| e.hardware && e.api == *api && e.name == *name))
            .map(|(_, name, label)| Row { name: (*name).into(), label, on: named.contains(AUTO) || named.contains(name) })
            .collect();
        let software = SOFTWARE.iter().filter(|n| list.iter().any(|e| e.name == **n)).map(|n| n.to_string()).collect();
        Self { hardware, software }
    }

    /// The hardware encoders a game the processor draws may use.
    pub fn switched_on(&self) -> Vec<String> {
        self.hardware.iter().filter(|r| r.on).map(|r| r.name.clone()).collect()
    }

    /// The hardware encoders a game the graphics card draws may use: all of them, whatever the
    /// setting says, as its frames are too large for the processor and its card is awake anyway.
    pub fn on_the_card(&self) -> Vec<String> {
        self.hardware.iter().map(|r| r.name.clone()).collect()
    }

    /// Whether a stream may ask FFmpeg for this encoder. The server lists video encoders only, so
    /// sound's and still pictures' are taken as there.
    pub fn has(&self, name: &str) -> bool {
        let video = SOFTWARE.contains(&name) || HARDWARE.iter().any(|(_, n, _)| *n == name);
        !video || self.software.contains(name) || self.hardware.iter().any(|r| r.name == name)
    }
}

/// Asks the server, and reads the setting.
pub async fn encoders(app: &App, host: &HostClient) -> Result<Encoders, witty::Problem> {
    let list = host.get_encoders().await?.encoders;
    let setting = app.settings.text(host, SETTING, AUTO).await;
    Ok(Encoders::of(&list, &setting))
}

/// Whether the setting may hold this: "auto", "none", or hardware encoders' names.
pub fn setting_ok(v: &str) -> bool {
    v == AUTO || v == NONE || (!v.is_empty() && v.split(',').all(|n| HARDWARE.iter().any(|(_, name, _)| *name == n.trim())))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testhost::serve;
    use serde_json::json;
    use witty::Problem;
    use witty::host::{EncoderList, HostApi, Settings};

    fn encoder(name: &str, codec: &str, api: EncoderApi) -> Encoder {
        Encoder { name: name.into(), codec: codec.into(), api, hardware: api != EncoderApi::Software }
    }

    /// A server with two hardware encoders games can use, one for another codec, and one of the
    /// processor's.
    pub(crate) fn list() -> Vec<Encoder> {
        vec![
            encoder("libx264", "h264", EncoderApi::Software),
            encoder("h264_qsv", "h264", EncoderApi::Qsv),
            encoder("hevc_qsv", "hevc", EncoderApi::Qsv),
            encoder("h264_nvenc", "h264", EncoderApi::Nvenc),
        ]
    }

    /// Every hardware encoder that opens is on until someone chooses; a list is those named; "none"
    /// leaves the processor's games to the processor. A game the card draws gets them all.
    #[test]
    fn hardware_encoders_are_on_until_chosen() {
        for (setting, on) in [
            (AUTO, "h264_nvenc,h264_qsv"),
            (" auto ", "h264_nvenc,h264_qsv"),
            ("h264_qsv", "h264_qsv"),
            ("h264_qsv, h264_amf", "h264_qsv"),
            (NONE, ""),
            ("", ""),
        ] {
            let e = Encoders::of(&list(), setting);
            assert_eq!(e.switched_on().join(","), on, "setting {setting:?}");
            assert_eq!(e.on_the_card().join(","), "h264_nvenc,h264_qsv", "setting {setting:?}");
        }
        for ok in [AUTO, NONE, "h264_qsv", "h264_nvenc, h264_vaapi"] {
            assert!(setting_ok(ok), "{ok}");
        }
        for bad in ["", "libx264", "h264_qsv,", "auto,h264_qsv"] {
            assert!(!setting_ok(bad), "{bad}");
        }
    }

    /// Only what the server can open is tried, and what it doesn't list by kind is taken as there.
    #[test]
    fn only_encoders_that_open_are_tried() {
        let e = Encoders::of(&list(), AUTO);
        for (name, has) in
            [("libx264", true), ("libopenh264", false), ("libvpx", false), ("h264_qsv", true), ("h264_amf", false), ("libopus", true)]
        {
            assert_eq!(e.has(name), has, "{name}");
        }
    }

    struct Server;

    impl HostApi for Server {
        type Ctx = ();
        async fn get_encoders(&self, (): ()) -> Result<EncoderList, Problem> {
            Ok(EncoderList { encoders: list() })
        }
        async fn get_settings(&self, (): ()) -> Result<Settings, Problem> {
            Ok(Settings { values: [(SETTING.to_string(), json!("h264_nvenc"))].into(), ..Default::default() })
        }
    }

    /// The server is asked for both the list and the setting.
    #[tokio::test]
    async fn the_server_says_what_opens() {
        let (_d, host) = serve(Server).await;
        let e = encoders(&App::new(None), &host).await.unwrap();
        assert_eq!(
            serde_json::to_value(&e.hardware).unwrap(),
            json!([
                {"name": "h264_nvenc", "label": "NVENC", "on": true},
                {"name": "h264_qsv", "label": "Quick Sync", "on": false},
            ])
        );
    }
}
