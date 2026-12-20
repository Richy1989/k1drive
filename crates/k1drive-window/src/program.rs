//! The running program: the window, the [`App`] it shows, and what the App's commands do
//! outside it — the daemon's calls on the tokio worker, the desktop's services, k1driverc.
//! Everything here lives on the event loop's thread; what the worker finds comes back to it as
//! a [`Message`] ([`deliver`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::winit_030::winit::event_loop::AsyncRequestSerial;
use slint::{ComponentHandle, Timer, TimerMode};

use crate::account_connection::RemovalsAnswer;
use crate::account_list::AccountList;
use crate::app::{Action, App, Command, Message};
use crate::app_registration::{self, AppRegistration};
use crate::autostart::Autostart;
use crate::daemon_connection::{Call, Connections, DaemonConnection, Event};
use crate::icons::IconCache;
use crate::window_settings::{self, WindowSettings};
use crate::account_status::AccountStatus;
use crate::desktop_notifications::{self, DesktopNotifications, NoticeClick};
use crate::notifier::Notice;
use crate::places_entries::PlacesEntries;
use crate::plasma_job_view::PlasmaJobView;
use crate::self_restart::SelfRestart;
use crate::single_instance::{self, Claim};
use crate::settings_view::DesktopSettings;
use crate::tray_icons::{self, TrayDeed, TrayEvent, TrayIcons};
use crate::view::{Shown, View};
use crate::window_view::STATUS;
use crate::{app_status, callbacks, folder_dialog, folder_text, opener, service_unit, time_text, Icons, MainWindow};

/// The running program.
pub struct Program {
    window: MainWindow,
    app: RefCell<App>,
    shown: RefCell<Shown>,
    /// The daemon's connection, once the session bus has answered.
    daemon: RefCell<Option<DaemonConnection>>,
    /// The calls made before it.
    waiting: RefCell<Vec<Call>>,
    runtime: tokio::runtime::Handle,
    config: WindowSettings,
    autostart: Autostart,
    tray: TrayIcons,
    /// A tray shows the items: closing the window leaves the program running.
    tray_host: Cell<bool>,
    /// The notification server's client, once the session bus has answered; and the notices
    /// sent before it.
    notifications: RefCell<Option<DesktopNotifications>>,
    waiting_notices: RefCell<Vec<Notice>>,
    /// Plasma's progress, once the session bus has answered.
    job_view: RefCell<Option<PlasmaJobView>>,
    places: RefCell<PlacesEntries>,
    self_restart: RefCell<SelfRestart>,
    /// The program restarts as the installed one when the event loop ends: in the background
    /// when its window was hidden.
    restart: Cell<Option<bool>>,
    /// What waits to be opened with the activation token asked of the compositor for it, by
    /// the request's serial ([`Program::open`]).
    openings: RefCell<Vec<(AsyncRequestSerial, Opening)>>,
    /// The request to the desktop's dialog that picks a folder, while its answer is waited for.
    folder_request: RefCell<Option<tokio::task::AbortHandle>>,
    _clock: Timer,
}

/// What the window opens outside it, in the program the desktop has for it.
enum Opening {
    Url(String),
    Folder(String),
    /// Files shown selected in the file manager.
    Items(Vec<String>),
}

thread_local! {
    static PROGRAM: RefCell<Option<Rc<Program>>> = const { RefCell::new(None) };
}

/// `deed` done with the program, when it runs.
fn with_program<T>(deed: impl FnOnce(&Program) -> T) -> Option<T> {
    let program = PROGRAM.with(|program| program.borrow().clone())?;
    Some(deed(&program))
}

/// The window's callbacks, handed to the program.
struct ToProgram;

impl callbacks::Handler for ToProgram {
    fn act(&self, action: Action) {
        with_program(|program| program.action(action));
    }

    fn rename_problem(&self, label: &str) -> String {
        with_program(|program| program.rename_problem(label)).unwrap_or_default()
    }

    fn space_sector_at(&self, x: i32, y: i32) -> i32 {
        with_program(|program| program.space_sector_at(x, y)).unwrap_or(crate::space_page::AT_NOTHING)
    }

    fn rename_ready(&self, label: &str) -> bool {
        with_program(|program| program.rename_ready(label)).unwrap_or_default()
    }

    fn registration_check(&self, typed: &AppRegistration) -> app_registration::Check {
        with_program(|program| program.registration_check(typed)).unwrap_or_default()
    }
}

/// Hands `message` to the program, from any thread.
fn deliver(message: Message) {
    let _ = slint::invoke_from_event_loop(move || {
        with_program(|program| program.message(message));
    });
}

/// A click in the tray, from the tokio worker.
fn send_tray(event: TrayEvent) {
    let _ = slint::invoke_from_event_loop(move || {
        with_program(|program| program.tray_event(event));
    });
}

/// A click on a notification, from the tokio worker.
fn send_notice_click(click: NoticeClick) {
    let _ = slint::invoke_from_event_loop(move || {
        with_program(|program| program.notice_click(click));
    });
}

/// A second start asked for the window, from the tokio worker.
fn send_activate(token: Option<String>) {
    let _ = slint::invoke_from_event_loop(move || {
        with_program(|program| program.show_window(token));
    });
}

/// Whether a tray shows the items, from the tokio worker.
fn send_tray_host(registered: bool) {
    let _ = slint::invoke_from_event_loop(move || {
        with_program(|program| program.tray_host.set(registered));
    });
}

impl Program {
    fn update(&self, commands: Vec<Command>) {
        self.run(commands);
        let now = time_text::now();
        let app = self.app.borrow();
        let view = View::of(&app, now);
        self.tray.show(tray_icons::layout(&app.list, app.desktop.tray_per_account, now));
        self.places.borrow_mut().reconcile(&app.list, app.desktop.show_in_places);
        let restart = self.self_restart.borrow_mut().wanted(&app.list.daemon_build_mismatch());
        drop(app);
        self.shown.borrow_mut().show(&self.window, view);
        if restart {
            self.restart.set(Some(!self.window.window().is_visible()));
            let _ = slint::quit_event_loop();
        }
    }

    /// The window is shown and has the focus.
    fn in_front(&self) -> bool {
        use slint::winit_030::WinitWindowAccessor;
        let window = self.window.window();
        window.is_visible() && window.with_winit_window(|winit| winit.has_focus()).unwrap_or(false)
    }

    /// Shows the window and gives it the focus, with the token of the click that asked for it.
    fn show_window(&self, token: Option<String>) {
        use slint::winit_030::WinitWindowAccessor;
        let window = self.window.window();
        if let Some(token) = token {
            // On Wayland a window takes the focus only as it is made, with the token: a hidden one
            // is gone and is made again on show; a shown one behind others is made again too,
            // unless the desktop's dialog that picks a folder stands over it: made again, it
            // would no longer be that dialog's parent.
            let folder_dialog = self.app.borrow().folder_dialog_over_window();
            if window.is_visible() && !folder_dialog && std::env::var_os("WAYLAND_DISPLAY").is_some() {
                let _ = window.hide();
            }
            std::env::set_var("XDG_ACTIVATION_TOKEN", token);
        }
        if let Err(error) = window.show() {
            tracing::warn!("could not show the window: {error}");
        }
        window.with_winit_window(|winit| winit.focus_window());
    }

    /// Asks for the user's attention when the window is not the active one: the desktop marks it,
    /// in its task bar, until it is. Not from a click, the window has no token to take the focus
    /// with (`show_window`).
    fn ask_attention(&self) {
        use slint::winit_030::{winit::window::UserAttentionType, WinitWindowAccessor};
        if !self.in_front() {
            self.window.window().with_winit_window(|winit| winit.request_user_attention(Some(UserAttentionType::Informational)));
        }
    }

    /// The one account needing attention, when exactly one does.
    fn needing_attention(&self) -> Option<zbus::zvariant::OwnedObjectPath> {
        let app = self.app.borrow();
        let now = time_text::now();
        let records = app.list.records();
        let statuses: Vec<AccountStatus> = records.iter().map(|record| AccountStatus::of(record, now)).collect();
        app_status::only_needing_attention(&statuses).map(|index| records[index].path.clone())
    }

    fn tray_event(&self, event: TrayEvent) {
        let now = Instant::now();
        match event.deed {
            // An account's own icon shows that account; the icon of them all, the one account
            // needing attention when exactly one does.
            TrayDeed::Activate => {
                let to_show = event.account.clone().or_else(|| self.needing_attention());
                if self.in_front() {
                    let current = self.app.borrow().current().map(|record| record.path.clone());
                    if event.account.is_some() && to_show != current {
                        let commands = self.app.borrow_mut().show_account(to_show.as_ref(), STATUS, now);
                        self.update(commands);
                    } else if !self.app.borrow().folder_dialog_over_window() {
                        let _ = self.window.window().hide();
                    }
                    return;
                }
                let commands = self.app.borrow_mut().show_account(to_show.as_ref(), STATUS, now);
                self.update(commands);
                self.show_window(event.token);
            }
            TrayDeed::OpenWindow => {
                let commands = self.app.borrow_mut().show_account(event.account.as_ref(), STATUS, now);
                self.update(commands);
                self.show_window(event.token);
            }
            // With the tray host's token, which the file manager takes itself.
            TrayDeed::OpenFolder(path) => self.spawn_opening(Opening::Folder(path), event.token),
            TrayDeed::Quit => {
                let _ = slint::quit_event_loop();
            }
            deed => {
                let commands = self.app.borrow_mut().folders(event.account.as_ref(), &deed, now);
                self.update(commands);
            }
        }
    }

    fn message(&self, message: Message) {
        let commands = self.app.borrow_mut().message(message, Instant::now());
        self.update(commands);
    }

    fn action(&self, action: Action) {
        let commands = self.app.borrow_mut().action(action, Instant::now());
        self.update(commands);
    }

    fn tick(&self) {
        let now = Instant::now();
        let mut commands = self.app.borrow_mut().set_window_shown(self.window.window().is_visible(), now);
        commands.extend(self.app.borrow_mut().tick(now));
        self.update(commands);
    }

    fn rename_problem(&self, label: &str) -> String {
        self.app.try_borrow().map(|app| app.rename_problem(label)).unwrap_or_default()
    }

    fn space_sector_at(&self, x: i32, y: i32) -> i32 {
        self.app.try_borrow().map_or(crate::space_page::AT_NOTHING, |app| app.space_sector_at(x, y))
    }

    fn rename_ready(&self, label: &str) -> bool {
        self.app.try_borrow().is_ok_and(|app| app.rename_ready(label))
    }

    fn registration_check(&self, typed: &AppRegistration) -> app_registration::Check {
        self.app.try_borrow().map(|app| app.registration_check(typed)).unwrap_or_default()
    }

    fn connected(&self, daemon: DaemonConnection) {
        for call in self.waiting.borrow_mut().drain(..) {
            daemon.call(call);
        }
        let notifications = DesktopNotifications::start(daemon.connections().unlimited.clone(), &self.runtime, send_notice_click);
        for notice in self.waiting_notices.borrow_mut().drain(..) {
            notifications.send(notice);
        }
        *self.notifications.borrow_mut() = Some(notifications);
        *self.job_view.borrow_mut() = Some(PlasmaJobView::start(daemon.connections().unlimited.clone(), &self.runtime));
        *self.daemon.borrow_mut() = Some(daemon);
    }

    /// Every job ended in Plasma; what finishes once they have gone out, if Plasma was reached.
    fn end_jobs(&self) -> Option<tokio::task::JoinHandle<()>> {
        let view = self.job_view.borrow_mut().take()?;
        for job in self.app.borrow_mut().end_jobs() {
            view.send(job);
        }
        Some(view.finish())
    }

    /// The notices that ask about removals are closed; what finishes once they are, if the bus was
    /// reached.
    fn end_notifications(&self) -> Option<tokio::task::JoinHandle<()>> {
        Some(self.notifications.borrow_mut().take()?.finish())
    }

    fn notify(&self, notice: Notice) {
        match self.notifications.borrow().as_ref() {
            Some(notifications) => notifications.send(notice),
            None => self.waiting_notices.borrow_mut().push(notice),
        }
    }

    /// Opens `opening` with an activation token the compositor gives the window, so that what
    /// opens comes to the front: asked for here, it comes as the window's event
    /// ([`Program::token_came`]). With no token to ask for, the window hidden or the compositor
    /// without the protocol, it opens at once, without one.
    fn open(&self, opening: Opening) {
        use slint::winit_030::winit::platform::startup_notify::WindowExtStartupNotify;
        use slint::winit_030::WinitWindowAccessor;
        match self.window.window().with_winit_window(|winit| winit.request_activation_token().ok()).flatten() {
            Some(serial) => self.openings.borrow_mut().push((serial, opening)),
            None => self.spawn_opening(opening, None),
        }
    }

    /// The compositor's token for the request `serial`: what waited for it opens.
    fn token_came(&self, serial: AsyncRequestSerial, token: String) {
        let opening = {
            let mut openings = self.openings.borrow_mut();
            let Some(at) = openings.iter().position(|(asked, _)| *asked == serial) else { return };
            openings.remove(at).1
        };
        self.spawn_opening(opening, Some(token));
    }

    fn spawn_opening(&self, opening: Opening, token: Option<String>) {
        match opening {
            Opening::Url(url) => {
                self.runtime.spawn(async move {
                    if let Err(error) = opener::open_uri(&url, token.as_deref()).await {
                        tracing::warn!("could not open {url}: {error}");
                    }
                });
            }
            Opening::Folder(path) => {
                // Before the session bus is reached, through the portal alone.
                let bus = self.bus();
                self.runtime.spawn(async move {
                    let opened = match &bus {
                        Some(bus) => opener::show_folder(bus, &path, token.as_deref()).await,
                        None => opener::open_folder(&path, token.as_deref()).await,
                    };
                    if let Err(error) = opened {
                        tracing::warn!("could not open {path}: {error}");
                    }
                });
            }
            Opening::Items(paths) => {
                let Some(bus) = self.bus() else { return };
                self.runtime.spawn(async move {
                    if let Err(error) = opener::show_items(&bus, &paths, token.as_deref()).await {
                        tracing::warn!("could not show {paths:?}: {error}");
                    }
                });
            }
        }
    }

    /// A click on a notification: its page opens, its file is shown, or the window opens where
    /// the notice is dealt with.
    fn notice_click(&self, click: NoticeClick) {
        let NoticeClick { notice, action, token } = click;
        if !notice.link.is_empty() {
            let link = notice.link;
            self.runtime.spawn(async move {
                if let Err(error) = opener::open_uri(&link, token.as_deref()).await {
                    tracing::warn!("could not open {link}: {error}");
                }
            });
            return;
        }
        if action == desktop_notifications::SHOW {
            let Some(bus) = self.bus() else { return };
            let paths = vec![notice.show_path];
            self.runtime.spawn(async move {
                if let Err(error) = opener::show_items(&bus, &paths, token.as_deref()).await {
                    tracing::warn!("could not show {paths:?}: {error}");
                }
            });
            return;
        }
        let answer = match action.as_str() {
            desktop_notifications::DELETE_REMOVED => Some(RemovalsAnswer::Delete),
            desktop_notifications::RESTORE_REMOVED => Some(RemovalsAnswer::Restore),
            _ => None,
        };
        if let (Some(answer), Some(account)) = (answer, notice.account.as_ref()) {
            let commands = self.app.borrow_mut().answer_removals(account, &notice.shared_folder, answer);
            self.update(commands);
            return;
        }
        // The account first: another one shown makes its pages anew.
        let commands = self.app.borrow_mut().show_account(notice.account.as_ref(), notice.section, Instant::now());
        self.update(commands);
        self.show_window(token);
    }

    /// The connection other services on the session bus are called on.
    fn bus(&self) -> Option<zbus::Connection> {
        self.daemon.borrow().as_ref().map(|daemon| daemon.connections().unlimited.clone())
    }

    /// Does what the App asked for outside the window.
    fn run(&self, commands: Vec<Command>) {
        for command in commands {
            match command {
                Command::Call(call) => match self.daemon.borrow().as_ref() {
                    Some(daemon) => daemon.call(call),
                    None => self.waiting.borrow_mut().push(call),
                },
                Command::OpenUrl(url) => self.open(Opening::Url(url)),
                Command::OpenFolder(path) => self.open(Opening::Folder(path)),
                Command::ShowItems(paths) => self.open(Opening::Items(paths)),
                Command::Copy(text) => self.window.invoke_copy(text.into()),
                Command::ChooseFolder => {
                    let (start, title) = {
                        let app = self.app.borrow();
                        (app.home.clone(), folder_dialog::title(app.folder_dialog_service()))
                    };
                    let parent = folder_dialog::parent(self.window.window(), &self.runtime);
                    // After the program's own turn, as the picked folder later.
                    deliver(Message::FolderDialogOpened { over_window: parent.is_some() });
                    let request = self.runtime.spawn(async move {
                        match folder_dialog::choose(&title, &start, parent).await {
                            Ok(folder) => deliver(Message::FolderPicked(folder)),
                            Err(error) => {
                                tracing::warn!("could not ask for a folder: {error}");
                                deliver(Message::NoFolderChooser);
                            }
                        }
                    });
                    *self.folder_request.borrow_mut() = Some(request.abort_handle());
                }
                Command::ShowWindow => {
                    self.show_window(None);
                    self.ask_attention();
                }
                Command::StopChoosingFolder => {
                    if let Some(request) = self.folder_request.take() {
                        request.abort();
                    }
                }
                Command::Remember(id) => {
                    if let Err(error) = self.config.set(window_settings::CURRENT_ACCOUNT, &id) {
                        tracing::warn!("could not keep the account shown: {error}");
                    }
                }
                Command::StartService => {
                    let bus = self.bus();
                    self.runtime.spawn(async move {
                        let answer = match bus {
                            Some(bus) => service_unit::start(&bus).await,
                            None => Err(k1drive_text::fill(k1drive_text::service::NOT_STARTED, &[("detail", "there is no session bus.")])),
                        };
                        deliver(Message::ServiceStarted(answer));
                    });
                }
                Command::ReadJournal => {
                    self.runtime.spawn(async { deliver(Message::Journal(service_unit::read_journal().await)) });
                }
                Command::SetAutostart(on) => {
                    let answer = self.autostart.set_enabled(on).map(|()| self.autostart.enabled());
                    // After the program's own turn: the App is still in it.
                    deliver(Message::Autostart(answer));
                }
                Command::Save(desktop) => self.save(&desktop),
                Command::Notify(notice) => self.notify(notice),
                Command::ChangeNotice(change) => {
                    if let Some(notifications) = self.notifications.borrow().as_ref() {
                        notifications.change(change);
                    }
                }
                Command::Job(job) => {
                    if let Some(view) = self.job_view.borrow().as_ref() {
                        view.send(job);
                    }
                }
                Command::Quit => {
                    let _ = slint::quit_event_loop();
                }
            }
        }
    }

    /// Keeps the window's own settings in k1driverc.
    fn save(&self, desktop: &DesktopSettings) {
        let keys = [
            (window_settings::SHOW_DOWNLOAD_PROGRESS, desktop.show_progress),
            (window_settings::SHOW_IN_PLACES, desktop.show_in_places),
            (window_settings::TRAY_ICON_PER_ACCOUNT, desktop.tray_per_account),
        ];
        for (key, value) in keys {
            if self.config.bool(key, !value) != value {
                if let Err(error) = self.config.set_bool(key, value) {
                    tracing::warn!("could not keep {key}: {error}");
                }
            }
        }
        if self.config.get(window_settings::NOTIFIED_RELEASE).unwrap_or_default() != desktop.notified_release {
            if let Err(error) = self.config.set(window_settings::NOTIFIED_RELEASE, &desktop.notified_release) {
                tracing::warn!("could not keep the release notified: {error}");
            }
        }
    }
}

/// The window's settings as k1driverc and the autostart entry keep them.
fn desktop_settings(config: &WindowSettings, autostart: &Autostart) -> DesktopSettings {
    DesktopSettings {
        start_at_login: autostart.enabled(),
        autostart_error: String::new(),
        show_progress: config.bool(window_settings::SHOW_DOWNLOAD_PROGRESS, true),
        show_in_places: config.bool(window_settings::SHOW_IN_PLACES, true),
        tray_per_account: config.bool(window_settings::TRAY_ICON_PER_ACCOUNT, true),
        notified_release: config.get(window_settings::NOTIFIED_RELEASE).unwrap_or_default(),
    }
}

/// Runs K1Drive until Quit: the window shown, unless `background`.
pub fn run(background: bool) -> Result<(), Box<dyn std::error::Error>> {
    // Before anything is installed over it.
    let program_path = std::env::current_exe()?;
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("k1drive-io").enable_all().build()?;
    // A second start asks the first to show its window, then ends here.
    let claim = async { single_instance::claim(zbus::connection::Builder::session()?, send_activate).await };
    let instance = match runtime.block_on(claim) {
        Ok(Claim::Owner(connection)) => Some(connection),
        Ok(Claim::Taken) => {
            if !background {
                let activate = async { single_instance::activate_running(&zbus::Connection::session().await?).await };
                if let Err(error) = runtime.block_on(activate) {
                    tracing::warn!("could not ask K1Drive to show its window: {error}");
                }
            }
            return Ok(());
        }
        Err(error) => {
            tracing::warn!("no session bus: {error}");
            None
        }
    };
    let config = WindowSettings::user();
    if let Err(error) = config.remove(window_settings::CHECK_FOR_NEW_VERSIONS) {
        tracing::warn!("could not take {} out: {error}", window_settings::CHECK_FOR_NEW_VERSIONS);
    }
    let autostart = Autostart::user();
    let list = AccountList::new(
        config.get(window_settings::CURRENT_ACCOUNT).unwrap_or_default(),
        k1drive_dbus::version::VERSION,
        k1drive_dbus::version::COMMIT,
    );
    let app = App::new(list, desktop_settings(&config, &autostart), folder_text::home());

    let window = MainWindow::new()?;
    // The desktop finds the window's .desktop file by it. Once the window made the platform
    // (before, there is none to take it), and before the event loop makes the window itself.
    slint::set_xdg_app_id("io.github.kartas39.K1Drive")?;
    let icons = Rc::new(IconCache::default());
    window.global::<Icons>().on_get(move |name, _size, _dark| icons.get(&name));
    slint::winit_030::WinitWindowAccessor::on_winit_window_event(window.window(), |window, event| {
        use slint::winit_030::{winit::event::WindowEvent, WinitWindowAccessor};
        match event {
            // The compositor's answer to an activation token asked for an opening (`Program::open`).
            WindowEvent::ActivationTokenDone { serial, token } => {
                let (serial, token) = (*serial, token.clone().into_raw());
                with_program(|program| program.token_came(serial, token));
            }
            // Active, the window has the attention it asked for (`Program::ask_attention`): on X11
            // the mark stays until taken away; on Wayland the compositor takes it itself.
            WindowEvent::Focused(true) => {
                window.with_winit_window(|winit| winit.request_user_attention(None));
            }
            _ => {}
        }
        slint::winit_030::EventResult::Propagate
    });
    callbacks::connect(&window, Rc::new(ToProgram));
    let shown = Shown::new(&window);
    let clock = Timer::default();
    clock.start(TimerMode::Repeated, Duration::from_secs(1), || {
        with_program(Program::tick);
    });
    // With no tray to come back from, closing the window quits: no process lingers unseen. Under
    // the desktop's dialog that picks a folder, it stays: that dialog is still open over it.
    window.window().on_close_requested(|| {
        let folder_dialog = with_program(|program| program.app.try_borrow().is_ok_and(|app| app.folder_dialog_over_window()));
        if folder_dialog.unwrap_or(false) {
            return slint::CloseRequestResponse::KeepWindowShown;
        }
        if !with_program(|program| program.tray_host.get()).unwrap_or(false) {
            let _ = slint::quit_event_loop();
        }
        slint::CloseRequestResponse::HideWindow
    });
    let tray = TrayIcons::start(runtime.handle(), send_tray);
    let program = Rc::new(Program {
        window: window.clone_strong(),
        app: RefCell::new(app),
        shown: RefCell::new(shown),
        daemon: RefCell::new(None),
        waiting: RefCell::new(Vec::new()),
        runtime: runtime.handle().clone(),
        config,
        autostart,
        tray,
        tray_host: Cell::new(false),
        notifications: RefCell::new(None),
        waiting_notices: RefCell::new(Vec::new()),
        job_view: RefCell::new(None),
        places: RefCell::new(PlacesEntries::user()),
        self_restart: RefCell::new(SelfRestart::new(program_path)),
        restart: Cell::new(None),
        openings: RefCell::default(),
        folder_request: RefCell::default(),
        _clock: clock,
    });
    PROGRAM.with(|slot| *slot.borrow_mut() = Some(program.clone()));
    program.update(Vec::new());

    runtime.spawn(async {
        let deliver_event: Arc<dyn Fn(Event) + Send + Sync> = Arc::new(|event| deliver(Message::Bus(event)));
        let connections = match Connections::session().await {
            Ok(connections) => connections,
            Err(error) => {
                tracing::warn!("no session bus: {error}");
                return;
            }
        };
        let bus = connections.unlimited.clone();
        tokio::spawn(async move {
            if let Err(error) = tray_icons::watch_host(bus, send_tray_host).await {
                tracing::warn!("could not watch for a system tray: {error}");
            }
        });
        match DaemonConnection::start(connections, deliver_event).await {
            Ok(daemon) => {
                let _ = slint::invoke_from_event_loop(move || {
                    with_program(|program| program.connected(daemon));
                });
            }
            Err(error) => tracing::warn!("could not listen to the K1Drive service: {error}"),
        }
    });

    if !background {
        window.show()?;
    }
    // The last line of a start: the release's test of the installed package waits for it.
    tracing::info!("ready, window {}", if background { "hidden" } else { "shown" });
    slint::run_event_loop_until_quit()?;
    // Plasma is told the jobs are over and the questions are closed, rather than see them left
    // behind by a program gone.
    let ending = [program.end_jobs(), program.end_notifications()];
    // The timer is made inside the runtime: outside it, there is no clock to make it on.
    let _ = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(1), futures_util::future::join_all(ending.into_iter().flatten())).await });
    let restart = program.restart.get();
    let program_path = program.self_restart.borrow().program.clone();
    drop(program);
    PROGRAM.with(|slot| slot.borrow_mut().take());
    // The bus connections go with the runtime, and the single-instance name with them.
    drop(instance);
    runtime.shutdown_timeout(Duration::from_secs(1));
    if let Some(hidden) = restart {
        restart_as(&program_path, hidden)?;
    }
    Ok(())
}

/// Becomes the installed program: in this process, not a new one, since the session started
/// this one as a unit of its own and a child would go with it.
fn restart_as(program: &std::path::Path, hidden: bool) -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::process::CommandExt;
    let mut command = std::process::Command::new(program);
    // A token a second start left here belongs to a click long past.
    command.env_remove("XDG_ACTIVATION_TOKEN");
    if hidden {
        command.arg("--background");
    }
    let error = command.exec();
    Err(format!("could not start {}: {error}", program.display()).into())
}
