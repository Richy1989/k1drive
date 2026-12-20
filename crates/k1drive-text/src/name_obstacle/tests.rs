use k1drive_cloud::CloudService;
use k1drive_dbus::NameObstacle;

use super::text;

#[test]
fn an_item_of_the_accounts_own_files_is_to_be_renamed_in_the_cloud() {
    let code = NameObstacle::OwnItem { reason: "onenote".to_owned() }.to_string();
    assert_eq!(
        text(&code, CloudService::OneDrive),
        "OneDrive has an item of this name, not shown under it in the folder. A OneNote notebook, shown here as a file: its name and .onenote.html. Rename it in OneDrive to use the name."
    );
}

#[test]
fn the_owners_item_in_a_shared_folder_says_what_renaming_it_would_do() {
    let code = NameObstacle::OwnersItem { reason: "unsupported".to_owned() }.to_string();
    assert_eq!(
        text(&code, CloudService::OneDrive),
        "The owner has an item of this name, not shown under it in the folder. It is neither a file nor a folder K1Drive can show. Renaming it in OneDrive renames it for everyone."
    );
    assert_eq!(
        text("in-shared-folder: onenote", CloudService::OneDrive),
        "The owner has an item of this name, not shown under it in the folder. A OneNote notebook, shown here as a file: its name and .onenote.html. Renaming it in OneDrive renames it for everyone."
    );
}
