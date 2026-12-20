//! Maps of properties written in tests.

use super::Properties;
use zbus::{OwnedVariant, Variant};

/// A map of `(name, value)` pairs.
pub fn of<'a>(pairs: impl IntoIterator<Item = (&'a str, Variant<'a>)>) -> Properties {
    pairs
        .into_iter()
        .map(|(name, value)| (name.to_owned(), OwnedVariant::try_from(value).expect("a value without file descriptors")))
        .collect()
}
