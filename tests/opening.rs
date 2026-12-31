use std::path::{Path, PathBuf};

use homereel::platform::opening::{collect, is_registered, leave, register, unregister};

#[test]
fn files_reach_the_running_copy_once_and_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("open");
    assert!(collect(&folder).is_empty());
    leave(&folder, &[]).unwrap();
    assert!(!folder.exists());

    let names = [r"C:\v\one é.mp4", r"C:\v\two.mkv", r"C:\v\three, four.mp4"];
    let files = names.map(PathBuf::from);
    leave(&folder, &files[..2]).unwrap();
    leave(&folder, &files[2..]).unwrap();
    std::fs::write(folder.join("half.part"), "[").unwrap();
    std::fs::write(folder.join("broken.json"), "[").unwrap();
    assert_eq!(collect(&folder), files);
    assert!(collect(&folder).is_empty());
}

#[test]
fn windows_list_is_written_and_cleaned_up() {
    // Not the real place, so the test changes nothing in Windows.
    let base = format!(r"Software\HomereelTest{}", std::process::id());
    let app = Path::new(r"C:\some folder\homereel.exe");
    assert!(!is_registered(&base, app));
    register(&base, app).unwrap();
    assert!(is_registered(&base, app));
    assert!(!is_registered(&base, Path::new(r"C:\moved\homereel.exe")));
    unregister(&base).unwrap();
    assert!(!is_registered(&base, app));
    // Taking it out twice is not a problem.
    unregister(&base).unwrap();
    let key = format!(r"HKCU\{base}");
    let status = std::process::Command::new("reg")
        .args(["delete", &key, "/f"])
        .output();
    assert!(status.unwrap().status.success());
}
