// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A person's controller profiles: `wittyplay.controllerProfiles` (every one, or with `profile` what one is and how it
//! behaves) and `wittyplay.profileButtons` (what presses each button of its console). A pad's button can also be
//! chosen by pressing it, in the controllers view; here it is chosen by name, which any app and a remote can do.

use super::keep::download;
use super::online::query_escape;
use super::{Ctx, Row, button, cmd, cmd_confirm, cmd_with, item, nav, switch};
use crate::api::profiles::game_profiles;
use crate::web::Fail;
use serde_json::{Value, json};
use wittyplay_core::controls::{Binding, axis, button as pressed, targets};
use wittyplay_core::profiles::{PROFILE_KEYBOARD, Profile, effective_keys, effective_map, effective_options};

/// The controls of a standard gamepad, as a person knows them.
pub const PAD: &[(&str, &str)] = &[
    ("b0", "Bottom button"),
    ("b1", "Right button"),
    ("b2", "Left button"),
    ("b3", "Top button"),
    ("b4", "Left shoulder"),
    ("b5", "Right shoulder"),
    ("b6", "Left trigger"),
    ("b7", "Right trigger"),
    ("b8", "Select or Back"),
    ("b9", "Start or Menu"),
    ("b10", "Press the left stick"),
    ("b11", "Press the right stick"),
    ("b12", "D-pad up"),
    ("b13", "D-pad down"),
    ("b14", "D-pad left"),
    ("b15", "D-pad right"),
    ("b16", "Home"),
    ("a0-", "Left stick left"),
    ("a0+", "Left stick right"),
    ("a1-", "Left stick up"),
    ("a1+", "Left stick down"),
    ("a2-", "Right stick left"),
    ("a2+", "Right stick right"),
    ("a3-", "Right stick up"),
    ("a3+", "Right stick down"),
];

/// The control a name in [`PAD`] stands for.
pub fn binding_of(name: &str) -> Option<Binding> {
    PAD.iter().find(|(n, _)| *n == name)?;
    if let Some(n) = name.strip_prefix('b') {
        return Some(pressed(n.parse().ok()?));
    }
    let rest = name.strip_prefix('a')?;
    let (n, dir) = rest.split_at(rest.len().checked_sub(1)?);
    Some(axis(n.parse().ok()?, if dir == "-" { -1 } else { 1 }))
}

/// The name in [`PAD`] of a control; `None` for one a standard gamepad doesn't have.
fn name_of(b: &Binding) -> Option<&'static str> {
    PAD.iter().map(|(n, _)| *n).find(|n| binding_of(n).as_ref() == Some(b))
}

fn console_name(id: &str) -> String {
    wittyplay_core::consoles::by_id(id).map_or_else(|| id.to_string(), |c| c.name)
}

/// What a profile is for.
fn scope_words(p: &Profile) -> String {
    let device = match (p.kind == PROFILE_KEYBOARD, p.controller_name.is_empty(), p.controller.is_empty()) {
        (true, ..) => "Keyboard".to_string(),
        (_, false, _) => p.controller_name.clone(),
        (_, _, true) => "Any controller".to_string(),
        _ => "One controller".to_string(),
    };
    let on = match (p.game != 0, p.console.is_empty()) {
        (true, _) if !p.game_title.is_empty() => p.game_title.clone(),
        (true, _) => "one game".into(),
        (_, true) => "every console".into(),
        _ => console_name(&p.console),
    };
    format!("{device} · {on}")
}

/// Every profile of the person's, or the one the page is about.
pub async fn profiles(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    if c.ask.str("show") == "new" {
        return Ok(form());
    }
    let list = game_profiles(c.app, c.module, c.who.id).await?;
    let one = c.ask.str("profile");
    if !one.is_empty() {
        return Ok(list.iter().find(|p| p.id.to_string() == one).map(about).unwrap_or_default());
    }
    Ok(list
        .iter()
        .map(|p| {
            item(format!("profile-{}", p.id), "view", &p.name)
                .icon("devices")
                .sub(scope_words(p))
                .trailing(if p.active { "In use" } else { "" })
                .action(nav(format!("/page/wittyplay-profile?item={}&name={}", p.id, query_escape(&p.name))))
                .done()
        })
        .collect())
}

/// What a new profile is made of: the fields of the page's form.
fn form() -> Vec<Row> {
    let mut consoles = vec![json!({"value": "", "label": "Every console"})];
    let known = wittyplay_core::consoles::all();
    consoles.extend(known.iter().filter(|c| !c.hidden).map(|c| json!({"value": c.id, "label": c.name})));
    vec![
        item("name", "view", "Name")
            .control(json!({"type": "field", "name": "name", "value": "", "placeholder": "My buttons", "maxLength": 60, "required": true}))
            .done(),
        item("kind", "view", "For")
            .control(json!({"type": "select", "name": "kind", "value": "gamepad", "options": [
                {"value": "gamepad", "label": "Any controller"}, {"value": PROFILE_KEYBOARD, "label": "The keyboard"}]}))
            .done(),
        item("console", "view", "Console").control(json!({"type": "select", "name": "console", "value": "", "options": consoles})).done(),
    ]
}

/// One profile: whether it is used, what it is called, how it behaves, and what can be done with it.
fn about(p: &Profile) -> Vec<Row> {
    let id = p.id.to_string();
    let o = effective_options(&p.console, Some(p));
    let set = |key: &str| cmd_with("wittyplay:profile.option", &id, json!({"key": key}));
    let slider = |v: f64, min: f64, max: f64, step: f64, unit: &str| json!({"type": "slider", "value": v, "min": min, "max": max, "step": step, "unit": unit});
    let mut out = vec![
        item("use", "view", "Use it")
            .icon("check")
            .sub(format!("{}. One profile at a time is used for the same controller and games.", scope_words(p)))
            .control(switch("", p.active))
            .action(cmd("wittyplay:profile.use", &id))
            .done(),
        item("name", "view", "Name")
            .icon("devices")
            .control(json!({"type": "field", "name": "name", "value": p.name, "maxLength": 60, "required": true}))
            .action(set("name"))
            .done(),
    ];
    if p.kind != PROFILE_KEYBOARD {
        out.push(
            item("deadzone", "view", "Dead zone")
                .sub("How far a stick moves before it counts. Raise it if something moves by itself.")
                .control(slider((o.deadzone * 100.0).round(), 5.0, 60.0, 1.0, "%"))
                .action(set("deadzone"))
                .done(),
        );
        out.push(
            item("threshold", "view", "Press point")
                .sub("How far a stick or trigger moves before it presses a button.")
                .control(slider((o.threshold * 100.0).round(), 10.0, 90.0, 5.0, "%"))
                .action(set("threshold"))
                .done(),
        );
        out.push(
            item("stickDpad", "view", "The left stick is also the D-pad")
                .control(switch("", o.stick_dpad == Some(true)))
                .action(set("stickDpad"))
                .done(),
        );
        out.push(item("rumble", "view", "Rumble").control(switch("", !o.no_rumble)).action(set("rumble")).done());
        if wittyplay_core::controls::pad_for(&p.console).aim {
            let which = if o.pointer_stick.is_empty() { "off" } else { o.pointer_stick.as_str() };
            out.push(
                item("pointerStick", "view", "What moves the pointer")
                    .control(json!({"type": "select", "value": which, "options": [
                        {"value": "right", "label": "Right stick"}, {"value": "left", "label": "Left stick"}, {"value": "off", "label": "Nothing"}]}))
                    .action(set("pointerStick"))
                    .done(),
            );
            let speed = if o.pointer_speed == 0.0 { 1.0 } else { o.pointer_speed };
            out.push(
                item("pointerSpeed", "view", "Pointer speed")
                    .control(slider(speed, 0.25, 4.0, 0.25, "×"))
                    .action(set("pointerSpeed"))
                    .done(),
            );
        }
    }
    out.push(
        item("copy", "view", "Make a copy")
            .icon("plus")
            .sub("Change the copy, and keep this one as it is.")
            .action(cmd("wittyplay:profile.copy", &id))
            .done(),
    );
    out.push(
        item("export", "view", "Download it")
            .icon("download")
            .sub("A file that can be brought in here, or on another server.")
            .action(download(&format!("/game-profiles/export?id={id}"), "controller-profile.json"))
            .done(),
    );
    out.push(
        item("delete", "view", "Delete it")
            .icon("close")
            .sub("Its console goes back to the usual buttons.")
            .action(cmd_confirm("wittyplay:profile.remove", &id, "Delete this controller profile?"))
            .done(),
    );
    out
}

/// What presses each button of a profile's console. A profile for every console shows the whole of a gamepad.
pub async fn buttons(c: &Ctx<'_>) -> Result<Vec<Row>, Fail> {
    let one = c.ask.str("profile");
    let list = game_profiles(c.app, c.module, c.who.id).await?;
    let Some(p) = list.iter().find(|p| p.id.to_string() == one) else { return Ok(vec![]) };
    if p.raw {
        return Ok(vec![
            item("raw", "view", "This controller reports numbers of its own")
                .icon("info")
                .sub("Its buttons are chosen by pressing them, on the Controllers page of an app it is connected to.")
                .done(),
        ]);
    }
    let id = p.id.to_string();
    let change = |target: i32| cmd_with("wittyplay:profile.button", &id, json!({"target": target}));
    if p.kind == PROFILE_KEYBOARD {
        let keys = effective_keys(&p.console, Some(p));
        return Ok(targets(&p.console)
            .iter()
            .map(|t| {
                let key = keys.get(&t.id).cloned().unwrap_or_default();
                let mut it = item(format!("button-{}", t.id), "view", &t.label)
                    .control(json!({"type": "field", "value": key, "placeholder": "Not used", "maxLength": 32}))
                    .action(change(t.id));
                if p.keys.contains_key(&t.id) {
                    it = it.badge("Changed here");
                }
                it.done()
            })
            .collect());
    }
    let map = effective_map(&p.console, Some(p));
    Ok(targets(&p.console)
        .iter()
        .map(|t| {
            let now = map.get(&t.id);
            let name = now.and_then(name_of);
            let mut options: Vec<Value> = vec![json!({"value": "", "label": "Not used"})];
            if now.is_some() && name.is_none() {
                options.push(json!({"value": "other", "label": "Another button of this controller"}));
            }
            options.extend(PAD.iter().map(|(v, l)| json!({"value": v, "label": l})));
            let value = name.unwrap_or(if now.is_some() { "other" } else { "" });
            let mut it = item(format!("button-{}", t.id), "view", &t.label)
                .control(json!({"type": "select", "value": value, "options": options}))
                .action(change(t.id));
            if p.map.contains_key(&t.id) {
                let mut back = change(t.id);
                back["params"]["clear"] = json!(true);
                it = it.badge("Changed here").actions(vec![button("back", "Use the usual", "x", back)]);
            }
            it.done()
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every control has a name that reads back as itself, and nothing else is one.
    #[test]
    fn a_control_is_known_by_its_name() {
        for (name, _) in PAD {
            let b = binding_of(name).unwrap_or_else(|| panic!("{name}"));
            assert!(b.check().is_ok(), "{name}");
            assert_eq!(name_of(&b), Some(*name));
        }
        for name in ["", "b", "b17", "a", "a9+", "a0", "x", "é"] {
            assert!(binding_of(name).is_none(), "{name}");
        }
    }
}
