use k1drive_text::CloudService;

use super::*;

const OWN: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

fn typed(client_id: &str, tenant: &str) -> AppRegistration {
    AppRegistration { client_id: client_id.to_owned(), tenant: tenant.to_owned(), secret: String::new(), ..AppRegistration::default() }
}

/// An add needs a client ID of the GUID form, any case, trimmed, and a tenant of letters,
/// digits, "." and "-", or none.
#[test]
fn an_add_takes_a_guid_and_a_tenant_of_the_daemons_letters() {
    assert_eq!(check(&typed("", ""), None, CloudService::OneDrive), Check::default());
    assert!(check(&typed(&format!(" {} ", OWN.to_uppercase()), " contoso.onmicrosoft.com "), None, CloudService::OneDrive).ready);
    assert!(check(&typed(OWN, ""), None, CloudService::OneDrive).ready);

    let wrong = check(&typed("0f8fad5b-d9cb-469f-a165", ""), None, CloudService::OneDrive);
    assert_eq!(wrong.client_id_problem, "An Application (client) ID looks like 00000000-0000-0000-0000-000000000000.");
    assert!(!wrong.ready);
    assert!(!check(&typed("0f8fad5b-d9cb-469f-a165-70867728950g", ""), None, CloudService::OneDrive).ready);

    let tenant = check(&typed(OWN, "contoso/onmicrosoft"), None, CloudService::OneDrive);
    assert_eq!(tenant.tenant_problem, "A Directory (tenant) ID is a GUID, a domain such as contoso.onmicrosoft.com, organizations or consumers.");
    assert!(!tenant.ready);
    // A tenant alone is no registration: nothing to say, nothing to sign in with.
    assert_eq!(check(&typed("", "consumers"), None, CloudService::OneDrive), Check::default());
}

/// A change goes to another registration than the one the account has, K1Drive's own with
/// the client ID left empty, which takes no tenant.
#[test]
fn a_change_takes_another_registration_or_the_built_in_one() {
    let k1drive = AppRegistration::default();
    let own = typed(OWN, "contoso.onmicrosoft.com");
    assert!(!check(&typed("", ""), Some(&k1drive), CloudService::OneDrive).ready);
    assert!(check(&typed("", ""), Some(&own), CloudService::OneDrive).ready);
    assert!(!check(&typed(OWN, " contoso.onmicrosoft.com"), Some(&own), CloudService::OneDrive).ready);
    assert!(check(&typed(OWN, "organizations"), Some(&own), CloudService::OneDrive).ready);
    // "common" is kept as nothing.
    assert!(!check(&typed(OWN, "Common"), Some(&typed(OWN, "")), CloudService::OneDrive).ready);

    let tenant_alone = check(&typed("", "contoso.onmicrosoft.com"), Some(&own), CloudService::OneDrive);
    assert_eq!(tenant_alone.tenant_problem, "K1Drive's own app registration takes no Directory (tenant) ID.");
    assert!(!tenant_alone.ready);
    assert!(check(&typed("", "common"), Some(&own), CloudService::OneDrive).ready);
}

/// Google's: a client ID of Google's and a secret, for an add and a change alike, the same client
/// with a new secret too; the line names the client ID alone, and the hint Google.
#[test]
fn googles_takes_its_client_id_and_a_secret() {
    let google = |client_id: &str, secret: &str| AppRegistration { client_id: client_id.into(), tenant: String::new(), secret: secret.into(), ..AppRegistration::default() };
    let client = "1234-abc.apps.googleusercontent.com";
    let check_google = |typed: &AppRegistration, has: Option<&AppRegistration>| check(typed, has, CloudService::GoogleDrive);
    assert_eq!(check_google(&google("", ""), None), Check::default());
    assert!(!check_google(&google(client, ""), None).ready);
    assert!(check_google(&google(client, " GOCSPX-s "), None).ready);
    let not_googles = check_google(&google(OWN, "s"), None);
    assert_eq!(not_googles.client_id_problem, "A client ID of Google's ends in .apps.googleusercontent.com.");
    assert!(!not_googles.ready);
    assert!(check_google(&google(client, "s"), Some(&google(client, ""))).ready);
    assert_eq!(line(&google(client, ""), CloudService::GoogleDrive), format!("Your own: {client}"));
    assert!(own_registration_hint(CloudService::GoogleDrive).starts_with("If Google shows an error"));
}

#[test]
fn the_line_names_k1drives_own_or_the_users_with_its_tenant() {
    assert_eq!(line(&AppRegistration::default(), CloudService::OneDrive), "K1Drive's own");
    assert_eq!(line(&typed(OWN, ""), CloudService::OneDrive), format!("Your own: {OWN}, tenant common (any organization and personal accounts)"));
    assert_eq!(line(&typed(OWN, "consumers"), CloudService::OneDrive), format!("Your own: {OWN}, tenant consumers"));
}
