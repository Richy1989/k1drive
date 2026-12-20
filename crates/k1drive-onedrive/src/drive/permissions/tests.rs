use serde_json::json;

use super::*;

/// The answers measured on a personal account (`docs/design/shared-folders.md` §1.8): an edit link sent
/// to the person, then a view link anyone may open; each with the owner's own entry.
#[test]
fn each_permission_gives_its_roles_and_the_people_it_names() {
    let sent = json!({"roles": ["write"], "link": {"scope": "anonymous", "type": "edit"},
        "grantedToIdentitiesV2": [{"siteUser": {"displayName": "K", "email": "kartasdrive@outlook.com", "id": "122"}}],
        "grantedToIdentities": [{"user": {"displayName": "K", "email": "kartasdrive@outlook.com", "id": "122"}}]});
    assert_eq!(permission_of(&sent), Permission { roles: vec!["write".into()], addresses: vec!["kartasdrive@outlook.com".into()], names: vec!["K".into()] }, "named twice, kept once");
    let owner = json!({"roles": ["owner"], "grantedToV2": {"siteUser": {"email": "owner@outlook.com", "displayName": "Owner"}}, "grantedTo": {"user": {"email": "owner@outlook.com"}}});
    assert_eq!((permission_of(&owner).addresses, permission_of(&owner).names), (vec!["owner@outlook.com".to_owned()], vec!["Owner".to_owned()]));
    let anyone = json!({"roles": ["read"], "link": {"scope": "anonymous", "type": "view"}});
    assert_eq!(permission_of(&anyone), Permission { roles: vec!["read".into()], addresses: Vec::new(), names: Vec::new() });
    let group = json!({"roles": ["write"], "grantedToV2": {"siteGroup": {"displayName": "Members"}}});
    assert!(permission_of(&group).addresses.is_empty(), "a site's group is no person");
}
