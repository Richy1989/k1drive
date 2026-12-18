use k1drive_cloud::CloudService;

use super::{access_text, item_text, state_text};
use crate::Client;

/// Every state that keeps a folder from syncing has a whole sentence for each client and
/// service; `syncing` has none, and neither has a state this build does not know.
#[test]
fn every_state_but_syncing_has_a_sentence_for_each_client() {
    for service in CloudService::ALL {
        for client in [Client::Desktop, Client::CommandLine] {
            for state in ["unreachable", "not-granted", "changes-not-listed"] {
                let sentence = state_text(state, client, service).unwrap_or_else(|| panic!("{state}"));
                assert!(sentence.starts_with(char::is_uppercase) && sentence.ends_with('.') && !sentence.contains(['{', '}']), "{sentence}");
            }
            assert_eq!((state_text("syncing", client, service), state_text("later", client, service)), (None, None));
        }
    }
    assert!(state_text("not-granted", Client::CommandLine, CloudService::OneDrive).unwrap().contains("`account consent`"));
    assert!(state_text("changes-not-listed", Client::Desktop, CloudService::OneDrive).unwrap().starts_with("The owner's OneDrive"));
}

#[test]
fn the_access_and_the_line_of_an_item_say_whose_folder_and_what_may_be_done() {
    assert_eq!((access_text("write"), access_text("read"), access_text("unknown")), (Some("Can edit"), Some("Can view"), None));
    assert_eq!(item_text("Ann", "read"), "In a folder Ann shared with you to view only: nothing in it can be changed.");
    assert_eq!(item_text("Ann", "write"), "In a folder Ann shared with you: you can edit it.");
    assert_eq!(item_text("", "unknown"), "In a folder shared with you.");
}
