//! The fake Google Drive as a process of its own, which a daemon that is killed leaves standing:
//! `fake-google-drive`. It prints `ready <its address>` and then takes one command a line on its
//! input (`fuse_probe::fake_google_drive_commands`), answering each with
//! `done <line>: <what came of it>`.

use fuse_probe::fake_google_drive_commands::FakeGoogleDriveCommands;
use tokio::io::{AsyncBufReadExt, BufReader};

#[tokio::main]
async fn main() {
    let mut google = FakeGoogleDriveCommands::start().await;
    println!("ready {}", google.google().server.uri());
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let words: Vec<&str> = line.split_whitespace().collect();
        let answer = google.answer(&words).await.unwrap_or_else(|| "not a command".into());
        println!("done {line}: {answer}");
    }
}
