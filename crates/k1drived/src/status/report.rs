//! What the sync tells the user about itself: the activity log and the
//! conflicts ([`Activity`]), the downloads under way ([`Transfers`]), how each
//! download and upload ended ([`TransferEnds`]), the space the folder takes
//! ([`LocalSpace`]), and the wait the cloud asked for ([`ThrottleWait`]).
//!
//! [`Report`] bundles them, so that everything that downloads, frees up or
//! changes the folder — the account folder's parts, the mount, the folder's
//! listing and the plan's steps — reports into the same places, and
//! `dbus::signals` publishes from there.

use std::sync::Arc;

use crate::conditions::network::NetworkPresence;
use crate::status::activity::Activity;
#[cfg(test)]
use crate::status::snapshot::SyncSnapshot;
use crate::status::snapshot::SyncStateHandle;
use crate::status::space::LocalSpace;
use crate::status::throttle_wait::ThrottleWait;
use crate::status::transfer_ends::TransferEnds;
use crate::status::transfers::Transfers;

/// Everything the sync reports into (see the module's doc comment). Cheap to
/// clone; every clone reports into the same places.
#[derive(Clone)]
pub struct Report {
    pub activity: Arc<Activity>,
    pub transfers: Transfers,
    /// The ends of the downloads of `transfers`, and of the uploads the plan's task runs.
    pub(crate) transfer_ends: TransferEnds,
    pub(crate) space: Arc<LocalSpace>,
    pub(crate) throttle_wait: ThrottleWait,
    /// Whether there is a network to ask the cloud through.
    pub(crate) network: NetworkPresence,
}

impl Report {
    pub fn new(state: SyncStateHandle) -> Self {
        let transfer_ends = TransferEnds::default();
        Self {
            activity: Arc::new(Activity::new(state.clone())),
            transfers: Transfers::new(transfer_ends.clone()),
            transfer_ends,
            throttle_wait: ThrottleWait::new(state.clone()),
            network: NetworkPresence::new(),
            space: Arc::new(LocalSpace::new(state)),
        }
    }

    /// A report that goes nowhere, which no service reads. It records into a log nobody reads and starts no
    /// walker.
    #[cfg(test)]
    pub(crate) fn nowhere() -> Self {
        let state = SyncStateHandle::new(SyncSnapshot::default());
        let transfer_ends = TransferEnds::default();
        Self {
            activity: Arc::new(Activity::new(state.clone())),
            transfers: Transfers::new(transfer_ends.clone()),
            transfer_ends,
            throttle_wait: ThrottleWait::new(state.clone()),
            network: NetworkPresence::new(),
            space: Arc::new(LocalSpace::inert(state)),
        }
    }
}
