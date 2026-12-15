use super::*;

/// A hexadecimal personal drive's id is one `DriveId` however its letters' case is spelled:
/// in a comparison, as a key, as text, and against a text spelled another way. Nothing but
/// the case of ASCII letters is changed: a spelling of another length is another id.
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
