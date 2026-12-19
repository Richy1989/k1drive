//! `Account.SetAppRegistration` (`docs/design/accounts.md` §8.1): the account signs in again
//! with another app registration, and takes it only once that sign-in reached the account's
//! own drive. Its folder, its files, its pins and what is not uploaded stay as they are.

use super::*;


/// What the browser reads when a change of registration went through.
const CHANGED: &str = "Signed in with the new app registration.";

impl AccountService {
    /// `Account.SetAppRegistration`: the account signs in with `client_id` at `tenant` from
    /// now on — two empty strings for k1drive's own registration — once a sign-in with it
    /// has reached the drive `config.toml` records for the account. Answers that sign-in's URL,
    /// which the caller opens, as for `BeginSignIn`. For the registration the account has
    /// already it answers an empty URL, and only gives up the sign-in waiting for its browser.
    ///
    /// Refused `InvalidAppRegistration` for arguments [`AppRegistration::parse`] refuses, and
    /// `Failed` for an account being removed, when the listener cannot be bound, and when no
    /// drive is recorded and none can be learned now. A refused call changes nothing.
    ///
    /// The sign-in asks for the scope of the account's mode, pinned to its email when that is
    /// read-write, as `BeginSignIn`'s does. While it waits the account is as it was: a
    /// signed-in account goes on with its registration, a signed-out one stays signed out. It
    /// gives up a sign-in still waiting for its browser, and a newer `BeginSignIn` or
    /// `SetAppRegistration`, a `SetMode` that starts a sign-in or makes a signed-in account
    /// read-only, or `CancelSignIn` gives it up: then it ends saying nothing.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn set_app_registration(self: &Arc<Self>, client_id: &str, tenant: &str) -> Result<String, AccountError> {
        let registration = self.microsoft_registration(client_id, tenant)?;
        let started = self.change_app_registration(registration, None, async |oauth| self.start_in_browser(oauth).await).await?;
        Ok(started.unwrap_or_default())
    }

    /// [`set_app_registration`](Self::set_app_registration), whose sign-in is with a device
    /// code: the code, where to enter it and how long it works; `None` for the registration
    /// the account has already. Refused `Failed` when Microsoft gives no code for the new
    /// registration, which then needs "Allow public client flows", and for an account of a
    /// service that offers no device code.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn set_app_registration_with_device_code(self: &Arc<Self>, client_id: &str, tenant: &str) -> Result<Option<UserCode>, AccountError> {
        self.offers_device_code().map_err(AccountError::Failed)?;
        let registration = self.microsoft_registration(client_id, tenant)?;
        self.change_app_registration(registration, None, async |oauth| Self::start_with_device_code(oauth).await).await
    }

    /// `Account.SetAppRegistrationWithSecret`: [`set_app_registration`](Self::set_app_registration)
    /// for an account whose service's app registration is a client ID and a client secret
    /// (`docs/design/google-drive.md` §7.4). The secret goes to the secret store with the
    /// sign-in's refresh token, once the sign-in reached the account's own drive. Refused
    /// `InvalidAppRegistration` for a OneDrive account, a client ID that is not Google's and an
    /// empty secret.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn set_app_registration_with_secret(self: &Arc<Self>, client_id: &str, client_secret: &str) -> Result<String, AccountError> {
        self.has_app_registration()?;
        if self.service.sign_in_rule().client_secret != k1drive_cloud::Use::Used {
            return Err(AccountError::InvalidAppRegistration(ONEDRIVE_REGISTRATION_CHANGE.into()));
        }
        let new = own_registration(self.service.as_str(), client_id, client_secret).map_err(AccountError::InvalidAppRegistration)?;
        let started = self.change_app_registration(new.registration, new.client_secret, async |oauth| self.start_in_browser(oauth).await).await?;
        Ok(started.unwrap_or_default())
    }

    /// Refuses a change for an account of a service that has no app registrations.
    fn has_app_registration(&self) -> Result<(), AccountError> {
        match self.service.sign_in_rule().registration {
            k1drive_cloud::Registration::NotUsed => Err(AccountError::InvalidAppRegistration(NO_APP_REGISTRATION.into())),
            k1drive_cloud::Registration::BuiltInOrOwn | k1drive_cloud::Registration::OwnOnly => Ok(()),
        }
    }

    /// `client_id` at `tenant` as the app registration of a OneDrive account. Refused
    /// `InvalidAppRegistration` for what [`AppRegistration::parse`] refuses, and for an account
    /// of a service whose registration has a secret.
    fn microsoft_registration(&self, client_id: &str, tenant: &str) -> Result<AppRegistration, AccountError> {
        self.has_app_registration()?;
        if self.service.sign_in_rule().client_secret == k1drive_cloud::Use::Used {
            return Err(AccountError::InvalidAppRegistration(GOOGLE_REGISTRATION_CHANGE.into()));
        }
        AppRegistration::parse(client_id, tenant).map_err(|why| AccountError::InvalidAppRegistration(why.into()))
    }

    /// A change to `registration`, signing in with its `client_secret` where its service has
    /// one, whose sign-in `start` starts: what it gave to tell the user, `None` for the
    /// registration the account has already.
    async fn change_app_registration<A>(
        self: &Arc<Self>,
        registration: AppRegistration,
        client_secret: Option<String>,
        start: impl AsyncFnOnce(OAuthClient) -> Result<(Attempt, A), SignInFailure>,
    ) -> Result<Option<A>, AccountError> {
        if self.is_retired() {
            return Err(AccountError::Failed(RETIRED.into()));
        }
        self.refuse_while_waiting().map_err(AccountError::Failed)?;
        // A registration with a secret is signed in with again all the same: the secret given
        // may be one the secret store does not keep (`NO_CLIENT_SECRET_KEPT`).
        if client_secret.is_none() && self.state.get().registration == registration {
            // Asked last, it is what the account keeps: a change to another one that waits
            // for its browser is given up. One that was being taken meanwhile went through
            // first, so the registration is asked again: then this is a change like any other.
            self.cancel_sign_in().await;
            if self.state.get().registration == registration {
                return Ok(None);
            }
        }
        // The sign-in is taken only for the account's recorded drive: with none recorded it
        // could only fail, after the trip through the browser. So the drive is asked for now.
        if self.config.account(&self.id).is_some_and(|mine| mine.drive_id.is_none()) {
            if let Err(e) = self.learn_drive().await {
                // The sign-in is taken only for the account's own drive, and there would be none
                // to compare with.
                let (drive, name) = (super::drive_of(self.service), self.service.name());
                return Err(AccountError::Failed(format!(
                    "This account's {drive} is not known yet, so its app registration cannot be changed now; try again \
                     once K1Drive has reached {name} ({e})"
                )));
            }
        }
        let (cancel_tx, cancel_rx) = oneshot::channel();
        let (attempt, told, generation) = {
            let mut session = self.session.lock().await;
            if self.is_retired() {
                return Err(AccountError::Failed(RETIRED.into()));
            }
            // Started under the lock, as `begin` starts a sign-in: a cancel, a sign-out or a
            // switch of the mode that comes while Microsoft is asked for a device code waits
            // for the start, and then ends what it started.
            let (attempt, told) = start(self.oauth_client(&registration, self.sign_in_scope(), client_secret))
                .await
                .map_err(|failure| AccountError::Failed(failure.said(self.service).to_string()))?;
            // One sign-in at a time: the one waiting for its tokens gives way to this one,
            // and a sign-in of a signed-out account leaves it signed out, as a cancel does.
            session.generation += 1;
            if let Some(previous) = session.cancel.replace(cancel_tx) {
                let _ = previous.send(());
            }
            self.state.update(|s| {
                if s.state == SignInState::SigningIn {
                    s.state = SignInState::SignedOut;
                }
                s.clear_error();
            });
            (attempt, told, session.generation)
        };
        let oauth = attempt.oauth().clone();
        let attempt = SignInAttempt { attempt, cancel: cancel_rx, generation };
        let this = Arc::clone(self);
        crate::task_start::task(async move { this.finish_app_registration_change(attempt, registration, oauth).await });
        Ok(Some(told))
    }

    /// The tokens of a change of registration, and what they lead to. `oauth` is the
    /// client the sign-in was made with: the one every refresh uses once the change is made.
    async fn finish_app_registration_change(&self, attempt: SignInAttempt, registration: AppRegistration, oauth: OAuthClient) {
        let generation = attempt.generation;
        match self.complete_sign_in(attempt).await {
            Ok((tokens, browser)) => self.commit_app_registration(generation, registration, oauth, tokens, browser).await,
            Err(failure) => self.abort_app_registration_change(generation, AppRegistrationFailure::Failed(failure), None).await,
        }
    }

    /// The change of registration, once its token response is in: taken only for the drive
    /// `config.toml` records for the account (`GET /me/drive` with the new token). Then, in one
    /// step under the token manager's refresh lock (`TokenManager::replace_client`), so that
    /// no refresh runs with a refresh token of one registration and the client of the other:
    /// `client_id`, `tenant` and `login_hint` written to `config.toml`; the new refresh token
    /// stored, or `config.toml` written back when the secret store does not take it; the new client
    /// and token in use. Then the account takes the registration, is signed in, and what the
    /// sign-in granted decides its mode. Anything else changes nothing but `LastError`.
    /// `browser`, a sign-in in the browser's, is told which it was; a change that is dropped
    /// says nothing.
    async fn commit_app_registration(
        &self,
        generation: u64,
        registration: AppRegistration,
        oauth: OAuthClient,
        tokens: TokenResponse,
        browser: Option<Answer>,
    ) {
        let asked = oauth.scope();
        let SignedIn { tokens, refresh_token, identity } = match attempt::confirm(tokens, self.service, &self.endpoints, &self.http).await {
            Ok(signed_in) => signed_in,
            Err(failure) => {
                return self.abort_app_registration_change(generation, AppRegistrationFailure::Failed(failure), browser).await
            }
        };
        let session = self.session.lock().await;
        if session.generation != generation || self.is_retired() {
            return;
        }
        let who = self.who();
        let refusal = match self.config.current() {
            Some(config) => registration_change_refusal(&config, &self.id, &identity.drive, &who),
            None => Some(AppRegistrationFailure::ConfigUnreadable),
        };
        if let Some(why) = refusal {
            drop(session);
            return self.abort_app_registration_change(generation, why, browser).await;
        }
        if let Some(email) = &identity.email {
            self.secrets.describe(email);
        }
        let email = identity.email.clone().unwrap_or_default();
        let write = || {
            // The check again, and the write it allows, in one step.
            self.config.update(|config| {
                if let Some(why) = registration_change_refusal(config, &self.id, &identity.drive, &who) {
                    return Err(why);
                }
                let mine = config.account_mut(&self.id).expect("checked above");
                let before = (mine.app_registration(), mine.login_hint.clone());
                mine.set_app_registration(&registration);
                if !email.is_empty() {
                    mine.login_hint = email.clone();
                }
                Ok(before)
            })
        };
        let undo = |(before, login_hint): &(AppRegistration, String)| {
            let written_back = self.config.update_account(&self.id, |mine| {
                mine.set_app_registration(before);
                mine.login_hint = login_hint.clone();
                Ok::<_, ConfigError>(())
            });
            if let Err(e) = written_back {
                tracing::error!(
                    "the account {:?} keeps its app registration, but config.toml cannot be written back to it: {e}",
                    self.id
                );
            }
        };
        if let Err(why) = self.tokens.replace_client(oauth, &refresh_token, &tokens, write, undo).await {
            drop(session);
            return self.abort_app_registration_change(generation, why, browser).await;
        }
        // What the sign-in granted, and the drive it reached, decide the mode (§10), said with
        // `signed-in`. Neither is on the bus by itself.
        self.record_live_drive(identity.drive.as_str());
        self.record_granted(asked, &tokens.granted(asked));
        self.update_with_mode(|s| {
            s.registration = registration;
            s.registration_changes += 1;
            s.state = SignInState::SignedIn;
            s.clear_error();
        });
        drop(session);
        if let Some(browser) = browser {
            browser.say(CHANGED);
        }
        tracing::info!("the account {:?} signs in with another app registration now", self.id);
        self.refresh_account_info().await;
    }

    /// A change of registration that did not go through: `LastError` says why, and nothing
    /// else changes. Only for the current attempt; a cancel says nothing. `browser`, when it
    /// still waits for its answer, is told the same.
    async fn abort_app_registration_change(&self, generation: u64, failure: AppRegistrationFailure, browser: Option<Answer>) {
        let session = self.session.lock().await;
        if session.generation != generation || failure == AppRegistrationFailure::Failed(SignInFailure::Cancelled) {
            return;
        }
        let trouble = AccountTrouble::AppRegistration(failure);
        if let Some(browser) = browser {
            browser.say(&trouble.said(self.service).to_string());
        }
        self.state.update(|s| s.set_error(trouble));
    }
}

/// Why a change of registration whose sign-in reached `drive` is refused, if it is: the
/// drive must be the one recorded for the account. Another organization or another Microsoft
/// account is another cloud, which a change never makes of an account.
fn registration_change_refusal(config: &Config, id: &AccountId, drive: &DriveId, who: &str) -> Option<AppRegistrationFailure> {
    let Some(mine) = config.account(id) else { return Some(AppRegistrationFailure::Removed) };
    match &mine.drive_id {
        None => Some(AppRegistrationFailure::DriveNotKnown),
        Some(recorded) if recorded != drive => Some(AppRegistrationFailure::OtherCloud { who: who.to_owned() }),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests;
