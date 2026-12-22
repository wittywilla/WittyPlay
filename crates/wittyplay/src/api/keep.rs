// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The page commands for what a person keeps and changes: saves and battery saves brought in from a file, cheats,
//! patches, a note, how games play, controller profiles; and an administrator's BIOS files and games. Each checks what
//! it is given with the same functions as the module's routes, so a page can do no more than they allow.

use super::commands::{bytes, flag, item, number, on, refreshed, text, uploaded, whole, wrong};
use super::{bezels, cheats, cores, library, options, patches, profiles, saves};
use crate::app::App;
use crate::bios::Brought;
use crate::gameitem::personal_game;
use crate::web::{Fail, Who};
use serde_json::{Value, json};
use witty::Answer;
use witty::host::HostClient;
use witty::module::CommandRequest;
use wittyplay_core::cheats::{Cheat, MAX_CHEAT_FILE};
use wittyplay_core::consoles::Console;
use wittyplay_core::profiles::{CONTROLLER_KEYBOARD, MAX_IMPORT_SIZE, PROFILE_GAMEPAD, PROFILE_KEYBOARD, Profile};
use wittyplay_core::settings::{KIND_BEZEL, KIND_SLIDER, setting_for};

/// The setting with the library that games brought in from a page go to.
pub const UPLOAD_LIBRARY_SETTING: &str = "gamingUploadLibrary";

/// Runs one of these commands. `host` acts as the person, and `module` as the module, which is who an upload is given
/// to and who writes into a library.
pub async fn run(app: &App, host: &HostClient, module: &HostClient, who: &Who, name: &str, r: &CommandRequest) -> Result<Answer, Fail> {
    match name {
        "state.upload" => {
            let id = item(r)?;
            // Checked before the file is read: a stranger's game takes nothing in.
            let game = personal_game(host, number(r)?).await?;
            let file = uploaded(module, &text(r, "upload"), saves::MAX_IMPORT_STATE).await?;
            let used: Vec<i32> = saves::list_saves_in(&app.save_dir(who.id, game.id)?).iter().map(|s| s.slot).collect();
            let free = (1..=wittyplay_ipc::MAX_STATE_SLOT).find(|n| !used.contains(n));
            let slot = free.ok_or_else(|| Fail::new(409, "PLAY409", "Every slot has a save. Delete one first."))?;
            let (_, v) = saves::do_import_save(app, host, who, id, &slot.to_string(), &file.bytes).await?;
            Ok(match v["warning"].as_str().filter(|w| !w.is_empty()) {
                Some(w) => Answer::refresh().with_message(format!("Kept as save {slot}. {w}"), "info"),
                None => Answer::refresh().with_message(format!("Kept as save {slot}"), "success"),
            })
        }
        "battery.upload" => {
            personal_game(host, number(r)?).await?;
            let file = uploaded(module, &text(r, "upload"), saves::MAX_IMPORT_SRM).await?;
            saves::do_import_battery(app, host, who, item(r)?, &file.bytes).await?;
            Ok(Answer::refresh().with_message("The game starts with this save from now on", "success"))
        }

        "cheat.add" => {
            let mut list = own_cheats(app, host, who, item(r)?).await?;
            list.push(Cheat { label: text(r, "label").trim().into(), code: text(r, "code").trim().into(), enabled: true });
            match keep_cheats(app, host, who, item(r)?, &list).await {
                Err(f) if f.status == 400 => Ok(wrong("code", f)),
                done => done.map(|a| a.with_message("Added, and on", "success")),
            }
        }
        "cheat.set" | "cheat.remove" => {
            let mut list = own_cheats(app, host, who, item(r)?).await?;
            let at = usize::try_from(whole(r, "at")?).ok().filter(|n| list.get(*n).is_some_and(|k| k.code == text(r, "code")));
            let at = at.ok_or_else(|| Fail::new(409, "PLAY409", "Your cheats have changed since this page was opened. Open it again."))?;
            if name == "cheat.remove" {
                list.remove(at);
            } else {
                list[at].enabled = flag(r);
            }
            keep_cheats(app, host, who, item(r)?, &list).await
        }
        "cheat.upload" => {
            let mut list = own_cheats(app, host, who, item(r)?).await?;
            let file = uploaded(module, &text(r, "upload"), MAX_CHEAT_FILE).await?;
            let (_, v) = cheats::do_import(host, item(r)?, &file.bytes).await?;
            let brought: Vec<Cheat> = serde_json::from_value(v["cheats"].clone()).unwrap_or_default();
            let before = list.len();
            for k in brought {
                if !list.iter().any(|h| h.code == k.code) {
                    list.push(k);
                }
            }
            let added = list.len() - before;
            keep_cheats(app, host, who, item(r)?, &list).await?;
            Ok(Answer::refresh().with_message(format!("{added} {} added", if added == 1 { "cheat" } else { "cheats" }), "success"))
        }

        "patch.upload" => {
            personal_game(host, number(r)?).await?;
            let file = uploaded(module, &text(r, "upload"), wittyplay_patch::MAX_PATCH).await?;
            patches::do_add(app, host, who, item(r)?, &[("name".into(), file.name)], &file.bytes).await?;
            Ok(Answer::refresh().with_message("Added. It is applied the next time the game starts.", "success"))
        }
        "patch.set" => refreshed(patches::do_put(app, host, who, item(r)?, &text(r, "patch"), &bytes(&json!({"enabled": flag(r)}))).await),
        "patch.remove" => refreshed(patches::do_delete(app, host, who, item(r)?, &text(r, "patch")).await),

        "game.note" => {
            let body = json!({"note": text(r, "value")});
            match library::meta::do_put_meta(app, host, who, number(r)?, &bytes(&body)).await {
                Err(f) if f.status == 400 => Ok(wrong("note", f)),
                done => refreshed(done),
            }
        }

        "setting.set" => {
            let key = text(r, "key");
            let value = if on(r, "clear") { Value::Null } else { setting_value(&key, r.params.get("value")) };
            let mut settings = json!({ (key.clone()): value });
            // A picture chosen to go around the game is shown there too, and none takes it away.
            if key == "display.bezelImage" && !value_is_none(&settings[&key]) {
                settings["display.bezel"] = json!("image");
            }
            change_settings(app, host, who, r, json!({"settings": settings})).await
        }
        "setting.look" => {
            let look = crate::sources::options::look(&text(r, "value")).ok_or_else(|| Fail::bad("there's no look with this name"))?;
            change_settings(app, host, who, r, json!({"settings": look})).await
        }
        "setting.reset" => change_settings(app, host, who, r, json!({"reset": true})).await,
        "option.set" => {
            let value = if on(r, "clear") { Value::Null } else { json!(text(r, "value")) };
            change_settings(app, host, who, r, json!({"coreOptions": { (text(r, "key")): value }})).await
        }
        "bezel.upload" => {
            let file = uploaded(module, &text(r, "upload"), bezels::MAX_BEZEL_UPLOAD).await?;
            bezels::do_add(app, who, &[("name".into(), file.name)], &file.bytes)?;
            Ok(Answer::refresh().with_message("Added. Choose it under Image.", "success"))
        }

        "profile.new" => {
            let keyboard = text(r, "kind") == PROFILE_KEYBOARD;
            let p = Profile {
                name: text(r, "name"),
                kind: if keyboard { PROFILE_KEYBOARD } else { PROFILE_GAMEPAD }.into(),
                controller: if keyboard { CONTROLLER_KEYBOARD.into() } else { String::new() },
                console: text(r, "console"),
                active: true,
                ..Profile::default()
            };
            match profiles::do_create(app, host, module, who, &bytes(&json!(p))).await {
                Err(f) if f.status == 400 => Ok(wrong("name", f)),
                done => refreshed(done).map(|a| a.with_message("Added, and in use. Open it to choose its buttons.", "success")),
            }
        }
        "profile.use" => refreshed(profiles::do_active(app, module, who, item(r)?, &bytes(&json!({"active": flag(r)}))).await),
        "profile.copy" => {
            profiles::do_copy(app, module, who, item(r)?).await?;
            Ok(Answer::refresh().with_message("Copied. The copy is with your other profiles.", "success"))
        }
        "profile.remove" => refreshed(profiles::do_delete(app, who, item(r)?)),
        "profile.upload" => {
            let file = uploaded(module, &text(r, "upload"), MAX_IMPORT_SIZE).await?;
            let (_, v) = profiles::do_import(app, host, module, who, &file.bytes).await?;
            Ok(Answer::refresh().with_message(profiles_words(&v), "info"))
        }
        "profile.option" | "profile.button" => {
            let (_, v) = profiles::do_get(app, module, who, item(r)?).await?;
            let mut p: Profile = serde_json::from_value(v).map_err(|e| Fail::failed("this profile can't be read", e))?;
            if name == "profile.option" {
                profile_option(&mut p, r)?
            } else {
                profile_button(&mut p, r)?
            };
            refreshed(profiles::do_put(app, host, module, who, item(r)?, &bytes(&json!(p))).await)
        }

        "bios.upload" => {
            who.admin_only()?;
            let file = uploaded(module, &text(r, "upload"), crate::bios::BIOS_MAX_BYTES as usize).await?;
            match app.bring_bios(&file.name, file.bytes)? {
                Brought::Put(files) => {
                    Ok(Answer::refresh().with_message(format!("Recognised, and put in place: {}", files.join(", ")), "success"))
                }
                Brought::There => Ok(Answer::refresh().with_message("This server has that file already", "info")),
                Brought::Other(file) => Err(Fail::new(
                    409,
                    "PLAY409",
                    format!("A different file is already there as {file}. Take that one away on the server first."),
                )),
                Brought::Unknown => Err(Fail::new(
                    422,
                    "PLAY422",
                    "This isn’t a BIOS file WittyPlay knows, by what is in it or by its name, so nothing was kept.",
                )),
            }
        }
        "game.edit" => {
            let (key, value) = (text(r, "key"), text(r, "value"));
            let value = match key.as_str() {
                "year" if value.trim().is_empty() => Value::Null,
                "year" => value.trim().parse::<i64>().map_or(json!(value), |y| json!(y)),
                "genres" => json!(value.split(',').map(str::trim).filter(|g| !g.is_empty()).collect::<Vec<_>>()),
                "title" | "overview" | "contentRating" => json!(value.trim()),
                _ => return Err(Fail::bad("a game has no such detail to change")),
            };
            match library::edit::do_put_item(app, host, module, who, number(r)?, &bytes(&json!({ (key.clone()): value }))).await {
                Err(f) if f.status == 400 => Ok(wrong(&key, f)),
                done => refreshed(done),
            }
        }
        "game.picture" => {
            let kind = text(r, "kind");
            if !matches!(kind.as_str(), "poster" | "backdrop") {
                return Err(Fail::bad("kind is poster or backdrop"));
            }
            let body = json!({ (kind): text(r, "picture") });
            refreshed(library::edit::do_put_item(app, host, module, who, number(r)?, &bytes(&body)).await)
        }
        "game.console" => {
            let body = json!({"console": text(r, "value")});
            library::review::do_console_fix(app, host, who, number(r)?, &bytes(&body)).await?;
            Ok(Answer::refresh().with_message("Changed. It shows once the library has been read again.", "success"))
        }
        "game.core" => refreshed(cores::do_game_core_put(app, host, who, item(r)?, &bytes(&json!({"core": text(r, "value")}))).await),
        "game.split" => {
            library::review::do_split(app, host, who, number(r)?).await?;
            Ok(Answer::refresh().with_message("It is a game of its own once the library has been read again.", "success"))
        }
        "game.leaveOut" => {
            library::review::do_not_a_game(app, host, who, number(r)?).await?;
            Ok(Answer::refresh().with_message("Left out. It goes once the library has been read again.", "success"))
        }
        "game.upload" => game_upload(app, host, module, who, r).await,
        other => Err(Fail::not_found(format!("WittyPlay has no command {other}"))),
    }
}

async fn own_cheats(app: &App, host: &HostClient, who: &Who, id: &str) -> Result<Vec<Cheat>, Fail> {
    let (_, v) = cheats::do_get(app, host, who, id).await?;
    Ok(serde_json::from_value(v).unwrap_or_default())
}

async fn keep_cheats(app: &App, host: &HostClient, who: &Who, id: &str, list: &[Cheat]) -> Result<Answer, Fail> {
    refreshed(cheats::do_put(app, host, who, id, &bytes(&json!({ "cheats": list }))).await)
}

fn value_is_none(v: &Value) -> bool {
    v.is_null() || v.as_f64() == Some(0.0)
}

/// A setting's value as it is stored: a control may send a number or an on and off as text.
fn setting_value(key: &str, v: Option<&Value>) -> Value {
    let v = v.cloned().unwrap_or(Value::Null);
    let Some(text) = v.as_str() else { return v };
    match setting_for(key).map(|s| s.kind.as_str()) {
        Some(KIND_SLIDER | KIND_BEZEL) => text.parse::<f64>().map_or(v, |n| json!(n)),
        Some(wittyplay_core::settings::KIND_TOGGLE) => json!(text == "true"),
        _ => v,
    }
}

/// Changes one level of the settings: the one its page said, of the game or console the command is about.
async fn change_settings(app: &App, host: &HostClient, who: &Who, r: &CommandRequest, mut body: Value) -> Result<Answer, Fail> {
    let level = text(r, "level");
    match level.as_str() {
        "game" => body["item"] = json!(number(r)?),
        "console" | "serverConsole" => body["console"] = json!(item(r)?),
        _ => {}
    }
    body["level"] = json!(level);
    let (status, v) = options::do_put(app, host, who, &bytes(&body)).await?;
    if let Some(why) = v["ignored"][0]["message"].as_str() {
        return Err(Fail::bad(format!("That can’t be used: {why}")));
    }
    refreshed(Ok((status, v)))
}

/// Changes how a controller behaves under a profile, or its name.
fn profile_option(p: &mut Profile, r: &CommandRequest) -> Result<(), Fail> {
    let number = || text(r, "value").parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| Fail::bad("value is a number"));
    match text(r, "key").as_str() {
        "name" => p.name = text(r, "value"),
        "deadzone" => p.options.deadzone = number()? / 100.0,
        "threshold" => p.options.threshold = number()? / 100.0,
        "stickDpad" => p.options.stick_dpad = Some(flag(r)),
        "rumble" => p.options.no_rumble = !flag(r),
        "pointerStick" => p.options.pointer_stick = text(r, "value"),
        "pointerSpeed" => p.options.pointer_speed = number()?,
        _ => return Err(Fail::bad("a profile has no such option")),
    }
    Ok(())
}

/// Changes what presses one button of a profile's console.
fn profile_button(p: &mut Profile, r: &CommandRequest) -> Result<(), Fail> {
    let target = i32::try_from(whole(r, "target")?).map_err(|_| Fail::bad("target is a button of the console"))?;
    let value = text(r, "value");
    if p.kind == PROFILE_KEYBOARD {
        // An empty key takes the change back; the console's usual key is used again.
        if value.trim().is_empty() {
            p.keys.remove(&target);
        } else {
            p.keys.insert(target, value.trim().into());
        }
        return Ok(());
    }
    if p.raw {
        return Err(Fail::bad("this controller's buttons are chosen by pressing them"));
    }
    if on(r, "clear") {
        p.map.remove(&target);
        return Ok(());
    }
    match value.as_str() {
        "" => drop(p.map.insert(target, None)),
        "other" => {} // what it has already
        name => {
            let b = crate::sources::profiles::binding_of(name).ok_or_else(|| Fail::bad("a gamepad has no such button"))?;
            p.map.insert(target, Some(b));
        }
    }
    Ok(())
}

/// What became of a file of controller profiles.
fn profiles_words(v: &Value) -> String {
    let n = |k: &str| v[k].as_array().map_or(0, Vec::len);
    let mut words = format!("{} brought in", n("imported"));
    if let Some(first) = v["rejected"].as_array().and_then(|l| l.first()) {
        let (name, why) = (first["name"].as_str().unwrap_or(""), first["error"].as_str().unwrap_or(""));
        words.push_str(&format!(", {} not: {name}: {why}", n("rejected")));
    }
    if let Some(note) = v["notes"][0].as_str() {
        words.push_str(&format!(". {note}"));
    }
    words
}

// ---------------------------------------------------------------- a game brought in

/// A file's own name, fit for any file system: no folders, nothing a system refuses, no dot or space at its ends.
fn library_file_name(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let kept: String = base.chars().filter(|c| !c.is_control() && !r#"<>:"|?*"#.contains(*c)).take(200).collect();
    let kept = kept.trim_matches([' ', '.']);
    (!kept.is_empty() && kept.contains('.')).then(|| kept.to_string())
}

/// Where a console's game goes in a library, so that a scan knows its console: a folder of the console's name, or the
/// first of its other names a scan reads as this console.
fn game_path(console: &Console, file: &str) -> Option<String> {
    let names = [&console.name, &console.short, &console.id].into_iter().chain(&console.aliases);
    names
        .map(|n| n.chars().map(|c| if r#"/\<>:"|?*"#.contains(c) { '-' } else { c }).collect::<String>())
        .map(|folder| format!("{}/{file}", folder.trim_matches([' ', '.'])))
        .find(|p| wittyplay_core::consoles::detect(p) == console.id)
}

/// Puts a game an administrator uploads into the library they chose for it, in its console's folder. It is passed on
/// as it comes in, never held whole, and never written over a file that is there.
async fn game_upload(app: &App, host: &HostClient, module: &HostClient, who: &Who, r: &CommandRequest) -> Result<Answer, Fail> {
    who.admin_only()?;
    let console = wittyplay_core::by_id(item(r)?).filter(|c| crate::consoles::console_known(&c.id));
    let console = console.ok_or_else(|| Fail::not_found("no such console"))?;
    let library = app.settings.text(module, UPLOAD_LIBRARY_SETTING, "").await;
    if library.is_empty() {
        return Err(Fail::new(
            409,
            "PLAY409",
            "Choose the library games go to first: Settings, Games & emulators, Library for uploaded games.",
        ));
    }
    let known = super::listing::games_libraries(host).await?;
    let library = known.iter().find(|l| l.id == library);
    let library = library.ok_or_else(|| {
        Fail::new(409, "PLAY409", "The library for uploaded games isn’t a games library any more. Choose another in Settings.")
    })?;
    let upload = text(r, "upload");
    if upload.is_empty() {
        return Err(Fail::bad("choose a file first"));
    }
    let file = module.upload(&upload).await.map_err(super::commands::upload_gone)?;
    let name = library_file_name(&file.name).ok_or_else(|| Fail::bad("this file has no name a game could have"))?;
    let ext = wittyplay_core::paths::ext(&name).to_lowercase();
    let archive = wittyplay_archive::is_archive(&name);
    if !console.accepts(&ext) && !archive {
        return Err(Fail::new(422, "PLAY422", format!("{} doesn’t play {ext} files.", console.name)));
    }
    let path = game_path(&console, &name)
        .ok_or_else(|| Fail::new(422, "PLAY422", "A scan couldn’t tell this file’s console, so it wasn’t added."))?;
    let length = file.length.ok_or_else(|| Fail::new(411, "PLAY411", "The server didn’t say how large this file is. Send it again."))?;
    let written = witty::files::write_body(module, &library.id, &path, length, file.into_body()).await.map_err(|p| match p.status {
        409 => Fail::new(409, "PLAY409", format!("{name} is in {} already.", library.name)),
        413 => Fail::new(413, "PLAY413", "This file is larger than this server takes in."),
        507 => Fail::new(507, "PLAY507", "The library’s disk hasn’t room for this file."),
        _ => Fail::host(&p, 502, "PLAY502", "the server couldn’t add this file"),
    })?;
    tracing::info!(cat = "games", console = %console.id, library = %library.id, user = who.id, "a game was brought in");
    Ok(Answer::refresh().with_message(
        match written {
            witty::files::Written::Added(it) => format!("{} is in {} now", it.title, library.name),
            witty::files::Written::Pending => format!("{name} is in {}. It shows once the server has read it.", library.name),
        },
        "success",
    ))
}

#[cfg(test)]
#[path = "keep_tests.rs"]
mod tests;
