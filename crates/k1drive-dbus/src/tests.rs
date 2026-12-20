use super::*;

#[test]
fn an_account_path_is_one_element_below_the_manager() {
    assert_eq!(account_path("3f9a1c0e5b7d").unwrap().as_str(), "/io/github/kartas39/K1Drive/Accounts/3f9a1c0e5b7d");
    for bad in ["", "a/b", "a-b", "..", "é"] {
        assert_eq!(account_path(bad), None, "{bad:?}");
    }
}

/// Only the bus's answer for a property that is not there says the daemon has none; an
/// object that is gone, or a failed call, does not.
#[test]
fn a_property_the_daemon_does_not_have_is_told_from_other_failures() {
    let read = |error: zbus::fdo::Error| zbus::Error::FDO(Box::new(error));
    assert!(is_unknown_property(&read(zbus::fdo::Error::UnknownProperty("Writable".to_owned()))));
    assert!(!is_unknown_property(&read(zbus::fdo::Error::UnknownObject("no such account".to_owned()))));
    assert!(!is_unknown_property(&read(zbus::fdo::Error::Failed("no".to_owned()))));
    assert!(!is_unknown_property(&zbus::Error::InvalidReply));
}

/// An answer is read alike under a name of the bus's own and under one of the daemon's: its
/// name, and its message alone, or for a person its name where it has no message.
#[test]
fn a_failed_call_says_its_name_and_its_message() {
    let call = zbus::Message::method_call(ACCOUNTS_PATH, "Ping").build(&()).unwrap();
    for name in ["org.freedesktop.DBus.Error.InvalidArgs", "io.github.kartas39.K1Drive.Error.NoRoot"] {
        let said = zbus::Error::from(zbus::Message::error(&call.header(), name).build(&("A name is needed.",)).unwrap());
        assert_eq!(error_name(&said).as_deref(), Some(name), "{said:?}");
        assert_eq!((error_message(&said), error_text(&said).as_str()), (Some("A name is needed."), "A name is needed."), "{said:?}");
        let silent = zbus::Error::from(zbus::Message::error(&call.header(), name).build(&()).unwrap());
        assert_eq!((error_message(&silent), error_text(&silent).as_str()), (None, name), "{silent:?}");
    }
    let no_answer = zbus::Error::InvalidReply;
    assert_eq!((error_name(&no_answer), error_message(&no_answer)), (None, None));
    assert_eq!(error_text(&no_answer), no_answer.to_string());
}
