use super::*;

#[test]
fn a_delta_item_deserializes_with_every_facet_it_may_carry() {
    let item: DriveItem = serde_json::from_value(serde_json::json!({
        "id": "I", "name": "n", "size": 3, "eTag": "e", "cTag": "c",
        "parentReference": {"id": "P", "driveId": "D"},
        "file": {"mimeType": "image/jpeg", "hashes": {"quickXorHash": "q"}},
        "fileSystemInfo": {"lastModifiedDateTime": "2024-05-01T10:00:00Z"},
        "specialFolder": {"name": "vault"}, "remoteItem": {}, "package": {"type": "oneNote"},
        "deleted": {"state": "deleted"}, "root": {}, "folder": {"childCount": 0}
    }))
    .unwrap();
    assert_eq!(item.parent_reference.as_ref().and_then(|p| p.id.as_deref()), Some("P"));
    assert_eq!(item.file.as_ref().and_then(|f| f.hashes.as_ref()).and_then(|h| h.quick_xor_hash.as_deref()), Some("q"));
    assert_eq!(item.special_folder.as_ref().and_then(|s| s.name.as_deref()), Some("vault"));
    assert!(item.remote_item.is_some() && item.deleted.is_some() && item.root.is_some());
    assert!(item.package.as_ref().is_some_and(PackageFacet::is_one_note));
}
