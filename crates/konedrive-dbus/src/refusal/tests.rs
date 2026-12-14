use super::*;
use crate::ERROR_PREFIX;

/// Every name is written out here as it goes over the bus, so a name reworded in
/// [`Refusal::known_name`] fails this test: the window's and Dolphin's tables are keyed by
/// these. The match does not compile until a new variant has its line.
#[test]
fn every_refusal_goes_out_under_its_name_and_is_read_back_from_it() {
    let spelled = |refusal: &Refusal| match refusal {
        Refusal::NotEmpty => "org.konedrive.Error.NotEmpty",
        Refusal::ForeignFolder => "org.konedrive.Error.ForeignFolder",
        Refusal::Unsupported => "org.konedrive.Error.Unsupported",
        Refusal::InUse => "org.konedrive.Error.InUse",
        Refusal::NoRoot => "org.konedrive.Error.NoRoot",
        Refusal::NotManaged => "org.konedrive.Error.NotManaged",
        Refusal::NotHydrated => "org.konedrive.Error.NotHydrated",
        Refusal::ModifiedLocally => "org.konedrive.Error.ModifiedLocally",
        Refusal::OutsideRoot => "org.konedrive.Error.OutsideRoot",
        Refusal::AlreadyRegistered => "org.konedrive.Error.AlreadyRegistered",
        Refusal::NotSignedIn => "org.konedrive.Error.NotSignedIn",
        Refusal::NoSource => "org.konedrive.Error.NoSource",
        Refusal::NoConflict => "org.konedrive.Error.NoConflict",
        Refusal::NotAllowed => "org.konedrive.Error.NotAllowed",
        Refusal::Overlaps => "org.konedrive.Error.Overlaps",
        Refusal::NoAccount => "org.konedrive.Error.NoAccount",
        Refusal::NotUploaded => "org.konedrive.Error.NotUploaded",
        Refusal::Unreachable => "org.konedrive.Error.Unreachable",
        Refusal::NotUp => "org.konedrive.Error.NotUp",
        Refusal::Failed => "org.konedrive.Error.Failed",
        Refusal::WritesNotAllowed => "org.konedrive.Error.WritesNotAllowed",
        Refusal::ModeNotGranted => "org.konedrive.Error.ModeNotGranted",
        Refusal::ItemChanged => "org.konedrive.Error.ItemChanged",
        Refusal::Paused => "org.konedrive.Error.Paused",
        Refusal::Throttled => "org.konedrive.Error.Throttled",
        Refusal::InvalidArgs => "org.freedesktop.DBus.Error.InvalidArgs",
        Refusal::BusFailed => "org.freedesktop.DBus.Error.Failed",
        Refusal::UnknownObject => "org.freedesktop.DBus.Error.UnknownObject",
        Refusal::UnknownMethod => "org.freedesktop.DBus.Error.UnknownMethod",
        Refusal::UnknownInterface => "org.freedesktop.DBus.Error.UnknownInterface",
        Refusal::Internal => "org.freedesktop.zbus.Error",
        Refusal::Other(name) => panic!("{name} is in the list of the known"),
    };
    assert_eq!(Refusal::ALL.len(), 31);
    for (at, refusal) in Refusal::ALL.iter().enumerate() {
        let name = spelled(refusal);
        assert_eq!(refusal.name(), name);
        assert_eq!(refusal.known_name(), Some(name));
        assert_eq!(refusal.to_string(), name);
        assert_eq!(&Refusal::parse(name), refusal, "{name}");
        assert!(zbus::names::ErrorName::try_from(name).is_ok(), "{name} is a D-Bus error name");
        assert_eq!(Refusal::ALL.iter().position(|other| other == refusal), Some(at), "{name} is listed once");
    }
    // The daemon's own names are the first twenty-five, and only they are under its prefix.
    for (at, refusal) in Refusal::ALL.iter().enumerate() {
        let ours = refusal.name().strip_prefix(ERROR_PREFIX).is_some_and(|rest| rest.starts_with('.'));
        assert_eq!(ours, at < 25, "{refusal}");
    }
}

/// A name no variant spells is kept as it came, and is none of the known: not one that
/// ends as a known name does, nor one that only begins as one.
#[test]
fn a_name_this_build_does_not_know_is_kept() {
    for name in [
        "org.konedrive.Error.NobodyWroteThisYet",
        "org.freedesktop.DBus.Error.InUse",
        "org.freedesktop.DBus.Error.NoReply",
        "org.konedrive.Error",
        "org.konedrive.Error.NoRoot.Again",
        "org.konedrive.ErrorNoRoot",
        "NoRoot",
        "",
    ] {
        let refusal = Refusal::parse(name);
        assert_eq!(refusal, Refusal::Other(name.to_owned()), "{name}");
        assert_eq!(refusal.name(), name);
        assert_eq!(refusal.known_name(), None);
        assert!(!refusal.is_gone());
    }
}

/// Only a reply that carries a name is a refusal — a failed call's, or the bus's own error a
/// failed read of a property comes back as; the three names for what is not there say an
/// account is gone.
#[test]
fn a_failed_call_is_read_by_its_name() {
    let named = |name: &'static str| {
        let name = zbus::names::OwnedErrorName::try_from(name).unwrap();
        let call = zbus::message::Message::method_call("/org/konedrive/Accounts", "Ping").unwrap().build(&()).unwrap();
        zbus::Error::MethodError(name, Some("the message".to_owned()), call)
    };
    assert_eq!(Refusal::from_error(&named("org.konedrive.Error.NoRoot")), Some(Refusal::NoRoot));
    assert_eq!(Refusal::from_error(&named("org.freedesktop.DBus.Error.Failed")), Some(Refusal::BusFailed));
    assert_eq!(
        Refusal::from_error(&named("org.konedrive.Error.Later")),
        Some(Refusal::Other("org.konedrive.Error.Later".to_owned()))
    );
    assert_eq!(Refusal::from_error(&zbus::Error::InvalidReply), None);
    let property = |error: zbus::fdo::Error| zbus::Error::FDO(Box::new(error));
    let removed = property(zbus::fdo::Error::UnknownObject("no such account".to_owned()));
    assert_eq!(Refusal::from_error(&removed), Some(Refusal::UnknownObject));
    assert!(Refusal::says_gone(&removed));
    assert!(Refusal::says_gone(&named("org.freedesktop.DBus.Error.UnknownMethod")));
    assert!(!Refusal::says_gone(&named("org.konedrive.Error.NoRoot")));
    assert_eq!(Refusal::from_error(&property(zbus::fdo::Error::ZBus(zbus::Error::InvalidReply))), None);
    let gone: Vec<&Refusal> = Refusal::ALL.iter().filter(|refusal| refusal.is_gone()).collect();
    assert_eq!(gone, [&Refusal::UnknownObject, &Refusal::UnknownMethod, &Refusal::UnknownInterface]);
}

/// A refusal's values come back as they were sent, beside a message that reads as before: a
/// body of the message and the values, a body of the message alone (no values), and an
/// error that is no reply.
#[test]
fn a_refusals_values_are_read_beside_its_message() {
    let call = zbus::message::Message::method_call("/org/konedrive/Accounts", "Dehydrate").unwrap().build(&("/f/a",)).unwrap();
    let refused = |reply: zbus::message::Message| zbus::Error::from(reply);
    let name = "org.konedrive.Error.NotAllowed";
    let sent = RefusalValues { path: Some("/f/a b.txt".to_owned()), why: None };
    let with_values = refused(zbus::message::Message::error(&call.header(), name).unwrap().build(&("the message", &sent)).unwrap());
    assert!(matches!(&with_values, zbus::Error::MethodError(_, Some(said), _) if said == "the message"), "{with_values:?}");
    assert_eq!(Refusal::from_error(&with_values), Some(Refusal::NotAllowed));
    assert_eq!(RefusalValues::from_error(&with_values), sent);

    let alone = refused(zbus::message::Message::error(&call.header(), name).unwrap().build(&("the message",)).unwrap());
    assert!(matches!(&alone, zbus::Error::MethodError(_, Some(said), _) if said == "the message"), "{alone:?}");
    assert_eq!(RefusalValues::from_error(&alone), RefusalValues::default());
    assert!(RefusalValues::from_error(&alone).is_empty());

    assert_eq!(RefusalValues::from_error(&zbus::Error::InvalidReply), RefusalValues::default());
    assert!(!sent.is_empty());
    let why = RefusalValues { path: None, why: Some("the filesystem does not support sparse files".to_owned()) };
    let with_why = refused(zbus::message::Message::error(&call.header(), "org.konedrive.Error.Unsupported").unwrap().build(&("/f: the filesystem does not support sparse files", &why)).unwrap());
    assert_eq!(RefusalValues::from_error(&with_why), why);
}
