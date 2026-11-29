//! rust-link self-update against a mock GitHub Releases API.
#![cfg(unix)]

use std::{
    os::unix::fs::PermissionsExt,
    sync::{Arc, Mutex},
};

use axum::{extract::State, routing::get, Json, Router};
use rust_link::{
    config::UpdatesConfig,
    self_update::{self, platform, UpdateOutcome, CURRENT_VERSION},
};
use serde_json::json;
use sha2::{Digest, Sha256};

#[derive(Clone, Default)]
struct Release {
    tag: Arc<Mutex<String>>,
    archive: Arc<Mutex<Vec<u8>>>,
    corrupt_sum: Arc<Mutex<bool>>,
    base: Arc<Mutex<String>>,
}

/// Release package like `scripts/package.sh` makes: `<package>/rust-link` plus extras.
fn package(version: &str, reported: &str) -> Vec<u8> {
    let name = format!("rust-link-{version}-{}", platform().unwrap());
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (path, body, mode) in [
        (
            format!("{name}/rust-link"),
            format!("#!/bin/sh\necho 'rust-link {reported}'\n"),
            0o755,
        ),
        (format!("{name}/application.yml"), "server: {}\n".to_string(), 0o644),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(mode);
        header.set_cksum();
        tar.append_data(&mut header, path, body.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

async fn start(release: Release) -> String {
    let app = Router::new()
        .route(
            "/repos/owner/rust-link/releases/latest",
            get(|State(r): State<Release>| async move {
                let tag = r.tag.lock().unwrap().clone();
                let base = r.base.lock().unwrap().clone();
                let archive = format!(
                    "rust-link-{}-{}.tar.gz",
                    tag.trim_start_matches('v'),
                    platform().unwrap()
                );
                Json(json!({
                    "tag_name": tag,
                    "draft": false,
                    "prerelease": false,
                    "assets": [
                        {"name": archive, "browser_download_url": format!("{base}/download/archive")},
                        {"name": format!("{archive}.sha256"), "browser_download_url": format!("{base}/download/sum")},
                    ]
                }))
            }),
        )
        .route(
            "/download/archive",
            get(|State(r): State<Release>| async move { r.archive.lock().unwrap().clone() }),
        )
        .route(
            "/download/sum",
            get(|State(r): State<Release>| async move {
                let hash = if *r.corrupt_sum.lock().unwrap() {
                    "0".repeat(64)
                } else {
                    hex::encode(Sha256::digest(&*r.archive.lock().unwrap()))
                };
                format!("{hash}  rust-link.tar.gz\n")
            }),
        )
        .with_state(release.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    *release.base.lock().unwrap() = base.clone();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

fn installed(exe: &std::path::Path) -> String {
    let output = std::process::Command::new(exe).arg("--version").output().unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[tokio::test]
async fn installs_a_newer_release_in_place() {
    std::env::set_var("NO_PROXY", "127.0.0.1");
    let release = Release::default();
    let base = start(release.clone()).await;
    let cfg = UpdatesConfig {
        enabled: true,
        api_url: base,
        repository: "owner/rust-link".into(),
        ..Default::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("rust-link");
    std::fs::write(&exe, format!("#!/bin/sh\necho 'rust-link {CURRENT_VERSION}'\n")).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.path().join("application.yml"), "mine\n").unwrap();
    let current = installed(&exe);

    // Same or older release: nothing is downloaded.
    *release.tag.lock().unwrap() = format!("v{CURRENT_VERSION}");
    assert_eq!(
        self_update::update_executable(&cfg, &exe).await.unwrap(),
        UpdateOutcome::UpToDate {
            version: CURRENT_VERSION.into()
        }
    );
    *release.tag.lock().unwrap() = "v0.0.1".into();
    assert!(matches!(
        self_update::update_executable(&cfg, &exe).await.unwrap(),
        UpdateOutcome::UpToDate { .. }
    ));

    // Checksum does not match: refused, running build untouched.
    *release.tag.lock().unwrap() = "v99.0.0".into();
    *release.archive.lock().unwrap() = package("99.0.0", "99.0.0");
    *release.corrupt_sum.lock().unwrap() = true;
    let error = format!("{:#}", self_update::update_executable(&cfg, &exe).await.unwrap_err());
    assert!(error.contains("checksum mismatch"), "{error}");
    assert_eq!(installed(&exe), current);

    // A build that does not report the release version is not put in place.
    *release.corrupt_sum.lock().unwrap() = false;
    *release.archive.lock().unwrap() = package("99.0.0", "0.0.0-broken");
    let error = format!("{:#}", self_update::update_executable(&cfg, &exe).await.unwrap_err());
    assert!(error.contains("does not start"), "{error}");
    assert_eq!(installed(&exe), current);

    // A good release replaces the executable and nothing else.
    *release.archive.lock().unwrap() = package("99.0.0", "99.0.0");
    assert_eq!(
        self_update::update_executable(&cfg, &exe).await.unwrap(),
        UpdateOutcome::Installed {
            from: CURRENT_VERSION.into(),
            to: "99.0.0".into()
        }
    );
    assert_eq!(installed(&exe), "rust-link 99.0.0");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("application.yml")).unwrap(),
        "mine\n"
    );
    let mut left: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, ["application.yml", "rust-link"], "no .new/.old left behind");
}
