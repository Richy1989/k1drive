use zbus::zvariant::Value;

use super::*;

fn offers(always_keep: &str, free_up: &str) -> MenuOffers {
    let answer = [("always-keep", always_keep), ("free-up", free_up)]
        .map(|(key, word)| (key.to_owned(), OwnedValue::try_from(Value::from(word)).unwrap()));
    MenuOffers::of(&HashMap::from(answer))
}

#[test]
fn the_entries_follow_the_services_answer() {
    assert_eq!(offers("off", "enabled"), MenuOffers { always_keep: AlwaysKeep::Off, free_up: FreeUpOffer::Enabled });
    assert_eq!(offers("on", "disabled"), MenuOffers { always_keep: AlwaysKeep::On, free_up: FreeUpOffer::Disabled });
    assert_eq!(offers("hidden", "hidden"), MenuOffers::default());
}

#[test]
fn an_answer_the_window_does_not_know_hides_the_entry() {
    assert_eq!(offers("sometimes", ""), MenuOffers::default());
    assert_eq!(MenuOffers::of(&HashMap::new()), MenuOffers::default());
}

#[test]
fn the_whole_folder_has_no_pin_and_is_freed_up_when_something_of_it_is_here() {
    assert_eq!(MenuOffers::of_whole_folder(1), MenuOffers { always_keep: AlwaysKeep::Hidden, free_up: FreeUpOffer::Enabled });
    assert_eq!(MenuOffers::of_whole_folder(0), MenuOffers { always_keep: AlwaysKeep::Hidden, free_up: FreeUpOffer::Disabled });
}
