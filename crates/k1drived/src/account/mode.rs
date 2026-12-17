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

    /// [`set_mode`](Self::set_mode) to read-write: the sign-in it needs, which `start` starts.
    async fn switch_to_read_write<A>(
        self: &Arc<Self>,
        start: impl AsyncFnOnce(OAuthClient) -> Result<(Attempt, A), SignInFailure>,
    ) -> Result<Option<A>, ModeError> {
        // An account that waits to switch to read-only is read-write still: the wish is taken back, and no sign-in is needed.
        if self.keeps_read_only_wish() {
            self.take_read_only_wish_back().await?;
            return Ok(None);
        }
        let not_signed_in = || ModeError::NotSignedIn("sign in first; then switch the account to read-write".into());
        let snapshot = self.state.get();
        if snapshot.state != SignInState::SignedIn {
            return Err(not_signed_in());
        }
        if snapshot.mode == Mode::ReadWrite {
            return Ok(None);
        }
        // The sign-in is taken only for the account's recorded drive: with none recorded it
        // could only fail, after the trip through the browser. So the drive is asked for now,
        // and the switch refused before any URL when it cannot be recorded.
        if self.config.account(&self.id).is_some_and(|mine| mine.drive_id.is_none()) {
            if let Err(e) = self.learn_drive().await {
                return Err(ModeError::Failed(format!("{} ({e})", super::drive_not_known(self.service))));
            }
        }
        // Read before the lock: the secret store may prompt the user to unlock it.
        let client_secret = self.kept_client_secret().await.map_err(ModeError::Failed)?;
        let (cancel_tx, cancel_rx) = oneshot::channel();
        let (attempt, told, generation) = {
            let mut session = self.session.lock().await;
            // Asked again under the lock: a sign-out and a new sign-in in the
            // meantime must not have their attempt cancelled by this switch.
            if self.state.get().state != SignInState::SignedIn {
                return Err(not_signed_in());
            }
            // A change of the app registration that went through meanwhile: this sign-in, of
            // the registration before, cannot be taken.
            if self.state.get().registration != snapshot.registration {
                return Err(ModeError::Failed(REGISTRATION_CHANGED.into()));
            }
            // In the browser, pinned to this account (`authorize_url`): the password asked for
            // again, its email filled in, so that a browser signed in to another account cannot
            // consent for it. A device code cannot be pinned; another account's drive is
            // refused all the same once the tokens come (`read_write_refusal`). Started under
            // the lock, as `begin` starts a sign-in: a switch to read-only or a cancel that
            // comes while Microsoft is asked for a device code waits for the start, and then
            // ends what it started.
            let (attempt, told) = start(self.oauth_client(&snapshot.registration, Mode::ReadWrite, client_secret))
                .await
                .map_err(|failure| ModeError::Failed(failure.said(self.service).to_string()))?;
            // A switch still waiting for its tokens gives way to this one.
            session.generation += 1;
            if let Some(previous) = session.cancel.replace(cancel_tx) {
                let _ = previous.send(());
            }
            self.state.update(|s| s.clear_error());
            (attempt, told, session.generation)
        };
        let attempt = SignInAttempt { attempt, cancel: cancel_rx, generation };
        let this = Arc::clone(self);
        crate::task_start::task(async move { this.finish_read_write(attempt).await });
        Ok(Some(told))
    }

    /// The tokens of a switch to read-write, and what they lead to.
    async fn finish_read_write(&self, attempt: SignInAttempt) {
        let (generation, asked) = (attempt.generation, attempt.attempt.scope());
        match self.complete_sign_in(attempt).await {
            Ok((tokens, browser)) => self.commit_read_write(generation, asked, tokens, browser).await,
            Err(failure) => self.abort_read_write(generation, ReadWriteFailure::Failed(failure), None).await,
        }
    }

    /// The switch to read-write, once its token response is in: only a grant of
    /// `Files.ReadWrite`, for this account's own drive (`GET /me/drive` with the new token),
    /// is taken. Then the refresh token is stored, the new token
    /// cached and what it was granted recorded, and only then `mode = "read-write"` written
    /// and the mode worked out again. Anything else changes nothing but
    /// `LastError`. `browser`, a sign-in in the browser's, is told which it was; a switch that
    /// is dropped says nothing.
    async fn commit_read_write(&self, generation: u64, asked: &'static str, tokens: TokenResponse, browser: Option<Answer>) {
        let granted = tokens.granted(asked);
        if !(self.scopes().grants_writes)(&granted) {
            return self.abort_read_write(generation, ReadWriteFailure::NotGranted { granted }, browser).await;
        }
        let SignedIn { tokens, refresh_token, identity } = match attempt::confirm(tokens, self.service, &self.endpoints, &self.http).await {
            Ok(signed_in) => signed_in,
            Err(failure) => {
                let failure = match failure {
                    SignInFailure::NoRefreshToken => ReadWriteFailure::NoRefreshToken,
                    SignInFailure::Unidentified { detail } => ReadWriteFailure::Unidentified { detail },
                    other => ReadWriteFailure::Failed(other),
                };
                return self.abort_read_write(generation, failure, browser).await;
            }
        };
        let session = self.session.lock().await;
        if session.generation != generation || self.is_retired() || self.state.get().state != SignInState::SignedIn {
            return;
        }
        let who = self.who();
        let now = self.config.current();
        let refusal = match &now {
            Some(config) => read_write_refusal(config, &self.id, &identity.drive, &who),
            None => Some(ReadWriteFailure::ConfigUnreadable),
        };
        if let Some(why) = refusal {
            drop(session);
            return self.abort_read_write(generation, why, browser).await;
        }
        // The token first: one that can write, for this very drive, is harmless under a
        // read-only mode (every refresh asks for Files.Read then), and the mode is written
        // only once it is stored.
        if let Err(e) = self.secrets.store(&refresh_token).await {
            drop(session);
            return self.abort_read_write(generation, ReadWriteFailure::NotStored { detail: e.to_string() }, browser).await;
        }
        // All with the token manager's refresh lock held: no refresh can run between recording the
        // grant and caching the new token, so none can record its narrower grant over it. The
        // grant and the drive are recorded before config.toml says read-write, so
        // a crash in between finds them; the new token is cached only once it does, and the
        // mode is worked out again under the same hold.
        let email = identity.email.clone().unwrap_or_default();
        let written = self
            .tokens
            .commit_as(&tokens, asked, || {
                self.record_granted(asked, &granted);
                self.record_live_drive(identity.drive.as_str());
                // The check again, and the write it allows, in one step.
                let written = self.config.update(|config| match read_write_refusal(config, &self.id, &identity.drive, &who) {
                    Some(why) => Err(why),
                    None => {
                        let mine = config.account_mut(&self.id).expect("checked above");
                        mine.mode = Mode::ReadWrite;
                        if !email.is_empty() {
                            mine.login_hint = email.clone();
                        }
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
            .await;
        if let Err(why) = written {
            drop(session);
            return self.abort_read_write(generation, why, browser).await;
        }
        if let Some(browser) = browser {
            browser.say(&format!("{who} can change files in {} now.", self.service.name()));
        }
        tracing::info!("the account {:?} is read-write now", self.id);
    }

    /// A switch to read-write that did not go through: `LastError` says why, and nothing
    /// else changes — the account stays signed in, read-only. Only for the current attempt;
    /// a cancel says nothing. `browser`, when it still waits for its answer, is told the
    /// same.
    async fn abort_read_write(&self, generation: u64, failure: ReadWriteFailure, browser: Option<Answer>) {
        let session = self.session.lock().await;
        if session.generation != generation || failure == ReadWriteFailure::Failed(SignInFailure::Cancelled) {
            return;
        }
        let trouble = AccountTrouble::ReadWrite(failure);
        if let Some(browser) = browser {
            browser.say(&trouble.said(self.service).to_string());
        }
        self.state.update(|s| s.set_error(trouble));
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

    /// `TokenExport.ReadOnly` (`docs/design/desktop.md` §2.5; `docs/developing.md`, "Exporting an
    /// access token"): a token that can change nothing, whatever the
    /// account's mode.
    #[cfg(feature = "dev-tools")]
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub(crate) async fn read_only_token(&self) -> Result<String, AuthError> {
        self.tokens.read_only_token().await
    }

    /// `TokenExport.ReadWrite`, for the test-account harness only (`docs/design/desktop.md` §2.5,
    /// `docs/design/writes.md` §8.1; `docs/developing.md`, "Exporting an access token"):
    /// refused `WritesNotAllowed` unless `write_test_drive_ids` lists the account's drive, and
    /// `ModeNotGranted` unless the account is read-write and its token carries
    /// `Files.ReadWrite`. The token itself is then asked which drive it reaches
    /// (`GET /me/drive`): another than the listed one refuses it
    /// `WritesNotAllowed`, and turns the account read-only.
    #[tracing::instrument(parent = &self.span, target = "k1drive_account", level = "error", skip_all)]
    pub async fn read_write_token(&self) -> Result<String, ModeError> {
        self.refuse_while_waiting().map_err(ModeError::Failed)?;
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

/// Why a switch to read-write that reached `drive` is refused, if it is: the drive must be
/// the account's own: a sign-in as someone else changes nothing. Nothing else is asked of it.
/// An account with no drive recorded (the switch records one before its sign-in begins, so
/// only a `config.toml` that lost it since) has none to compare with, and is told that.
fn read_write_refusal(config: &Config, id: &AccountId, drive: &DriveId, who: &str) -> Option<ReadWriteFailure> {
    let Some(mine) = config.account(id) else { return Some(ReadWriteFailure::Removed) };
    let Some(recorded) = &mine.drive_id else {
        return Some(ReadWriteFailure::DriveNotKnown);
    };
    if recorded != drive {
        return Some(ReadWriteFailure::OtherAccount { who: who.to_owned() });
    }
    None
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

/// What a switch to read-write is refused with when the account's app registration changed
/// while it was being started: its sign-in was made for the registration before.
const REGISTRATION_CHANGED: &str = "the account's app registration changed meanwhile; switch it to read-write again";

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
