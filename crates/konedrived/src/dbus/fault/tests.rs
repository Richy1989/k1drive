use zbus::DBusError;

/// Every refusal of the folder goes out under the name written here, with the error's own
/// words as the message. The match does not compile until a new `SyncError` has its line.
#[test]
fn every_refusal_of_the_folder_goes_out_under_its_name() {
    let all = [
        SyncError::NotEmpty,
        SyncError::Unsupported { path: Some("/f".into()), why: "no user attributes".into() },
        SyncError::InUse,
        SyncError::NoRoot,
        SyncError::NotManaged,
        SyncError::NotHydrated,
        SyncError::OutsideRoot("/elsewhere/a".into()),
        SyncError::ForeignFolder,
        SyncError::Overlaps("Work".into()),
        SyncError::AlreadyRegistered,
        SyncError::NotSignedIn,
        SyncError::NoConflict("/f/a".into()),
        SyncError::NotAllowed("/f/a".into()),
        SyncError::NotUploaded("/f/a".into()),
        SyncError::NotInCloud("/f/a".into()),
        SyncError::Unreachable("no network".into()),
        SyncError::InvalidArgs("\"a/b\": a pattern names one name".into()),
        SyncError::Config("cannot record the sync folder in config.toml".into()),
        SyncError::Store("the database is locked".into()),
        SyncError::FolderDown("its mount could not be served".into()),
        SyncError::NotUp("the folder's sync has not started yet".into()),
        SyncError::HeldBack("this account is held back: its label repeats".into()),
        SyncError::Throttled("OneDrive asked to wait: 300 s are left".into()),
        SyncError::Removing,
        SyncError::Stopping,
        SyncError::Io("the disk is full".into()),
        SyncError::ItemChanged("/f/a changed in OneDrive after its versions were read".into()),
        SyncError::RestoreRefused(RestoreRefusal::Stopping),
        SyncError::RestoreRefused(RestoreRefusal::SignedOut),
        SyncError::RestoreRefused(RestoreRefusal::ReadOnly),
        SyncError::RestoreRefused(RestoreRefusal::Paused),
        SyncError::RestoreRefused(RestoreRefusal::Throttled { seconds_left: 30 }),
        SyncError::RestoreRefused(RestoreRefusal::OpenForWriting),
        SyncError::RestoreRefused(RestoreRefusal::ModifiedHere),
    ];
    for error in all {
        let said = error.to_string();
        let (name, message) = match &error {
            SyncError::NotEmpty => ("org.konedrive.Error.NotEmpty", said.clone()),
            SyncError::ForeignFolder => ("org.konedrive.Error.ForeignFolder", said.clone()),
            SyncError::Unsupported { .. } => ("org.konedrive.Error.Unsupported", said.clone()),
            SyncError::InUse => ("org.konedrive.Error.InUse", said.clone()),
            SyncError::NoRoot => ("org.konedrive.Error.NoRoot", said.clone()),
            SyncError::NotManaged => ("org.konedrive.Error.NotManaged", said.clone()),
            SyncError::NotHydrated => ("org.konedrive.Error.NotHydrated", said.clone()),
            SyncError::OutsideRoot(_) => ("org.konedrive.Error.OutsideRoot", said.clone()),
            SyncError::Overlaps(_) => ("org.konedrive.Error.Overlaps", said.clone()),
            SyncError::AlreadyRegistered => ("org.konedrive.Error.AlreadyRegistered", said.clone()),
            SyncError::NotSignedIn => ("org.konedrive.Error.NotSignedIn", said.clone()),
            SyncError::NoConflict(_) => ("org.konedrive.Error.NoConflict", said.clone()),
            SyncError::NotAllowed(_) => ("org.konedrive.Error.NotAllowed", said.clone()),
            SyncError::NotUploaded(_) | SyncError::NotInCloud(_) => ("org.konedrive.Error.NotUploaded", said.clone()),
            SyncError::Unreachable(_) => ("org.konedrive.Error.Unreachable", said.clone()),
            SyncError::FolderDown(_) | SyncError::NotUp(_) | SyncError::RestoreRefused(RestoreRefusal::Stopping) => {
                ("org.konedrive.Error.NotUp", said.clone())
            }
            SyncError::ItemChanged(_) => ("org.konedrive.Error.ItemChanged", said.clone()),
            SyncError::Throttled(_) | SyncError::RestoreRefused(RestoreRefusal::Throttled { .. }) => ("org.konedrive.Error.Throttled", said.clone()),
            SyncError::RestoreRefused(RestoreRefusal::SignedOut) => ("org.konedrive.Error.NotSignedIn", said.clone()),
            SyncError::RestoreRefused(RestoreRefusal::ReadOnly) => ("org.konedrive.Error.ModeNotGranted", said.clone()),
            SyncError::RestoreRefused(RestoreRefusal::Paused) => ("org.konedrive.Error.Paused", said.clone()),
            SyncError::RestoreRefused(RestoreRefusal::OpenForWriting) => ("org.konedrive.Error.InUse", said.clone()),
            SyncError::RestoreRefused(RestoreRefusal::ModifiedHere) => ("org.konedrive.Error.ModifiedLocally", said.clone()),
            SyncError::Config(_)
            | SyncError::Store(_)
            | SyncError::HeldBack(_)
            | SyncError::Removing
            | SyncError::Stopping
            | SyncError::Io(_) => ("org.konedrive.Error.Failed", said.clone()),
            SyncError::InvalidArgs(_) => ("org.freedesktop.DBus.Error.InvalidArgs", said.clone()),
        };
        let fault = Fault::from(error);
        assert_eq!(fault.name().as_str(), name, "{said}");
        // What the reply carries: the message, or of zbus's own error what it says of itself.
        let carried = match &fault {
            Fault::ZBus(inner) => inner.to_string(),
            Fault::Refused(_, message, _) => message.clone(),
        };
        assert_eq!(carried, message, "{name}");
    }
}

/// Only the refusals a client words a sentence of its own from carry values: the path they
/// are about, or why without the path in front. Their messages are as they were.
#[test]
fn a_refusal_carries_the_values_a_client_words_its_sentence_from() {
    let sent = |error: SyncError| match Fault::from(error) {
        Fault::Refused(_, message, values) => (message, values),
        Fault::ZBus(error) => panic!("{error}"),
    };
    let path = |path: &str| RefusalValues { path: Some(path.to_owned()), why: None };
    let why = |why: &str| RefusalValues { path: None, why: Some(why.to_owned()) };
    assert_eq!(sent(SyncError::NotAllowed("/f/a b.txt".into())), ("/f/a b.txt is pinned: unpin it first".to_owned(), path("/f/a b.txt")));
    assert_eq!(
        sent(SyncError::NotUploaded("/f/a".into())),
        ("/f/a is not uploaded yet, so freeing it up would lose the changes made here".to_owned(), path("/f/a"))
    );
    assert_eq!(sent(SyncError::NotInCloud("/f/a".into())), ("/f/a is not uploaded yet, so the account's drive does not have it".to_owned(), path("/f/a")));
    // Routed to an account, and not below its folder: through a link to the folder, say.
    assert_eq!(sent(SyncError::OutsideRoot("/alias/a".into())), ("not a file or folder inside this sync root".to_owned(), path("/alias/a")));
    assert_eq!(
        sent(SyncError::Unsupported { path: Some("/f".into()), why: "the filesystem does not support sparse files".into() }),
        ("/f: the filesystem does not support sparse files".to_owned(), why("the filesystem does not support sparse files"))
    );
    assert_eq!(sent(SyncError::Unsupported { path: None, why: "not a directory".into() }), ("not a directory".to_owned(), why("not a directory")));
    assert_eq!(
        sent(SyncError::FolderDown("its mount could not be served".into())),
        ("the folder is not up: its mount could not be served".to_owned(), why("its mount could not be served"))
    );
    for bare in [
        SyncError::NotUp("the folder's sync has not started yet".into()),
        SyncError::ForeignFolder,
        SyncError::NotEmpty,
        SyncError::Overlaps("Work".into()),
        SyncError::NoConflict("/f/a".into()),
        SyncError::Unreachable("no network".into()),
        SyncError::Io("the disk is full".into()),
    ] {
        let said = bare.to_string();
        assert_eq!(sent(bare), (said, RefusalValues::default()));
    }
    let outside = crate::dbus::files::outside("/elsewhere/a");
    assert!(matches!(&outside, Fault::Refused(Refusal::OutsideRoot, message, values) if message == "/elsewhere/a is in no account's folder" && *values == path("/elsewhere/a")));
}

/// What a refusal looks like to a client across a bus: the message is what zbus gives as
/// the error's description, with values after it or without, and the values come back as
/// they went.
#[tokio::test]
async fn a_refusal_reaches_a_client_with_its_message_and_its_values() {
    struct Refusing;
    #[zbus::interface(name = "org.konedrive.Test")]
    impl Refusing {
        async fn pinned(&self) -> Result<()> {
            Err(SyncError::NotAllowed("/f/a b.txt".into()).into())
        }
        async fn empty(&self) -> Result<()> {
            Err(SyncError::NotEmpty.into())
        }
    }
    let bus = konedrive_dbus::testing::TestBus::start();
    let _server = bus.builder().name("org.konedrive.Test").unwrap().serve_at("/t", Refusing).unwrap().build().await.unwrap();
    let client = bus.connect().await;
    let call = |method: &'static str| {
        let client = client.clone();
        async move { client.call_method(Some("org.konedrive.Test"), "/t", Some("org.konedrive.Test"), method, &()).await.unwrap_err() }
    };
    let pinned = call("Pinned").await;
    assert!(
        matches!(&pinned, zbus::Error::MethodError(name, Some(said), _) if name.as_str() == "org.konedrive.Error.NotAllowed" && said == "/f/a b.txt is pinned: unpin it first"),
        "{pinned:?}"
    );
    assert_eq!(RefusalValues::from_error(&pinned).path.as_deref(), Some("/f/a b.txt"));
    let empty = call("Empty").await;
    assert!(matches!(&empty, zbus::Error::MethodError(_, Some(said), reply) if said == "the folder must be empty" && reply.body().signature().to_string() == "s"), "{empty:?}");
    assert!(RefusalValues::from_error(&empty).is_empty());
}

use super::*;

fn name_and_message(fault: &Fault) -> (String, Option<String>) {
    (fault.name().to_string(), fault.description().map(str::to_owned))
}

/// The mode's, the accounts' and the account's refusals: the daemon's names where a client
/// can act on them, the bus's own for an argument that is not one and for the rest.
#[test]
fn the_mode_and_the_accounts_refuse_under_their_names() {
    let why = || "why".to_owned();
    let said = |name: &str| (name.to_owned(), Some(why()));
    let mode = |error: ModeError| name_and_message(&Fault::from(error));
    assert_eq!(mode(ModeError::WritesNotAllowed(why())), said("org.konedrive.Error.WritesNotAllowed"));
    assert_eq!(mode(ModeError::ModeNotGranted(why())), said("org.konedrive.Error.ModeNotGranted"));
    assert_eq!(mode(ModeError::NotSignedIn(why())), said("org.konedrive.Error.NotSignedIn"));
    assert_eq!(mode(ModeError::Failed(why())), said("org.konedrive.Error.Failed"));
    assert_eq!(mode(ModeError::InvalidMode(why())), said("org.freedesktop.DBus.Error.InvalidArgs"));

    let manager = |error: ManagerError| name_and_message(&Fault::from(error));
    assert_eq!(manager(ManagerError::InvalidArgs(why())), said("org.freedesktop.DBus.Error.InvalidArgs"));
    assert_eq!(manager(ManagerError::Failed(why())), said("org.freedesktop.DBus.Error.Failed"));
    assert_eq!(
        manager(ManagerError::NoAccount("/org/konedrive/Accounts/x".into())),
        ("org.konedrive.Error.NoAccount".to_owned(), Some("there is no account /org/konedrive/Accounts/x".to_owned()))
    );
    assert_eq!(manager(ManagerError::Sync(SyncError::NoRoot)).0, "org.konedrive.Error.NoRoot");

    let account = |error: AccountError| name_and_message(&Fault::from(error)).0;
    assert_eq!(account(AccountError::InvalidAppRegistration(why())), "org.freedesktop.DBus.Error.InvalidArgs");
    assert_eq!(account(AccountError::InvalidLabel(why())), "org.freedesktop.DBus.Error.InvalidArgs");
    assert_eq!(account(AccountError::Busy), "org.freedesktop.DBus.Error.Failed");
    assert_eq!(account(AccountError::Failed(why())), "org.freedesktop.DBus.Error.Failed");
}

/// A refusal this build does not know still goes out: under its name when it is one, and
/// as having no name of its own when it is none.
#[test]
fn a_refusal_with_no_known_name_still_goes_out() {
    let later = Fault::refused(Refusal::Other("org.konedrive.Error.Later".into()), "x");
    assert_eq!(later.name().as_str(), "org.konedrive.Error.Later");
    let no_name = Fault::refused(Refusal::Other("not a name".into()), "x");
    assert_eq!(no_name.name().as_str(), "org.konedrive.Error.Failed");
    assert_eq!(no_name.to_string(), "org.konedrive.Error.Failed: x");
}
