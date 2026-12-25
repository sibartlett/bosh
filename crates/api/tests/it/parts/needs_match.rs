use api::testing::needs_match::{path_in, show_path, whole_path};

#[test]
fn a_files_whole_path_is_its_root_and_its_path() {
    assert_eq!(whole_path("/media/Movies", "Heat (1995)/Heat.mkv"), "/media/Movies/Heat (1995)/Heat.mkv");
    assert_eq!(whole_path("/", "Heat.mkv"), "/Heat.mkv");
    // A backslash is part of a name there.
    assert_eq!(whole_path(r"/media/odd\", r"a\b/Heat.mkv"), r"/media/odd\/a\b/Heat.mkv");
    assert_eq!(path_in(r"/media/odd\", r"a\b/Heat.mkv"), r"a\b/Heat.mkv");
}

#[test]
fn a_whole_path_on_windows_is_written_as_windows_writes_it() {
    for (root, whole) in [
        (r"D:\", r"D:\Heat (1995)\Heat.mkv"),
        (r"D:\Films", r"D:\Films\Heat (1995)\Heat.mkv"),
        (r"\\nas\films", r"\\nas\films\Heat (1995)\Heat.mkv"),
        (r"\\nas\films\", r"\\nas\films\Heat (1995)\Heat.mkv"),
        // A share typed with slashes is kept so.
        (r"//nas/films\", r"//nas/films\Heat (1995)\Heat.mkv"),
    ] {
        assert_eq!(whole_path(root, "Heat (1995)/Heat.mkv"), whole, "{root}");
        assert_eq!(path_in(root, "Heat (1995)/Heat.mkv"), r"Heat (1995)\Heat.mkv", "{root}");
    }
    assert_eq!(whole_path(r"D:\", "Heat.mkv"), r"D:\Heat.mkv");
}

#[test]
fn a_shows_path_is_its_folder_or_its_location() {
    assert_eq!(show_path("/media/Shows", "Kestrel (2021)"), "/media/Shows/Kestrel (2021)");
    assert_eq!(show_path("/media/Kestrel", ""), "/media/Kestrel");
    assert_eq!(show_path(r"D:\Shows", "Kestrel"), r"D:\Shows\Kestrel");
}
