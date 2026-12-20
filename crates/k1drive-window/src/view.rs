//! Everything the window shows, decided from the [`App`] and the clock: [`View`]; and how it
//! goes into the window's `Store` ([`Shown`]), its lists changed row by row.

use std::rc::Rc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::app::{App, Dialog};
use crate::settings_view::{account_settings, app_settings, sign_in};
use crate::space_page::SpaceLayout;
use crate::space_view;
use crate::status_view::{self, StatusInput};
use crate::window_view::{self, Presence};
use crate::{
    account_summary, app_registration, issues_view, AccountSettingsData, AccountSummary, AppSettingsData, ConflictRow, FileRow,
    HistoryRow, IssuesData, MainWindow, PerFileRow, ReasonRow, RemovedRow, ServiceData, SharedFolderRow, SignInData, SpaceCrumb, SpaceData,
    SpaceLabel, SpaceRow, SpaceSector, StatusData, Store, WindowData,
};

/// K1Drive's releases.
pub const RELEASES_PAGE: &str = "https://github.com/kartas39/k1drive/releases";

/// Everything the window shows.
#[derive(Debug, Clone, Default)]
pub struct View {
    pub window: WindowData,
    pub accounts: Vec<AccountSummary>,
    pub service: ServiceData,
    pub status: StatusData,
    pub waiting_lines: Vec<SharedString>,
    pub shared_folders: Vec<SharedFolderRow>,
    pub history: Vec<HistoryRow>,
    pub issues: IssuesData,
    pub removals_to_confirm: Vec<RemovedRow>,
    pub one_action: Vec<ReasonRow>,
    pub per_file: Vec<PerFileRow>,
    pub conflicts: Vec<ConflictRow>,
    pub skipped: Vec<FileRow>,
    pub unreadable_shared_folders: Vec<FileRow>,
    pub space: SpaceData,
    /// The Space page is shown, and the layout it draws with the name of the account's folder:
    /// its lists are made only then, and anew only for another layout.
    pub space_layout: Option<(Option<Rc<SpaceLayout>>, String)>,
    pub account_settings: AccountSettingsData,
    pub patterns: Vec<SharedString>,
    pub app_settings: AppSettingsData,
    pub sign_in: SignInData,
}

impl View {
    /// What `app` shows at `now` (unix seconds).
    pub fn of(app: &App, now: i64) -> Self {
        let list = &app.list;
        let record = list.current();
        let presence = Presence::of(list);
        let refusal = app.dialog.as_ref().and_then(|dialog| dialog.refusal.as_ref());
        let folder_set_up = app.folder_set_up();
        // Over any other dialog: the window takes nothing else until it ends.
        let browser_wait = app.browser_wait();
        let (wait_title, wait_text) = browser_wait.as_ref().map(window_view::browser_wait_text).unwrap_or_default();
        let dialog_text = match &app.dialog {
            // A folder refused, picked or typed: what is wrong with it.
            Some(Dialog { refusal: Some(refusal), .. }) => refusal.reason.clone(),
            Some(dialog) => {
                let account = dialog.account.as_ref().and_then(|path| list.record(path.as_str()));
                window_view::dialog_text(&dialog.kind, account, &app.service.journal)
            }
            None => String::new(),
        };
        let index_of = |path: &zbus::zvariant::OwnedObjectPath| list.records().iter().position(|other| &other.path == path);
        let current_index = record.and_then(|record| index_of(&record.path));
        let dialog_index = app.dialog.as_ref().and_then(|dialog| dialog.account.as_ref()).and_then(index_of);
        // The service of the account the dialog that asks how it syncs adds.
        let adding = app.dialog.as_ref().map(|dialog| dialog.service).unwrap_or_default();
        let window = WindowData {
            page: app.page.into(),
            has_service: presence.has_service,
            show_status: window_view::shows(window_view::STATUS, presence),
            show_issues: window_view::shows(window_view::ISSUES, presence),
            show_space: window_view::shows(window_view::SPACE, presence),
            show_account_settings: window_view::shows(window_view::ACCOUNT_SETTINGS, presence),
            has_current: record.is_some(),
            current: current_index.map_or(-1, |index| index as i32),
            current_id: record.map(|record| record.id.as_str()).unwrap_or_default().into(),
            version_line: list.version_line().into(),
            newer_release: list.newer_release.0.as_str().into(),
            release_url: RELEASES_PAGE.into(),
            service_version_line: list.daemon_build_mismatch().into(),
            service: record.map(|record| record.account.service).unwrap_or_default().name().into(),
            adding_service: adding.name().into(),
            adding_company: adding.company().into(),
            google_app_page: app_registration::GOOGLE_APP_PAGE.into(),
            dialog: match &app.dialog {
                _ if browser_wait.is_some() => "signInWait",
                Some(dialog) => dialog.kind.as_str(),
                // The desktop's dialog open, or the folder it picked set up by the service.
                None if app.folder_dialog_open() || folder_set_up.as_ref().is_some_and(|(_, on_smoke)| *on_smoke) => "chooseFolder",
                None => "",
            }
            .into(),
            dialog_account: dialog_index.map_or(-1, |index| index as i32),
            dialog_title: if browser_wait.is_some() { wait_title } else { refusal.map(|refusal| refusal.title).unwrap_or_default().to_owned() }.into(),
            dialog_text: if browser_wait.is_some() { wait_text } else { dialog_text }.into(),
            sign_in_page_ready: browser_wait.as_ref().is_some_and(|wait| !wait.url.is_empty()),
            setting_up_folder: folder_set_up.map(|(folder, _)| folder).unwrap_or_default().into(),
            rename_name: record.map(|record| record.account.label.as_str()).unwrap_or_default().into(),
            registration_client_id: record.map(|record| record.registration_to_edit().client_id.as_str()).unwrap_or_default().into(),
            registration_tenant: record.map(|record| record.registration_to_edit().tenant.as_str()).unwrap_or_default().into(),
            section: app.section.as_str().into(),
            section_request: app.section_request,
        };
        let status_input = StatusInput {
            list,
            record,
            now,
            home: &app.home,
            history_shown: app.history_shown,
            search: &app.search,
        };
        let working = status_view::working(list, record);
        let has_folder = status_view::has_folder(list, record);
        Self {
            window,
            accounts: account_summary::summaries(list, now),
            service: ServiceData {
                failed: !app.service.error.is_empty(),
                error: app.service.error.as_str().into(),
                starting: app.service.starting,
                journal: app.service.journal.as_str().into(),
            },
            status: status_view::data(&status_input),
            waiting_lines: status_view::waiting_lines(record),
            shared_folders: status_view::list_shared_folder_rows(record),
            history: status_view::history_rows(record, app.history_shown && working, &app.search, now),
            issues: issues_view::data(record),
            removals_to_confirm: issues_view::list_removals_to_confirm(record),
            one_action: issues_view::one_action(record),
            per_file: issues_view::per_file(record),
            conflicts: issues_view::conflicts(record, now),
            skipped: issues_view::skipped(record),
            unreadable_shared_folders: issues_view::list_unreadable_shared_folders(record),
            space: record.map(space_view::data).unwrap_or_default(),
            space_layout: (app.page == window_view::SPACE)
                .then(|| (record.and_then(|record| record.space.layout.clone()), record.map(space_view::folder_name).unwrap_or_default())),
            account_settings: account_settings(list, record, &app.home),
            patterns: record
                .filter(|_| has_folder)
                .map(|record| record.folder.ignore_patterns.iter().map(SharedString::from).collect())
                .unwrap_or_default(),
            app_settings: app_settings(list, &app.desktop),
            sign_in: sign_in(list),
        }
    }
}

/// Puts `rows` into `model`, changing only the rows that differ: a list that is set anew makes
/// every row of the page anew, and loses what was in sight.
pub fn sync_rows<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    let shared = model.row_count().min(rows.len());
    for (index, row) in rows.iter().enumerate().take(shared) {
        if model.row_data(index).as_ref() != Some(row) {
            model.set_row_data(index, row.clone());
        }
    }
    while model.row_count() > rows.len() {
        model.remove(model.row_count() - 1);
    }
    for row in rows.into_iter().skip(shared) {
        model.push(row);
    }
}

/// The window's lists, made once and changed row by row.
pub struct Shown {
    accounts: Rc<VecModel<AccountSummary>>,
    waiting_lines: Rc<VecModel<SharedString>>,
    shared_folders: Rc<VecModel<SharedFolderRow>>,
    history: Rc<VecModel<HistoryRow>>,
    removals_to_confirm: Rc<VecModel<RemovedRow>>,
    one_action: Rc<VecModel<ReasonRow>>,
    per_file: Rc<VecModel<PerFileRow>>,
    conflicts: Rc<VecModel<ConflictRow>>,
    skipped: Rc<VecModel<FileRow>>,
    unreadable_shared_folders: Rc<VecModel<FileRow>>,
    patterns: Rc<VecModel<SharedString>>,
    /// The per-file reasons as last shown: their files' lists are compared by content.
    per_file_shown: Vec<(PerFileRow, Vec<FileRow>)>,
    space_sectors: Rc<VecModel<SpaceSector>>,
    space_labels: Rc<VecModel<SpaceLabel>>,
    space_crumbs: Rc<VecModel<SpaceCrumb>>,
    space_rows: Rc<VecModel<SpaceRow>>,
    /// The layout the Space page's lists were made of, 0 for none; and the folder's name.
    space_shown: (u64, String),
}

impl Shown {
    /// Gives the window's `Store` its lists.
    pub fn new(window: &MainWindow) -> Self {
        let shown = Self {
            accounts: Rc::default(),
            waiting_lines: Rc::default(),
            shared_folders: Rc::default(),
            history: Rc::default(),
            removals_to_confirm: Rc::default(),
            one_action: Rc::default(),
            per_file: Rc::default(),
            conflicts: Rc::default(),
            skipped: Rc::default(),
            unreadable_shared_folders: Rc::default(),
            patterns: Rc::default(),
            per_file_shown: Vec::new(),
            space_sectors: Rc::default(),
            space_labels: Rc::default(),
            space_crumbs: Rc::default(),
            space_rows: Rc::default(),
            space_shown: (0, String::new()),
        };
        let store = window.global::<Store>();
        store.set_accounts(ModelRc::from(shown.accounts.clone()));
        store.set_waiting_lines(ModelRc::from(shown.waiting_lines.clone()));
        store.set_shared_folders(ModelRc::from(shown.shared_folders.clone()));
        store.set_history(ModelRc::from(shown.history.clone()));
        store.set_removals_to_confirm(ModelRc::from(shown.removals_to_confirm.clone()));
        store.set_space_sectors(ModelRc::from(shown.space_sectors.clone()));
        store.set_space_labels(ModelRc::from(shown.space_labels.clone()));
        store.set_space_crumbs(ModelRc::from(shown.space_crumbs.clone()));
        store.set_space_rows(ModelRc::from(shown.space_rows.clone()));
        store.set_one_action(ModelRc::from(shown.one_action.clone()));
        store.set_per_file(ModelRc::from(shown.per_file.clone()));
        store.set_conflicts(ModelRc::from(shown.conflicts.clone()));
        store.set_skipped(ModelRc::from(shown.skipped.clone()));
        store.set_unreadable_shared_folders(ModelRc::from(shown.unreadable_shared_folders.clone()));
        store.set_patterns(ModelRc::from(shown.patterns.clone()));
        shown
    }

    /// Shows `view` in `window`.
    pub fn show(&mut self, window: &MainWindow, view: View) {
        let store = window.global::<Store>();
        if store.get_window() != view.window {
            store.set_window(view.window);
        }
        if store.get_service() != view.service {
            store.set_service(view.service);
        }
        if store.get_status() != view.status {
            store.set_status(view.status);
        }
        if store.get_issues() != view.issues {
            store.set_issues(view.issues);
        }
        if store.get_account_settings() != view.account_settings {
            store.set_account_settings(view.account_settings);
        }
        if store.get_app_settings() != view.app_settings {
            store.set_app_settings(view.app_settings);
        }
        if store.get_sign_in() != view.sign_in {
            store.set_sign_in(view.sign_in);
        }
        if store.get_space() != view.space {
            store.set_space(view.space);
        }
        if let Some((layout, folder_name)) = view.space_layout {
            let shown = (layout.as_ref().map_or(0, |layout| layout.generation), folder_name);
            if shown != self.space_shown {
                let lists = layout.map(|layout| space_view::lists(&layout, &shown.1)).unwrap_or_default();
                sync_rows(&self.space_sectors, lists.sectors);
                sync_rows(&self.space_labels, lists.labels);
                sync_rows(&self.space_crumbs, lists.crumbs);
                sync_rows(&self.space_rows, lists.rows);
                self.space_shown = shown;
            }
        }
        sync_rows(&self.accounts, view.accounts);
        sync_rows(&self.waiting_lines, view.waiting_lines);
        sync_rows(&self.shared_folders, view.shared_folders);
        sync_rows(&self.history, view.history);
        sync_rows(&self.removals_to_confirm, view.removals_to_confirm);
        sync_rows(&self.one_action, view.one_action);
        sync_rows(&self.conflicts, view.conflicts);
        sync_rows(&self.skipped, view.skipped);
        sync_rows(&self.unreadable_shared_folders, view.unreadable_shared_folders);
        sync_rows(&self.patterns, view.patterns);
        // A reason's files are a list of their own: compared by what they hold.
        let per_file: Vec<(PerFileRow, Vec<FileRow>)> =
            view.per_file.into_iter().map(|row| { let files = row.files.iter().collect(); (row, files) }).collect();
        let same = per_file.len() == self.per_file_shown.len()
            && per_file.iter().zip(&self.per_file_shown).all(|((row, files), (old, old_files))| {
                row.reason == old.reason && row.text == old.text && row.open == old.open && row.more == old.more && files == old_files
            });
        if !same {
            sync_rows(&self.per_file, per_file.iter().map(|(row, _)| row.clone()).collect());
            self.per_file_shown = per_file;
        }
    }
}

#[cfg(test)]
mod tests;
