//! The settings window: what is in it, how it reacts, and how it is drawn. The same on every system.
//! Its sections stand in one column and their settings in another, so that everything is in view at once.
use crate::page::{Colors, Painter, Side, Spoken, SpokenKind, WIDTH, mix, place};
use crate::watch::Action;
use tiny_skia::{Pixmap, Rect};

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Switch(bool, Action),
    /// A list that opens. `at` is the current choice.
    Choice { options: Vec<(String, Action)>, at: Option<usize> },
    /// A list that opens and stays open, where each option is on or off. `text` sums them up.
    Several { options: Vec<(String, Action)>, on: Vec<bool>, text: String },
    /// Two choices side by side.
    Either { options: Vec<(String, Action)>, at: usize },
    Button(&'static str, Action),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub label: String,
    /// A quieter line below the label.
    pub note: String,
    /// The note says that something is wrong.
    pub is_wrong: bool,
    pub kind: Kind,
}

impl Setting {
    pub fn new(label: &str, kind: Kind) -> Setting {
        Setting { label: label.into(), note: String::new(), is_wrong: false, kind }
    }
    /// Whether an option in its list has a tick.
    fn has(&self, option: usize) -> bool {
        match &self.kind {
            Kind::Choice { at, .. } => *at == Some(option),
            Kind::Several { on, .. } => on.get(option) == Some(&true),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub title: &'static str,
    pub settings: Vec<Setting>,
}

/// What the keyboard can ask for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    Next,
    Back,
    Up,
    Down,
    Left,
    Right,
    Press,
}

#[derive(Default)]
pub struct Panel {
    sections: Vec<Section>,
    /// The setting under the mouse, and the one that the keyboard reached.
    hover: Option<usize>,
    focus: Option<usize>,
    /// The setting whose list is open, and the option that is marked in it.
    open: Option<(usize, usize)>,
    /// How far the window is scrolled, and how much of the panel it shows.
    scroll: f32,
    shown: f32,
}

const TITLES: f32 = 28.0;
const LEFT: f32 = 128.0;
const RIGHT: f32 = WIDTH - 28.0;
const TOP: f32 = 20.0;
const ROW: f32 = 38.0;
const TALL_ROW: f32 = 48.0;
const GAP: f32 = 25.0;
const OPTION: f32 = 30.0;
const CONTROL: f32 = 28.0;

impl Panel {
    pub fn new(sections: Vec<Section>) -> Panel {
        let mut panel = Panel { sections, ..Panel::default() };
        panel.shown = panel.height();
        panel
    }

    /// Takes in what changed elsewhere. Returns whether anything did.
    pub fn update(&mut self, sections: Vec<Section>) -> bool {
        if self.sections == sections {
            return false;
        }
        self.sections = sections;
        let count = self.settings().count();
        self.focus = self.focus.filter(|f| *f < count);
        self.hover = None;
        self.open = self.open.filter(|(at, mark)| self.options(*at).is_some_and(|o| *mark < o.len()));
        self.scroll_by(0.0);
        true
    }

    fn settings(&self) -> impl Iterator<Item = &Setting> {
        self.sections.iter().flat_map(|s| &s.settings)
    }
    fn setting(&self, at: usize) -> Option<&Setting> {
        self.settings().nth(at)
    }
    fn options(&self, at: usize) -> Option<&Vec<(String, Action)>> {
        match &self.setting(at)?.kind {
            Kind::Choice { options, .. } | Kind::Several { options, .. } => Some(options),
            _ => None,
        }
    }
    fn is_several(&self, at: usize) -> bool {
        matches!(self.setting(at).map(|s| &s.kind), Some(Kind::Several { .. }))
    }
    /// An option that leads elsewhere stands below a line.
    fn has_line(options: &[(String, Action)]) -> bool {
        matches!(options.last(), Some((_, Action::SoundFolder)))
    }

    // Places

    /// The top of each section, and the place of each setting.
    fn layout(&self) -> (Vec<f32>, Vec<Rect>, f32) {
        let (mut y, mut tops, mut rows) = (TOP, vec![], vec![]);
        for section in &self.sections {
            tops.push(y);
            for s in &section.settings {
                let high = if s.note.is_empty() { ROW } else { TALL_ROW };
                rows.push(place(LEFT, y, RIGHT - LEFT, high));
                y += high;
            }
            y += GAP;
        }
        (tops, rows, y - GAP + TOP)
    }

    pub fn height(&self) -> f32 {
        self.layout().2
    }

    fn control(row: Rect, kind: &Kind) -> Rect {
        let (wide, high) = match kind {
            Kind::Switch(..) => (40.0, 22.0),
            Kind::Choice { .. } | Kind::Several { .. } => (168.0, CONTROL),
            Kind::Either { .. } => (144.0, CONTROL),
            Kind::Button(..) => (104.0, CONTROL),
        };
        place(row.right() - wide, row.top() + (row.height() - high) / 2.0, wide, high)
    }

    /// The open list, just over its own button, and inside the panel.
    fn list(&self, at: usize) -> Rect {
        let row = self.layout().1[at];
        let control = Panel::control(row, &self.setting(at).unwrap().kind);
        let options = self.options(at).map_or(&[][..], Vec::as_slice);
        let high = options.len() as f32 * OPTION + if Panel::has_line(options) { 9.0 } else { 4.0 };
        let top = control.top().min(self.height() - high - 6.0).max(6.0);
        place(control.right() - 200.0, top, 200.0, high)
    }
    fn option(list: Rect, i: usize, options: &[(String, Action)]) -> Rect {
        let line = if i + 1 == options.len() && Panel::has_line(options) { 5.0 } else { 0.0 };
        place(list.left() + 4.0, list.top() + 2.0 + i as f32 * OPTION + line, list.width() - 8.0, OPTION)
    }

    fn setting_at(&self, x: f32, y: f32) -> Option<usize> {
        self.layout().1.iter().zip(self.settings()).position(|(row, s)| {
            // A switch is small, so its whole row works. A button only does what it says when it is hit itself.
            holds(if matches!(s.kind, Kind::Switch(..)) { *row } else { Panel::control(*row, &s.kind) }, x, y)
        })
    }
    fn option_at(&self, x: f32, y: f32) -> Option<usize> {
        let (at, _) = self.open?;
        let (list, options) = (self.list(at), self.options(at)?);
        (0..options.len()).find(|i| holds(Panel::option(list, *i, options), x, y))
    }

    // The mouse

    /// Returns whether to draw again.
    pub fn mouse_moved(&mut self, x: f32, y: f32) -> bool {
        let y = y + self.scroll;
        let before = (self.hover, self.open);
        if let Some((at, _)) = self.open {
            if let Some(i) = self.option_at(x, y) {
                self.open = Some((at, i));
            }
        } else {
            self.hover = self.setting_at(x, y);
        }
        before != (self.hover, self.open)
    }
    pub fn is_over_control(&self, x: f32, y: f32) -> bool {
        if self.open.is_some() { self.option_at(x, y + self.scroll).is_some() } else { self.hover.is_some() }
    }

    pub fn click(&mut self, x: f32, y: f32) -> Option<Action> {
        let y = y + self.scroll;
        if let Some((at, _)) = self.open {
            let chosen = self.option_at(x, y);
            self.open = chosen.filter(|_| self.is_several(at)).map(|i| (at, i));
            return chosen.and_then(|i| self.options(at)?.get(i).map(|o| o.1.clone()));
        }
        let at = self.setting_at(x, y)?;
        self.focus = None;
        if let Kind::Either { options, .. } = &self.setting(at)?.kind {
            let control = Panel::control(self.layout().1[at], &self.setting(at)?.kind);
            return options.get(usize::from(x >= control.left() + control.width() / 2.0)).map(|o| o.1.clone());
        }
        self.press(at)
    }

    /// Returns whether it moved.
    pub fn scroll_by(&mut self, y: f32) -> bool {
        let before = self.scroll;
        self.scroll = (before + y).clamp(0.0, (self.height() - self.shown).max(0.0));
        before != self.scroll
    }
    pub fn set_shown(&mut self, height: f32) {
        self.shown = height;
        self.scroll_by(0.0);
    }

    fn press(&mut self, at: usize) -> Option<Action> {
        match &self.setting(at)?.kind {
            Kind::Switch(_, action) | Kind::Button(_, action) => Some(action.clone()),
            Kind::Either { options, at } => options.get(1 - at).map(|o| o.1.clone()),
            Kind::Choice { at: chosen, .. } => {
                self.open = Some((at, chosen.unwrap_or(0)));
                None
            }
            Kind::Several { .. } => {
                self.open = Some((at, 0));
                None
            }
        }
    }

    // The keyboard

    pub fn key(&mut self, key: Move) -> Option<Action> {
        if let Some((at, mark)) = self.open {
            let options = self.options(at)?;
            match key {
                Move::Up | Move::Back => self.open = Some((at, mark.saturating_sub(1))),
                Move::Down | Move::Next => self.open = Some((at, (mark + 1).min(options.len() - 1))),
                Move::Press => {
                    let action = options.get(mark).map(|o| o.1.clone());
                    if !self.is_several(at) {
                        self.open = None;
                    }
                    return action;
                }
                _ => {}
            }
            return None;
        }
        let count = self.settings().count();
        let is_either = |at: usize| matches!(self.setting(at).map(|s| &s.kind), Some(Kind::Either { .. }));
        match (key, self.focus) {
            (Move::Next | Move::Down, None) => self.focus = Some(0),
            (Move::Back | Move::Up, None) => self.focus = Some(count - 1),
            (Move::Next | Move::Down, Some(at)) => self.focus = Some((at + 1) % count),
            (Move::Back | Move::Up, Some(at)) => self.focus = Some((at + count - 1) % count),
            (Move::Left | Move::Right, Some(at)) if is_either(at) => {
                let Kind::Either { options, .. } = &self.setting(at)?.kind else { return None };
                return options.get(usize::from(key == Move::Right)).map(|o| o.1.clone());
            }
            (Move::Press, Some(at)) => return self.press(at),
            _ => {}
        }
        // Keep what the keyboard reached in view.
        if let Some(row) = self.focus.and_then(|at| self.layout().1.get(at).copied()) {
            self.scroll_by((row.bottom() + 8.0 - self.scroll - self.shown).max(0.0));
            self.scroll_by((row.top() - 8.0 - self.scroll).min(0.0));
        }
        None
    }
    /// The Escape key. Returns false when there was no list to close.
    pub fn close_list(&mut self) -> bool {
        self.open.take().is_some()
    }

    // For screen readers. A setting's number is its place times 100; its options follow it.

    pub fn spoken(&self) -> Vec<Spoken> {
        let mut all = vec![];
        for (at, (setting, row)) in self.settings().zip(self.layout().1).enumerate() {
            let id = at as u64 * 100;
            let label = if setting.note.is_empty() { setting.label.clone() } else { format!("{}, {}", setting.label, setting.note) };
            let (kind, label) = match &setting.kind {
                Kind::Switch(on, _) => (SpokenKind::Switch(*on), label),
                Kind::Button(text, _) => {
                    let word = text.trim_end_matches('…');
                    (SpokenKind::Button, if label.starts_with(word) { label } else { format!("{word} {label}") })
                }
                Kind::Choice { options, at } => (SpokenKind::Choice(at.and_then(|i| options.get(i)).map(|o| o.0.clone()).unwrap_or_default()), label),
                Kind::Several { text, .. } => (SpokenKind::Choice(text.clone()), label),
                Kind::Either { .. } => (SpokenKind::Text, label),
            };
            all.push(Spoken { id, label, kind, place: self.moved(row) });
            if let Kind::Either { options, at } = &setting.kind {
                all.extend(options.iter().enumerate().map(|(i, o)| Spoken { id: id + 1 + i as u64, label: o.0.clone(), kind: SpokenKind::Option(i == *at), place: self.moved(row) }));
            }
            if let (Some((open, _)), Kind::Choice { options, .. } | Kind::Several { options, .. }) = (self.open, &setting.kind)
                && open == at {
                    let list = self.list(at);
                    all.extend(options.iter().enumerate().map(|(i, o)| Spoken { id: id + 1 + i as u64, label: o.0.clone(), kind: SpokenKind::Option(setting.has(i)), place: self.moved(Panel::option(list, i, options)) }));
                }
        }
        all
    }
    fn moved(&self, r: Rect) -> Rect {
        place(r.left(), r.top() - self.scroll, r.width(), r.height())
    }
    pub fn spoken_focus(&self) -> Option<u64> {
        self.open.map(|(at, mark)| at as u64 * 100 + 1 + mark as u64).or(self.focus.map(|f| f as u64 * 100))
    }
    /// A screen reader pressed this.
    pub fn press_spoken(&mut self, id: u64) -> Option<Action> {
        let (at, option) = ((id / 100) as usize, (id % 100) as usize);
        self.focus = (at < self.settings().count()).then_some(at);
        if option == 0 {
            return self.press(at);
        }
        self.open = self.open.filter(|_| self.is_several(at));
        match &self.setting(at)?.kind {
            Kind::Choice { options, .. } | Kind::Several { options, .. } | Kind::Either { options, .. } => options.get(option - 1).map(|o| o.1.clone()),
            _ => None,
        }
    }

    // Drawing

    /// `size` is the window's, in real pixels.
    pub fn draw(&self, painter: &mut Painter, size: (u32, u32), scale: f32, is_dark: bool) -> Pixmap {
        let c = Colors::of(is_dark);
        let mut canvas = painter.canvas(scale, self.height().max(self.shown), c.back);
        let (tops, rows, _) = self.layout();
        for (i, (section, top)) in self.sections.iter().zip(tops).enumerate() {
            if i > 0 {
                canvas.line(TITLES, RIGHT, top - GAP / 2.0, c.line);
            }
            // On the same line as the first label.
            let (down, high) = if section.settings.first().is_some_and(|s| !s.note.is_empty()) { (5.0, 20.0) } else { (0.0, ROW) };
            canvas.title(section.title, place(TITLES, top + down, LEFT - TITLES - 8.0, high), 13.0, c.text);
        }
        for (at, (setting, row)) in self.settings().zip(&rows).enumerate() {
            let control = Panel::control(*row, &setting.kind);
            let is_hovered = self.hover == Some(at) && self.open.is_none();
            if self.focus == Some(at) && self.open.is_none() {
                let ring = place(control.left() - 3.0, control.top() - 3.0, control.width() + 6.0, control.height() + 6.0);
                canvas.shape(ring, if matches!(setting.kind, Kind::Switch(..)) { 14.0 } else { 9.0 }, c.back, c.indigo, 2.0);
            }
            let wide = control.left() - row.left() - 12.0;
            if setting.note.is_empty() {
                canvas.text(&setting.label, place(row.left(), row.top(), wide, row.height()), 13.0, c.text, Side::Left);
            } else {
                canvas.text(&setting.label, place(row.left(), row.top() + 5.0, wide, 20.0), 13.0, c.text, Side::Left);
                canvas.text(&setting.note, place(row.left(), row.top() + 24.0, wide, 18.0), 12.0, if setting.is_wrong { c.red } else { c.faint }, Side::Left);
            }
            let shade = |fill| if is_hovered { mix(fill, c.text, 0.08) } else { fill };
            match &setting.kind {
                Kind::Switch(on, _) => {
                    let (fill, edge, knob) = if *on { (shade(c.indigo), c.indigo, c.on_main) } else { (shade(c.button), c.faint, c.faint) };
                    canvas.shape(control, 11.0, fill, edge, 1.0);
                    let x = if *on { control.right() - 19.0 } else { control.left() + 3.0 };
                    canvas.shape(place(x, control.top() + 3.0, 16.0, 16.0), 8.0, knob, knob, 0.0);
                }
                Kind::Button(text, _) => {
                    canvas.shape(control, 7.0, shade(c.button), c.button_edge, 1.0);
                    canvas.text(text, control, 13.0, c.text, Side::Middle);
                }
                Kind::Choice { .. } | Kind::Several { .. } => {
                    canvas.shape(control, 7.0, shade(c.button), c.button_edge, 1.0);
                    let text = match &setting.kind {
                        Kind::Choice { options, at } => at.and_then(|i| options.get(i)).map_or("", |o| &o.0),
                        Kind::Several { text, .. } => text,
                        _ => "",
                    };
                    canvas.text(text, place(control.left() + 11.0, control.top(), control.width() - 38.0, control.height()), 13.0, c.text, Side::Left);
                    canvas.arrows(control.right() - 16.0, control.top() + control.height() / 2.0, c.faint);
                }
                Kind::Either { options, at } => {
                    canvas.shape(control, 7.0, shade(c.button), c.button_edge, 1.0);
                    let half = control.width() / 2.0;
                    for (i, (text, _)) in options.iter().enumerate() {
                        let part = place(control.left() + i as f32 * half, control.top(), half, control.height());
                        if i == *at {
                            canvas.shape(part, 7.0, c.indigo, c.indigo, 1.0);
                        }
                        canvas.text(text, part, 13.0, if i == *at { c.on_main } else { c.text }, Side::Middle);
                    }
                }
            }
        }
        if let Some((at, mark)) = self.open {
            let (list, options) = (self.list(at), self.options(at).cloned().unwrap_or_default());
            canvas.shape(place(list.left() - 1.0, list.top() + 1.0, list.width() + 2.0, list.height() + 2.0), 10.0, c.line, c.line, 1.0);
            canvas.shape(list, 9.0, c.back, c.button_edge, 1.0);
            for (i, (text, _)) in options.iter().enumerate() {
                let r = Panel::option(list, i, &options);
                if i + 1 == options.len() && Panel::has_line(&options) {
                    canvas.line(list.left() + 10.0, list.right() - 10.0, r.top() - 2.5, c.line);
                }
                let color = if i == mark { c.on_main } else { c.text };
                if i == mark {
                    canvas.shape(place(r.left(), r.top() + 1.0, r.width(), r.height() - 2.0), 6.0, c.indigo, c.indigo, 0.0);
                }
                if self.setting(at).is_some_and(|s| s.has(i)) {
                    canvas.tick(r.left() + 15.0, r.top() + r.height() / 2.0, color);
                }
                canvas.text(text, place(r.left() + 28.0, r.top(), r.width() - 36.0, r.height()), 13.0, color, Side::Left);
            }
        }
        canvas.part(size, self.scroll, c.back)
    }
}

fn holds(r: Rect, x: f32, y: f32) -> bool {
    x >= r.left() && x < r.right() && y >= r.top() && y < r.bottom()
}
