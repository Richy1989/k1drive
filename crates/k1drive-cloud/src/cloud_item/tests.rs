use super::*;

/// A hexadecimal personal drive's id is one `DriveId` however its letters' case is spelled:
/// in a comparison, as a key, as text, and against a text spelled another way. Nothing but
/// the case of ASCII letters is changed, and the leading zero a 16-digit id lost given back: a
/// spelling of any other length is another id.
#[test]
fn a_drive_id_is_the_same_in_either_letter_case() {
    let (upper, lower) = (DriveId::new("AbC9D1E2").unwrap(), DriveId::new("abc9d1e2").unwrap());
    assert_eq!(upper, lower);
    assert_eq!(upper.as_str(), "abc9d1e2");
    assert_eq!(upper.as_str(), lower.clone().into_string());
    assert_eq!(std::collections::HashSet::from([upper.clone(), lower.clone()]).len(), 1);
    assert!(upper == "ABC9D1E2" && upper == *"abc9d1e2" && upper == "AbC9D1E2".to_owned());
    assert!(upper != "abc9d1e3");
    assert_ne!(DriveId::new("0abc9d1e2"), DriveId::new("abc9d1e2"), "a leading zero is not taken off");
    assert_eq!(DriveId::new(""), None);
}

/// Graph names a personal drive whose id begins with a zero now and then without it, in a
/// shared folder's `driveId`: both spellings are one drive, in a comparison and against text.
#[test]
fn a_personal_drive_id_that_lost_its_leading_zero_is_the_same_drive() {
    let (whole, dropped) = (DriveId::new("024470056F5C3E43").unwrap(), DriveId::new("24470056f5c3e43").unwrap());
    assert_eq!(whole, dropped);
    assert_eq!(dropped.as_str(), "024470056f5c3e43");
    assert!(whole == "24470056F5C3E43" && whole == "024470056f5c3e43");
    assert!(whole != "24470056f5c3e44" && whole != "4470056f5c3e43");
    assert_ne!(DriveId::new("b!24470056f5c3e4"), DriveId::new("b!024470056f5c3e4"), "an opaque id is as it is spelled");
}

/// Business drive ids are opaque: lowercasing their base64 changes the identity.
#[test]
fn opaque_drive_ids_keep_their_case_in_storage_and_comparisons() {
    let text = "b!AbC9D1E2_Gh-Jk";
    let id = DriveId::new(text).unwrap();
    let other = DriveId::new(text.to_ascii_lowercase()).unwrap();
    assert_eq!(id.as_str(), text);
    assert!(id == text && id != other.as_str());
    assert_ne!(id, other);
    assert_eq!(std::collections::HashSet::from([id.clone(), other]).len(), 2);
    assert_eq!(id.clone().into_string(), text);
}
