use super::*;

const CLIENT: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

fn arguments<'a>(client_id: &'a str, tenant: Option<&'a str>) -> AppRegistrationArguments<'a> {
    AppRegistrationArguments { client_id, tenant }
}

#[test]
fn a_client_id_is_a_guid_in_any_case() {
    assert!(is_valid_client_id(CLIENT));
    assert!(is_valid_client_id(&CLIENT.to_uppercase()));
    for bad in [
        "",
        "not-a-guid",
        "0f8fad5b-d9cb-469f-a165-70867728950",
        "0f8fad5bd9cb469fa16570867728950e",
        "0f8fad5b-d9cb-469f-a165-70867728950g",
        "0f8fad5b-d9cb-469f-a165-70867728950e-1",
        "{0f8fad5b-d9cb-469f-a165-70867728950e}",
        "0f8fad5b-d9cb-469f-a165-7086772895é",
    ] {
        assert!(!is_valid_client_id(bad), "{bad:?} should be rejected");
    }
}

#[test]
fn common_is_the_empty_text_and_common_in_any_case() {
    for common in ["", "  ", "common", " COMMON ", "Common"] {
        assert_eq!(read_tenant(common), None, "{common:?}");
    }
    assert_eq!(read_tenant(" consumers "), Some("consumers"));
    assert_eq!(read_tenant("a/b"), Some("a/b"), "no check");
}

#[test]
fn each_problem_is_named() {
    assert_eq!(check_app_registration("abc", ""), Err(vec![AppRegistrationProblem::ClientIdNotGuid]));
    for tenant in ["a/b", "a?b", "con toso", "contoso_x", "ténant"] {
        assert_eq!(check_app_registration(CLIENT, tenant), Err(vec![AppRegistrationProblem::TenantCharacter]), "{tenant}");
    }
    assert_eq!(check_app_registration("", "consumers"), Err(vec![AppRegistrationProblem::TenantWithoutClientId]));
}

/// The window says both at once, under each field; the daemon names the first.
#[test]
fn a_client_id_and_a_tenant_that_are_both_wrong_are_both_named_the_client_ids_first() {
    assert_eq!(check_app_registration("abc", "a/b"), Err(vec![AppRegistrationProblem::ClientIdNotGuid, AppRegistrationProblem::TenantCharacter]));
}

#[test]
fn a_tenant_without_a_client_id_is_named_only_when_it_is_right_itself() {
    assert_eq!(check_app_registration("", "a/b"), Err(vec![AppRegistrationProblem::TenantCharacter]));
    assert_eq!(check_app_registration("  ", " COMMON "), Ok(arguments("", None)), "KOneDrive's own at common");
}

#[test]
fn an_app_registration_is_given_back_read() {
    assert_eq!(check_app_registration(&format!(" {} ", CLIENT.to_uppercase()), " contoso.onmicrosoft.com "), Ok(arguments(&CLIENT.to_uppercase(), Some("contoso.onmicrosoft.com"))));
    for tenant in ["consumers", "organizations", "72f988bf-86f1-41af-91ab-2d7cd011db47"] {
        assert_eq!(check_app_registration(CLIENT, tenant), Ok(arguments(CLIENT, Some(tenant))), "{tenant}");
    }
    assert_eq!(check_app_registration(CLIENT, "Common"), Ok(arguments(CLIENT, None)));
}

/// A client ID of Google's is a name and its end; the secret is anything but nothing. Both are
/// trimmed, and both problems are said at once.
#[test]
fn a_google_registration_is_a_client_id_of_googles_and_a_secret() {
    let id = "123-abc.apps.googleusercontent.com";
    assert_eq!(check_google_registration(&format!(" {id} "), " GOCSPX-s "), Ok((id, "GOCSPX-s")));
    assert_eq!(check_google_registration(".apps.googleusercontent.com", "s"), Err(vec![GoogleRegistrationProblem::ClientIdNotGoogles]));
    assert_eq!(check_google_registration("123 abc.apps.googleusercontent.com", "s"), Err(vec![GoogleRegistrationProblem::ClientIdNotGoogles]));
    assert_eq!(check_google_registration("00000000-0000-0000-0000-000000000000", " "), Err(vec![GoogleRegistrationProblem::ClientIdNotGoogles, GoogleRegistrationProblem::NoClientSecret]));
}
