use konedrive_cloud::{ContentTag, ItemTag};

use super::*;

#[test]
fn a_write_with_nothing_to_guard_it_sends_an_empty_if_match() {
    let none = WritePrecondition::default();
    assert_eq!(if_match(&none, WriteKind::Item), "", "nothing to guard with");
    let tagged = WritePrecondition { item_tag: Some(ItemTag::new("e")), cloud_content_tag: Some(ContentTag::new("c")), synced_content_tag: None };
    assert_eq!((if_match(&tagged, WriteKind::Item), if_match(&tagged, WriteKind::Content)), ("e".to_owned(), "c".to_owned()));
}
