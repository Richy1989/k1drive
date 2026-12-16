use konedrive_text::CloudService;
use konedrive_dbus::sign_in::{ALREADY_ADDED, CANCELLED, FAILED, SIGNED_IN};

use super::*;

/// A sign-in with a device code says what it is for, the code, the address on a line of its
/// own, and how long the code works, in minutes, or seconds under one.
#[test]
fn a_sign_in_with_a_device_code_prints_the_code_and_its_address() {
    assert_eq!(
        device_code_text("To add the account", "FQK3ZJ9PL", "https://microsoft.com/devicelogin", 900),
        "To add the account, open this address on any device, enter the code FQK3ZJ9PL, and sign in. The code works \
         for 15 minutes:\n\n  https://microsoft.com/devicelogin\n\n"
    );
    let works_for = |seconds| {
        let text = device_code_text("To sign Personal in", "C", "https://a", seconds);
        text.split("works for ").nth(1).unwrap().split(':').next().unwrap().to_owned()
    };
    assert_eq!(works_for(119), "1 minute");
    assert_eq!(works_for(60), "1 minute");
    assert_eq!(works_for(59), "59 seconds");
    assert_eq!(works_for(1), "1 second");
}

/// Each way `account add` ends, a sign-in with a device code's included: what the daemon says
/// of an expired code or a declined sign-in is the reason nothing was added.
#[test]
fn each_end_of_account_add_is_said() {
    assert_eq!(
        added_text(SIGNED_IN, "ann@outlook.com", CloudService::OneDrive),
        Ok("Signed in. The account is called ann@outlook.com (`konedrivectl account rename 'ann@outlook.com' <label>` \
            renames it).\n"
            .to_owned())
    );
    assert_eq!(
        added_text(FAILED, "The code expired before the sign-in was finished.", CloudService::OneDrive),
        Err("the account was not added: The code expired before the sign-in was finished.".to_owned())
    );
    assert_eq!(added_text(FAILED, "The sign-in was declined.", CloudService::OneDrive), Err("the account was not added: The sign-in was declined.".to_owned()));
    assert_eq!(added_text(CANCELLED, "", CloudService::OneDrive), Err("another sign-in replaced this one. Nothing was added".to_owned()));
    assert_eq!(added_text(ALREADY_ADDED, "Home", CloudService::OneDrive), Err("this OneDrive account is already added, as Home. Nothing was added".to_owned()));
}
