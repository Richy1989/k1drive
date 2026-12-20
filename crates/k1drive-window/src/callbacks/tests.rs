//! The pages, drawn by Slint's testing backend: what each shows, and the action each button
//! asks for.

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use slint::ComponentHandle;
use zbus::{OwnedObjectPath, Variant};

use k1drive_dbus::overall::{Reason, State};
use k1drive_text::CloudService;

use super::*;
use crate::account_list::{AccountList, ManualProxyEdit};
use crate::account_record::{READ_ONLY, READ_WRITE};
use crate::app::App;
use crate::daemon_connection::{DaemonEvent, ManualProxy};
use crate::icons::IconCache;
use crate::properties::testing::of;
use crate::settings_view::DesktopSettings;
use crate::view::{Shown, View};
use crate::Icons;

const PATH: &str = "/io/github/kartas39/K1Drive/Accounts/aaaaaaaaaaaa";
const SECOND: &str = "/io/github/kartas39/K1Drive/Accounts/bbbbbbbbbbbb";

/// The actions asked for.
#[derive(Default)]
struct Recorder {
    actions: RefCell<Vec<Action>>,
}

impl Handler for Recorder {
    fn act(&self, action: Action) {
        self.actions.borrow_mut().push(action);
    }

    fn rename_problem(&self, _label: &str) -> String {
        String::new()
    }

    fn space_sector_at(&self, _x: i32, _y: i32) -> i32 {
        -1
    }

    fn rename_ready(&self, _label: &str) -> bool {
        true
    }

    fn registration_check(&self, _typed: &AppRegistration) -> app_registration::Check {
        app_registration::Check { ready: true, ..Default::default() }
    }
}

/// The window showing `app`.
fn show(app: &App) -> (MainWindow, Rc<Recorder>) {
    i_slint_backend_testing::init_no_event_loop();
    let window = MainWindow::new().unwrap();
    let icons = Rc::new(IconCache::default());
    window.global::<Icons>().on_get(move |name, _size, _dark| icons.get(&name));
    let recorder = Rc::new(Recorder::default());
    connect(&window, recorder.clone());
    let mut shown = Shown::new(&window);
    shown.show(&window, View::of(app, 0));
    (window, recorder)
}

fn labelled(window: &MainWindow, label: &str) -> Vec<ElementHandle> {
    ElementHandle::find_by_accessible_label(window, label).collect()
}

/// The switch named `label`.
fn switch(window: &MainWindow, label: &str) -> ElementHandle {
    labelled(window, label).into_iter().find(|element| element.accessible_checkable() == Some(true)).expect("a switch")
}

/// Clicks what is named `label` and can be clicked: not a text that says the same.
fn click(window: &MainWindow, label: &str) {
    let found = labelled(window, label)
        .into_iter()
        .find(|element| element.accessible_role() != Some(i_slint_backend_testing::AccessibleRole::Text));
    found.unwrap_or_else(|| panic!("nothing is labelled {label}")).invoke_accessible_default_action();
}

/// An app with the service running and one account whose folder is up to date.
fn one_account() -> App {
    let mut list = AccountList::new(String::new(), "1", "c");
    let paths = vec![OwnedObjectPath::try_from(PATH).unwrap()];
    list.apply_daemon(DaemonEvent::OwnerChanged(true));
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([("List", Variant::from(paths))]))));
    let record = list.record_mut(PATH).unwrap();
    record.account_available = true;
    record.sync_available = true;
    record.account.state = "signed-in".into();
    record.account.label = "Personal".into();
    record.folder.path = "/home/u/OneDrive".into();
    record.folder.source = "onedrive".into();
    record.folder.overall_reason = Some(Reason::UpToDate);
    record.folder.sync_reason = Some(Reason::UpToDate);
    record.folder.overall_state = Some(State::Ok);
    App::new(list, DesktopSettings::default(), "/home/u".into())
}

/// `one_account` and a second, "Work", whose OneDrive has not told its space yet; the first's
/// is 412 GiB used of 1 TiB.
fn two_accounts() -> App {
    let mut app = one_account();
    let paths = vec![OwnedObjectPath::try_from(PATH).unwrap(), OwnedObjectPath::try_from(SECOND).unwrap()];
    app.list.apply_daemon(DaemonEvent::Fetched(Ok(of([("List", Variant::from(paths))]))));
    let first = app.list.record_mut(PATH).unwrap();
    first.account.quota_used = 412 << 30;
    first.account.quota_total = 1 << 40;
    app.list.record_mut(SECOND).unwrap().account.label = "Work".into();
    app
}

#[test]
fn with_no_service_status_offers_to_start_it() {
    let app = App::new(AccountList::new(String::new(), "1", "c"), DesktopSettings::default(), "/home/u".into());
    let (window, recorder) = show(&app);
    click(&window, "Start Service");
    click(&window, "Show Details");
    assert_eq!(*recorder.actions.borrow(), [Action::StartService, Action::ShowServiceLog]);
}

/// With no service and no account, the sidebar still leads back to Status from Settings.
#[test]
fn with_no_service_the_sidebar_leads_back_to_status() {
    let (window, live) = live(App::new(AccountList::new(String::new(), "1", "c"), DesktopSettings::default(), "/home/u".into()));
    click(&window, "Settings");
    assert_eq!(live.app.borrow().page, "settings");
    assert!(labelled(&window, "Add Account").is_empty(), "adding needs the service");
    click(&window, "Status");
    assert_eq!(live.app.borrow().page, "status");
    assert!(!labelled(&window, "Start Service").is_empty());
}

/// The tabs are as wide as each other, whether Issues has a count or not.
#[test]
fn the_tabs_keep_their_width_with_a_count() {
    let (window, live) = live(one_account());
    window.window().set_size(slint::LogicalSize::new(1000.0, 700.0));
    let widths = || {
        ["Status", "Issues", "Account Settings"].map(|label| {
            labelled(&window, label)
                .into_iter()
                .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Tab))
                .unwrap_or_else(|| panic!("the tab {label}"))
                .size()
                .width
        })
    };
    let without = widths();
    live.app.borrow_mut().list.record_mut(PATH).unwrap().queue.blocked_count = 12;
    live.show();
    let with = widths();
    assert_eq!(without, with);
    assert!(with.iter().all(|width| *width == with[0]), "{with:?}");
}

#[test]
fn the_tabs_and_the_sidebar_lead_to_each_page() {
    let app = one_account();
    let (window, recorder) = show(&app);
    let status = labelled(&window, "Status");
    assert_eq!(status[0].accessible_item_selected(), Some(true));
    click(&window, "Issues");
    click(&window, "Settings");
    assert_eq!(*recorder.actions.borrow(), [Action::ShowPage("issues".into()), Action::ShowPage("settings".into())]);
}

#[test]
fn a_switch_on_settings_asks_for_the_other_setting() {
    let mut app = one_account();
    app.show_page("settings");
    let (window, recorder) = show(&app);
    assert_eq!(switch(&window, "Show in Places").accessible_checked(), Some(false));
    switch(&window, "Show in Places").invoke_accessible_default_action();
    assert_eq!(*recorder.actions.borrow(), [Action::SetShowInPlaces(true)]);
    // Until the setting changes, the switch shows it as it is.
    assert_eq!(switch(&window, "Show in Places").accessible_checked(), Some(false));
}

/// The proxy's drop-down shows the service's choice, and Manual while the manual proxy is
/// edited; its fields are there only with Manual: the address kept, read-only until Edit.
/// Edited, the user name and the password are there too, with a refused Save's reason above,
/// and Save gives what is typed.
#[test]
fn the_manual_proxy_fields_come_with_manual() {
    let proxy_box = |window: &MainWindow| {
        let found = labelled(window, "Proxy").into_iter().find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Combobox));
        found.expect("the proxy's drop-down").accessible_value().unwrap_or_default().to_string()
    };
    let field = |window: &MainWindow| -> Vec<String> {
        labelled(window, "Proxy address").iter().map(|field| field.accessible_value().unwrap_or_default().to_string()).collect()
    };
    let mut app = one_account();
    app.show_page("settings");
    app.list.proxy_address = "http://proxy.example:3128".into();
    app.list.proxy = "none".into();
    let (window, recorder) = show(&app);
    // Tall enough for the whole page: what the page scrolls away is not found.
    window.window().set_size(slint::LogicalSize::new(900.0, 3000.0));
    let mut shown = Shown::new(&window);
    shown.show(&window, View::of(&app, 0));
    // The page's `changed` handlers run at the event loop's next turn.
    slint::platform::update_timers_and_animations();
    assert_eq!(proxy_box(&window), "No proxy");
    assert!(field(&window).is_empty());

    app.list.proxy = "manual".into();
    shown.show(&window, View::of(&app, 0));
    // The page's `changed` handlers run at the event loop's next turn.
    slint::platform::update_timers_and_animations();
    assert_eq!(proxy_box(&window), "Manual");
    assert_eq!(field(&window), ["http://proxy.example:3128"]);
    assert!(labelled(&window, "Proxy user name").is_empty() && labelled(&window, "Proxy password").is_empty());

    (app.list.proxy, app.list.proxy_address) = ("system".into(), String::new());
    app.list.manual_proxy_edit = Some(ManualProxyEdit { is_saving: false, refusal: "give the proxy's password".into() });
    shown.show(&window, View::of(&app, 0));
    // The page's `changed` handlers run at the event loop's next turn.
    slint::platform::update_timers_and_animations();
    assert_eq!(proxy_box(&window), "Manual");
    assert_eq!(field(&window), [""]);
    assert_eq!(labelled(&window, "give the proxy's password").len(), 1, "the refusal, above");
    labelled(&window, "Proxy address")[0].set_accessible_value("http://proxy.example:3128");
    labelled(&window, "Proxy user name")[0].set_accessible_value("ann");
    labelled(&window, "Proxy password")[0].set_accessible_value("pa55w0rd");
    click(&window, "Save");
    let typed = ManualProxy { address: "http://proxy.example:3128".into(), user_name: "ann".into(), password: "pa55w0rd".into() };
    assert_eq!(recorder.actions.borrow().last(), Some(&Action::SaveManualProxy(typed)));
    click(&window, "Cancel");
    assert_eq!(recorder.actions.borrow().last(), Some(&Action::CancelManualProxy));
}

#[test]
fn with_no_account_the_page_that_adds_one_signs_in() {
    let mut list = AccountList::new(String::new(), "1", "c");
    list.apply_daemon(DaemonEvent::Fetched(Ok(of([("List", Variant::from(Vec::<OwnedObjectPath>::new()))]))));
    let mut app = App::new(list, DesktopSettings::default(), "/home/u".into());
    app.show_page("signIn");
    let (window, recorder) = show(&app);
    click(&window, "Add OneDrive…");
    click(&window, "Add Google Drive…");
    assert_eq!(*recorder.actions.borrow(), [Action::AddAccount, Action::AddGoogleDrive]);
    // The sidebar's Add Account offers every way also here, for a page that offers only Try Again.
    click(&window, "Add Account");
    click(&window, "Add OneDrive with Own Application…");
    assert_eq!(*recorder.actions.borrow(), [Action::AddAccount, Action::AddGoogleDrive, Action::AddWithOwnApplication]);
}

/// The window as the program runs it: an action goes to `App`, whose view is shown again, and
/// what it asks of the program is kept.
struct Live {
    window: slint::Weak<MainWindow>,
    app: RefCell<App>,
    shown: RefCell<Option<Shown>>,
    commands: RefCell<Vec<crate::app::Command>>,
}

impl Handler for Live {
    fn act(&self, action: Action) {
        let commands = self.app.borrow_mut().action(action, std::time::Instant::now());
        self.commands.borrow_mut().extend(commands);
        self.show();
    }

    fn rename_problem(&self, label: &str) -> String {
        self.app.borrow().rename_problem(label)
    }

    fn space_sector_at(&self, x: i32, y: i32) -> i32 {
        self.app.borrow().space_sector_at(x, y)
    }

    fn rename_ready(&self, label: &str) -> bool {
        self.app.borrow().rename_ready(label)
    }

    fn registration_check(&self, typed: &AppRegistration) -> app_registration::Check {
        self.app.borrow().registration_check(typed)
    }
}

impl Live {
    fn show(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let mut shown = self.shown.borrow_mut();
        let shown = shown.get_or_insert_with(|| Shown::new(&window));
        shown.show(&window, View::of(&self.app.borrow(), 0));
    }

    /// The calls asked of an account since the last look, and of the daemon.
    fn calls(&self) -> Vec<crate::daemon_connection::Call> {
        self.commands
            .borrow_mut()
            .drain(..)
            .filter_map(|command| match command {
                crate::app::Command::Call(call) => Some(call),
                _ => None,
            })
            .collect()
    }
}

/// The window showing `app`, run as the program runs it.
fn live(app: App) -> (MainWindow, Rc<Live>) {
    i_slint_backend_testing::init_no_event_loop();
    let window = MainWindow::new().unwrap();
    // Tall: the search passes over what is scrolled out of sight.
    window.window().set_size(slint::LogicalSize::new(900.0, 4000.0));
    let icons = Rc::new(IconCache::default());
    window.global::<Icons>().on_get(move |name, _size, _dark| icons.get(&name));
    let mut app = app;
    // What the page loads with, loaded: a test sees only the calls its own steps ask for.
    app.action(Action::Search(String::new()), std::time::Instant::now());
    let live = Rc::new(Live { window: window.as_weak(), app: RefCell::new(app), shown: RefCell::new(None), commands: RefCell::default() });
    connect(&window, live.clone());
    live.show();
    (window, live)
}

fn account_call(call: crate::account_connection::AccountCall) -> crate::daemon_connection::Call {
    crate::daemon_connection::Call::Account(OwnedObjectPath::try_from(PATH).unwrap(), call)
}

#[test]
fn a_narrow_window_folds_the_sidebar_into_a_drawer_that_leads_to_a_page() {
    let (window, live) = live(one_account());
    window.window().set_size(slint::LogicalSize::new(360.0, 600.0));
    assert!(labelled(&window, "Settings").is_empty(), "the sidebar shows in a narrow window");
    click(&window, "Show the sidebar");
    click(&window, "Settings");
    assert_eq!(live.app.borrow().page, "settings");
    // The drawer closed behind the choice.
    assert!(labelled(&window, "Add Account").is_empty());
}

#[test]
fn free_up_space_asks_first_and_frees_only_once_accepted() {
    let mut app = one_account();
    app.list.record_mut(PATH).unwrap().folder.pinned_count = 2;
    let (window, live) = live(app);
    click(&window, "Free Up Space…");
    click(&window, "Cancel");
    assert!(labelled(&window, "Free Up Space").is_empty(), "the question stays open");
    assert_eq!(live.calls(), []);
    click(&window, "Free Up Space…");
    click(&window, "Free Up Space");
    assert_eq!(live.calls(), [account_call(crate::account_connection::AccountCall::FreeUpSpace)]);

    click(&window, "Unpin All…");
    click(&window, "Unpin All");
    assert_eq!(live.calls(), [account_call(crate::account_connection::AccountCall::UnpinAll("/home/u/OneDrive".into()))]);
}

#[test]
fn disconnecting_reads_what_is_not_uploaded_and_removes_once_accepted() {
    let mut app = one_account();
    app.show_page("accountSettings");
    let (window, live) = live(app);
    click(&window, "Disconnect This Account…");
    assert_eq!(
        live.calls(),
        [account_call(crate::account_connection::AccountCall::UnsentCount(crate::account_connection::UnsentPurpose::Prompt))]
    );
    click(&window, "Disconnect");
    assert_eq!(
        live.calls(),
        [crate::daemon_connection::Call::Daemon(crate::daemon_connection::DaemonCall::Remove(OwnedObjectPath::try_from(PATH).unwrap()))]
    );
}

#[test]
fn the_switches_of_account_settings_ask_the_folder_and_the_account() {
    let mut app = one_account();
    app.show_page("accountSettings");
    let (window, live) = live(app);
    let previews = switch(&window, "Previews without downloading");
    let on = previews.accessible_checked().unwrap();
    previews.invoke_accessible_default_action();
    assert_eq!(live.calls(), [account_call(crate::account_connection::AccountCall::SetThumbnails(!on))]);
    switch(&window, "Two-way sync").invoke_accessible_default_action();
    assert!(
        matches!(&live.calls()[..], [crate::daemon_connection::Call::Account(_, crate::account_connection::AccountCall::SetMode { mode, force: false, .. })] if mode == "read-write"),
        "two-way sync is asked for"
    );
}

#[test]
fn rename_takes_the_name_typed() {
    let mut app = one_account();
    app.show_page("accountSettings");
    let (window, live) = live(app);
    click(&window, "Rename…");
    let field = labelled(&window, "Name")
        .into_iter()
        .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::TextInput))
        .expect("the name's field");
    field.set_accessible_value("Home");
    click(&window, "Rename");
    assert_eq!(live.calls(), [account_call(crate::account_connection::AccountCall::SetLabel("Home".into()))]);
    assert!(labelled(&window, "Rename").is_empty(), "the dialog stays open");
}

/// The field named `label` in a dialog.
fn field(window: &MainWindow, label: &str) -> ElementHandle {
    labelled(window, label)
        .into_iter()
        .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::TextInput))
        .unwrap_or_else(|| panic!("no field is labelled {label}"))
}

const OWN: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

/// The choice named `label` of the dialog that asks how a OneDrive syncs.
fn radio(window: &MainWindow, label: &str) -> ElementHandle {
    labelled(window, label)
        .into_iter()
        .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::RadioButton))
        .unwrap_or_else(|| panic!("no choice is labelled {label}"))
}

/// The `SignIn` of the first adding, with K1Drive's own registration, in `mode`.
fn sign_in(mode: &str) -> crate::daemon_connection::Call {
    crate::daemon_connection::Call::Daemon(crate::daemon_connection::DaemonCall::SignIn {
        service: CloudService::OneDrive,
        attempt: 1,
        registration: AppRegistration::default(),
        mode: mode.into(),
    })
}

/// Add Account… asks how the account syncs, with neither chosen: Sign In… starts nothing until
/// one is, then signs in for the one chosen last; Cancel closes it with nothing started.
#[test]
fn adding_an_account_asks_how_it_syncs() {
    let (window, live) = live(one_account());
    let open = || {
        click(&window, "Add Account");
        click(&window, "Add OneDrive…");
        assert!(!labelled(&window, "How should this OneDrive sync?").is_empty(), "the question is asked");
        for choice in ["Read-only", "Two-way sync"] {
            assert_eq!(radio(&window, choice).accessible_checked(), Some(false), "{choice} is not chosen for the user");
        }
    };

    open();
    click(&window, "Sign In…");
    assert_eq!(live.calls(), [], "nothing chosen, nothing started");
    click(&window, "Cancel");
    assert!(live.app.borrow().dialog.is_none());
    assert_eq!(live.calls(), []);

    open();
    radio(&window, "Read-only").invoke_accessible_default_action();
    assert_eq!(radio(&window, "Read-only").accessible_checked(), Some(true));
    radio(&window, "Two-way sync").invoke_accessible_default_action();
    assert_eq!(radio(&window, "Read-only").accessible_checked(), Some(false));
    assert_eq!(radio(&window, "Two-way sync").accessible_checked(), Some(true));
    click(&window, "Sign In…");
    assert_eq!(live.calls(), [sign_in(READ_WRITE)]);
    assert!(live.app.borrow().dialog.is_none());
    assert_eq!(live.app.borrow().page, "signIn");
}

/// The keys in the dialog that asks how a OneDrive syncs: Tab reaches the choices first, Space
/// chooses, and Sign In… signs in for that choice; Shift+Tab from the first choice goes to
/// Cancel, and Escape answers no.
#[test]
fn how_a_onedrive_syncs_is_chosen_with_the_keys() {
    use slint::platform::Key;
    let (window, live) = live(one_account());
    let open = || {
        live.act(Action::AddAccount);
        assert!(!labelled(&window, "How should this OneDrive sync?").is_empty(), "the question is asked");
    };

    open();
    press(&window, Key::Escape);
    assert!(live.app.borrow().dialog.is_none(), "Escape answers no");

    open();
    press(&window, Key::Tab);
    press(&window, Key::Backtab);
    press(&window, Key::Space);
    assert!(live.app.borrow().dialog.is_none(), "Cancel answers");
    assert_eq!(live.calls(), []);

    // Read-only, Two-way sync, Sign In…
    open();
    press(&window, Key::Tab);
    press(&window, Key::Space);
    assert_eq!(radio(&window, "Read-only").accessible_checked(), Some(true));
    for _ in 0..2 {
        press(&window, Key::Tab);
    }
    press(&window, Key::Space);
    assert_eq!(live.calls(), [sign_in(READ_ONLY)]);
}

/// Add Account with Own Application: the dialog checks what is typed, then Next asks how the
/// account syncs, and Sign In… signs in with what was typed; it is kept for the next try.
#[test]
fn an_account_is_added_with_an_app_registration_typed_in_its_dialog() {
    let (window, live) = live(one_account());
    click(&window, "Add Account");
    click(&window, "Add OneDrive with Own Application…");
    field(&window, "Application (client) ID").set_accessible_value("0f8fad5b");
    assert!(!labelled(&window, "An Application (client) ID looks like 00000000-0000-0000-0000-000000000000.").is_empty());
    click(&window, "Next");
    assert!(labelled(&window, "How should this OneDrive sync?").is_empty(), "a client ID that is none goes no further");
    field(&window, "Application (client) ID").set_accessible_value(OWN);
    field(&window, "Directory (tenant) ID").set_accessible_value("consumers");
    click(&window, "Next");
    assert_eq!(live.calls(), [], "nothing starts before the mode is chosen");
    radio(&window, "Two-way sync").invoke_accessible_default_action();
    click(&window, "Sign In…");
    let registration = AppRegistration { client_id: OWN.into(), tenant: "consumers".into(), secret: String::new(), ..AppRegistration::default() };
    assert_eq!(
        live.calls(),
        [crate::daemon_connection::Call::Daemon(crate::daemon_connection::DaemonCall::SignIn {
            service: CloudService::OneDrive,
            attempt: 1,
            registration,
            mode: READ_WRITE.into()
        })]
    );
    assert_eq!(live.app.borrow().page, "signIn");

    // Given up as the daemon tells it: the sign-in it started, then cancelled.
    let told = |event: DaemonEvent| {
        let message = crate::app::Message::Bus(crate::daemon_connection::Event::Daemon(event));
        live.app.borrow_mut().message(message, std::time::Instant::now());
    };
    told(DaemonEvent::SignInStarted { attempt: 1, answer: Ok((3, "https://login".into())) });
    live.act(Action::CancelSignIn);
    told(DaemonEvent::SignInCancelled { number: 3, answer: Err("gone".into()) });
    live.act(Action::AddWithOwnApplication);
    assert_eq!(field(&window, "Application (client) ID").accessible_value().unwrap_or_default(), OWN);
    assert_eq!(field(&window, "Directory (tenant) ID").accessible_value().unwrap_or_default(), "consumers");
}

/// Account Settings: the app registration in words, Change… to another, and the card over the
/// window while its sign-in waits in the browser: Open Browser Again and Copy Sign-In Link take
/// its page, nothing under the card is pressed, and Cancel ends the wait.
#[test]
fn the_app_registration_is_changed_from_account_settings() {
    let mut app = one_account();
    app.show_page("accountSettings");
    let (window, live) = live(app);
    assert!(!labelled(&window, "K1Drive's own").is_empty());
    click(&window, "Change…");
    field(&window, "Application (client) ID").set_accessible_value(OWN);
    click(&window, "Sign In…");
    assert_eq!(
        live.calls(),
        [account_call(crate::account_connection::AccountCall::SetAppRegistration { client_id: OWN.into(), tenant: String::new(), call: 1 })]
    );
    let path = OwnedObjectPath::try_from(PATH).unwrap();
    let answer = crate::account_connection::AccountEvent::AppRegistrationSet { call: 1, answer: Ok("https://login".into()) };
    let commands = live.app.borrow_mut().message(crate::app::Message::Bus(crate::daemon_connection::Event::Account(path, answer)), std::time::Instant::now());
    assert!(commands.contains(&crate::app::Command::OpenUrl("https://login".into())));
    live.show();
    assert!(!labelled(&window, "Sign In with the New App Registration").is_empty());
    assert!(!labelled(&window, "Browser closed, or no page opened? Open Browser Again opens the sign-in page once more, or copy its link and open it in any browser.").is_empty());
    click(&window, "Open Browser Again");
    click(&window, "Copy Sign-In Link");
    click(&window, "Change…");
    use crate::app::Command;
    assert_eq!(*live.commands.borrow(), [Command::OpenUrl("https://login".into()), Command::Copy("https://login".into())]);
    live.commands.borrow_mut().clear();
    click(&window, "Cancel");
    assert_eq!(live.calls(), [account_call(crate::account_connection::AccountCall::CancelSignIn)]);
    assert!(labelled(&window, "Sign In with the New App Registration").is_empty());
}

const GOOGLE_CLIENT: &str = "1234-abc.apps.googleusercontent.com";

/// Add Google Drive…: the dialog checks the client ID as it is typed and takes the secret hidden;
/// Next asks how the Google Drive syncs, and Sign In… signs in to Google with both. The client ID
/// is kept for the next try, the secret is not.
#[test]
fn a_google_drive_is_added_with_its_client_id_and_secret() {
    let (window, live) = live(one_account());
    click(&window, "Add Account");
    click(&window, "Add Google Drive…");
    assert!(!labelled(&window, "How?").is_empty(), "the page that says how to make the app is offered");
    field(&window, "Client ID").set_accessible_value("0f8fad5b-d9cb-469f-a165-70867728950e");
    assert!(!labelled(&window, "A client ID of Google's ends in .apps.googleusercontent.com.").is_empty());
    field(&window, "Client ID").set_accessible_value(GOOGLE_CLIENT);
    click(&window, "Next");
    assert!(labelled(&window, "How should this Google Drive sync?").is_empty(), "no secret, no further");
    field(&window, "Client secret").set_accessible_value("GOCSPX-secret");
    click(&window, "Next");
    assert!(!labelled(&window, "How should this Google Drive sync?").is_empty());
    assert!(!labelled(&window, "You can change this later with Two-way sync in Account Settings. Sign In… opens Google's sign-in in your browser.").is_empty());
    radio(&window, "Read-only").invoke_accessible_default_action();
    click(&window, "Sign In…");
    let registration = AppRegistration { client_id: GOOGLE_CLIENT.into(), tenant: String::new(), secret: "GOCSPX-secret".into(), ..AppRegistration::default() };
    assert_eq!(
        live.calls(),
        [crate::daemon_connection::Call::Daemon(crate::daemon_connection::DaemonCall::SignIn {
            service: CloudService::GoogleDrive,
            attempt: 1,
            registration,
            mode: READ_ONLY.into()
        })]
    );
    let told = |event: DaemonEvent| {
        let message = crate::app::Message::Bus(crate::daemon_connection::Event::Daemon(event));
        live.app.borrow_mut().message(message, std::time::Instant::now());
    };
    told(DaemonEvent::SignInStarted { attempt: 1, answer: Ok((3, "https://accounts.google.com".into())) });
    live.act(Action::CancelSignIn);
    told(DaemonEvent::SignInCancelled { number: 3, answer: Err("gone".into()) });
    live.act(Action::AddGoogleDrive);
    assert_eq!(field(&window, "Client ID").accessible_value().unwrap_or_default(), GOOGLE_CLIENT);
    assert_eq!(field(&window, "Client secret").accessible_value().unwrap_or_default(), "");
}

/// Add Nextcloud…: the dialog says what is wrong with an address as it is typed; Next asks how the
/// Nextcloud syncs, and Sign In… signs in at that server. The address is kept for the next try.
#[test]
fn a_nextcloud_is_added_by_its_servers_address() {
    let (window, live) = live(one_account());
    click(&window, "Add Account");
    click(&window, "Add Nextcloud…");
    click(&window, "Next");
    assert!(labelled(&window, "How should this Nextcloud sync?").is_empty(), "no address, no further");
    field(&window, "Server address").set_accessible_value("http://cloud.example.org");
    assert!(!labelled(&window, "The address must begin with https://, so that your password is sent encrypted.").is_empty());
    field(&window, "Server address").set_accessible_value(" cloud.example.org");
    click(&window, "Next");
    assert!(!labelled(&window, "How should this Nextcloud sync?").is_empty());
    radio(&window, "Read-only").invoke_accessible_default_action();
    click(&window, "Sign In…");
    let registration = AppRegistration { server: "cloud.example.org".into(), ..AppRegistration::default() };
    assert_eq!(
        live.calls(),
        [crate::daemon_connection::Call::Daemon(crate::daemon_connection::DaemonCall::SignIn { service: CloudService::Nextcloud, attempt: 1, registration, mode: READ_ONLY.into() })]
    );
}

/// A Nextcloud account has no app registration: Account Settings shows none, and no change of one.
#[test]
fn a_nextcloud_account_shows_no_app_registration() {
    let mut app = one_account();
    app.list.record_mut(PATH).unwrap().account.service = CloudService::Nextcloud;
    let (window, live) = live(app);
    live.act(Action::ShowPage("accountSettings".into()));
    assert!(!labelled(&window, "Two-way sync").is_empty(), "Account Settings is shown");
    assert!(labelled(&window, "App registration").is_empty());
}

/// A Google Drive account: the sidebar and the head name its service, Account Settings says its
/// client ID, and Change… asks for the client ID and the secret, which go by
/// `SetAppRegistrationWithSecret`.
#[test]
fn a_google_drive_accounts_registration_is_changed_with_its_secret() {
    let mut app = one_account();
    let record = app.list.record_mut(PATH).unwrap();
    record.account.service = CloudService::GoogleDrive;
    record.account.registration.client_id = GOOGLE_CLIENT.into();
    record.folder.source = "google-drive".into();
    app.show_page("accountSettings");
    let (window, live) = live(app);
    assert!(!labelled(&window, "Google Drive — Personal").is_empty());
    assert!(!labelled(&window, &format!("Your own: {GOOGLE_CLIENT}")).is_empty());
    click(&window, "Change…");
    assert_eq!(field(&window, "Client ID").accessible_value().unwrap_or_default(), GOOGLE_CLIENT);
    field(&window, "Client secret").set_accessible_value("GOCSPX-new");
    click(&window, "Sign In…");
    assert_eq!(
        live.calls(),
        [account_call(crate::account_connection::AccountCall::SetAppRegistrationWithSecret {
            registration: AppRegistration { client_id: GOOGLE_CLIENT.into(), secret: "GOCSPX-new".into(), ..AppRegistration::default() },
            call: 1
        })]
    );
}

#[test]
fn what_was_freed_up_stays_until_closed() {
    let mut app = one_account();
    app.list.record_mut(PATH).unwrap().free_up_result = "Freed up 1.00 GB.".into();
    let (window, _live) = live(app);
    let store = window.global::<crate::Store>();
    assert_eq!(store.get_status().free_up_result, "Freed up 1.00 GB.");
    click(&window, "Close");
    assert_eq!(store.get_status().free_up_result, "");
}

#[test]
fn status_leads_to_issues_when_something_needs_the_user() {
    let mut app = one_account();
    app.list.record_mut(PATH).unwrap().conflict_count = 2;
    let (window, live) = live(app);
    let line = window.global::<crate::Store>().get_status().issues_line;
    assert!(!line.is_empty());
    click(&window, &line);
    assert_eq!(live.app.borrow().page, "issues");
}

#[test]
fn the_hold_settings_ask_the_service() {
    let mut app = one_account();
    app.show_page("settings");
    let (window, live) = live(app);
    let metered = switch(&window, "Pause on metered connections");
    let on = metered.accessible_checked().unwrap();
    metered.invoke_accessible_default_action();
    assert_eq!(
        live.calls(),
        [crate::daemon_connection::Call::Daemon(crate::daemon_connection::DaemonCall::SetPauseOnMetered(!on))]
    );
}

/// Where History is in the window, once the page is laid out and the event loop turned. The
/// search lays the page out, as a frame drawn would; the turn after it scrolls.
fn history_top(window: &MainWindow) -> f32 {
    let history = || {
        labelled(window, "History")
            .into_iter()
            .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button))
    };
    let _ = history();
    slint::platform::update_timers_and_animations();
    history().expect("History").absolute_position().y
}

/// A notice that leads to History, folded on the Status shown, or while Settings is shown:
/// History opens at the top of the page, under its header and the card's margin.
#[test]
fn a_notice_brings_history_to_the_top_of_the_page() {
    let mut app = one_account();
    app.list.record_mut(PATH).unwrap().activity = (0..40)
        .map(|at| k1drive_dbus::rows::Event { at, kind: "downloaded".into(), path: format!("/home/u/OneDrive/{at}.txt"), detail: String::new() })
        .collect();
    let (window, live) = live(app);
    window.window().set_size(slint::LogicalSize::new(900.0, 600.0));
    let notice = || {
        live.app.borrow_mut().show_account(None, "history", std::time::Instant::now());
        live.show();
    };
    notice();
    let top = history_top(&window);
    assert!(top < 150.0, "on Status, History is at {top}");

    live.act(Action::ShowPage("settings".into()));
    assert!(labelled(&window, "History").is_empty(), "Settings is shown");
    notice();
    let top = history_top(&window);
    assert!(top < 150.0, "from Settings, History is at {top}");
}

fn press(window: &MainWindow, key: slint::platform::Key) {
    let text: slint::SharedString = key.into();
    window.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: text.clone() });
    window.window().dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
}

/// The keys stay in a dialog: Tab goes round its buttons, never to the page under it, Shift+Tab
/// goes back from the first to the last, and Escape answers no.
#[test]
fn a_dialog_keeps_the_keys() {
    use slint::platform::Key;
    let mut app = one_account();
    app.list.record_mut(PATH).unwrap().folder.pinned_count = 2;
    let (window, live) = live(app);
    let open = || {
        click(&window, "Free Up Space…");
        assert!(!labelled(&window, "Cancel").is_empty(), "the question is asked");
    };

    // Free Up Space, Cancel, and round to Free Up Space again.
    open();
    for _ in 0..3 {
        press(&window, Key::Tab);
    }
    press(&window, Key::Space);
    assert_eq!(live.calls(), [account_call(crate::account_connection::AccountCall::FreeUpSpace)]);
    assert!(live.app.borrow().dialog.is_none());

    live.app.borrow_mut().list.record_mut(PATH).unwrap().freeing_up = false;
    live.show();
    open();
    press(&window, Key::Backtab);
    press(&window, Key::Space);
    assert!(live.app.borrow().dialog.is_none(), "Cancel answers");
    assert_eq!(live.calls(), []);

    open();
    press(&window, Key::Escape);
    assert!(live.app.borrow().dialog.is_none(), "Escape answers no");
    assert_eq!(live.calls(), []);
}

/// The drawer of a narrow window closes once the window is wide enough for the sidebar, and
/// does not open again by itself when it narrows.
#[test]
fn the_drawer_does_not_open_again_by_itself() {
    let (window, _live) = live(one_account());
    window.window().set_size(slint::LogicalSize::new(360.0, 600.0));
    click(&window, "Show the sidebar");
    assert!(!labelled(&window, "Add Account").is_empty(), "the drawer opens");
    window.window().set_size(slint::LogicalSize::new(900.0, 600.0));
    // The event loop's turn after the resize.
    slint::platform::update_timers_and_animations();
    assert!(!labelled(&window, "Add Account").is_empty(), "the sidebar shows");
    window.window().set_size(slint::LogicalSize::new(360.0, 600.0));
    slint::platform::update_timers_and_animations();
    assert!(labelled(&window, "Add Account").is_empty(), "the drawer opened again by itself");
}

/// The desktop's dialog that picks a folder stands on its own, with the window shown: the window
/// waits under its smoke, which says why, and an account chosen in the sidebar is not taken until
/// that dialog closes.
#[test]
fn the_window_waits_for_a_folder_dialog_on_its_own() {
    let (window, live) = live(two_accounts());
    let shown = || live.app.borrow().current().map(|record| record.account.label.clone());
    let work = || {
        labelled(&window, "OneDrive — Work")
            .into_iter()
            .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Tab))
            .expect("Work in the sidebar")
    };
    live.act(Action::ChooseFolder);
    live.app.borrow_mut().message(crate::app::Message::FolderDialogOpened { over_window: false }, std::time::Instant::now());
    live.show();
    assert_eq!(window.global::<crate::Store>().get_window().dialog, "chooseFolder");
    assert_eq!(labelled(&window, "Choose the Folder in the Open Dialog").len(), 1);
    work().invoke_accessible_default_action();
    assert_eq!(shown().as_deref(), Some("Personal"));

    live.app.borrow_mut().message(crate::app::Message::FolderPicked(None), std::time::Instant::now());
    live.show();
    assert_eq!(window.global::<crate::Store>().get_window().dialog, "");
    work().invoke_accessible_default_action();
    assert_eq!(shown().as_deref(), Some("Work"));
}

/// While the desktop's dialog that picks a folder stands over the window, the window is under a
/// smoke that says so and takes the keys: Tab reaches only its Type the Path Instead, and
/// nothing on the page is pressed.
#[test]
fn the_window_under_the_folder_dialog_takes_no_keys() {
    use slint::platform::Key;
    let (window, live) = live(one_account());
    live.act(Action::ChooseFolder);
    live.app.borrow_mut().message(crate::app::Message::FolderDialogOpened { over_window: true }, std::time::Instant::now());
    live.show();
    assert_eq!(window.global::<crate::Store>().get_window().dialog, "chooseFolder");
    assert_eq!(labelled(&window, "Choose the Folder in the Open Dialog").len(), 1);
    live.commands.borrow_mut().clear();
    for _ in 0..5 {
        press(&window, Key::Tab);
    }
    press(&window, Key::Space);
    assert_eq!(*live.commands.borrow(), [crate::app::Command::StopChoosingFolder]);
    assert_eq!(live.app.borrow().page, "status");
    assert_eq!(live.app.borrow().dialog.as_ref().map(|dialog| dialog.kind.as_str()), Some(crate::window_view::TYPED_FOLDER));
}

/// A window taller than the page leaves the room under it: the cards keep their height, and
/// what comes after them stays where it was.
#[test]
fn a_taller_window_leaves_room_under_the_page() {
    let (window, live) = live(one_account());
    let history_at = |height: f32| {
        window.window().set_size(slint::LogicalSize::new(900.0, height));
        live.show();
        history_top(&window)
    };
    assert_eq!(history_at(700.0), history_at(2000.0));
}

/// The sidebar lists every account with the state of its sync and its space, the one shown
/// chosen; a click shows another. Add Account's menu, as KDE's: a click or the arrows, which go round, and Return choose one
/// of its four lines.
#[test]
fn the_sidebar_lists_the_accounts_and_adds_one_from_its_menu() {
    use slint::platform::Key;
    let (window, recorder) = show(&two_accounts());
    let tab = |label: &str| {
        labelled(&window, label)
            .into_iter()
            .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Tab))
            .unwrap_or_else(|| panic!("{label} in the sidebar"))
    };
    assert_eq!(tab("OneDrive — Personal").accessible_item_selected(), Some(true));
    assert_eq!(tab("OneDrive — Personal").accessible_description().unwrap_or_default(), "Up to date");
    assert_eq!(tab("OneDrive — Work").accessible_item_selected(), Some(false));
    assert!(!labelled(&window, "412.00 GiB used").is_empty() && !labelled(&window, "612.00 GiB left").is_empty());
    tab("OneDrive — Work").invoke_accessible_default_action();

    let open = || click(&window, "Add Account");
    open();
    press(&window, Key::DownArrow);
    press(&window, Key::Return);
    assert!(labelled(&window, "Add OneDrive…").is_empty(), "the menu closed");
    open();
    press(&window, Key::DownArrow);
    press(&window, Key::DownArrow);
    press(&window, Key::Return);
    open();
    press(&window, Key::UpArrow);
    press(&window, Key::Return);
    open();
    press(&window, Key::UpArrow);
    press(&window, Key::UpArrow);
    press(&window, Key::Return);
    open();
    press(&window, Key::DownArrow);
    press(&window, Key::DownArrow);
    press(&window, Key::DownArrow);
    press(&window, Key::DownArrow);
    press(&window, Key::DownArrow);
    press(&window, Key::Return);
    open();
    click(&window, "Add OneDrive with Own Application…");
    assert_eq!(
        *recorder.actions.borrow(),
        [
            Action::SelectAccount(1),
            Action::AddAccount,
            Action::AddWithOwnApplication,
            Action::AddNextcloud,
            Action::AddGoogleDrive,
            Action::AddAccount,
            Action::AddWithOwnApplication
        ]
    );
}

/// An account chosen over Settings shows its Status; while Settings shows, no account is chosen.
#[test]
fn an_account_chosen_over_settings_shows_its_status() {
    let mut app = two_accounts();
    app.show_page("settings");
    let (window, recorder) = show(&app);
    let personal = labelled(&window, "OneDrive — Personal")
        .into_iter()
        .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Tab))
        .expect("Personal in the sidebar");
    assert_eq!(personal.accessible_item_selected(), Some(false), "no account is chosen over Settings");
    personal.invoke_accessible_default_action();
    assert_eq!(*recorder.actions.borrow(), [Action::SelectAccount(0), Action::ShowPage("status".into())]);
}

/// Tab reaches the accounts first, then Add Account, Settings and the lines of the foot, then
/// the buttons of the head and the tabs, Status, Issues, Space and Account Settings; Return or
/// Space does what a click does: Add Account's menu opens, a page is shown.
#[test]
fn the_keyboard_reaches_the_sidebar_the_head_and_the_tabs() {
    use slint::platform::Key;
    let (window, live) = live(one_account());
    // The account, then Add Account.
    press(&window, Key::Tab);
    press(&window, Key::Tab);
    press(&window, Key::Return);
    assert!(!labelled(&window, "Add OneDrive…").is_empty(), "Add Account's menu is open");
    press(&window, Key::Escape);
    assert!(labelled(&window, "Add OneDrive…").is_empty(), "the menu closed");
    // Settings; the foot's version, its link and the service's other build; Sync Now, Pause
    // and Open Folder; Status, then Issues.
    for _ in 0..9 {
        press(&window, Key::Tab);
    }
    press(&window, Key::Return);
    assert_eq!(live.app.borrow().page, "issues");
    // Space, then Account Settings.
    for page in ["space", "accountSettings"] {
        press(&window, Key::Tab);
        window.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: " ".into() });
        window.window().dispatch_event(slint::platform::WindowEvent::KeyReleased { text: " ".into() });
        assert_eq!(live.app.borrow().page, page);
    }
}

/// A row that is a button, as Start Service, is reached with Tab and done with Return.
#[test]
fn a_row_that_is_a_button_is_done_from_the_keyboard() {
    use slint::platform::Key;
    let app = App::new(AccountList::new(String::new(), "1", "c"), DesktopSettings::default(), "/home/u".into());
    let (window, recorder) = show(&app);
    for _ in 0..20 {
        press(&window, Key::Tab);
        press(&window, Key::Return);
        if recorder.actions.borrow().contains(&Action::StartService) {
            return;
        }
    }
    panic!("Tab never reached Start Service: {:?}", recorder.actions.borrow());
}

/// The service's log takes the height the window leaves: tall in a tall window, and its
/// buttons still inside the window at its least height.
#[test]
fn the_service_log_takes_the_height_the_window_leaves() {
    let app = App::new(AccountList::new(String::new(), "1", "c"), DesktopSettings::default(), "/home/u".into());
    let (window, live) = live(app);
    live.act(Action::ShowServiceLog);
    let foot = |height: f32| {
        window.window().set_size(slint::LogicalSize::new(900.0, height));
        live.show();
        let close = labelled(&window, "Close").into_iter().next().expect("the Close button");
        close.absolute_position().y + close.size().height
    };
    let tall = foot(900.0);
    assert!(tall > 700.0 && tall <= 900.0, "in a tall window the buttons end at {tall}");
    let least = foot(320.0);
    assert!(least <= 320.0, "at the least height the buttons end at {least}");
}

/// With no dialog of the desktop to pick a folder, the window's own takes it typed.
#[test]
fn a_folder_is_typed_in_the_windows_own_dialog() {
    let mut app = one_account();
    app.action(Action::ChooseFolder, std::time::Instant::now());
    app.message(crate::app::Message::NoFolderChooser, std::time::Instant::now());
    let (window, recorder) = show(&app);
    labelled(&window, "Folder").into_iter().next().expect("the field").set_accessible_value("~/OneDrive");
    click(&window, "Use This Folder");
    assert_eq!(*recorder.actions.borrow(), [Action::FolderTyped("~/OneDrive".into())]);
}

/// A folder typed is sent to the service as it is, and the dialog stays open while the service
/// sets it up: it says so under the field, which takes nothing more, nor does Cancel, until the
/// answer.
#[test]
fn a_folder_typed_is_set_up_with_the_dialog_open() {
    let mut app = one_account();
    app.action(Action::ChooseFolder, std::time::Instant::now());
    app.message(crate::app::Message::NoFolderChooser, std::time::Instant::now());
    let (window, live) = live(app);
    field(&window, "Folder").set_accessible_value("~/OneDrive");
    click(&window, "Use This Folder");
    live.show();
    assert_eq!(window.global::<crate::Store>().get_window().dialog, "typedFolder");
    assert_eq!(labelled(&window, "Setting up ~/OneDrive…").len(), 1);
    for label in ["Use This Folder", "Cancel"] {
        let button = labelled(&window, label).into_iter().find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button));
        assert_eq!(button.expect(label).accessible_enabled(), Some(false), "{label}");
    }
}

/// A folder picked is sent to the service as it is, and the smoke stays while the service sets
/// it up, saying so. One it refuses is said by the refusal's name in a message of its own: what
/// to choose instead and what is wrong, and nothing opens by itself. Choose Another Folder… asks
/// for the desktop's dialog again; Cancel closes the message. Use Another Folder forgets the
/// account's folder first, and the folder picked is registered once that is done.
#[test]
fn a_folder_refused_is_said_in_a_message_that_offers_another() {
    use crate::account_connection::{AccountEvent, CallError};
    use crate::app::{Command, Message};
    use crate::daemon_connection::Event;
    use k1drive_dbus::RefusalValues;
    let path = || zbus::OwnedObjectPath::try_from(PATH).unwrap();
    let refused = |name: &str, why: Option<&str>| CallError {
        name: format!("{}.{name}", k1drive_dbus::ERROR_PREFIX),
        message: "the service's own words".into(),
        values: RefusalValues { path: None, why: why.map(str::to_owned) },
    };
    // Asked by Choose Folder, or by Use Another Folder, which leaves the folder the account has.
    let cases = [
        ("NotEmpty", None, false, "/home/u/Docs", "Choose an Empty Folder", "~/Docs is not empty. Hidden files count too."),
        ("ForeignFolder", None, false, "/home/u/Old", "Choose an Empty Folder", "~/Old holds the files of another account's folder."),
        ("Overlaps", None, false, "/home/u/Work/a", "Choose Another Folder", "~/Work/a is used by another account."),
        ("Unsupported", Some("no such folder"), true, "/home/u/New", "Choose Another Folder", "~/New cannot be used as this account's folder: no such folder."),
    ];
    let accounts = || {
        let mut app = two_accounts();
        // Settled, as `live` settles it: a dialog opened in the first change would close.
        app.action(Action::Search(String::new()), std::time::Instant::now());
        app
    };
    let (window, live) = live(accounts());
    let dialog = || window.global::<crate::Store>().get_window().dialog;
    for (name, why, replace, folder, title, reason) in cases {
        *live.app.borrow_mut() = accounts();
        live.show();
        let message = |message| {
            live.app.borrow_mut().message(message, std::time::Instant::now());
            live.show();
        };
        let pick = || {
            if replace {
                live.act(Action::OpenDialog("anotherFolder".into()));
                live.act(Action::AcceptDialog);
            } else {
                live.act(Action::ChooseFolder);
            }
            assert_eq!(live.commands.borrow_mut().drain(..).filter(|command| *command == Command::ChooseFolder).count(), 1, "{name}");
            message(Message::FolderPicked(Some(folder.to_owned())));
            assert_eq!(dialog(), "chooseFolder", "{name}: the smoke stays while the service sets the folder up");
            assert_eq!(labelled(&window, "Setting Up the Folder").len(), 1, "{name}");
            assert!(labelled(&window, "Type the Path Instead").is_empty(), "{name}: nothing to press while the service sets it up");
            if replace {
                message(Message::Bus(Event::Account(path(), AccountEvent::Unregistered { register: folder.to_owned(), answer: Ok(()) })));
                assert_eq!(dialog(), "chooseFolder", "{name}: the change goes on to the Register");
            }
            message(Message::Bus(Event::Account(path(), AccountEvent::FolderRegistered { folder: folder.to_owned(), answer: Err(refused(name, why)) })));
        };

        pick();
        assert_eq!(dialog(), if replace { "refusedAnotherFolder" } else { "refusedFolder" }, "{name}");
        assert_eq!(labelled(&window, title).len(), 1, "{name}: {title}");
        assert_eq!(labelled(&window, reason).len(), 1, "{name}: {reason}");
        live.commands.borrow_mut().clear();
        click(&window, "Choose Another Folder…");
        assert_eq!(*live.commands.borrow(), [Command::ChooseFolder], "{name}");
        assert_eq!(dialog(), "chooseFolder", "{name}");
        live.app.borrow_mut().message(Message::FolderPicked(None), std::time::Instant::now());
        live.commands.borrow_mut().clear();

        pick();
        live.commands.borrow_mut().clear();
        click(&window, "Cancel");
        assert!(live.commands.borrow().is_empty(), "{name}");
        assert_eq!(dialog(), "", "{name}");
    }
}

/// Under the desktop's dialog that picks a folder, Type the Path Instead is reached with Tab and
/// pressed with Return.
#[test]
fn type_the_path_instead_is_pressed_from_the_keyboard() {
    use slint::platform::Key;
    let mut app = one_account();
    app.action(Action::ChooseFolder, std::time::Instant::now());
    app.message(crate::app::Message::FolderDialogOpened { over_window: true }, std::time::Instant::now());
    let (window, recorder) = show(&app);
    press(&window, Key::Tab);
    press(&window, Key::Return);
    assert_eq!(*recorder.actions.borrow(), [Action::TypeFolderInstead]);
}

/// At the window's least size, a dialog's buttons stay in the window, and what does not fit
/// above them scrolls.
#[test]
fn a_dialogs_buttons_stay_in_the_least_window() {
    let (window, live) = live(one_account());
    window.window().set_size(slint::LogicalSize::new(320.0, 320.0));
    let in_window = |labels: [&str; 2]| {
        for label in labels {
            let button = labelled(&window, label)
                .into_iter()
                .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button))
                .unwrap_or_else(|| panic!("no {label} button"));
            let (top, bottom) = (button.absolute_position().y, button.absolute_position().y + button.size().height);
            let (left, right) = (button.absolute_position().x, button.absolute_position().x + button.size().width);
            assert!(top >= 0.0 && bottom <= 320.0 && left >= 0.0 && right <= 320.0, "{label} is at {left}..{right} × {top}..{bottom}");
        }
    };
    for (opening, accept) in [(Action::AddWithOwnApplication, "Next"), (Action::AddGoogleDrive, "Next"), (Action::AddAccount, "Sign In…")] {
        live.act(Action::CloseDialog);
        live.act(opening);
        live.show();
        in_window([accept, "Cancel"]);
    }
    // The card of the sign-in that Sign In… started.
    live.act(Action::AddInMode(READ_ONLY.into()));
    in_window(["Open Browser Again", "Cancel"]);
}

/// The cards take the page's width, however wide the window is.
#[test]
fn the_cards_widen_with_the_window() {
    let (window, _live) = live(one_account());
    window.window().set_size(slint::LogicalSize::new(1600.0, 4000.0));
    let history = labelled(&window, "History")
        .into_iter()
        .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button))
        .expect("History");
    let width = history.size().width;
    // The window less the sidebar, 256 px, and the page's margins.
    assert!(width > 1250.0, "History's card is {width} wide");
}

/// At the size the window opens with, Status shows History without scrolling.
#[test]
fn the_window_opens_with_history_in_sight() {
    let (window, _live) = live(one_account());
    window.window().set_size(slint::LogicalSize::new(64.0 * 16.0, 50.0 * 16.0));
    let history = labelled(&window, "History")
        .into_iter()
        .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button))
        .expect("History");
    let bottom = history.absolute_position().y + history.size().height;
    assert!(bottom <= 800.0, "History ends at {bottom}");
}

/// A sign-in that failed says why and offers Try Again, not the two ways again: Try Again signs in
/// as before.
#[test]
fn a_failed_sign_in_offers_to_try_again() {
    let (window, live) = live(one_account());
    click(&window, "Add Account");
    click(&window, "Add OneDrive…");
    radio(&window, "Read-only").invoke_accessible_default_action();
    click(&window, "Sign In…");
    assert_eq!(live.calls(), [sign_in(READ_ONLY)]);
    let refused = DaemonEvent::SignInStarted { attempt: 1, answer: Err("no listener".into()) };
    live.app.borrow_mut().message(crate::app::Message::Bus(crate::daemon_connection::Event::Daemon(refused)), std::time::Instant::now());
    live.show();
    // The test's service is another build than the window: why says to restart it.
    let why = live.app.borrow().list.failed_sign_in.as_ref().unwrap().why.clone();
    assert!(why.starts_with("The K1Drive service is another build"), "{why}");
    assert!(!labelled(&window, &why).is_empty());
    assert!(labelled(&window, "Add OneDrive…").is_empty() && labelled(&window, "Add Google Drive…").is_empty());
    click(&window, "Try Again");
    let again = crate::daemon_connection::Call::Daemon(crate::daemon_connection::DaemonCall::SignIn {
        service: CloudService::OneDrive,
        attempt: 2,
        registration: AppRegistration::default(),
        mode: READ_ONLY.into(),
    });
    assert_eq!(live.calls(), [again]);
    assert!(!labelled(&window, "Sign In in Your Browser").is_empty());
}

/// Issues lists what was removed in a shared folder, and its two buttons answer for the folder.
#[test]
fn the_buttons_of_a_shared_folders_removals_answer_for_it() {
    let mut app = one_account();
    app.show_page("issues");
    app.list.record_mut(PATH).unwrap().queue.removals_to_confirm = vec![k1drive_dbus::rows::RemovalsToConfirm { path: "/home/u/OneDrive/Trips".into(), count: 2 }];
    let (window, recorder) = show(&app);
    window.window().set_size(slint::LogicalSize::new(900.0, 3000.0));
    assert!(!labelled(&window, "2 items removed here are still in the owner's OneDrive").is_empty());
    click(&window, "Delete for Everyone");
    click(&window, "Restore");
    let answered = |answer| Action::AnswerRemovals("/home/u/OneDrive/Trips".into(), answer);
    assert_eq!(*recorder.actions.borrow(), [answered(RemovalsAnswer::Delete), answered(RemovalsAnswer::Restore)]);
}

/// `one_account` on its Space page, with the folder read: Photos, of 900 bytes, and notes.txt.
fn space_read() -> App {
    use k1drive_dbus::rows::{SpaceBreakdown, SpaceEntry, SpaceUsage, SPACE_DIRECTORY, SPACE_FILE};
    let mut app = one_account();
    app.action(Action::ShowPage("space".into()), std::time::Instant::now());
    let usage = |cloud_bytes| SpaceUsage { cloud_bytes, device_bytes: 0, cloud_files: 1, device_files: 0 };
    let entry = |name: &str, kind: &str, bytes| SpaceEntry { parent: 0, name: name.into(), kind: kind.into(), items: 0, usage: usage(bytes) };
    let answer = Ok(SpaceBreakdown { usage: usage(1000), entries: vec![entry("Photos", SPACE_DIRECTORY, 900), entry("notes.txt", SPACE_FILE, 100)] });
    app.list.record_mut(PATH).unwrap().apply(crate::account_connection::AccountEvent::SpaceRead { read: 1, answer });
    app
}

/// Tab reaches the choice of chart and table and the table's rows: the arrows pick a row, Return
/// opens its folder.
#[test]
fn the_space_page_is_used_from_the_keyboard() {
    use slint::platform::Key;
    let (window, live) = live(space_read());
    let is_table = || live.app.borrow().list.record(PATH).unwrap().space.display == crate::space_page::SpaceDisplay::Table;
    // Up to the tabs, then Space's own controls.
    for _ in 0..13 {
        press(&window, Key::Tab);
    }
    for _ in 0..6 {
        press(&window, Key::Tab);
        if labelled(&window, "Table").iter().any(|tab| tab.accessible_item_selected() == Some(false)) {
            press(&window, Key::Return);
        }
        if is_table() {
            break;
        }
    }
    assert!(is_table(), "Tab never reached Table");
    live.calls();
    for _ in 0..7 {
        press(&window, Key::Tab);
        press(&window, Key::DownArrow);
        if live.app.borrow().list.record(PATH).unwrap().space.picked.is_some() {
            press(&window, Key::Return);
            let opened = crate::account_connection::AccountCall::SpaceBreakdown { read: 2, path: "/home/u/OneDrive/Photos".into() };
            assert_eq!(live.calls(), [account_call(opened)]);
            return;
        }
    }
    panic!("Tab never reached the rows");
}

/// At the window's usual size every column and the buttons are inside it; in a wide one the
/// panel is beside the table.
#[test]
fn the_space_table_fits_the_window_at_its_usual_size() {
    let mut app = space_read();
    app.action(Action::Space(crate::space_page::SpaceAction::ShowDisplay(crate::space_page::SpaceDisplay::Table)), std::time::Instant::now());
    let (window, live) = live(app);
    let button = |label: &str| {
        let found = labelled(&window, label).into_iter().find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button));
        let found = found.unwrap_or_else(|| panic!("nothing is labelled {label}"));
        let (at, size) = (found.absolute_position(), found.size());
        (at.x, at.y, at.x + size.width, at.y + size.height)
    };
    for width in [1024.0, 1440.0] {
        window.window().set_size(slint::LogicalSize::new(width, 800.0));
        live.show();
        let (head, open) = (button("Files on This Device"), button("Open in File Manager"));
        assert!(head.2 <= width, "at {width} the last column ends at {}", head.2);
        assert!(open.2 <= width && open.3 <= 800.0, "at {width} the button ends at {}, {}", open.2, open.3);
        assert_eq!(open.0 >= head.2, width == 1440.0, "the panel is beside the table in a wide window alone");
    }
}

/// Where the choice Table ends in a window of the usual width, with the directory `wanted` open.
fn table_choice_end(wanted: Vec<String>) -> f32 {
    let mut app = space_read();
    let record = app.list.record_mut(PATH).unwrap();
    record.space.wanted = wanted;
    let crate::account_connection::AccountCall::SpaceBreakdown { read, .. } = record.space.read("/home/u/OneDrive") else { panic!("a reading") };
    record.apply(crate::account_connection::AccountEvent::SpaceRead { read, answer: Ok(Default::default()) });
    let (window, live) = live(app);
    window.window().set_size(slint::LogicalSize::new(1024.0, 800.0));
    live.show();
    let table = labelled(&window, "Table").into_iter().find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Tab)).expect("the choice Table");
    table.absolute_position().x + table.size().width
}

#[test]
fn long_names_leave_the_choices_of_the_space_page_in_the_window() {
    let end = table_choice_end(vec!["long name ".repeat(20), "another ".repeat(20)]);
    assert!(end <= 1024.0, "Table ends at {end}");
}

#[test]
fn a_deep_path_leaves_the_choices_of_the_space_page_in_the_window() {
    let end = table_choice_end(vec!["folder".to_owned(); 60]);
    assert!(end <= 1024.0, "Table ends at {end}");
}

/// The Space page as `display` shows it, with the menu of Photos asked by `ask` and answered: the
/// calls its first entry makes, and the second.
fn menu_calls(display: crate::space_page::SpaceDisplay, ask: impl Fn(&MainWindow, &Live)) -> Vec<Vec<crate::daemon_connection::Call>> {
    use crate::account_connection::{AccountCall, AccountEvent};
    use crate::item_menu::{AlwaysKeep, FreeUpOffer, MenuOffers};
    use slint::platform::Key;
    let mut app = space_read();
    app.action(Action::Space(crate::space_page::SpaceAction::ShowDisplay(display)), std::time::Instant::now());
    let (window, live) = live(app);
    (1..=2)
        .map(|entry| {
            live.calls();
            ask(&window, &live);
            let asked = AccountCall::ItemMenu { number: entry, path: "/home/u/OneDrive/Photos".into() };
            assert_eq!(live.calls(), [account_call(asked)]);
            let offers = MenuOffers { always_keep: AlwaysKeep::On, free_up: FreeUpOffer::Enabled };
            live.app.borrow_mut().list.record_mut(PATH).unwrap().apply(AccountEvent::ItemMenuRead { number: entry, answer: Ok(offers) });
            live.show();
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(1));
            for _ in 0..entry {
                press(&window, Key::DownArrow);
            }
            press(&window, Key::Return);
            live.calls()
        })
        .collect()
}

/// What the entries of the menu of Photos, which a pin holds, ask of the service.
fn photos_menu_calls() -> Vec<Vec<crate::daemon_connection::Call>> {
    use crate::account_connection::AccountCall;
    let photos = || "/home/u/OneDrive/Photos".to_owned();
    vec![vec![account_call(AccountCall::SetAlwaysKeep { path: photos(), keep: false })], vec![account_call(AccountCall::FreeUp(photos()))]]
}

/// A right click in the middle of what is labelled Photos and has this role.
fn right_click_photos(window: &MainWindow, role: i_slint_backend_testing::AccessibleRole) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let photos = labelled(window, "Photos").into_iter().find(|element| element.accessible_role() == Some(role)).expect("Photos");
    let (at, size) = (photos.absolute_position(), photos.size());
    let position = slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    window.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Right });
    window.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Right });
}

#[test]
fn a_right_click_on_a_row_of_the_space_table_opens_its_menu() {
    let calls = menu_calls(crate::space_page::SpaceDisplay::Table, |window, _| right_click_photos(window, i_slint_backend_testing::AccessibleRole::ListItem));
    assert_eq!(calls, photos_menu_calls());
}

#[test]
fn a_right_click_on_a_sector_of_the_space_chart_opens_its_menu() {
    let calls = menu_calls(crate::space_page::SpaceDisplay::Chart, |window, _| right_click_photos(window, i_slint_backend_testing::AccessibleRole::Text));
    assert_eq!(calls, photos_menu_calls());
}

#[test]
fn the_menu_key_opens_the_menu_of_the_row_picked() {
    use slint::platform::Key;
    let calls = menu_calls(crate::space_page::SpaceDisplay::Table, |window, live| {
        for _ in 0..40 {
            if live.app.borrow().list.record(PATH).unwrap().space.picked.is_some() {
                return press(window, Key::Menu);
            }
            press(window, Key::Tab);
            press(window, Key::DownArrow);
        }
        panic!("Tab never reached the rows");
    });
    assert_eq!(calls, photos_menu_calls());
}

/// With all a Google account's legend and a long path, the choices, the buttons and every entry of
/// the legend are inside the window at any width it can have.
#[test]
fn the_space_page_fits_a_narrow_window() {
    use crate::account_connection::{AccountCall, AccountEvent};
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    let mut app = space_read();
    let record = app.list.record_mut(PATH).unwrap();
    record.account.service = CloudService::GoogleDrive;
    record.account.quota_used = 10 << 30;
    record.account.quota_total = 100 << 30;
    record.account.quota_in_recycle_bin = 1 << 30;
    record.account.quota_in_other_services = 2 << 30;
    let AccountCall::SpaceBreakdown { read, .. } = record.space.read("/home/u/OneDrive") else { panic!("a reading") };
    record.apply(AccountEvent::SpaceRead { read, answer: Ok(Default::default()) });
    record.space.wanted = vec!["a long name".to_owned(); 8];
    record.space.read("/home/u/OneDrive");
    record.apply(AccountEvent::SpaceRead { read: read + 1, answer: Ok(Default::default()) });
    let (window, live) = live(app);
    let of_role = |label: &str, role| labelled(&window, label).into_iter().filter(|element| element.accessible_role() == Some(role)).collect::<Vec<_>>();
    let ends = |element: &ElementHandle| (element.absolute_position().x + element.size().width, element.absolute_position().y + element.size().height);
    // Where the choices go under the path, and the legend takes another line, depends on the font:
    // widths all along. And each side of those where the panel goes under the chart or the table,
    // and where the sidebar is folded.
    let mut widths: Vec<f32> = (320..=1440).step_by(48).map(|width| width as f32).collect();
    widths.extend([639.0, 640.0, 671.0, 672.0, 895.0, 896.0, 1439.0, 1440.0]);
    for table in [false, true] {
        let display = if table { crate::space_page::SpaceDisplay::Table } else { crate::space_page::SpaceDisplay::Chart };
        live.act(Action::Space(crate::space_page::SpaceAction::ShowDisplay(display)));
        for &width in &widths {
            window.window().set_size(slint::LogicalSize::new(width, 800.0));
            live.show();
            let legend: Vec<_> = ElementHandle::find_by_element_type_name(&window, "LegendEntry").collect();
            assert_eq!(legend.len(), 5, "at {width}");
            let mut choices = of_role("Table", AccessibleRole::Tab);
            let basis = of_role("On This Device", AccessibleRole::Tab);
            assert_eq!(basis.is_empty(), table, "the table has both sizes");
            choices.extend(basis);
            let free_up = of_role("Free Up Space", AccessibleRole::Button);
            assert!(!choices.is_empty() && !free_up.is_empty(), "at {width}");
            for element in legend.iter().chain(&choices).chain(&free_up) {
                let (right, bottom) = ends(element);
                assert!(element.absolute_position().x >= 0.0 && right <= width && bottom <= 800.0, "table {table}, at {width}: {:?} ends at {right}, {bottom}", element.accessible_label());
            }
            // The lines of the legend push what is under it down.
            let legend_ends = legend.iter().map(|entry| ends(entry).1).fold(0.0, f32::max);
            assert!(choices.iter().all(|choice| choice.absolute_position().y >= legend_ends), "table {table}, at {width}: the legend ends at {legend_ends}");
        }
    }
}
