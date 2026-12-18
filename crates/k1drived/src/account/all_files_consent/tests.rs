use k1drive_onedrive::sign_in::{ACCESS_SCOPES as MICROSOFT, ALL_FILES_READ_WRITE_SCOPES, ALL_FILES_SCOPES, READ_WRITE_SCOPES, SCOPES};

use super::*;

#[test]
fn the_consent_stands_by_the_service_the_kind_the_mode_and_the_grant() {
    let organization = Some(AccountKind::Organization);
    let google = &k1drive_google_drive::sign_in::ACCESS_SCOPES;
    let cases = [
        // A service whose scopes reach every file: whatever else.
        (google, organization, Mode::ReadWrite, "", AllFilesConsent::NotNeeded),
        (google, None, Mode::ReadOnly, "", AllFilesConsent::NotNeeded),
        // A personal Microsoft account needs none.
        (&MICROSOFT, Some(AccountKind::Personal), Mode::ReadOnly, SCOPES, AllFilesConsent::NotNeeded),
        // A kind not read yet.
        (&MICROSOFT, None, Mode::ReadOnly, ALL_FILES_SCOPES, AllFilesConsent::NotKnown),
        // An organization's account, by its mode and grant.
        (&MICROSOFT, organization, Mode::ReadOnly, SCOPES, AllFilesConsent::NotGiven),
        (&MICROSOFT, organization, Mode::ReadOnly, ALL_FILES_SCOPES, AllFilesConsent::Given),
        // Not a wider permission than the mode's: a refresh asks for the mode's own.
        (&MICROSOFT, organization, Mode::ReadOnly, ALL_FILES_READ_WRITE_SCOPES, AllFilesConsent::NotGiven),
        (&MICROSOFT, organization, Mode::ReadWrite, READ_WRITE_SCOPES, AllFilesConsent::NotGiven),
        (&MICROSOFT, organization, Mode::ReadWrite, "Files.Read.All Files.ReadWrite User.Read offline_access", AllFilesConsent::NotGiven),
        (&MICROSOFT, organization, Mode::ReadWrite, ALL_FILES_READ_WRITE_SCOPES, AllFilesConsent::Given),
        (&MICROSOFT, organization, Mode::ReadWrite, "", AllFilesConsent::NotGiven),
    ];
    for (scopes, kind, mode, granted, consent) in cases {
        assert_eq!(decide_all_files_consent(scopes, kind, mode, granted), consent, "{kind:?} {mode:?} {granted:?}");
    }
    let words = [AllFilesConsent::NotNeeded, AllFilesConsent::NotGiven, AllFilesConsent::Given, AllFilesConsent::NotKnown].map(AllFilesConsent::as_str);
    assert_eq!(words, ["not-needed", "not-given", "given", ""]);
}
