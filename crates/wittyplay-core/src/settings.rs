// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Settings are how a person likes a game to look, sound and behave. Each setting is described
//! here once, as data: the server checks values against it, and every client draws its controls
//! from it. Values live in layers, from the built-in defaults through what an administrator set
//! for the server to what a person set for everything, for a console and for one game. The most
//! specific layer that has a value wins.
//!
//! A setting is data and only ever data. None of them can name a file, reach the network or change
//! what the sandbox allows.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use wittyplay_ipc as ipc;

/// The built-in layer.
pub const LEVEL_BUILTIN: &str = "builtin";
/// What an administrator set for the server.
pub const LEVEL_SERVER: &str = "server";
/// What an administrator set for one console.
pub const LEVEL_SERVER_CONSOLE: &str = "serverConsole";
/// What a person set for everything.
pub const LEVEL_PERSON: &str = "person";
/// What a person set for one console.
pub const LEVEL_CONSOLE: &str = "console";
/// What a person set for one game.
pub const LEVEL_GAME: &str = "game";

/// A setting that is on or off.
pub const KIND_TOGGLE: &str = "toggle";
/// A setting with a list of values.
pub const KIND_CHOICE: &str = "choice";
/// A setting that is a number in a range.
pub const KIND_SLIDER: &str = "slider";
/// A setting that is a `#rrggbb` colour.
pub const KIND_COLOR: &str = "color";
/// A setting that is the number of an uploaded image.
pub const KIND_BEZEL: &str = "bezel";

/// The picture.
pub const GROUP_DISPLAY: &str = "display";
/// The numbers shown while playing.
pub const GROUP_OSD: &str = "osd";
/// How the game runs.
pub const GROUP_EMULATION: &str = "emulation";
/// Sound.
pub const GROUP_AUDIO: &str = "audio";
/// Saved states.
pub const GROUP_STATES: &str = "states";
/// What a controller gives back, and what is said about its buttons.
pub const GROUP_CONTROLLER: &str = "controller";
/// Shortcuts.
pub const GROUP_HOTKEYS: &str = "hotkeys";

/// The highest numbered save slot a person can use.
pub const MAX_STATE_SLOT: i32 = ipc::MAX_STATE_SLOT;

/// One value of a choice setting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    /// The stored value.
    pub value: String,
    /// What a person reads.
    pub label: String,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Describes one setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    /// Its name, such as `display.scaling`.
    pub key: String,
    /// One of the `GROUP_*` values.
    pub group: String,
    /// A heading within the group.
    #[serde(default, skip_serializing_if = "is_default")]
    pub section: String,
    /// Its label.
    pub label: String,
    /// Words that explain it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub help: String,
    /// Something to know first, such as flashing.
    #[serde(default, skip_serializing_if = "is_default")]
    pub caution: String,
    /// One of the `KIND_*` values.
    pub kind: String,
    /// The built-in value: a bool, a string or a number as the kind says.
    pub default: Value,
    /// Lowest value of a slider.
    #[serde(default, skip_serializing_if = "is_default")]
    pub min: f64,
    /// Highest value of a slider.
    #[serde(default, skip_serializing_if = "is_default")]
    pub max: f64,
    /// Step of a slider.
    #[serde(default, skip_serializing_if = "is_default")]
    pub step: f64,
    /// Unit shown after a slider's number.
    #[serde(default, skip_serializing_if = "is_default")]
    pub unit: String,
    /// The values of a choice setting.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// Shader settings need the drawing path that costs a little; the rest don't.
    #[serde(default, skip_serializing_if = "is_default")]
    pub shader: bool,
    /// This setting animates, so it stays off for people who ask for less motion.
    #[serde(default, skip_serializing_if = "is_default")]
    pub motion: bool,
}

/// Pairs of (value, label) into choices; an odd last item is dropped.
fn choice_list(pairs: &[&str]) -> Vec<Choice> {
    pairs.as_chunks::<2>().0.iter().map(|p| Choice { value: p[0].into(), label: p[1].into() }).collect()
}

static PAD_BUTTONS: &[&str] = &[
    "none", "Not used", "a", "A", "b", "B", "x", "X", "y", "Y", "l", "L", "r", "R", "l2", "L2", "r2", "R2", "l3", "L3", "r3", "R3", "up",
    "Up", "down", "Down", "left", "Left", "right", "Right", "start", "Start",
];

/// The keys a shortcut can use: none the browser keeps for itself.
fn hotkey_keys() -> Vec<Choice> {
    let mut out = choice_list(&[
        "",
        "Not used",
        "Space",
        "Space",
        "Tab",
        "Tab",
        "Backspace",
        "Backspace",
        "Backquote",
        "`",
        "Minus",
        "-",
        "Equal",
        "=",
        "BracketLeft",
        "[",
        "BracketRight",
        "]",
        "Backslash",
        "\\",
        "Semicolon",
        ";",
        "Quote",
        "'",
        "Comma",
        ",",
        "Period",
        ".",
        "Slash",
        "/",
    ]);
    for c in 'A'..='Z' {
        out.push(Choice { value: format!("Key{c}"), label: c.to_string() });
    }
    for c in '0'..='9' {
        out.push(Choice { value: format!("Digit{c}"), label: c.to_string() });
    }
    for f in ["F2", "F3", "F4", "F6", "F7", "F8", "F9", "F10"] {
        out.push(Choice { value: f.into(), label: f.into() });
    }
    out
}

impl Setting {
    fn new(key: &str, group: &str, label: &str, kind: &str, default: Value) -> Setting {
        Setting {
            key: key.into(),
            group: group.into(),
            section: String::new(),
            label: label.into(),
            help: String::new(),
            caution: String::new(),
            kind: kind.into(),
            default,
            min: 0.0,
            max: 0.0,
            step: 0.0,
            unit: String::new(),
            choices: Vec::new(),
            shader: false,
            motion: false,
        }
    }
    fn section(mut self, s: &str) -> Self {
        self.section = s.into();
        self
    }
    fn help(mut self, s: &str) -> Self {
        self.help = s.into();
        self
    }
    fn caution(mut self, s: &str) -> Self {
        self.caution = s.into();
        self
    }
    fn range(mut self, min: f64, max: f64, step: f64) -> Self {
        (self.min, self.max, self.step) = (min, max, step);
        self
    }
    fn unit(mut self, s: &str) -> Self {
        self.unit = s.into();
        self
    }
    fn choices(mut self, pairs: &[&str]) -> Self {
        self.choices = choice_list(pairs);
        self
    }
    fn pad_buttons(self) -> Self {
        self.choices(PAD_BUTTONS)
    }
    fn hotkey_keys(mut self) -> Self {
        self.choices = hotkey_keys();
        self
    }
    fn shader(mut self) -> Self {
        self.shader = true;
        self
    }
    fn motion(mut self) -> Self {
        self.motion = true;
        self
    }
}

/// Every setting there is, in the order menus show them.
pub static SETTINGS: LazyLock<Vec<Setting>> = LazyLock::new(|| {
    vec![
    Setting::new("display.scaling", GROUP_DISPLAY, "Scaling", KIND_CHOICE, json!("sharp")).section("Scaling").help("Sharp keeps pixels crisp at any size. Pixel is exact squares, which can look uneven unless the size is a whole number. Smooth blurs them.").choices(&["sharp", "Sharp", "pixel", "Pixel", "smooth", "Smooth"]),
    Setting::new("display.integer", GROUP_DISPLAY, "Whole-number scale", KIND_TOGGLE, json!(false)).section("Scaling").help("Every game pixel is the same size. The picture may not fill the screen."),
    Setting::new("display.aspect", GROUP_DISPLAY, "Shape", KIND_CHOICE, json!("original")).section("Scaling").choices(&["original", "As the game says", "4:3", "4:3", "16:9", "16:9", "square", "Square pixels", "stretch", "Fill the screen", "custom", "Custom"]),
    Setting::new("display.aspectCustom", GROUP_DISPLAY, "Custom shape", KIND_SLIDER, json!(1.33)).section("Scaling").help("Width divided by height, used when Shape is Custom.").range(0.5, 3.0, 0.01),
    Setting::new("display.cropX", GROUP_DISPLAY, "Crop the sides", KIND_SLIDER, json!(0.0)).section("Scaling").help("Old consoles drew past the edge of a TV. This hides that part.").range(0.0, 20.0, 0.5).unit("%"),
    Setting::new("display.cropY", GROUP_DISPLAY, "Crop top and bottom", KIND_SLIDER, json!(0.0)).section("Scaling").range(0.0, 20.0, 0.5).unit("%"),
    Setting::new("display.rotate", GROUP_DISPLAY, "Rotate", KIND_CHOICE, json!("0")).section("Scaling").choices(&["0", "None", "90", "90° clockwise", "180", "180°", "270", "90° anticlockwise"]),
    Setting::new("display.scanlines", GROUP_DISPLAY, "Scanlines", KIND_SLIDER, json!(0.0)).section("Screen effects").range(0.0, 1.0, 0.05).shader(),
    Setting::new("display.curve", GROUP_DISPLAY, "CRT curve", KIND_SLIDER, json!(0.0)).section("Screen effects").range(0.0, 1.0, 0.05).shader(),
    Setting::new("display.mask", GROUP_DISPLAY, "CRT phosphor pattern", KIND_SLIDER, json!(0.0)).section("Screen effects").range(0.0, 1.0, 0.05).shader(),
    Setting::new("display.glow", GROUP_DISPLAY, "Glow", KIND_SLIDER, json!(0.0)).section("Screen effects").range(0.0, 1.0, 0.05).shader(),
    Setting::new("display.vignette", GROUP_DISPLAY, "Dark corners", KIND_SLIDER, json!(0.0)).section("Screen effects").range(0.0, 1.0, 0.05).shader(),
    Setting::new("display.lcdGrid", GROUP_DISPLAY, "LCD grid", KIND_SLIDER, json!(0.0)).section("Screen effects").help("The gaps between pixels on a handheld's screen.").range(0.0, 1.0, 0.05).shader(),
    Setting::new("display.blend", GROUP_DISPLAY, "Frame blend", KIND_SLIDER, json!(0.0)).section("Screen effects").help("Mixes each picture with the last, as a slow LCD did. Handheld games that flicker sprites on purpose look right with it.").range(0.0, 0.8, 0.05).shader(),
    Setting::new("display.flicker", GROUP_DISPLAY, "Tube flicker", KIND_SLIDER, json!(0.0)).section("Screen effects").caution("This makes the picture flicker. Leave it off if flashing or flickering light affects you. It stays off when your device asks for reduced motion.").range(0.0, 1.0, 0.05).shader().motion(),
    Setting::new("display.brightness", GROUP_DISPLAY, "Brightness", KIND_SLIDER, json!(1.0)).section("Colour").range(0.5, 1.5, 0.01),
    Setting::new("display.contrast", GROUP_DISPLAY, "Contrast", KIND_SLIDER, json!(1.0)).section("Colour").range(0.5, 1.5, 0.01),
    Setting::new("display.saturation", GROUP_DISPLAY, "Colour strength", KIND_SLIDER, json!(1.0)).section("Colour").range(0.0, 2.0, 0.01),
    Setting::new("display.gamma", GROUP_DISPLAY, "Gamma", KIND_SLIDER, json!(1.0)).section("Colour").range(0.5, 2.0, 0.01).shader(),
    Setting::new("display.bezel", GROUP_DISPLAY, "Around the picture", KIND_CHOICE, json!("none")).section("Around the picture").choices(&["none", "Black", "color", "A colour", "image", "An image of yours"]),
    Setting::new("display.bezelColor", GROUP_DISPLAY, "Colour", KIND_COLOR, json!("#14161e")).section("Around the picture"),
    Setting::new("display.bezelImage", GROUP_DISPLAY, "Image", KIND_BEZEL, json!(0.0)).section("Around the picture"),
    Setting::new("display.bezelInset", GROUP_DISPLAY, "Picture size inside it", KIND_SLIDER, json!(0.0)).section("Around the picture").help("Makes room for what's around the picture.").range(0.0, 45.0, 1.0).unit("%"),
    Setting::new("display.crosshair", GROUP_DISPLAY, "Crosshair over the game", KIND_TOGGLE, json!(true)).section("Pointer").help("Shows where the mouse is over games you point at. Turn it off for games that draw their own pointer."),
    Setting::new("osd.on", GROUP_OSD, "Show numbers while playing", KIND_TOGGLE, json!(false)),
    Setting::new("osd.corner", GROUP_OSD, "Corner", KIND_CHOICE, json!("tl")).choices(&["tl", "Top left", "tr", "Top right", "bl", "Bottom left", "br", "Bottom right"]),
    Setting::new("osd.size", GROUP_OSD, "Text size", KIND_CHOICE, json!("normal")).choices(&["small", "Small", "normal", "Normal", "large", "Large"]),
    Setting::new("osd.fps", GROUP_OSD, "Frames shown here", KIND_TOGGLE, json!(true)).section("What to show"),
    Setting::new("osd.gameFps", GROUP_OSD, "Frames the game ran", KIND_TOGGLE, json!(true)).section("What to show"),
    Setting::new("osd.latency", GROUP_OSD, "Network delay", KIND_TOGGLE, json!(true)).section("What to show"),
    Setting::new("osd.stages", GROUP_OSD, "Where the delay goes", KIND_TOGGLE, json!(true)).section("What to show").help("From a press to the screen, and each stage on the way: the game, the encoder, the network, decoding and the display."),
    Setting::new("osd.encode", GROUP_OSD, "Encode time", KIND_TOGGLE, json!(false)).section("What to show"),
    Setting::new("osd.bitrate", GROUP_OSD, "Bitrate", KIND_TOGGLE, json!(false)).section("What to show"),
    Setting::new("osd.dropped", GROUP_OSD, "Dropped frames", KIND_TOGGLE, json!(false)).section("What to show"),
    Setting::new("osd.resolution", GROUP_OSD, "Resolution", KIND_TOGGLE, json!(false)).section("What to show"),
    Setting::new("osd.core", GROUP_OSD, "Core and encoder", KIND_TOGGLE, json!(false)).section("What to show"),
    Setting::new("emulation.frameSkip", GROUP_EMULATION, "Frame skip", KIND_CHOICE, json!("off")).section("Speed").help("Runs every frame but sends fewer. Helps a slow server. Automatic skips only when it falls behind.").choices(&["off", "Off", "auto", "Automatic", "1", "Skip 1", "2", "Skip 2", "3", "Skip 3", "4", "Skip 4"]),
    Setting::new("emulation.ffSpeed", GROUP_EMULATION, "Fast-forward speed", KIND_SLIDER, json!(4.0)).section("Speed").help("This server may hold it lower.").caution("Fast-forward can make a game flash quickly.").range(1.5, 16.0, 0.5).unit("×"),
    Setting::new("emulation.ffMode", GROUP_EMULATION, "Fast-forward button", KIND_CHOICE, json!("hold")).section("Speed").choices(&["hold", "Hold it", "toggle", "Press on, press off"]),
    Setting::new("emulation.slowSpeed", GROUP_EMULATION, "Slow-motion speed", KIND_SLIDER, json!(0.5)).section("Speed").range(0.1, 0.9, 0.05).unit("×"),
    Setting::new("emulation.rewind", GROUP_EMULATION, "Rewind", KIND_TOGGLE, json!(false)).section("Rewind").help("Keeps the last few seconds in memory on the server. Off by default, as it costs a little all the time."),
    Setting::new("emulation.rewindSeconds", GROUP_EMULATION, "How far back", KIND_SLIDER, json!(20.0)).section("Rewind").help("The server's memory limit can make it less.").range(5.0, 120.0, 5.0).unit("s"),
    Setting::new("emulation.latency", GROUP_EMULATION, "Speed or steadiness", KIND_CHOICE, json!("auto")).section("Latency").help("Fastest shows every frame the moment it arrives. Steadiest lets your browser hold frames back to smooth out a poor connection, which adds delay. Automatic is Fastest until the connection turns uneven, then Balanced until it settles.").choices(&["auto", "Automatic", "fastest", "Fastest", "balanced", "Balanced", "steady", "Steadiest"]),
    Setting::new("emulation.runAheadAuto", GROUP_EMULATION, "Automatic run-ahead", KIND_TOGGLE, json!(true)).section("Latency").help("Games take a frame or two to react to a button, as they did on the real console. For the older consoles, whose whole state saves in a moment, this shows the picture from a frame ahead, so that the game reacts a frame sooner. It's off for a game if the server can't keep up. A rare game may show a small glitch, and this is what to turn off if one does."),
    Setting::new("emulation.runAhead", GROUP_EMULATION, "Run-ahead", KIND_SLIDER, json!(0.0)).section("Latency").help("Takes frames off the delay by running the game ahead and going back, on any core that can. Costs the server more, and can glitch on some games. It turns itself off when it doesn't fit.").range(0.0, 3.0, 1.0).unit(" frames"),
    Setting::new("emulation.pauseHidden", GROUP_EMULATION, "Pause when this tab is hidden", KIND_TOGGLE, json!(true)).section("When you step away"),
    Setting::new("audio.volume", GROUP_AUDIO, "Volume", KIND_SLIDER, json!(1.0)).range(0.0, 1.0, 0.05),
    Setting::new("audio.mute", GROUP_AUDIO, "Mute", KIND_TOGGLE, json!(false)),
    Setting::new("controller.rumble", GROUP_CONTROLLER, "Vibration", KIND_SLIDER, json!(1.0)).help("How strongly a controller or phone shakes. The least is off.").range(0.0, 1.0, 0.05),
    Setting::new("controller.lights", GROUP_CONTROLLER, "Controller lights", KIND_SLIDER, json!(1.0)).help("How bright a game may make the lights of a controller that has them. The least is off.").range(0.0, 1.0, 0.05),
    Setting::new("controller.hints", GROUP_CONTROLLER, "Button hints", KIND_TOGGLE, json!(true)).help("Shows which button does what, in the menus and as a game starts."),
    Setting::new("audio.latency", GROUP_AUDIO, "Sound buffer", KIND_CHOICE, json!("lowest")).help("A bigger buffer stops crackling on a poor connection, and puts the sound a little behind the picture.").choices(&["lowest", "Lowest delay", "balanced", "Balanced", "smooth", "Smoothest"]),
    Setting::new("states.autoSave", GROUP_STATES, "Save automatically on exit", KIND_TOGGLE, json!(true)),
    Setting::new("states.resume", GROUP_STATES, "When a game is opened", KIND_CHOICE, json!("ask")).choices(&["ask", "Offer to resume", "always", "Always resume", "never", "Start from the beginning"]),
    Setting::new("states.quickSlot", GROUP_STATES, "Quick-save slot", KIND_SLIDER, json!(1.0)).range(1.0, MAX_STATE_SLOT as f64, 1.0),
    Setting::new("states.confirm", GROUP_STATES, "Ask before replacing a saved state", KIND_TOGGLE, json!(true)),
    Setting::new("hotkeys.padCombos", GROUP_HOTKEYS, "Controller shortcuts", KIND_TOGGLE, json!(true)).section("Controller").help("Hold the shortcut button and press another. Start and Select together, or Guide, always opens the menu."),
    Setting::new("hotkeys.padModifier", GROUP_HOTKEYS, "Shortcut button", KIND_CHOICE, json!("select")).section("Controller").help("Held for every shortcut. The game also sees it, unless it's a button the console doesn't have.").choices(&["select", "Select", "l3", "Left stick press", "r3", "Right stick press"]),
    Setting::new("hotkeys.pad.fastForward", GROUP_HOTKEYS, "Fast-forward", KIND_CHOICE, json!("r")).section("Controller").pad_buttons(),
    Setting::new("hotkeys.pad.rewind", GROUP_HOTKEYS, "Rewind", KIND_CHOICE, json!("l")).section("Controller").pad_buttons(),
    Setting::new("hotkeys.pad.quickSave", GROUP_HOTKEYS, "Quick save", KIND_CHOICE, json!("r2")).section("Controller").pad_buttons(),
    Setting::new("hotkeys.pad.quickLoad", GROUP_HOTKEYS, "Quick load", KIND_CHOICE, json!("l2")).section("Controller").pad_buttons(),
    Setting::new("hotkeys.pad.slow", GROUP_HOTKEYS, "Slow motion", KIND_CHOICE, json!("x")).section("Controller").pad_buttons(),
    Setting::new("hotkeys.pad.pause", GROUP_HOTKEYS, "Pause", KIND_CHOICE, json!("y")).section("Controller").pad_buttons(),
    Setting::new("hotkeys.pad.advance", GROUP_HOTKEYS, "Next frame", KIND_CHOICE, json!("right")).section("Controller").pad_buttons(),
    Setting::new("hotkeys.pad.screenshot", GROUP_HOTKEYS, "Screenshot", KIND_CHOICE, json!("a")).section("Controller").pad_buttons(),
    Setting::new("hotkeys.pad.menu", GROUP_HOTKEYS, "Menu", KIND_CHOICE, json!("b")).section("Controller").pad_buttons(),
    Setting::new("hotkeys.key.fastForward", GROUP_HOTKEYS, "Fast-forward", KIND_CHOICE, json!("Space")).section("Keyboard").hotkey_keys(),
    Setting::new("hotkeys.key.rewind", GROUP_HOTKEYS, "Rewind", KIND_CHOICE, json!("Backspace")).section("Keyboard").hotkey_keys(),
    Setting::new("hotkeys.key.quickSave", GROUP_HOTKEYS, "Quick save", KIND_CHOICE, json!("F2")).section("Keyboard").hotkey_keys(),
    Setting::new("hotkeys.key.quickLoad", GROUP_HOTKEYS, "Quick load", KIND_CHOICE, json!("F4")).section("Keyboard").hotkey_keys(),
    Setting::new("hotkeys.key.slow", GROUP_HOTKEYS, "Slow motion", KIND_CHOICE, json!("KeyB")).section("Keyboard").hotkey_keys(),
    Setting::new("hotkeys.key.pause", GROUP_HOTKEYS, "Pause", KIND_CHOICE, json!("KeyP")).section("Keyboard").hotkey_keys(),
    Setting::new("hotkeys.key.advance", GROUP_HOTKEYS, "Next frame", KIND_CHOICE, json!("KeyN")).section("Keyboard").hotkey_keys(),
    Setting::new("hotkeys.key.screenshot", GROUP_HOTKEYS, "Screenshot", KIND_CHOICE, json!("F8")).section("Keyboard").hotkey_keys(),
    Setting::new("hotkeys.key.mute", GROUP_HOTKEYS, "Mute", KIND_CHOICE, json!("KeyM")).section("Keyboard").hotkey_keys(),
    Setting::new("hotkeys.key.osd", GROUP_HOTKEYS, "Show numbers", KIND_CHOICE, json!("KeyO")).section("Keyboard").hotkey_keys(),
    Setting::new("hotkeys.touchBar", GROUP_HOTKEYS, "Shortcut buttons on screen", KIND_TOGGLE, json!(false)).section("Touch").help("Fast-forward, rewind, quick save and quick load, beside the menu button."),
    ]
});

/// A named set of values a person can apply in one go.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    /// Its name.
    pub name: String,
    /// What it does.
    #[serde(default, skip_serializing_if = "is_default")]
    pub description: String,
    /// The settings it sets.
    #[serde(rename = "settings", default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Value>,
    /// The core options it sets.
    #[serde(rename = "coreOptions", default, skip_serializing_if = "BTreeMap::is_empty")]
    pub core_options: BTreeMap<String, String>,
}

fn preset(name: &str, description: &str, values: Value) -> Preset {
    let values = match values {
        Value::Object(m) => m.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    Preset { name: name.into(), description: description.into(), values, core_options: BTreeMap::new() }
}

/// Starting points for the picture.
pub static BUILTIN_PRESETS: LazyLock<Vec<Preset>> = LazyLock::new(|| {
    vec![
        preset(
            "Clean",
            "Sharp pixels and nothing else.",
            json!({"display.scaling": "sharp", "display.scanlines": 0.0, "display.curve": 0.0, "display.mask": 0.0, "display.glow": 0.0, "display.vignette": 0.0, "display.lcdGrid": 0.0, "display.blend": 0.0, "display.flicker": 0.0}),
        ),
        preset(
            "Scanlines",
            "The dark lines of a TV picture, on a flat screen.",
            json!({"display.scaling": "sharp", "display.scanlines": 0.45, "display.curve": 0.0, "display.mask": 0.0, "display.glow": 0.1, "display.vignette": 0.0, "display.lcdGrid": 0.0, "display.blend": 0.0}),
        ),
        preset(
            "CRT TV",
            "Scanlines, a curved glass front and a phosphor pattern.",
            json!({"display.scaling": "sharp", "display.scanlines": 0.5, "display.curve": 0.35, "display.mask": 0.35, "display.glow": 0.25, "display.vignette": 0.3, "display.lcdGrid": 0.0, "display.blend": 0.0}),
        ),
        preset(
            "Arcade",
            "Strong scanlines and glow on a flat tube.",
            json!({"display.scaling": "sharp", "display.scanlines": 0.7, "display.curve": 0.1, "display.mask": 0.5, "display.glow": 0.4, "display.vignette": 0.1, "display.lcdGrid": 0.0, "display.blend": 0.0}),
        ),
        preset(
            "Handheld LCD",
            "A pixel grid and the slow fade of an old handheld's screen.",
            json!({"display.scaling": "sharp", "display.scanlines": 0.0, "display.curve": 0.0, "display.mask": 0.0, "display.glow": 0.0, "display.vignette": 0.0, "display.lcdGrid": 0.45, "display.blend": 0.4, "display.integer": true}),
        ),
    ]
});

/// The picture's effects as numbers and formulas, in the order they are done, so that every app draws the same picture:
/// the browser's shader is made from this file too.
pub static EFFECTS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../data/effects.json")).expect("the effects file is part of the build"));

static SETTING_INDEX: LazyLock<BTreeMap<&'static str, usize>> =
    LazyLock::new(|| SETTINGS.iter().enumerate().map(|(i, s)| (s.key.as_str(), i)).collect());

/// Finds a setting's description.
pub fn setting_for(key: &str) -> Option<&'static Setting> {
    SETTING_INDEX.get(key).map(|&i| &SETTINGS[i])
}

static COLOR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#[0-9a-fA-F]{6}$").expect("colour pattern"));

/// Puts the plain text a choice holds in quotes, with what needs it escaped.
pub(crate) fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Checks a value against its setting and returns it in its one proper form, or says in words what
/// is wrong.
pub fn clean_value(s: &Setting, v: &Value) -> Result<Value, String> {
    match s.kind.as_str() {
        KIND_TOGGLE => v.as_bool().map(Value::Bool).ok_or_else(|| "must be true or false".to_string()),
        KIND_CHOICE => {
            let text = match v {
                Value::String(t) => t.clone(),
                Value::Number(n) => match n.as_f64() {
                    Some(f) if f == f.trunc() && f.abs() < 9.0e18 => (f as i64).to_string(), // "rotate": 90 is what's meant
                    _ => return Err(format!("must be one of {}", choice_list_text(&s.choices))),
                },
                _ => return Err(format!("must be one of {}", choice_list_text(&s.choices))),
            };
            if s.choices.iter().any(|c| c.value == text) {
                return Ok(Value::String(text));
            }
            Err(format!("must be one of {}", choice_list_text(&s.choices)))
        }
        KIND_SLIDER => {
            let f = match v {
                Value::Number(n) => n.as_f64().filter(|f| f.is_finite()),
                _ => None,
            };
            let Some(f) = f else {
                return Err(format!("must be a number from {} to {}", s.min, s.max));
            };
            if f < s.min || f > s.max {
                return Err(format!("must be from {} to {}", s.min, s.max));
            }
            Ok(json!(f))
        }
        KIND_COLOR => match v {
            Value::String(t) if COLOR_RE.is_match(t) => Ok(v.clone()),
            _ => Err("must be a colour like \"#102030\"".into()),
        },
        KIND_BEZEL => match v.as_f64() {
            Some(f) if v.is_number() && (0.0..=9007199254740992.0).contains(&f) && f == f.trunc() => Ok(json!(f)),
            _ => Err("must be the number of an image you uploaded".into()),
        },
        _ => Err("can't be set".into()),
    }
}

fn choice_list_text(list: &[Choice]) -> String {
    let mut s = String::new();
    for (i, c) in list.iter().enumerate() {
        if i == 8 {
            return s + ", …";
        }
        if i > 0 {
            s += ", ";
        }
        s += &quote(&c.value);
    }
    s
}

/// Most core options one layer holds.
pub const MAX_CORE_OPTIONS: usize = 512;
/// Most custom controls one layer holds.
pub const MAX_CUSTOM_CONTROLS: usize = 64;
/// Most presets one layer holds.
pub const MAX_PRESETS: usize = 32;
/// Most values a custom control lists.
pub const MAX_CONTROL_CHOICES: usize = 256;
/// Longest core option name.
pub const MAX_OPTION_KEY: usize = ipc::MAX_OPTION_KEY;
/// Longest core option value.
pub const MAX_OPTION_VALUE: usize = ipc::MAX_OPTION_VALUE;
/// Longest label.
pub const MAX_LABEL: usize = 80;

/// The settings held at one level. Everything in it has been checked.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    /// Setting values by key.
    #[serde(rename = "settings", default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, Value>,
    /// Core option values by name.
    #[serde(rename = "coreOptions", default, skip_serializing_if = "BTreeMap::is_empty")]
    pub core_options: BTreeMap<String, String>,
    /// Controls the person made for core options.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<CustomControl>,
    /// Presets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presets: Vec<Preset>,
}

impl Layer {
    /// Says the layer holds nothing.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty() && self.core_options.is_empty() && self.controls.is_empty() && self.presets.is_empty()
    }
}

/// A control a person defined for a core option: the label they want and how it behaves. It sets
/// one core option and can do nothing else.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomControl {
    /// What it's called.
    pub label: String,
    /// Words that explain it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub help: String,
    /// `toggle`, `choice` or `slider`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The core option it sets.
    pub option: String,
    /// Toggle: the value when on.
    #[serde(default, skip_serializing_if = "is_default")]
    pub on: String,
    /// Toggle: the value when off.
    #[serde(default, skip_serializing_if = "is_default")]
    pub off: String,
    /// Choice and slider: the values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
}

/// A layer with the level it came from.
#[derive(Debug, Clone, Copy)]
pub struct NamedLayer<'a> {
    /// One of the `LEVEL_*` values.
    pub level: &'a str,
    /// The layer, if there is one.
    pub layer: Option<&'a Layer>,
}

/// Every setting's effective value and where it came from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Resolved {
    /// Setting values by key.
    pub values: BTreeMap<String, Value>,
    /// The level each value came from.
    pub sources: BTreeMap<String, String>,
    /// Core options.
    #[serde(rename = "coreOptions")]
    pub core_options: BTreeMap<String, String>,
    /// The level each core option came from.
    #[serde(rename = "coreSources")]
    pub core_sources: BTreeMap<String, String>,
    /// Custom controls.
    pub controls: Vec<CustomControl>,
    /// Presets.
    pub presets: Vec<Preset>,
}

/// Works out the effective settings, with later layers winning. Values are checked again here:
/// what's stored may be older than the settings it was checked against, and a stale value must
/// never reach a game.
pub fn resolve(layers: &[NamedLayer]) -> Resolved {
    let mut r = Resolved::default();
    for s in SETTINGS.iter() {
        r.values.insert(s.key.clone(), s.default.clone());
        r.sources.insert(s.key.clone(), LEVEL_BUILTIN.into());
    }
    let mut control_at: BTreeMap<String, usize> = BTreeMap::new();
    let mut preset_at: BTreeMap<String, usize> = BTreeMap::new();
    for nl in layers {
        let Some(layer) = nl.layer else { continue };
        for (k, v) in &layer.values {
            let Some(s) = setting_for(k) else { continue };
            if let Ok(clean) = clean_value(s, v) {
                r.values.insert(k.clone(), clean);
                r.sources.insert(k.clone(), nl.level.into());
            }
        }
        for (k, v) in &layer.core_options {
            if good_option_key(k) && good_option_value(v) {
                r.core_options.insert(k.clone(), v.clone());
                r.core_sources.insert(k.clone(), nl.level.into());
            }
        }
        for c in &layer.controls {
            // a more specific control for an option replaces the other
            if let Some(&i) = control_at.get(&c.option) {
                r.controls[i] = c.clone();
            } else {
                control_at.insert(c.option.clone(), r.controls.len());
                r.controls.push(c.clone());
            }
        }
        for p in &layer.presets {
            if let Some(&i) = preset_at.get(&p.name) {
                r.presets[i] = p.clone();
            } else {
                preset_at.insert(p.name.clone(), r.presets.len());
                r.presets.push(p.clone());
            }
        }
    }
    r
}

static OPTION_KEY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9_.:-]*$").expect("option key pattern"));

/// Whether this can be a core option's name.
pub fn good_option_key(k: &str) -> bool {
    k.len() <= MAX_OPTION_KEY && OPTION_KEY_RE.is_match(k)
}

/// Whether this can be a core option's value: short, with no control characters.
pub fn good_option_value(v: &str) -> bool {
    v.len() <= MAX_OPTION_VALUE && !v.chars().any(|r| (r as u32) < 0x20 || r as u32 == 0x7f)
}

/// Something about a settings file, with where it is when that's known.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// Line, from 1; 0 when not known.
    #[serde(default, skip_serializing_if = "is_default")]
    pub line: usize,
    /// Column, from 1; 0 when not known.
    #[serde(default, skip_serializing_if = "is_default")]
    pub column: usize,
    /// Where in the document, such as `settings.osd.on`.
    #[serde(default, skip_serializing_if = "is_default")]
    pub path: String,
    /// What it says, in words for a person.
    pub message: String,
}

impl Layer {
    /// Changes a layer: a null value removes a key. It returns what couldn't be used, and
    /// everything else is applied.
    pub fn patch(&mut self, values: &BTreeMap<String, Value>, core: &BTreeMap<String, Option<String>>) -> Vec<Issue> {
        let mut ignored = Vec::new();
        let issue = |path: &str, message: &str| Issue { path: path.into(), message: message.into(), ..Issue::default() };
        for (k, v) in values {
            match setting_for(k) {
                None => ignored.push(issue(k, "there's no setting with this name")),
                Some(_) if v.is_null() => {
                    self.values.remove(k);
                }
                Some(s) => match clean_value(s, v) {
                    Err(e) => ignored.push(issue(k, &e)),
                    Ok(clean) => {
                        self.values.insert(k.clone(), clean);
                    }
                },
            }
        }
        for (k, v) in core {
            match v {
                _ if !good_option_key(k) => ignored.push(issue(k, "this can't be a core option's name")),
                None => {
                    self.core_options.remove(k);
                }
                Some(v) if !good_option_value(v) => ignored.push(issue(k, "this can't be a core option's value")),
                Some(_) if self.core_options.len() >= MAX_CORE_OPTIONS && self.core_options.get(k).is_none_or(|v| v.is_empty()) => {
                    ignored.push(issue(k, "too many core options"))
                }
                Some(v) => {
                    self.core_options.insert(k.clone(), v.clone());
                }
            }
        }
        ignored
    }
}

/// One option a core offers, as told to clients. It's what a runner said, so it's cut to size
/// before anyone stores or shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionInfo {
    /// Key.
    pub key: String,
    /// Label.
    pub label: String,
    /// A longer description.
    #[serde(default, skip_serializing_if = "is_default")]
    pub info: String,
    /// The heading it belongs under.
    #[serde(default, skip_serializing_if = "is_default")]
    pub category: String,
    /// Allowed values.
    #[serde(default)]
    pub choices: Vec<String>,
    /// The name of each choice.
    #[serde(default, skip_serializing_if = "is_default")]
    pub labels: Vec<String>,
    /// Default value.
    #[serde(default)]
    pub default: String,
    /// The core says it doesn't apply just now.
    #[serde(default, skip_serializing_if = "is_default")]
    pub hidden: bool,
}

/// Goes through core options against what a core really offers: an unknown option or an unlisted
/// value is reported, not silently dropped. The runner would ignore them anyway. This is for
/// telling people.
pub fn check_options(core: &BTreeMap<String, String>, offered: &[OptionInfo]) -> Vec<Issue> {
    let by_key: BTreeMap<&str, &OptionInfo> = offered.iter().map(|o| (o.key.as_str(), o)).collect();
    let mut out = Vec::new();
    for (k, v) in core {
        let path = format!("coreOptions.{k}");
        match by_key.get(k.as_str()) {
            None => out.push(Issue { path, message: "this core has no such option, so it will be ignored".into(), ..Issue::default() }),
            Some(o) if !o.choices.iter().any(|c| c == v) => out.push(Issue {
                path,
                message: format!("{} isn't one of this option's values, so it will be ignored", quote(v)),
                ..Issue::default()
            }),
            Some(_) => {}
        }
    }
    out
}

/// What a server allows, whatever anyone's settings say. They exist so that one person's
/// fast-forward or rewind can't starve a small server.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    /// Fast-forward, times normal speed.
    #[serde(rename = "maxSpeed")]
    pub max_speed: f64,
    /// Memory rewind may hold in a game; 0 means it's off here.
    #[serde(rename = "rewindBytes")]
    pub rewind_bytes: i64,
    /// Whether run-ahead may be used.
    #[serde(rename = "runAhead")]
    pub run_ahead: bool,
}

fn as_float(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

/// Turns settings into what a runner is told, held to the server's limits.
pub fn control_for(values: &BTreeMap<String, Value>, lim: Limits) -> ipc::Control {
    let skip = match values.get("emulation.frameSkip").and_then(Value::as_str).unwrap_or("") {
        "off" | "" => 0,
        "auto" => ipc::FRAME_SKIP_AUTO,
        v => v.parse::<i32>().unwrap_or(0),
    };
    let mut ahead = 0;
    if lim.run_ahead {
        ahead = as_float(values.get("emulation.runAhead")) as i32;
        let auto = values.get("emulation.runAheadAuto").and_then(Value::as_bool);
        if ahead == 0 && (auto == Some(true) || auto.is_none()) {
            ahead = ipc::RUN_AHEAD_AUTO;
        }
    }
    let rewind = if values.get("emulation.rewind").and_then(Value::as_bool) == Some(true) { lim.rewind_bytes } else { 0 };
    let secs = as_float(values.get("emulation.rewindSeconds")) as i32;
    ipc::Control {
        frame_skip: Some(skip),
        run_ahead: Some(ahead),
        rewind_bytes: Some(rewind),
        rewind_seconds: Some(secs),
        ..ipc::Control::default()
    }
}
