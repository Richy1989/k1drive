//! The fake Google Drive and the commands the suite gives it, a line each.
//!
//! What it is made to hold: `file <id> <parent> <name> <path>`, `folder <id> <parent> <name>`,
//! `document <id> <parent> <name> <kind>` (one of Google's own, `application/vnd.google-apps.<kind>`:
//! `spreadsheet`, `document`, `shortcut`…), `edit <id> <path>`, `rename <id> <parent> <name>`,
//! `trash <id>`, `delete <id>` (gone for good) (the root's id is `R`).
//!
//! What it holds: `paths`, `id <path>` (of several of that path, the first made),
//! `compare <path> <file>` (its content at a path against a file's), `trashed` (the ids in its
//! trash).
//!
//! What it was asked: `count <method> <fragment>`, `changes` (the requests that are not `GET`).
//!
//! How it answers: `cut <id> <bytes> <times>`, `corrupt <id> <times>` (a download of the
//! file's length whose bytes are not the file's), `delay <method> <fragment> <ms> <times>`,
//! `throttle <method> <fragment> <pass> <seconds> <times>`, `lose <method> <fragment> <times>`,
//! `limit <bytes>|unlimited` (the drive's storage limit), `outage on|off` (every request that
//! is not a `GET` answered `500`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use konedrived::fake_google_drive::FakeGoogleDrive;
use wiremock::{Mock, Request, ResponseTemplate};

/// The fake Google Drive, and whether it is in an outage: an answer put before the fake's,
/// which the fake behind it knows nothing of.
pub struct FakeGoogleDriveCommands {
    google: FakeGoogleDrive,
    is_in_outage: Arc<AtomicBool>,
}

impl FakeGoogleDriveCommands {
    /// An empty My Drive, listening on the loopback.
    pub async fn start() -> Self {
        let google = FakeGoogleDrive::start().await;
        let is_in_outage = Arc::new(AtomicBool::new(false));
        let asked = Arc::clone(&is_in_outage);
        let refused = Mock::given(move |request: &Request| asked.load(Ordering::SeqCst) && request.method.as_str() != "GET");
        refused.respond_with(ResponseTemplate::new(500)).with_priority(1).mount(&google.server).await;
        FakeGoogleDriveCommands { google, is_in_outage }
    }

    pub fn google(&self) -> &FakeGoogleDrive {
        &self.google
    }

    /// What came of the command `words`; `None` when it is not one of the fake's.
    pub async fn answer(&mut self, words: &[&str]) -> Option<String> {
        let google = &self.google;
        let said = match words {
            ["file", id, parent, name, from] => {
                google.with(|drive| drive.add_file(id, parent, name, &std::fs::read(from).unwrap()));
                String::new()
            }
            ["folder", id, parent, name] => {
                google.with(|drive| drive.add_folder(id, parent, name));
                String::new()
            }
            ["document", id, parent, name, kind] => {
                google.with(|drive| drive.add_document(id, parent, name, &format!("application/vnd.google-apps.{kind}")));
                String::new()
            }
            ["edit", id, from] => {
                google.with(|drive| drive.edit(id, &std::fs::read(from).unwrap()));
                String::new()
            }
            ["rename", id, parent, name] => {
                google.with(|drive| drive.rename(id, parent, name));
                String::new()
            }
            ["trash", id] => {
                google.with(|drive| drive.set_trashed(id, true));
                String::new()
            }
            ["delete", id] => {
                google.with(|drive| drive.delete(id));
                String::new()
            }
            ["paths"] => google.with(|drive| drive.paths()).join(" "),
            ["id", path] => google.with(|drive| drive.at(path).map(|file| file.id.clone())).unwrap_or_else(|| "absent".into()),
            ["compare", path, file] => {
                let wanted = std::fs::read(file).unwrap();
                match google.with(|drive| drive.at(path).map(|file| file.content.clone())) {
                    None => "absent".into(),
                    Some(held) if held == wanted => "equal".into(),
                    Some(held) => format!("differs: {} bytes, {:?}", held.len(), String::from_utf8_lossy(&held[..held.len().min(60)])),
                }
            }
            ["trashed"] => google.with(|drive| drive.trashed()).join(" "),
            ["count", method, fragment] => google.with(|drive| drive.count(method, fragment)).to_string(),
            ["changes"] => google.with(|drive| drive.log.iter().filter(|(method, _)| method != "GET").count()).to_string(),
            ["delay", method, fragment, ms, times] => {
                google.with(|drive| drive.delay(method, fragment, Duration::from_millis(ms.parse().unwrap()), times.parse().unwrap()));
                String::new()
            }
            // The next `times` downloads of `id` end after `bytes` bytes.
            ["cut", id, bytes, times] => {
                google.with(|drive| {
                    let start = drive.file(id).map(|file| file.content[..bytes.parse().unwrap()].to_vec()).unwrap_or_default();
                    drive.script("GET", &format!("files/{id}?alt=media"), ResponseTemplate::new(200).set_body_bytes(start), times.parse().unwrap());
                });
                String::new()
            }
            // The next `times` downloads of `id` give as many bytes as it has, each inverted.
            ["corrupt", id, times] => {
                google.with(|drive| {
                    let wrong: Vec<u8> = drive.file(id).map(|file| file.content.iter().map(|byte| !byte).collect()).unwrap_or_default();
                    drive.script("GET", &format!("files/{id}?alt=media"), ResponseTemplate::new(200).set_body_bytes(wrong), times.parse().unwrap());
                });
                String::new()
            }
            ["throttle", method, fragment, pass, seconds, times] => {
                google.with(|drive| drive.throttle(method, fragment, pass.parse().unwrap(), seconds.parse().unwrap(), times.parse().unwrap()));
                String::new()
            }
            ["lose", method, fragment, times] => {
                google.with(|drive| drive.lose_answers(method, fragment, times.parse().unwrap()));
                String::new()
            }
            ["limit", limit] => {
                google.with(|drive| drive.limit = limit.parse().ok());
                String::new()
            }
            ["outage", "on"] => {
                self.is_in_outage.store(true, Ordering::SeqCst);
                String::new()
            }
            ["outage", "off"] => {
                self.is_in_outage.store(false, Ordering::SeqCst);
                String::new()
            }
            _ => return None,
        };
        Some(said)
    }
}
