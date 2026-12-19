use super::*;

#[test]
fn an_address_is_read_as_a_person_types_it() {
    for (typed, read) in [
        ("cloud.example.org", "https://cloud.example.org/"),
        (" https://cloud.example.org/ ", "https://cloud.example.org/"),
        ("https://example.org/nextcloud", "https://example.org/nextcloud/"),
        ("https://example.org/nextcloud/index.php/apps/files?dir=/a#b", "https://example.org/nextcloud/"),
        ("https://example.org:8443", "https://example.org:8443/"),
        ("http://127.0.0.1:8080", "http://127.0.0.1:8080/"),
        ("http://localhost", "http://localhost/"),
    ] {
        assert_eq!(ServerAddress::parse(typed).unwrap().as_url().as_str(), read, "{typed}");
    }
    let address = ServerAddress::parse("https://example.org:8443/nextcloud").unwrap();
    assert_eq!(address.name(), "example.org:8443/nextcloud");
    assert_eq!(address.under(["a b", "50%?#"]).as_str(), "https://example.org:8443/nextcloud/a%20b/50%25%3F%23");
}

#[test]
fn an_address_a_password_must_not_go_to_is_refused() {
    for (typed, refusal) in [
        ("http://cloud.example.org", AddressRefusal::NotEncrypted),
        ("http://192.168.0.5", AddressRefusal::NotEncrypted),
        ("http://localhost.example.org", AddressRefusal::NotEncrypted),
        ("https://me:secret@cloud.example.org", AddressRefusal::HoldsLogin),
        ("ftp://cloud.example.org", AddressRefusal::NotAnAddress),
        ("", AddressRefusal::NotAnAddress),
    ] {
        assert_eq!(ServerAddress::parse(typed), Err(refusal), "{typed}");
    }
}
