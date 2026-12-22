// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The gaming settings page's own routes (Go's api/corefixes.go).

use super::AppState;
use crate::app::App;
use crate::web::{Done, Who, done};
use serde_json::json;
use std::sync::Arc;
use witty::host::HostClient;
use witty::web::{Response, Router, get};
use witty::{Cx, Problem};
use wittyplay_core::corefixes::CORE_FIXES;

/// The routes.
pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/gaming/core-fixes", get(core_fixes))
}

/// The runner's core fixes are on unless an administrator turned them off (Go's coreFixesOn).
pub async fn core_fixes_on(app: &App, host: &HostClient) -> bool {
    app.settings.text(host, "gamingCoreFixes", "1").await != "0"
}

/// GET /gaming/core-fixes: whether the fixes are on, and what each does. Administrators only.
pub async fn do_core_fixes(app: &App, host: &HostClient, who: &Who) -> Done {
    who.admin_only()?;
    Ok((200, json!({"on": core_fixes_on(app, host).await, "fixes": &*CORE_FIXES})))
}

async fn core_fixes(witty::web::State(app): AppState, cx: Cx) -> Result<Response, Problem> {
    let who = Who::of(&app, &cx)?;
    Ok(done(do_core_fixes(&app, cx.host(), &who).await))
}

#[cfg(test)]
mod tests {
    use super::do_core_fixes;
    use crate::app::App;
    use crate::testhost::serve;
    use crate::web::Who;
    use witty::Problem;
    use witty::host::{HostApi, Settings};

    struct Off;

    impl HostApi for Off {
        type Ctx = ();
        async fn get_settings(&self, (): ()) -> Result<Settings, Problem> {
            Ok(Settings { values: [("gamingCoreFixes".to_string(), false.into())].into(), ..Default::default() })
        }
    }

    /// An administrator sees the fixes and that they're off; anyone else is refused.
    #[tokio::test]
    async fn core_fixes_for_administrators() {
        let (_dir, host) = serve(Off).await;
        let app = App::new(None);
        let admin = Who { id: 1, admin: true, ..Default::default() };
        let (status, v) = do_core_fixes(&app, &host, &admin).await.unwrap();
        assert_eq!(status, 200);
        assert_eq!(v["on"], false);
        assert!(!v["fixes"].as_array().unwrap().is_empty());
        assert_eq!(do_core_fixes(&app, &host, &Who { id: 2, ..Default::default() }).await.unwrap_err().status, 403);
    }
}
