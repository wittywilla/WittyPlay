// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The administrator's settings (`settings.json`). The server keeps them; the module reads them
//! once and keeps them until the server says they changed (`settings.changed`). Go kept them in its
//! own config table; the rules for reading one as text are Go's `configText`.

use crate::web::Fail;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use witty::host::HostClient;

/// The settings as last read from the server.
#[derive(Default)]
pub struct Settings(Mutex<Option<Arc<BTreeMap<String, Value>>>>);

impl Settings {
    /// Every setting the administrator set, with the defaults filled in by the server.
    pub async fn values(&self, host: &HostClient) -> Result<Arc<BTreeMap<String, Value>>, Fail> {
        if let Some(v) = &*self.0.lock().unwrap_or_else(PoisonError::into_inner) {
            return Ok(v.clone());
        }
        let got = Arc::new(host.get_settings().await?.values);
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(got.clone());
        Ok(got)
    }

    /// Forgets what was read: the server said the settings changed.
    pub fn forget(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// One setting as text, or `def` when it isn't set or can't be read (Go's configText): a string
    /// as it is, true and false as "1" and "0", a number as it's written.
    pub async fn text(&self, host: &HostClient, key: &str, def: &str) -> String {
        match self.values(host).await {
            Ok(v) => as_text(v.get(key)).unwrap_or_else(|| def.to_string()),
            Err(_) => def.to_string(),
        }
    }
}

/// A setting's value as text: a list is its members with commas between, and a value of any other shape is None.
pub fn as_text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(if *b { "1" } else { "0" }.to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Array(list) => list.iter().map(Value::as_str).collect::<Option<Vec<_>>>().map(|l| l.join(",")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Settings, as_text};
    use crate::testhost::serve;
    use serde_json::{Value, json};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use witty::Problem;
    use witty::host::HostApi;

    #[test]
    fn values_read_as_go_did() {
        assert_eq!(as_text(Some(&json!("x"))).as_deref(), Some("x"));
        assert_eq!(as_text(Some(&json!(true))).as_deref(), Some("1"));
        assert_eq!(as_text(Some(&json!(false))).as_deref(), Some("0"));
        assert_eq!(as_text(Some(&json!(12.5))).as_deref(), Some("12.5"));
        assert_eq!(as_text(Some(&json!(["japan", "usa"]))).as_deref(), Some("japan,usa"));
        assert_eq!(as_text(Some(&json!(null))), None);
        assert_eq!(as_text(None), None);
    }

    struct Host(AtomicUsize);

    impl HostApi for Host {
        type Ctx = ();
        async fn get_settings(&self, (): ()) -> Result<witty::host::Settings, Problem> {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            Ok(witty::host::Settings { values: [("gamingCoreFixes".to_string(), Value::Bool(n == 0))].into(), ..Default::default() })
        }
    }

    /// The server is asked once; after it says the settings changed, it's asked again.
    #[tokio::test]
    async fn read_once_until_changed() {
        let (_dir, host) = serve(Host(AtomicUsize::new(0))).await;
        let s = Settings::default();
        assert_eq!(s.text(&host, "gamingCoreFixes", "1").await, "1");
        assert_eq!(s.text(&host, "gamingCoreFixes", "1").await, "1", "it was read again");
        assert_eq!(s.text(&host, "missing", "d").await, "d");
        s.forget();
        assert_eq!(s.text(&host, "gamingCoreFixes", "1").await, "0");
    }
}
