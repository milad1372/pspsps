//! macOS: the menu bar item, sounds, notifications and starting at login.
use super::{SharedMenu, Signal, Signals, unix};
use crate::cat::{Look, Picture};
use crate::core::{Place, clean, write_whole};
use crate::settings::{self, Settings};
use crate::watch::{Action, Item, Row};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_user_notifications::*;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use unix::{local_time, tailscale_address};

/// How many pictures make up one pulse of two seconds.
pub const PULSE_STEPS: u32 = 20;

pub fn data_folder() -> PathBuf {
    crate::claude::home().join("Library/Application Support/Pspsps")
}

pub fn computer_name() -> String {
    clean(&unix::output("/usr/sbin/scutil", &["--get", "ComputerName"]).unwrap_or_else(|| "Mac".into()), 60)
}

pub fn hide_console(_: &mut Command) {}

pub fn open(target: &str) {
    let _ = Command::new("/usr/bin/open").arg(target).spawn();
}

/// Whether an app on this computer opens claude:// links.
pub fn has_claude_app() -> bool {
    NSURL::URLWithString(ns_string!("claude://claude.ai")).is_some_and(|link| NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&link).is_some())
}

/// Takes over the choices made in the Swift versions, which macOS kept for them.
pub fn migrate(settings: &Settings) {
    if settings.was_there {
        return;
    }
    settings.set("version", env!("CARGO_PKG_VERSION"));
    let old = |key: &str| unix::output("/usr/bin/defaults", &["read", "local.pspsps", key]);
    if old("launchedBefore").is_none() {
        return;
    }
    settings.set(settings::SET_UP, true);
    for (from, to) in [
        ("soundWhenNeeded", settings::SOUND_NEEDS), ("soundWhenDone", settings::SOUND_DONE), ("notifications", settings::NOTIFY),
        ("finishedBeforeWorking", settings::FINISHED_FIRST), ("pulse", settings::PULSE), ("catEars", settings::CAT),
        ("soundsForPC", settings::SOUNDS_FOR_OTHERS), ("foundMySound", settings::FOUND_MY_SOUND),
    ] {
        if let Some(value) = old(from) {
            settings.set(to, value == "1");
        }
    }
    for (from, to) in [("needsSound", settings::NEEDS_SOUND), ("doneSoundName", settings::DONE_SOUND)] {
        if let Some(value) = old(from) {
            settings.set(to, value);
        }
    }
}

// Processes

fn process(pid: u32) -> Option<(u32, String, f64)> {
    let size = size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: both calls write at most the given number of bytes into buffers of that size.
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        if libc::proc_pidinfo(pid as i32, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) != size {
            return None;
        }
        let mut name = [0u8; 256];
        let length = libc::proc_name(pid as i32, name.as_mut_ptr().cast(), 255).max(0) as usize;
        Some((info.pbi_ppid, String::from_utf8_lossy(&name[..length]).into_owned(), info.pbi_start_tvsec as f64))
    }
}

pub fn find_place() -> Place {
    Place { app: host_app(), ..unix::claude_process(process) }
}

fn host_app() -> String {
    let env = |key: &str| std::env::var(key).unwrap_or_default();
    if env("CLAUDE_CODE_ENTRYPOINT").contains("desktop") {
        return "com.anthropic.claudefordesktop".into();
    }
    let bundle = env("__CFBundleIdentifier");
    if !bundle.is_empty() {
        return bundle;
    }
    match env("TERM_PROGRAM").as_str() {
        "Apple_Terminal" => "com.apple.Terminal",
        "iTerm.app" => "com.googlecode.iterm2",
        "vscode" => "com.microsoft.VSCode",
        "ghostty" => "com.mitchellh.ghostty",
        "WarpTerminal" => "dev.warp.Warp-Stable",
        _ => "",
    }.into()
}

pub fn is_alive(place: &Place) -> bool {
    // Sessions from the Swift versions have no start time.
    unix::is_running(place.pid) && (place.pid_start == 0.0 || process(place.pid).is_none_or(|p| (p.2 - place.pid_start).abs() < 1.5))
}

/// Finds the tab by the name of its terminal device, which `run` gets.
const TERMINAL_TAB: &str = r#"on run {wantedName}
    tell application id "com.apple.Terminal"
        repeat with w in windows
            try
                repeat with t in tabs of w
                    if tty of t is wantedName then
                        set miniaturized of w to false
                        set selected tab of w to t
                        set index of w to 1
                        return
                    end if
                end repeat
            end try
        end repeat
    end tell
end run"#;
const ITERM_TAB: &str = r#"on run {wantedName}
    tell application id "com.googlecode.iterm2"
        repeat with w in windows
            repeat with t in tabs of w
                repeat with s in sessions of t
                    if tty of s is wantedName then
                        select w
                        select t
                        select s
                        return
                    end if
                end repeat
            end repeat
        end repeat
    end tell
end run"#;

/// The terminal device of the tab in front.
const TERMINAL_FRONT: &str = r#"tell application id "com.apple.Terminal" to get tty of selected tab of front window"#;
const ITERM_FRONT: &str = r#"tell application id "com.googlecode.iterm2" to get tty of current session of current window"#;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64;
}

/// Whether the user used the computer in the last minute.
pub fn is_used() -> bool {
    // SAFETY: 0 is the user's own session, and all ones is any kind of input. It only reads a number.
    unsafe { CGEventSourceSecondsSinceLastEventType(0, !0) < 60.0 }
}

pub fn curl() -> PathBuf {
    "/usr/bin/curl".into()
}

/// The setting that says that this copy of the app may talk to the terminal. A new copy asks the user again,
/// and that must only happen after a click.
fn terminal_key(app: &str) -> Retained<NSString> {
    let made = std::env::current_exe().and_then(std::fs::metadata).and_then(|m| m.modified()).ok();
    let made = made.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs());
    NSString::from_str(&format!("mayAsk {app} {made}"))
}

/// Asking the terminal takes a moment, so many sessions share one answer.
fn front_device(script: &'static str) -> Option<String> {
    type Answer = (std::time::Instant, &'static str, Option<String>);
    thread_local!(static LAST: RefCell<Option<Answer>> = const { RefCell::new(None) });
    LAST.with_borrow_mut(|last| {
        if let Some((_, _, answer)) = last.as_ref().filter(|l| l.1 == script && l.0.elapsed().as_secs_f32() < 1.0) {
            return answer.clone();
        }
        let answer = unix::output("/usr/bin/osascript", &["-e", script]);
        *last = Some((std::time::Instant::now(), script, answer.clone()));
        answer
    })
}

fn device_of(pid: u32) -> Option<String> {
    unix::output("/bin/ps", &["-o", "tty=", "-p", &pid.to_string()]).filter(|t| t.starts_with("tty")).map(|t| format!("/dev/{t}"))
}

/// Whether the session's window is in front, and the user used the computer in the last minute. `others` are the
/// places of the other sessions, because one window can hold several.
pub fn is_in_front(place: &Place, others: &[&Place]) -> bool {
    let front = NSWorkspace::sharedWorkspace().frontmostApplication().and_then(|a| a.bundleIdentifier());
    if place.app.is_empty() || front.is_none_or(|f| f.to_string() != place.app) {
        return false;
    }
    let is_alone = !others.iter().any(|o| o.app == place.app);
    if !is_used() {
        return false;
    }
    let script = match place.app.as_str() {
        "com.apple.Terminal" => TERMINAL_FRONT,
        "com.googlecode.iterm2" => ITERM_FRONT,
        _ => return is_alone,
    };
    if !NSUserDefaults::standardUserDefaults().boolForKey(&terminal_key(&place.app)) {
        return is_alone;
    }
    match (front_device(script), device_of(place.pid)) {
        (Some(front), Some(own)) => front == own,
        _ => is_alone,
    }
}

/// Brings the app forward, and then the right tab in Apple's Terminal and iTerm. macOS asks the user once
/// whether Pspsps may do that; without it, the app still comes forward.
pub fn bring_forward(place: &Place) {
    if place.app.is_empty() {
        return;
    }
    let mut open = Command::new("/usr/bin/open");
    open.args(["-b", &place.app]);
    // An editor that gets a folder it already has open shows that window.
    if place.entry.contains("vscode") && Path::new(&place.folder).is_dir() {
        open.arg(&place.folder);
    }
    let _ = open.spawn();
    let script = match place.app.as_str() {
        "com.apple.Terminal" => TERMINAL_TAB,
        "com.googlecode.iterm2" => ITERM_TAB,
        _ => return,
    };
    let (pid, app) = (place.pid, place.app.clone());
    std::thread::spawn(move || {
        let Some(device) = device_of(pid) else { return };
        let answer = Command::new("/usr/bin/osascript").args(["-e", script, &device]).output();
        if answer.is_ok_and(|a| a.status.success()) {
            NSUserDefaults::standardUserDefaults().setBool_forKey(true, &terminal_key(&app));
        }
    });
}

pub fn continue_in_terminal(place: &Place, id: &str) -> Result<(), String> {
    let file = unix::write_resume_script(place, id)?;
    let app = if place.app == "com.googlecode.iterm2" { &place.app } else { "com.apple.Terminal" };
    Command::new("/usr/bin/open").args(["-b", app]).arg(file).spawn().map(drop).map_err(|e| e.to_string())
}

pub fn reduces_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

// Sounds

thread_local! {
    /// Kept so that a sound is not cut off.
    static PLAYING: RefCell<Option<Retained<NSSound>>> = const { RefCell::new(None) };
}

pub fn has_system_sound(name: &str) -> bool {
    NSSound::soundNamed(&NSString::from_str(name)).is_some()
}

fn start(sound: Option<Retained<NSSound>>) -> bool {
    let Some(sound) = sound else { return false };
    PLAYING.with(|playing| {
        if let Some(old) = playing.replace(Some(sound.clone())) {
            old.stop();
        }
    });
    sound.play()
}

pub fn play(data: Cow<'static, [u8]>) {
    start(NSSound::initWithData(NSSound::alloc(), &NSData::with_bytes(&data)));
}

pub fn play_system_sound(name: &str) -> bool {
    start(NSSound::soundNamed(&NSString::from_str(name)))
}

// Starting at login

fn login_file() -> PathBuf {
    crate::claude::home().join("Library/LaunchAgents/local.pspsps.plist")
}

pub fn starts_at_login() -> bool {
    login_file().exists()
}

pub fn set_starts_at_login(on: bool) -> Result<(), String> {
    let file = login_file();
    if !on {
        return std::fs::remove_file(file).map_err(|e| e.to_string());
    }
    let app = NSBundle::mainBundle().bundlePath().to_string().replace('&', "&amp;").replace('<', "&lt;");
    let text = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n\t<key>Label</key>\n\t<string>local.pspsps</string>\n\t<key>ProgramArguments</key>\n\t<array>\n\
         \t\t<string>/usr/bin/open</string>\n\t\t<string>-g</string>\n\t\t<string>{app}</string>\n\t</array>\n\t<key>RunAtLoad</key>\n\t<true/>\n</dict>\n</plist>\n"
    );
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/"))).and_then(|()| write_whole(&file, text.as_bytes())).map_err(|e| e.to_string())
}

// The menu bar item

struct Shared {
    signals: Signals,
    menu: SharedMenu,
    /// What each row does; a row's tag is its place in this list.
    actions: RefCell<Vec<Action>>,
}

define_class!(
    // SAFETY: NSObject has no conditions for its subclasses, and this one does not implement Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PspspsMenuTarget"]
    #[ivars = Shared]
    struct Target;

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl NSMenuDelegate for Target {
        #[unsafe(method(menuNeedsUpdate:))]
        fn needs_update(&self, menu: &NSMenu) {
            menu.removeAllItems();
            self.ivars().actions.borrow_mut().clear();
            let items = self.ivars().menu.lock().unwrap().clone();
            self.fill(menu, &items);
        }

        #[unsafe(method(menuWillOpen:))]
        fn will_open(&self, _menu: &NSMenu) {
            let _ = self.ivars().signals.send_event(Signal::MenuOpened);
        }

        #[unsafe(method(menuDidClose:))]
        fn did_close(&self, _menu: &NSMenu) {
            let _ = self.ivars().signals.send_event(Signal::MenuClosed);
        }
    }

    impl Target {
        #[unsafe(method(choose:))]
        fn choose(&self, item: &NSMenuItem) {
            if let Some(action) = self.ivars().actions.borrow().get(item.tag() as usize) {
                let _ = self.ivars().signals.send_event(Signal::Chose(action.clone()));
            }
        }

        /// The user opened the app while it was already running.
        #[unsafe(method(reopened:reply:))]
        fn reopened(&self, _event: &AnyObject, _reply: &AnyObject) {
            let _ = self.ivars().signals.send_event(Signal::OpenedAgain);
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker, shared: Shared) -> Retained<Target> {
        let this = Target::alloc(mtm).set_ivars(shared);
        // SAFETY: NSObject's init has this signature.
        unsafe { msg_send![super(this), init] }
    }

    fn fill(&self, menu: &NSMenu, items: &[Item]) {
        let mtm = self.mtm();
        menu.setAutoenablesItems(false);
        let make = |text: &str| {
            // SAFETY: there is no action yet.
            unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(text), None, ns_string!("")) }
        };
        for item in items {
            let row = match item {
                Item::Line => NSMenuItem::separatorItem(mtm),
                Item::Label(text) => {
                    let row = make(text);
                    row.setEnabled(false);
                    row
                }
                Item::More { text, look, rows } => {
                    let (row, sub) = (make(text), NSMenu::new(mtm));
                    self.fill(&sub, &rows.iter().cloned().map(Item::Row).collect::<Vec<_>>());
                    row.setImage(image(look).as_deref());
                    row.setSubmenu(Some(&sub));
                    row
                }
                Item::Row(line @ Row { text, look, checked, action, detail, .. }) => {
                    let has_detail = !detail.is_empty();
                    let row = make(text);
                    // macOS 14.4 and later have a quieter second line for this.
                    if has_detail && row.respondsToSelector(sel!(setSubtitle:)) {
                        row.setSubtitle(Some(&NSString::from_str(&capital(&line.more()))));
                    } else if has_detail {
                        row.setTitle(&NSString::from_str(&format!("{text}: {}", line.more())));
                    }
                    // The keys that every Mac app has.
                    match action {
                        Action::Settings => row.setKeyEquivalent(ns_string!(",")),
                        Action::Quit => row.setKeyEquivalent(ns_string!("q")),
                        _ => {}
                    }
                    let mut actions = self.ivars().actions.borrow_mut();
                    row.setTag(actions.len() as isize);
                    actions.push(action.clone());
                    // SAFETY: `choose:` takes the menu item, and the target outlives the menu.
                    unsafe {
                        row.setTarget(Some(self));
                        row.setAction(Some(sel!(choose:)));
                    }
                    if let Some(image) = look.and_then(|l| image(&l)) {
                        row.setImage(Some(&image));
                    }
                    row.setState(if *checked == Some(true) { NSControlStateValueOn } else { NSControlStateValueOff });
                    row
                }
            };
            menu.addItem(&row);
        }
    }
}

/// A second line starts like a sentence.
fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// An image 16 points wide with two pixels per point.
fn image(look: &Look) -> Option<Retained<NSImage>> {
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&png(&look.draw(32))))?;
    image.setSize(NSSize::new(16.0, 16.0));
    image.setTemplate(false);
    Some(image)
}

fn png(p: &Picture) -> Vec<u8> {
    let mut pixels = tiny_skia::Pixmap::new(p.size as u32, p.size as u32).expect("a small picture");
    for (to, from) in pixels.pixels_mut().iter_mut().zip(p.rgba.chunks(4)) {
        *to = tiny_skia::ColorU8::from_rgba(from[0], from[1], from[2], from[3]).premultiply();
    }
    pixels.encode_png().unwrap_or_default()
}

pub struct Tray {
    item: RefCell<Retained<NSStatusItem>>,
    menu: Retained<NSMenu>,
    target: Retained<Target>,
    mtm: MainThreadMarker,
    signals: Signals,
    look: RefCell<Option<Look>>,
    images: RefCell<Vec<(Look, Retained<NSImage>)>>,
    placing: RefCell<String>,
    ticks_since: Cell<u32>,
}

impl Tray {
    pub fn new(signals: Signals, shared: SharedMenu) -> Result<Tray, String> {
        let mtm = MainThreadMarker::new().ok_or("The menu bar item must be made on the main thread.")?;
        let target = Target::new(mtm, Shared { signals: signals.clone(), menu: shared, actions: RefCell::default() });
        let menu = NSMenu::new(mtm);
        menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
        // "aevt" and "rapp": macOS sends this when an app that is already running is opened again.
        // SAFETY: `reopened:reply:` takes the two descriptors, and the target lives as long as the app.
        unsafe {
            let manager = NSAppleEventManager::sharedAppleEventManager();
            let (class, id) = (u32::from_be_bytes(*b"aevt"), u32::from_be_bytes(*b"rapp"));
            let _: () = msg_send![&manager, setEventHandler: &*target, andSelector: sel!(reopened:reply:), forEventClass: class, andEventID: id];
        }
        let placing = RefCell::default();
        let item = RefCell::new(make_item(mtm, &menu, false, &placing));
        Ok(Tray { item, menu, target, mtm, signals, look: RefCell::default(), images: RefCell::default(), placing, ticks_since: Cell::new(0) })
    }

    pub fn show(&self, look: Look, tip: &str) {
        let Some(button) = self.item.borrow().button(self.mtm) else { return };
        if *self.look.borrow() != Some(look) {
            self.look.replace(Some(look));
            let mut images = self.images.borrow_mut();
            if images.len() > 60 {
                images.clear();
            }
            let known = images.iter().find(|i| i.0 == look).map(|i| i.1.clone());
            let Some(image) = known.or_else(|| image(&look)) else { return };
            button.setImage(Some(&image));
            images.push((look, image));
        }
        button.setToolTip(Some(&NSString::from_str(tip)));
    }

    /// The menu is filled when it opens.
    pub fn menu_changed(&self) {}

    /// Puts a cat that is missing back beside the clock.
    pub fn place_beside_clock(&self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item.borrow());
        self.item.replace(make_item(self.mtm, &self.menu, true, &self.placing));
        self.look.replace(None);
        self.ticks_since.set(0);
    }

    /// Runs twice a second. Leaves a line for check.sh now and then, to help if the cat goes missing.
    pub fn tick(&self, root: &Path) {
        let ticks = self.ticks_since.get() + 1;
        self.ticks_since.set(ticks);
        if ticks != 4 && !ticks.is_multiple_of(60) {
            return;
        }
        let Some(window) = self.item.borrow().button(self.mtm).and_then(|b| b.window()) else { return };
        let shown = window.occlusionState().contains(NSWindowOcclusionState::Visible);
        let text = format!("{}, x {}, macOS says it is {}\n", self.placing.borrow(), window.frame().origin.x as i64, if shown { "visible" } else { "hidden" });
        let _ = std::fs::write(root.join("place.txt"), text);
    }

    pub fn notify(&self, title: &str, body: &str) {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(body));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(title), &content, None);
        UNUserNotificationCenter::currentNotificationCenter().addNotificationRequest_withCompletionHandler(&request, None);
    }

    /// Asks the user for permission the first time.
    pub fn allow_notifications(&self) {
        let signals = self.signals.clone();
        let answer = RcBlock::new(move |allowed: Bool, _: *mut NSError| {
            if !allowed.as_bool() {
                let _ = signals.send_event(Signal::NotificationsDenied);
            }
        });
        UNUserNotificationCenter::currentNotificationCenter().requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &answer);
    }

    /// Pspsps has no Dock icon, so its window only comes to the front when the app asks for it.
    pub fn come_forward(&self) {
        let _ = &self.target;
        #[allow(deprecated)]
        NSApplication::sharedApplication(self.mtm).activateIgnoringOtherApps(true);
    }
}

/// On a MacBook with a notch, macOS hides the icons that are furthest from the clock when space runs out.
/// macOS remembers each icon's distance from the right edge in this setting, so a cat that is missing a
/// place, or is close to the notch, starts beside the clock instead.
fn make_item(mtm: MainThreadMarker, menu: &NSMenu, beside_clock: bool, note: &RefCell<String>) -> Retained<NSStatusItem> {
    let key = ns_string!("NSStatusItem Preferred Position Pspsps");
    let defaults = NSUserDefaults::standardUserDefaults();
    let saved = defaults.objectForKey(key).map(|_| defaults.doubleForKey(key));
    let room = NSScreen::screens(mtm).iter().map(|s| s.auxiliaryTopRightArea().size.width).filter(|w| *w > 0.0).reduce(f64::min);
    let crowded = saved.zip(room).is_some_and(|(saved, room)| saved > room * 0.4);
    let place = if beside_clock || saved.is_none() || crowded { Some(0.0) } else { saved };
    if let Some(place) = place {
        defaults.setDouble_forKey(place, key);
    }
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSSquareStatusItemLength);
    item.setAutosaveName(Some(ns_string!("Pspsps")));
    item.setMenu(Some(menu));
    if let Some(button) = item.button(mtm) {
        button.setAccessibilityLabel(Some(ns_string!("Claude Code status")));
    }
    let say = |n: Option<f64>, none: &str| n.map_or(none.to_owned(), |n| (n as i64).to_string());
    note.replace(format!("saved {}, used {}, room beside notch {}", say(saved, "none"), say(place, "none"), say(room, "no notch")));
    item
}

/// Only one cat at a time. macOS itself starts an app only once, so this is for people who start it by hand.
pub fn is_only_one() -> bool {
    let me = NSRunningApplication::currentApplication();
    let Some(id) = NSBundle::mainBundle().bundleIdentifier() else { return true };
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&id).iter().all(|a| a.processIdentifier() == me.processIdentifier())
}

pub fn wants_to_quit() -> bool {
    false
}

/// What Claude Code's hooks start.
pub fn program() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// Puts the new version in this one's place. It starts as soon as this one has quit.
pub fn install_update(file: &Path, version: &str) -> Result<(), String> {
    let run = |program: &str, args: &[&std::ffi::OsStr]| Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let unpacked = file.with_extension("");
    let _ = std::fs::remove_dir_all(&unpacked);
    if !run("/usr/bin/ditto", &["-x".as_ref(), "-k".as_ref(), file.as_ref(), unpacked.as_ref()]) {
        return Err("The download couldn't be unpacked.".into());
    }
    let new = unpacked.join("Pspsps.app");
    crate::update::try_out(&new.join("Contents/MacOS/Pspsps"), version)?;
    // Everything is copied beside the old app first, so that the change itself is two renames.
    let app = PathBuf::from(NSBundle::mainBundle().bundlePath().to_string());
    let folder = app.parent().unwrap_or(Path::new("/"));
    let (ready, old) = (folder.join(".Pspsps-new.app"), folder.join(".Pspsps-old.app"));
    let clean = || [&ready, &old].map(|p| drop(std::fs::remove_dir_all(p)));
    clean();
    let trouble = || format!("macOS didn't let Pspsps replace itself in {}.", folder.display());
    if !run("/usr/bin/ditto", &[new.as_ref(), ready.as_ref()]) || std::fs::rename(&app, &old).is_err() {
        clean();
        return Err(trouble());
    }
    if std::fs::rename(&ready, &app).is_err() {
        let _ = std::fs::rename(&old, &app);
        clean();
        return Err(trouble());
    }
    clean();
    // The new version may know more events.
    run(&app.join("Contents/MacOS/Pspsps").to_string_lossy(), &["add-hooks".as_ref()]);
    let wait = "while /bin/kill -0 \"$0\" 2>/dev/null; do /bin/sleep 0.2; done; exec /usr/bin/open \"$1\"";
    Command::new("/bin/sh").args(["-c", wait, &std::process::id().to_string()]).arg(&app).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
        .map(drop).map_err(|_| "The new version is in place. Quit Pspsps and open it again to use it.".into())
}

/// macOS runs a downloaded app from a hidden place until the user moves it. Claude Code needs one that stays.
pub fn is_in_place() -> bool {
    let path = NSBundle::mainBundle().bundlePath().to_string();
    let own = crate::claude::home().join("Applications").display().to_string();
    path.ends_with(".app") && (path.starts_with("/Applications/") || path.starts_with(&(own + "/")))
}

pub fn remove_itself() -> Result<(), String> {
    crate::claude::update_hooks(None, None)?;
    let _ = std::fs::remove_file(login_file());
    let _ = std::fs::remove_dir_all(crate::app::root());
    // The app can't delete itself, so show it to the user.
    let _ = Command::new("/usr/bin/open").args(["-R", &NSBundle::mainBundle().bundlePath().to_string()]).spawn();
    Ok(())
}

