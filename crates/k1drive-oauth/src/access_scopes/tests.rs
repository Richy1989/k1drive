use super::*;

fn never(_: &str) -> bool {
    false
}

fn granted_by_word(granted: &str, read_write: bool) -> bool {
    granted == if read_write { "all-rw" } else { "all-ro" }
}

/// A service with the consent, and one without it.
static WITH: AccessScopes = AccessScopes {
    read_only: "ro",
    read_write: "rw",
    grants_writes: never,
    is_read_only: never,
    all_files: Some(AllFilesScopes { read_only: "all-ro", read_write: "all-rw", is_granted: granted_by_word }),
};
static WITHOUT: AccessScopes = AccessScopes { read_only: "ro", read_write: "rw", grants_writes: never, is_read_only: never, all_files: None };

#[test]
fn a_refresh_asks_the_all_files_scope_only_where_the_grant_has_it() {
    let asked = |scopes: &AccessScopes| [(false, false), (true, false), (false, true), (true, true)].map(|(rw, all)| scopes.for_grant(rw, all));
    assert_eq!(asked(&WITH), ["ro", "rw", "all-ro", "all-rw"]);
    assert_eq!(asked(&WITHOUT), ["ro", "rw", "ro", "rw"], "a service that needs no consent asks its mode's scope");
    assert_eq!((WITH.for_mode(false), WITH.for_mode(true)), ("ro", "rw"), "a sign-in asks its mode's scope");
}
