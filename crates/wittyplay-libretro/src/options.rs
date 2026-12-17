// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A core's options, in every format libretro has had for them, and what a core is asked to skip.

use crate::core::{Core, Inner};
use crate::ffi::{c_string, ccall};
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use wittyplay_engine::EngineOption;

// The newer ways for a core to describe its options.
pub(crate) const ENV_SET_CORE_OPTIONS: u32 = 53;
pub(crate) const ENV_SET_CORE_OPTIONS_INTL: u32 = 54;
pub(crate) const ENV_SET_CORE_OPTIONS_DISPLAY: u32 = 55;
pub(crate) const ENV_SET_CORE_OPTIONS_V2: u32 = 67;
pub(crate) const ENV_SET_CORE_OPTIONS_V2_INTL: u32 = 68;
pub(crate) const ENV_SET_CORE_OPTIONS_UPDATE_CB: u32 = 69;

/// `RETRO_NUM_CORE_OPTION_VALUES_MAX`, part of the structures' layout.
pub(crate) const MAX_CORE_VALUES: usize = 128;
/// A list with no end is a broken core, not a long one.
const MAX_CORE_DEFS: usize = 4096;

/// `retro_core_option_value`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct CoreValue {
    pub value: *const c_char,
    pub label: *const c_char,
}

impl CoreValue {
    #[allow(dead_code)]
    pub(crate) const NULL: CoreValue = CoreValue { value: std::ptr::null(), label: std::ptr::null() };
}

/// `retro_core_option_definition`.
#[repr(C)]
pub(crate) struct CoreDefV1 {
    pub key: *const c_char,
    pub desc: *const c_char,
    pub info: *const c_char,
    pub values: [CoreValue; MAX_CORE_VALUES],
    pub default_value: *const c_char,
}

/// `retro_core_option_v2_definition`.
#[repr(C)]
pub(crate) struct CoreDefV2 {
    pub key: *const c_char,
    pub desc: *const c_char,
    pub desc_categorized: *const c_char,
    pub info: *const c_char,
    pub info_categorized: *const c_char,
    pub category: *const c_char,
    pub values: [CoreValue; MAX_CORE_VALUES],
    pub default_value: *const c_char,
}

/// `retro_core_option_v2_category`.
#[repr(C)]
pub(crate) struct CoreCategory {
    pub key: *const c_char,
    pub desc: *const c_char,
    pub info: *const c_char,
}

/// `retro_core_options_v2`.
#[repr(C)]
pub(crate) struct CoreOptionsV2 {
    pub categories: *const CoreCategory,
    pub definitions: *const CoreDefV2,
}

/// `retro_core_options_intl` and `retro_core_options_v2_intl`: the first is American English.
#[repr(C)]
pub(crate) struct CoreIntl {
    pub us: *const c_void,
    pub local: *const c_void,
}

/// `retro_core_option_display`.
#[repr(C)]
struct DisplayC {
    key: *const c_char,
    visible: bool,
}

/// What a core offered, and what it's been asked to skip.
#[derive(Default)]
pub(crate) struct OptionState {
    pub option_list: Vec<EngineOption>,
    pub option_at: HashMap<String, usize>,
    pub options_moved: bool,
    pub display_cb: usize,
    pub video_off: bool,
    pub audio_off: bool,
    pub fast_forward: bool,

    pub cheat_reset: usize,
    pub cheat_set: usize,
    pub cheats_looked: bool,
}

impl Inner {
    /// Answers the commands that describe options. This frontend's language is English, so what a
    /// core offers for other languages isn't read.
    pub(crate) fn option_environment(&mut self, cmd: u32, data: *mut c_void) -> bool {
        match cmd {
            ENV_SET_CORE_OPTIONS | ENV_SET_CORE_OPTIONS_INTL => {
                if data.is_null() {
                    return true;
                }
                let mut data = data as *const c_void;
                if cmd == ENV_SET_CORE_OPTIONS_INTL {
                    // SAFETY: the core's `retro_core_options_intl`.
                    data = unsafe { (*(data as *const CoreIntl)).us };
                }
                // SAFETY: the core's list of definitions, ended by a null key.
                unsafe { self.read_options_v1(data as *const CoreDefV1) };
            }
            ENV_SET_CORE_OPTIONS_V2 | ENV_SET_CORE_OPTIONS_V2_INTL => {
                if data.is_null() {
                    return true;
                }
                let mut data = data as *const c_void;
                if cmd == ENV_SET_CORE_OPTIONS_V2_INTL {
                    // SAFETY: the core's `retro_core_options_v2_intl`.
                    data = unsafe { (*(data as *const CoreIntl)).us };
                }
                // SAFETY: the core's `retro_core_options_v2`.
                unsafe { self.read_options_v2(data as *const CoreOptionsV2) };
            }
            ENV_SET_CORE_OPTIONS_DISPLAY => {
                if data.is_null() {
                    return true;
                }
                // SAFETY: the core's `retro_core_option_display`.
                let d = unsafe { &*(data as *const DisplayC) };
                // SAFETY: the core's key.
                let key = unsafe { c_string(d.key) };
                if let Some(&i) = self.opt.option_at.get(&key)
                    && self.opt.option_list[i].hidden == d.visible
                {
                    self.opt.option_list[i].hidden = !d.visible;
                    self.opt.options_moved = true;
                }
            }
            ENV_SET_CORE_OPTIONS_UPDATE_CB => {
                if data.is_null() {
                    return true;
                }
                // SAFETY: the core's `retro_core_options_update_display_callback`, one function.
                self.opt.display_cb = unsafe { *(data as *const usize) };
            }
            _ => return false,
        }
        true
    }

    /// # Safety
    /// `def` is null or the core's list of definitions, ended by a null key.
    pub(crate) unsafe fn read_options_v1(&mut self, def: *const CoreDefV1) {
        if def.is_null() {
            return;
        }
        for i in 0..MAX_CORE_DEFS {
            // SAFETY: the list is ended by a null key.
            let d = unsafe { &*def.add(i) };
            if d.key.is_null() {
                return;
            }
            unsafe { self.add_option(d.key, d.desc, d.info, "", &d.values, d.default_value) };
        }
    }

    /// # Safety
    /// `o` is null or the core's `retro_core_options_v2`.
    pub(crate) unsafe fn read_options_v2(&mut self, o: *const CoreOptionsV2) {
        if o.is_null() {
            return;
        }
        // SAFETY: the core's structure.
        let o = unsafe { &*o };
        let mut names: HashMap<String, String> = HashMap::new();
        if !o.categories.is_null() {
            for i in 0..MAX_CORE_DEFS {
                // SAFETY: the list is ended by a null key.
                let k = unsafe { &*o.categories.add(i) };
                if k.key.is_null() {
                    break;
                }
                names.insert(unsafe { c_string(k.key) }, unsafe { c_string(k.desc) });
            }
        }
        if o.definitions.is_null() {
            return;
        }
        for i in 0..MAX_CORE_DEFS {
            // SAFETY: the list is ended by a null key.
            let d = unsafe { &*o.definitions.add(i) };
            if d.key.is_null() {
                return;
            }
            let category = names.get(&unsafe { c_string(d.category) }).cloned().unwrap_or_default();
            unsafe { self.add_option(d.key, d.desc, d.info, &category, &d.values, d.default_value) };
        }
    }

    /// Takes one option from either format, with the same rule as the plain list: a value the
    /// server passed wins when it's one of the choices.
    ///
    /// # Safety
    /// The pointers are the core's strings, each null or C strings.
    pub(crate) unsafe fn add_option(
        &mut self,
        key: *const c_char,
        desc: *const c_char,
        info: *const c_char,
        category: &str,
        values: &[CoreValue; MAX_CORE_VALUES],
        def: *const c_char,
    ) {
        let mut choices = Vec::new();
        let mut labels = Vec::new();
        for v in values {
            if v.value.is_null() {
                break;
            }
            // SAFETY: the core's strings.
            let value = unsafe { c_string(v.value) };
            let mut name = unsafe { c_string(v.label) };
            if name.is_empty() {
                name = value.clone();
            }
            choices.push(value);
            labels.push(name);
        }
        if choices.is_empty() {
            return;
        }
        let k = unsafe { c_string(key) };
        let mut dflt = unsafe { c_string(def) };
        if !choices.contains(&dflt) {
            dflt = choices[0].clone();
        }
        let mut val = dflt.clone();
        if let Some(want) = self.options.get(&k)
            && choices.contains(want)
        {
            val = want.clone();
        }
        let p = self.pin(&val);
        self.vars.insert(k.clone(), p);
        let label = unsafe { c_string(desc) };
        self.note_option(&k, &label, choices, &val);
        let i = self.opt.option_at[&k];
        let o = &mut self.opt.option_list[i];
        o.info = unsafe { c_string(info) };
        o.category = category.to_string();
        o.labels = labels;
        o.default = dflt;
    }

    /// Keeps what a core said about an option. A core may declare its list more than once, and the
    /// newest wins.
    pub(crate) fn note_option(&mut self, key: &str, label: &str, choices: Vec<String>, value: &str) {
        let default = choices[0].clone();
        let o = EngineOption {
            key: key.to_string(),
            label: label.to_string(),
            choices,
            value: value.to_string(),
            default,
            ..Default::default()
        };
        if let Some(&i) = self.opt.option_at.get(key) {
            self.opt.option_list[i] = o;
            return;
        }
        self.opt.option_at.insert(key.to_string(), self.opt.option_list.len());
        self.opt.option_list.push(o);
    }

    /// Looks for the core's cheat functions, once.
    fn find_cheats(&mut self) {
        if self.opt.cheats_looked {
            return;
        }
        self.opt.cheats_looked = true;
        if let Some(lib) = self.lib.as_ref() {
            self.opt.cheat_reset = lib.sym("retro_cheat_reset").unwrap_or(0);
            self.opt.cheat_set = lib.sym("retro_cheat_set").unwrap_or(0);
        }
    }

    /// Changes one option while the game runs; the work of [`wittyplay_engine::Options::set_option`].
    /// Says whether the core must be told its options changed, by calling this function.
    pub(crate) fn set_option_state(&mut self, key: &str, value: &str) -> Option<usize> {
        let &i = self.opt.option_at.get(key)?;
        if !self.opt.option_list[i].choices.iter().any(|c| c == value) {
            return None;
        }
        if self.opt.option_list[i].value != value {
            self.opt.option_list[i].value = value.to_string();
            let p = self.pin(value);
            self.vars.insert(key.to_string(), p);
            self.var_dirty = true;
            return Some(self.opt.display_cb); // this may change which others apply
        }
        Some(0)
    }
}

impl wittyplay_engine::Options for Core {
    /// Lists what the core offers.
    fn options(&self) -> Vec<EngineOption> {
        self.st_ref().opt.option_list.clone()
    }

    /// Changes one option while the game runs. The core reads it when it next asks whether anything
    /// changed. Only a value the core listed gets through, so nothing a person writes can name a
    /// file or reach anything else.
    fn set_option(&mut self, key: &str, value: &str) -> bool {
        let Some(display) = self.st_ref().set_option_state(key, value) else { return false };
        if display != 0 {
            // SAFETY: the core's update-display callback, which takes nothing.
            unsafe { ccall(display, &[]) };
        }
        true
    }

    /// Says the list has moved since the last time anyone looked: a core can hide or show an
    /// option whenever it likes, usually when another one changes.
    fn options_changed(&mut self) -> bool {
        std::mem::take(&mut self.st_ref().opt.options_moved)
    }
}

impl wittyplay_engine::Cheats for Core {
    /// Removes every cheat.
    fn cheat_reset(&mut self) {
        let s = self.st_ref();
        s.find_cheats();
        let f = s.opt.cheat_reset;
        if f != 0 {
            // SAFETY: the core's `retro_cheat_reset`.
            unsafe { ccall(f, &[]) };
        }
    }

    /// Gives the core one code. Not every core acts on them, and it has no way to say.
    fn cheat_set(&mut self, index: i32, enabled: bool, code: &str) {
        let s = self.st_ref();
        s.find_cheats();
        let f = s.opt.cheat_set;
        if f != 0 {
            let p = s.pin(code);
            // SAFETY: the core's `retro_cheat_set(index, enabled, code)`.
            unsafe { ccall(f, &[index as u32 as usize, usize::from(enabled), p as usize]) };
        }
    }
}

impl wittyplay_engine::Output for Core {
    /// Says what's wanted from the next frame.
    fn set_output(&mut self, video: bool, audio: bool, fast_forward: bool) {
        let o = &mut self.st_ref().opt;
        o.video_off = !video;
        o.audio_off = !audio;
        o.fast_forward = fast_forward;
    }
}

// The C strings the tests build, kept for the life of the test run.
#[cfg(test)]
pub(crate) fn leak_c(s: &str) -> *const c_char {
    Box::leak(crate::ffi::cstring(s).into_boxed_c_str()).as_ptr()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests_support::bare_inner;
    use wittyplay_engine::{Cheats as _, Options as _, Output as _};

    fn values(pairs: &[(&str, &str)]) -> [CoreValue; MAX_CORE_VALUES] {
        let mut v = [CoreValue::NULL; MAX_CORE_VALUES];
        for (i, (a, b)) in pairs.iter().enumerate() {
            v[i] = CoreValue { value: leak_c(a), label: leak_c(b) };
        }
        v
    }

    fn defv2(key: &str, desc: &str, info: &str, category: &str, vals: &[(&str, &str)], def: Option<&str>) -> CoreDefV2 {
        CoreDefV2 {
            key: leak_c(key),
            desc: leak_c(desc),
            desc_categorized: leak_c("F"),
            info: leak_c(info),
            info_categorized: leak_c("i"),
            category: leak_c(category),
            values: values(vals),
            default_value: def.map_or(std::ptr::null(), leak_c),
        }
    }

    fn null_v2() -> CoreDefV2 {
        CoreDefV2 {
            key: std::ptr::null(),
            desc: std::ptr::null(),
            desc_categorized: std::ptr::null(),
            info: std::ptr::null(),
            info_categorized: std::ptr::null(),
            category: std::ptr::null(),
            values: [CoreValue::NULL; MAX_CORE_VALUES],
            default_value: std::ptr::null(),
        }
    }

    /// A core hands over these structures in memory, laid out as libretro's header says.
    #[test]
    fn the_newest_option_format_is_read() {
        let mut c = bare_inner(&[("second", "x"), ("third", "../../etc/passwd")]);
        let cats = [
            CoreCategory { key: leak_c("video"), desc: leak_c("Video"), info: leak_c("About the picture") },
            CoreCategory { key: std::ptr::null(), desc: std::ptr::null(), info: std::ptr::null() },
        ];
        let defs = [
            defv2("first", "First", "What it does", "video", &[("a", "Option A"), ("b", "Option B")], Some("b")),
            defv2("second", "Second", "", "", &[("w", ""), ("x", "")], None),
            defv2("third", "Third", "", "", &[("p", "P"), ("q", "Q")], Some("nonsense")),
            defv2("nothing", "No values", "", "", &[], None),
            null_v2(),
        ];
        let mut o = CoreOptionsV2 { categories: cats.as_ptr(), definitions: defs.as_ptr() };
        assert!(c.environment(ENV_SET_CORE_OPTIONS_V2, std::ptr::addr_of_mut!(o).cast()), "refused");
        let list = c.opt.option_list.clone();
        assert_eq!(list.len(), 3, "got {list:?}");
        let f = &list[0];
        assert!(
            f.label == "First"
                && f.info == "What it does"
                && f.category == "Video"
                && f.default == "b"
                && f.value == "b"
                && f.labels[0] == "Option A"
                && unsafe { c_string(c.vars["first"]) } == "b",
            "first: {f:?}"
        );
        let s = &list[1];
        assert!(
            s.value == "x" && s.default == "w" && s.labels[1] == "x",
            "a value from the server should win, and a value with no name is its own name: {s:?}"
        );
        let s = &list[2];
        assert!(s.value == "p" && s.default == "p", "neither a bad default nor a value it doesn't list should count: {s:?}");
    }

    #[test]
    fn the_older_option_formats_are_read() {
        let mut c = bare_inner(&[]);
        let defs = [
            CoreDefV1 {
                key: leak_c("k"),
                desc: leak_c("K"),
                info: leak_c("Info"),
                values: values(&[("1", "One"), ("2", "Two")]),
                default_value: leak_c("2"),
            },
            CoreDefV1 {
                key: std::ptr::null(),
                desc: std::ptr::null(),
                info: std::ptr::null(),
                values: [CoreValue::NULL; MAX_CORE_VALUES],
                default_value: std::ptr::null(),
            },
        ];
        let intl = CoreIntl { us: defs.as_ptr().cast(), local: std::ptr::null() };
        assert!(c.environment(ENV_SET_CORE_OPTIONS_INTL, std::ptr::addr_of!(intl).cast_mut().cast()), "refused");
        let l = &c.opt.option_list;
        assert!(l.len() == 1 && l[0].value == "2" && l[0].labels[1] == "Two" && l[0].info == "Info", "got {l:?}");

        let mut c2 = bare_inner(&[]);
        let defs2 = [defv2("k", "K", "", "", &[("1", "One")], None), null_v2()];
        let o = CoreOptionsV2 { categories: std::ptr::null(), definitions: defs2.as_ptr() };
        let in2 = CoreIntl { us: std::ptr::addr_of!(o).cast(), local: std::ptr::null() };
        assert!(c2.environment(ENV_SET_CORE_OPTIONS_V2_INTL, std::ptr::addr_of!(in2).cast_mut().cast()), "refused");
        let l = &c2.opt.option_list;
        assert!(l.len() == 1 && l[0].key == "k", "got {l:?}");
        // The call that only asks whether the command exists.
        for cmd in [
            ENV_SET_CORE_OPTIONS,
            ENV_SET_CORE_OPTIONS_INTL,
            ENV_SET_CORE_OPTIONS_V2,
            ENV_SET_CORE_OPTIONS_V2_INTL,
            ENV_SET_CORE_OPTIONS_DISPLAY,
            ENV_SET_CORE_OPTIONS_UPDATE_CB,
        ] {
            assert!(c.environment(cmd, std::ptr::null_mut()), "command {cmd}");
        }
    }

    #[test]
    fn a_core_can_hide_and_show_options() {
        let mut c = bare_inner(&[]);
        c.note_option("k", "K", vec!["a".into()], "a");
        let mut core = crate::tests_support::test_core(c);
        let show = |core: &crate::core::Core, key: &str, on: bool| {
            let mut d = DisplayC { key: leak_c(key), visible: on };
            core.st_ref().environment(ENV_SET_CORE_OPTIONS_DISPLAY, std::ptr::addr_of_mut!(d).cast());
        };
        show(&core, "k", false);
        assert!(core.st_ref().opt.option_list[0].hidden && core.options_changed(), "hiding wasn't noted");
        assert!(!core.options_changed(), "it should say so once");
        show(&core, "k", false);
        assert!(!core.options_changed(), "nothing changed that time");
        show(&core, "no such option", true);
        show(&core, "k", true);
        assert!(!core.st_ref().opt.option_list[0].hidden && core.options_changed(), "showing wasn't noted");
    }

    #[test]
    fn an_option_only_takes_what_the_core_listed() {
        let mut c = bare_inner(&[]);
        c.note_option("k", "Label", vec!["a".into(), "b".into()], "a");
        let p = c.pin("a");
        c.vars.insert("k".into(), p);
        let mut core = crate::tests_support::test_core(c);
        for (key, value) in [("k", "c"), ("k", ""), ("k", "../../etc/passwd"), ("other", "a")] {
            assert!(!core.set_option(key, value), "took {key:?} = {value:?}");
            assert!(!core.st_ref().var_dirty, "told the core about {key:?} = {value:?}");
        }
        assert!(core.set_option("k", "b"), "refused a listed value");
        let s = core.st_ref();
        assert!(s.var_dirty && unsafe { c_string(s.vars["k"]) } == "b" && s.opt.option_list[0].value == "b", "the core wasn't told");
        // Setting what it already is isn't a change, and costs the core nothing.
        s.var_dirty = false;
        assert!(core.set_option("k", "b") && !core.st_ref().var_dirty, "a value that didn't change was reported as changed");
    }

    #[test]
    fn an_option_declared_again_replaces_itself() {
        let mut c = bare_inner(&[]);
        c.note_option("k", "Old", vec!["a".into()], "a");
        c.note_option("j", "J", vec!["x".into()], "x");
        c.note_option("k", "New", vec!["a".into(), "b".into()], "b");
        let got = &c.opt.option_list;
        assert!(got.len() == 2 && got[0].label == "New" && got[1].key == "j", "got {got:?}");
    }

    #[test]
    fn what_a_core_is_told_about_output() {
        let mut core = crate::tests_support::test_core(bare_inner(&[]));
        assert_eq!(core.st_ref().av_enable(), 3, "it should start with both on");
        core.set_output(false, true, true);
        assert!(core.st_ref().av_enable() == 2 && core.st_ref().opt.fast_forward);
        core.set_output(true, false, false);
        assert!(core.st_ref().av_enable() == 1 && !core.st_ref().opt.fast_forward);
        // Cheats on a core with no library are a call to nothing.
        core.cheat_reset();
        core.cheat_set(0, true, "code");
    }
}
