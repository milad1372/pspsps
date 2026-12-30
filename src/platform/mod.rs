//! The parts that differ between systems. Each file offers the same functions and the same `Tray`.
use crate::watch::Item;
use std::sync::{Arc, Mutex};

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;
#[cfg(unix)]
mod unix;

pub use system::*;

/// What the Windows app asks before it installs itself. `old` is the version that is there now.
#[cfg(any(windows, test))]
fn install_question(is_there: bool, old: Option<crate::Version>) -> String {
    use crate::{VERSION, version_text};
    let new = version_text(VERSION);
    match old.filter(|_| is_there) {
        Some(old) if old < VERSION => format!("Update Pspsps from {} to {new}?", version_text(old)),
        Some(old) if old == VERSION => format!("Pspsps {new} is already on this PC. Install it again?"),
        Some(old) => format!("This file is an older version. Pspsps {} is on this PC, and this is {new}.\n\nGo back to {new}?", version_text(old)),
        None if is_there => format!("Update Pspsps to {new}?"),
        None => format!("Install Pspsps {new} on this PC?\n\nIt puts a cat in your taskbar that shows what Claude Code is doing. It starts with Windows and adds status hooks to Claude Code's settings, after making a backup of them."),
    }
}

/// Continues a session whose program has gone: in its editor, or in a terminal.
pub fn resume(place: &crate::core::Place, id: &str) -> Result<(), String> {
    if !place.entry.contains("vscode") {
        return continue_in_terminal(place, id);
    }
    // The link opens in the editor window that is in front, so bring the right one there first.
    bring_forward(place);
    let link = format!("{}://anthropic.claude-code/open?session={id}", editor(&place.app));
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        open(&link);
    });
    Ok(())
}

/// Opens a session of another computer in the Claude app, or in the browser where there is no app.
pub fn open_remote(id: &str) {
    let scheme = if has_claude_app() { "claude" } else { "https" };
    open(&format!("{scheme}://claude.ai/code/{id}"));
}

/// The kind of link that each relative of VS Code opens. `app` is a program's name, or its ID on a Mac.
fn editor(app: &str) -> &'static str {
    let app = app.to_lowercase();
    let known = [("cursor", "cursor"), ("todesktop.230313mzl4w4u92", "cursor"), ("insiders", "vscode-insiders"), ("windsurf", "windsurf"), ("codium", "vscodium")];
    known.iter().find(|k| app.contains(k.0)).map_or("vscode", |k| k.1)
}

/// The last part of a path, which editors and terminals tend to show in a window's title.
#[cfg(not(target_os = "macos"))]
fn folder_name(folder: &str) -> String {
    folder.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default().to_lowercase()
}

/// What the menu shows. The app keeps it up to date; the tray reads it when the menu opens.
pub type SharedMenu = Arc<Mutex<Vec<Item>>>;

/// What reaches the app from its icon, its menu and its other threads.
#[derive(Debug)]
pub enum Signal {
    Chose(crate::watch::Action),
    /// The menu is about to show. Some Linux desktops say nothing more than this.
    MenuShows,
    MenuOpened,
    MenuClosed,
    /// The user started the app while it was already running.
    OpenedAgain,
    /// The user turned notifications on, but the system doesn't allow them.
    NotificationsDenied,
    Joined(Result<String, String>),
    /// Whether the phone could be reached with the new keys, and which sounds are there.
    PhoneConnected(Result<crate::phone::Uploaded, crate::phone::Trouble>),
    /// What GitHub said about a newer version, and whether that one could be installed.
    Looked(Result<Option<crate::update::Found>, crate::update::Trouble>),
    Installed(Result<(), crate::update::Trouble>),
    PhoneCalled(Result<crate::phone::Uploaded, crate::phone::Trouble>),
    /// A screen reader asked for something.
    Reader(accesskit_winit::WindowEvent),
}

impl From<accesskit_winit::Event> for Signal {
    fn from(event: accesskit_winit::Event) -> Signal {
        Signal::Reader(event.window_event)
    }
}

pub type Signals = winit::event_loop::EventLoopProxy<Signal>;

#[cfg(test)]
mod tests {
    use super::install_question as ask;
    #[test]
    fn the_update_window_names_both_versions() {
        let (new, (a, b, c)) = (env!("CARGO_PKG_VERSION"), crate::VERSION);
        assert_eq!(ask(true, Some((3, 5, 0))), format!("Update Pspsps from 3.5.0 to {new}?"));
        assert!(ask(true, Some((a, b, c))).starts_with(&format!("Pspsps {new} is already")));
        assert!(ask(true, Some((a, b, c + 1))).starts_with("This file is an older version."));
        assert_eq!(ask(true, None), format!("Update Pspsps to {new}?"));
        assert!(ask(false, None).starts_with(&format!("Install Pspsps {new} on this PC?")));
    }
}
