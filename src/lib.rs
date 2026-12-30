//! Pspsps: a cat that shows what Claude Code is doing.
pub mod access;
pub mod app;
pub mod cat;
pub mod claude;
pub mod core;
pub mod link;
pub mod page;
pub mod panel;
pub mod phone;
pub mod platform;
pub mod settings;
pub mod sounds;
pub mod update;
pub mod watch;

/// A version of Pspsps or of Claude Code.
pub type Version = (u32, u32, u32);

const fn part(text: &str) -> u32 {
    let (bytes, mut i, mut sum) = (text.as_bytes(), 0, 0);
    while i < bytes.len() {
        sum = sum * 10 + (bytes[i] - b'0') as u32;
        i += 1;
    }
    sum
}
pub const VERSION: Version = (part(env!("CARGO_PKG_VERSION_MAJOR")), part(env!("CARGO_PKG_VERSION_MINOR")), part(env!("CARGO_PKG_VERSION_PATCH")));

pub fn version_text(v: Version) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}
