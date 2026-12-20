//! The fake Nextcloud as a process of its own, which a daemon that is killed leaves standing:
//! `fake-nextcloud`. It prints `ready <its address>` and then takes one command a line on its
//! input (`fuse_probe::fake_nextcloud_commands`), answering each with
//! `done <line>: <what came of it>`.

use fuse_probe::fake_nextcloud_commands::FakeNextcloudCommands;
use tokio::io::{AsyncBufReadExt, BufReader};

#[tokio::main]
async fn main() {
    let nextcloud = FakeNextcloudCommands::start().await;
    println!("ready {}", nextcloud.uri());
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let words: Vec<&str> = line.split_whitespace().collect();
        let answer = nextcloud.answer(&words).await.unwrap_or_else(|| "not a command".into());
        println!("done {line}: {answer}");
    }
}
