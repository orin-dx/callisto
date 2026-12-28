use super::*;

#[test]
fn a_missing_file_is_none_and_present_text_is_returned() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.toml");
    assert_eq!(read_optional(&file).unwrap(), None);
    assert!(!exists(&file).unwrap());
    std::fs::write(&file, "x = 1\n").unwrap();
    assert_eq!(read_optional(&file).unwrap().as_deref(), Some("x = 1\n"));
    assert!(exists(&file).unwrap());
}

#[test]
fn a_path_beneath_a_regular_file_is_absent() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "x").unwrap();
    assert_eq!(read_optional(&file.join("inner.toml")).unwrap(), None);
    assert!(!exists(&file.join("inner.toml")).unwrap());
}

#[test]
fn invalid_utf8_and_a_directory_are_errors_not_absence() {
    let dir = tempfile::tempdir().unwrap();
    let latin1 = dir.path().join("Cargo.toml");
    std::fs::write(&latin1, b"name = \"caf\xe9\"").unwrap();
    assert_eq!(read_optional(&latin1).unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert!(read_optional(dir.path()).is_err());
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_or_unsearchable_parent_is_an_error_not_absence() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    let file = locked.join("pre.json");
    std::fs::write(&file, "{}").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_to_string(&file).is_ok() {
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        eprintln!("skipping: mode 000 does not stop this process (likely root)");
        return;
    }
    let read = read_optional(&file);
    let present = exists(&file);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(read.is_err(), "{read:?}");
    assert!(present.is_err(), "{present:?}");
}

#[test]
fn strip_bom_removes_at_most_one_leading_utf8_bom() {
    assert_eq!(strip_bom("\u{FEFF}hello"), "hello");
    assert_eq!(strip_bom("hello"), "hello");
    assert_eq!(strip_bom(""), "");
    assert_eq!(strip_bom("\u{FEFF}\u{FEFF}hello"), "\u{FEFF}hello");
    assert_eq!(strip_bom("a\u{FEFF}b"), "a\u{FEFF}b");
}
