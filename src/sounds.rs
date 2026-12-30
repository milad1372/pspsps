//! The sounds inside the app, and the user's own recordings.
use crate::platform;
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};

const BUILT_IN: [(&str, &[u8]); 2] = [("Pspsps", include_bytes!("../assets/Pspsps.wav")), ("Purr", include_bytes!("../assets/Purr.wav"))];
const LARGEST: usize = 3_000_000;

/// Every .wav file in this folder is offered as a sound.
pub fn folder(root: &Path) -> PathBuf {
    root.join("sounds")
}

fn own(root: &Path) -> Vec<(String, PathBuf)> {
    let mut found: Vec<_> = fs::read_dir(folder(root)).into_iter().flatten().flatten().map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.to_owned(), p)))
        .collect();
    found.sort();
    found
}

/// The user's own first, then ours.
pub fn names(root: &Path) -> Vec<String> {
    let mut names: Vec<String> = own(root).into_iter().map(|s| s.0).take(8).collect();
    for (name, _) in BUILT_IN {
        if !names.iter().any(|n| n == name) {
            names.push(name.into());
        }
    }
    names
}

/// The sound that will really play. Earlier versions offered more of them, some from the system.
pub fn known(root: &Path, name: &str) -> String {
    if names(root).iter().any(|n| n == name) || platform::has_system_sound(name) { name.into() } else { BUILT_IN[0].0.into() }
}

pub fn play(root: &Path, name: &str) {
    let mine = own(root).into_iter().find(|s| s.0 == name).and_then(|s| fs::read(s.1).ok()).map(Cow::Owned);
    let ours = || BUILT_IN.iter().find(|s| s.0 == name).map(|s| Cow::Borrowed(s.1));
    match mine.or_else(ours) {
        Some(data) => platform::play(data),
        None if platform::play_system_sound(name) => {}
        None => platform::play(Cow::Borrowed(BUILT_IN[0].1)),
    }
}

/// The recordings called "My ...", which a newly connected computer copies so that both sound the same.
pub fn own_recordings(root: &Path) -> Value {
    let mut found = Map::new();
    for (name, path) in own(root).into_iter().filter(|s| s.0.starts_with("My ")).take(10) {
        if let Some(data) = fs::read(path).ok().filter(|d| d.len() < LARGEST) {
            found.insert(name, json!(encode(&data)));
        }
    }
    Value::Object(found)
}

pub fn keep_recordings(root: &Path, from: &Map<String, Value>) {
    for (title, value) in from.iter().take(10) {
        let name: String = title.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).take(60).collect();
        let name = name.trim();
        let Some(data) = value.as_str().and_then(decode) else { continue };
        let path = folder(root).join(format!("{name}.wav"));
        if !name.starts_with("My ") || !(44..LARGEST).contains(&data.len()) || !data.starts_with(b"RIFF") || path.exists() {
            continue;
        }
        let _ = fs::create_dir_all(folder(root));
        let _ = fs::write(path, data);
    }
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let bits = part.iter().fold(0u32, |sum, b| sum << 8 | u32::from(*b)) << (8 * (3 - part.len()));
        for i in 0..4 {
            out.push(if i <= part.len() { DIGITS[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

pub fn decode(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for part in text.as_bytes().chunks(4) {
        let mut bits = 0u32;
        for c in part {
            bits = bits << 6 | DIGITS.iter().position(|d| d == c)? as u32;
        }
        bits <<= 6 * (4 - part.len());
        out.extend_from_slice(&bits.to_be_bytes()[1..part.len()]);
    }
    Some(out)
}
