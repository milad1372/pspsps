//! Looks for a newer Pspsps on GitHub and installs it.
//!
//! Every download is signed with a key that only the author has, and that is not kept on GitHub. Its other half
//! is in `assets/update.pub`, so a file from anyone else is never installed. Without that file, there are no updates.
use crate::claude::parse_version;
use crate::{VERSION, Version, platform, version_text};
use minisign_verify::{PublicKey, Signature};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where the project lives. A test build can name another place.
pub const SITE: &str = match option_env!("PSPSPS_SITE") {
    Some(site) => site,
    None => "https://github.com/milad1372/pspsps",
};
const KEY: &str = include_str!("../assets/update.pub");
/// This system's download.
const FILE: &str = if cfg!(windows) {
    "Pspsps.exe"
} else if cfg!(target_os = "macos") {
    "Pspsps-mac.zip"
} else if cfg!(target_arch = "aarch64") {
    "pspsps-linux-aarch64.tar.gz"
} else {
    "pspsps-linux-x86_64.tar.gz"
};
const MOST: usize = 100_000_000;

/// A newer version that GitHub has.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub version: Version,
    signature: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// No connection, or GitHub has a problem. Trying later can help.
    NoAnswer,
    /// There is no such file.
    Missing,
    /// Somebody else made or changed the file.
    NotGenuine,
    Failed(String),
}

impl Trouble {
    pub fn text(&self) -> String {
        match self {
            Trouble::NoAnswer => "GitHub didn't answer. Check the internet connection, then try again.".into(),
            Trouble::Missing => "GitHub doesn't have the file for this computer.".into(),
            Trouble::NotGenuine => "The download isn't signed by the author of Pspsps, so it was not installed. Don't install it by hand either.".into(),
            Trouble::Failed(why) => why.clone(),
        }
    }
}

fn key(text: &str) -> Option<PublicKey> {
    text.lines().map(str::trim).rfind(|l| !l.is_empty() && !l.contains(' ')).and_then(|l| PublicKey::from_base64(l).ok())
}

/// Whether this copy can replace itself: the author has a key, and the app is where it was installed.
pub fn is_possible() -> bool {
    key(KEY).is_some() && platform::is_in_place()
}

/// The page that tells what is new.
pub fn page(version: Version) -> String {
    format!("{SITE}/releases/tag/v{}", version_text(version))
}

fn folder() -> PathBuf {
    crate::app::root().join("update")
}
/// Removes what the last update left behind.
pub fn tidy() {
    let _ = std::fs::remove_dir_all(folder());
}

fn fetch(address: &str, to: &Path, most: usize) -> Result<Vec<u8>, Trouble> {
    let allowed = if SITE.starts_with("https:") { "=https" } else { "=http,https" };
    let mut command = Command::new(platform::curl());
    platform::hide_console(&mut command);
    let out = command
        .args(["-q", "--silent", "--location", "--fail", "--max-redirs", "5", "--connect-timeout", "15", "--max-time", "600", "--proto", allowed, "--proto-redir", allowed])
        .args(["--user-agent", concat!("Pspsps/", env!("CARGO_PKG_VERSION")), "--max-filesize", &most.to_string(), "--write-out", "%{http_code}", "--output"])
        .arg(to).arg(address).stdin(Stdio::null()).stderr(Stdio::null()).output()
        .map_err(|_| Trouble::Failed("This needs the program curl, which this computer doesn't have.".into()))?;
    match (out.status.success(), String::from_utf8_lossy(&out.stdout).trim()) {
        (true, "200") => std::fs::read(to).ok().filter(|d| d.len() <= most).ok_or_else(|| Trouble::Failed("The download couldn't be saved.".into())),
        (_, "404") => Err(Trouble::Missing),
        _ => Err(Trouble::NoAnswer),
    }
}

/// The version that a signature names. It is only a claim until the file has been checked.
fn claimed_version(signature: &str, file: &str) -> Option<Version> {
    let signature = Signature::decode(signature).ok()?;
    let version = signature.trusted_comment().strip_prefix("pspsps ")?.strip_suffix(file)?.trim();
    parse_version(version).filter(|v| version_text(*v) == version)
}

/// Asks GitHub for the newest version. One small file answers that: the signature of this system's download.
pub fn look() -> Result<Option<Found>, Trouble> {
    let folder = folder();
    std::fs::create_dir_all(&folder).map_err(|e| Trouble::Failed(format!("The download couldn't be saved. {e}")))?;
    let answer = match fetch(&format!("{SITE}/releases/latest/download/{FILE}.minisig"), &folder.join("latest.minisig"), 10_000) {
        Err(Trouble::Missing) => return Ok(None), // nothing is published yet
        answer => answer?,
    };
    let signature = String::from_utf8(answer).unwrap_or_default();
    Ok(claimed_version(&signature, FILE).filter(|v| *v > VERSION).map(|version| Found { version, signature }))
}

/// Whether the author signed exactly this file, as this version, for this system.
fn is_genuine(key: &PublicKey, data: &[u8], found: &Found, file: &str) -> bool {
    Signature::decode(&found.signature).is_ok_and(|s| {
        // The comment is signed too, so an old file can't pass for a new one, or one system's for another's.
        key.verify(data, &s, false).is_ok() && s.trusted_comment() == format!("pspsps {} {file}", version_text(found.version))
    })
}

/// Downloads the new version, checks it and puts it in place. This app then has to quit, and the new one starts.
pub fn install(found: &Found) -> Result<(), Trouble> {
    let key = key(KEY).ok_or(Trouble::Missing)?;
    let file = folder().join(FILE);
    std::fs::create_dir_all(folder()).map_err(|e| Trouble::Failed(format!("The download couldn't be saved. {e}")))?;
    let data = fetch(&format!("{SITE}/releases/download/v{}/{FILE}", version_text(found.version)), &file, MOST)?;
    if !is_genuine(&key, &data, found, FILE) {
        tidy();
        return Err(Trouble::NotGenuine);
    }
    platform::install_update(&file, &version_text(found.version)).map_err(Trouble::Failed)
}

/// Runs the new program once before it replaces the old one, to see that it works on this computer.
#[cfg(unix)]
pub fn try_out(program: &Path, version: &str) -> Result<(), String> {
    let out = Command::new(program).arg("version").stdin(Stdio::null()).stderr(Stdio::null()).output();
    if out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == version) { Ok(()) } else { Err("The new version doesn't run on this computer, so the old one stays.".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made for this test only, with `release key` and `release sign`.
    const TEST_KEY: &str = include_str!("../tests/update/test.pub");
    const SIGNED: &[u8] = include_bytes!("../tests/update/Pspsps.exe");
    const SIGNATURE: &str = include_str!("../tests/update/Pspsps.exe.minisig");

    #[test]
    fn only_the_authors_files_are_installed() {
        let key = key(TEST_KEY).unwrap();
        let version = claimed_version(SIGNATURE, "Pspsps.exe").unwrap();
        assert_eq!(version, (9, 8, 7));
        let found = Found { version, signature: SIGNATURE.into() };
        assert!(is_genuine(&key, SIGNED, &found, "Pspsps.exe"));
        // Changed in any way: the file, the version, the system, the signature, or the key.
        assert!(!is_genuine(&key, b"something else", &found, "Pspsps.exe"));
        assert!(!is_genuine(&key, SIGNED, &Found { version: (9, 9, 9), ..found.clone() }, "Pspsps.exe"));
        assert!(!is_genuine(&key, SIGNED, &found, "Pspsps-mac.zip"));
        let newer = Found { version: (9, 9, 9), signature: SIGNATURE.replace("9.8.7", "9.9.9") };
        assert_eq!(claimed_version(&newer.signature, "Pspsps.exe"), Some((9, 9, 9)), "anyone can claim this");
        assert!(!is_genuine(&key, SIGNED, &newer, "Pspsps.exe"), "but not sign it");
        let other = PublicKey::from_base64("RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3").unwrap();
        assert!(!is_genuine(&other, SIGNED, &found, "Pspsps.exe"));
    }

    #[test]
    fn odd_answers() {
        for text in ["", "<html>", "untrusted comment: x\nabc\ntrusted comment: pspsps 9.9.9 Pspsps.exe\nabc"] {
            assert_eq!(claimed_version(text, "Pspsps.exe"), None);
        }
        assert_eq!(claimed_version(SIGNATURE, "Pspsps-mac.zip"), None, "for another system");
        assert!(key("untrusted comment: no key yet\n").is_none() && key("").is_none());
    }
}
