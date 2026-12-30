//! Linux: the tray icon (StatusNotifierItem), sounds, notifications and installing.
use super::{SharedMenu, Signal, Signals, unix};
use crate::cat::Look;
use crate::claude;
use crate::core::{Place, clean, write_whole};
use crate::settings::Settings;
use crate::watch::{Item, Row};
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem, Submenu};
use std::borrow::Cow;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use x11rb::protocol::screensaver::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, GetPropertyReply};

pub use unix::{local_time, tailscale_address};

/// Each step travels over D-Bus, so only the cursor blinks.
pub const PULSE_STEPS: u32 = 2;

fn base(variable: &str, usual: &str) -> PathBuf {
    std::env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| claude::home().join(usual))
}

pub fn data_folder() -> PathBuf {
    base("XDG_DATA_HOME", ".local/share").join("pspsps")
}

pub fn computer_name() -> String {
    let pretty = fs::read_to_string("/etc/machine-info").ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("PRETTY_HOSTNAME=").map(|n| n.trim_matches('"').to_owned())));
    let name = pretty.filter(|n| !n.is_empty()).or_else(|| fs::read_to_string("/proc/sys/kernel/hostname").ok()).unwrap_or_default();
    let name = clean(&name, 60);
    if name.is_empty() { "Linux".into() } else { name }
}

pub fn hide_console(_: &mut Command) {}

pub fn open(target: &str) {
    let _ = Command::new("xdg-open").arg(target).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// Whether an app on this computer opens claude:// links.
pub fn has_claude_app() -> bool {
    unix::output("xdg-mime", &["query", "default", "x-scheme-handler/claude"]).is_some()
}

pub fn migrate(_: &Settings) {}

// Processes

fn process(pid: u32) -> Option<(u32, String, f64)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (open, close) = (stat.find('(')?, stat.rfind(')')?);
    let rest: Vec<&str> = stat.get(close + 1..)?.split_whitespace().collect();
    // The start time is counted in ticks since the computer started. It only has to stay the same.
    Some((rest.get(1)?.parse().ok()?, stat.get(open + 1..close)?.to_owned(), rest.get(19)?.parse().ok()?))
}

pub fn find_place() -> Place {
    let place = unix::claude_process(process);
    // The editor's name, for its links.
    let app = family(place.pid).into_iter().map(|p| p.1).find(|n| ["code", "code-insiders", "cursor", "windsurf", "codium"].contains(&n.as_str()));
    Place { app: app.unwrap_or_default(), ..place }
}

/// A process, its parent, and so on.
fn family(pid: u32) -> Vec<(u32, String)> {
    let (mut at, mut found) = (pid, vec![]);
    while let Some((parent, name, _)) = (at > 1 && found.len() < 20).then(|| process(at)).flatten() {
        found.push((at, name));
        at = parent;
    }
    found
}

pub fn is_alive(place: &Place) -> bool {
    unix::is_running(place.pid) && process(place.pid).is_none_or(|p| place.pid_start == 0.0 || p.2 == place.pid_start)
}

/// Works on X11. Wayland doesn't let one app bring another's window forward.
pub fn bring_forward(place: &Place) {
    let _ = raise_window(place);
}

/// The X11 screen, with what is needed to ask about windows.
struct Screen {
    x: x11rb::rust_connection::RustConnection,
    root: u32,
}

impl Screen {
    fn open() -> Option<Screen> {
        use x11rb::connection::Connection;
        let (x, screen) = x11rb::connect(None).ok()?;
        let root = x.setup().roots.get(screen)?.root;
        Some(Screen { x, root })
    }
    fn atom(&self, name: &str) -> Option<u32> {
        self.x.intern_atom(false, name.as_bytes()).ok()?.reply().ok().map(|a| a.atom)
    }
    fn read(&self, window: u32, name: &str) -> Option<GetPropertyReply> {
        self.x.get_property(false, window, self.atom(name)?, AtomEnum::ANY, 0, 4096).ok()?.reply().ok()
    }
    fn numbers(&self, window: u32, name: &str) -> Vec<u32> {
        self.read(window, name).and_then(|p| p.value32().map(Iterator::collect)).unwrap_or_default()
    }
    /// One program can have several windows: the title often names the folder.
    fn names(&self, window: u32, folder: &str) -> bool {
        let folder = super::folder_name(folder);
        !folder.is_empty() && self.read(window, "_NET_WM_NAME").is_some_and(|t| String::from_utf8_lossy(&t.value).to_lowercase().contains(&folder))
    }
}

/// Whether the user used the computer in the last minute.
pub fn is_used() -> bool {
    let idle = || {
        let screen = Screen::open()?;
        Some(screen.x.screensaver_query_info(screen.root).ok()?.reply().ok()?.ms_since_user_input)
    };
    idle().is_some_and(|ms| ms < 60_000)
}

pub fn curl() -> PathBuf {
    "curl".into()
}

/// Whether the session's window is in front, and the user used the computer in the last minute. `others` are the
/// places of the other sessions, because one window can hold several.
pub fn is_in_front(place: &Place, others: &[&Place]) -> bool {
    let check = || {
        let screen = Screen::open()?;
        let window = *screen.numbers(screen.root, "_NET_ACTIVE_WINDOW").first().filter(|w| **w != 0)?;
        let owner = *screen.numbers(window, "_NET_WM_PID").first()?;
        let is_inside = |place: &Place| family(place.pid).iter().any(|p| p.0 == owner);
        Some(is_inside(place) && (!others.iter().any(|o| is_inside(o)) || screen.names(window, &place.folder)))
    };
    is_used() && check().unwrap_or(false)
}

fn raise_window(place: &Place) -> Option<()> {
    use x11rb::connection::Connection;
    let family = family(place.pid);
    let screen = Screen::open()?;
    // From the front to the back, with the process that each window belongs to.
    let windows: Vec<(u32, u32)> = screen.numbers(screen.root, "_NET_CLIENT_LIST_STACKING").into_iter().rev()
        .filter_map(|w| Some((w, *screen.numbers(w, "_NET_WM_PID").first()?))).collect();
    let owned: Vec<u32> = family.iter().map(|p| windows.iter().filter(|w| w.1 == p.0).map(|w| w.0).collect::<Vec<_>>()).find(|w| !w.is_empty())?;
    let window = *owned.iter().find(|w| screen.names(**w, &place.folder)).or(owned.first())?;
    let ask = ClientMessageEvent::new(32, window, screen.atom("_NET_ACTIVE_WINDOW")?, [2, 0, 0, 0, 0]);
    screen.x.send_event(false, screen.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ask).ok()?;
    screen.x.flush().ok()
}

pub fn continue_in_terminal(place: &Place, id: &str) -> Result<(), String> {
    let file = unix::write_resume_script(place, id)?;
    let terminals = [
        ("x-terminal-emulator", "-e"), ("ptyxis", "--"), ("kgx", "--"), ("gnome-terminal", "--"), ("konsole", "-e"), ("xfce4-terminal", "-x"),
        ("kitty", "--"), ("alacritty", "-e"), ("foot", "--"), ("xterm", "-e"),
    ];
    for (terminal, flag) in terminals {
        if Command::new(terminal).args([flag, "/bin/sh"]).arg(&file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok() {
            return Ok(());
        }
    }
    Err(format!("No terminal was found. To continue the session yourself, run:\n\nclaude --resume {id}"))
}

pub fn reduces_motion() -> bool {
    static ANSWER: OnceLock<bool> = OnceLock::new();
    *ANSWER.get_or_init(|| unix::output("gsettings", &["get", "org.gnome.desktop.interface", "enable-animations"]).is_some_and(|a| a == "false"))
}

// Sounds

pub fn has_system_sound(_: &str) -> bool {
    false
}
pub fn play_system_sound(_: &str) -> bool {
    false
}

pub fn play(data: Cow<'static, [u8]>) {
    static PLAYING: Mutex<Option<Child>> = Mutex::new(None);
    let file = base("XDG_RUNTIME_DIR", ".cache").join("pspsps-sound.wav");
    if let Some(mut old) = PLAYING.lock().unwrap().take() {
        let _ = old.kill();
        let _ = old.wait();
    }
    if fs::write(&file, data).is_err() {
        return;
    }
    // PipeWire, PulseAudio, then plain ALSA: whichever this computer has.
    for player in ["pw-play", "paplay", "aplay"] {
        if let Ok(child) = Command::new(player).arg(&file).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            *PLAYING.lock().unwrap() = Some(child);
            return;
        }
    }
}

// Installing and starting at login

fn installed_path() -> PathBuf {
    claude::home().join(".local/bin/pspsps")
}
fn menu_entry() -> PathBuf {
    base("XDG_DATA_HOME", ".local/share").join("applications/pspsps.desktop")
}
fn icon_file() -> PathBuf {
    base("XDG_DATA_HOME", ".local/share").join("icons/hicolor/256x256/apps/pspsps.png")
}
fn login_file() -> PathBuf {
    base("XDG_CONFIG_HOME", ".config").join("autostart/pspsps.desktop")
}

fn put(path: &Path, data: &[u8]) -> Result<(), String> {
    fs::create_dir_all(path.parent().unwrap_or(Path::new("/"))).and_then(|()| write_whole(path, data)).map_err(|e| format!("{} couldn't be written. {e}", path.display()))
}

fn desktop_entry() -> String {
    let program = installed_path().display().to_string().replace('\\', "\\\\\\\\").replace('"', "\\\\\"").replace('%', "%%");
    format!("[Desktop Entry]\nType=Application\nName=Pspsps\nComment=Shows what Claude Code is doing\nExec=\"{program}\"\nIcon=pspsps\nTerminal=false\nCategories=Development;Utility;\n")
}

pub fn starts_at_login() -> bool {
    login_file().exists()
}
pub fn set_starts_at_login(on: bool) -> Result<(), String> {
    if on { put(&login_file(), desktop_entry().as_bytes()) } else { fs::remove_file(login_file()).map_err(|e| e.to_string()) }
}

/// Puts the app in place and connects it to Claude Code.
pub fn install() -> Result<String, String> {
    let here = std::env::current_exe().map_err(|e| e.to_string())?;
    let first = !installed_path().exists();
    if here != installed_path() {
        put(&installed_path(), &fs::read(&here).map_err(|e| e.to_string())?)?;
        crate::core::only_for_me(&installed_path(), 0o755);
    }
    put(&icon_file(), include_bytes!("../../assets/icon-256.png"))?;
    put(&menu_entry(), desktop_entry().as_bytes())?;
    if first {
        set_starts_at_login(true)?;
    }
    let done = claude::update_hooks(Some(&installed_path().display().to_string()), claude::version())?;
    if !ask_to_quit() {
        return Err("The new version is in place, but the old one is still running. Click the cat, choose Quit Pspsps, and start it again.".into());
    }
    Command::new(installed_path()).args(if first { &["--welcome"][..] } else { &[] }).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    Ok(format!("{done}\n\nPspsps {} is running. Look for the cat in your top bar or taskbar.\nRestart any Claude Code sessions that are already open, so they start reporting.", env!("CARGO_PKG_VERSION")))
}

/// Unpacks the new version, which then puts itself in this one's place.
pub fn install_update(file: &Path, version: &str) -> Result<(), String> {
    let folder = file.parent().unwrap_or(Path::new("/"));
    let done = Command::new("tar").arg("-xzf").arg(file).arg("-C").arg(folder).stderr(Stdio::null()).status();
    if !done.is_ok_and(|s| s.success()) {
        return Err("The download couldn't be unpacked.".into());
    }
    let program = folder.join("pspsps").join("pspsps");
    crate::update::try_out(&program, version)?;
    Command::new(program).arg("install").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(drop).map_err(|e| format!("The new version didn't start. {e}"))
}

pub fn is_in_place() -> bool {
    let me = std::env::current_exe().and_then(fs::canonicalize);
    me.ok().zip(fs::canonicalize(installed_path()).ok()).is_some_and(|(a, b)| a == b)
}

/// What Claude Code's hooks start.
pub fn program() -> PathBuf {
    if is_in_place() { installed_path() } else { std::env::current_exe().unwrap_or_default() }
}

pub fn remove_itself() -> Result<(), String> {
    claude::update_hooks(None, None)?;
    for file in [login_file(), menu_entry(), icon_file(), installed_path()] {
        let _ = fs::remove_file(file);
    }
    fs::remove_dir_all(crate::app::root()).map_err(|e| e.to_string())
}

// One cat at a time

/// The running app holds this lock. A new version asks it to quit with a file, and waits for the lock.
fn lock_file() -> Option<File> {
    fs::create_dir_all(crate::app::root()).ok()?;
    File::options().create(true).truncate(false).write(true).open(crate::app::root().join("app.lock")).ok()
}
fn quit_file() -> PathBuf {
    crate::app::root().join("quit")
}

pub fn is_only_one() -> bool {
    static HELD: OnceLock<File> = OnceLock::new();
    let _ = fs::remove_file(quit_file());
    let Some(file) = lock_file() else { return true };
    let mine = file.try_lock().is_ok();
    if mine {
        let _ = HELD.set(file);
    }
    mine
}

/// Returns whether the running app, if there is one, has stopped.
pub fn ask_to_quit() -> bool {
    let Some(file) = lock_file() else { return true };
    let _ = fs::write(quit_file(), "");
    let has_stopped = (0..80).any(|_| file.try_lock().is_ok() || { std::thread::sleep(Duration::from_millis(100)); false });
    let _ = fs::remove_file(quit_file());
    has_stopped
}

pub fn wants_to_quit() -> bool {
    quit_file().exists()
}

// The tray icon

struct Icon {
    signals: Signals,
    menu: SharedMenu,
    look: Look,
    tip: String,
}

impl Icon {
    fn items(&self, items: &[Item]) -> Vec<MenuItem<Icon>> {
        let text = |t: &str| t.replace('_', "__"); // an underscore marks a shortcut key
        let session = |row: &Row| -> MenuItem<Icon> {
            let (action, icon_data) = (row.action.clone(), row.look.map(|l| png(&l, 32)).unwrap_or_default());
            let label = if row.detail.is_empty() { row.text.clone() } else { format!("{}: {}", row.text, row.more()) };
            StandardItem { label: text(&label), icon_data, activate: Box::new(move |me: &mut Icon, _| me.send(Signal::Chose(action.clone()))), ..StandardItem::default() }.into()
        };
        items.iter().map(|item| match item {
            Item::Line => MenuItem::Separator,
            Item::Label(label) => StandardItem { label: text(label), enabled: false, ..StandardItem::default() }.into(),
            Item::Row(Row { text: label, checked: Some(checked), action, .. }) => {
                let action = action.clone();
                CheckmarkItem { label: text(label), checked: *checked, activate: Box::new(move |me: &mut Icon, _| me.send(Signal::Chose(action.clone()))), ..CheckmarkItem::default() }.into()
            }
            Item::Row(row) => session(row),
            Item::More { text: label, look, rows } => {
                Submenu { label: text(label), icon_data: png(look, 32), submenu: rows.iter().map(session).collect(), ..Submenu::default() }.into()
            }
        }).collect()
    }
    fn send(&self, signal: Signal) {
        let _ = self.signals.send_event(signal);
    }
}

fn png(look: &Look, size: usize) -> Vec<u8> {
    let picture = look.draw(size);
    let Some(mut pixels) = tiny_skia::Pixmap::new(size as u32, size as u32) else { return vec![] };
    for (to, from) in pixels.pixels_mut().iter_mut().zip(picture.rgba.chunks(4)) {
        *to = tiny_skia::ColorU8::from_rgba(from[0], from[1], from[2], from[3]).premultiply();
    }
    pixels.encode_png().unwrap_or_default()
}

impl ksni::Tray for Icon {
    /// A left click opens the menu too.
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "pspsps".into()
    }
    fn title(&self) -> String {
        "Pspsps".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [16, 32, 48].map(|size| {
            let data = self.look.draw(size).rgba.chunks(4).flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
            ksni::Icon { width: size as i32, height: size as i32, data }
        }).into()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: "Pspsps".into(), description: self.tip.clone(), ..ksni::ToolTip::default() }
    }
    fn menu(&self) -> Vec<MenuItem<Icon>> {
        self.items(&self.menu.lock().unwrap().clone())
    }
    fn menu_about_to_show(&mut self) {
        self.send(Signal::MenuShows);
    }
    fn menu_open(&mut self) {
        self.send(Signal::MenuOpened);
    }
    fn menu_close(&mut self) {
        self.send(Signal::MenuClosed);
    }
    /// The desktop may start after the app, or restart: keep waiting for it.
    fn tray_unavailable(&self, _: ksni::Error) -> bool {
        true
    }
}

pub struct Tray {
    handle: Handle<Icon>,
    last: Mutex<Option<(Look, String)>>,
}

impl Tray {
    pub fn new(signals: Signals, menu: SharedMenu) -> Result<Tray, String> {
        let icon = Icon { signals, menu, look: Look::still(Default::default(), true), tip: String::new() };
        let handle = icon.assume_sni_available(true).spawn().map_err(|e| format!("The tray icon couldn't start. {e}"))?;
        Ok(Tray { handle, last: Mutex::default() })
    }

    pub fn show(&self, look: Look, tip: &str) {
        let mut last = self.last.lock().unwrap();
        if last.as_ref().is_some_and(|l| l.0 == look && l.1 == tip) {
            return;
        }
        *last = Some((look, tip.into()));
        self.handle.update(|icon| (icon.look, icon.tip) = (look, tip.into()));
    }

    /// The desktop keeps its own copy of the menu, so tell it that there is a new one.
    pub fn menu_changed(&self) {
        self.handle.update(|_| {});
    }

    pub fn place_beside_clock(&self) {}
    pub fn tick(&self, _: &Path) {}
    pub fn allow_notifications(&self) {}
    pub fn come_forward(&self) {}

    pub fn notify(&self, title: &str, body: &str) {
        let _ = Command::new("notify-send").args(["--app-name=Pspsps", "--icon=pspsps", "--", title, body]).stderr(Stdio::null()).spawn();
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.handle.shutdown().wait();
    }
}
