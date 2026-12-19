use super::Registry;
use crate::account_folder::testing::wiring;

#[tokio::test]
async fn an_account_is_told_whether_the_network_is_gone_when_it_is_added_and_when_it_changes() {
    let (registry, account) = (Registry::new(), wiring().build());
    let is_said_gone = || account.report().network.is_said_gone();
    registry.set_network_gone(true);
    assert!(!is_said_gone(), "not one of the registry's yet");
    registry.add(&account);
    assert!(is_said_gone(), "told what holds when it is added");
    registry.set_network_gone(false);
    assert!(!is_said_gone());
    registry.set_network_gone(true);
    assert!(is_said_gone());
}
