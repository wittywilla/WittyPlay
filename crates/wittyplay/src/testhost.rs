// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A host for tests. A test writes a small type that answers only the Host API calls it needs
//! (`impl HostApi for Mine { type Ctx = (); ... }`; every other call answers that nothing does),
//! and [`serve`] puts it on a local socket and gives back a real [`HostClient`] for it, so the
//! module's calls go over the same wire, in the same shape, as they do to a real server.

use std::sync::Arc;
use witty::host::{HostApi, HostClient};
use witty::rt::{Caller, Http};

/// A host answering with `api`, and a client of it. Keep the folder for as long as the client is
/// used: the socket is in it.
pub async fn serve<A: HostApi<Ctx = ()>>(api: A) -> (tempfile::TempDir, HostClient) {
    let dir = tempfile::Builder::new().prefix("wp").tempdir().unwrap();
    let at = witty::socket::address(dir.path(), "host");
    let listener = witty::socket::Listener::bind(&at).unwrap();
    let router = witty::host::router(Arc::new(api), |_, _| Ok(()));
    tokio::spawn(async move { axum::serve(listener, router).await });
    let client = HostClient(Caller::new(Http::new(&at), witty::web::HeaderMap::new()));
    (dir, client)
}

/// A host that offers nothing yet: every call answers 501, as a server without the callbacks does.
pub struct Bare;

impl HostApi for Bare {
    type Ctx = ();
}

/// Whether a test that sets something of the whole process's (the order of regions) has the process to itself. Where other
/// tests run beside it, it is run again in a process of its own, whose result is this one's, and the answer is no.
pub fn alone() -> bool {
    const ALONE: &str = "WITTYPLAY_TEST_ALONE";
    let thread = std::thread::current();
    // One test at a time runs on the main thread.
    let name = thread.name().unwrap_or("main");
    if name == "main" || std::env::var_os(ALONE).is_some() {
        return true;
    }
    let mut again = std::process::Command::new(std::env::current_exe().unwrap());
    let done = again.args([name, "--exact", "--nocapture"]).env(ALONE, "1").output().unwrap();
    let said = String::from_utf8_lossy(&done.stdout);
    assert!(done.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&done.stderr));
    false
}

/// People 1 to 99 of the server have those numbers here too, so a test can name them either way.
pub fn seed_people(db: &wittyplay_store::Db) {
    let sql = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 99)
               INSERT OR IGNORE INTO wittyplay_people(id, person) SELECT i, CAST(i AS TEXT) FROM n";
    db.lock().execute(sql, []).unwrap();
}

#[cfg(test)]
mod tests {
    use super::serve;
    use witty::Problem;
    use witty::host::{HostApi, HostInfo};

    struct Hello;

    impl HostApi for Hello {
        type Ctx = ();
        async fn hello(&self, (): ()) -> Result<HostInfo, Problem> {
            Ok(serde_json::from_value(serde_json::json!({})).unwrap_or_else(|_| HostInfo::default()))
        }
    }

    /// A call the fake answers comes back; one it doesn't answer says so.
    #[tokio::test]
    async fn answers_what_it_is_given() {
        let (_dir, host) = serve(Hello).await;
        assert!(host.hello().await.is_ok());
        let e = host.list_libraries().await.unwrap_err();
        assert_eq!(e.status, 501, "{e:?}");
    }
}
