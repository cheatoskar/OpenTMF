//! Update notice: which release is offered, and check plus download against a fake release served on loopback
//! (plain Rust, tested on the host; the real repository is never asked).

#[path = "../src/update.rs"]
#[allow(dead_code)]
mod update;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;

use tmf_update::net::Client;
use tmf_update::release::{APK_ASSET, SUMS_ASSET};
use tmf_update::{Release, Source, Version, sums};

fn release(version: &str, apk: bool, sums: bool) -> Release {
    let asset = |on: bool, n: &str| {
        (n.to_string(), on.then(|| tmf_update::Asset { url: format!("https://github.com/cheatoskar/OpenTMF/releases/download/v1/{n}"), size: 1 }))
    };
    Release {
        version: Version::parse(version).unwrap(),
        page_url: String::new(),
        assets: vec![asset(apk, APK_ASSET), asset(sums, SUMS_ASSET)],
    }
}

#[test]
fn only_newer_complete_unskipped_releases_are_offered() {
    let cur = Version::parse("0.1.0").unwrap();
    assert!(update::offered(&release("0.2.0", true, true), &cur, None));
    assert!(!update::offered(&release("0.1.0", true, true), &cur, None), "same version");
    assert!(!update::offered(&release("0.0.9", true, true), &cur, None), "older");
    assert!(!update::offered(&release("0.2.0", false, true), &cur, None), "no APK");
    assert!(!update::offered(&release("0.2.0", true, false), &cur, None), "no checksums");
    assert!(!update::offered(&release("0.2.0", true, true), &cur, Some("0.2.0")), "skipped with Later");
    assert!(update::offered(&release("0.2.1", true, true), &cur, Some("0.2.0")), "a newer one comes again");
    assert!(update::current() >= Version::parse("0.1.0").unwrap());
}

#[test]
fn a_development_build_is_offered_only_its_release_or_newer() {
    let dev = Version::parse("0.4.0-dev").unwrap();
    assert!(!update::offered(&release("0.3.1", true, true), &dev, None), "older release");
    assert!(update::offered(&release("0.4.0", true, true), &dev, None), "its own release");
    assert_eq!(update::current().to_string(), env!("CARGO_PKG_VERSION"));
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tmf-android-update-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// Serves `files` (path -> body) over HTTP/1.1 on loopback for `requests` requests.
fn serve(files: Vec<(String, Vec<u8>)>, requests: usize) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().take(requests) {
            let mut s = s.unwrap();
            let mut line = String::new();
            let mut r = BufReader::new(s.try_clone().unwrap());
            r.read_line(&mut line).unwrap();
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap() == 0 || h == "\r\n" {
                    break;
                }
            }
            let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
            match files.iter().find(|(p, _)| *p == path) {
                Some((_, body)) => {
                    write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                    s.write_all(body).unwrap();
                }
                None => write!(s, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap(),
            }
        }
    });
    port
}

fn fake_release(port: u16, apk: &[u8], listed: &[u8]) -> Vec<(String, Vec<u8>)> {
    let base = format!("http://127.0.0.1:{port}/download/v9.9.9");
    let json = format!(
        r#"{{"tag_name":"v9.9.9","html_url":"http://127.0.0.1:{port}/tag/v9.9.9","draft":false,"prerelease":false,
            "assets":[{{"name":"opentmf.apk","size":{},"browser_download_url":"{base}/opentmf.apk"}},
                      {{"name":"SHA256SUMS.txt","size":0,"browser_download_url":"{base}/SHA256SUMS.txt"}}]}}"#,
        apk.len()
    );
    let dir = temp("hash");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("x"), listed).unwrap();
    let sum = sums::hex(&sums::sha256_file(&dir.join("x")).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
    vec![
        ("/latest.json".into(), json.into_bytes()),
        ("/download/v9.9.9/opentmf.apk".into(), apk.to_vec()),
        ("/download/v9.9.9/SHA256SUMS.txt".into(), format!("{sum}  opentmf.apk\n{}  opentmf-windows-x64.zip\n", "00".repeat(32)).into_bytes()),
    ]
}

fn run(apk: &[u8], listed: &[u8], name: &str) -> (Result<PathBuf, String>, PathBuf) {
    // Port first, then the files that name it.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let files = fake_release(port, apk, listed);
    let served = std::thread::spawn(move || {
        let mut files = files;
        for s in l.incoming().take(3) {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap() == 0 || h == "\r\n" {
                    break;
                }
            }
            let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
            let body = files.iter_mut().find(|(p, _)| *p == path).map(|(_, b)| std::mem::take(b)).unwrap_or_default();
            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            s.write_all(&body).unwrap();
        }
    });
    let client = Client { user_agent: "test", source: Source::loopback(port) };
    let r = client.fetch_latest(&[APK_ASSET, SUMS_ASSET]).unwrap();
    assert!(update::offered(&r, &update::current(), None));
    let dir = temp(name);
    let res = update::download(&client, &r, &dir);
    served.join().unwrap();
    (res, dir)
}

#[test]
fn download_keeps_only_a_verified_apk() {
    let (ok, dir) = run(b"new apk bytes", b"new apk bytes", "ok");
    let p = ok.unwrap();
    assert_eq!(p, dir.join(update::APK_FILE));
    assert_eq!(std::fs::read(&p).unwrap(), b"new apk bytes");
    assert!(!dir.join(format!("{}.part", update::APK_FILE)).exists());
    let _ = std::fs::remove_dir_all(&dir);

    let (bad, dir) = run(b"tampered bytes", b"new apk bytes", "bad");
    assert!(bad.unwrap_err().contains("checksum"));
    assert!(!dir.exists(), "a rejected download leaves nothing behind");
}

#[test]
fn unreachable_server_fails_quietly() {
    let port = serve(Vec::new(), 1);
    let client = Client { user_agent: "test", source: Source::loopback(port) };
    assert!(client.fetch_latest(&[APK_ASSET, SUMS_ASSET]).is_err());
}
