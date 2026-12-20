//! A Secret Service of the tests' own, on a private bus: one collection, made and unlocked when
//! it is asked to be, plain sessions only, and every call it gets kept in order.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::num::NonZeroUsize;
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::watch;
use zbus::object_server::{ObjectServer, SignalEmitter};
use zbus::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

use super::super::{SECRET_SERVICE, SECRET_SERVICE_INTERFACE, SECRET_SERVICE_PATH};

const COLLECTION: &str = "/org/freedesktop/secrets/collection/login";
const PROMPT: &str = "/org/freedesktop/secrets/prompt/p1";

/// How long an operation, or the close of its sessions, may take.
const BOUND: Duration = Duration::from_secs(20);

/// A secret on the bus: its session, its parameters, its value, its content type.
type WireSecret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

fn path(path: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(path).unwrap()
}

fn no_path() -> OwnedObjectPath {
    path("/")
}

/// What the wallet keeps.
#[derive(Default)]
struct Contents {
    /// Whether it has its collection, the default one.
    collection: bool,
    locked: bool,
    /// Each item's attributes and secret, by its path.
    items: BTreeMap<String, (HashMap<String, String>, Vec<u8>)>,
    /// How many items and sessions it has made: what the next one is named by.
    made: u32,
    /// Whether whoever is asked by its prompt says no.
    refuses: bool,
    /// What its prompts were told, in order.
    prompts: Vec<&'static str>,
}

impl Contents {
    fn next_name(&mut self) -> u32 {
        self.made += 1;
        self.made
    }

    fn search(&self, attributes: &HashMap<String, String>) -> Vec<OwnedObjectPath> {
        let has = |item: &HashMap<String, String>| attributes.iter().all(|(name, value)| item.get(name) == Some(value));
        self.items.iter().filter(|(_, (item, _))| has(item)).map(|(item, _)| path(item)).collect()
    }
}

/// What becomes of a read of the service's `Collections`.
#[derive(Clone, Copy, PartialEq)]
enum CollectionsRead {
    AnsweredAtOnce,
    /// The next one is to be held back.
    ToBeHeld,
    /// One has come, and gets no answer until this is `AnsweredAtOnce` again.
    Held,
}

/// What its objects on the bus work on.
#[derive(Clone)]
struct WalletState {
    contents: Arc<Mutex<Contents>>,
    open_sessions: Arc<watch::Sender<u32>>,
    collections_read: Arc<watch::Sender<CollectionsRead>>,
}

impl WalletState {
    fn collections(&self) -> Vec<OwnedObjectPath> {
        self.contents.lock().unwrap().collection.then(|| path(COLLECTION)).into_iter().collect()
    }

    async fn make_collection(&self, server: &ObjectServer) {
        self.contents.lock().unwrap().collection = true;
        server.at(COLLECTION, FakeCollection(self.clone())).await.unwrap();
    }
}

pub(super) struct FakeWallet {
    state: WalletState,
    connection: zbus::Connection,
    /// Every message that reached it.
    received: zbus::MessageStream,
    /// A connection of the test's own: its call marks a place in `received`.
    marker: zbus::Connection,
}

impl FakeWallet {
    /// One that owns the Secret Service's name on `bus`, with no collection yet.
    pub async fn on(bus: &k1drive_dbus::testing::TestBus) -> Self {
        let state = WalletState {
            contents: Arc::default(),
            open_sessions: Arc::new(watch::Sender::new(0)),
            collections_read: Arc::new(watch::Sender::new(CollectionsRead::AnsweredAtOnce)),
        };
        let service = FakeSecretService(state.clone());
        // Its messages are read only when its calls are asked for: until then they must fit the queue.
        let connection = bus.builder().serve_at(SECRET_SERVICE_PATH, service).max_queued(NonZeroUsize::new(1024).unwrap()).build().await.unwrap();
        let received = zbus::MessageStream::from(&connection);
        connection.request_name(SECRET_SERVICE).await.unwrap();
        Self { state, connection, received, marker: bus.connect().await }
    }

    /// Makes its default collection, as a person does in the wallet's own window.
    pub async fn make_default_collection(&self) {
        let server = self.connection.object_server();
        self.state.make_collection(server).await;
        let service = server.interface::<_, FakeSecretService>(SECRET_SERVICE_PATH).await.unwrap();
        FakeSecretService::collection_created(service.signal_emitter(), path(COLLECTION).as_ref()).await.unwrap();
    }

    pub fn lock(&self) {
        self.state.contents.lock().unwrap().locked = true;
    }

    /// Whoever its prompt asks says no from now on.
    pub fn refuse(&self) {
        self.state.contents.lock().unwrap().refuses = true;
    }

    /// What its prompts were told since this was last asked: `Prompt`, which shows one, or
    /// `Dismiss`.
    pub fn prompts(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.state.contents.lock().unwrap().prompts)
    }

    /// Makes it KWallet's: the program has `name` too, with `kwallet` at `object`.
    pub async fn be_kwallet(&self, name: &'static str, object: &'static str, kwallet: FakeKWallet) {
        kwallet.serve_on(&self.connection, name, object).await;
    }

    /// What `operation` answers. Its calls are to come from `caller` alone, the first of them the
    /// read of the service's `Collections`, with no other before that is answered; every session it
    /// asks for is to be plain, and it is to close each.
    pub async fn run_checked<T>(&mut self, caller: &zbus::Connection, operation: impl Future<Output = T>) -> T {
        let mut operation = pin!(operation);
        let caller_name = caller.unique_name().unwrap().to_string();

        self.state.collections_read.send_replace(CollectionsRead::ToBeHeld);
        let mut collections_read = self.state.collections_read.subscribe();
        let calls_while_held = async {
            collections_read.wait_for(|read| *read == CollectionsRead::Held).await.unwrap();
            // What the operation sends with no answer yet comes before this, on the same connection.
            ping(caller).await;
            self.calls().await
        };
        let calls = tokio::time::timeout(BOUND, async {
            tokio::select! {
                biased;
                _ = &mut operation => panic!("the operation ends with no answer to a read of Collections"),
                calls = calls_while_held => calls,
            }
        });
        let calls = calls.await.expect("the operation reads Collections");
        let opening = format!("org.freedesktop.DBus.Properties.Get {SECRET_SERVICE_INTERFACE} Collections");
        let expected = [opening, "org.freedesktop.DBus.Peer.Ping".to_owned()].map(|call| (caller_name.clone(), call));
        assert_eq!(calls, expected, "the read of Collections, and nothing more until it is answered");

        self.state.collections_read.send_replace(CollectionsRead::AnsweredAtOnce);
        let said = tokio::time::timeout(BOUND, operation).await.expect("the operation ends");
        let mut open_sessions = self.state.open_sessions.subscribe();
        tokio::time::timeout(BOUND, open_sessions.wait_for(|open| *open == 0)).await.expect("its sessions are closed").unwrap();
        let calls = self.calls().await;
        assert!(calls.iter().all(|(sender, _)| *sender == caller_name), "all from {caller_name}: {calls:?}");
        let plain = format!("{SECRET_SERVICE_INTERFACE}.OpenSession plain");
        assert!(calls.iter().all(|(_, call)| !call.contains("OpenSession") || *call == plain), "plain sessions alone: {calls:?}");
        said
    }

    /// Each call it got since this was last asked: who sent it, and what it calls, with the
    /// property read or the algorithm of the session.
    async fn calls(&mut self) -> Vec<(String, String)> {
        let marker = self.marker.unique_name().unwrap().to_string();
        ping(&self.marker).await;
        let mut calls = Vec::new();
        loop {
            let message = self.received.next().await.unwrap().unwrap();
            if message.message_type() != zbus::message::Type::MethodCall {
                continue;
            }
            let header = message.header();
            let sender = header.sender().unwrap().to_string();
            if sender == marker {
                return calls;
            }
            let mut call = format!("{}.{}", header.interface().unwrap(), header.member().unwrap());
            if let Ok((interface, property)) = message.body().deserialize::<(&str, &str)>() {
                call = format!("{call} {interface} {property}");
            }
            if let Ok((algorithm, _)) = message.body().deserialize::<(&str, Variant<'_>)>() {
                call = format!("{call} {algorithm}");
            }
            calls.push((sender, call));
        }
    }
}

/// Calls the wallet from `connection`, to no effect.
async fn ping(connection: &zbus::Connection) {
    connection.call_method(Some(SECRET_SERVICE), SECRET_SERVICE_PATH, Some("org.freedesktop.DBus.Peer"), "Ping", &()).await.unwrap();
}

/// The wallet that KWallet takes for the default one.
const DEFAULT_WALLET: &str = "kdewallet";

/// KWallet's own interface.
pub(super) struct FakeKWallet {
    /// Whether its default wallet is open; `None`: it does not say.
    pub open: Option<bool>,
}

impl FakeKWallet {
    /// Serves it at `object` of the program on `connection`, which takes `name`.
    pub async fn serve_on(self, connection: &zbus::Connection, name: &'static str, object: &'static str) {
        connection.object_server().at(object, self).await.unwrap();
        connection.request_name(name).await.unwrap();
    }
}

#[zbus::interface(name = "org.kde.KWallet")]
impl FakeKWallet {
    #[zbus(name = "networkWallet")]
    fn network_wallet(&self) -> &str {
        DEFAULT_WALLET
    }

    #[zbus(name = "isOpen")]
    fn is_open(&self, wallet: &str) -> zbus::fdo::Result<bool> {
        assert_eq!(wallet, DEFAULT_WALLET);
        self.open.ok_or_else(|| zbus::fdo::Error::UnknownMethod("No such method 'isOpen'".into()))
    }
}

struct FakeSecretService(WalletState);

#[zbus::interface(name = "org.freedesktop.Secret.Service")]
impl FakeSecretService {
    #[zbus(property)]
    async fn collections(&self) -> Vec<OwnedObjectPath> {
        self.0.collections_read.send_if_modified(|read| {
            let hold = *read == CollectionsRead::ToBeHeld;
            if hold {
                *read = CollectionsRead::Held;
            }
            hold
        });
        self.0.collections_read.subscribe().wait_for(|read| *read == CollectionsRead::AnsweredAtOnce).await.unwrap();
        self.0.collections()
    }

    async fn open_session(
        &self,
        algorithm: &str,
        _input: OwnedVariant,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> zbus::fdo::Result<(OwnedVariant, OwnedObjectPath)> {
        if algorithm != "plain" {
            return Err(zbus::fdo::Error::NotSupported("plain only".into()));
        }
        let session = format!("/org/freedesktop/secrets/session/s{}", self.0.contents.lock().unwrap().next_name());
        server.at(session.as_str(), FakeSession(self.0.clone())).await?;
        self.0.open_sessions.send_modify(|open| *open += 1);
        Ok((Variant::from("").try_into().unwrap(), path(&session)))
    }

    async fn create_collection(
        &self,
        _properties: HashMap<String, OwnedVariant>,
        alias: &str,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> (OwnedObjectPath, OwnedObjectPath) {
        assert_eq!(alias, "default");
        self.0.make_collection(server).await;
        (path(COLLECTION), no_path())
    }

    fn read_alias(&self, name: &str) -> OwnedObjectPath {
        assert_eq!(name, "default");
        self.0.collections().pop().unwrap_or_else(no_path)
    }

    /// The items found unlocked, then those found locked.
    fn search_items(&self, attributes: HashMap<String, String>) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let contents = self.0.contents.lock().unwrap();
        let found = contents.search(&attributes);
        if contents.locked {
            (Vec::new(), found)
        } else {
            (found, Vec::new())
        }
    }

    /// Unlocks nothing by itself: the prompt it answers with does.
    async fn unlock(&self, objects: Vec<OwnedObjectPath>, #[zbus(object_server)] server: &ObjectServer) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        server.at(PROMPT, FakePrompt { state: self.0.clone(), objects }).await.unwrap();
        (Vec::new(), path(PROMPT))
    }

    #[zbus(signal)]
    async fn collection_created(emitter: &SignalEmitter<'_>, collection: ObjectPath<'_>) -> zbus::Result<()>;
}

struct FakeCollection(WalletState);

#[zbus::interface(name = "org.freedesktop.Secret.Collection")]
impl FakeCollection {
    #[zbus(property)]
    fn locked(&self) -> bool {
        self.0.contents.lock().unwrap().locked
    }

    fn search_items(&self, attributes: HashMap<String, String>) -> Vec<OwnedObjectPath> {
        self.0.contents.lock().unwrap().search(&attributes)
    }

    /// An item with the same attributes is replaced.
    async fn create_item(
        &self,
        mut properties: HashMap<String, OwnedVariant>,
        secret: WireSecret,
        replace: bool,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> (OwnedObjectPath, OwnedObjectPath) {
        assert!(replace);
        let attributes = properties.remove("org.freedesktop.Secret.Item.Attributes").unwrap();
        let attributes = HashMap::<String, String>::try_from(attributes).unwrap();
        let item = {
            let mut contents = self.0.contents.lock().unwrap();
            assert!(!contents.locked, "a locked collection takes no item");
            let item = match contents.search(&attributes).pop() {
                Some(item) => item,
                None => path(&format!("{COLLECTION}/{}", contents.next_name())),
            };
            contents.items.insert(item.to_string(), (attributes, secret.2));
            item
        };
        server.at(&item, FakeItem { state: self.0.clone(), path: item.to_string() }).await.unwrap();
        (item, no_path())
    }
}

struct FakeItem {
    state: WalletState,
    path: String,
}

#[zbus::interface(name = "org.freedesktop.Secret.Item")]
impl FakeItem {
    #[zbus(property)]
    fn locked(&self) -> bool {
        self.state.contents.lock().unwrap().locked
    }

    fn get_secret(&self, session: OwnedObjectPath) -> (WireSecret,) {
        let contents = self.state.contents.lock().unwrap();
        assert!(!contents.locked, "a locked item gives no secret");
        ((session, Vec::new(), contents.items[&self.path].1.clone(), "text/plain".to_owned()),)
    }

    fn delete(&self) -> OwnedObjectPath {
        self.state.contents.lock().unwrap().items.remove(&self.path);
        no_path()
    }
}

struct FakeSession(WalletState);

#[zbus::interface(name = "org.freedesktop.Secret.Session")]
impl FakeSession {
    fn close(&self) {
        self.0.open_sessions.send_modify(|open| *open -= 1);
    }
}

/// The question whether to unlock, answered at once: with yes, unless it
/// [refuses](FakeWallet::refuse).
struct FakePrompt {
    state: WalletState,
    objects: Vec<OwnedObjectPath>,
}

#[zbus::interface(name = "org.freedesktop.Secret.Prompt")]
impl FakePrompt {
    async fn prompt(&self, _window: &str, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        let refused = {
            let mut contents = self.state.contents.lock().unwrap();
            contents.prompts.push("Prompt");
            contents.locked &= contents.refuses;
            contents.refuses
        };
        Self::completed(&emitter, refused, Variant::from(self.objects.clone())).await.unwrap();
    }

    fn dismiss(&self) {
        self.state.contents.lock().unwrap().prompts.push("Dismiss");
    }

    #[zbus(signal)]
    async fn completed(emitter: &SignalEmitter<'_>, dismissed: bool, result: Variant<'_>) -> zbus::Result<()>;
}
