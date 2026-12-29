//! Updates, from a small server on this PC.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;

use homereel::error::AppError;
use homereel::update::{Source, check, install, remove_old};

/// The SHA-256 of "new app".
const NEW_APP: &str = "3e251d279782d6b3aff8badc87bbb7c56ab11550d8441c03ae951d1c9d759274";

fn serve(list: impl Fn(&str) -> String, file: &'static [u8]) -> Source {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", server.local_addr().unwrap().port());
    let list = list(&base);
    std::thread::spawn(move || {
        for connection in server.incoming() {
            let mut connection = connection.unwrap();
            let mut lines = BufReader::new(connection.try_clone().unwrap()).lines();
            let first = lines.next().unwrap().unwrap();
            while lines.next().is_some_and(|l| !l.unwrap().is_empty()) {}
            let (status, body) = match first.split(' ').nth(1).unwrap() {
                "/latest" => ("200 OK", list.as_bytes()),
                "/homereel.exe" => ("200 OK", file),
                _ => ("404 Not Found", &b""[..]),
            };
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n", body.len());
            let _ = write!(connection, "{head}Connection: close\r\n\r\n");
            let _ = connection.write_all(body);
        }
    });
    Source {
        latest: format!("{base}/latest"),
        files: format!("{base}/"),
    }
}

fn release(version: &str, url: &str, size: usize, digest: &str) -> String {
    format!(
        r#"{{"tag_name":"{version}","assets":[
            {{"name":"other.zip","browser_download_url":"x","size":1,"digest":null}},
            {{"name":"homereel.exe","browser_download_url":"{url}","size":{size},"digest":{digest}}}]}}"#
    )
}

fn names(folder: &Path) -> Vec<String> {
    let files = std::fs::read_dir(folder).unwrap();
    let mut names: Vec<_> = files
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn only_a_newer_version_counts() {
    let digest = format!("\"sha256:{NEW_APP}\"");
    let source = serve(
        |b| release("v0.10.0", &format!("{b}/homereel.exe"), 7, &digest),
        b"",
    );
    let found = check(&source, "0.9.3").unwrap().unwrap();
    assert_eq!(found.version, "0.10.0");
    assert_eq!(check(&source, "0.10.0").unwrap(), None);
    assert_eq!(check(&source, "1.0.0").unwrap(), None);
}

#[test]
fn a_release_without_a_checksum_or_from_elsewhere_is_refused() {
    let refused = |source: Source| {
        let answer = check(&source, "0.1.0");
        assert!(matches!(answer, Err(AppError::Update(_))), "{answer:?}");
    };
    refused(serve(
        |b| release("v2.0.0", &format!("{b}/homereel.exe"), 7, "null"),
        b"",
    ));
    refused(serve(
        |_| {
            release(
                "v2.0.0",
                "https://example.com/homereel.exe",
                7,
                "\"sha256:00\"",
            )
        },
        b"",
    ));
    refused(serve(|_| "not a list".into(), b""));
    refused(Source {
        latest: "http://example.com/latest".into(),
        files: String::new(),
    });
}

#[test]
fn the_new_app_takes_the_place_of_the_old_one() {
    let digest = format!("\"sha256:{NEW_APP}\"");
    let source = serve(
        |b| release("v2.0.0", &format!("{b}/homereel.exe"), 7, &digest),
        b"new app",
    );
    let folder = tempfile::tempdir().unwrap();
    let app = folder.path().join("homereel.exe");
    std::fs::write(&app, "old app").unwrap();
    let found = check(&source, "0.1.0").unwrap().unwrap();
    let mut last = 0;
    install(&found, &app, |p| last = p).unwrap();
    assert_eq!(last, 100);
    assert_eq!(std::fs::read(&app).unwrap(), b"new app");
    assert_eq!(names(folder.path()), ["homereel.exe", "homereel.old.exe"]);
    remove_old(&app);
    assert_eq!(names(folder.path()), ["homereel.exe"]);
}

#[test]
fn a_damaged_download_changes_nothing() {
    let digest = format!("\"sha256:{NEW_APP}\"");
    let source = serve(
        |b| release("v2.0.0", &format!("{b}/homereel.exe"), 7, &digest),
        b"bad app",
    );
    let folder = tempfile::tempdir().unwrap();
    let app = folder.path().join("homereel.exe");
    std::fs::write(&app, "old app").unwrap();
    let found = check(&source, "0.1.0").unwrap().unwrap();
    assert!(install(&found, &app, |_| ()).is_err());
    assert_eq!(std::fs::read(&app).unwrap(), b"old app");
    assert_eq!(names(folder.path()), ["homereel.exe"]);
}
