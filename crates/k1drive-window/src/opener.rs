//! Opening what is outside the window: a web page or a folder in the program the desktop
//! chooses (the OpenURI portal, else `xdg-open`, also when the portal fails), and files shown
//! selected in the file manager (`org.freedesktop.FileManager1`, else their folder opened).

use std::path::Path;

/// A local path as a `file://` URI.
pub fn file_uri(path: &str) -> Option<String> {
    url::Url::from_file_path(Path::new(path)).ok().map(String::from)
}

/// Opens the web page `uri` as the desktop does; `token` lets the program that opens it take the
/// focus.
pub async fn open_uri(uri: &str, token: Option<&str>) -> Result<(), String> {
    let portal = async {
        let parsed = ashpd::Uri::parse(uri)?;
        request(token).send_uri(&parsed).await?.response()
    };
    answered(portal.await, uri, token).await
}

/// Opens the folder at `path`. The portal opens no `file://` address: a local folder goes to it
/// as a descriptor.
pub async fn open_folder(path: &str, token: Option<&str>) -> Result<(), String> {
    let uri = file_uri(path).ok_or_else(|| format!("not a full path: {path}"))?;
    let portal = async {
        let folder = std::fs::File::open(path)?;
        request(token).send_file(&folder).await?.response()
    };
    answered(portal.await, &uri, token).await
}

/// The portal's request to open, in the program the desktop chooses without asking.
fn request(token: Option<&str>) -> ashpd::desktop::open_uri::OpenFileRequest {
    ashpd::desktop::open_uri::OpenFileRequest::default()
        .ask(false)
        .activation_token(token.map(|token| ashpd::ActivationToken::from(token.to_owned())))
}

/// The portal opened it, or the user turned the choice of a program down: nothing more is to be
/// done. Its other answers, a failure among them, are not that. Pure.
fn is_settled(answer: &Result<(), ashpd::Error>) -> bool {
    matches!(answer, Ok(()) | Err(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)))
}

/// What the portal answered: it opened, or the user turned the choice of a program down, and
/// that is the end of it. It failed, or there is no portal: the desktop's own opener opens
/// `uri`.
async fn answered(answer: Result<(), ashpd::Error>, uri: &str, token: Option<&str>) -> Result<(), String> {
    if is_settled(&answer) {
        return Ok(());
    }
    if let Err(error) = answer {
        tracing::info!("the portal did not open {uri} ({error}): xdg-open opens it");
    }
    let mut command = tokio::process::Command::new("xdg-open");
    if let Some(token) = token {
        command.env("XDG_ACTIVATION_TOKEN", token);
    }
    let status = command.arg(uri).status().await.map_err(|error| format!("xdg-open: {error}"))?;
    if status.success() { Ok(()) } else { Err(format!("xdg-open {uri}: {status}")) }
}

/// Opens the folder at `path` in the file manager (`org.freedesktop.FileManager1.ShowFolders`),
/// which takes `token` itself, also to bring forward a window of its own that shows the folder
/// already; with no file manager that can, as [`open_folder`].
pub async fn show_folder(connection: &zbus::Connection, path: &str, token: Option<&str>) -> Result<(), String> {
    let uri = file_uri(path).ok_or_else(|| format!("not a full path: {path}"))?;
    let shown = connection
        .call_method(
            Some("org.freedesktop.FileManager1"),
            "/org/freedesktop/FileManager1",
            Some("org.freedesktop.FileManager1"),
            "ShowFolders",
            &(vec![uri], token.unwrap_or_default()),
        )
        .await;
    if shown.is_ok() {
        return Ok(());
    }
    open_folder(path, token).await
}

/// Shows `paths` in the file manager, selected; with no file manager that can, the folder of
/// the first is opened. `token` lets the file manager take the focus.
pub async fn show_items(connection: &zbus::Connection, paths: &[String], token: Option<&str>) -> Result<(), String> {
    let uris: Vec<String> = paths.iter().filter_map(|path| file_uri(path)).collect();
    let shown = connection
        .call_method(
            Some("org.freedesktop.FileManager1"),
            "/org/freedesktop/FileManager1",
            Some("org.freedesktop.FileManager1"),
            "ShowItems",
            &(uris, token.unwrap_or_default()),
        )
        .await;
    if shown.is_ok() {
        return Ok(());
    }
    let Some(first) = paths.first() else { return Ok(()) };
    open_folder(crate::folder_text::parent(first), token).await
}

#[cfg(test)]
mod tests;
