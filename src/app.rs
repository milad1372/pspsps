//! The running app: the cat, its window and what happens when.
use crate::cat::Look;
use crate::claude;
use crate::core::{Session, Status, Store};
use crate::link::{Link, code};
use crate::access;
use crate::page::{BOXES, HEIGHT, Page, Painter, Press, Stage, WIDTH};
use crate::panel::{Move, Panel};
use crate::phone;
use crate::platform::{self, SharedMenu, Signal, Tray};
use crate::settings::*;
use crate::sounds;
use crate::update::{self, Found, Trouble};
use crate::watch::{Action, Updates, Watch, Way};
use crate::{Version, version_text};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Theme, Window, WindowId, WindowLevel};

/// Where everything is kept. The variable is for testing.
pub fn root() -> PathBuf {
    std::env::var_os("PSPSPS_HOME").filter(|h| !h.is_empty()).map_or_else(platform::data_folder, PathBuf::from)
}

struct Open {
    page: Page,
    /// The settings, which then cover the page.
    panel: Option<Panel>,
    reader: accesskit_winit::Adapter,
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    /// Loads the fonts, so it only lives while the window is open.
    painter: Painter,
    mouse: (f32, f32),
    pressed: Option<usize>,
    keys: ModifiersState,
    copied_until: Option<Instant>,
}

pub struct App {
    store: Arc<Store>,
    settings: Arc<Settings>,
    link: Arc<Link>,
    watch: Watch,
    menu: SharedMenu,
    /// The sessions in the menu as it is now, and those in the menu that the user opened.
    listed: Vec<Session>,
    looking_at: Option<Vec<Session>>,
    /// The last list that the user saw. Some systems close the menu before they say what was chosen.
    last_seen: Vec<Session>,
    /// When to count the list as seen, on a desktop that doesn't say when its menu closes.
    seen_at: Option<Instant>,
    tells_closing: bool,
    signals: platform::Signals,
    tray: Option<Tray>,
    open: Option<Open>,
    /// The page was reached from the settings, so it leads back there.
    from_settings: bool,
    /// How high the settings may be on this screen.
    room: f32,
    /// The sounds that the user has uploaded for the phone, as far as we know.
    uploaded: phone::Uploaded,
    /// The keys that are being tried.
    trying: Option<phone::Keys>,
    newer: Newer,
    ticks: u64,
    next_tick: Instant,
    pulse: Option<Instant>,
    welcome: bool,
    /// Another version ran here before.
    updated: bool,
    trouble: Option<String>,
}

/// A newer version: which one GitHub has, and what is being done about it.
#[derive(Default)]
struct Newer {
    found: Option<Found>,
    is_looking: bool,
    is_installing: bool,
    /// Not before this, after GitHub didn't answer.
    not_before: Option<Instant>,
    /// Installed without asking, and that failed: from now on the user decides.
    tried: Option<Version>,
}

const DAY: f64 = 86400.0;
const SETTINGS: &str = "Pspsps settings";
const TICK: Duration = Duration::from_millis(500);
const PULSE: Duration = Duration::from_secs(2);

/// Runs the app until the user quits. Returns what went wrong, if it couldn't start.
pub fn run(welcome: bool) -> Result<(), String> {
    let root = root();
    let store = Arc::new(Store::open(&root).map_err(|e| format!("Pspsps can't save its files in {}. {e}", root.display()))?);
    let settings = Arc::new(Settings::open(&root));
    platform::migrate(&settings);
    let is_new = !settings.flag(SET_UP) && !settings.was_there;
    let link = Link::new(store.clone(), settings.clone(), platform::computer_name());
    store.tidy(platform::is_alive);
    let events = event_loop()?;
    let watch = Watch::new(store.clone(), settings.clone(), link.clone());
    let is_connected = claude::is_connected(&platform::program());
    if is_connected && !settings.flag(SET_UP) {
        // install.sh made the connection, and leaves the rest of a new Mac to the app.
        if cfg!(target_os = "macos") && is_new {
            let _ = platform::set_starts_at_login(true);
        }
        settings.set(SET_UP, true);
    }
    let updated = settings.was_there && settings.text(LAST_VERSION) != env!("CARGO_PKG_VERSION");
    settings.set(LAST_VERSION, env!("CARGO_PKG_VERSION"));
    let mut app = App {
        store, settings, link, watch, menu: SharedMenu::default(), listed: vec![], looking_at: None, last_seen: vec![], seen_at: None, tells_closing: false, signals: events.create_proxy(), tray: None, open: None, from_settings: false, room: HEIGHT, uploaded: [false; 2], trying: None, newer: Newer::default(),
        ticks: 0, next_tick: Instant::now(), pulse: None, updated, welcome, trouble: None,
    };
    app.watch.needs_set_up = !is_connected;
    app.watch.updates = update::is_possible().then(Updates::default);
    app.use_own_recording();
    app.refresh_menu();
    events.run_app(&mut app).map_err(|e| e.to_string())?;
    app.link.stop();
    app.trouble.map_or(Ok(()), Err)
}

fn event_loop() -> Result<EventLoop<Signal>, String> {
    let mut builder = EventLoop::<Signal>::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder.with_activation_policy(ActivationPolicy::Accessory).with_default_menu(false).with_activate_ignoring_other_apps(false);
    }
    builder.build().map_err(|e| format!("Pspsps couldn't reach the screen. {e}"))
}

impl App {
    /// The user's own recording becomes the "needs me" sound the first time it is there.
    fn use_own_recording(&self) {
        if !self.settings.flag(FOUND_MY_SOUND) && sounds::names(&self.store.root).iter().any(|n| n == "My pspsps") {
            self.settings.set(FOUND_MY_SOUND, true);
            self.settings.set(NEEDS_SOUND, "My pspsps");
        }
    }

    fn refresh_menu(&mut self) {
        let (items, listed) = self.watch.menu();
        self.listed = listed;
        let mut menu = self.menu.lock().unwrap();
        if *menu != items {
            *menu = items;
            drop(menu);
            if let Some(tray) = &self.tray {
                tray.menu_changed();
            }
        }
    }

    fn draw_cat(&mut self) {
        let cat = self.settings.flag(CAT);
        let pulses = self.watch.status == Status::Working && self.settings.flag(crate::settings::PULSE) && !platform::reduces_motion();
        if !pulses {
            self.pulse = None;
        } else if self.pulse.is_none() {
            self.pulse = Some(Instant::now());
        }
        let look = match self.pulse {
            Some(start) => {
                let steps = platform::PULSE_STEPS;
                let step = (start.elapsed().as_secs_f32() / PULSE.as_secs_f32() * steps as f32) as u32 % steps;
                Look::pulsing(cat, step as f32 / steps as f32)
            }
            None => Look::still(self.watch.status, cat),
        };
        if let Some(tray) = &self.tray {
            tray.show(look, &self.watch.summary());
        }
    }

    fn tick(&mut self, events: &ActiveEventLoop) {
        self.ticks += 1;
        if platform::wants_to_quit() {
            events.exit();
            return;
        }
        if self.ticks.is_multiple_of(10) {
            self.store.tidy(platform::is_alive);
        }
        if self.ticks % 20 == 1 {
            self.link.update();
        }
        if self.ticks == 20 {
            update::tidy();
        }
        if self.ticks.is_multiple_of(60) {
            self.look_for_update(false);
            self.watch.needs_set_up = !claude::is_connected(&platform::program());
        }
        if self.seen_at.is_some_and(|t| Instant::now() >= t) {
            self.seen_at = None;
            self.looked();
        }
        self.look();
        if let Some(tray) = &self.tray {
            tray.tick(&self.store.root);
        }
        self.tick_page();
    }

    /// The user has looked at the list, so green turns grey.
    fn looked(&mut self) {
        if let Some(shown) = self.looking_at.take() {
            self.watch.looked_at(&shown);
            self.last_seen = shown;
            self.look();
        }
    }

    fn look(&mut self) {
        let alerts = self.watch.look(false, self.ticks.is_multiple_of(10));
        for alert in alerts {
            if let Some(sound) = &alert.sound {
                sounds::play(&self.store.root, sound);
            }
            if let Some(tray) = self.tray.as_ref().filter(|_| alert.notify) {
                tray.notify(&alert.title, &alert.body);
            }
        }
        self.call_phone();
        self.refresh_menu();
        self.draw_cat();
    }

    // Newer versions

    /// Asks GitHub in the background: once a day, or because the user wants to know now.
    fn look_for_update(&mut self, is_asked: bool) {
        let (last, now) = (self.settings.number(LAST_LOOK), crate::core::now());
        let is_time = !(0.0..DAY).contains(&(now - last)) || (self.watch.newer_elsewhere().is_some() && self.newer.found.is_none() && now - last > 3600.0);
        let may = self.settings.flag(LOOK_FOR_UPDATES) && is_time && self.newer.not_before.is_none_or(|t| Instant::now() > t);
        if self.watch.updates.is_none() || self.newer.is_looking || self.newer.is_installing || !(is_asked || may) {
            return;
        }
        self.newer.is_looking = true;
        self.tell_updates("looking…", false);
        let signals = self.signals.clone();
        std::thread::spawn(move || drop(signals.send_event(Signal::Looked(update::look()))));
    }

    fn looked_for_update(&mut self, answer: Result<Option<Found>, Trouble>) {
        self.newer.is_looking = false;
        match answer {
            Ok(found) => {
                self.settings.set(LAST_LOOK, crate::core::now());
                self.newer.not_before = None;
                self.newer.found = found;
                let note = self.newer.found.as_ref().map_or("up to date".into(), |f| format!("{} is out", version_text(f.version)));
                self.tell_updates(&note, false);
            }
            Err(trouble) => {
                self.newer.not_before = Some(Instant::now() + Duration::from_secs(3600));
                self.tell_updates(if trouble == Trouble::NoAnswer { "GitHub didn't answer" } else { "couldn't look for updates" }, true);
            }
        }
        // Not while the user is doing something in our window, and only once.
        let version = self.newer.found.as_ref().map(|f| f.version);
        if version.is_some() && version != self.newer.tried && self.open.is_none() && self.settings.flag(LOOK_FOR_UPDATES) && self.settings.flag(INSTALL_UPDATES) {
            self.newer.tried = version;
            self.install_update();
        }
    }

    fn install_update(&mut self) {
        let Some(found) = self.newer.found.clone().filter(|_| !self.newer.is_installing) else { return };
        self.newer.is_installing = true;
        let signals = self.signals.clone();
        std::thread::spawn(move || drop(signals.send_event(Signal::Installed(update::install(&found)))));
    }

    fn installed_update(&mut self, answer: Result<(), Trouble>, events: &ActiveEventLoop) {
        match answer {
            // On other systems the new version asks this one to quit, once it is in place.
            Ok(()) if cfg!(target_os = "macos") => events.exit(),
            Ok(()) => {}
            Err(trouble) => {
                self.newer.is_installing = false;
                self.tell_updates("the update failed", true);
                // Only a user who waits for it wants to hear about it now.
                if self.open.as_ref().is_some_and(|o| o.panel.is_none() && o.page.stage == Stage::Installing) {
                    let by_hand = format!("\n\nYou can also download the new version at {}.", update::SITE.trim_start_matches("https://"));
                    self.show_problem(events, trouble.text() + if trouble == Trouble::NotGenuine { "" } else { &by_hand });
                }
            }
        }
    }

    fn tell_updates(&mut self, note: &str, is_wrong: bool) {
        let newer = self.newer.found.as_ref().map(|f| version_text(f.version));
        if let Some(updates) = &mut self.watch.updates {
            *updates = Updates { newer, note: note.into(), is_wrong };
        }
        self.refresh_menu();
        self.update_panel();
    }

    fn call_phone(&mut self) {
        let Some((message, keys)) = self.watch.phone(platform::is_used()).zip(self.watch.phone_keys()) else { return };
        let (signals, there) = (self.signals.clone(), self.uploaded);
        std::thread::spawn(move || drop(signals.send_event(Signal::PhoneCalled(phone::send(&keys, &message, there)))));
    }

    fn phone_connected(&mut self, answer: Result<phone::Uploaded, phone::Trouble>) {
        let keys = self.trying.take();
        // If the window was closed meanwhile, the user changed their mind.
        let Some(open) = self.open.as_mut().filter(|o| o.panel.is_none() && o.page.stage == Stage::PhoneCalling) else { return };
        match answer {
            Ok(uploaded) => {
                if let Some(keys) = keys {
                    self.settings.set(PHONE_USER, keys.user);
                    self.settings.set(PHONE_APP, keys.app);
                    self.settings.set(PHONE_PROBLEM, "");
                    self.settings.set(PHONE, true);
                }
                self.uploaded = uploaded;
                let heard = match uploaded {
                    [true, true] => "It should have said pspsps just now.",
                    [true, false] => "It should have said pspsps just now. Pushover has no sound called purr yet: until you upload it, \"done\" has the usual sound.",
                    [false, true] => "It should have a message now, with the usual sound: Pushover has no sound called pspsps yet. It is used as soon as you upload it.",
                    [false, false] => "It should have a message now, with the usual sound: Pushover has no sounds called pspsps and purr yet. They are used as soon as you upload them.",
                };
                let text = format!("{heard}\n\nFrom now on, your phone calls you when you have been away from your computers for a minute.");
                open.page = Page { text, ..Page::new(Stage::PhoneReady) };
            }
            Err(trouble) => {
                open.page.text = match trouble {
                    phone::Trouble::Refused(why) => why,
                    phone::Trouble::NoAnswer => "Pushover didn't answer. Check the internet connection, then try again.".into(),
                };
                (open.page.stage, open.page.is_wrong) = (Stage::PhoneKeys, true);
            }
        }
        self.page_changed();
    }

    fn phone_called(&mut self, answer: Result<phone::Uploaded, phone::Trouble>) {
        match answer {
            Ok(uploaded) => self.uploaded = uploaded,
            // Asking again and again with keys that don't work would get this computer blocked.
            Err(phone::Trouble::Refused(why)) => {
                self.settings.set(PHONE_PROBLEM, why);
                self.update_panel();
            }
            Err(phone::Trouble::NoAnswer) => {}
        }
    }

    fn choose(&mut self, action: Action, events: &ActiveEventLoop) {
        match action {
            Action::Open(key) => {
                let shown: Vec<Session> = self.looking_at.iter().flatten().chain(&self.listed).chain(&self.last_seen).cloned().collect();
                match self.watch.open(&key, &shown) {
                    Some(Way::Show(place)) => platform::bring_forward(&place),
                    Some(Way::Resume(place, id)) => {
                        if let Err(e) = platform::resume(&place, &id) {
                            self.show_problem(events, e);
                        }
                    }
                    Some(Way::Link(id)) => platform::open_remote(&id),
                    Some(Way::Elsewhere(name, is_closed)) => self.show(events, Page { text: name, ..Page::new(if is_closed { Stage::ClosedElsewhere } else { Stage::Elsewhere }) }),
                    None => {}
                }
            }
            Action::Flip(key) => {
                let on = !self.settings.flag(key);
                self.settings.set(key, on);
                match key {
                    PHONE => self.settings.set(PHONE_PROBLEM, ""),
                    QUIET_HOURS => self.settings.set(QUIET_OFF, 0),
                    SHARE_QUESTIONS => self.link.hurry(),
                    _ => {}
                }
                if let Some(tray) = self.tray.as_ref().filter(|_| key == NOTIFY && on) {
                    tray.allow_notifications();
                }
            }
            Action::Sound(on, key, choice) => {
                self.settings.set(on, choice.is_some());
                if let Some(name) = choice {
                    sounds::play(&self.store.root, &name);
                    self.settings.set(key, name);
                }
            }
            Action::Mute => self.watch.mute(),
            Action::SoundFolder => {
                let folder = sounds::folder(&self.store.root);
                let _ = std::fs::create_dir_all(&folder);
                platform::open(&folder.to_string_lossy());
            }
            Action::StartAtLogin => {
                if let Err(e) = platform::set_starts_at_login(!platform::starts_at_login()) {
                    self.show_problem(events, format!("The login setting couldn't be changed. {e}"));
                }
            }
            Action::Set(key, on) => self.settings.set(key, on),
            Action::Hour(key, hour) => self.settings.set(key, hour),
            Action::Except(project) => self.settings.flip_name(QUIET_EXCEPT, &project),
            Action::EndQuiet => self.watch.end_quiet(),
            Action::Settings => self.show_settings(events),
            Action::SetUpPhone => self.show_from_settings(events, Page::new(Stage::PhoneSteps)),
            Action::Connect => self.show_from_settings(events, Page::new(Stage::Connecting)),
            Action::AskDisconnect(name) => self.show_from_settings(events, Page { text: name, ..Page::new(Stage::Disconnecting) }),
            Action::LookForUpdate => self.look_for_update(true),
            Action::Update => {
                if let Some(found) = &self.newer.found {
                    let stage = if self.newer.is_installing { Stage::Installing } else { Stage::Updating };
                    self.show(events, Page { text: version_text(found.version), ..Page::new(stage) });
                }
            }
            Action::SetUp => self.offer_set_up(events),
            Action::Remove => self.show_from_settings(events, Page::new(Stage::Removing)),
            Action::Quit => events.exit(),
        }
        self.look();
        self.update_panel();
    }

    fn offer_set_up(&mut self, events: &ActiveEventLoop) {
        self.show(events, Page::new(if platform::is_in_place() { Stage::SetUp } else { Stage::MoveFirst }));
    }

    fn set_up(&mut self, events: &ActiveEventLoop) {
        if let Err(e) = claude::update_hooks(Some(&platform::program().to_string_lossy()), claude::version()) {
            return self.show_problem(events, e);
        }
        // The login setting holds the app's place, which may be new.
        if !self.settings.flag(SET_UP) || platform::starts_at_login() {
            let _ = platform::set_starts_at_login(true);
        }
        self.settings.set(SET_UP, true);
        self.settings.set(NOT_NOW, false);
        self.watch.needs_set_up = false;
        if self.link.devices.names().is_empty() { self.show(events, Page::new(Stage::Welcome)) } else { self.close() }
        self.look();
    }

    // The window

    fn show_settings(&mut self, events: &ActiveEventLoop) {
        // The page below is only there to be covered. Showing it also ends a code that was on show.
        self.show_page(events, Page::new(Stage::Connecting), true);
    }
    fn show_from_settings(&mut self, events: &ActiveEventLoop, page: Page) {
        self.show(events, page);
        self.from_settings = true;
    }
    fn show(&mut self, events: &ActiveEventLoop, page: Page) {
        self.show_page(events, page, false);
    }

    fn show_page(&mut self, events: &ActiveEventLoop, page: Page, is_settings: bool) {
        let is_new = self.open.is_none();
        if is_new || is_settings {
            self.from_settings = false;
        }
        let panel = is_settings.then(|| Panel::new(self.watch.sections()));
        self.room = room(events);
        let height = panel.as_ref().map_or(HEIGHT, |p| p.height().min(self.room));
        if let Some(open) = &mut self.open {
            open.panel = panel;
            let old = std::mem::replace(&mut open.page, page);
            if matches!(old.stage, Stage::Showing | Stage::Ended | Stage::CantListen) && !matches!(open.page.stage, Stage::Showing) {
                self.link.stop_showing();
            }
        } else {
            match self.make_window(events, page, panel, height) {
                Ok(open) => self.open = Some(open),
                Err(e) => return eprintln!("Pspsps couldn't open its window. {e}"),
            }
        }
        if let Some(tray) = &self.tray {
            tray.come_forward();
        }
        if let Some(open) = &mut self.open {
            if let Some(panel) = &mut open.panel {
                panel.set_shown(height);
            }
            // A dialog waits for an answer. The settings are a window like any other.
            open.window.set_window_level(if is_settings { WindowLevel::Normal } else { WindowLevel::AlwaysOnTop });
            if !is_new {
                let _ = open.window.request_inner_size(LogicalSize::new(f64::from(WIDTH), f64::from(height)));
            }
            open.pressed = None;
            open.window.focus_window();
        }
        self.page_changed();
    }

    /// Shows in the settings what changed there or elsewhere.
    fn update_panel(&mut self) {
        let Some((open, most)) = self.open.as_mut().map(|o| (o, self.room)) else { return };
        let Some(panel) = &mut open.panel else { return };
        let before = panel.height();
        if !panel.update(self.watch.sections()) {
            return;
        }
        // A setting may bring others with it.
        if panel.height() != before {
            let height = panel.height().min(most);
            panel.set_shown(height);
            let _ = open.window.request_inner_size(LogicalSize::new(f64::from(WIDTH), f64::from(height)));
        }
        self.page_changed();
    }

    fn make_window(&self, events: &ActiveEventLoop, page: Page, panel: Option<Panel>, height: f32) -> Result<Open, String> {
        let size = LogicalSize::new(f64::from(WIDTH), f64::from(height));
        // Pspsps has no icon in the Dock or taskbar to bring the window back with, so keep it in front.
        let mut look = Window::default_attributes().with_title(if panel.is_some() { SETTINGS.into() } else { page.spoken() }).with_inner_size(size).with_resizable(false).with_visible(false).with_window_level(WindowLevel::AlwaysOnTop);
        if let Some(screen) = events.primary_monitor().or_else(|| events.available_monitors().next()) {
            let (scale, whole, at) = (screen.scale_factor(), screen.size(), screen.position());
            let own = size.to_physical::<i32>(scale);
            look = look.with_position(winit::dpi::PhysicalPosition::new(at.x + (whole.width as i32 - own.width) / 2, at.y + (whole.height as i32 - own.height) / 3));
        }
        #[cfg(target_os = "linux")]
        {
            use winit::platform::wayland::WindowAttributesExtWayland;
            look = WindowAttributesExtWayland::with_name(look, "pspsps", "pspsps");
        }
        if let Ok(icon) = tiny_skia::Pixmap::decode_png(include_bytes!("../assets/icon-256.png")) {
            let pixels = icon.pixels().iter().map(|p| p.demultiply()).flat_map(|p| [p.red(), p.green(), p.blue(), p.alpha()]).collect();
            let icon = winit::window::Icon::from_rgba(pixels, icon.width(), icon.height()).ok();
            #[cfg(windows)]
            {
                use winit::platform::windows::WindowAttributesExtWindows;
                look = look.with_taskbar_icon(icon.clone());
            }
            look = look.with_window_icon(icon);
        }
        let window = Rc::new(events.create_window(look).map_err(|e| e.to_string())?);
        let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let surface = softbuffer::Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
        // Before the window shows, as the screen readers' systems want it.
        let reader = accesskit_winit::Adapter::with_event_loop_proxy(events, &window, self.signals.clone());
        window.set_visible(true);
        Ok(Open { page, panel, reader, window, surface, painter: Painter::default(), mouse: (-1.0, -1.0), pressed: None, keys: ModifiersState::empty(), copied_until: None })
    }

    fn page_changed(&mut self) {
        let Some(open) = &mut self.open else { return };
        let (x, y) = open.mouse;
        let is_over = match &open.panel {
            Some(panel) => panel.is_over_control(x, y),
            None => {
                open.page.hover = open.page.button_at(x, y);
                open.page.hover.is_some()
            }
        };
        let is_text = open.panel.is_none() && open.page.field_at(x, y).is_some();
        open.window.set_cursor(if is_over { CursorIcon::Pointer } else if is_text { CursorIcon::Text } else { CursorIcon::Default });
        let title = if open.panel.is_some() { SETTINGS.into() } else { open.page.spoken() };
        open.window.set_title(&title);
        open.window.request_redraw();
        self.tell_reader();
    }

    fn tell_reader(&mut self) {
        let Some(open) = &mut self.open else { return };
        let (page, panel) = (&open.page, &open.panel);
        let scale = f64::from(open.window.inner_size().width) / f64::from(WIDTH);
        open.reader.update_if_active(|| match panel {
            Some(panel) => access::tree(SETTINGS, panel.spoken(), panel.spoken_focus(), scale),
            None => access::tree(&page.title(), page.spoken_parts(), page.spoken_focus(), scale),
        });
    }

    /// A screen reader wants to know what is there, or presses something for its user.
    fn reader(&mut self, event: accesskit_winit::WindowEvent, events: &ActiveEventLoop) {
        use accesskit::{Action as Ask, ActionData};
        let accesskit_winit::WindowEvent::ActionRequested(ask) = event else { return self.tell_reader() };
        let Some(open) = &mut self.open else { return };
        let id = ask.target_node.0;
        if let Some(panel) = &mut open.panel {
            if ask.action == Ask::Click {
                let action = panel.press_spoken(id);
                self.page_changed();
                if let Some(action) = action {
                    self.choose(action, events);
                }
            }
            return;
        }
        match (ask.action, ask.data) {
            (Ask::SetValue, Some(ActionData::Value(text))) if (BOXES..=BOXES + 2).contains(&id) => {
                if id > BOXES {
                    open.page.choose_field((id - BOXES - 1) as usize);
                }
                let is_full = open.page.paste(&text);
                self.page_changed();
                if is_full {
                    self.press(Press::Connect, events);
                }
            }
            (Ask::Click, _) => {
                if let Some(button) = open.page.buttons().get(id as usize).filter(|b| b.is_enabled) {
                    self.press(button.press, events);
                }
            }
            _ => {}
        }
    }

    fn show_problem(&mut self, events: &ActiveEventLoop, text: String) {
        self.show(events, Page { text, ..Page::new(Stage::Problem) });
    }

    fn close(&mut self) {
        if let Some(open) = self.open.take()
            && open.panel.is_none() && matches!(open.page.stage, Stage::Showing | Stage::Ended | Stage::CantListen | Stage::Connected) {
                self.link.stop_showing();
            }
    }

    fn tick_page(&mut self) {
        self.update_panel();
        let Some(open) = self.open.as_mut().filter(|o| o.panel.is_none()) else { return };
        let before = (open.page.stage, open.page.seconds_left, open.page.just_copied);
        if matches!(open.page.stage, Stage::Showing | Stage::Ended) {
            if let Some(name) = self.link.pairing.new_device() {
                open.page = Page { text: name, ..Page::new(Stage::Connected) };
            } else {
                open.page.seconds_left = self.link.pairing.seconds_left();
                open.page.just_copied = open.copied_until.is_some_and(|t| Instant::now() < t);
                if open.page.seconds_left == 0 {
                    open.page.stage = Stage::Ended;
                }
            }
        }
        if before != (open.page.stage, open.page.seconds_left, open.page.just_copied) {
            self.page_changed();
        }
    }

    fn press(&mut self, press: Press, events: &ActiveEventLoop) {
        match press {
            Press::Cancel if self.from_settings => self.show_settings(events),
            Press::Cancel => self.close(),
            Press::OpenPushover => {
                platform::open("https://pushover.net/");
                match phone::write_files(&self.store.root) {
                    Ok(folder) => platform::open(&folder.to_string_lossy()),
                    Err(e) => self.show_problem(events, format!("The sounds couldn't be saved. {e}")),
                }
            }
            Press::PhoneKeys => self.show(events, Page::new(Stage::PhoneKeys)),
            Press::PhoneConnect => {
                let Some(open) = self.open.as_mut().filter(|o| o.page.stage == Stage::PhoneKeys) else { return };
                let Some(keys) = phone::Keys::new(&open.page.keys[0], &open.page.keys[1]) else { return };
                (open.page.stage, open.page.is_wrong) = (Stage::PhoneCalling, false);
                self.trying = Some(keys.clone());
                let signals = self.signals.clone();
                std::thread::spawn(move || drop(signals.send_event(Signal::PhoneConnected(phone::connect(&keys)))));
                self.page_changed();
            }
            Press::Disconnect => {
                if let Some(name) = self.open.as_ref().map(|o| o.page.text.clone()) {
                    self.link.disconnect(&name);
                }
                self.show_settings(events);
            }
            Press::ShowCode | Press::NewCode => {
                let Some(address) = platform::tailscale_address() else { return self.show(events, Page::new(Stage::NoTailscale)) };
                let page = match self.link.show_code(address) {
                    Some(code) => Page { code, seconds_left: self.link.pairing.seconds_left(), ..Page::new(Stage::Showing) },
                    None => Page::new(Stage::CantListen),
                };
                self.show(events, page);
            }
            Press::EnterCode => {
                let stage = if platform::tailscale_address().is_some() { Stage::Entering } else { Stage::NoTailscale };
                self.show(events, Page::new(stage));
            }
            Press::Copy => {
                if let Some(open) = &mut self.open
                    && clipboard().and_then(|mut c| c.set_text(code::grouped(&open.page.code)).ok().map(|()| keep(c))).is_some() {
                        (open.copied_until, open.page.just_copied) = (Some(Instant::now() + Duration::from_secs(2)), true);
                        self.page_changed();
                    }
            }
            Press::Connect => {
                let Some(open) = self.open.as_mut().filter(|o| o.page.stage == Stage::Entering && o.page.code.len() == 10) else { return };
                (open.page.stage, open.page.is_wrong) = (Stage::Calling, false);
                // The call runs beside the window, so the app never waits for it.
                let (link, signals, code) = (self.link.clone(), self.signals.clone(), open.page.code.clone());
                std::thread::spawn(move || drop(signals.send_event(Signal::Joined(link.join(&code)))));
                self.page_changed();
            }
            Press::GetTailscale => {
                platform::open("https://tailscale.com/download");
                self.close();
            }
            Press::SetUp => self.set_up(events),
            Press::NotNow => {
                self.settings.set(NOT_NOW, true);
                self.close();
            }
            Press::WhatsNew => {
                if let Some(found) = &self.newer.found {
                    platform::open(&update::page(found.version));
                }
            }
            Press::Update => {
                self.install_update();
                if let Some(open) = &mut self.open {
                    open.page = Page { text: open.page.text.clone(), ..Page::new(Stage::Installing) };
                }
                self.page_changed();
            }
            Press::Remove => match platform::remove_itself() {
                Ok(()) => events.exit(),
                Err(e) => self.show_problem(events, e),
            },
        }
    }

    fn joined(&mut self, answer: Result<String, String>) {
        if answer.is_ok() {
            self.use_own_recording();
        }
        // If the window was closed meanwhile, the menu shows the new computer.
        let Some(open) = self.open.as_mut().filter(|o| o.page.stage == Stage::Calling) else { return };
        match answer {
            Ok(name) => open.page = Page { text: name, ..Page::new(Stage::Connected) },
            Err(why) => (open.page.stage, open.page.is_wrong, open.page.text) = (Stage::Entering, true, why),
        }
        self.page_changed();
    }

    fn key(&mut self, key: &Key, text: Option<&str>, events: &ActiveEventLoop) {
        let Some(open) = &mut self.open else { return };
        let command = if cfg!(target_os = "macos") { open.keys.super_key() } else { open.keys.control_key() };
        if let Some(panel) = &mut open.panel {
            let wanted = match key {
                Key::Named(NamedKey::Escape) => {
                    if !panel.close_list() {
                        return self.close();
                    }
                    None
                }
                Key::Character(c) if command && c.eq_ignore_ascii_case("w") => return self.close(),
                Key::Named(NamedKey::Tab) => Some(if open.keys.shift_key() { Move::Back } else { Move::Next }),
                Key::Named(NamedKey::ArrowUp) => Some(Move::Up),
                Key::Named(NamedKey::ArrowDown) => Some(Move::Down),
                Key::Named(NamedKey::ArrowLeft) => Some(Move::Left),
                Key::Named(NamedKey::ArrowRight) => Some(Move::Right),
                Key::Named(NamedKey::Enter | NamedKey::Space) => Some(Move::Press),
                _ => return,
            };
            let action = wanted.and_then(|w| panel.key(w));
            self.page_changed();
            if let Some(action) = action {
                self.choose(action, events);
            }
            return;
        }
        let page = &mut open.page;
        let is_full = match key {
            Key::Named(NamedKey::Escape) => return self.press(Press::Cancel, events),
            Key::Named(NamedKey::Enter | NamedKey::Space) => {
                let buttons = page.buttons();
                let main = if page.stage == Stage::Entering || page.stage == Stage::PhoneKeys { buttons.len().checked_sub(1) } else { page.default_button() };
                let chosen = page.focus.or(main).and_then(|f| buttons.get(f)).filter(|b| b.is_enabled);
                let is_enter = matches!(key, Key::Named(NamedKey::Enter));
                if let Some(press) = chosen.filter(|_| is_enter || page.focus.is_some()).map(|b| b.press) {
                    self.press(press, events);
                }
                return;
            }
            Key::Named(NamedKey::Tab) => {
                page.next_focus(open.keys.shift_key());
                false
            }
            Key::Named(NamedKey::Backspace) => {
                page.delete();
                false
            }
            Key::Named(NamedKey::Insert) if open.keys.shift_key() => clipboard().and_then(|mut c| c.get_text().ok()).is_some_and(|t| page.paste(&t)),
            Key::Character(c) if command => match c.to_lowercase().as_str() {
                "v" => clipboard().and_then(|mut c| c.get_text().ok()).is_some_and(|t| page.paste(&t)),
                "w" => return self.close(),
                _ => return,
            },
            _ => text.is_some_and(|t| page.type_text(t)),
        };
        self.page_changed();
        if is_full {
            self.press(Press::Connect, events); // no need to press the button
        }
    }

    fn redraw(&mut self) {
        let Some(open) = &mut self.open else { return };
        let size = open.window.inner_size();
        let (Some(wide), Some(high)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        let is_dark = open.window.theme() == Some(Theme::Dark);
        let scale = size.width as f32 / WIDTH;
        let picture = match &open.panel {
            Some(panel) => panel.draw(&mut open.painter, (size.width, size.height), scale, is_dark),
            None => open.painter.draw(&open.page, scale, is_dark),
        };
        if open.surface.resize(wide, high).is_err() {
            return;
        }
        let Ok(mut buffer) = open.surface.buffer_mut() else { return };
        let (pixels, own_wide, own_high) = (picture.pixels(), picture.width() as usize, picture.height() as usize);
        for (i, out) in buffer.iter_mut().enumerate() {
            let (x, y) = (i % size.width as usize, i / size.width as usize);
            // A system that rounds the size differently gets the edge's colour there.
            let p = pixels[y.min(own_high - 1) * own_wide + x.min(own_wide - 1)];
            *out = u32::from(p.red()) << 16 | u32::from(p.green()) << 8 | u32::from(p.blue());
        }
        let _ = buffer.present();
    }
}

/// How high a window may be on this screen, with room for its title and for the system's own bars.
fn room(events: &ActiveEventLoop) -> f32 {
    let screen = events.primary_monitor().or_else(|| events.available_monitors().next());
    screen.map_or(1000.0, |s| s.size().height as f32 / s.scale_factor() as f32 * 0.82).max(HEIGHT)
}

fn clipboard() -> Option<arboard::Clipboard> {
    arboard::Clipboard::new().ok()
}

/// On Linux, the copied text is only there while the program that copied it still holds the clipboard.
fn keep(clipboard: arboard::Clipboard) {
    thread_local!(static HELD: std::cell::RefCell<Option<arboard::Clipboard>> = const { std::cell::RefCell::new(None) });
    HELD.with(|h| drop(h.replace(Some(clipboard))));
}

impl ApplicationHandler<Signal> for App {
    fn resumed(&mut self, _: &ActiveEventLoop) {}

    fn new_events(&mut self, events: &ActiveEventLoop, cause: StartCause) {
        if cause == StartCause::Init {
            match Tray::new(self.signals.clone(), self.menu.clone()) {
                Ok(tray) => self.tray = Some(tray),
                Err(e) => {
                    self.trouble = Some(e);
                    return events.exit();
                }
            }
            self.draw_cat();
            if self.watch.needs_set_up && !self.settings.flag(NOT_NOW) {
                self.offer_set_up(events);
            } else if std::mem::take(&mut self.welcome) && self.link.devices.names().is_empty() {
                self.show(events, Page::new(Stage::Welcome));
            } else if std::mem::take(&mut self.updated) && (!cfg!(target_os = "macos") || self.settings.flag(NOTIFY)) && let Some(tray) = &self.tray {
                tray.notify(&format!("Pspsps {} is running", env!("CARGO_PKG_VERSION")), "The update is done.");
            }
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_tick {
            self.next_tick = now + TICK;
            self.tick(events);
        } else if self.pulse.is_some() {
            self.draw_cat();
        }
        let step = PULSE / platform::PULSE_STEPS;
        let wait = self.pulse.map_or(self.next_tick, |_| self.next_tick.min(now + step));
        events.set_control_flow(ControlFlow::WaitUntil(wait));
    }

    fn user_event(&mut self, events: &ActiveEventLoop, signal: Signal) {
        match signal {
            Signal::Chose(action) => self.choose(action, events),
            Signal::MenuShows if !self.tells_closing => {
                self.looking_at = Some(self.listed.clone());
                self.seen_at = Some(Instant::now() + Duration::from_secs(8));
            }
            Signal::MenuShows => {}
            Signal::MenuOpened => {
                (self.tells_closing, self.seen_at) = (true, None);
                self.looking_at = Some(self.listed.clone());
            }
            Signal::MenuClosed => self.looked(),
            Signal::OpenedAgain => {
                if let Some(tray) = &self.tray {
                    tray.place_beside_clock();
                }
                self.draw_cat();
            }
            Signal::NotificationsDenied => {
                self.settings.set(NOTIFY, false);
                self.show_problem(events, "Notifications are off for Pspsps. Turn them on in System Settings > Notifications, then try again.".into());
            }
            Signal::Joined(answer) => self.joined(answer),
            Signal::PhoneConnected(answer) => self.phone_connected(answer),
            Signal::PhoneCalled(answer) => self.phone_called(answer),
            Signal::Looked(answer) => self.looked_for_update(answer),
            Signal::Installed(answer) => self.installed_update(answer, events),
            Signal::Reader(event) => self.reader(event, events),
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(open) = self.open.as_mut().filter(|o| o.window.id() == id) else { return };
        open.reader.process_event(&open.window, &event);
        match event {
            WindowEvent::CloseRequested => self.close(),
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::Resized(size) => {
                // The system may give less room than was asked for.
                if let Some(panel) = &mut open.panel {
                    panel.set_shown(size.height as f32 / (size.width.max(1) as f32 / WIDTH));
                }
                open.window.request_redraw();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y * 30.0,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / (open.window.inner_size().width as f32 / WIDTH),
                };
                if open.panel.as_mut().is_some_and(|p| p.scroll_by(-lines)) {
                    self.page_changed();
                }
            }
            WindowEvent::ThemeChanged(_) | WindowEvent::ScaleFactorChanged { .. } => open.window.request_redraw(),
            WindowEvent::ModifiersChanged(keys) => open.keys = keys.state(),
            WindowEvent::CursorMoved { position, .. } => {
                let scale = open.window.inner_size().width as f32 / WIDTH;
                open.mouse = (position.x as f32 / scale, position.y as f32 / scale);
                if let Some(panel) = &mut open.panel {
                    if panel.mouse_moved(open.mouse.0, open.mouse.1) {
                        self.page_changed();
                    }
                } else if open.page.stage == Stage::PhoneKeys || open.page.hover != open.page.button_at(open.mouse.0, open.mouse.1) {
                    self.page_changed();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                open.mouse = (-1.0, -1.0);
                if let Some(panel) = &mut open.panel {
                    panel.mouse_moved(-1.0, -1.0);
                }
                self.page_changed();
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } if open.panel.is_some() => {
                let (x, y) = open.mouse;
                // A list opens and chooses like a menu, but nothing else happens before the button is released.
                let action = open.panel.as_mut().filter(|_| state == ElementState::Released && open.pressed.take().is_some()).and_then(|p| p.click(x, y));
                if state == ElementState::Pressed {
                    open.pressed = Some(0);
                }
                self.page_changed();
                if let Some(action) = action {
                    self.choose(action, events);
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => {
                let at = open.page.button_at(open.mouse.0, open.mouse.1);
                if state == ElementState::Pressed {
                    if let Some(field) = open.page.field_at(open.mouse.0, open.mouse.1) {
                        open.page.choose_field(field);
                        self.page_changed();
                        return;
                    }
                    open.pressed = at;
                } else if let Some(button) = at.filter(|_| open.pressed.take() == at).and_then(|i| open.page.buttons().get(i).cloned()) {
                    self.press(button.press, events);
                }
            }
            // A key that was already down when the window opened was meant for something else.
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } if event.state == ElementState::Pressed && !(event.repeat && event.logical_key == Key::Named(NamedKey::Enter)) => self.key(&event.logical_key, event.text.as_deref(), events),
            _ => {}
        }
    }

    /// The icon goes first, so that no dead one stays behind.
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.close();
        self.tray = None;
    }
}
