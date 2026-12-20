use super::*;

impl AccountService {
    /// `Account.SetMode` (`docs/design/accounts.md` §10): switches the account to `mode` — `read-only` or
    /// `read-write` — and answers the URL of the sign-in the switch needs, empty when it
    /// needs none.
    ///
    /// - **To read-write**: any account may be, whatever its drive: it is the user's choice.
    ///   Refused `NotSignedIn` unless the account is signed
    ///   in, and `Failed` when it has no drive recorded and the service does not say now which one
    ///   it is. Nothing is written yet: a sign-in asking for `Files.ReadWrite` begins, and only
    ///   when its token response grants that — for this account's own drive —
    ///   are the refresh token stored and `mode = "read-write"` written; the
    ///   folder then follows `Mode`. A cancelled, refused or failed sign-in changes nothing
    ///   and says why in `LastError`; the account stays signed in, read-only. An account
    ///   read-write already needs no sign-in.
    /// - **To read-only**, by what is unsent ([`decide_read_only_switch`]):
    ///   - nothing unsent, or `force`: the switch is made at once, in ONE order, forced
    ///     or not: `mode = "read-only"` written to `config.toml` and the wish forgotten;
    ///     the mode worked out again (`recompute_mode`: the snapshot says read-only from
    ///     here on, so the folder's watch of the mode cannot turn the folder back); the folder told
    ///     to hold what is unsent and to take no change, and awaited
    ///     (`AccountFolder::hold_unsent_changes`); THEN the token that could write
    ///     dropped, and the next refresh
    ///     asks for `Files.Read`, a subset of the grant: no sign-in. What was unsent
    ///     stays here, not sent and not lost, and is sent when the account is read-write
    ///     again. Nothing is dropped;
    ///   - something unsent, not forced: NOT refused, and not to be asked a second time.
    ///     The wish is kept ([`keep_read_only_wish`](Self::keep_read_only_wish)); the
    ///     account stays read-write, the folder goes on taking and sending changes, and
    ///     when its plan finds nothing unsent the switch is made by itself
    ///     ([`switch_to_read_only_when_sent`](Self::switch_to_read_only_when_sent)).
    ///     Until then `Account.Mode` reads `read-write` and `LastError` carries
    ///     `AccountSnapshot::read_only_wish`. Asked again with `force` it switches at once;
    ///   - a switch to read-write still waiting for its tokens is given up.
    /// - **To read-write while a wish for read-only is kept**: the wish is taken back
    ///   ([`take_read_only_wish_back`](Self::take_read_only_wish_back)); no sign-in.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn set_mode(self: &Arc<Self>, mode: &str, force: bool) -> Result<String, ModeError> {
        let started = self.change_mode(mode, force, async |oauth| self.start_in_browser(oauth).await).await?;
        Ok(started.unwrap_or_default())
    }

    /// [`set_mode`](Self::set_mode), whose sign-in, when the switch needs one, is with a device
    /// code: the code, where to enter it and how long it works; `None` when it needs none.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn set_mode_with_device_code(self: &Arc<Self>, mode: &str, force: bool) -> Result<Option<UserCode>, ModeError> {
        self.offers_device_code().map_err(ModeError::Failed)?;
        self.change_mode(mode, force, async |oauth| Self::start_with_device_code(oauth).await).await
    }

    /// [`set_mode`](Self::set_mode), whose sign-in `start` starts: what it gave to tell the
    /// user, `None` when the switch needs no sign-in.
    async fn change_mode<A>(
        self: &Arc<Self>,
        mode: &str,
        force: bool,
        start: impl AsyncFnOnce(OAuthClient) -> Result<(Attempt, A), SignInFailure>,
    ) -> Result<Option<A>, ModeError> {
        let mode = Mode::parse(mode)
            .ok_or_else(|| ModeError::InvalidMode(format!("{mode:?} is not a mode: read-only or read-write")))?;
        if self.is_retired() {
            return Err(ModeError::Failed(RETIRED.into()));
        }
        self.refuse_while_waiting().map_err(ModeError::Failed)?;
        match mode {
            Mode::ReadWrite => self.switch_to_read_write(start).await,
            Mode::ReadOnly => self.switch_to_read_only(force).await.map(|()| None),
        }
    }

    /// [`set_mode`](Self::set_mode) to read-write: the sign-in it needs, which `start` starts
    /// (`GrantRequest::Writes`).
    async fn switch_to_read_write<A>(
        self: &Arc<Self>,
        start: impl AsyncFnOnce(OAuthClient) -> Result<(Attempt, A), SignInFailure>,
    ) -> Result<Option<A>, ModeError> {
        // An account that waits to switch to read-only is read-write still: the wish is taken back, and no sign-in is needed.
        if self.keeps_read_only_wish() {
            self.take_read_only_wish_back().await?;
            return Ok(None);
        }
        let snapshot = self.state.get();
        if snapshot.state != SignInState::SignedIn {
            return Err(GrantRequest::Writes.not_signed_in());
        }
        if snapshot.mode == Mode::ReadWrite {
            return Ok(None);
        }
        if self.service.signs_in_with_password() {
            return self.allow_writes_with_password().await.map(|()| None);
        }
        self.begin_grant_request(GrantRequest::Writes, snapshot, start).await.map(Some)
    }

    /// The switch to read-write of an account that signs in with a password: it may do all the
    /// person may already, so there is nothing to sign in for. Taken, as every switch is, only
    /// for the account's own drive, which the service is asked for now.
    async fn allow_writes_with_password(&self) -> Result<(), ModeError> {
        let failed = |why: String| ModeError::Failed(format!("cannot switch to read-write now: {why}"));
        let password = self.tokens.access_token().await.map_err(|e| failed(e.to_string()))?;
        let drive = self.drive.read_drive_id().await.map_err(|e| failed(e.to_string()))?;
        self.record_drive(&drive).map_err(failed)?;
        let _session = self.session.lock().await;
        if self.is_retired() || self.state.get().state != SignInState::SignedIn {
            return Err(GrantRequest::Writes.not_signed_in());
        }
        let (asked, who) = (self.scopes().read_write, self.who());
        // Under the refresh lock, for the reason `commit_grant_request` gives.
        self.tokens
            .commit_as(&k1drive_oauth::oauth_client::TokenResponse::of_password(password), asked, || {
                self.record_granted(asked, asked);
                self.record_live_drive(drive.as_str());
                let written = self.config.update(|config| match grant_request::grant_refusal(config, &self.id, &drive, &who) {
                    Some(why) => Err(why),
                    None => {
                        config.account_mut(&self.id).expect("checked above").mode = Mode::ReadWrite;
                        Ok(())
                    }
                });
                self.update_with_mode(|s| {
                    if written.is_ok() {
                        s.clear_error();
                    }
                });
                written
            })
            .await
            .map_err(|failure| ModeError::Failed(AccountTrouble::Grant { request: GrantRequest::Writes, failure }.said(self.service).to_string()))?;
        tracing::info!("the account {:?} is read-write now", self.id);
        Ok(())
    }

    /// Keeps the user's wish for read-only until nothing is unsent: written to
    /// `config.toml` beside the mode (`[accounts] read_only_wanted = true`, so that it
    /// survives a restart of the daemon: at its start the account shows the wish again
    /// and the folder's first plan with nothing unsent makes the switch), and shown
    /// (`AccountSnapshot::read_only_wish`: `recompute_mode` keeps it while
    /// the wish stands and leaves its count as it is; the count is written by
    /// `FolderAccount::tell_unsent_count`, which the folder's plan calls after every
    /// plan). The account's mode does not change. The ONE keeper of the wish is the
    /// account: it holds the token the switch gives up. Called by
    /// [`switch_to_read_only`](Self::switch_to_read_only) under `session`.
    async fn keep_read_only_wish(&self, unsent: u64) -> Result<(), ModeError> {
        self.config
            .update_account(&self.id, |account| {
                account.read_only_wanted = true;
                Ok::<_, ConfigError>(())
            })
            .map_err(|e| ModeError::Failed(format!("cannot save the configuration: {e}")))?;
        // Said with the count just read; the mode worked out again keeps the wish while it
        // stands.
        self.update_with_mode(|s| s.read_only_wish = Some(state::ReadOnlyWish { unsent }));
        tracing::info!("the account {:?} switches to read-only once its {unsent} unsent change(s) are sent", self.id);
        Ok(())
    }

    /// Whether the account keeps a wish for read-only (`read_only_wanted` in `config.toml`,
    /// read now). Called by [`set_mode`](Self::set_mode) to read-write, which then only
    /// takes the wish back.
    fn keeps_read_only_wish(&self) -> bool {
        self.config.current().and_then(|config| config.account(&self.id).map(|account| account.read_only_wanted)).unwrap_or(false)
    }

    /// Takes the wish for read-only back: `read_only_wanted` off `config.toml`, and no
    /// wish shown. The account is read-write as it was; nothing else changes. Nothing for an
    /// account that keeps no wish. Called by [`set_mode`](Self::set_mode) to read-write.
    async fn take_read_only_wish_back(&self) -> Result<(), ModeError> {
        if !self.keeps_read_only_wish() {
            return Ok(());
        }
        self.config
            .update_account(&self.id, |account| {
                account.read_only_wanted = false;
                Ok::<_, ConfigError>(())
            })
            .map_err(|e| ModeError::Failed(format!("cannot save the configuration: {e}")))?;
        // What is shown goes with the wish.
        self.recompute_mode();
        tracing::info!("the account {:?} stays read-write: the wish for read-only is taken back", self.id);
        Ok(())
    }

    /// The folder's plan counted nothing unsent (`FolderAccount::tell_unsent_count(0)`): an
    /// account that keeps a wish for read-only switches now, as a forced switch does and
    /// in its order ([`set_mode`](Self::set_mode)): `config.toml`, the mode worked out
    /// again, the folder told and awaited (`AccountFolder::hold_unsent_changes`, which
    /// answers how many are unsent at that moment), then the token. A change made here between the plan's
    /// reading and the hold stays here unsent, under the hold, as after a forced switch:
    /// the switch is not put off again for it. Nothing for an account with no wish.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn switch_to_read_only_when_sent(&self) {
        // The mode is written only while the wish still stands, in the one update of `config.toml` that forgets it:
        // a wish the user took back a moment ago switches nothing.
        let written = self.config.update_account(&self.id, |account| {
            if !account.read_only_wanted || account.mode != Mode::ReadWrite {
                return Ok::<_, ConfigError>(false);
            }
            account.mode = Mode::ReadOnly;
            account.read_only_wanted = false;
            Ok(true)
        });
        match written {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                tracing::warn!("the account {:?} could not switch to read-only though nothing is unsent; its wish stands: {error}", self.id);
                return;
            }
        }
        let uploads = crate::panic::lock(&self.uploads).as_ref().and_then(Weak::upgrade);
        self.end_switch_to_read_only(uploads).await;
    }

    /// [`set_mode`](Self::set_mode) to read-only.
    async fn switch_to_read_only(&self, force: bool) -> Result<(), ModeError> {
        {
            // A switch to read-write still waiting for its browser is given up. Signing in has
            // its own attempt, which this leaves alone: the state is asked under the lock.
            let mut session = self.session.lock().await;
            if self.state.get().state == SignInState::SignedIn {
                session.generation += 1;
                if let Some(cancel) = session.cancel.take() {
                    let _ = cancel.send(());
                }
            }
        }
        let uploads = crate::panic::lock(&self.uploads).as_ref().and_then(Weak::upgrade);
        if self.configured_mode() == Mode::ReadOnly {
            // Read-only already: what was unsent at the switch waits here, under the folder's hold.
            // The folder is told again, forced or not: it holds already what was unsent, and nothing is dropped.
            self.recompute_mode();
            if let Some(uploads) = &uploads {
                uploads.hold_unsent_changes().await;
            }
            return Ok(());
        }
        if let Some(uploads) = &uploads {
            let pending = uploads.count_unsent_to_send().await;
            // Asked while something is unsent and not forced, the switch is neither made nor refused: the wish is kept, and the switch is made when the folder says nothing is unsent.
            if let ReadOnlySwitch::KeepWish { unsent } = decide_read_only_switch(pending, force) {
                return self.keep_read_only_wish(unsent).await;
            }
        }
        self.config
            .update_account(&self.id, |account| {
                account.mode = Mode::ReadOnly;
                // The wish is forgotten with the switch it asked for.
                account.read_only_wanted = false;
                Ok::<_, ConfigError>(())
            })
            .map_err(|e| ModeError::Failed(format!("cannot save the configuration: {e}")))?;
        self.end_switch_to_read_only(uploads).await;
        Ok(())
    }

    /// The rest of a switch to read-only once `config.toml` says so, in the one order of a switch, forced or not:
    /// the mode is worked out again, so that the snapshot says read-only before the folder is told and its
    /// watch of the mode cannot turn it back; the folder holds what is unsent and takes no change, awaited; and only then
    /// the token goes — at once, or when no request that changes the cloud is in flight any more.
    async fn end_switch_to_read_only(&self, uploads: Option<Arc<dyn AccountFolder>>) {
        self.recompute_mode();
        if let Some(uploads) = &uploads {
            let held = uploads.hold_unsent_changes().await;
            if held.is_request_in_flight {
                // A request that changes the cloud is still in flight: sent again under a token
                // that cannot write it would be refused, and the refusal kept on the file. The
                // token stays until the folder says none is. Nothing is shown of it: the account is
                // read-only already, and no wish waits.
                if let Some(service) = self.me.upgrade() {
                    // In a task of its own: the call that asked for the switch does not wait for a request that hangs.
                    // The folder by a weak reference: the wait keeps no folder alive.
                    let folder = Arc::downgrade(uploads);
                    crate::task_start::task(async move { service.give_write_token_up_when_sent(folder).await });
                }
                return;
            }
        }
        self.give_write_token_up().await;
    }

    /// The token that could write goes; the next one comes from a refresh that asks for
    /// `Files.Read` (`docs/design/writes.md` §2.3). The last step of a switch to read-only.
    async fn give_write_token_up(&self) {
        self.tokens.invalidate().await;
        self.recompute_mode();
        tracing::info!("the account {:?} is read-only now", self.id);
    }

    /// The end of a switch to read-only whose folder answered that a request that changes
    /// the cloud was still in flight: the folder is asked again
    /// (`AccountFolder::has_request_in_flight`, which holds no door of the folder), after a short wait
    /// ([`REQUEST_IN_FLIGHT_ASKED_AGAIN_AFTER`]), until it answers that none is, and only
    /// then the token goes ([`give_write_token_up`](Self::give_write_token_up)). The
    /// account is read-only meanwhile, and shows nothing of it. Ends without giving the
    /// token up when `config.toml` says read-write again (the user switched back), when
    /// the account is retired, and when the folder is gone — then nothing sends.
    async fn give_write_token_up_when_sent(&self, folder: Weak<dyn AccountFolder>) {
        loop {
            tokio::time::sleep(REQUEST_IN_FLIGHT_ASKED_AGAIN_AFTER).await;
            if self.is_retired() || self.configured_mode() != Mode::ReadOnly {
                self.recompute_mode();
                return;
            }
            // The folder was switched once; asked again, it only reads what runs.
            if !folder.upgrade().is_some_and(|folder| folder.has_request_in_flight()) {
                break;
            }
        }
        // Asked once more: the user may have switched back while the folder was asked.
        if self.configured_mode() == Mode::ReadOnly && !self.is_retired() {
            self.give_write_token_up().await;
        }
    }

    /// The account's recorded drive when `write_test_drive_ids` lists it, both from one
    /// reading of `config.toml` as it is now: the one thing the list decides.
    fn exportable_drive(&self) -> Option<DriveId> {
        let config = self.config.current()?;
        let drive = config.account(&self.id)?.drive_id.clone()?;
        config.read_write_export_allowed(&drive).then_some(drive)
    }

    /// `TokenExport.ReadOnly` (`docs/design/desktop.md` §2.5; refused for an account that signs in
    /// with a password, which is no token of an hour and opens the whole account; `docs/developing.md`, "Exporting an
    /// access token"): a token that can change nothing, whatever the
    /// account's mode.
    #[cfg(feature = "dev-tools")]
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn read_only_token(&self) -> Result<String, AuthError> {
        if self.service.signs_in_with_password() {
            return Err(AuthError::Transient(PASSWORD_NOT_EXPORTED.into()));
        }
        self.tokens.read_only_token().await
    }

    /// `TokenExport.ReadWrite`, for the test-account harness only (`docs/design/desktop.md` §2.5,
    /// `docs/design/writes.md` §8.1; `docs/developing.md`, "Exporting an access token"):
    /// refused `WritesNotAllowed` for an account that runs as a service that signs in with a
    /// password, whatever `config.toml` says now, and unless `write_test_drive_ids` lists the
    /// account's drive, and
    /// `ModeNotGranted` unless the account is read-write and its token carries
    /// `Files.ReadWrite`. The token itself is then asked which drive it reaches
    /// (`GET /me/drive`): another than the listed one refuses it
    /// `WritesNotAllowed`, and turns the account read-only.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn read_write_token(&self) -> Result<String, ModeError> {
        self.refuse_while_waiting().map_err(ModeError::Failed)?;
        // The service the account runs as, which never changes, decides: not what `config.toml`
        // says of it now.
        if self.service.signs_in_with_password() {
            return Err(ModeError::WritesNotAllowed(PASSWORD_NOT_EXPORTED.into()));
        }
        let Some(drive) = self.exportable_drive() else {
            return Err(ModeError::WritesNotAllowed(EXPORT_NOT_ALLOWED.into()));
        };
        let not_granted = || ModeError::ModeNotGranted("this account is read-only: switch it to read-write first".into());
        if self.mode() != Mode::ReadWrite {
            return Err(not_granted());
        }
        let token = match self.tokens.access_token_and_scope().await {
            Ok((token, scope)) if (self.scopes().grants_writes)(&scope) => token,
            Ok(_) => return Err(not_granted()),
            Err(AuthError::SignedOut) => return Err(ModeError::NotSignedIn("nobody is signed in".into())),
            Err(e) => return Err(ModeError::Failed(e.to_string())),
        };
        let live = self
            .drive_of_token(&token)
            .read_drive_id()
            .await
            .map_err(|e| ModeError::Failed(format!("cannot check which drive the token reaches: {e}")))?;
        self.record_live_drive(live.as_str());
        if drive != live {
            self.recompute_mode();
            return Err(ModeError::WritesNotAllowed(format!(
                "the account's token reaches drive {live}, not drive {drive}, which config.toml records \
                 and write_test_drive_ids lists; it is not handed out, and the account runs read-only",
                live = live.as_str(),
                drive = drive.as_str()
            )));
        }
        Ok(token)
    }
}

/// Why the account may not write to the cloud now (`docs/design/accounts.md` §10), from
/// `standing`, what `config.toml` says of its mode and drive (`ConfigStore::write_standing`;
/// `None` when the file cannot be read), what its last token was granted, and the drive that
/// token was last seen to reach (empty while none was). Pure: the one decision of it, which
/// the account's mode, `LastError` and the folder's hold on sending all take. `None` when it
/// may write, and for an account `config.toml` says is read-only: that is the user's choice,
/// no refusal. Otherwise the first that holds:
///
/// - `config.toml` cannot be read: whatever it said, nothing is written (fail closed);
/// - it records no drive for the account;
/// - the token reaches another drive than the recorded one. Before a grant that cannot
///   write: signing in again cannot cure it;
/// - the token was not granted `Files.ReadWrite`. Before a drive not seen yet: a sign-in
///   that grants writes also sees the drive, and no wait does;
/// - which drive the token reaches has not been seen yet.
///
/// The account runs read-write exactly when `config.toml` says so and this is `None`.
pub(crate) fn decide_writes_refusal(standing: Option<&WriteStanding>, granted_scopes: &str, live_drive: &str) -> Option<WritesRefusal> {
    let Some(standing) = standing else { return Some(WritesRefusal::ConfigUnreadable) };
    if standing.mode == Mode::ReadOnly {
        return None;
    }
    let Some(recorded) = &standing.recorded_drive else { return Some(WritesRefusal::NoDriveRecorded) };
    if !live_drive.is_empty() && *recorded != live_drive {
        return Some(WritesRefusal::DriveMismatch { live: live_drive.to_owned(), recorded: recorded.as_str().to_owned() });
    }
    if !(crate::cloud_service::access_scopes(standing.service).grants_writes)(granted_scopes) {
        return Some(WritesRefusal::SignInToWrite);
    }
    if live_drive.is_empty() {
        return Some(WritesRefusal::DriveNotSeen);
    }
    None
}

/// How long the account waits before it asks its folder again whether a request that
/// changes the cloud is still in flight (the folder's own wait for it is bounded, and comes
/// on top). A guess.
const REQUEST_IN_FLIGHT_ASKED_AGAIN_AFTER: Duration = Duration::from_secs(5);

/// What a switch to read-only does, by what is unsent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadOnlySwitch {
    /// Made at once: nothing is unsent, or the user forced it. `unsent` is what stays
    /// here under the hold.
    SwitchNow { unsent: u64 },
    /// Not made yet: the wish is kept, and the switch is made when nothing is unsent.
    KeepWish { unsent: u64 },
}

/// Whether a switch to read-only asked with `unsent` changes unsent is made now. Pure:
/// `SwitchNow` with nothing unsent and whenever `is_forced`; else `KeepWish`.
pub(crate) fn decide_read_only_switch(unsent: u64, is_forced: bool) -> ReadOnlySwitch {
    if is_forced || unsent == 0 {
        ReadOnlySwitch::SwitchNow { unsent }
    } else {
        ReadOnlySwitch::KeepWish { unsent }
    }
}

#[cfg(test)]
mod tests;
