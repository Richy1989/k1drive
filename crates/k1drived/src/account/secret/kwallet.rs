//! Whether the default collection of the Secret Service, which reads as locked, is a KWallet
//! wallet that is open: KWallet before KDE Frameworks 6.30 does not tell its Secret Service of
//! the wallet a login opened, which reads as locked there until a program asks to unlock it.
//! `Unlock` cannot say which it is: it answers with a prompt for both, and that prompt opens the
//! one with nothing asked, and asks for the password of the other. KWallet's own `isOpen` can, and
//! shows nothing.

use oo7::dbus::api::{Collection, Prompt, Service};

use super::SECRET_SERVICE;

/// Each name that KWallet's program has on the session bus beside the Secret Service's, with its
/// object there: `ksecretd` since KDE Frameworks 6.14, `kwalletd6` and `kwalletd5` before. Since
/// 6.14 those two names belong to another program, which knows of no wallet a login opened.
const PROGRAMS: [(&str, &str); 3] =
    [("org.kde.ksecretd", "/ksecretd"), ("org.kde.kwalletd6", "/modules/kwalletd6"), ("org.kde.kwalletd5", "/modules/kwalletd5")];

/// What KWallet says of the wallet that is the Secret Service's default collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DefaultWallet {
    Open,
    Closed,
    /// The Secret Service is another program's, as GNOME Keyring or KeePassXC, though KWallet may
    /// run beside it.
    NotKWallets,
    /// KWallet does not say: 6.29 and later have no `isOpen`.
    Unknown,
}

/// What KWallet says of the default collection of the Secret Service on `connection`. Starts no
/// program, and shows nothing.
pub(super) async fn default_wallet(connection: &zbus::Connection) -> DefaultWallet {
    asked(connection).await.unwrap_or_else(|e| {
        tracing::debug!("KWallet does not say whether its default wallet is open: {e}");
        DefaultWallet::Unknown
    })
}

async fn asked(connection: &zbus::Connection) -> zbus::Result<DefaultWallet> {
    let bus = zbus::fdo::DBusProxy::new(connection).await?;
    let secret_service = bus.get_name_owner(SECRET_SERVICE.try_into()?).await?;
    for (name, object) in PROGRAMS {
        match bus.get_name_owner(name.try_into()?).await {
            Ok(owner) if owner == secret_service => {
                let kwallet = zbus::Proxy::new(connection, owner, object, "org.kde.KWallet").await?;
                // The wallet that the Secret Service's alias `default` names too: both read it from
                // KWallet's configuration when they are asked.
                let wallet: String = kwallet.call("networkWallet", &()).await?;
                let open: bool = kwallet.call("isOpen", &(wallet.as_str())).await?;
                return Ok(if open { DefaultWallet::Open } else { DefaultWallet::Closed });
            }
            Ok(_) | Err(zbus::fdo::Error::NameHasNoOwner(_)) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(DefaultWallet::NotKWallets)
}

/// Unlocks `collection`, whose wallet KWallet says is open ([`DefaultWallet::Open`]), through the
/// prompt that the Secret Service answers with, and says whether it reads as unlocked then.
///
/// The one window this may show is KWallet's question whether to allow the access to the open
/// wallet, to those who turned on that it asks; it names KDE, not K1Drive. A caller that stops
/// waiting leaves it on the screen: a prompt's `Dismiss` ends only the prompt on the bus, and
/// KWallet has no call that takes the window back. The answer counts whenever it comes: once the
/// access is allowed, the collection reads as unlocked.
pub(super) async fn unlock_open_wallet(service: &Service, collection: &Collection) -> bool {
    let unlocked = async {
        let reply = service.inner().call_method("Unlock", &(vec![collection.inner().path()])).await?;
        let (_, prompt): (Vec<zbus::OwnedObjectPath>, zbus::OwnedObjectPath) = reply.body().deserialize()?;
        if let Some(prompt) = Prompt::new(service.inner().connection(), prompt).await? {
            if let Err(e) = prompt.receive_completed(None).await {
                super::dismiss(&prompt).await;
                return Err(e);
            }
        }
        Ok(!collection.is_locked().await?)
    };
    unlocked.await.unwrap_or_else(|e: oo7::dbus::Error| {
        tracing::debug!("KWallet did not unlock its default wallet, which it says is open: {e}");
        false
    })
}
