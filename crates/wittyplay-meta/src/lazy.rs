//! A pattern compiled the first time it is used.

/// `lazy_re!(NAME, "pattern")` makes a `static NAME` that compiles on first use.
macro_rules! lazy_re {
    ($name:ident, $pat:expr) => {
        static $name: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($pat).expect("pattern"));
    };
}
pub(crate) use lazy_re;
