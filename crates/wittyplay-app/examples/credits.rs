// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Writes what the app is made with, and every licence: `cargo run --example credits -- <folder>`. It stops when one
//! has no licence text, so that the app is never packed without. The start page opens its `index.html`.

use std::path::Path;
use witty_credits::{Collect, Credits, Entry, Kind, Native, Policy, Why};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = std::env::args_os().nth(1).ok_or("give the folder to write to")?;
    let folder = Path::new(&folder);
    let manifest_path = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml").into();
    let mut credits = Credits::collect(&Collect { manifest_path, ..Collect::default() })?;
    // The web view's library is built beside the app, not into it: what it is made with is credited all the same.
    let manifest_path = concat!(env!("CARGO_MANIFEST_DIR"), "/web-view/Cargo.toml").into();
    for e in Credits::collect(&Collect { manifest_path, ..Collect::default() })?.entries {
        if !credits.entries.iter().any(|have| have.name == e.name && have.version == e.version) {
            credits.entries.push(e);
        }
    }
    let apache = credits.entries.iter().find(|e| e.license == "Apache-2.0" && e.text.contains("END OF TERMS AND CONDITIONS"));
    let apache = apache.ok_or("no crate has the Apache license's text")?.text.clone();
    // The letters and icons the app draws with aren't crates.
    let (inter, noto) = (witty_screens_assets::INTER_LICENCE, witty_screens_assets::NOTO_LICENCE);
    for (name, version, license, source, text) in [
        ("Inter", "4.001", "OFL-1.1", "https://github.com/rsms/inter", inter),
        ("Noto Sans, Noto Sans Mono and Noto Serif", "", "OFL-1.1", "https://github.com/notofonts", noto),
        ("Material Icons (some icons follow them)", "", "Apache-2.0", "https://github.com/google/material-design-icons", &apache),
    ] {
        credits.add(Native {
            name: name.into(),
            version: version.into(),
            license: license.into(),
            source: source.into(),
            text: text.into(),
            offer: None,
        });
    }
    // The starter games and their core, which the package has beside the module (starter.json, scripts/starter.mjs).
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let starter: serde_json::Value = serde_json::from_slice(&std::fs::read(root.join("starter.json"))?)?;
    let games = starter["games"].as_array().into_iter().flatten();
    for part in std::iter::once(&starter["core"]).chain(games) {
        let words = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
        let id = words(&part["id"]);
        credits.add(Native {
            name: words(&part["title"]).is_empty().then(|| words(&part["name"])).unwrap_or_else(|| words(&part["title"])),
            version: words(&part["version"]),
            license: words(&part["license"]),
            source: words(&part["source"]["url"]),
            text: std::fs::read_to_string(root.join("licenses/starter").join(format!("{id}.txt")))?,
            offer: Some(format!(
                "Its exact source is in this app, in modules/wittyplay/bundled/<system>/starter/sources/{}.",
                words(&part["source"]["file"])
            )),
        });
    }
    credits.sort();
    let report = credits.check(&Policy::default());
    let missing: Vec<String> = report.problems.iter().filter(|p| p.why == Why::NoText).map(ToString::to_string).collect();
    if !missing.is_empty() {
        return Err(missing.join("\n").into());
    }
    credits.write(folder)?;
    std::fs::write(folder.join("index.html"), page(&credits.entries))?;
    Ok(())
}

/// The credits as a page any browser shows, with nothing loaded from elsewhere.
fn page(entries: &[Entry]) -> String {
    let mut out = String::from(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>WittyPlay: open-source credits</title>\n\
         <style>:root{color-scheme:light dark}body{font:1rem/1.5 system-ui,sans-serif;max-width:50rem;margin:2rem auto;padding:0 1rem}\
         summary{padding:.4rem 0;cursor:pointer}pre{white-space:pre-wrap;overflow-wrap:anywhere}</style>\n</head>\n<body>\n<main>\n\
         <h1>Open-source credits</h1>\n<p>WittyPlay is made with the work of others. Each opens to its license.</p>\n",
    );
    for (kind, title) in [(Kind::Native, "Letters, icons and native parts"), (Kind::Crate, "Rust crates")] {
        if !entries.iter().any(|e| e.kind == kind) {
            continue;
        }
        out += &format!("<h2>{title}</h2>\n");
        for e in entries.iter().filter(|e| e.kind == kind) {
            out += &format!("<details><summary>{} {} ({})</summary>\n", plain(&e.name), plain(&e.version), plain(&e.license));
            if e.source.starts_with("https://") {
                out += &format!("<p>Source: <a href=\"{0}\">{0}</a></p>\n", plain(&e.source));
            }
            if let Some(offer) = &e.offer {
                out += &format!("<pre>{}</pre>\n", plain(offer));
            }
            out += &format!("<pre>{}</pre></details>\n", plain(&e.text));
        }
    }
    out + "</main>\n</body>\n</html>\n"
}

/// Text that is only text in a page.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
