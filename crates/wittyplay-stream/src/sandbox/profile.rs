// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The profile a Mac's `sandbox-exec` is given. It is plain text, so it builds and is tested on
//! every system.

use std::path::Path;

/// Quotes text for a sandbox profile, so a folder's name can't end its string and add a rule of its
/// own.
pub fn sbpl_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A Mac's sandbox for a runner: no network, writing only to the save folder, and no starting
/// programs, other than the runner itself, which `sandbox-exec` is about to start from inside the
/// sandbox. Without saying so that refuses too, and no game would ever start.
pub fn runner_profile(runner: &str, save_dir: &str) -> String {
    format!(
        "(version 1)(allow default)(deny network*)(deny process-exec*)(allow process-exec (literal {}))(deny file-write*)(allow file-write* (subpath {}))(allow file-write-data (literal \"/dev/null\"))",
        sbpl_string(runner),
        sbpl_string(save_dir)
    )
}

/// A path as a sandbox sees it: on a Mac, `/tmp`, `/var` and `/etc` are links, and a rule about the
/// name of a link matches nothing.
pub fn real_path(p: &str) -> String {
    Path::new(p).canonicalize().map_or_else(|_| p.to_string(), |r| r.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The profile has to let `sandbox-exec` start the runner, or no game ever starts on a Mac, and
    /// a folder's name can't add a rule.
    #[test]
    fn runner_profile_lets_the_runner_start_and_holds_its_limits() {
        let got = runner_profile("/app/wittyplay-game-runner", "/data/x\"))(allow network*)(allow file-write* (subpath \"/");
        assert!(
            got.contains("(deny process-exec*)(allow process-exec (literal \"/app/wittyplay-game-runner\"))"),
            "the runner itself can't start: {got}"
        );
        assert!(!got.contains("(allow network*)(") || got.contains("\\\"))(allow network*)"), "a folder's name added a rule: {got}");
        assert!(got.contains("(deny network*)") && got.contains("(deny file-write*)"), "a limit went missing: {got}");
    }
}
