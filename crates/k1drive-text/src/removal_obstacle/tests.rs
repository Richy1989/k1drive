use k1drive_cloud::CloudService;
use k1drive_dbus::RemovalObstacle;

use super::text;

#[test]
fn a_directory_of_the_accounts_own_files_is_to_be_removed_in_the_cloud() {
    let code = RemovalObstacle::ItemsNotShown.to_string();
    assert_eq!(text(&code, CloudService::OneDrive), "It holds items that can't be shown in the folder. Remove it in OneDrive.");
    assert_eq!(text(&code, CloudService::GoogleDrive), "It holds items that can't be shown in the folder. Remove it in Google Drive.");
}

#[test]
fn a_directory_of_a_shared_folder_that_holds_the_owners_items_says_what_deleting_it_would_do() {
    let code = RemovalObstacle::OwnersItemsNotShown.to_string();
    assert_eq!(text(&code, CloudService::OneDrive), "It holds the owner's items that can't be shown in the folder. Deleting it in OneDrive deletes them for everyone.");
}

#[test]
fn a_directory_that_holds_a_folder_shown_at_its_own_shortcut_names_the_shortcut() {
    let code = RemovalObstacle::ShownAtShortcut { shortcut: "/home/u/OneDrive/Inner".to_owned() }.to_string();
    assert_eq!(
        text(&code, CloudService::OneDrive),
        "It holds a folder that is shown at its own shortcut, /home/u/OneDrive/Inner. Deleting it in OneDrive deletes that folder for everyone."
    );
}
