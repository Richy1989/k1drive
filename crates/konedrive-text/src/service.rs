//! The KOneDrive service itself, in words: that it is not running, the entry of Dolphin's menu
//! that starts it, and how a start failed. The window says the same, on its page and in the
//! tray, but its button is its own ("Start Service", `ui/status.slint`).
//!
//! No daemon can say it is not running, so these are no codes: the window and the Dolphin
//! plugin say them by themselves, from what the bus and systemd answer.

/// Nobody owns the daemon's name on the bus: the window's headline and the tray's tooltip, and
/// the disabled line of Dolphin's menu. A label, with no full stop.
pub const NOT_RUNNING: &str = "The KOneDrive service is not running";

/// The entry of Dolphin's menu that starts the service.
pub const START: &str = "Start KOneDrive Service";

/// systemd refused to start the service; `{detail}` is what it said.
pub const NOT_STARTED: &str = "The service could not be started: {detail}";

/// systemd started the service and the start then failed; `{detail}` is the job's result
/// (`failed`, `timeout`…).
pub const STOPPED_AS_IT_STARTED: &str = "The service stopped as it started ({detail}).";
