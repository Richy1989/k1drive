use super::*;

/// A file as KOneDrive 0.3.1 left it: the account has no `service`, and a key today's
/// format does not have.
const OF_0_3: &str = "\
[[accounts]]
id = \"3f9a1c0e5b7d\"
label = \"Personal\"
mode = \"read-write\"
origin = \"signed-in\"
drive_id = \"D1\"

[accounts.root]
path = \"/home/u/OneDrive\"
id = \"0b6a1c9e-3f2d-4a8b-9c7e-5d4f3a2b1c0e\"
source = \"onedrive\"
baloo_excluded = true
";

#[test]
fn an_account_without_its_service_gets_onedrives_and_the_rest_stays() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config.toml");
    std::fs::write(&file, OF_0_3).unwrap();

    make_current(&file).unwrap();

    let made: toml::Table = std::fs::read_to_string(&file).unwrap().parse().unwrap();
    let mut expected: toml::Table = OF_0_3.parse().unwrap();
    expected["accounts"].as_array_mut().unwrap()[0].as_table_mut().unwrap().insert("service".into(), "onedrive".into());
    assert_eq!(made, expected);
    let read: super::super::Config = toml::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(read.accounts[0].service, crate::cloud_service::CloudService::OneDrive);
}

#[test]
fn a_file_of_today_and_one_that_is_not_toml_are_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config.toml");
    make_current(&file).unwrap();
    assert!(!file.exists(), "no file is made");
    for text in ["[[accounts]]\nid = \"3f9a1c0e5b7d\"\nlabel = \"Personal\"\nmode = \"read-only\"\nservice = \"google-drive\"\n", "not [toml"] {
        std::fs::write(&file, text).unwrap();
        make_current(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }
}

/// One that today's read refuses even with its service, such as a mode it cannot take, stays as
/// it is, for the read to refuse (`docs/design/accounts.md` §4.2).
#[test]
fn a_file_today_s_read_would_refuse_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config.toml");
    let text = OF_0_3.replace("mode = \"read-write\"", "mode = 5");
    std::fs::write(&file, &text).unwrap();
    make_current(&file).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
}
