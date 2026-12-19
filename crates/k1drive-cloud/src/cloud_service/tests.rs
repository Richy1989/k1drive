use serde::de::value::{Error, StrDeserializer};

use super::*;

/// What `config.toml` writes is read back: `k1drived`'s tests of `config` write it.
#[test]
fn each_service_is_written_and_read_in_its_own_word() {
    for service in CloudService::ALL {
        let word = service.as_str();
        assert_eq!(CloudService::from_word(word), Some(service));
        assert_eq!(CloudService::deserialize(StrDeserializer::<Error>::new(word)), Ok(service));
    }
    assert_eq!(CloudService::from_word("dropbox"), None);
    assert_eq!(CloudService::default(), CloudService::OneDrive);
}

#[test]
fn each_service_says_what_its_sign_in_needs() {
    let onedrive = CloudService::OneDrive.sign_in_rule();
    assert_eq!((onedrive.registration, onedrive.client_secret, onedrive.tenant, onedrive.device_code), (Registration::BuiltInOrOwn, Use::NotUsed, Use::Used, Use::Used));
    let google = CloudService::GoogleDrive.sign_in_rule();
    assert_eq!((google.registration, google.client_secret, google.tenant, google.device_code), (Registration::OwnOnly, Use::Used, Use::NotUsed, Use::NotUsed));
    let nextcloud = CloudService::Nextcloud.sign_in_rule();
    assert_eq!((nextcloud.registration, nextcloud.client_secret, nextcloud.tenant, nextcloud.device_code), (Registration::NotUsed, Use::NotUsed, Use::NotUsed, Use::NotUsed));
    assert_eq!(CloudService::ALL.map(CloudService::signs_in_with_password), [false, false, true]);
}
