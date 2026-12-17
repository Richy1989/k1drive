//! The C++ the Dolphin plugin is built with, written from the catalogue:
//! every sentence a literal inside `i18nc`, so `xgettext` finds it, with
//! `%1`, `%2` for its places.
//!
//! The files are kept in git ([`files`] says where), and the C++ build does
//! not run cargo. The crate's `generated` test writes them again and fails
//! when one in git differs; run with `K1DRIVE_UPDATE_GENERATED=1` it
//! rewrites them instead.

use crate::pieces;

mod plugin;

/// A generated file.
pub struct Generated {
    /// Where it is kept, from the top of the repository.
    pub path: &'static str,
    pub content: String,
}

/// Every generated file, as the catalogue has it now.
pub fn files() -> Vec<Generated> {
    vec![
        Generated { path: "dolphin/src/generated/refusaltexts.h", content: plugin::header() },
        Generated { path: "dolphin/src/generated/refusaltexts.cpp", content: plugin::source() },
    ]
}

/// The first lines of a generated file; `sources` is where its sentences are written.
fn banner(sources: &str) -> String {
    format!(
        "// Generated from the catalogue in crates/k1drive-text ({sources}) by src/cpp.rs.\n\
         // Do not edit: change the catalogue, then run `K1DRIVE_UPDATE_GENERATED=1 cargo test -p k1drive-text`.\n"
    )
}

/// A C++ string literal.
fn literal(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A sentence as KDE's `i18n` takes it: `%1`, `%2` for its places, in the
/// order they are first named, and the names in that order. A `%` of the
/// sentence itself would be read as a place, so there is none.
fn numbered(sentence: &str) -> (String, Vec<&str>) {
    assert!(!sentence.contains('%'), "a % in a sentence is a place to i18n: {sentence}");
    let mut names: Vec<&str> = Vec::new();
    let mut out = String::new();
    for piece in pieces(sentence) {
        match piece {
            Ok(text) => out.push_str(text),
            Err(name) => {
                let at = names.iter().position(|known| *known == name).unwrap_or_else(|| {
                    names.push(name);
                    names.len() - 1
                });
                out.push_str(&format!("%{}", at + 1));
            }
        }
    }
    (out, names)
}

/// `i18nc("context", "…", a, b)`: the sentence with the C++ expression of each place.
fn i18nc(context: &str, sentence: &str, expression: &dyn Fn(&str) -> &'static str) -> String {
    let (text, names) = numbered(sentence);
    let mut call = format!("i18nc({}, {}", literal(context), literal(&text));
    for name in names {
        call.push_str(", ");
        call.push_str(expression(name));
    }
    call.push(')');
    call
}
