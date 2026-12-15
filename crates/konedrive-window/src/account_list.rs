//! The accounts the daemon has, in its order, and what the window does with them as a whole:
//! [`AccountList`]. It holds an [`AccountRecord`] per account, the one shown, the adding of a
//! OneDrive under way, the removal under way, and what `org.konedrive.Accounts` says.

use konedrive_dbus::account_label::{self, LabelProblem, LABEL_MAX_CHARACTERS};
use konedrive_dbus::version::short;
use zbus::zvariant::OwnedObjectPath;

use crate::account_connection::AccountEvent;
use crate::account_record::{AccountRecord, Effects};
use crate::app_registration::AppRegistration;
use crate::daemon_connection::{Call, DaemonCall, DaemonEvent, ManualProxy};
use crate::properties::{take, Properties};
use crate::sign_in_wait::{FailedSignIn, ServiceBuild, SignInEnd, SignInRequest, SignInStep, SignInWait};

/// What a change of the list asks for.
#[derive(Debug, Default, PartialEq)]
pub struct ListEffects {
    pub calls: Vec<Call>,
    /// A page to open in the browser.
    pub open: Option<String>,
    /// An account was added: it is shown, with the dialog that picks its folder.
    pub added: Option<OwnedObjectPath>,
    /// The id of the account chosen, to keep in konedriverc.
    pub remember: Option<String>,
}

impl ListEffects {
    fn of(path: &OwnedObjectPath, effects: Effects) -> Self {
        Self {
            calls: effects.calls.into_iter().map(|call| Call::Account(path.clone(), call)).collect(),
            open: effects.open,
            added: None,
            remember: None,
        }
    }

    fn call(call: DaemonCall) -> Self {
        Self { calls: vec![Call::Daemon(call)], ..Self::default() }
    }

    fn and(mut self, other: ListEffects) -> Self {
        self.calls.extend(other.calls);
        self.open = other.open.or(self.open);
        self.added = other.added.or(self.added);
        self.remember = other.remember.or(self.remember);
        self
    }
}

/// The accounts, the one shown, and what is under way for them as a whole.
/// The manual proxy as it is edited in Settings ([`AccountList::manual_proxy_edit`]); what is
/// typed is the page's.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ManualProxyEdit {
    /// Its Save was sent and is not answered yet: Save and Cancel wait.
    pub is_saving: bool,
    /// Why the service refused its last Save, shown above it; empty for none.
    pub refusal: String,
}

#[derive(Debug, Clone)]
pub struct AccountList {
    /// `Accounts` answered, and its owner has not left since.
    pub service_available: bool,
    build_known: bool,
    daemon_version: String,
    daemon_commit: String,
    /// This build's version and commit.
    version: String,
    commit: String,

    pub pause_on_metered: bool,
    pub on_battery: String,
    /// `Accounts.Proxy`: `system`, `none` or `manual`.
    pub proxy: String,
    /// `Accounts.ProxyAddress`: the manual proxy's address kept; empty for none.
    pub proxy_address: String,
    /// `Accounts.ProxyUserName`: the user name the manual proxy is logged in with; empty for
    /// none.
    pub proxy_user_name: String,
    /// `Accounts.SecretStore`: where the proxy's password is kept, `secret-service` or `files`.
    pub secret_store: String,
    /// The manual proxy is being edited in Settings: from Edit, or from Manual chosen with
    /// none kept, until a Save goes through or Cancel. Settings shows Manual meanwhile,
    /// whatever `proxy` says.
    pub manual_proxy_edit: Option<ManualProxyEdit>,
    /// `Accounts.NewerRelease`: a release newer than the service, its version and its page;
    /// both empty for none.
    pub newer_release: (String, String),
    /// Trouble that belongs to no account.
    pub last_error: String,
    /// What the last change of a setting could not do.
    pub action_error: String,

    records: Vec<AccountRecord>,
    /// The account shown.
    current: Option<OwnedObjectPath>,
    /// The id kept in konedriverc: shown whenever it is there.
    remembered: String,

    attempt: u64,
    /// The adding of a OneDrive under way.
    pub adding: Option<SignInWait>,
    /// The last adding, when it added nothing and not by the user's cancel.
    pub failed_sign_in: Option<FailedSignIn>,

    /// The account being removed: one at a time.
    pub removing: Option<OwnedObjectPath>,
    /// The account whose removal was refused, and why.
    pub remove_failed: Option<OwnedObjectPath>,
    pub remove_error: String,
}

impl AccountList {
    /// No account yet; `remembered` is the id kept in konedriverc, `version` and `commit` this
    /// build's.
    pub fn new(remembered: String, version: &str, commit: &str) -> Self {
        Self {
            service_available: false,
            build_known: false,
            daemon_version: String::new(),
            daemon_commit: String::new(),
            version: version.to_owned(),
            commit: commit.to_owned(),
            pause_on_metered: true,
            on_battery: "power-saver".to_owned(),
            proxy: "system".to_owned(),
            proxy_address: String::new(),
            proxy_user_name: String::new(),
            secret_store: "secret-service".to_owned(),
            manual_proxy_edit: None,
            newer_release: Default::default(),
            last_error: String::new(),
            action_error: String::new(),
            records: Vec::new(),
            current: None,
            remembered,
            attempt: 0,
            adding: None,
            failed_sign_in: None,
            removing: None,
            remove_failed: None,
            remove_error: String::new(),
        }
    }

    pub fn records(&self) -> &[AccountRecord] {
        &self.records
    }

    pub fn record(&self, path: &str) -> Option<&AccountRecord> {
        self.records.iter().find(|record| record.path.as_str() == path)
    }

    pub fn record_mut(&mut self, path: &str) -> Option<&mut AccountRecord> {
        self.records.iter_mut().find(|record| record.path.as_str() == path)
    }

    pub fn records_mut(&mut self) -> impl Iterator<Item = &mut AccountRecord> {
        self.records.iter_mut()
    }

    /// The account shown.
    pub fn current(&self) -> Option<&AccountRecord> {
        self.current.as_ref().and_then(|path| self.record(path.as_str()))
    }

    pub fn current_mut(&mut self) -> Option<&mut AccountRecord> {
        let path = self.current.clone()?;
        self.record_mut(path.as_str())
    }

    /// The account at `path` acts, giving `effects`.
    pub fn effects_of(path: &OwnedObjectPath, effects: Effects) -> ListEffects {
        ListEffects::of(path, effects)
    }

    /// "Version 0.3.99 · commit 5254595": this build's. Two builds of `main` between releases
    /// have one version; the commit tells them apart.
    pub fn version_line(&self) -> String {
        format!("Version {} · commit {}", self.version, short(&self.commit))
    }

    /// The running service is another build: installed, not restarted. Empty otherwise. It names
    /// the service's version, or its commit when the version is this build's.
    pub fn daemon_build_mismatch(&self) -> String {
        if !self.service_available || self.service_build() == ServiceBuild::Same {
            return String::new();
        }
        if self.daemon_version.is_empty() {
            return "Service: an older version — restart it to use this version".to_owned();
        }
        if self.daemon_version == self.version {
            return format!("Service: commit {} — restart it to use this version", short(&self.daemon_commit));
        }
        format!("Service: {} — restart it to use this version", self.daemon_version)
    }

    /// Whether the service is this window's build; one not heard from yet counts as the same.
    fn service_build(&self) -> ServiceBuild {
        if self.build_known && (self.daemon_version != self.version || self.daemon_commit != self.commit) {
            ServiceBuild::Other
        } else {
            ServiceBuild::Same
        }
    }

    /// Takes one event of `Accounts` or of the daemon's owner.
    pub fn apply_daemon(&mut self, event: DaemonEvent) -> ListEffects {
        match event {
            DaemonEvent::Fetched(Err(_)) => {
                self.build_known = false;
                self.set_service_available(false)
            }
            DaemonEvent::Fetched(Ok(properties)) => {
                // A daemon from before Version and Commit has neither: another build.
                self.daemon_version.clear();
                self.daemon_commit.clear();
                take(&properties, "Version", &mut self.daemon_version);
                take(&properties, "Commit", &mut self.daemon_commit);
                self.build_known = true;
                let effects = self.apply_properties(&properties);
                effects.and(self.set_service_available(true))
            }
            DaemonEvent::Changed { properties, invalidated } => {
                let effects = self.apply_properties(&properties);
                if invalidated {
                    return effects.and(ListEffects::call(DaemonCall::Fetch));
                }
                effects
            }
            DaemonEvent::OwnerChanged(true) => {
                let mut effects = ListEffects::call(DaemonCall::Fetch);
                for record in &mut self.records {
                    let path = record.path.clone();
                    effects = effects.and(ListEffects::of(&path, record.fetch()));
                }
                effects
            }
            DaemonEvent::OwnerChanged(false) => {
                self.build_known = false;
                for record in &mut self.records {
                    record.service_gone();
                }
                self.set_service_available(false)
            }
            DaemonEvent::SignInFinished { number, outcome, message, account } => {
                let present = self.presence();
                let Some(wait) = self.adding.as_mut() else { return ListEffects::default() };
                let step = wait.finished(number, &outcome, &message, &account, &present);
                self.step(step)
            }
            DaemonEvent::SignInStarted { attempt, answer } => {
                let present = self.presence();
                let service = self.service_build();
                let Some(wait) = self.adding.as_mut().filter(|wait| wait.attempt == attempt) else {
                    // An answer for an adding that has ended.
                    return ListEffects::default();
                };
                let step = match answer {
                    Ok((number, url)) => wait.started(number, url, &present),
                    Err(error) => wait.failed(&error, service),
                };
                self.step(step)
            }
            DaemonEvent::SignInCancelled { number, answer } => {
                let Some(wait) = self.adding.as_ref() else { return ListEffects::default() };
                // The daemon says how the sign-in ended with SignInFinished, whatever this
                // answers; with no answer, nothing more will come.
                match answer {
                    Ok(_) => ListEffects::default(),
                    Err(_) => {
                        let step = wait.cancel_failed(number);
                        self.step(step)
                    }
                }
            }
            DaemonEvent::SettingSet(answer) => {
                if let Err(error) = answer {
                    self.action_error = error;
                }
                ListEffects::default()
            }
            DaemonEvent::ManualProxySet(answer) => {
                match answer {
                    Ok(()) => self.manual_proxy_edit = None,
                    Err(refusal) => {
                        if let Some(edit) = &mut self.manual_proxy_edit {
                            *edit = ManualProxyEdit { is_saving: false, refusal };
                        }
                    }
                }
                ListEffects::default()
            }
            DaemonEvent::Removed { path: _, answer } => {
                let path = self.removing.take();
                if let Err(error) = answer {
                    self.remove_failed = path;
                    self.remove_error = error;
                }
                ListEffects::default()
            }
        }
    }

    /// Takes one event of the account at `path`; an account no longer listed has none.
    pub fn apply_account(&mut self, path: &OwnedObjectPath, event: AccountEvent) -> ListEffects {
        match self.record_mut(path.as_str()) {
            Some(record) => {
                let effects = record.apply(event);
                ListEffects::of(path, effects)
            }
            None => ListEffects::default(),
        }
    }

    fn presence(&self) -> impl Fn(&str) -> bool {
        let paths: Vec<String> = self.records.iter().map(|record| record.path.to_string()).collect();
        move |path: &str| paths.iter().any(|known| known == path)
    }

    fn apply_properties(&mut self, properties: &Properties) -> ListEffects {
        take(properties, "LastError", &mut self.last_error);
        take(properties, "OnBattery", &mut self.on_battery);
        take(properties, "PauseOnMetered", &mut self.pause_on_metered);
        take(properties, "Proxy", &mut self.proxy);
        take(properties, "ProxyAddress", &mut self.proxy_address);
        take(properties, "ProxyUserName", &mut self.proxy_user_name);
        take(properties, "SecretStore", &mut self.secret_store);
        take(properties, "NewerRelease", &mut self.newer_release);
        let mut list: Option<Vec<OwnedObjectPath>> = None;
        if let Some(value) = properties.get("List").and_then(|value| value.try_clone().ok()) {
            list = Vec::<OwnedObjectPath>::try_from(value).ok();
        }
        match list {
            Some(list) => self.follow(list),
            None => ListEffects::default(),
        }
    }

    fn set_service_available(&mut self, available: bool) -> ListEffects {
        if self.service_available == available {
            return ListEffects::default();
        }
        self.service_available = available;
        if available {
            return ListEffects::default();
        }
        match &self.adding {
            Some(wait) => {
                let step = wait.service_gone();
                self.step(step)
            }
            None => ListEffects::default(),
        }
    }

    /// Follows `List`: records for the new accounts, none for the ones gone, in its order.
    fn follow(&mut self, list: Vec<OwnedObjectPath>) -> ListEffects {
        let mut effects = ListEffects::default();
        let mut records = Vec::with_capacity(list.len());
        let mut old = std::mem::take(&mut self.records);
        for path in list {
            match old.iter().position(|record| record.path == path) {
                Some(index) => records.push(old.remove(index)),
                None => {
                    let mut record = AccountRecord::new(path.clone());
                    effects = effects.and(ListEffects::of(&path, record.fetch()));
                    records.push(record);
                }
            }
        }
        self.records = records;
        if let Some(wait) = &self.adding {
            let step = wait.listed(&self.presence());
            effects = effects.and(self.step(step));
        }
        self.reconsider();
        effects
    }

    /// The account shown, once the list changed: the remembered one whenever it is there, else
    /// the one shown if it is still there, else the first.
    fn reconsider(&mut self) {
        let remembered = self.records.iter().find(|record| record.id == self.remembered).map(|record| record.path.clone());
        let kept = self.current.clone().filter(|path| self.record(path.as_str()).is_some());
        self.current = remembered.or(kept).or_else(|| self.records.first().map(|record| record.path.clone()));
    }

    /// Shows the account at `path`, and remembers it.
    pub fn select(&mut self, path: &str) -> ListEffects {
        let id = self.record(path).map(|record| record.id.clone()).unwrap_or_else(|| path.rsplit('/').next().unwrap_or_default().to_owned());
        let mut effects = ListEffects::default();
        if id != self.remembered {
            self.remembered = id.clone();
            effects.remember = Some(id);
        }
        if let Some(record) = self.record(path) {
            self.current = Some(record.path.clone());
        }
        effects
    }

    fn step(&mut self, step: SignInStep) -> ListEffects {
        match step {
            SignInStep::Wait => ListEffects::default(),
            SignInStep::Open(url) => ListEffects { open: Some(url), ..ListEffects::default() },
            SignInStep::Cancel(number) => ListEffects::call(DaemonCall::CancelSignIn { number }),
            SignInStep::End(end) => {
                let wait = self.adding.take();
                match end {
                    SignInEnd::NotAdded(why) => {
                        self.failed_sign_in = why.zip(wait).map(|(why, wait)| FailedSignIn { why, request: wait.request });
                        ListEffects::default()
                    }
                    SignInEnd::Added(path) => {
                        self.failed_sign_in = None;
                        let mut effects = self.select(&path);
                        effects.added = self.record(&path).map(|record| record.path.clone());
                        effects
                    }
                }
            }
        }
    }

    /// Adding a OneDrive with `registration`, KOneDrive's own when its client ID is empty, in
    /// `mode`, read-only or read-write: Microsoft's sign-in in the browser, and a wait for it.
    pub fn add_account(&mut self, registration: &AppRegistration, mode: &str) -> ListEffects {
        if self.adding.is_some() {
            return ListEffects::default();
        }
        self.attempt += 1;
        let registration =
            AppRegistration { client_id: registration.client_id.trim().to_owned(), tenant: registration.tenant.trim().to_owned() };
        let request = SignInRequest { registration: registration.clone(), mode: mode.to_owned() };
        self.adding = Some(SignInWait::new(self.attempt, request));
        self.failed_sign_in = None;
        ListEffects::call(DaemonCall::SignIn { attempt: self.attempt, registration, mode: mode.to_owned() })
    }

    /// Cancel of the adding.
    pub fn cancel_add(&mut self) -> ListEffects {
        let Some(wait) = self.adding.as_mut() else { return ListEffects::default() };
        let step = wait.cancel();
        self.step(step)
    }

    pub fn clear_failed_sign_in(&mut self) {
        if self.adding.is_none() {
            self.failed_sign_in = None;
        }
    }

    /// Disconnects the account at `path`: one removal at a time.
    pub fn remove(&mut self, path: &OwnedObjectPath) -> ListEffects {
        if self.removing.is_some() {
            return ListEffects::default();
        }
        self.removing = Some(path.clone());
        self.remove_failed = None;
        self.remove_error.clear();
        ListEffects::call(DaemonCall::Remove(path.clone()))
    }

    pub fn set_pause_on_metered(&mut self, on: bool) -> ListEffects {
        self.action_error.clear();
        ListEffects::call(DaemonCall::SetPauseOnMetered(on))
    }

    pub fn set_on_battery(&mut self, choice: &str) -> ListEffects {
        self.action_error.clear();
        ListEffects::call(DaemonCall::SetOnBattery(choice.to_owned()))
    }

    /// `system`, `none` or `manual`, chosen in Settings. Manual with no manual proxy kept asks
    /// the service nothing: it is edited at once ([`edit_manual_proxy`](Self::edit_manual_proxy)).
    /// Another choice ends an editing; none is taken while a Save waits for its answer, which
    /// is that editing's.
    pub fn choose_proxy(&mut self, choice: &str) -> ListEffects {
        if self.is_saving_manual_proxy() {
            return ListEffects::default();
        }
        self.action_error.clear();
        if choice == "manual" && self.proxy_address.is_empty() {
            return self.edit_manual_proxy();
        }
        self.manual_proxy_edit = None;
        ListEffects::call(DaemonCall::SetProxy(choice.to_owned()))
    }

    /// Edit: the manual proxy is edited, from what is kept.
    pub fn edit_manual_proxy(&mut self) -> ListEffects {
        self.manual_proxy_edit.get_or_insert_with(ManualProxyEdit::default);
        ListEffects::default()
    }

    /// Save, or Enter: the manual proxy as typed goes to the service, which keeps it and goes
    /// through it. Nothing more is sent until it answers.
    pub fn save_manual_proxy(&mut self, typed: ManualProxy) -> ListEffects {
        match &mut self.manual_proxy_edit {
            Some(edit) if !edit.is_saving => {
                edit.is_saving = true;
                ListEffects::call(DaemonCall::SetManualProxy(typed))
            }
            _ => ListEffects::default(),
        }
    }

    /// Cancel: what is kept stays, and is shown again, with the service's choice.
    pub fn cancel_manual_proxy(&mut self) -> ListEffects {
        if !self.is_saving_manual_proxy() {
            self.manual_proxy_edit = None;
        }
        ListEffects::default()
    }

    /// Whether a Save of the manual proxy waits for the service's answer.
    fn is_saving_manual_proxy(&self) -> bool {
        self.manual_proxy_edit.as_ref().is_some_and(|edit| edit.is_saving)
    }

    /// The choice Settings shows: Manual while the manual proxy is edited, the service's
    /// otherwise.
    pub fn shown_proxy(&self) -> &str {
        if self.manual_proxy_edit.is_some() {
            "manual"
        } else {
            &self.proxy
        }
    }

    /// Why `label` cannot be the name of an account (the one at `except` aside); empty when it
    /// can. The rule of a label ([`account_label::check_label`]) and the accounts listed here,
    /// in the window's words.
    pub fn label_problem(&self, label: &str, except: &str) -> String {
        let name = match account_label::check_label(label) {
            Ok(name) => name,
            Err(LabelProblem::Empty) => return "Enter a name for the account.".to_owned(),
            Err(LabelProblem::TooLong { .. }) => return format!("A name can be at most {LABEL_MAX_CHARACTERS} characters long."),
            Err(LabelProblem::Slash) => return "A name cannot contain “/”.".to_owned(),
            Err(LabelProblem::ControlCharacter(_)) => return "A name cannot contain control characters.".to_owned(),
            Err(LabelProblem::LooksLikeAccountId) => return "A name cannot be 12 hexadecimal digits: that is what an account ID looks like.".to_owned(),
        };
        let taken = self
            .records
            .iter()
            .find(|record| record.path.as_str() != except && record.label().to_lowercase() == name.to_lowercase());
        match taken {
            Some(record) => format!("Another account is already called {}.", record.label()),
            None => String::new(),
        }
    }
}

#[cfg(test)]
mod tests;
