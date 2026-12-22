// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! `run`: plays a game through the whole real path to a real browser, which measures what it sees
//! and posts the numbers back.

use std::time::Duration;

use wittyplay_ipc as ipc;
use wittyplay_stream::Session;

use crate::flags::{Spec, parse};
use crate::game::GAME_FLAGS;
use crate::results::{GameLine, append_line, jsonl_line, now_rfc3339, read_results, report_lines};
use crate::rig::{RIG_FLAGS, Rig, RigFlags};

const RUN_FLAGS: &[Spec] =
    &[Spec::text("out", "", "add the results to this JSON lines file"), Spec::int("run-ahead", "0", "frames of run-ahead")];

/// What the server says of the game now, for the line above a run's numbers.
pub fn game_line(sess: &Session) -> GameLine {
    let st = sess.stats();
    GameLine {
        core: sess.info().core,
        encoder: st.encoder,
        width: st.width,
        height: st.height,
        game_fps: st.game_fps,
        encoded_fps: st.encoded_fps,
    }
}

/// Plays a game to a browser and writes down what it measures.
pub fn run(args: &[String]) -> Result<(), String> {
    let p = parse("run", &[GAME_FLAGS, RIG_FLAGS, RUN_FLAGS], args)?;
    let flags = RigFlags::from_parsed(&p)?;
    let (out, ahead) = (p.text("out"), p.int("run-ahead"));
    crate::runtime()?.block_on(async move {
        let rig = Rig::start(flags, &[]).await?;
        let r = measure(&rig, &out, ahead).await;
        rig.close().await;
        r
    })
}

async fn measure(rig: &Rig, out: &str, ahead: i64) -> Result<(), String> {
    let sess = rig.session();
    if ahead > 0 {
        let c = ipc::Control { run_ahead: i32::try_from(ahead).ok(), ..ipc::Control::default() };
        sess.apply(c, &rig.flags.game.load().0.options).map_err(|e| e.to_string())?;
    }
    let limit = Duration::from_secs(u64::try_from(rig.flags.seconds).unwrap_or(0) + 90);
    let mut results = rig.results.lock().await;
    tokio::select! {
        b = results.recv() => {
            let b = b.ok_or("the page's results ended")?;
            let r = read_results(&b)?;
            let g = game_line(&sess);
            for l in report_lines(&rig.flags.label, &g, &r) {
                println!("{l}");
            }
            if !out.is_empty() {
                append_line(out, &jsonl_line(&b, &rig.flags.label, &g, &now_rfc3339())?)?;
            }
            Ok(())
        }
        () = tokio::time::sleep(limit) => Err(format!("no results from the page after {}s", limit.as_secs())),
        () = sess.done() => Err("the game ended".into()),
    }
}
