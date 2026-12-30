//! The app's one window: what it says at each moment, and how it is drawn. The same on every system.
use crate::cat::{Look, Rgb};
use crate::core::Status;
use crate::link::code;
use crate::phone::KEY;
use cosmic_text::{Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, fontdb};
use std::sync::Arc;
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, PremultipliedColorU8, Rect, Stroke, Transform};

pub const WIDTH: f32 = 540.0;
pub const HEIGHT: f32 = 308.0;

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Cancel,
    Copy,
    NewCode,
    Connect,
    ShowCode,
    EnterCode,
    GetTailscale,
    SetUp,
    NotNow,
    Disconnect,
    /// Opens Pushover's website, and the folder with what to upload there.
    OpenPushover,
    PhoneKeys,
    PhoneConnect,
    Remove,
    Update,
    WhatsNew,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    SetUp,
    MoveFirst,
    /// The session that the user clicked runs on another computer.
    Elsewhere,
    ClosedElsewhere,
    /// What to do at Pushover, the two keys, and what came of it.
    PhoneSteps,
    PhoneKeys,
    PhoneCalling,
    PhoneReady,
    /// How to connect two computers.
    Connecting,
    /// Whether to end a connection.
    Disconnecting,
    Welcome,
    NoTailscale,
    Showing,
    Ended,
    CantListen,
    Entering,
    Calling,
    Connected,
    Removing,
    /// Whether to install a newer version, and while that happens.
    Updating,
    Installing,
    Problem,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub stage: Stage,
    pub code: String,
    /// The other computer's name, or what went wrong.
    pub text: String,
    pub is_wrong: bool,
    pub seconds_left: u64,
    pub just_copied: bool,
    /// The two keys for the phone, and the one that is being typed.
    pub keys: [String; 2],
    pub field: usize,
    /// The button that the Tab key reached, if any.
    pub focus: Option<usize>,
    pub hover: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub text: &'static str,
    pub press: Press,
    pub is_enabled: bool,
}

impl Button {
    /// What it does can't be undone, so the Return key doesn't press it by itself.
    pub fn is_final(&self) -> bool {
        matches!(self.press, Press::Disconnect | Press::Remove)
    }
}

enum Middle {
    Boxes,
    Cat,
    Words,
    /// Text that starts at the left, for steps.
    Steps,
    Fields,
}

struct View {
    title: String,
    hint: String,
    middle: Middle,
    note: String,
    /// The last one is the main button.
    buttons: Vec<Button>,
}

const NETWORK: &str = if cfg!(target_os = "macos") {
    "If macOS asks about incoming connections, choose Allow."
} else if cfg!(windows) {
    "If Windows asks about network access, allow it on private networks."
} else {
    "If this computer has a firewall, it must allow port 47615 on Tailscale."
};
const WHERE: &str = if cfg!(target_os = "macos") { "It lives in the menu bar, next to the clock." } else if cfg!(windows) {
    "It lives in the taskbar, next to the clock. Windows may hide it behind the small arrow there: drag it out to keep it in view."
} else {
    "It lives in the top bar or taskbar. On GNOME, that needs the AppIndicator extension, which Ubuntu already has."
};

impl Page {
    pub fn new(stage: Stage) -> Page {
        Page { stage, code: String::new(), text: String::new(), is_wrong: false, seconds_left: 0, just_copied: false, keys: Default::default(), field: 0, focus: None, hover: None }
    }

    fn view(&self) -> View {
        let button = |text, press| Button { text, press, is_enabled: true };
        let cancel = button("Cancel", Press::Cancel);
        let text = |s: &str| s.to_owned();
        let showing = |note: String, main: Button| View {
            title: text("Type this code on the other computer"),
            hint: text("There, click the cat, choose Settings,\nthen Connect > Enter a Code."),
            middle: Middle::Boxes,
            note,
            buttons: vec![cancel.clone(), main],
        };
        let entering = |note: &str, is_enabled| View {
            title: text("Enter the code from the other computer"),
            hint: text("To get it, click the cat there, choose Settings,\nthen Connect > Show a Code."),
            middle: Middle::Boxes,
            note: note.into(),
            buttons: vec![cancel.clone(), Button { is_enabled, ..button("Connect", Press::Connect) }],
        };
        let words = |title: &str, words: &str, buttons| View { title: title.into(), hint: words.into(), middle: Middle::Words, note: String::new(), buttons };
        match self.stage {
            Stage::Showing => showing(
                format!("Waiting for the other computer… {}:{:02}\n{NETWORK}", self.seconds_left / 60, self.seconds_left % 60),
                button(if self.just_copied { "Copied" } else { "Copy Code" }, Press::Copy),
            ),
            Stage::Ended => showing(text("This code no longer works."), button("New Code", Press::NewCode)),
            Stage::Entering => entering(if self.is_wrong { &self.text } else { "" }, self.code.len() == 10),
            Stage::Calling => entering("Connecting…", false),
            Stage::Connected => View {
                title: format!("Connected to {}", shorten(&self.text, 28)),
                hint: text("Both cats now show the sessions of both computers."),
                middle: Middle::Cat,
                note: String::new(),
                buttons: vec![button("Done", Press::Cancel)],
            },
            Stage::CantListen => words("This computer couldn't start listening", "Try again in a moment, or show the code on the other computer instead.", vec![cancel, button("Try Again", Press::NewCode)]),
            Stage::NoTailscale => words(
                "Connect Tailscale first",
                "Tailscale is a free private network between your own devices.\n\nInstall it on both computers, sign in with the same account on both, then try again.",
                vec![cancel, button("Get Tailscale", Press::GetTailscale)],
            ),
            Stage::Welcome => words(
                "The cat is ready",
                &format!("{WHERE}\n\nDo you also use Claude Code on another computer? Connect it, and each cat shows the sessions of both. You can also do this later in the settings."),
                vec![button("Later", Press::Cancel), button("Enter a Code", Press::EnterCode), button("Show a Code", Press::ShowCode)],
            ),
            Stage::SetUp => words(
                "Connect the cat to Claude Code?",
                "Pspsps adds status hooks to Claude Code's settings, after making a backup of them. That is how the cat knows what Claude is doing.\n\nSessions that are open now start to report after you restart them.",
                vec![button("Not Now", Press::NotNow), button("Connect", Press::SetUp)],
            ),
            Stage::MoveFirst if cfg!(target_os = "linux") => words(
                "Install Pspsps first",
                "Quit it from the cat's menu. Then open a terminal in the folder with Pspsps and run:\n\n./pspsps install",
                vec![button("OK", Press::Cancel)],
            ),
            Stage::MoveFirst => words(
                "Move Pspsps to Applications first",
                "Quit it from the cat's menu, drag Pspsps into your Applications folder, and open it there.\n\nClaude Code needs to find it in a place that stays the same.",
                vec![button("OK", Press::Cancel)],
            ),
            Stage::Elsewhere => words(
                &format!("This session is on {}", shorten(&self.text, 28)),
                "To open it from here, type this in that session to turn on Remote Control:\n\n/remote-control\n\nFrom Claude's next step on, a click here opens the session in the Claude app.",
                vec![button("OK", Press::Cancel)],
            ),
            Stage::ClosedElsewhere => words(
                &format!("This session is on {}", shorten(&self.text, 28)),
                "It is closed there. To continue it, click it in the cat's menu on that computer.",
                vec![button("OK", Press::Cancel)],
            ),
            Stage::PhoneSteps => View {
                title: text("Call your phone with Pushover"),
                hint: text("1.  Install Pushover on your phone or iPad and sign up. It has a free trial, then costs a one-time fee.\n\n2.  At pushover.net, create an application called Pspsps. You can give it the cat as its icon.\n\n3.  There, under Your Custom Sounds, upload pspsps.mp3 and purr.mp3. Name them pspsps and purr."),
                middle: Middle::Steps,
                note: String::new(),
                buttons: vec![cancel, button("Open Pushover", Press::OpenPushover), button("Next", Press::PhoneKeys)],
            },
            Stage::PhoneKeys | Stage::PhoneCalling => {
                let is_calling = self.stage == Stage::PhoneCalling;
                let is_enabled = !is_calling && self.keys.iter().all(|k| k.len() == KEY);
                View {
                    title: text("Paste your two keys"),
                    hint: text("Both are at pushover.net: your user key on the first page,\nand the token on the page of your application."),
                    middle: Middle::Fields,
                    note: if is_calling { "Calling your phone…".into() } else if self.is_wrong { self.text.clone() } else { "They stay on this computer, and only go to Pushover.".into() },
                    buttons: vec![cancel, Button { is_enabled, ..button("Connect", Press::PhoneConnect) }],
                }
            }
            Stage::PhoneReady => words("Your phone is connected", &self.text, vec![button("Done", Press::Cancel)]),
            Stage::Connecting => words(
                "Connect another computer",
                "Each cat then shows the sessions of both computers.\n\nOne of them shows a code, and you type it on the other. It doesn't matter which one you start with.",
                vec![cancel, button("Enter a Code", Press::EnterCode), button("Show a Code", Press::ShowCode)],
            ),
            Stage::Disconnecting => words(
                &format!("Disconnect {}?", shorten(&self.text, 28)),
                "The two cats stop showing each other's sessions.\n\nTo connect them again, you need a new code.",
                vec![cancel, button("Disconnect", Press::Disconnect)],
            ),
            Stage::Removing => words(
                "Remove Pspsps from this computer?",
                if cfg!(target_os = "macos") {
                    "This takes its hooks out of Claude Code's settings and deletes its own settings and sounds. Everything else in Claude Code stays as it is.\n\nThe Finder then shows you the app, to drag it to the Trash."
                } else {
                    "This takes its hooks out of Claude Code's settings and deletes its own settings and sounds.\n\nEverything else in Claude Code stays as it is."
                },
                vec![cancel, button("Remove", Press::Remove)],
            ),
            Stage::Updating => words(
                &format!("Update to Pspsps {}?", self.text),
                &format!("You have {}. The cat is gone for a moment and comes back as the new version.\n\nYour settings, sounds and connected computers stay.", env!("CARGO_PKG_VERSION")),
                vec![button("Later", Press::Cancel), button("What's New", Press::WhatsNew), button("Update", Press::Update)],
            ),
            Stage::Installing => words(&format!("Updating to Pspsps {}…", self.text), "This takes a moment. You can close this window.", vec![button("Close", Press::Cancel)]),
            Stage::Problem => words("Something went wrong", &self.text, vec![button("OK", Press::Cancel)]),
        }
    }

    pub fn buttons(&self) -> Vec<Button> {
        self.view().buttons
    }
    /// The button that the Return key presses.
    pub fn default_button(&self) -> Option<usize> {
        self.buttons().iter().rposition(|b| b.is_enabled && !b.is_final())
    }
    pub fn main_button(&self) -> Option<Button> {
        self.buttons().pop()
    }

    /// The window's title also tells screen readers what is in the window.
    pub fn title(&self) -> String {
        self.view().title
    }
    pub fn spoken(&self) -> String {
        let code = if self.stage == Stage::Showing { self.code.chars().map(|c| format!(" {c}")).collect() } else { String::new() };
        let note = if self.is_wrong { format!(". {}", self.text) } else { String::new() };
        format!("Pspsps: {}{}{code}{note}", self.view().title, if code.is_empty() { "" } else { ":" })
    }

    // Typing

    /// Typing when all boxes are full starts again. Returns whether the code is complete now.
    pub fn type_text(&mut self, typed: &str) -> bool {
        if self.stage == Stage::PhoneKeys {
            let key = &mut self.keys[self.field];
            key.extend(typed.chars().filter(char::is_ascii_alphanumeric));
            key.truncate(KEY);
            if key.len() == KEY && self.field == 0 && self.keys[1].is_empty() {
                self.field = 1;
            }
            (self.is_wrong, self.focus) = (false, None);
            return false; // the user presses Connect, because this makes a call
        }
        let typed = code::normal(typed);
        if self.stage != Stage::Entering || typed.is_empty() {
            return false;
        }
        if self.code.len() >= 10 {
            self.code.clear();
        }
        self.code.push_str(&typed);
        self.code.truncate(10);
        (self.is_wrong, self.focus) = (false, None);
        self.code.len() == 10
    }
    pub fn paste(&mut self, copied: &str) -> bool {
        if self.stage == Stage::PhoneKeys && self.focus.is_none() {
            self.keys[self.field].clear();
        }
        if self.stage == Stage::Entering && !code::normal(copied).is_empty() {
            self.code.clear();
        }
        self.type_text(copied)
    }
    pub fn delete(&mut self) {
        if self.stage == Stage::PhoneKeys {
            self.keys[self.field].pop();
            self.is_wrong = false;
        }
        if self.stage == Stage::Entering {
            self.code.pop();
            self.is_wrong = false;
        }
    }

    // Layout

    /// The main button is on the right, but on Windows people expect it on the left.
    fn button_places(&self) -> Vec<(Button, Rect)> {
        const GAP: f32 = 12.0;
        const WIDE: f32 = 128.0;
        let buttons = self.buttons();
        let (count, left) = (buttons.len(), (WIDTH - buttons.len() as f32 * (WIDE + GAP) + GAP) / 2.0);
        buttons.into_iter().enumerate().map(|(i, b)| {
            let column = if cfg!(windows) { count - 1 - i } else { i };
            (b, place(left + column as f32 * (WIDE + GAP), 252.0, WIDE, 34.0))
        }).collect()
    }

    /// The button at a point of the window, if it can be pressed.
    pub fn button_at(&self, x: f32, y: f32) -> Option<usize> {
        self.button_places().iter().position(|(b, r)| b.is_enabled && x >= r.left() && x < r.right() && y >= r.top() && y < r.bottom())
    }

    fn field_place(at: usize) -> Rect {
        place(196.0, 118.0 + at as f32 * 40.0, 284.0, 32.0)
    }
    /// The field at a point of the window.
    pub fn field_at(&self, x: f32, y: f32) -> Option<usize> {
        let holds = |r: Rect| x >= r.left() && x < r.right() && y >= r.top() && y < r.bottom();
        (0..2).find(|i| self.stage == Stage::PhoneKeys && holds(Page::field_place(*i)))
    }
    pub fn choose_field(&mut self, at: usize) {
        (self.field, self.focus) = (at.min(1), None);
    }
    /// A key as it shows: its start is enough to know it again, and the rest is nobody else's business.
    fn masked(key: &str) -> String {
        key.char_indices().map(|(i, c)| if i < 4 { c } else { '•' }).collect()
    }

    /// Moves to the next button, for people who use the Tab key.
    pub fn next_focus(&mut self, back: bool) {
        if self.stage == Stage::PhoneKeys && self.focus.is_none() && self.field != usize::from(!back) {
            self.field = 1 - self.field;
            return;
        }
        let back = back != cfg!(windows); // from left to right on the screen
        let count = self.buttons().len();
        let has_text = matches!(self.stage, Stage::Entering | Stage::PhoneKeys);
        let places = count + usize::from(has_text); // the boxes take part too
        let at = self.focus.unwrap_or(if places > count { count } else if back { 0 } else { count - 1 });
        let next = if back { (at + places - 1) % places } else { (at + 1) % places };
        self.focus = (next < count).then_some(next);
        if self.focus.is_none() {
            // Into the fields, from the side that the user comes from.
            self.field = usize::from(back != cfg!(windows));
        }
    }
}

/// Long names would run into the line below.
fn shorten(name: &str, max: usize) -> String {
    if name.chars().count() <= max { name.into() } else { name.chars().take(max - 1).collect::<String>().trim_end().to_owned() + "…" }
}

// For screen readers

/// Something in a window, as a screen reader tells it.
pub struct Spoken {
    pub id: u64,
    pub label: String,
    pub kind: SpokenKind,
    pub place: Rect,
}

pub enum SpokenKind {
    Text,
    Button,
    Switch(bool),
    /// A list that opens, with its current choice.
    Choice(String),
    Option(bool),
    /// A place to type, with what is there.
    Field(String),
}

const FIELDS: [&str; 2] = ["Your user key", "Application token"];
/// The number of the code's boxes, before those of the two keys. Buttons are numbered from 0.
pub const BOXES: u64 = 90;

impl Page {
    pub fn spoken_parts(&self) -> Vec<Spoken> {
        let view = self.view();
        let mut all = vec![Spoken { id: 80, label: view.title, kind: SpokenKind::Text, place: place(20.0, 26.0, 500.0, 30.0) }];
        all.push(Spoken { id: 81, label: view.hint.replace('\n', " "), kind: SpokenKind::Text, place: place(50.0, 64.0, 440.0, 44.0) });
        if self.stage == Stage::Entering {
            all.push(Spoken { id: BOXES, label: "Code".into(), kind: SpokenKind::Field(self.code.clone()), place: place(37.0, 125.0, 466.0, 58.0) });
        } else if matches!(view.middle, Middle::Boxes) {
            let code: Vec<String> = self.code.chars().map(String::from).collect();
            all.push(Spoken { id: BOXES, label: code.join(" "), kind: SpokenKind::Text, place: place(37.0, 125.0, 466.0, 58.0) });
        }
        if self.stage == Stage::PhoneKeys {
            all.extend(FIELDS.iter().enumerate().map(|(i, name)| Spoken { id: BOXES + 1 + i as u64, label: (*name).into(), kind: SpokenKind::Field(Page::masked(&self.keys[i])), place: Page::field_place(i) }));
        }
        if !view.note.is_empty() {
            all.push(Spoken { id: 82, label: view.note.replace('\n', " "), kind: SpokenKind::Text, place: place(30.0, 200.0, 480.0, 44.0) });
        }
        let buttons = self.button_places().into_iter().enumerate().filter(|(_, (b, _))| b.is_enabled);
        all.extend(buttons.map(|(i, (b, r))| Spoken { id: i as u64, label: b.text.into(), kind: SpokenKind::Button, place: r }));
        all
    }
    pub fn spoken_focus(&self) -> Option<u64> {
        self.focus.map(|f| f as u64).or((self.stage == Stage::Entering).then_some(BOXES)).or((self.stage == Stage::PhoneKeys).then_some(BOXES + 1 + self.field as u64)).or(self.default_button().map(|i| i as u64))
    }
}

// Drawing

pub struct Colors {
    pub back: Rgb,
    pub text: Rgb,
    pub faint: Rgb,
    pub line: Rgb,
    pub indigo: Rgb,
    pub red: Rgb,
    pub button: Rgb,
    pub button_edge: Rgb,
    pub on_main: Rgb,
}
impl Colors {
    pub fn of(is_dark: bool) -> Colors {
        if is_dark { DARK } else { LIGHT }
    }
}
const LIGHT: Colors = Colors { back: [255, 255, 255], text: [28, 28, 32], faint: [98, 98, 106], line: [228, 228, 233], indigo: [58, 48, 176], red: [196, 43, 28], button: [244, 244, 247], button_edge: [198, 198, 206], on_main: [255, 255, 255] };
const DARK: Colors = Colors { back: [38, 38, 43], text: [240, 240, 244], faint: [172, 172, 182], line: [60, 60, 67], indigo: [201, 197, 255], red: [255, 138, 128], button: [58, 58, 66], button_edge: [92, 92, 102], on_main: [29, 23, 102] };

pub fn mix(a: Rgb, b: Rgb, part: f32) -> Rgb {
    std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * part).round() as u8)
}

const CODE_FONT: &[u8] = include_bytes!("../assets/code.ttf");

pub struct Painter {
    fonts: FontSystem,
    cache: SwashCache,
    /// The system font's own weight for titles: not every font has all of them.
    title: Weight,
    /// The font of the code, by the name that it gives itself.
    code: (String, Weight),
}

impl Default for Painter {
    fn default() -> Painter {
        let mut fonts = FontSystem::new();
        let id = fonts.db_mut().load_font_source(fontdb::Source::Binary(Arc::new(CODE_FONT))).first().copied();
        let code = id.and_then(|id| fonts.db().face(id)).map(|f| (f.families[0].0.clone(), Weight(f.weight.0))).unwrap_or(("monospace".into(), Weight::MEDIUM));
        let wanted = if cfg!(target_os = "macos") { ["Helvetica Neue", "Helvetica"] } else if cfg!(windows) { ["Segoe UI", "Tahoma"] } else { ["Cantarell", "Ubuntu"] };
        let others = ["Noto Sans", "DejaVu Sans", "Liberation Sans", "Arial"];
        let found = wanted.iter().chain(&others).find(|name| fonts.db().faces().any(|f| f.families.iter().any(|(n, _)| n == *name)));
        let mut title = Weight::BOLD;
        if let Some(name) = found {
            let weights = fonts.db().faces().filter(|f| f.families.iter().any(|(n, _)| n == name)).map(|f| f.weight.0);
            title = weights.filter(|w| (500..=700).contains(w)).min_by_key(|w| w.abs_diff(600)).map_or(Weight::BOLD, Weight);
            fonts.db_mut().set_sans_serif_family(*name);
        }
        Painter { fonts, cache: SwashCache::new(), title, code }
    }
}

/// Where a text stands in its place.
#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Left,
    Middle,
}

pub struct Canvas<'a> {
    painter: &'a mut Painter,
    pixels: Pixmap,
    scale: f32,
}

fn rounded(r: Rect, radius: f32) -> Path {
    let (l, t, r, b) = (r.left(), r.top(), r.right(), r.bottom());
    let k = radius * 0.4477; // how far a curve's handles stay from the corner
    let mut p = PathBuilder::new();
    p.move_to(l + radius, t);
    p.line_to(r - radius, t);
    p.cubic_to(r - k, t, r, t + k, r, t + radius);
    p.line_to(r, b - radius);
    p.cubic_to(r, b - k, r - k, b, r - radius, b);
    p.line_to(l + radius, b);
    p.cubic_to(l + k, b, l, b - k, l, b - radius);
    p.line_to(l, t + radius);
    p.cubic_to(l, t + k, l + k, t, l + radius, t);
    p.close();
    p.finish().unwrap()
}

fn paint(c: Rgb) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(c[0], c[1], c[2], 255);
    paint
}

impl Canvas<'_> {
    pub fn shape(&mut self, r: Rect, radius: f32, fill: Rgb, edge: Rgb, width: f32) {
        let (path, scale) = (rounded(r, radius), Transform::from_scale(self.scale, self.scale));
        self.pixels.fill_path(&path, &paint(fill), FillRule::Winding, scale, None);
        if width > 0.0 {
            self.pixels.stroke_path(&path, &paint(edge), &Stroke { width, ..Stroke::default() }, scale, None);
        }
    }

    pub fn line(&mut self, from: f32, to: f32, y: f32, color: Rgb) {
        // On whole pixels, so that it stays thin and sharp.
        let s = self.scale;
        if let Some(r) = Rect::from_xywh((from * s).round(), (y * s).round(), ((to - from) * s).round(), s.round().max(1.0)) {
            self.pixels.fill_rect(r, &paint(color), Transform::identity(), None);
        }
    }
    fn stroke(&mut self, points: &[(f32, f32)], color: Rgb) {
        let mut p = PathBuilder::new();
        p.move_to(points[0].0, points[0].1);
        points[1..].iter().for_each(|q| p.line_to(q.0, q.1));
        let stroke = Stroke { width: 1.6, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        if let Some(path) = p.finish() {
            self.pixels.stroke_path(&path, &paint(color), &stroke, Transform::from_scale(self.scale, self.scale), None);
        }
    }
    /// The sign of a list that opens.
    pub fn arrows(&mut self, x: f32, y: f32, color: Rgb) {
        self.stroke(&[(x - 3.5, y - 2.5), (x, y - 6.0), (x + 3.5, y - 2.5)], color);
        self.stroke(&[(x - 3.5, y + 2.5), (x, y + 6.0), (x + 3.5, y + 2.5)], color);
    }
    pub fn tick(&mut self, x: f32, y: f32, color: Rgb) {
        self.stroke(&[(x - 4.0, y + 0.5), (x - 1.0, y + 3.5), (x + 4.5, y - 3.5)], color);
    }

    /// One line of text in the middle of its height. What doesn't fit is cut.
    pub fn text(&mut self, text: &str, r: Rect, size: f32, color: Rgb, side: Side) {
        self.one_line(text, r, size, Weight::NORMAL, color, side);
    }
    pub fn title(&mut self, text: &str, r: Rect, size: f32, color: Rgb) {
        self.one_line(text, r, size, self.painter.title, color, Side::Left);
    }
    fn one_line(&mut self, text: &str, r: Rect, size: f32, weight: Weight, color: Rgb, side: Side) {
        let mut shown = text.to_owned();
        while shown.chars().count() > 2 && self.width(&shown, size, weight) > r.width() {
            shown = shorten(&shown, shown.chars().count() - 1);
        }
        let align = if side == Side::Left { Align::Left } else { Align::Center };
        self.words(&shown, r, size, weight, Family::SansSerif, color, true, align);
    }
    fn width(&mut self, text: &str, size: f32, weight: Weight) -> f32 {
        let mut buffer = Buffer::new(&mut self.painter.fonts, Metrics::new(size * self.scale, size * 1.36 * self.scale));
        buffer.set_text(text, &Attrs::new().family(Family::SansSerif).weight(weight), Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut self.painter.fonts, false);
        buffer.layout_runs().map(|run| run.line_w).fold(0.0, f32::max) / self.scale
    }

    /// The part of the drawing that the window shows.
    pub fn part(self, (wide, high): (u32, u32), scroll: f32, back: Rgb) -> Pixmap {
        let mut out = Pixmap::new(wide.max(1), high.max(1)).unwrap();
        out.fill(tiny_skia::Color::from_rgba8(back[0], back[1], back[2], 255));
        out.draw_pixmap(0, -((scroll * self.scale).round() as i32), self.pixels.as_ref(), &tiny_skia::PixmapPaint::default(), Transform::identity(), None);
        out
    }

    /// Text that starts at the top of the box, or stands in the middle of it. Returns its height.
    #[allow(clippy::too_many_arguments)]
    fn words(&mut self, text: &str, r: Rect, size: f32, weight: Weight, family: Family, color: Rgb, in_middle: bool, align: Align) -> f32 {
        let attrs = Attrs::new().family(family).weight(weight);
        let mut buffer = Buffer::new(&mut self.painter.fonts, Metrics::new(size * self.scale, (size * 1.36 * self.scale).round()));
        buffer.set_size(Some(r.width() * self.scale), None);
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(align));
        buffer.shape_until_scroll(&mut self.painter.fonts, false);
        let height = buffer.layout_runs().map(|run| run.line_top + run.line_height).fold(0.0, f32::max);
        let left = (r.left() * self.scale).round() as i32;
        let top = (r.top() * self.scale + if in_middle { (r.height() * self.scale - height) / 2.0 } else { 0.0 }).round() as i32;
        let (wide, high) = (self.pixels.width() as i32, self.pixels.height() as i32);
        let pixels = self.pixels.pixels_mut();
        buffer.draw(&mut self.painter.fonts, &mut self.painter.cache, Color::rgb(color[0], color[1], color[2]), |x, y, w, h, c| {
            let part = f32::from(c.a()) / 255.0;
            for py in y..y + h as i32 {
                for px in x..x + w as i32 {
                    let (px, py) = (px + left, py + top);
                    if part > 0.0 && px >= 0 && py >= 0 && px < wide && py < high {
                        let at = &mut pixels[(py * wide + px) as usize];
                        let new = mix([at.red(), at.green(), at.blue()], [c.r(), c.g(), c.b()], part);
                        *at = PremultipliedColorU8::from_rgba(new[0], new[1], new[2], 255).unwrap();
                    }
                }
            }
        });
        height / self.scale
    }

    fn cat(&mut self, r: Rect) {
        let size = (r.width() * self.scale / 16.0).floor().max(1.0) as usize * 16; // whole pixels, so that it stays sharp
        let picture = Look::still(Status::Done, true).draw(size);
        let left = (r.left() * self.scale + (r.width() * self.scale - size as f32) / 2.0) as usize;
        let (top, wide) = ((r.top() * self.scale) as usize, self.pixels.width() as usize);
        let pixels = self.pixels.pixels_mut();
        for (i, p) in picture.rgba.chunks(4).enumerate() {
            let at = &mut pixels[(top + i / size) * wide + left + i % size];
            let new = mix([at.red(), at.green(), at.blue()], [p[0], p[1], p[2]], f32::from(p[3]) / 255.0);
            *at = PremultipliedColorU8::from_rgba(new[0], new[1], new[2], 255).unwrap();
        }
    }
}

pub fn place(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_xywh(x, y, w, h).unwrap()
}

impl Painter {
    /// An empty drawing, as wide as the window.
    pub fn canvas(&mut self, scale: f32, height: f32, back: Rgb) -> Canvas<'_> {
        let mut pixels = Pixmap::new((WIDTH * scale).round() as u32, (height * scale).round() as u32).unwrap();
        pixels.fill(tiny_skia::Color::from_rgba8(back[0], back[1], back[2], 255));
        Canvas { painter: self, pixels, scale }
    }

    pub fn draw(&mut self, page: &Page, scale: f32, is_dark: bool) -> Pixmap {
        let c = Colors::of(is_dark);
        let (title, code) = (self.title, self.code.clone());
        let mut canvas = self.canvas(scale, HEIGHT, c.back);
        let view = page.view();
        let sans = Family::SansSerif;
        canvas.words(&view.title, place(20.0, 26.0, 500.0, 30.0), 19.0, title, sans, c.text, false, Align::Center);
        match view.middle {
            Middle::Words => drop(canvas.words(&view.hint, place(50.0, 66.0, 440.0, 172.0), 14.0, Weight::NORMAL, sans, c.text, true, Align::Center)),
            Middle::Steps => drop(canvas.words(&view.hint, place(46.0, 66.0, 448.0, 176.0), 13.0, Weight::NORMAL, sans, c.text, true, Align::Left)),
            Middle::Fields => {
                canvas.words(&view.hint, place(50.0, 62.0, 440.0, 44.0), 13.0, Weight::NORMAL, sans, c.faint, false, Align::Center);
                for (at, name) in FIELDS.iter().enumerate() {
                    let r = Page::field_place(at);
                    canvas.text(name, place(60.0, r.top(), 130.0, r.height()), 13.0, c.text, Side::Left);
                    let is_active = page.stage == Stage::PhoneKeys && page.focus.is_none() && page.field == at;
                    let edge = if is_active { c.indigo } else { c.button_edge };
                    canvas.shape(r, 7.0, c.button, edge, if is_active { 2.0 } else { 1.0 });
                    let shown = Page::masked(&page.keys[at]);
                    let end = canvas.width(&shown, 13.0, Weight::NORMAL).min(r.width() - 44.0);
                    canvas.text(&shown, place(r.left() + 10.0, r.top(), r.width() - 44.0, r.height()), 13.0, c.text, Side::Left);
                    if page.keys[at].len() == KEY {
                        canvas.tick(r.right() - 17.0, r.top() + r.height() / 2.0, c.indigo);
                    } else if is_active {
                        let x = r.left() + 11.0 + end;
                        canvas.stroke(&[(x, r.top() + 9.0), (x, r.bottom() - 9.0)], c.indigo);
                    }
                }
                let color = if page.is_wrong { c.red } else { c.faint };
                canvas.words(&view.note, place(30.0, 204.0, 480.0, 40.0), 13.0, Weight::NORMAL, sans, color, false, Align::Center);
            }
            Middle::Cat => {
                canvas.words(&view.hint, place(50.0, 64.0, 440.0, 44.0), 13.0, Weight::NORMAL, sans, c.faint, false, Align::Center);
                canvas.cat(place(230.0, 114.0, 80.0, 80.0));
            }
            Middle::Boxes => {
                canvas.words(&view.hint, place(50.0, 64.0, 440.0, 44.0), 13.0, Weight::NORMAL, sans, c.faint, false, Align::Center);
                let ink = if page.is_wrong { c.red } else { c.indigo };
                let is_faint = matches!(page.stage, Stage::Ended | Stage::Calling);
                let letters: Vec<char> = page.code.chars().collect();
                for at in 0..10 {
                    // Boxes are 40 wide with 6 between them, and 20 between the two groups.
                    let r = place(37.5 + at as f32 * 46.0 + if at < 5 { 0.0 } else { 14.0 }, 125.5, 37.0, 57.0);
                    let is_next = page.stage == Stage::Entering && page.focus.is_none() && at == letters.len().min(9);
                    let edge = mix(c.back, ink, if is_next { 1.0 } else { 0.30 });
                    canvas.shape(r, 8.0, mix(c.back, ink, if is_faint { 0.05 } else { 0.10 }), edge, if is_next { 2.0 } else { 1.0 });
                    if let Some(letter) = letters.get(at) {
                        let color = mix(c.back, ink, if is_faint { 0.35 } else { 1.0 });
                        canvas.words(&letter.to_string(), r, 31.0, code.1, Family::Name(&code.0), color, true, Align::Center);
                    }
                }
                let color = if page.is_wrong { c.red } else { c.text };
                canvas.words(&view.note, place(30.0, 200.0, 480.0, 44.0), 13.0, Weight::NORMAL, sans, color, false, Align::Center);
            }
        }
        let places = page.button_places();
        let last = places.len() - 1;
        for (i, (button, r)) in places.into_iter().enumerate() {
            let is_main = i == last && button.is_enabled && !button.is_final();
            let mut fill = if is_main { c.indigo } else { c.button };
            if page.hover == Some(i) {
                fill = mix(fill, c.text, 0.10);
            }
            let color = match (is_main, button.is_enabled) {
                (true, _) => c.on_main,
                _ if button.is_final() => c.red,
                (_, true) => c.text,
                _ => mix(c.back, c.text, 0.40),
            };
            if page.focus == Some(i) {
                canvas.shape(place(r.left() - 3.0, r.top() - 3.0, r.width() + 6.0, r.height() + 6.0), 10.0, c.back, c.indigo, 2.0);
            }
            canvas.shape(r, 7.0, fill, if is_main { fill } else { c.button_edge }, 1.0);
            canvas.words(button.text, r, 13.5, Weight::NORMAL, sans, color, true, Align::Center);
        }
        canvas.pixels
    }
}
