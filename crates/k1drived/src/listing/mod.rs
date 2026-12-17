//! The listing of the cloud into the rows: a cycle of the delta listing ([`listing_cycle`]),
//! the poller that runs it on its schedule ([`listing_poller`]) with the push channel
//! beside it ([`live`]), and whether a listed item has a place in the folder
//! ([`folder_placement`]).

pub(crate) mod folder_placement;
pub(crate) mod listing_cycle;
pub(crate) mod listing_poller;
pub(crate) mod live;
