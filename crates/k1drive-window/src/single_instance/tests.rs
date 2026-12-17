use std::sync::Mutex;
use std::time::Duration;

use k1drive_dbus::testing::TestBus;

use super::*;

static ACTIVATED: Mutex<Vec<Option<String>>> = Mutex::new(Vec::new());

fn activated(token: Option<String>) {
    ACTIVATED.lock().unwrap().push(token);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_start_finds_the_first_and_asks_it_for_its_window() {
    let bus = TestBus::start();
    let first = claim(bus.builder(), activated).await.unwrap();
    assert!(matches!(first, Claim::Owner(_)));
    assert!(matches!(claim(bus.builder(), activated).await.unwrap(), Claim::Taken));

    activate_running(&bus.connect().await).await.unwrap();
    for _ in 0..100 {
        if !ACTIVATED.lock().unwrap().is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the first start was not activated");
}

#[test]
fn the_token_is_read_from_either_key() {
    let mut data = HashMap::new();
    assert_eq!(token(&data), None);
    data.insert("desktop-startup-id".to_owned(), OwnedValue::try_from(zbus::zvariant::Value::from("abc")).unwrap());
    assert_eq!(token(&data).as_deref(), Some("abc"));
}
