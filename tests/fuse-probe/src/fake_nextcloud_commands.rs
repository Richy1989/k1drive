//! The fake Nextcloud and the commands the suite gives it, a line each. Items are named by their
//! paths, with no space in them: the commands are words.
//!
//! What it is made to hold: `fill <a> <b> <c>` (`a` folders with `b` folders each, with `c` files each:
//! `a0/b0/f0.txt`), `file <path> <from>` (a new file, or another content of one), `folder
//! <path>`, `rename <from> <to>`, `remove <path>`: as another client does it.
//!
//! What it holds: `paths`, `id <path>`, `compare <path> <file>` (its content at a path against a
//! file's), `trashed` (the paths of what this client deleted).
//!
//! What it was asked: `count <method> [<fragment>]`, `LIST` being the listing of a folder; `listed`,
//! how many folders were listed.
//!
//! How it answers: `lose <method> <times>` (done, and answered `504`), `delay <method> <ms>
//! <times>`, `refuse <path>|none` (a folder it does not list, `403`), `maintenance on|off` (every
//! request answered `503`), `restored <mark>` (it was put back from a backup, and says so).

use std::time::Duration;

use k1drive_nextcloud::fake_nextcloud::FakeNextcloud;
use wiremock::ResponseTemplate;

pub struct FakeNextcloudCommands(FakeNextcloud);

impl FakeNextcloudCommands {
    /// A person's empty root, listening on the loopback.
    pub async fn start() -> Self {
        let nextcloud = FakeNextcloud::start().await;
        nextcloud.change(|files| files.give_space());
        Self(nextcloud)
    }

    pub fn uri(&self) -> String {
        self.0.uri()
    }

    /// What came of the command `words`; `None` when it is not one of the fake's.
    pub async fn answer(&self, words: &[&str]) -> Option<String> {
        let done = |(): ()| String::new();
        Some(self.0.change(|files| match words {
            ["file", path, from] => done(files.file_of(path, std::fs::read(from).unwrap())),
            ["fill", tops, folders, each] => {
                let number = |text: &str| text.parse::<usize>().unwrap();
                let (tops, folders, each) = (number(tops), number(folders), number(each));
                done(files.fill((0..tops).flat_map(|a| {
                    let inside = (0..folders).flat_map(move |b| {
                        let file = move |c| (format!("a{a}/b{b}/f{c}.txt"), Some(format!("{a} {b} {c}").into_bytes()));
                        [(format!("a{a}/b{b}"), None)].into_iter().chain((0..each).map(file))
                    });
                    [(format!("a{a}"), None)].into_iter().chain(inside)
                })))
            }
            ["folder", path] => done(files.folder(path)),
            ["rename", from, to] => done(files.rename(from, to)),
            ["remove", path] => done(files.remove(path)),
            ["paths"] => files.paths().join(" "),
            ["id", path] => if files.has(path) { files.id(path) } else { "absent".into() },
            ["compare", path, file] => {
                let wanted = std::fs::read(file).unwrap();
                match files.content(path) {
                    None => "absent".into(),
                    Some(held) if held == wanted => "equal".into(),
                    Some(held) => format!("differs: {} bytes, {:?}", held.len(), String::from_utf8_lossy(&held[..held.len().min(60)])),
                }
            }
            ["trashed"] => files.trashed().join(" "),
            ["count", method, fragment] => files.count(method, fragment).to_string(),
            ["count", method] => files.count(method, "").to_string(),
            ["listed"] => files.count("LIST", "").to_string(),
            ["lose", method, times] => done(files.lose_answers(method, times.parse().unwrap())),
            // The next content sent arrives damaged, and the server keeps the hash it was told.
            ["damage"] => done(files.damages = true),
            ["delay", method, ms, times] => done(files.delay(method, Duration::from_millis(ms.parse().unwrap()), times.parse().unwrap())),
            ["refuse", "none"] => done(files.refuse_to_list(None)),
            ["refuse", path] => done(files.refuse_to_list(Some(path))),
            ["restored", mark] => done(files.say_restored(mark)),
            ["maintenance", "on"] => done(files.fail_with(Some(ResponseTemplate::new(503)))),
            ["maintenance", "off"] => done(files.fail_with(None)),
            _ => "not a command".into(),
        }))
    }
}
