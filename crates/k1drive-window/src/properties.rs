//! The properties of one D-Bus interface as `GetAll` and `PropertiesChanged` give them: a map of
//! names to values, and the reads of a typed value out of it.

use std::collections::HashMap;

use zbus::zvariant::OwnedValue;

/// The `a{sv}` of `GetAll`, or of one `PropertiesChanged`.
pub type Properties = HashMap<String, OwnedValue>;

/// Writes the value of `key` into `field` when the map has it and it is of `field`'s type; a value
/// of another type is left out, as the Qt window's reads left it.
pub fn take<T>(properties: &Properties, key: &str, field: &mut T)
where
    T: TryFrom<OwnedValue>,
{
    if let Some(value) = get(properties, key) {
        *field = value;
    }
}

/// The value of `key` when the map has it and it is of type `T`.
pub fn get<T>(properties: &Properties, key: &str) -> Option<T>
where
    T: TryFrom<OwnedValue>,
{
    let value = properties.get(key)?.try_clone().ok()?;
    T::try_from(value).ok()
}

/// Whether the map has `key` at all.
pub fn has(properties: &Properties, key: &str) -> bool {
    properties.contains_key(key)
}

#[cfg(test)]
pub mod testing;

#[cfg(test)]
mod tests;
