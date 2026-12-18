use super::*;

/// The own drive is `me/drive`, another `drives/{id}`; an id or a segment that holds `!`, `:` or
/// `/` stays one segment, and the query is kept as given.
#[test]
fn each_address_names_its_drive_under_graphs_base() {
    let base = Url::parse("https://graph.microsoft.com/v1.0/").unwrap();
    let own = DriveAddress::Own;
    assert_eq!(own.url(&base, &[], Some("$select=id")).unwrap().as_str(), "https://graph.microsoft.com/v1.0/me/drive?$select=id");
    assert_eq!(own.url(&base, &["root", "delta"], None).unwrap().as_str(), "https://graph.microsoft.com/v1.0/me/drive/root/delta");
    let other = DriveAddress::ById(DriveId::new("b!AbC-dE_f").unwrap());
    assert_eq!(other.url(&base, &[], Some("$select=quota")).unwrap().as_str(), "https://graph.microsoft.com/v1.0/drives/b!AbC-dE_f?$select=quota");
    assert_eq!(other.url(&base, &["items", "01AB!12", "content"], None).unwrap().as_str(), "https://graph.microsoft.com/v1.0/drives/b!AbC-dE_f/items/01AB!12/content");
    assert_eq!(other.url(&base, &["items", "P:", "a/b?c:"], None).unwrap().as_str(), "https://graph.microsoft.com/v1.0/drives/b!AbC-dE_f/items/P:/a%2Fb%3Fc:");
    let slashed = DriveAddress::ById(DriveId::new("a/b").unwrap());
    assert_eq!(slashed.url(&base, &["root"], None).unwrap().as_str(), "https://graph.microsoft.com/v1.0/drives/a%2Fb/root");
}
