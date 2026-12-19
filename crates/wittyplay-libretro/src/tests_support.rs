//! Helpers the tests share. They all use the one global core, so each takes the same lock.

use crate::core::{CUR, Core, Inner, Paths};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard};
use wittyplay_engine::Handlers;

static LOCK: Mutex<()> = Mutex::new(());

/// Holds the lock the global core and the process-wide switches (such as NV12) need, for a test
/// that doesn't make a core.
pub(crate) fn exclusive() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A state with no core behind it, with the server's options as given.
pub(crate) fn bare_inner(options: &[(&str, &str)]) -> Inner {
    inner_with(options, Handlers::default())
}

/// As [`bare_inner`], with handlers.
pub(crate) fn inner_with(options: &[(&str, &str)], h: Handlers) -> Inner {
    let opts: BTreeMap<String, String> = options.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect();
    Inner::new("core", Paths { system: "sys".into(), save: "save".into(), assets: String::new() }, opts, h)
}

/// A core with no library, that the callbacks serve for as long as this lives; only one exists at a
/// time.
pub(crate) struct TestCore {
    pub core: Core,
    _guard: MutexGuard<'static, ()>,
}

impl std::ops::Deref for TestCore {
    type Target = Core;
    fn deref(&self) -> &Core {
        &self.core
    }
}
impl std::ops::DerefMut for TestCore {
    fn deref_mut(&mut self) -> &mut Core {
        &mut self.core
    }
}

/// The state, for a test to read or change what a core would have.
impl TestCore {
    pub(crate) fn inner(&self) -> &mut Inner {
        self.core.st_ref()
    }
}

/// Makes `inner` the core the callbacks serve.
pub(crate) fn test_core(inner: Inner) -> TestCore {
    let guard = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let p = Box::into_raw(Box::new(inner));
    CUR.store(p, Ordering::Release);
    TestCore { core: Core { p }, _guard: guard }
}

/// A test core with the Go tests' options and paths.
pub(crate) fn new_test_core(h: Handlers) -> TestCore {
    test_core(inner_with(&[("opt_b", "two")], h))
}

/// Calls the environment callback as a core does.
pub(crate) fn env(cmd: u32, data: *mut c_void) -> bool {
    crate::core::on_environment(cmd, data)
}

/// A C string that lives as long as the test run.
pub(crate) fn cstr(s: &str) -> *const std::ffi::c_char {
    crate::options::leak_c(s)
}
