//! Keeps rust-link itself current from GitHub Releases (`updates.enabled`).
//!
//! The node looks up the latest release, downloads the package for its platform
//! (`rust-link-<version>-<platform>.tar.gz` / `.zip`), checks it against the published
//! `.sha256`, starts the new executable once (`--version`) and only then swaps it with the
//! running one. The new build runs from the next restart; nothing else in the install
//! directory (application.yml, data/, bin/) is touched. The previous executable is kept as
//! `<exe>.old` until the next start, so a failed swap is put back.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::{anyhow, bail, Context};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::config::UpdatesConfig;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    UpToDate {
        version: String,
    },
    /// The new executable is in place and runs from the next restart.
    Installed {
        from: String,
        to: String,
    },
}

impl std::fmt::Display for UpdateOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpdateOutcome::UpToDate { version } => write!(f, "rust-link {version} is up to date"),
            UpdateOutcome::Installed { from, to } => {
                write!(f, "rust-link {to} installed (was {from}); restart the node to use it")
            }
        }
    }
}

/// Release package platform of this build, as named by `scripts/package.sh`.
pub fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("linux-x86_64"),
        ("linux", "aarch64") => Some("linux-aarch64"),
        ("windows", "x86_64") => Some("windows-x86_64"),
        _ => None,
    }
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "rust-link.exe"
    } else {
        "rust-link"
    }
}

/// `1.2.3` (optionally `v1.2.3`) as comparable numbers; pre-releases are not offered.
fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some((major, minor, patch))
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(format!("rust-link/{CURRENT_VERSION}"))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .build()?)
}

async fn latest_release(client: &reqwest::Client, cfg: &UpdatesConfig) -> anyhow::Result<Release> {
    let url = format!(
        "{}/repos/{}/releases/latest",
        cfg.api_url.trim_end_matches('/'),
        cfg.repository.trim_matches('/')
    );
    client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()
        .context("cannot look up the latest rust-link release")?
        .json()
        .await
        .context("cannot read the latest rust-link release")
}

async fn download(client: &reqwest::Client, url: &str) -> anyhow::Result<Vec<u8>> {
    Ok(client
        .get(url)
        .send()
        .await?
        .error_for_status()
        .with_context(|| format!("cannot download {url}"))?
        .bytes()
        .await?
        .to_vec())
}

/// The executable inside a release package (`<package>/rust-link[.exe]`).
fn extract_exe(archive: &[u8], archive_name: &str, package: &str) -> anyhow::Result<Vec<u8>> {
    let wanted = format!("{package}/{}", exe_name());
    let mut data = Vec::new();
    if archive_name.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive)).context("damaged zip package")?;
        let mut file = zip
            .by_name(&wanted)
            .with_context(|| format!("{wanted} is missing from {archive_name}"))?;
        file.read_to_end(&mut data)?;
        return Ok(data);
    }
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in tar.entries().context("damaged tar.gz package")? {
        let mut entry = entry?;
        let path = entry.path()?.to_string_lossy().trim_start_matches("./").to_string();
        if path == wanted {
            entry.read_to_end(&mut data)?;
            return Ok(data);
        }
    }
    bail!("{wanted} is missing from {archive_name}")
}

/// Start the downloaded executable once; it has to report the release version.
async fn probe(program: &Path, version: &str) -> anyhow::Result<()> {
    let output = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(PROBE_TIMEOUT, output)
        .await
        .map_err(|_| anyhow!("{} --version timed out", program.display()))?
        .with_context(|| format!("cannot run {}", program.display()))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || !stdout.contains(version) {
        bail!(
            "{} --version answered {:?} ({}), expected {version}",
            program.display(),
            stdout.trim(),
            output.status
        );
    }
    Ok(())
}

fn sibling(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    exe.with_file_name(name)
}

/// Remove the executable a previous update replaced (Windows cannot delete it while it
/// still runs, so this happens on the next start).
pub fn cleanup_previous(exe: &Path) {
    let _ = std::fs::remove_file(sibling(exe, ".old"));
    let _ = std::fs::remove_file(sibling(exe, ".new"));
}

/// Check for a newer release and install it in place of `exe`.
pub async fn update_executable(cfg: &UpdatesConfig, exe: &Path) -> anyhow::Result<UpdateOutcome> {
    let platform = platform().ok_or_else(|| {
        anyhow!(
            "no rust-link release package for {}/{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let current = parse_version(CURRENT_VERSION).expect("Cargo version is x.y.z");
    let client = http_client()?;
    let release = latest_release(&client, cfg).await?;
    let latest = match parse_version(&release.tag_name) {
        Some(v) if !release.draft && !release.prerelease => v,
        _ => {
            return Ok(UpdateOutcome::UpToDate {
                version: CURRENT_VERSION.into(),
            })
        }
    };
    if latest <= current {
        return Ok(UpdateOutcome::UpToDate {
            version: CURRENT_VERSION.into(),
        });
    }
    let version = format!("{}.{}.{}", latest.0, latest.1, latest.2);
    let package = format!("rust-link-{version}-{platform}");
    let archive_name = if platform.starts_with("windows") {
        format!("{package}.zip")
    } else {
        format!("{package}.tar.gz")
    };
    let asset_url = |name: &str| {
        release
            .assets
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.browser_download_url.clone())
            .ok_or_else(|| anyhow!("release {} has no {name}", release.tag_name))
    };
    let archive_url = asset_url(&archive_name)?;
    let sums_url = asset_url(&format!("{archive_name}.sha256"))?;

    let sums = String::from_utf8(download(&client, &sums_url).await?).context("checksum file is not text")?;
    let expected = sums
        .split_whitespace()
        .next()
        .filter(|h| h.len() == 64)
        .ok_or_else(|| anyhow!("{archive_name}.sha256 has no checksum"))?
        .to_ascii_lowercase();
    let archive = download(&client, &archive_url).await?;
    let actual = hex::encode(Sha256::digest(&archive));
    if actual != expected {
        bail!("checksum mismatch for {archive_name}: expected {expected}, got {actual}");
    }
    let (name, pkg) = (archive_name.clone(), package.clone());
    let binary = tokio::task::spawn_blocking(move || extract_exe(&archive, &name, &pkg)).await??;

    let staged = sibling(exe, ".new");
    let previous = sibling(exe, ".old");
    tokio::fs::write(&staged, &binary)
        .await
        .with_context(|| format!("cannot write {}", staged.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).await?;
    }
    if let Err(error) = probe(&staged, &version).await {
        let _ = tokio::fs::remove_file(&staged).await;
        return Err(error.context(format!("the downloaded rust-link {version} does not start")));
    }

    // A running executable can be renamed on Linux and Windows, not overwritten on Windows.
    let _ = tokio::fs::remove_file(&previous).await;
    tokio::fs::rename(exe, &previous)
        .await
        .with_context(|| format!("cannot move {} aside", exe.display()))?;
    if let Err(error) = tokio::fs::rename(&staged, exe).await {
        let _ = tokio::fs::rename(&previous, exe).await;
        let _ = tokio::fs::remove_file(&staged).await;
        return Err(anyhow::Error::new(error).context(format!("cannot put rust-link {version} in place")));
    }
    // Works on Linux; on Windows the old file is still running and goes at the next start.
    let _ = tokio::fs::remove_file(&previous).await;
    Ok(UpdateOutcome::Installed {
        from: CURRENT_VERSION.into(),
        to: version,
    })
}

/// Why the scheduled update does not run for this executable, if it should not.
fn skip_reason(exe: &Path) -> Option<&'static str> {
    if platform().is_none() {
        return Some("no release package for this platform");
    }
    if Path::new("/.dockerenv").exists() {
        return Some("running in Docker: pull the new image instead");
    }
    if exe.components().any(|c| c.as_os_str() == "target") {
        return Some("running a cargo build");
    }
    None
}

/// Check for rust-link updates on a schedule (`updates.enabled`).
pub fn spawn_auto_update(cfg: UpdatesConfig, shutdown: CancellationToken) {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            warn!(error = %e, "cannot locate the rust-link executable; self-update is off");
            return;
        }
    };
    cleanup_previous(&exe);
    if !cfg.enabled {
        return;
    }
    if let Some(reason) = skip_reason(&exe) {
        info!(reason, "rust-link self-update is off");
        return;
    }
    let period = Duration::from_secs(cfg.interval_hours.max(1) * 3600);
    tokio::spawn(async move {
        let mut delay = Duration::from_secs(120);
        let mut installed = false;
        loop {
            tokio::select! {
                _ = shutdown.cancelled() => return,
                _ = tokio::time::sleep(delay) => {}
            }
            delay = period;
            if installed {
                // The new build is in place; nothing more until the node restarts.
                continue;
            }
            match update_executable(&cfg, &exe).await {
                Ok(outcome @ UpdateOutcome::Installed { .. }) => {
                    warn!("{outcome}");
                    installed = true;
                }
                Ok(outcome) => info!("{outcome}"),
                Err(error) => warn!(error = %format!("{error:#}"), "rust-link self-update failed"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(parse_version("v0.2.10"), Some((0, 2, 10)));
        assert!(parse_version("0.2.10").unwrap() > parse_version("0.2.9").unwrap());
        assert_eq!(parse_version("v0.3.0-rc.1"), None);
        assert_eq!(parse_version("latest"), None);
    }
}
