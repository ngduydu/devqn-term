//! Messages are written in English and looked up in the table of `src/locales/<language>.json`.
//! A missing entry falls back to English.
use std::{
    collections::HashMap,
    fmt::Display,
    sync::{LazyLock, RwLock},
};

/// The interface owns the translations and hands over the table of the chosen language.
static TABLE: LazyLock<RwLock<HashMap<String, String>>> = LazyLock::new(Default::default);

pub fn set(table: HashMap<String, String>) {
    *TABLE.write().unwrap() = table;
}

/// Translates `text` and fills in `{0}`, `{1}`...
pub fn translate(text: &str, args: &[&dyn Display]) -> String {
    let table = TABLE.read().unwrap();
    let found = table.get(text).map_or(text, String::as_str);
    let mut out = String::with_capacity(found.len());
    let mut rest = found;
    // One pass, so braces inside an argument are never expanded
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find('}');
        match end.and_then(|e| rest[1..e].parse::<usize>().ok()).and_then(|n| args.get(n)) {
            Some(a) => {
                out.push_str(&a.to_string());
                rest = &rest[end.unwrap() + 1..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// `t!("Cannot open {0}", path)`
#[macro_export]
macro_rules! t { ($text:literal $(, $arg:expr)* $(,)?) => {{ let text: String = $crate::i18n::translate($text, &[$(&$arg as &dyn std::fmt::Display),*]); text }}; }

#[test]
fn fills_arguments_once() {
    assert_eq!(translate("{1} and {0} {x}", &[&"{1}", &2]), "2 and {1} {x}");
}
