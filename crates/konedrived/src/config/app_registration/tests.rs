use super::*;

const CLIENT: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

fn own(client_id: &str, tenant: Tenant) -> AppRegistration {
    AppRegistration::Own { client_id: client_id.into(), tenant }
}

fn named(name: &str) -> Tenant {
    Tenant::Named(name.into())
}

#[test]
fn two_empty_strings_are_konedrives_own_registration() {
    assert_eq!(AppRegistration::parse("", ""), Ok(AppRegistration::KOneDrive));
    assert_eq!(AppRegistration::parse("  ", " common "), Ok(AppRegistration::KOneDrive));
    assert_eq!(AppRegistration::parse("", "COMMON"), Ok(AppRegistration::KOneDrive));
}

#[test]
fn a_client_id_alone_signs_in_at_common() {
    assert_eq!(AppRegistration::parse(&format!(" {CLIENT} "), ""), Ok(own(CLIENT, Tenant::Common)));
    assert_eq!(AppRegistration::parse(CLIENT, "Common"), Ok(own(CLIENT, Tenant::Common)));
}

#[test]
fn a_client_id_with_a_tenant_keeps_the_tenant_as_typed() {
    for tenant in ["consumers", "organizations", "contoso.onmicrosoft.com", "72f988bf-86f1-41af-91ab-2d7cd011db47"] {
        assert_eq!(AppRegistration::parse(CLIENT, &format!(" {tenant} ")), Ok(own(CLIENT, named(tenant))), "{tenant}");
    }
}

/// konedrive's own client ID, in any case, is konedrive's registration at `common`; at another
/// tenant it is a registration of the user's choice, kept as typed.
#[test]
fn the_built_in_client_id_at_common_is_konedrives_own_registration() {
    for id in [DEFAULT_CLIENT_ID.to_owned(), DEFAULT_CLIENT_ID.to_uppercase(), format!(" {DEFAULT_CLIENT_ID} ")] {
        for tenant in ["", "common", " COMMON "] {
            assert_eq!(AppRegistration::parse(&id, tenant), Ok(AppRegistration::KOneDrive), "{id} {tenant}");
            assert_eq!(AppRegistration::read(&id, tenant), AppRegistration::KOneDrive, "{id} {tenant}");
        }
        let at_consumers = own(id.trim(), named("consumers"));
        assert_eq!(AppRegistration::parse(&id, "consumers"), Ok(at_consumers.clone()), "{id}");
        assert_eq!(AppRegistration::read(&id, "consumers"), at_consumers, "{id}");
    }
}

/// The rule is `konedrive_dbus::app_registration`'s: here, the words of each problem, and that
/// of the first when there are two.
#[test]
fn each_problem_is_refused_with_its_words() {
    assert_eq!(AppRegistration::parse("abc", ""), Err(INVALID_CLIENT_ID));
    assert_eq!(AppRegistration::parse(CLIENT, "a/b"), Err(INVALID_TENANT));
    assert_eq!(AppRegistration::parse("", "consumers"), Err(TENANT_WITHOUT_CLIENT_ID));
    assert_eq!(AppRegistration::parse("abc", "a/b"), Err(INVALID_CLIENT_ID), "the client ID's first");
}

#[test]
fn a_sign_in_uses_the_registrations_client_id_and_tenant() {
    assert_eq!(AppRegistration::KOneDrive.client_id(), DEFAULT_CLIENT_ID);
    assert_eq!(AppRegistration::KOneDrive.tenant().as_segment(), "common");
    assert_eq!(AppRegistration::KOneDrive.own_client_id(), "");
    let mine = own(CLIENT, named("consumers"));
    assert_eq!((mine.client_id(), mine.own_client_id(), mine.tenant().as_segment()), (CLIENT, CLIENT, "consumers"));
}

#[test]
fn common_is_stored_as_nothing() {
    assert_eq!(Tenant::Common.as_stored(), "");
    assert_eq!(Tenant::Common.as_segment(), "common");
    assert_eq!(named("consumers").as_stored(), "consumers");
}

/// What `config.toml` holds is read as written: no check, and a tenant without a client ID
/// counts for nothing.
#[test]
fn the_stored_keys_are_read_as_written() {
    assert_eq!(AppRegistration::read("", "consumers"), AppRegistration::KOneDrive);
    assert_eq!(AppRegistration::read("not a guid", "a/b"), own("not a guid", named("a/b")));
    assert_eq!(AppRegistration::read(CLIENT, ""), own(CLIENT, Tenant::Common));
}
