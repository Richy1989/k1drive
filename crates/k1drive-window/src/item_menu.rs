//! The context menu of an item on the Space page ([`ItemMenu`]): the item it was asked for, and
//! what the service offers for it ([`MenuOffers`], from `Files.Menu`, which Dolphin's menu
//! follows too).
//!
//! Slint shows a menu with the entries it has at that moment and changes none of them after, so
//! the menu is shown once the offers are there. Its entries act on the item it was asked for,
//! whatever was read or picked since.

use std::collections::HashMap;

use zbus::zvariant::OwnedValue;

/// Always Keep on This Device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlwaysKeep {
    #[default]
    Hidden,
    /// No pin holds for the item: the entry pins it.
    Off,
    /// A pin holds for it: the entry is checked, and takes the pin off.
    On,
}

/// Free Up Space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FreeUpOffer {
    #[default]
    Hidden,
    Enabled,
    /// Shown, and would be refused: a change of the item is not uploaded yet.
    Disabled,
}

/// What the service offers for an item. Nothing by default: the menu then has only what the
/// window does itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MenuOffers {
    pub always_keep: AlwaysKeep,
    pub free_up: FreeUpOffer,
}

impl MenuOffers {
    /// What `Files.Menu` answered. A value the window does not know hides the entry.
    pub fn of(answer: &HashMap<String, OwnedValue>) -> Self {
        let word = |key: &str| answer.get(key).and_then(|value| value.downcast_ref::<&str>().ok()).unwrap_or_default();
        Self {
            always_keep: match word("always-keep") {
                "on" => AlwaysKeep::On,
                "off" => AlwaysKeep::Off,
                _ => AlwaysKeep::Hidden,
            },
            free_up: match word("free-up") {
                "enabled" => FreeUpOffer::Enabled,
                "disabled" => FreeUpOffer::Disabled,
                _ => FreeUpOffer::Hidden,
            },
        }
    }

    /// For the account's folder itself, of which `Files.Menu` says nothing: it cannot be pinned,
    /// and Free Up Space is Status's, for what is on this device.
    pub fn of_whole_folder(device_bytes: u64) -> Self {
        Self { always_keep: AlwaysKeep::Hidden, free_up: if device_bytes > 0 { FreeUpOffer::Enabled } else { FreeUpOffer::Disabled } }
    }
}

/// An entry of the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemMenuEntry {
    AlwaysKeep,
    FreeUp,
    ShowInFileManager,
}

/// The menu asked for last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemMenu {
    /// Counts the menus the page asked for: the answer to another one is dropped.
    pub number: u64,
    /// The item, by its path.
    pub path: String,
    pub is_directory: bool,
    /// It is the account's folder itself.
    pub is_whole_folder: bool,
    /// None until the service answered; the menu is shown then.
    pub offers: Option<MenuOffers>,
}

#[cfg(test)]
mod tests;
