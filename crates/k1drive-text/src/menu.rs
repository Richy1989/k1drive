//! Why an entry of Dolphin's menu is disabled, in a tooltip's length: the
//! plugin's alone (`k1drivectl sync menu` prints the answer of
//! `Files.Menu` as it is).
//!
//! "Free up space" is disabled with a code (`free-up-why`, the daemon's
//! `account_folder/file_calls/menu.rs`), which says beforehand what a refusal of the call
//! would say: [`WhyText::refusal`] names it, and its long sentence is in
//! [`crate::files`]. A tooltip has no place to fill.

use k1drive_dbus::Refusal;

/// The words of one code of `free-up-why`.
#[derive(Debug, Clone)]
pub struct WhyText {
    /// The code, as the daemon spells it.
    pub why: &'static str,
    /// What `FreeUp` would be refused under; `None` for a code that is no refusal.
    pub refusal: Option<Refusal>,
    pub tooltip: &'static str,
}

/// Every code of `free-up-why`, in the daemon's order.
pub static FREE_UP_WHY: [WhyText; 1] = [
    WhyText { why: "not-uploaded", refusal: Some(Refusal::NotUploaded), tooltip: "Not uploaded yet: freeing it up would lose the changes made here." },
];

/// "Open in …" is disabled: the item has no page in `{service}` yet.
pub const NOT_IN_SERVICE: &str = "Not in {service} yet.";

/// The entry of the menu that opens the item's page; `{service}` is the name of its account's
/// service.
pub const OPEN_ONLINE: &str = "Open in {service}";

/// The tooltip of a code; `None` for one this build does not know.
pub fn free_up_why(why: &str) -> Option<&'static str> {
    FREE_UP_WHY.iter().find(|entry| entry.why == why).map(|entry| entry.tooltip)
}

#[cfg(test)]
mod tests;
