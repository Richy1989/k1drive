use super::*;

#[test]
fn the_home_folder_is_written_as_a_tilde() {
    assert_eq!(text("/home/u", "/home/u"), "~");
    assert_eq!(text("/home/u/OneDrive", "/home/u"), "~/OneDrive");
    assert_eq!(text("/home/user/OneDrive", "/home/u"), "/home/user/OneDrive");
    assert_eq!(text("/mnt/OneDrive", "/home/u"), "/mnt/OneDrive");
    assert_eq!(text("/home/u/OneDrive", "/"), "/home/u/OneDrive");
    assert_eq!(text("/home/u/OneDrive", ""), "/home/u/OneDrive");
}

#[test]
fn a_path_has_a_name_and_a_folder() {
    assert_eq!(name("/home/u/a.txt"), "a.txt");
    assert_eq!(name("a.txt"), "a.txt");
    assert_eq!(name("/"), "/");
    assert_eq!(parent("/home/u/a.txt"), "/home/u");
    assert_eq!(parent("/a.txt"), "/");
    assert_eq!(parent("a.txt"), ".");
}
