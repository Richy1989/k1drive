//! The refresh token's store, as the token manager sees it, with the client secret of the
//! account's app registration where its service has one. The daemon keeps both in the secret
//! store; tests keep them in memory.

#[cfg(any(test, feature = "testing"))]
use std::sync::Mutex;

use async_trait::async_trait;

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    /// No Secret Service provider on the session bus.
    #[error("no secret storage available: {0}")]
    Unavailable(String),
    /// The secret store is locked and the user did not unlock it.
    #[error("secret storage is locked")]
    Locked,
    #[error("secret storage error: {0}")]
    Other(String),
}

/// One account's refresh token, as its services see it.
#[async_trait]
pub trait RefreshTokenStore: Send + Sync {
    /// Whether a refresh token is stored. Must not require unlocking the secret store.
    async fn exists(&self) -> Result<bool, SecretError>;
    /// Reads the refresh token; the secret store may prompt the user to unlock it.
    async fn load(&self) -> Result<Option<String>, SecretError>;
    async fn store(&self, refresh_token: &str) -> Result<(), SecretError>;
    async fn delete(&self) -> Result<(), SecretError>;
    /// Who the token belongs to, for the label of the secret stored from now on. Does
    /// nothing by default.
    fn describe(&self, _email: &str) {}
    /// The client secret of the account's app registration, which every refresh sends: `None`
    /// for an account whose service uses none, and by default. Read at each refresh, so that
    /// it stays in the store and nowhere else; the secret store may prompt the user to unlock it.
    async fn load_client_secret(&self) -> Result<Option<String>, SecretError> {
        Ok(None)
    }
    /// Keeps `secret` as the client secret of the account's app registration. Refused by
    /// default: a store that keeps none says so rather than losing it.
    async fn store_client_secret(&self, _secret: &str) -> Result<(), SecretError> {
        Err(SecretError::Other("this store keeps no client secret".into()))
    }
    /// Deletes the client secret of the account's app registration. Nothing by default: such
    /// a store keeps none.
    async fn delete_client_secret(&self) -> Result<(), SecretError> {
        Ok(())
    }
}

/// In-memory store of one token, for tests.
#[cfg(any(test, feature = "testing"))]
#[derive(Default)]
pub struct RefreshTokenMemoryStore {
    token: Mutex<Option<String>>,
    client_secret: Mutex<Option<String>>,
    locked: Mutex<bool>,
    refuses_tokens: Mutex<bool>,
}

#[cfg(any(test, feature = "testing"))]
impl RefreshTokenMemoryStore {
    pub fn with_token(token: &str) -> Self {
        let store = Self::default();
        *crate::lock(&store.token) = Some(token.to_owned());
        store
    }

    /// Simulates a locked secret store whose unlock prompt the user refuses: nothing is read or
    /// stored.
    pub fn set_locked(&self, locked: bool) {
        *crate::lock(&self.locked) = locked;
    }

    pub fn current(&self) -> Option<String> {
        crate::lock(&self.token).clone()
    }

    /// From now on a refresh token is not stored, as a store full or failing would not, and
    /// everything else is.
    pub fn refuse_token_stores(&self) {
        *crate::lock(&self.refuses_tokens) = true;
    }

    /// The client secret it keeps.
    pub fn current_client_secret(&self) -> Option<String> {
        crate::lock(&self.client_secret).clone()
    }
}

#[cfg(any(test, feature = "testing"))]
#[async_trait]
impl RefreshTokenStore for RefreshTokenMemoryStore {
    async fn exists(&self) -> Result<bool, SecretError> {
        Ok(crate::lock(&self.token).is_some())
    }

    async fn load(&self) -> Result<Option<String>, SecretError> {
        if *crate::lock(&self.locked) {
            return Err(SecretError::Locked);
        }
        Ok(crate::lock(&self.token).clone())
    }

    async fn store(&self, refresh_token: &str) -> Result<(), SecretError> {
        if *crate::lock(&self.locked) {
            return Err(SecretError::Locked);
        }
        if *crate::lock(&self.refuses_tokens) {
            return Err(SecretError::Other("the store refuses refresh tokens".into()));
        }
        *crate::lock(&self.token) = Some(refresh_token.to_owned());
        Ok(())
    }

    async fn delete(&self) -> Result<(), SecretError> {
        *crate::lock(&self.token) = None;
        Ok(())
    }

    async fn load_client_secret(&self) -> Result<Option<String>, SecretError> {
        if *crate::lock(&self.locked) {
            return Err(SecretError::Locked);
        }
        Ok(crate::lock(&self.client_secret).clone())
    }

    async fn store_client_secret(&self, secret: &str) -> Result<(), SecretError> {
        if *crate::lock(&self.locked) {
            return Err(SecretError::Locked);
        }
        *crate::lock(&self.client_secret) = Some(secret.to_owned());
        Ok(())
    }

    async fn delete_client_secret(&self) -> Result<(), SecretError> {
        *crate::lock(&self.client_secret) = None;
        Ok(())
    }
}
