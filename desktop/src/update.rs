use std::{
    io::{Read, Write},
    path::Path,
    time::Duration,
};

use reqwest::{Url, blocking::Client, redirect::Policy};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::api::Result;

const REPOSITORY: &str = "64mb/campfire";
const MAX_PACKAGE: u64 = 150 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct UpdatePackage {
    pub version: Version,
    pub name: String,
    url: String,
    digest: String,
    size: u64,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone, Copy)]
enum Platform {
    Mac,
    Debian,
    Arch,
    Windows,
}

impl Platform {
    fn current() -> Option<Self> {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => Some(Self::Mac),
            ("windows", "x86_64") => Some(Self::Windows),
            ("linux", "x86_64") => {
                let content = std::fs::read_to_string("/etc/os-release").ok()?;
                let ids = content
                    .lines()
                    .filter_map(|line| {
                        let (key, value) = line.split_once('=')?;
                        matches!(key, "ID" | "ID_LIKE").then_some(value.trim_matches(['"', '\'']))
                    })
                    .flat_map(str::split_whitespace)
                    .collect::<Vec<_>>();
                if ids.contains(&"arch") || ids.contains(&"archlinux") {
                    Some(Self::Arch)
                } else if ids.contains(&"debian") || ids.contains(&"ubuntu") {
                    Some(Self::Debian)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn filename(self, version: &Version) -> String {
        match self {
            Self::Mac => format!("Campfire-{version}-macos-arm64.dmg"),
            Self::Debian => format!("campfire-desktop_{version}_amd64.deb"),
            Self::Arch => format!("campfire-desktop-{version}-1-x86_64.pkg.tar.zst"),
            Self::Windows => format!("Campfire-{version}-windows-x64.exe"),
        }
    }
}

pub fn check() -> Result<Option<UpdatePackage>> {
    let Some(platform) = Platform::current() else {
        return Err("No packaged updater for this platform".into());
    };
    let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("valid package version");
    let client = client(Policy::none())?;
    let mut all_releases = Vec::new();
    for page in 1..=3 {
        let response = client
            .get(format!("https://api.github.com/repos/{REPOSITORY}/releases?per_page=30&page={page}"))
            .header("Accept", "application/vnd.github+json")
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .map_err(|_| "Could not check GitHub for desktop updates")?;
        let releases: Vec<Release> =
            serde_json::from_reader(response.take(4 * 1024 * 1024)).map_err(|_| "GitHub returned an invalid release list")?;
        let count = releases.len();
        all_releases.extend(releases);
        if count < 30 {
            break;
        }
    }
    newest_package(all_releases, &current, platform)
}

fn newest_package(releases: Vec<Release>, current: &Version, platform: Platform) -> Result<Option<UpdatePackage>> {
    let candidate = releases
        .into_iter()
        .filter_map(|release| {
            if release.draft || release.prerelease {
                return None;
            }
            let version = Version::parse(release.tag_name.strip_prefix("desktop-v")?).ok()?;
            if !version.pre.is_empty() || !version.build.is_empty() || &version <= current {
                return None;
            }
            let name = platform.filename(&version);
            let asset = release.assets.into_iter().find(|asset| asset.name == name)?;
            Some((version, release.tag_name, asset))
        })
        .max_by(|a, b| a.0.cmp(&b.0));
    let Some((version, tag, asset)) = candidate else { return Ok(None) };
    if !(1..=MAX_PACKAGE).contains(&asset.size) {
        return Err("The newer desktop installer has an invalid size".into());
    }
    let digest = asset
        .digest
        .as_deref()
        .and_then(|value| value.strip_prefix("sha256:"))
        .filter(|value| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("A newer desktop release exists, but its installer has no valid SHA-256 digest")?;
    let name = asset.name;
    let url = format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{name}");
    Ok(Some(UpdatePackage { version, name, url, digest: digest.to_ascii_lowercase(), size: asset.size }))
}

fn client(redirect: Policy) -> Result<Client> {
    Client::builder()
        .https_only(true)
        .redirect(redirect)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(90))
        .user_agent(concat!("CampfireDesktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "Could not initialize the update client".into())
}

fn allowed_redirect(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com" | "github-releases.githubusercontent.com")
        )
}

pub fn download(update: &UpdatePackage, target: &Path) -> Result<()> {
    let policy = Policy::custom(|attempt| {
        if attempt.previous().len() <= 4 && allowed_redirect(attempt.url()) {
            attempt.follow()
        } else {
            attempt.error("unexpected desktop update redirect")
        }
    });
    let response = client(policy)?
        .get(&update.url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|_| "Could not download the desktop update")?;
    save_verified(update, response, target)
}

fn save_verified(update: &UpdatePackage, mut data: impl Read, target: &Path) -> Result<()> {
    let parent = target.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| "Could not create an update file")?;
    let mut hash = Sha256::new();
    let mut count = 0;
    let mut buffer = [0; 65536];
    loop {
        let bytes = data.read(&mut buffer).map_err(|_| "Could not read the desktop update")?;
        if bytes == 0 {
            break;
        }
        count += bytes as u64;
        if count > update.size {
            return Err("The desktop update has an unexpected size".into());
        }
        hash.update(&buffer[..bytes]);
        file.write_all(&buffer[..bytes]).map_err(|_| "Could not save the desktop update")?;
    }
    if count != update.size || format!("{:x}", hash.finalize()) != update.digest {
        return Err("The desktop update failed its checksum check".into());
    }
    #[cfg(windows)]
    {
        // retain the Internet zone marker that a browser download would carry
        let mut zone = file.path().as_os_str().to_os_string();
        zone.push(":Zone.Identifier");
        std::fs::write(zone, "[ZoneTransfer]\r\nZoneId=3\r\n")
            .map_err(|_| "Save the installer to a drive that supports Windows download warnings")?;
    }
    #[cfg(target_os = "macos")]
    {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        let provenance = format!("0081;{now:x};Campfire;");
        if !std::process::Command::new("/usr/bin/xattr")
            .args(["-w", "com.apple.quarantine", &provenance])
            .arg(file.path())
            .status()
            .is_ok_and(|status| status.success())
        {
            return Err("Could not apply macOS download provenance to the installer".into());
        }
    }
    file.persist(target).map_err(|_| "Could not put the verified update into place")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_newer_stable_desktop_release_with_the_exact_package_is_selected() {
        let release = |tag: &str, name: &str| Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset { name: name.into(), size: 12, digest: Some(format!("sha256:{}", "a".repeat(64))) }],
        };
        let package = newest_package(
            vec![
                release("android-v10.0.0", "Campfire-10.0.0-macos-arm64.dmg"),
                release("desktop-v1.2.0", "Campfire-1.2.0-macos-arm64.dmg"),
                release("desktop-v1.3.0-beta.1", "Campfire-1.3.0-beta.1-macos-arm64.dmg"),
                release("desktop-v1.4.0", "Campfire-1.4.0-windows-x64.exe"),
            ],
            &Version::new(1, 0, 0),
            Platform::Mac,
        )
        .unwrap()
        .unwrap();
        assert_eq!(package.version, Version::new(1, 2, 0));
        assert!(package.url.ends_with("/desktop-v1.2.0/Campfire-1.2.0-macos-arm64.dmg"));
    }

    #[test]
    fn a_matching_unverifiable_release_is_an_error_not_an_empty_result() {
        let release = Release {
            tag_name: "desktop-v2.0.0".into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset { name: "Campfire-2.0.0-macos-arm64.dmg".into(), size: 12, digest: None }],
        };
        assert!(newest_package(vec![release], &Version::new(1, 0, 0), Platform::Mac).is_err());
    }

    #[test]
    fn update_rejects_tampered_content_without_replacing_the_destination() {
        let bytes = b"verified installer";
        let update = UpdatePackage {
            version: Version::new(2, 0, 0),
            name: "update".into(),
            url: String::new(),
            digest: format!("{:x}", Sha256::digest(bytes)),
            size: bytes.len() as u64,
        };
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("update");
        std::fs::write(&target, b"original").unwrap();
        assert!(save_verified(&update, &b"tampered installer"[..], &target).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"original");
        save_verified(&update, &bytes[..], &target).unwrap();
        assert_eq!(std::fs::read(target).unwrap(), bytes);
    }
}
