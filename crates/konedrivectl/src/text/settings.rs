//! `settings`: what every account does on a metered connection and on battery, and the proxy it
//! connects through.

/// `settings on-metered`'s answer.
pub fn on_metered_text(pause: bool) -> &'static str {
    if pause {
        "On a metered connection: pause."
    } else {
        "On a metered connection: sync as usual."
    }
}

/// `settings on-battery`'s answer, for `sync`, `power-saver` or `pause`.
pub fn on_battery_text(choice: &str) -> String {
    match choice {
        "sync" => "On battery: sync as usual.".to_owned(),
        "power-saver" => "On battery: pause in power-saver mode.".to_owned(),
        "pause" => "On battery: pause.".to_owned(),
        other => format!("On battery: {other}."),
    }
}

/// `settings proxy`'s answer, for `Accounts.Proxy` (`system`, `none` or `manual`) and the
/// manual proxy `Accounts.ProxyAddress` and `ProxyUserName` keep (empty for none): the proxy
/// gone through, and the manual proxy kept for later when it is not.
pub fn proxy_text(proxy: &str, address: &str, user: &str) -> String {
    let manual = if user.is_empty() { address.to_owned() } else { format!("{address}, as {user}") };
    let shown = match proxy {
        "system" => "Proxy: the system's settings.".to_owned(),
        "none" => "Proxy: none.".to_owned(),
        "manual" => format!("Proxy: {manual}"),
        other => format!("Proxy: {other}."),
    };
    match proxy {
        "manual" => shown,
        _ if address.is_empty() => shown,
        _ => format!("{shown}\nManual proxy, kept for later: {manual}"),
    }
}
