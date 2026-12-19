// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Dolphin declares each setting as a `Config::Info`: its system (which file), section, key and
//! default, as in
//!
//! ```text
//! const Info<bool> GFX_WIDESCREEN_HACK{{System::GFX, "Settings", "wideScreenHack"}, false};
//! ```
//!
//! Enums are kept in the INI files as their numbers. Input (the pad and Wii remote files) isn't
//! read: WittyPlay drives the emulator's controllers itself.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::build::{Dflt, Opt, boolean, enum_choices, group_label, number, true_false};
use crate::cpp::{Enumerator, c_string, parse_consts, parse_enums, preprocess, re};
use crate::{Files, file};

pub(crate) const FILES: &[&str] = &[
    "Source/Core/Core/Config/MainSettings.cpp",
    "Source/Core/Core/Config/GraphicsSettings.cpp",
    "Source/Core/VideoCommon/VideoConfig.h",
    "Source/Core/Core/Config/MainSettings.h",
    "Source/Core/Core/PowerPC/PowerPC.h",
    "Source/Core/AudioCommon/Enums.h",
    "Source/Core/Core/HW/EXI/EXI_Device.h",
    "Source/Core/Core/HW/SI/SI_Device.h",
    "Source/Core/Core/HW/HSP/HSP_Device.h",
    "Source/Core/DiscIO/Enums.h",
    "Source/Core/Core/HW/Memmap.h",
];

/// With `-u <dir>`, Dolphin keeps its settings in `<dir>/Config`.
const MAIN_INI: &str = "Config/Dolphin.ini";
const GFX_INI: &str = "Config/GFX.ini";

fn system_file(system: &str) -> Option<&'static str> {
    match system {
        "Main" => Some(MAIN_INI),
        "GFX" => Some(GFX_INI),
        _ => None,
    }
}

/// Defaults Dolphin works out when it runs, as a Linux x86-64 build works them out (each from the
/// function named, at this tag). An empty one isn't offered.
fn runtime_default(def: &str) -> Option<&'static str> {
    match def {
        "PowerPC::DefaultCPUCore()" => Some("1"),            // PowerPC.cpp: JIT64 on x86-64
        "AudioCommon::GetDefaultDPL2Quality()" => Some("2"), // AudioCommon.cpp: DPL2Quality::High
        "GetDefaultRegion()" => Some(""),                    // from the system's locale: not offered
        "AudioCommon::GetDefaultSoundBackend()" => Some(""), // depends on the build: not offered
        "VideoBackendBase::GetDefaultBackendConfigName()" => Some(""),
        _ => None,
    }
}

static INFO: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?s)Info<([\w:]+)>\s*(?:\w+\s*)?\{\s*\{\s*(?:Config::)?System::(\w+)\s*,\s*"([^"]*)"\s*,\s*"([^"]*)"\s*\}\s*,\s*((?:[^{}]|\{\})*?)\s*\}\s*\}?\s*[;,]"#,
    )
});

pub(crate) fn prefix(o: &Opt) -> String {
    if o.file == GFX_INI { "gfx" } else { "main" }.to_string()
}

pub(crate) fn extract(files: &Files) -> Result<Vec<Opt>, String> {
    let mut consts = HashMap::new();
    let mut headers = String::new();
    for p in FILES {
        if p.ends_with(".h") {
            let h = preprocess(file(files, p));
            parse_consts(&h, &mut consts);
            headers.push_str(&h);
            headers.push('\n');
        }
    }
    let enums = parse_enums(&headers, &consts);
    let mut out = Vec::new();
    for p in &FILES[..2] {
        let src = preprocess(file(files, p));
        parse_consts(&src, &mut consts);
        let opts = options(&src, &consts, &enums).map_err(|e| format!("{p}: {e}"))?;
        out.extend(opts);
    }
    Ok(out)
}

fn options(src: &str, consts: &HashMap<String, String>, enums: &HashMap<String, Vec<Enumerator>>) -> Result<Vec<Opt>, String> {
    let mut out = Vec::new();
    for m in INFO.captures_iter(src) {
        let (typ, system, section, key) = (&m[1], &m[2], &m[3], &m[4]);
        let mut def = m[5].trim().to_string();
        let Some(ini) = system_file(system) else {
            continue;
        };
        let mut o = Opt {
            file: ini.to_string(),
            format: "ini".into(),
            path: vec![section.to_string(), key.to_string()],
            group: group(system, section),
            ..Default::default()
        };
        if let Some(rd) = runtime_default(&def) {
            if rd.is_empty() {
                continue;
            }
            def = rd.to_string();
        }
        match typ {
            "bool" => {
                o.typ = "bool";
                if let (b, true) = boolean(&def, consts) {
                    o.default = Some(b.into());
                }
                // Dolphin writes and reads "True" and "False".
                o.values = true_false();
            }
            "int" | "u32" | "s32" | "u64" | "s16" | "u16" | "u8" | "s8" => {
                o.typ = "int";
                o.default = number(&def, consts).map(Dflt::Num);
            }
            "float" | "double" => {
                o.typ = "float";
                o.default = number(&def, consts).map(Dflt::Num);
            }
            "std::string" => {
                o.typ = "string";
                o.default = c_string(&def).map(Dflt::Str);
            }
            _ => {
                let name = &typ[typ.rfind(':').map_or(0, |i| i + 1)..];
                let Some(list) = enums.get(name).filter(|l| !l.is_empty()) else {
                    return Err(format!("{section}/{key}: no enum {typ}"));
                };
                o.typ = "enum";
                o.choices = enum_choices(list, false);
                let mut local = consts.clone();
                for e in list {
                    local.insert(format!("{name}::{}", e.name), e.value.to_string());
                    local.insert(e.name.clone(), e.value.to_string());
                }
                if let Some(f) = number(&def, &local) {
                    o.default = Some(Dflt::Str((f as i64).to_string()));
                }
            }
        }
        out.push(o);
    }
    if out.is_empty() {
        return Err("no settings found".into());
    }
    Ok(out)
}

fn group(system: &str, section: &str) -> String {
    if system == "GFX" { group_label(&["Graphics", section]) } else { group_label(&[section]) }
}
