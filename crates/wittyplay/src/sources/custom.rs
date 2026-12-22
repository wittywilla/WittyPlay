// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Custom cores and custom consoles, for administrators on any app: what is here and how each stands
//! (`wittyplay.customCores`), a core waiting to be approved (`wittyplay.stagedCore`) and the consoles somebody described
//! (`wittyplay.customConsoles`).
//!
//! What puts another program on the server takes the administrator's password, which only a route asks for
//! (`x-witty-confirm`): turning this on, adding or replacing a core, approving a changed file, going back to an older
//! version and adding files to one. Those open the small view `custom-cores` ([`ADD`]). Everything else is here.

use super::online::{console_short, query_escape};
use super::{Ctx, Row, cmd, cmd_confirm, cmd_with, item, nav, nav_layer, switch};
use crate::api::custom::{do_get, staged_for};
use crate::custom::CoreReport;
use crate::web::Fail;
use serde_json::{Value, json};
use wittyplay_core::customconsoles::CustomConsole;

/// The page of the small view that does what needs the password.
const ADD: &str = "/page/wittyplay-custom-add";
const CORE: &str = "/page/wittyplay-custom-core";
const CONSOLE: &str = "/page/wittyplay-custom-console";
const APPROVE: &str = "/page/wittyplay-custom-approve";

/// The rows of one of these sources.
pub async fn rows(c: &Ctx<'_>, name: &str) -> Result<Vec<Row>, Fail> {
    if name == "wittyplay.stagedCore" {
        return Ok(staged(c));
    }
    let (_, v) = do_get(c.app, c.host, &c.asker()).await?;
    let show = c.ask.str("show");
    if name == "wittyplay.customConsoles" {
        return Ok(if show == "form" { console_form(&v, &c.ask.str("console")) } else { consoles(&v) });
    }
    let core = c.ask.str("core");
    if core.is_empty() {
        return Ok(cores(c, &v));
    }
    let found = v["cores"].as_array().into_iter().flatten().find(|k| k["id"] == core.as_str());
    Ok(found.map(|k| if show == "consoles" { plays(k) } else { one_core(&v, k) }).unwrap_or_default())
}

fn word<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn list(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
}

fn size(n: i64) -> String {
    if n >= 1 << 20 { format!("{:.1} MB", n as f64 / f64::from(1 << 20)) } else { format!("{} KB", (n >> 10).max(1)) }
}

/// The page that does `what` with the password, for a core that is here or a new one ("").
fn add(what: &str, title: &str, core: &str) -> Value {
    nav(format!("{ADD}?of={}&item={}&name={}", query_escape(what), query_escape(core), query_escape(title)))
}

/// What to say about a licence: it is only ever a claim, so it says whose.
fn licence_words(licence: &str, source: &str, non_commercial: bool) -> String {
    let whose = match source {
        "info" => ", according to its info file",
        "table" => ", going by its name",
        "admin" => ", as you entered it",
        _ => "",
    };
    let what = if licence.is_empty() { "not known" } else { licence };
    format!("Licence: {what}{whose}.{}", if non_commercial { " Non-commercial use only." } else { "" })
}

// ---------------------------------------------------------------- the list

/// Whether custom cores are on, each one here, what waits for an answer, and the ways to add one.
fn cores(c: &Ctx<'_>, v: &Value) -> Vec<Row> {
    let on = v["enabled"] == json!(true);
    let mut state = item("state", "view", "Custom cores").icon(if on { "check" } else { "info" }).trailing(if on { "On" } else { "Off" });
    state = if on {
        state.sub("A core is a program, and it runs on this server whenever someone plays with it, boxed in, in its own process. Only add cores you trust. Choose this to turn them off.")
            .action(cmd_confirm("wittyplay:customCores.off", "", "Turn off custom cores? Games stop using them. They stay here until you remove them."))
    } else if v["locked"] == json!(true) {
        state.sub("Whoever runs this machine has kept custom cores off.")
    } else if v["needsSwitch"] == json!(true) {
        state.sub("The server's owner has to let WittyPlay run native code first, in its permissions.")
    } else if v["canEnable"] != json!(true) {
        state.sub(format!("They can't be used on this system: the only thing boxing a core in here would be {}.", word(v, "sandbox")))
    } else {
        state.sub("Turning them on takes your password.").action(add("on", "Turn on custom cores", ""))
    };
    let mut out = vec![state.done()];
    for s in staged_for(c.app, &c.asker()) {
        out.push(
            item(format!("staged-{}", s.token), "view", format!("Decide about {}", s.report.name))
                .icon("warning")
                .sub("It loaded in the sandbox and waits for your answer, for an hour.")
                .action(nav(format!("{APPROVE}?item={}&name={}", s.token, query_escape(&s.report.name))))
                .done(),
        );
    }
    for k in v["cores"].as_array().into_iter().flatten() {
        let names: Vec<String> = list(&k["consoles"]).iter().map(|id| console_short(c, id)).collect();
        let sub = if names.is_empty() { "For no console yet.".to_string() } else { format!("For {}.", names.join(", ")) };
        let to = format!("{CORE}?item={}&name={}", word(k, "id"), query_escape(word(k, "name")));
        let it = item(format!("core-{}", word(k, "id")), "view", word(k, "name")).icon("plug");
        out.push(it.sub(sub).trailing(state_word(&k["state"])).badge("Third-party").action(nav(to)).done());
    }
    if !on {
        return out;
    }
    out.push(
        item("add-file", "view", "Add a core from a file")
            .icon("plus")
            .sub(format!(
                "This server is {}, so it needs a file ending in {}, or a .zip with one in it.",
                word(v, "platform"),
                word(v, "libraryExt")
            ))
            .action(add("file", "Add a core from a file", ""))
            .done(),
    );
    out.push(
        item("add-address", "view", "Add a core from an address")
            .icon("globe")
            .sub("The server downloads it. The address starts with https and is on the public internet.")
            .action(add("address", "Add a core from an address", ""))
            .done(),
    );
    for p in v["placed"].as_array().into_iter().flatten() {
        let it = item(format!("placed-{}", word(p, "key")), "view", format!("Add {}", word(p, "name"))).icon("folder");
        let refused = word(p, "refuse");
        out.push(if refused.is_empty() {
            it.sub(format!("{}, waiting in {}.", size(p["size"].as_i64().unwrap_or(0)), word(p, "folder")))
                .action(add(&format!("placed~{}", word(p, "key")), word(p, "name"), ""))
                .done()
        } else {
            it.sub(refused).trailing("Can't be added").done()
        });
    }
    out
}

fn state_word(state: &Value) -> &'static str {
    match state["state"].as_str() {
        Some("changed") => "Its file changed",
        Some("missing") => "Its file is gone",
        Some("link") => "Its file is a link",
        _ => "Ready",
    }
}

// ---------------------------------------------------------------- one core

/// One core: how it stands and has done, what it is called, its older versions and what can be done with it.
fn one_core(v: &Value, k: &Value) -> Vec<Row> {
    let id = word(k, "id");
    let on = v["enabled"] == json!(true);
    let set = |key: &str| cmd_with("wittyplay:customCore.set", id, json!({"key": key}));
    let plays = &k["plays"];
    let starts = plays["starts"].as_i64().unwrap_or(0);
    let mut how = format!("Version {}.", if word(k, "version").is_empty() { "not stated" } else { word(k, "version") });
    if starts > 0 {
        how += &format!(
            " Started {starts} {}, {} didn't work.",
            super::plural(starts, "time", "times"),
            plays["failures"].as_i64().unwrap_or(0)
        );
    }
    let mut out =
        vec![item("state", "view", word(k, "name")).icon("plug").sub(how).trailing(state_word(&k["state"])).badge("Third-party").done()];
    if !word(plays, "lastError").is_empty() {
        out.push(item("error", "view", "The last time it didn't work").icon("warning").sub(word(plays, "lastError")).done());
    }
    if on && k["state"]["state"] == "changed" {
        out.push(
            item("reapprove", "view", "Approve its changed file")
                .icon("warning")
                .sub("It doesn't run until you do. Approve it only if you changed it yourself. Takes your password.")
                .action(add("reapprove", word(k, "name"), id))
                .done(),
        );
    }
    if on {
        let field = |key: &str, value: &str, most: usize, hint: &str| json!({"type": "field", "name": key, "value": value, "maxLength": most, "placeholder": hint});
        out.push(item("name", "view", "Name").control(field("name", word(k, "name"), 120, "Its name")).action(set("name")).done());
        out.push(
            item("license", "view", "Licence")
                .sub(licence_words(word(k, "license"), word(k, "licenseSource"), k["nonCommercial"] == json!(true)))
                .control(field(
                    "license",
                    if word(k, "licenseSource") == "admin" { word(k, "license") } else { "" },
                    200,
                    "Fill this in if you know better",
                ))
                .action(set("license"))
                .done(),
        );
        out.push(
            item("note", "view", "Your note")
                .control(field("note", word(k, "note"), 2000, "For administrators"))
                .action(set("note"))
                .done(),
        );
    }
    if let Ok(report) = serde_json::from_value::<CoreReport>(k["report"].clone()) {
        out.extend(facts(&report));
    }
    let from = [word(k, "source"), word(k, "sourceUrl")].join(" ");
    out.push(
        item("from", "view", "Where it came from").icon("info").sub(format!("{}. Added by {}.", from.trim(), word(k, "addedBy"))).done(),
    );
    if on {
        for old in k["versions"].as_array().into_iter().flatten().filter(|o| o["current"] != json!(true)) {
            let sum = word(old, "sha256");
            out.push(
                item(
                    format!("version-{sum}"),
                    "view",
                    format!("Go back to {}", if word(old, "version").is_empty() { "an older version" } else { word(old, "version") }),
                )
                .icon("history")
                .sub(format!("SHA-256 {}. Takes your password.", sum.get(..16).unwrap_or(sum)))
                .action(add(&format!("rollback~{sum}"), word(k, "name"), id))
                .done(),
            );
        }
        let gives = |row: &str, title: &str, what: &str| {
            item(row, "view", title).icon("plus").sub("Takes your password and a file.").action(add(what, word(k, "name"), id)).done()
        };
        out.push(gives("replace", "Replace it with another build", "file"));
        out.push(gives("files", "Add its info or support files", "files"));
    }
    out.push(
        item("remove", "view", format!("Remove {}", word(k, "name")))
            .icon("warning")
            .sub("Saves stay: they belong to people and games, not cores.")
            .action(cmd_confirm("wittyplay:customCore.remove", id, "Remove this core and its older versions from the server?"))
            .done(),
    );
    out
}

/// The consoles a core may be used for, those it is used for first: a switch for each, and which it is the usual core of.
fn plays(k: &Value) -> Vec<Row> {
    let (id, has, usual) = (word(k, "id"), list(&k["consoles"]), list(&k["defaultFor"]));
    let mut out = vec![];
    for (console, name) in pickable(&has, &list(&k["report"]["consoles"])) {
        let on = has.contains(&console);
        let change = |key: &str| cmd_with("wittyplay:customCore.set", id, json!({"key": key, "console": console}));
        out.push(item(format!("console-{console}"), "view", &name).control(switch("", on)).action(change("console")).done());
        if on {
            out.push(
                item(format!("usual-{console}"), "view", format!("Use it for {name} unless someone chooses another"))
                    .control(switch("", usual.contains(&console)))
                    .action(change("default"))
                    .done(),
            );
        }
    }
    out
}

/// Every console a core can be given to: those it has, those its file types fit, then the rest.
fn pickable(has: &[String], fits: &[String]) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> =
        wittyplay_core::consoles::all().iter().filter(|k| !k.hidden).map(|k| (k.id.clone(), k.name.clone())).collect();
    all.sort_by_key(|(id, _)| (!has.contains(id), !fits.contains(id)));
    all
}

/// What the file said of itself when it was tried: a claim, never a fact.
fn facts(r: &CoreReport) -> Vec<Row> {
    let fact = |id: &str, title: &str, sub: String| item(format!("fact-{id}"), "view", title).icon("info").sub(sub).done();
    let or = |s: String, no: &str| if s.is_empty() { no.to_string() } else { s };
    let bios: Vec<String> = r
        .bios
        .iter()
        .map(|b| {
            format!(
                "{} ({}, {})",
                b.file,
                if b.required { "required" } else { "optional" },
                if b.present { "found" } else { "not here yet" }
            )
        })
        .collect();
    let gpu = match r.needs_gpu.as_str() {
        "yes" => "Yes.",
        "maybe" => "Maybe.",
        _ => "It doesn't look like it.",
    };
    let mut out = vec![
        fact(
            "opens",
            "Opens",
            or(r.extensions.iter().map(|e| format!(".{}", e.trim_start_matches('.'))).collect::<Vec<_>>().join(", "), "It doesn't say."),
        ),
        fact(
            "bios",
            "BIOS files",
            or(bios.join(", "), if r.bios_known { "None, according to its info file." } else { "Not known: only an info file would say." }),
        ),
        fact("gpu", "Needs a graphics card", format!("{gpu} {}", r.gpu_why).trim().into()),
        fact("file", "Its file", format!("{}, {}, SHA-256 {}", r.arch, size(i64::try_from(r.size).unwrap_or(0)), r.sha256)),
    ];
    for (n, w) in r.warnings.iter().enumerate() {
        out.push(item(format!("warning-{n}"), "view", "Worth knowing").icon("warning").sub(w.clone()).done());
    }
    if !r.sandbox_note.is_empty() {
        out.push(
            item("sandbox", "view", "Part of the sandbox isn't here")
                .icon("warning")
                .sub(r.sandbox_note.trim_start_matches("sandbox: "))
                .done(),
        );
    }
    out
}

// ---------------------------------------------------------------- a core waiting for an answer

/// A core that loaded in its test and waits for whoever added it: what it said of itself, or the fields of the form
/// that approves it (`show` as `form`).
fn staged(c: &Ctx<'_>) -> Vec<Row> {
    let token = c.ask.str("item");
    let Some(s) = staged_for(c.app, &c.asker()).into_iter().find(|s| s.token == token) else { return vec![] };
    let r = &s.report;
    if c.ask.str("show") != "form" {
        let mut out = vec![
            item("passed", "view", format!("{} loaded in the sandbox", r.name))
                .icon("check")
                .sub("It answered as a core does. That shows it is a core, not that it is safe or will play your games well.")
                .trailing(r.version.clone())
                .done(),
            item("licence", "view", licence_words(&r.license, &r.license_source, r.non_commercial))
                .icon("info")
                .sub("Third-party software nobody here has checked. What it is licensed for is between you and its authors.")
                .done(),
        ];
        out.extend(facts(r));
        out.push(
            item("cancel", "view", "Don't add it")
                .icon("close")
                .sub("Its file is thrown away.")
                .action(cmd("wittyplay:customCore.cancel", &s.token))
                .done(),
        );
        return out;
    }
    let old = crate::custom::custom_core_row(c.app, &s.replaces);
    let has = old.as_ref().map_or_else(|| r.consoles.clone(), |o| o.consoles.clone());
    let field = |key: &str, value: &str, most: usize| json!({"type": "field", "name": key, "value": value, "maxLength": most});
    let mut name = field("name", old.as_ref().map_or(&r.name, |o| &o.name), 120);
    name["required"] = json!(true);
    let mut out = vec![item("name", "view", "Name").control(name).done()];
    if old.is_none() {
        let mut own = field("id", &r.id, 64);
        (own["required"], own["pattern"], own["patternHint"]) =
            (json!(true), json!("[a-z0-9][a-z0-9_\\-]*"), json!("Small letters, numbers, dashes and underscores"));
        out.push(item("id", "view", "Name on this server").sub("Small letters, numbers, dashes and underscores.").control(own).done());
    }
    out.push(
        item("license", "view", "Licence").sub("Fill this in if you know better than it says.").control(field("license", "", 200)).done(),
    );
    out.push(
        item("ack", "view", "I understand this runs as code on this server")
            .sub("In its sandbox, whenever someone plays with it.")
            .control(json!({"type": "switch", "name": "acknowledged", "value": false, "required": true}))
            .done(),
    );
    for (console, title) in pickable(&has, &r.consoles) {
        let on = has.contains(&console);
        out.push(
            item(format!("console-{console}"), "view", format!("Use it for {title}"))
                .control(switch(&format!("console.{console}"), on))
                .done(),
        );
    }
    out
}

// ---------------------------------------------------------------- custom consoles

fn consoles(v: &Value) -> Vec<Row> {
    let on = v["enabled"] == json!(true);
    let mut out = vec![];
    for k in v["consoles"].as_array().into_iter().flatten() {
        let (id, name) = (word(k, "id"), word(k, "name"));
        let games = k["games"].as_i64().unwrap_or(0);
        let mut it = item(format!("console-{id}"), "view", name)
            .icon("game")
            .sub(format!("Opens {}.", list(&k["extensions"]).join(", ")))
            .trailing(format!("{games} {}", super::plural(games, "game", "games")))
            .actions(vec![super::button(
                "remove",
                "Remove",
                "x",
                cmd_confirm("wittyplay:customConsole.remove", id, "Remove this console? Its games stay in their library."),
            )]);
        if on {
            it = it.action(nav_layer(format!("{CONSOLE}?item={id}&name={}", query_escape(name))));
        }
        out.push(it.done());
    }
    if on {
        out.push(
            item("add", "view", "Describe a console")
                .icon("plus")
                .sub("One WittyPlay doesn't know: its name, its file types, and whose controller it is like.")
                .action(nav_layer(format!("{CONSOLE}?name=Describe%20a%20console")))
                .done(),
        );
    } else if out.is_empty() {
        out.push(item("off", "view", "Custom cores are off").icon("info").sub("Consoles of your own come with them.").done());
    }
    out
}

/// A console's BIOS files as lines of text: the file, what it is for, and `required` when it can't be played without.
pub fn bios_lines(console: &CustomConsole) -> String {
    let line = |b: &wittyplay_core::consoles::Bios| format!("{} | {}{}", b.file, b.for_, if b.required { " | required" } else { "" });
    console.bios.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// The fields that describe a console, filled in for one that is here.
fn console_form(v: &Value, id: &str) -> Vec<Row> {
    let all = v["consoles"].as_array().into_iter().flatten();
    let now: CustomConsole = match all.clone().find(|k| k["id"] == id) {
        Some(k) => serde_json::from_value(without(k, &["games", "libraries"])).unwrap_or_default(),
        None if id.is_empty() => CustomConsole::default(),
        None => return vec![],
    };
    let field = |key: &str, value: String, most: usize, hint: &str, required: bool| json!({"type": "field", "name": key, "value": value, "maxLength": most, "placeholder": hint, "required": required});
    let mut pads = vec![json!({"value": "", "label": "A whole gamepad"})];
    pads.extend(v["padChoices"].as_array().into_iter().flatten().map(|p| json!({"value": p["id"], "label": p["name"]})));
    let mut bios = field("bios", bios_lines(&now), 4000, "bios.bin | Starts every game | required", false);
    bios["multiline"] = json!(true);
    let mut out = vec![
        item("name", "view", "Name").control(field("name", now.name.clone(), 60, "", true)).done(),
        item("short", "view", "Short name").control(field("short", now.short.clone(), 20, "", true)).done(),
        item("extensions", "view", "Its file types")
            .sub("With spaces between, such as .abc .rom")
            .control(field("extensions", now.extensions.join(" "), 400, ".abc .rom", true))
            .done(),
        item("aliases", "view", "Folder names that mean it")
            .sub("With commas between.")
            .control(field("aliases", now.aliases.join(", "), 400, "", false))
            .done(),
        item("padLike", "view", "Its controller is like")
            .control(json!({"type": "select", "name": "padLike", "value": now.pad_like, "options": pads}))
            .done(),
        item("bios", "view", "BIOS files it uses")
            .sub("One on each line: the file, what it is for, and the word required if games don't start without it, with | between.")
            .control(bios)
            .done(),
    ];
    let mut cores: Vec<(&str, &str)> = v["cores"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(v["otherCores"].as_array().into_iter().flatten())
        .map(|k| (word(k, "id"), word(k, "name")))
        .collect();
    cores.sort_by_key(|(id, _)| !now.cores.iter().any(|c| c == id));
    out.extend(cores.iter().map(|(id, name)| {
        item(format!("core-{id}"), "view", format!("Plays with {name}"))
            .control(switch(&format!("core.{id}"), now.cores.iter().any(|c| c == id)))
            .done()
    }));
    out
}

fn without(v: &Value, keys: &[&str]) -> Value {
    let mut v = v.clone();
    if let Some(m) = v.as_object_mut() {
        m.retain(|k, _| !keys.contains(&k.as_str()));
    }
    v
}
