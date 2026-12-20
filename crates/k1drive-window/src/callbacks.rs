//! Each of the window's `Store` callbacks, as the [`Action`] it is, handed to a [`Handler`].

use std::rc::Rc;

use slint::ComponentHandle;

use crate::account_connection::RemovalsAnswer;
use crate::app::Action;
use crate::daemon_connection::ManualProxy;
use crate::app_registration::{self, AppRegistration};
use crate::ring_chart::SizeBasis;
use crate::item_menu::ItemMenuEntry;
use crate::space_page::{SpaceAction, SpaceDisplay};
use crate::space_table::SortColumn;
use crate::{MainWindow, RegistrationCheck, Store};

/// What the window's callbacks go to: the program, or a test.
pub trait Handler {
    fn act(&self, action: Action);
    /// What Rename says under its field for `label`.
    fn rename_problem(&self, label: &str) -> String;
    /// Whether Rename can take `label`.
    fn rename_ready(&self, label: &str) -> bool;
    /// What the dialog of an app registration says of `typed`.
    fn registration_check(&self, typed: &AppRegistration) -> app_registration::Check;
    /// What lies under the point (`x`, `y`) of the Space page's chart, in its 1000 × 1000 box.
    fn space_sector_at(&self, x: i32, y: i32) -> i32;
}

/// Hands every callback of `window`'s `Store` to `handler`.
pub fn connect(window: &MainWindow, handler: Rc<dyn Handler>) {
    let store = window.global::<Store>();
    store.on_show_page({ let h = handler.clone(); move |name| h.act(Action::ShowPage(name.into())) });
    store.on_select_account({ let h = handler.clone(); move |index| h.act(Action::SelectAccount(usize::try_from(index).unwrap_or_default())) });
    store.on_add_account({ let h = handler.clone(); move || h.act(Action::AddAccount) });
    store.on_open_url({ let h = handler.clone(); move |url| h.act(Action::OpenUrl(url.into())) });
    store.on_open_dialog({ let h = handler.clone(); move |kind| h.act(Action::OpenDialog(kind.into())) });
    store.on_close_dialog({ let h = handler.clone(); move || h.act(Action::CloseDialog) });
    store.on_accept_dialog({ let h = handler.clone(); move || h.act(Action::AcceptDialog) });
    store.on_rename({ let h = handler.clone(); move |label| h.act(Action::Rename(label.into())) });
    store.on_rename_problem({
        let h = handler.clone();
        move |label| h.rename_problem(&label).into()
    });
    store.on_rename_ready({
        let h = handler.clone();
        move |label| h.rename_ready(&label)
    });
    store.on_add_own_application({ let h = handler.clone(); move || h.act(Action::AddWithOwnApplication) });
    store.on_retry_sign_in({ let h = handler.clone(); move || h.act(Action::RetrySignIn) });
    store.on_add_google_drive({ let h = handler.clone(); move || h.act(Action::AddGoogleDrive) });
    store.on_add_nextcloud({ let h = handler.clone(); move || h.act(Action::AddNextcloud) });
    store.on_server_accepted({ let h = handler.clone(); move |address| h.act(Action::RegistrationAccepted(at_server(&address))) });
    store.on_server_check({
        let h = handler.clone();
        move |address| said(h.registration_check(&at_server(&address)))
    });
    store.on_registration_accepted({
        let h = handler.clone();
        move |client_id, tenant| h.act(Action::RegistrationAccepted(microsofts(&client_id, &tenant)))
    });
    store.on_google_registration_accepted({
        let h = handler.clone();
        move |client_id, secret| h.act(Action::RegistrationAccepted(googles(&client_id, &secret)))
    });
    store.on_add_in_mode({ let h = handler.clone(); move |mode| h.act(Action::AddInMode(mode.into())) });
    store.on_registration_check({
        let h = handler.clone();
        move |client_id, tenant| said(h.registration_check(&microsofts(&client_id, &tenant)))
    });
    store.on_google_registration_check({
        let h = handler.clone();
        move |client_id, secret| said(h.registration_check(&googles(&client_id, &secret)))
    });

    store.on_sync_now({ let h = handler.clone(); move || h.act(Action::SyncNow) });
    store.on_pause({ let h = handler.clone(); move |seconds| h.act(Action::Pause(u32::try_from(seconds).unwrap_or_default())) });
    store.on_resume({ let h = handler.clone(); move || h.act(Action::Resume) });
    store.on_open_folder({ let h = handler.clone(); move || h.act(Action::OpenFolder) });
    store.on_sync_anyway({ let h = handler.clone(); move || h.act(Action::SyncAnyway) });
    store.on_choose_folder({ let h = handler.clone(); move || h.act(Action::ChooseFolder) });
    store.on_type_folder_instead({ let h = handler.clone(); move || h.act(Action::TypeFolderInstead) });
    store.on_folder_typed({ let h = handler.clone(); move |typed| h.act(Action::FolderTyped(typed.into())) });
    store.on_sign_in_again({ let h = handler.clone(); move || h.act(Action::SignInAgain) });
    store.on_cancel_sign_in({ let h = handler.clone(); move || h.act(Action::CancelSignIn) });
    store.on_copy_sign_in_link({ let h = handler.clone(); move || h.act(Action::CopySignInLink) });
    store.on_open_sign_in_page({ let h = handler.clone(); move || h.act(Action::OpenSignInPage) });
    store.on_start_service({ let h = handler.clone(); move || h.act(Action::StartService) });
    store.on_show_service_log({ let h = handler.clone(); move || h.act(Action::ShowServiceLog) });
    store.on_toggle_history({ let h = handler.clone(); move || h.act(Action::ToggleHistory) });
    store.on_search({ let h = handler.clone(); move |text| h.act(Action::Search(text.into())) });
    store.on_show_in_folder({ let h = handler.clone(); move |path| h.act(Action::ShowInFolder(path.into())) });
    store.on_close_free_up_result({ let h = handler.clone(); move || h.act(Action::CloseFreeUpResult) });

    store.on_toggle_reason({ let h = handler.clone(); move |reason| h.act(Action::ToggleReason(reason.into())) });
    store.on_open_on_web({ let h = handler.clone(); move || h.act(Action::OpenOnWeb) });
    store.on_show_both({ let h = handler.clone(); move |original, copy| h.act(Action::ShowBoth(original.into(), copy.into())) });
    store.on_delete_removed({ let h = handler.clone(); move |path| h.act(Action::AnswerRemovals(path.into(), RemovalsAnswer::Delete)) });
    store.on_restore_removed({ let h = handler.clone(); move |path| h.act(Action::AnswerRemovals(path.into(), RemovalsAnswer::Restore)) });
    store.on_dismiss_conflict({ let h = handler.clone(); move |id| h.act(Action::DismissConflict(id.into())) });

    store.on_space_show_table({ let h = handler.clone(); move |on| h.act(Action::Space(SpaceAction::ShowDisplay(if on { SpaceDisplay::Table } else { SpaceDisplay::Chart }))) });
    store.on_space_show_device({ let h = handler.clone(); move |on| h.act(Action::Space(SpaceAction::ShowBasis(if on { SizeBasis::Device } else { SizeBasis::Cloud }))) });
    store.on_space_sort_by({ let h = handler.clone(); move |column| h.act(Action::Space(SpaceAction::SortBy(SortColumn::at(column)))) });
    store.on_space_chart_clicked({ let h = handler.clone(); move |x, y| h.act(Action::Space(SpaceAction::ClickChart { x, y })) });
    store.on_space_sector_at({
        let h = handler.clone();
        move |x, y| h.space_sector_at(x, y)
    });
    store.on_space_go_up({ let h = handler.clone(); move || h.act(Action::Space(SpaceAction::GoUp)) });
    store.on_space_open_crumb({ let h = handler.clone(); move |depth| h.act(Action::Space(SpaceAction::OpenCrumb(usize::try_from(depth).unwrap_or_default()))) });
    store.on_space_pick({ let h = handler.clone(); move |item| { if let Ok(item) = usize::try_from(item) { h.act(Action::Space(SpaceAction::Pick(item))) } } });
    store.on_space_open_item({ let h = handler.clone(); move |item| { if let Ok(item) = usize::try_from(item) { h.act(Action::Space(SpaceAction::OpenItem(item))) } } });
    store.on_space_pick_next_row({ let h = handler.clone(); move || h.act(Action::Space(SpaceAction::PickNextRow)) });
    store.on_space_pick_previous_row({ let h = handler.clone(); move || h.act(Action::Space(SpaceAction::PickPreviousRow)) });
    store.on_space_open_picked({ let h = handler.clone(); move || h.act(Action::Space(SpaceAction::OpenPicked)) });
    store.on_space_show_in_file_manager({ let h = handler.clone(); move || h.act(Action::Space(SpaceAction::ShowInFileManager)) });
    store.on_space_free_up({ let h = handler.clone(); move || h.act(Action::Space(SpaceAction::FreeUp)) });
    store.on_space_ask_menu_at({ let h = handler.clone(); move |x, y| h.act(Action::Space(SpaceAction::AskMenuAt { x, y })) });
    store.on_space_ask_menu({ let h = handler.clone(); move |item| { if let Ok(item) = usize::try_from(item) { h.act(Action::Space(SpaceAction::AskMenu(item))) } } });
    store.on_space_menu_always_keep({ let h = handler.clone(); move || h.act(Action::Space(SpaceAction::Choose(ItemMenuEntry::AlwaysKeep))) });
    store.on_space_menu_free_up({ let h = handler.clone(); move || h.act(Action::Space(SpaceAction::Choose(ItemMenuEntry::FreeUp))) });
    store.on_space_menu_show_in_file_manager({ let h = handler.clone(); move || h.act(Action::Space(SpaceAction::Choose(ItemMenuEntry::ShowInFileManager))) });

    store.on_refresh_account_info({ let h = handler.clone(); move || h.act(Action::RefreshAccountInfo) });
    store.on_set_two_way({ let h = handler.clone(); move |on| h.act(Action::SetTwoWay(on)) });
    store.on_allow_all_files({ let h = handler.clone(); move || h.act(Action::AllowAllFiles) });
    store.on_switch_to_read_only_now({ let h = handler.clone(); move || h.act(Action::SwitchToReadOnlyNow) });
    store.on_keep_two_way({ let h = handler.clone(); move || h.act(Action::KeepTwoWay) });
    store.on_set_thumbnails({ let h = handler.clone(); move |on| h.act(Action::SetThumbnails(on)) });
    store.on_save_free_space_reserve({ let h = handler.clone(); move |text| h.act(Action::SaveFreeSpaceReserve(text.into())) });
    store.on_add_ignore_pattern({ let h = handler.clone(); move |pattern| h.act(Action::AddIgnorePattern(pattern.into())) });
    store.on_remove_ignore_pattern({ let h = handler.clone(); move |pattern| h.act(Action::RemoveIgnorePattern(pattern.into())) });
    store.on_sign_out({ let h = handler.clone(); move || h.act(Action::SignOut) });

    store.on_set_start_at_login({ let h = handler.clone(); move |on| h.act(Action::SetStartAtLogin(on)) });
    store.on_set_show_progress({ let h = handler.clone(); move |on| h.act(Action::SetShowProgress(on)) });
    store.on_set_show_in_places({ let h = handler.clone(); move |on| h.act(Action::SetShowInPlaces(on)) });
    store.on_set_tray_per_account({ let h = handler.clone(); move |on| h.act(Action::SetTrayPerAccount(on)) });
    store.on_set_pause_on_metered({ let h = handler.clone(); move |on| h.act(Action::SetPauseOnMetered(on)) });
    store.on_set_on_battery({ let h = handler.clone(); move |index| h.act(Action::SetOnBattery(usize::try_from(index).unwrap_or_default())) });
    store.on_choose_proxy({ let h = handler.clone(); move |index| h.act(Action::ChooseProxy(usize::try_from(index).unwrap_or_default())) });
    store.on_edit_manual_proxy({ let h = handler.clone(); move || h.act(Action::EditManualProxy) });
    store.on_save_manual_proxy({
        let h = handler.clone();
        move |address, user_name, password| h.act(Action::SaveManualProxy(ManualProxy { address: address.into(), user_name: user_name.into(), password: password.into() }))
    });
    store.on_cancel_manual_proxy({ let h = handler.clone(); move || h.act(Action::CancelManualProxy) });
    store.on_quit({ let h = handler.clone(); move || h.act(Action::Quit) });
}

/// An app registration of Microsoft's as typed: its client ID and its tenant.
fn microsofts(client_id: &str, tenant: &str) -> AppRegistration {
    AppRegistration { client_id: client_id.to_owned(), tenant: tenant.to_owned(), secret: String::new(), ..AppRegistration::default() }
}

/// An app registration of Google's as typed: its client ID and its client secret.
fn googles(client_id: &str, secret: &str) -> AppRegistration {
    AppRegistration { client_id: client_id.to_owned(), tenant: String::new(), secret: secret.to_owned(), ..AppRegistration::default() }
}

/// The person's own server as typed.
fn at_server(address: &str) -> AppRegistration {
    AppRegistration { server: address.to_owned(), ..AppRegistration::default() }
}

/// What the dialog of an app registration says, as the window's `Store` takes it.
fn said(check: app_registration::Check) -> RegistrationCheck {
    RegistrationCheck { client_id_problem: check.client_id_problem.into(), tenant_problem: check.tenant_problem.into(), server_problem: check.server_problem.into(), ready: check.ready }
}

#[cfg(test)]
mod tests;
