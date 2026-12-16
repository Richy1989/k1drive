//! The dialog that picks an account's folder: the desktop's own, through the FileChooser
//! portal, over the window as its parent when the window is shown.

use ashpd::WindowIdentifier;
use konedrive_text::CloudService;

/// The window as the portal names a parent: its X11 window, or its Wayland surface exported for
/// the dialog; `None` while the window is hidden, or on a compositor that exports nothing. The
/// export lasts as long as the value: it is kept until the dialog closes.
pub fn parent(window: &slint::Window, runtime: &tokio::runtime::Handle) -> Option<WindowIdentifier> {
    use slint::winit_030::winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
    use slint::winit_030::WinitWindowAccessor;
    if !window.is_visible() {
        return None;
    }
    let (surface, display) =
        window.with_winit_window(|winit| Some((winit.window_handle().ok()?.as_raw(), winit.display_handle().ok()?.as_raw())))??;
    // Here, on the window's thread, while the surface is sure to be there: the export is one
    // round trip to the compositor, on a queue of its own.
    runtime.block_on(WindowIdentifier::from_raw_handle(&surface, Some(&display)))
}

/// How long the portal has to answer that it is there, before it is asked for the dialog: long
/// enough for its start by D-Bus activation on a slow machine. One that hangs on its start does
/// not come back, and is taken for none. The dialog itself takes as long as the user does.
const ANSWER_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The title of the dialog that picks the folder of an account of `service`.
pub fn title(service: CloudService) -> String {
    format!("Choose an Empty Folder for {}", service.name())
}

/// Asks for a folder with the dialog titled `title`, starting in `start`, over `parent` when there
/// is one; `None` when the dialog was cancelled. `Err` when there is no dialog to ask with: no
/// FileChooser portal, one that fails, or one that does not answer.
pub async fn choose(title: &str, start: &str, parent: Option<WindowIdentifier>) -> Result<Option<String>, String> {
    // The request waits for the user's answer: only this first question has a limit.
    let there = tokio::time::timeout(ANSWER_LIMIT, ashpd::desktop::file_chooser::FileChooserProxy::new())
        .await
        .map_err(|_| format!("the FileChooser portal did not answer in {} s", ANSWER_LIMIT.as_secs()))?;
    there.map_err(|error| error.to_string())?;
    let mut request =
        ashpd::desktop::file_chooser::SelectedFiles::open_file().identifier(parent).title(title).modal(true).directory(true);
    if !start.is_empty() {
        request = request.current_folder(start).map_err(|error| error.to_string())?;
    }
    let request = request.send().await.map_err(|error| error.to_string())?;
    match request.response() {
        Ok(files) => Ok(files
            .uris()
            .first()
            .and_then(|uri| url::Url::parse(&uri.to_string()).ok())
            .and_then(|uri| uri.to_file_path().ok())
            .map(|path| path.to_string_lossy().into_owned())),
        Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}
