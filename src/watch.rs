//! Watches the sessions, decides when to call the user, and fills the menu.
use crate::cat::Look;
use crate::core::{Local, Place, QUIET, Session, Status, Store, how_long, now, overall, safe_id, shorten};
use crate::link::{Link, Presence};
use crate::panel::{Kind, Section, Setting};
use crate::phone::{Keys, Message};
use crate::platform;
use crate::settings::*;
use crate::sounds;
use crate::{VERSION, version_text};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime};

/// Something the user chose in the menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Open(String),
    Flip(&'static str),
    /// The setting that turns this sound on, the setting that holds its name, and the choice: None is silence.
    Sound(&'static str, &'static str, Option<String>),
    SoundFolder,
    /// Turns a setting on or off.
    Set(&'static str, bool),
    /// Sets the hour at which quiet hours begin or end.
    Hour(&'static str, u32),
    /// Quiet hours don't count for this project, or do again.
    Except(String),
    /// Calls again, although it is still quiet hours.
    EndQuiet,
    Settings,
    SetUpPhone,
    /// How two computers find each other.
    Connect,
    AskDisconnect(String),
    /// Asks GitHub for a newer version, or offers the one that was found.
    LookForUpdate,
    Update,
    /// No calls for an hour, or calls again.
    Mute,
    StartAtLogin,
    Remove,
    /// Add the hooks to Claude Code's settings.
    SetUp,
    Quit,
}

/// One line of the menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Label(String),
    Row(Row),
    /// Many sessions that need nothing from the user, folded into one line.
    More { text: String, look: Look, rows: Vec<Row> },
    Line,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub text: String,
    /// What a session is doing, and for how long. Each system has its own way to show this more quietly.
    pub detail: String,
    pub time: String,
    pub look: Option<Look>,
    pub checked: Option<bool>,
    pub action: Action,
}

impl Row {
    /// The detail and the time as one text.
    pub fn more(&self) -> String {
        if self.time.is_empty() { self.detail.clone() } else { format!("{}, {}", self.detail, self.time) }
    }
}

fn plain(text: impl Into<String>, action: Action) -> Row {
    Row { text: text.into(), detail: String::new(), time: String::new(), look: None, checked: None, action }
}
fn row(text: impl Into<String>, action: Action) -> Item {
    Item::Row(plain(text, action))
}

/// Where a click on a session leads.
#[derive(Debug, PartialEq)]
pub enum Way {
    /// It is open on this computer: bring its window forward. Opening it a second time could lose messages.
    Show(Place),
    /// Its program has gone: continue the conversation.
    Resume(Place, String),
    /// It runs on another computer with Remote Control on, which gave it this ID.
    Link(String),
    /// It is on another computer, and there is no way in yet. The flag says that it is closed there.
    Elsewhere(String, bool),
}

/// A call to the user.
pub struct Alert {
    pub title: String,
    pub body: String,
    /// The sound to play, if the user wants one.
    pub sound: Option<String>,
    pub notify: bool,
}

/// Seconds since the app started, by a clock that nobody can change.
fn ticks() -> f64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_secs_f64()
}

struct Entered {
    status: Status,
    /// The error or the question: another one is something new, also while the status stays the same.
    reason: String,
    /// In ticks.
    since: f64,
    alerted: bool,
    /// How often the user was called again.
    repeats: usize,
    told_quiet: bool,
}

impl Entered {
    fn new(status: Status, reason: &str, alerted: bool) -> Entered {
        Entered { status, reason: reason.into(), since: ticks(), alerted, repeats: 0, told_quiet: false }
    }
}

/// A computer that was there, and isn't now.
struct Lost {
    since: f64,
    told: bool,
}

/// What to tell the user, before it is decided how.
#[derive(Clone)]
struct Call {
    /// The session and the status that this is about. Old news is dropped.
    about: Option<(String, Status)>,
    /// It is more than "done".
    is_urgent: bool,
    title: String,
    body: String,
    /// The same without Claude's question.
    plain: String,
    /// It is about a usage limit that is over.
    is_limit: bool,
    /// It comes in quiet hours too.
    is_exempt: bool,
    /// The session's address, for the phone.
    link: String,
    /// The user has the session in front, so only the phone may need this, once they have left.
    is_watched: bool,
    /// In ticks.
    made: f64,
}

/// A computer calls the phone only for so long after something was done.
const STALE: f64 = 180.0;

/// Calls that come this soon after one another are put together.
const TOGETHER: f64 = 5.0;
/// With more sessions than this, those that need nothing are folded.
const FOLD: usize = 10;

/// When to call again for a session that still waits.
const AGAIN: [f64; 2] = [300.0, 900.0];
/// A short break in the network is nothing to call about.
const LOST: f64 = 120.0;
const MUTE: f64 = 3600.0;
/// How much of a question fits in the list.
const IN_LIST: usize = 64;

/// What is known about newer versions.
#[derive(Clone, Debug, Default)]
pub struct Updates {
    pub newer: Option<String>,
    pub note: String,
    pub is_wrong: bool,
}

pub struct Watch {
    store: Arc<Store>,
    settings: Arc<Settings>,
    link: Arc<Link>,
    sessions: Vec<Session>,
    /// When each session got its status, so that each change alerts once.
    entered: HashMap<String, Entered>,
    /// The other computers: None while they are there.
    lost: HashMap<String, Option<Lost>>,
    waiting: Vec<Call>,
    /// When the user was last called, in ticks.
    called: f64,
    /// The same for the phone, which is called when the user is at no computer.
    for_phone: Vec<Call>,
    phoned: f64,
    changed: Option<SystemTime>,
    news: String,
    /// It was quiet hours at the last look.
    was_quiet: bool,
    clock: fn() -> Local,
    pub status: Status,
    /// None when this copy can't update itself.
    pub updates: Option<Updates>,
    /// Claude Code doesn't report to this app yet.
    pub needs_set_up: bool,
}

impl Watch {
    pub fn new(store: Arc<Store>, settings: Arc<Settings>, link: Arc<Link>) -> Watch {
        let mut watch = Watch { store, settings, link, sessions: vec![], entered: HashMap::new(), lost: HashMap::new(), waiting: vec![], called: -TOGETHER, for_phone: vec![], phoned: -TOGETHER, changed: None, news: String::new(), was_quiet: false, clock: platform::local_time, status: Status::Idle, updates: None, needs_set_up: false };
        watch.look(true, true);
        watch
    }

    /// Another computer's sessions can't be working or waiting as far as we know while it can't be reached.
    fn is_unknown(&self, s: &Session) -> bool {
        !s.is_here() && s.status() != Status::Done && !self.link.devices.is_online(&s.machine)
    }
    fn shown_status(&self, s: &Session) -> Status {
        if self.is_unknown(s) { Status::Idle } else { s.status() }
    }

    /// Runs twice a second. Returns the calls to make now.
    pub fn look(&mut self, first: bool, thorough: bool) -> Vec<Alert> {
        let changed = self.store.changed();
        // Files written in the same instant as the last look are read again next time.
        let fresh = changed.is_none_or(|c| c.elapsed().map_or(true, |e| e < Duration::from_secs(2)));
        if first || thorough || fresh || changed != self.changed {
            self.changed = changed;
            self.sessions = self.store.visible();
            // The computers that this one calls hear about changes at once.
            let mut news: Vec<String> = self.sessions.iter().filter(|s| s.is_here() || s.seen).map(|s| format!("{} {} {} {} {}", s.key(), s.label(), s.event_time, s.seen, s.remote)).collect();
            news.sort();
            let news = news.join("\n");
            if news != self.news {
                self.news = news;
                if !first {
                    self.link.hurry();
                }
            }
        }
        let alerts = self.alerts(first);
        self.status = overall(self.sessions.iter().map(|s| self.shown_status(s)), self.settings.flag(FINISHED_FIRST));
        alerts
    }

    fn alerts(&mut self, first: bool) -> Vec<Alert> {
        let mut calls: Vec<Call> = vec![];
        let mut entered = std::mem::take(&mut self.entered);
        entered.retain(|key, _| self.sessions.iter().any(|s| s.key() == *key));
        let for_others = self.settings.flag(SOUNDS_FOR_OTHERS);
        let (is_quiet, exempt) = (self.quiet_for().is_some(), self.settings.names(QUIET_EXCEPT));
        let is_morning = std::mem::replace(&mut self.was_quiet, is_quiet) && !is_quiet && !first && self.settings.flag(CALL_AGAIN);
        for s in &self.sessions {
            let is_unknown = self.is_unknown(s);
            let state = entered.entry(s.key()).or_insert(Entered::new(Status::Idle, "", true));
            let reason = if s.error.is_empty() { &s.question } else { &s.error };
            if state.status != s.status() || state.reason != *reason {
                *state = Entered::new(s.status(), reason, first);
            }
            let waited = ticks() - state.since;
            let mut is_watched = false;
            let link = if s.remote.is_empty() { String::new() } else { format!("https://claude.ai/code/{}", s.remote) };
            let is_exempt = exempt.contains(&s.project);
            let mut call = |is_urgent, body: String, is_watched| {
                if s.is_here() || for_others {
                    let plain = if s.question.is_empty() || !body.contains(&s.question) { body.clone() } else { format!("Claude {}.", s.wish()) };
                    calls.push(Call { about: Some((s.key(), s.status())), is_urgent, title: self.title(s), body, plain, is_limit: s.can_go_on(), is_exempt, link: link.clone(), is_watched, made: ticks() });
                }
            };
            let silent = s.quiet(now()).filter(|_| !is_unknown);
            if silent.is_none() {
                state.told_quiet = false;
            } else if !std::mem::replace(&mut state.told_quiet, true) && !first {
                call(true, format!("Nothing has happened for {}. Claude may be stuck.", how_long(QUIET)), false);
            }
            // Wait a second, because some requests are answered at once by a rule.
            if !state.alerted && waited >= 1.0 {
                state.alerted = true;
                if matches!(s.status(), Status::Needs | Status::Done) || s.can_go_on() {
                    is_watched = self.is_watched(s);
                }
                match s.status() {
                    Status::Needs if s.failed() => call(true, if s.error == "gone" { "Claude Code quit unexpectedly.".into() } else { format!("Claude stopped: {}.", self.trouble(s)) }, is_watched),
                    Status::Needs if s.can_go_on() => call(true, "The usage limit has reset. Press Enter in the session to continue.".into(), is_watched),
                    Status::Needs if !s.question.is_empty() => call(true, format!("Claude asks: {}", s.question), is_watched),
                    Status::Needs if s.wish() == Status::Needs.word() => call(true, "Claude needs you.".into(), is_watched),
                    Status::Needs => call(true, format!("Claude {}.", s.wish()), is_watched),
                    Status::Done if s.can_go_on() => call(false, "The usage limit has reset. Claude can continue.".into(), is_watched),
                    Status::Done => call(false, "Claude is done.".into(), is_watched),
                    Status::Working if s.can_go_on() => call(false, "The usage limit has reset. Claude is working again.".into(), is_watched),
                    _ => {}
                }
            } else if is_morning && s.status() == Status::Needs && !is_unknown && !is_exempt {
                call(true, if s.failed() { format!("Claude stopped: {}.", self.trouble(s)) } else { format!("Claude is still waiting for you, for {} now.", how_long(waited)) }, false);
            } else if s.status() == Status::Needs && !s.failed() && !is_unknown && AGAIN.get(state.repeats).is_some_and(|t| waited >= *t) {
                state.repeats += 1;
                if self.settings.flag(CALL_AGAIN) {
                    call(true, format!("Claude is still waiting for you, for {} now.", how_long(waited)), false);
                }
            }
        }
        self.entered = entered;
        for (name, body) in self.lost_computers(|| platform::tailscale_address().is_some()) {
            if for_others {
                calls.push(Call { about: None, is_urgent: true, title: name, plain: body.clone(), body, is_limit: false, is_exempt: false, link: String::new(), is_watched: false, made: ticks() });
            }
        }
        for call in calls.iter().filter(|c| c.is_urgent || !c.is_watched) {
            self.for_phone.retain(|c| c.about.is_none() || c.about != call.about); // a reminder replaces the first call
            self.for_phone.push(call.clone());
        }
        self.waiting.extend(calls.into_iter().filter(|c| !c.is_watched));
        self.put_together().into_iter().collect()
    }

    /// One call for everything that is new. The first comes at once, and what follows closely is gathered.
    fn put_together(&mut self) -> Option<Alert> {
        let (is_muted, is_quiet) = (self.muted_for().is_some(), self.quiet_for().is_some());
        self.waiting.retain(|c| !is_muted && (!is_quiet || c.is_exempt));
        if self.waiting.is_empty() || ticks() - self.called < TOGETHER {
            return None;
        }
        let waiting = std::mem::take(&mut self.waiting);
        let (urgent, done): (Vec<Call>, Vec<Call>) = waiting.into_iter().filter(|c| self.is_news(c)).partition(|c| c.is_urgent);
        if urgent.is_empty() && done.is_empty() {
            return None;
        }
        self.called = ticks();
        let sound = [(&urgent, SOUND_NEEDS, NEEDS_SOUND), (&done, SOUND_DONE, DONE_SOUND)].into_iter()
            .find(|(calls, on, _)| !calls.is_empty() && self.settings.flag(on)).map(|(_, _, sound)| self.settings.text(sound));
        let (title, body) = as_one(&urgent, &done);
        Some(Alert { title, body, sound, notify: self.settings.flag(NOTIFY) })
    }

    /// Whether the session still is as the call says.
    fn is_news(&self, c: &Call) -> bool {
        c.about.as_ref().is_none_or(|(key, status)| self.sessions.iter().any(|s| s.key() == *key && s.status() == *status))
    }

    pub fn phone_keys(&self) -> Option<Keys> {
        Keys::new(&self.settings.text(PHONE_USER), &self.settings.text(PHONE_APP))
    }
    fn calls_phone(&self) -> bool {
        self.settings.flag(PHONE) && self.settings.text(PHONE_PROBLEM).is_empty() && self.phone_keys().is_some()
    }

    /// What to send to the phone now. Calls wait until the user is at none of the computers.
    pub fn phone(&mut self, is_used: bool) -> Option<Message> {
        let calls_phone = self.calls_phone();
        self.link.set_presence(Presence { is_used, calls_phone });
        let devices = &self.link.devices;
        let mut kept = std::mem::take(&mut self.for_phone);
        if !calls_phone || self.muted_for().is_some() {
            return None;
        }
        let is_quiet = self.quiet_for().is_some();
        kept.retain(|c| {
            // Another computer that calls the phone itself does so for its own sessions.
            let elsewhere = c.about.as_ref().and_then(|a| a.0.split_once('/')).is_some_and(|(m, _)| !m.is_empty() && devices.presence(m).calls_phone);
            !elsewhere && (!is_quiet || c.is_exempt) && self.is_news(c) && (c.is_urgent || ticks() - c.made < STALE)
        });
        let is_there = is_used || devices.names().iter().any(|n| devices.presence(n).is_used);
        if is_there || kept.is_empty() || ticks() - self.phoned < TOGETHER {
            self.for_phone = kept;
            return None;
        }
        self.phoned = ticks();
        if !self.settings.flag(PHONE_QUESTIONS) {
            kept.iter_mut().for_each(|c| c.body.clone_from(&c.plain));
        }
        let (urgent, done): (Vec<Call>, Vec<Call>) = kept.into_iter().partition(|c| c.is_urgent);
        let link = match (urgent.as_slice(), done.as_slice()) {
            ([c], []) | ([], [c]) => c.link.clone(),
            _ => String::new(),
        };
        let is_urgent = !urgent.is_empty();
        if self.settings.flag(PHONE_NAMES) {
            let (title, body) = as_one(&urgent, &done);
            return Some(Message { title, body, is_urgent, link });
        }
        let body = if is_urgent { count(urgent.len(), "needs you", "need you") } else { good_news(&done) };
        Some(Message { title: "Pspsps".into(), body: format!("{body}."), is_urgent, link: String::new() })
    }

    /// Computers that went away while Claude was working there. Each is told once.
    fn lost_computers(&mut self, is_network_here: impl Fn() -> bool) -> Vec<(String, String)> {
        let devices = &self.link.devices;
        let names = devices.names();
        self.lost.retain(|name, _| names.contains(name));
        let mut found = vec![];
        for name in names {
            if devices.is_online(&name) {
                self.lost.insert(name, None);
                continue;
            }
            // One that wasn't there since this app started is not lost.
            let Some(state) = self.lost.get_mut(&name) else { continue };
            let lost = state.get_or_insert(Lost { since: ticks(), told: false });
            let working = self.sessions.iter().filter(|s| s.machine == name && s.status() == Status::Working).count();
            if lost.told || ticks() - lost.since < LOST {
                continue;
            }
            lost.told = true;
            // Without Tailscale here, it is this computer that is away.
            if working > 0 && !devices.is_refused(&name) && is_network_here() {
                let what = if working == 1 { "a session was".into() } else { format!("{working} sessions were") };
                found.push((name, format!("This computer can't be reached any more, and {what} still working there.")));
            }
        }
        found
    }

    /// Whether the session's own window is in front of a user who is there.
    fn is_watched(&self, s: &Session) -> bool {
        let others: Vec<&Place> = self.sessions.iter().filter(|o| o.is_here() && !o.closed && o.id != s.id).map(|o| &o.place).collect();
        s.is_here() && !s.closed && platform::is_in_front(&s.place, &others)
    }

    /// How many seconds the calls stay off.
    fn muted_for(&self) -> Option<f64> {
        // Not more than an hour, in case the clock was changed.
        Some(self.settings.number(MUTED_UNTIL) - now()).filter(|left| *left > 0.0 && *left <= MUTE + 1.0)
    }
    pub fn mute(&self) {
        let until = if self.muted_for().is_some() { 0.0 } else { now() + MUTE };
        self.settings.set(MUTED_UNTIL, until);
    }

    /// How many seconds quiet hours still last, if it is quiet now.
    fn quiet_for(&self) -> Option<f64> {
        if !self.settings.flag(QUIET_HOURS) {
            return None;
        }
        let left = quiet_left(self.settings.number(QUIET_FROM) as i64, self.settings.number(QUIET_UNTIL) as i64, (self.clock)().seconds)?;
        let off = self.settings.number(QUIET_OFF) - now();
        (!(0.0..=86400.0).contains(&off)).then_some(left)
    }
    pub fn end_quiet(&mut self) {
        if let Some(left) = self.quiet_for() {
            self.settings.set(QUIET_OFF, now() + left);
            self.was_quiet = false; // the user is here, so nothing has to be repeated
        }
    }

    /// Why a session stopped, and when a usage limit lets it go on.
    fn trouble(&self, s: &Session) -> String {
        match s.limit(now()) {
            Some(limit) if s.error == "rate_limit" => limit,
            _ => s.why().into(),
        }
    }

    /// The name that the user gave the session, or its folder. Two that would look the same get something more.
    fn title(&self, s: &Session) -> String {
        let base = |s: &Session| if !s.name.is_empty() { s.name.clone() } else if s.project.is_empty() { "Session".into() } else { s.project.clone() };
        let mut name = base(s);
        let mut twins: Vec<&Session> = self.sessions.iter().filter(|o| o.machine == s.machine && base(o) == name).collect();
        if twins.len() > 1 {
            twins.sort_by(|a, b| a.id.cmp(&b.id));
            let is_same = |o: &&&Session| o.topic == s.topic;
            if !s.topic.is_empty() && twins.iter().filter(is_same).count() == 1 {
                name = format!("{name} “{}”", s.topic);
            } else if let Some(at) = twins.iter().position(|o| o.id == s.id) {
                name = format!("{name} {}", at + 1);
            }
        }
        if s.is_here() { name } else { format!("{name} on {}", s.machine) }
    }

    /// What the menu says about a session: what it is doing, and for how long.
    fn describe(&self, s: &Session) -> (String, String) {
        if self.is_unknown(s) {
            return (if s.status() == Status::Working { "lost contact while working" } else { "can't be reached" }.into(), String::new());
        }
        let now = now();
        let time = Some(s.clock()).filter(|t| *t > 0.0).map(|t| how_long(now - t)).unwrap_or_default();
        let closed = if s.closed { ", closed" } else { "" };
        if let Some(limit) = s.limit(now).filter(|_| s.status() == Status::Idle || s.error == "rate_limit") {
            return (format!("{} ({limit})", if s.failed() { "stopped" } else { "paused" }), String::new());
        }
        match s.status() {
            Status::Needs if !s.question.is_empty() => (format!("asks “{}”", shorten(&s.question, IN_LIST)), time),
            Status::Idle if s.closed => ("closed".into(), String::new()),
            Status::Idle => (s.label(), String::new()),
            Status::Done if !time.is_empty() => (s.label() + closed, format!("{time} ago")),
            Status::Done => (s.label() + closed, String::new()),
            Status::Working => match s.quiet(now) {
                Some(silent) => (format!("working, but silent for {}", how_long(silent)), time),
                None => (s.label(), time),
            },
            Status::Needs => (s.label(), time),
        }
    }

    pub fn summary(&self) -> String {
        if self.sessions.is_empty() {
            return "No Claude Code sessions".into();
        }
        let is_over = |s: &&Session| s.closed && s.status() == Status::Idle;
        let over = self.sessions.iter().filter(is_over).count();
        let mut parts: Vec<String> = ORDER.iter().filter_map(|wanted| {
            let count = self.sessions.iter().filter(|s| self.shown_status(s) == *wanted && !is_over(s)).count();
            let word = if *wanted == Status::Needs && count > 1 { "need you" } else { wanted.word() };
            (count > 0).then(|| format!("{count} {word}"))
        }).collect();
        if over > 0 {
            parts.push(format!("{over} closed"));
        }
        if self.muted_for().is_some() {
            parts.push("muted".into());
        } else if self.quiet_for().is_some() {
            parts.push("quiet hours".into());
        }
        parts.join(", ")
    }

    /// The menu as it is now, and the sessions that it lists.
    /// The sessions come first, and nothing hides a level deeper: everything else is in the settings window.
    pub fn menu(&self) -> (Vec<Item>, Vec<Session>) {
        let cat = self.settings.flag(CAT);
        let mut shown = self.sessions.clone();
        // Who waits longest comes first. The others start with what is new.
        let wait = |s: &Session| if self.shown_status(s) == Status::Needs && s.clock() > 0.0 { s.clock() } else { f64::MAX };
        shown.sort_by(|a, b| {
            let rank = |s| (std::cmp::Reverse(self.shown_status(s)), s.closed);
            rank(a).cmp(&rank(b)).then(wait(a).total_cmp(&wait(b)))
        });
        let mut items = vec![];
        if self.needs_set_up {
            items.extend([row("Connect to Claude Code…", Action::SetUp), Item::Line]);
        }
        if shown.is_empty() {
            items.push(Item::Label("No Claude Code sessions".into()));
        }
        let line = |s: &Session| {
            let (detail, time) = self.describe(s);
            let look = Some(Look { failed: s.failed(), ..Look::still(self.shown_status(s), cat) });
            Row { text: self.title(s), detail, time, look, checked: None, action: Action::Open(s.key()) }
        };
        let folds = shown.len() > FOLD;
        let fold_of = |s: &Session| if folds { self.calm(s) } else { None };
        items.extend(shown.iter().filter(|s| fold_of(s).is_none()).map(|s| Item::Row(line(s))));
        for (word, status) in [("working", Status::Working), ("idle", Status::Idle), ("closed", Status::Idle)] {
            let mut rows: Vec<Row> = shown.iter().filter(|s| fold_of(s) == Some(word)).map(line).collect();
            match rows.len() {
                0 => {}
                1 => items.push(Item::Row(rows.remove(0))),
                n => items.push(Item::More { text: format!("{n} {word}"), look: Look::still(status, cat), rows }),
            }
        }
        // A connection is only worth a line when it is broken.
        for name in self.link.devices.names() {
            if let Some(state) = self.trouble_with(&name) {
                items.push(row(format!("{name} {state}"), Action::Settings));
            }
        }
        if self.settings.flag(PHONE) && !self.settings.text(PHONE_PROBLEM).is_empty() {
            items.push(row("Your phone can't be called", Action::Settings));
        }
        // The same news for every computer that is behind, and once if it is this one.
        let versions: Vec<_> = self.link.devices.names().into_iter().filter_map(|n| self.link.devices.version(&n).map(|v| (n, v))).collect();
        if let Some(new) = self.updates.as_ref().and_then(|u| u.newer.as_ref()) {
            items.push(row(format!("Update to Pspsps {new}…"), Action::Update));
        } else if let Some(new) = self.newer_elsewhere() {
            items.push(row(format!("This computer needs Pspsps {}", version_text(new)), Action::Settings));
        }
        for (name, _) in versions.iter().filter(|v| v.1 < Some(VERSION)) {
            items.push(row(format!("{name} needs Pspsps {}", version_text(VERSION)), Action::Settings));
        }
        items.push(Item::Line);
        items.push(match self.muted_for() {
            None if self.quiet_for().is_some() => Item::Row(Row { checked: Some(true), ..plain(format!("Quiet until {}", hour(self.settings.number(QUIET_UNTIL) as u32)), Action::EndQuiet) }),
            Some(left) => Item::Row(Row { checked: Some(true), ..plain(format!("Muted for {} min", (left / 60.0).ceil()), Action::Mute) }),
            None => row("Mute for an Hour", Action::Mute),
        });
        items.push(row("Settings…", Action::Settings));
        items.push(Item::Line);
        items.push(row("Quit Pspsps", Action::Quit));
        (items, shown)
    }

    /// The word for a session that needs nothing from the user, or None when it should always be in view.
    fn calm(&self, s: &Session) -> Option<&'static str> {
        match s.status() {
            Status::Needs | Status::Done if !self.is_unknown(s) => None,
            Status::Working if self.is_unknown(s) || s.quiet(now()).is_some() => None, // something may be wrong
            Status::Working => Some("working"),
            _ if s.closed => Some("closed"),
            _ => Some("idle"),
        }
    }

    /// A newer version that a connected computer has.
    pub fn newer_elsewhere(&self) -> Option<crate::Version> {
        let devices = &self.link.devices;
        devices.names().iter().filter_map(|n| devices.version(n).flatten()).max().filter(|v| *v > VERSION)
    }

    fn trouble_with(&self, name: &str) -> Option<&'static str> {
        let devices = &self.link.devices;
        if devices.is_refused(name) {
            Some("ended the connection")
        } else if !devices.is_online(name) && ticks() > 60.0 {
            Some("can't be reached") // it had a minute to answer
        } else {
            None
        }
    }

    /// The settings window, in the user's words and in the order in which people look for things.
    pub fn sections(&self) -> Vec<Section> {
        let switch = |label: &str, key| Setting::new(label, Kind::Switch(self.settings.flag(key), Action::Flip(key)));
        let either = |label: &str, key, yes: &str, no: &str| {
            let options = vec![(yes.to_owned(), Action::Set(key, true)), (no.to_owned(), Action::Set(key, false))];
            Setting::new(label, Kind::Either { options, at: usize::from(!self.settings.flag(key)) })
        };
        let devices = &self.link.devices;
        let mut computers: Vec<Setting> = devices.names().into_iter().map(|name| {
            let trouble = self.trouble_with(&name);
            let state = trouble.unwrap_or(if devices.is_online(&name) { "connected" } else { "connecting" });
            let version = match devices.version(&name) {
                Some(None) => ", with an older Pspsps".into(),
                Some(Some(v)) if v < VERSION => format!(", with the older Pspsps {}", version_text(v)),
                Some(Some(v)) if v > VERSION => format!(", with the newer Pspsps {}", version_text(v)),
                _ => String::new(),
            };
            Setting { note: format!("{state}{version}"), is_wrong: trouble.is_some(), ..Setting::new(&name, Kind::Button("Disconnect…", Action::AskDisconnect(name.clone()))) }
        }).collect();
        let label = if computers.is_empty() { "See another computer's sessions here" } else { "Connect another computer" };
        if !computers.is_empty() {
            computers.push(switch("Show this computer's questions there", SHARE_QUESTIONS));
        }
        computers.push(Setting::new(label, Kind::Button("Connect…", Action::Connect)));
        vec![
            Section { title: "Alerts", settings: vec![
                self.sound_choice("When Claude needs me", SOUND_NEEDS, NEEDS_SOUND),
                self.sound_choice("When Claude is done", SOUND_DONE, DONE_SOUND),
                switch("Remind me after 5 and 15 minutes", CALL_AGAIN),
                switch("Show a notification too", NOTIFY),
                switch("Include other computers", SOUNDS_FOR_OTHERS),
            ] },
            Section { title: "Quiet hours", settings: self.quiet_settings() },
            Section { title: "Phone", settings: self.phone_settings() },
            Section { title: "Look", settings: vec![
                either("Show as", CAT, "Cat", "Circle"),
                switch("Pulse while Claude works", PULSE),
                either("When sessions differ, show", FINISHED_FIRST, "Done", "Working"),
            ] },
            Section { title: "Computers", settings: computers },
            Section { title: "General", settings: self.general_settings() },
        ]
    }

    fn general_settings(&self) -> Vec<Setting> {
        let switch = |label: &str, key| Setting::new(label, Kind::Switch(self.settings.flag(key), Action::Flip(key)));
        let own = format!("Pspsps {}", env!("CARGO_PKG_VERSION"));
        let mut all = vec![Setting::new(if cfg!(windows) { "Start with Windows" } else { "Start at login" }, Kind::Switch(platform::starts_at_login(), Action::StartAtLogin))];
        let Some(updates) = &self.updates else {
            all.push(Setting::new(&own, Kind::Button("Remove…", Action::Remove)));
            return all;
        };
        all.push(switch("Look for updates every day", LOOK_FOR_UPDATES));
        if self.settings.flag(LOOK_FOR_UPDATES) {
            all.push(switch("Install updates without asking", INSTALL_UPDATES));
        }
        let button = if updates.newer.is_some() { Kind::Button("Update…", Action::Update) } else { Kind::Button("Look Now", Action::LookForUpdate) };
        all.push(Setting { note: updates.note.clone(), is_wrong: updates.is_wrong, ..Setting::new(&own, button) });
        all.push(Setting::new("Remove Pspsps from this computer", Kind::Button("Remove…", Action::Remove)));
        all
    }

    fn phone_settings(&self) -> Vec<Setting> {
        const LABEL: &str = "Call my phone when I'm away";
        if self.phone_keys().is_none() {
            return vec![Setting::new(LABEL, Kind::Button("Set up…", Action::SetUpPhone))];
        }
        let problem = self.settings.text(PHONE_PROBLEM);
        let is_wrong = !problem.is_empty();
        let note = if is_wrong { problem } else if self.settings.flag(PHONE) { "connected".into() } else { "off".into() };
        let mut all = vec![
            Setting::new(LABEL, Kind::Switch(self.settings.flag(PHONE), Action::Flip(PHONE))),
            Setting::new("Include names and details", Kind::Switch(self.settings.flag(PHONE_NAMES), Action::Flip(PHONE_NAMES))),
        ];
        if self.settings.flag(PHONE_NAMES) {
            all.push(Setting::new("Include Claude's questions", Kind::Switch(self.settings.flag(PHONE_QUESTIONS), Action::Flip(PHONE_QUESTIONS))));
        }
        all.push(Setting { note, is_wrong, ..Setting::new("Pushover", Kind::Button("Change…", Action::SetUpPhone)) });
        all
    }

    fn quiet_settings(&self) -> Vec<Setting> {
        let is_on = self.settings.flag(QUIET_HOURS);
        let mut all = vec![Setting::new("No sounds or calls at night", Kind::Switch(is_on, Action::Flip(QUIET_HOURS)))];
        if !is_on {
            return all;
        }
        for (label, key, hours) in [("From", QUIET_FROM, [18, 19, 20, 21, 22, 23, 0, 1, 2, 3]), ("Until", QUIET_UNTIL, [4, 5, 6, 7, 8, 9, 10, 11, 12, 13])] {
            let at = hours.iter().position(|h| f64::from(*h) == self.settings.number(key));
            all.push(Setting::new(label, Kind::Choice { options: hours.map(|h| (hour(h), Action::Hour(key, h))).into(), at }));
        }
        let chosen = self.settings.names(QUIET_EXCEPT);
        let mut names = chosen.clone();
        for s in self.sessions.iter().filter(|s| !s.project.is_empty()) {
            if names.len() < 10 && !names.contains(&s.project) {
                names.push(s.project.clone());
            }
        }
        if !names.is_empty() {
            names.sort_by_key(|n| n.to_lowercase());
            let text = match chosen.as_slice() {
                [] => "None".into(),
                [one] => one.clone(),
                many => format!("{} projects", many.len()),
            };
            let on = names.iter().map(|n| chosen.contains(n)).collect();
            all.push(Setting::new("Except these projects", Kind::Several { options: names.into_iter().map(|n| (n.clone(), Action::Except(n))).collect(), on, text }));
        }
        all
    }

    fn sound_choice(&self, label: &str, on: &'static str, key: &'static str) -> Setting {
        let root = &self.store.root;
        let chosen = self.settings.flag(on).then(|| sounds::known(root, &self.settings.text(key)));
        let mut names: Vec<Option<String>> = sounds::names(root).into_iter().map(Some).collect();
        if chosen.is_some() && !names.contains(&chosen) {
            names.push(chosen.clone()); // one from the system, chosen in an earlier version
        }
        names.push(None);
        let at = names.iter().position(|n| *n == chosen);
        let mut options: Vec<(String, Action)> = names.into_iter().map(|n| (n.clone().unwrap_or("No sound".into()), Action::Sound(on, key, n))).collect();
        options.push(("Add your own…".into(), Action::SoundFolder));
        Setting::new(label, Kind::Choice { options, at })
    }


    /// Looking at the list is enough to turn green back to grey. Red stays.
    pub fn looked_at(&mut self, shown: &[Session]) {
        for s in shown.iter().filter(|s| s.base == Status::Done || s.failed()) {
            self.store.acknowledge(s, s.failed());
        }
    }

    /// The user clicked a session: it no longer needs a colour. Returns where to go.
    pub fn open(&mut self, key: &str, shown: &[Session]) -> Option<Way> {
        let s = shown.iter().find(|s| s.key() == key)?;
        self.store.acknowledge(s, true);
        // It may have been continued elsewhere since the menu opened.
        let newest = self.store.visible().into_iter().find(|s| s.key() == key);
        Some(way(newest.as_ref().unwrap_or(s), platform::is_alive))
    }
}

pub fn way(s: &Session, is_alive: impl Fn(&Place) -> bool) -> Way {
    if !s.is_here() {
        return if s.closed || s.remote.is_empty() { Way::Elsewhere(s.machine.clone(), s.closed) } else { Way::Link(s.remote.clone()) };
    }
    // The Claude app keeps its own list of sessions, and ends their programs when it likes.
    if s.place.entry.contains("desktop") {
        return Way::Show(s.place.clone());
    }
    // When it isn't certain that the program has gone, never open the session a second time.
    let has_gone = s.closed || (s.place.pid > 0 && !is_alive(&s.place));
    match safe_id(&s.id) {
        id if has_gone && !id.is_empty() => Way::Resume(s.place.clone(), id),
        _ => Way::Show(s.place.clone()),
    }
}

const ORDER: [Status; 4] = [Status::Needs, Status::Done, Status::Working, Status::Idle];

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 session {one}") } else { format!("{n} sessions {many}") }
}

/// The seconds left of the quiet hours, if this time of the day is among them.
fn quiet_left(from: i64, until: i64, seconds: i64) -> Option<f64> {
    let now = seconds / 3600;
    let is_quiet = if from <= until { (from..until).contains(&now) } else { now >= from || now < until };
    is_quiet.then(|| (until * 3600 - seconds).rem_euclid(86400) as f64)
}

fn hour(h: u32) -> String {
    match h {
        0 => "Midnight".into(),
        12 => "Noon".into(),
        h => format!("{} {}", h % 12, if h < 12 { "AM" } else { "PM" }),
    }
}

/// A title for calls that ask nothing of the user.
fn good_news(calls: &[Call]) -> String {
    match calls.iter().filter(|c| c.is_limit).count() {
        0 => count(calls.len(), "is done", "are done"),
        n if n == calls.len() => "The usage limit has reset".into(),
        _ => count(calls.len(), "has news", "have news"),
    }
}

/// The title and the text for everything that is new.
fn as_one(urgent: &[Call], done: &[Call]) -> (String, String) {
    match (urgent, done) {
        ([c], []) | ([], [c]) => (c.title.clone(), c.body.clone()),
        (_, []) => (count(urgent.len(), "needs you", "need you"), some_names(urgent)),
        ([], _) => (good_news(done), some_names(done)),
        _ if done.iter().any(|c| c.is_limit) => (count(urgent.len(), "needs you", "need you"), some_names(urgent)),
        _ => (format!("{}, {} done", count(urgent.len(), "needs you", "need you"), done.len()), some_names(urgent)),
    }
}

fn some_names(calls: &[Call]) -> String {
    let names: Vec<&str> = calls.iter().map(|c| c.title.as_str()).collect();
    match names.as_slice() {
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
        _ => names.concat(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch(name: &str) -> Watch {
        let root = std::env::temp_dir().join(format!("pspsps-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (store, settings) = (Arc::new(Store::open(&root).unwrap()), Arc::new(Settings::open(&root)));
        let link = Link::new(store.clone(), settings.clone(), "here".into());
        Watch::new(store, settings, link)
    }
    fn send(w: &Watch, id: &str, name: &str, more: &str) {
        let event = crate::core::event_from_hook(&format!(r#"{{"session_id":"{id}","cwd":"/a/site","hook_event_name":"{name}"{more}}}"#), now()).unwrap();
        w.store.record(&event, &Place::default(), "");
    }
    /// What the user hears after this many more seconds.
    fn after(w: &mut Watch, seconds: f64) -> Vec<String> {
        for state in w.entered.values_mut() {
            state.since -= seconds;
        }
        w.called -= seconds;
        w.look(false, true).into_iter().map(|a| format!("{} | {} | {}", a.title, a.body, a.sound.unwrap_or_default())).collect()
    }

    #[test]
    fn calls_at_the_right_time() {
        let mut w = watch("calls");
        send(&w, "a", "UserPromptSubmit", r#","prompt":"Fix the login""#);
        assert!(after(&mut w, 0.0).is_empty());
        send(&w, "a", "PermissionRequest", r#","tool_name":"Bash","permission_mode":"default""#);
        assert!(after(&mut w, 0.0).is_empty(), "a rule may still answer it");
        assert_eq!(after(&mut w, 2.0), ["site | Claude wants to use Bash. | Pspsps"]);
        assert!(after(&mut w, 200.0).is_empty());
        assert_eq!(after(&mut w, 100.0), ["site | Claude is still waiting for you, for 5 min now. | Pspsps"]);
        assert!(after(&mut w, 300.0).is_empty());
        assert_eq!(after(&mut w, 300.0).len(), 1, "at 15 minutes");
        assert!(after(&mut w, 9000.0).is_empty(), "and then no more");

        // An answer that ends with a question is not done.
        send(&w, "a", "UserPromptSubmit", "");
        after(&mut w, 0.0);
        send(&w, "a", "Stop", r#","last_assistant_message":"Six commits are waiting.\n\nShould I push them?""#);
        after(&mut w, 0.0);
        assert_eq!(after(&mut w, 2.0), ["site | Claude asks: Should I push them? | Pspsps"]);

        w.mute();
        send(&w, "a", "Stop", "");
        after(&mut w, 0.0);
        assert!(after(&mut w, 2.0).is_empty(), "muted");
        assert!(w.menu().0.iter().any(|i| matches!(i, Item::Row(r) if r.text == "Muted for 60 min" && r.checked == Some(true))));
        w.mute();
        assert!(after(&mut w, 2.0).is_empty(), "what was missed doesn't come later");
        send(&w, "a", "UserPromptSubmit", "");
        after(&mut w, 0.0);
        send(&w, "a", "StopFailure", r#","error":"rate_limit""#);
        after(&mut w, 0.0);
        assert_eq!(after(&mut w, 2.0), ["site | Claude stopped: usage or rate limit. | Pspsps"]);
        assert!(after(&mut w, 400.0).is_empty(), "an error doesn't wait for an answer");

        // Claude Code dies while it waits: still red, but for a new reason.
        send(&w, "a", "UserPromptSubmit", "");
        send(&w, "a", "PermissionRequest", r#","tool_name":"Bash","permission_mode":"default""#);
        after(&mut w, 0.0);
        after(&mut w, 2.0);
        w.sessions[0].place.pid = 1;
        let gone = crate::core::prune(&w.sessions[0], now(), |_| false).unwrap();
        w.sessions[0] = gone;
        w.alerts(false);
        w.entered.values_mut().for_each(|e| e.since -= 2.0);
        w.called -= 10.0;
        assert_eq!(w.alerts(false)[0].body, "Claude Code quit unexpectedly.");
    }

    #[test]
    fn questions_are_shown_and_stay_here() {
        let mut w = watch("questions");
        w.link.devices.add("PC", "", "key", None).unwrap();
        send(&w, "a", "UserPromptSubmit", "");
        send(&w, "a", "PreToolUse", r#","tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Which  database?"},{"question":"Now?"}]}"#);
        after(&mut w, 0.0);
        assert_eq!(after(&mut w, 2.0), ["site | Claude asks: Which database? Now? | Pspsps"]);
        assert_eq!(w.describe(&w.sessions[0]).0, "asks “Which database? Now?”");
        assert!(!w.store.outgoing("PC", false).to_string().contains("database"));
        assert_eq!(w.store.outgoing("PC", true)["sessions"][0]["question"], "Which database? Now?");
        // The phone gets it only if the user wants that.
        for key in [PHONE_USER, PHONE_APP] {
            w.settings.set(key, "a1".repeat(15));
        }
        w.settings.set(PHONE, true);
        w.phoned -= 10.0;
        let kept = w.for_phone.clone();
        assert_eq!(w.phone(false).unwrap().body, "Claude has a question.");
        w.settings.set(PHONE_QUESTIONS, true);
        (w.for_phone, w.phoned) = (kept, w.phoned - 10.0);
        assert_eq!(w.phone(false).unwrap().body, "Claude asks: Which database? Now?");
        // Another question right after the first is something new.
        send(&w, "a", "Stop", r#","last_assistant_message":"Shall I go on?""#);
        after(&mut w, 0.0);
        assert_eq!(after(&mut w, 10.0), ["site | Claude asks: Shall I go on? | Pspsps"]);
        send(&w, "a", "PostToolUse", r#","tool_name":"Bash""#);
        after(&mut w, 0.0);
        assert!(w.sessions[0].question.is_empty() && w.sessions[0].status() == Status::Working);

        // From another computer.
        w.store.incoming(&serde_json::json!({"sessions": [{"id": "x", "project": "app", "base": "done", "needs": ["main/AskUserQuestion"], "eventTime": 1.0}]}), "PC");
        w.link.devices.note_answer("PC");
        w.look(false, true);
        let theirs = |w: &Watch| w.describe(w.sessions.iter().find(|s| !s.is_here()).unwrap()).0;
        assert_eq!(theirs(&w), "has a question");
        w.store.incoming(&serde_json::json!({"sessions": [{"id": "x", "project": "app", "base": "done", "needs": ["main/AskUserQuestion"], "eventTime": 1.0, "question": "Shall I?"}]}), "PC");
        w.look(false, true);
        assert_eq!(theirs(&w), "asks “Shall I?”", "as soon as the user allows it there");
    }

    #[test]
    fn quiet_at_night() {
        assert_eq!([(22, 7, 23), (22, 7, 3), (22, 7, 7), (22, 7, 12), (0, 7, 3), (1, 1, 1)].map(|(f, u, h)| quiet_left(f, u, h * 3600)),
            [Some(8.0 * 3600.0), Some(4.0 * 3600.0), None, None, Some(4.0 * 3600.0), None]);
        assert_eq!([0, 1, 11, 12, 13, 22].map(hour), ["Midnight", "1 AM", "11 AM", "Noon", "1 PM", "10 PM"]);
        let ask = r#","tool_name":"Bash","permission_mode":"default""#;
        let night = || Local { year: 2026, month: 12, day: 30, seconds: 23 * 3600 };
        let morning = || Local { year: 2026, month: 12, day: 31, seconds: 7 * 3600 };
        let mut w = watch("night");
        w.clock = night;
        let says = |w: &Watch, words: &str| w.menu().0.iter().any(|i| matches!(i, Item::Row(r) if r.text == words));
        assert!(says(&w, "Mute for an Hour") && w.sections().iter().any(|s| s.title == "Quiet hours" && s.settings.len() == 1), "off at first");
        w.settings.set(QUIET_HOURS, true);
        send(&w, "a", "PermissionRequest", ask);
        after(&mut w, 0.0);
        assert!(after(&mut w, 2.0).is_empty() && says(&w, "Quiet until 7 AM") && w.summary() == "1 needs you, quiet hours");
        // Chosen projects still call.
        w.settings.flip_name(QUIET_EXCEPT, "site");
        send(&w, "b", "PermissionRequest", ask);
        after(&mut w, 0.0);
        assert_eq!(after(&mut w, 2.0).len(), 1);
        w.settings.flip_name(QUIET_EXCEPT, "site");
        // In the morning, one call for what still waits.
        w.clock = morning;
        let told = after(&mut w, 10.0);
        assert!(told.len() == 1 && told[0].starts_with("2 sessions need you | "), "{told:?}");
        assert!(after(&mut w, 10.0).is_empty());
        // The user is still up and wants the calls.
        w.clock = night;
        w.look(false, true);
        w.end_quiet();
        assert!(says(&w, "Mute for an Hour"));
        send(&w, "c", "PermissionRequest", ask);
        after(&mut w, 0.0);
        assert_eq!(after(&mut w, 10.0).len(), 1);
    }

    #[test]
    fn a_usage_limit_ends() {
        let mut w = watch("limit");
        let limit = r#","error":"rate_limit","last_assistant_message":"You've hit your 5-hour limit · resets 3:45pm""#;
        for id in ["a", "b", "c"] {
            send(&w, id, "UserPromptSubmit", &format!(r#","session_title":"{id}""#));
            send(&w, id, "StopFailure", limit);
        }
        w.look(false, true);
        assert!(w.sessions.iter().all(|s| s.back_at > 0.0));
        // Two hours to go.
        let set = |w: &Watch, seconds: f64| for file in std::fs::read_dir(w.store.root.join("sessions")).unwrap().flatten() {
            let mut o: serde_json::Value = serde_json::from_slice(&std::fs::read(file.path()).unwrap()).unwrap();
            if o["backAt"].as_f64().unwrap() > 0.0 {
                o["backAt"] = (now() + seconds).into();
                std::fs::write(file.path(), o.to_string()).unwrap();
            }
        };
        set(&w, 7230.0);
        w.look(false, true);
        assert_eq!(w.describe(&w.sessions[0]).0, "stopped (usage limit, resets in 2 h)");
        after(&mut w, 2.0);
        w.store.acknowledge(&w.sessions[0].clone(), true);
        w.look(false, true);
        assert_eq!(w.sessions.iter().map(|s| w.describe(s).0).filter(|d| d == "paused (usage limit, resets in 2 h)").count(), 1);
        // One goes on by itself, the others don't say.
        send(&w, "a", "Notification", r#","notification_type":"quota_auto_resume_fired""#);
        after(&mut w, 0.0);
        assert_eq!(after(&mut w, 10.0), ["a | The usage limit has reset. Claude is working again. | Purr"]);
        set(&w, -121.0);
        w.store.tidy(|_| true);
        after(&mut w, 0.0);
        let told = after(&mut w, 10.0);
        assert!(told == ["The usage limit has reset | b and c | Purr"] || told == ["The usage limit has reset | c and b | Purr"], "{told:?}");
        assert_eq!(w.sessions.iter().find(|s| s.id == "b").unwrap().label(), "can continue");
        w.store.tidy(|_| true);
        assert!(after(&mut w, 10.0).is_empty(), "once");
    }

    #[test]
    fn versions_that_differ() {
        let mut w = watch("versions");
        w.link.devices.add("PC", "", "key", None).unwrap();
        w.link.devices.note_answer("PC");
        let mut said = |version: &str| {
            w.link.devices.note_presence("PC", &serde_json::json!({"version": version}));
            w.look(false, true);
            let note = w.sections().iter().flat_map(|s| s.settings.clone()).find(|s| s.label == "PC").unwrap().note;
            let row = w.menu().0.iter().find_map(|i| match i { Item::Row(r) if r.text.contains("needs Pspsps") => Some(r.text.clone()), _ => None });
            (note, row.unwrap_or_default())
        };
        let own = env!("CARGO_PKG_VERSION");
        assert_eq!(said(own), ("connected".into(), String::new()));
        assert_eq!(said(""), ("connected, with an older Pspsps".into(), format!("PC needs Pspsps {own}")));
        assert_eq!(said("3.5.1"), ("connected, with the older Pspsps 3.5.1".into(), format!("PC needs Pspsps {own}")));
        assert_eq!(said("99.0.1"), ("connected, with the newer Pspsps 99.0.1".into(), "This computer needs Pspsps 99.0.1".into()));

        // Once GitHub has it too, one line offers it.
        let texts = |w: &Watch| w.menu().0.iter().filter_map(|i| match i { Item::Row(r) if r.text.contains("Pspsps 99") => Some(r.text.clone()), _ => None }).collect::<Vec<_>>();
        let general = |w: &Watch| w.sections().pop().unwrap().settings;
        assert_eq!(general(&w).len(), 2, "this copy can't update itself");
        w.updates = Some(Updates { note: "up to date".into(), ..Updates::default() });
        assert!(general(&w).len() == 5 && general(&w)[3].note == "up to date");
        w.updates = Some(Updates { newer: Some("99.0.1".into()), ..Updates::default() });
        assert_eq!(texts(&w), ["Update to Pspsps 99.0.1…"]);
        w.settings.set(LOOK_FOR_UPDATES, false);
        assert_eq!(general(&w).len(), 4);
    }

    #[test]
    fn a_silent_session_is_told_once() {
        let mut w = watch("silent");
        send(&w, "a", "UserPromptSubmit", "");
        after(&mut w, 0.0);
        let path = w.store.root.join("sessions");
        let file = std::fs::read_dir(path).unwrap().next().unwrap().unwrap().path();
        let mut o: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        (o["heard"], o["started"]) = ((now() - QUIET - 60.0).into(), (now() - QUIET - 60.0).into());
        std::fs::write(&file, o.to_string()).unwrap();
        assert_eq!(after(&mut w, 0.0), ["site | Nothing has happened for 30 min. Claude may be stuck. | Pspsps"]);
        assert!(after(&mut w, 0.0).is_empty());
        assert!(w.menu().0.iter().any(|i| matches!(i, Item::Row(r) if r.text == "site" && r.more() == "working, but silent for 31 min, 31 min")));
    }

    #[test]
    fn two_in_one_folder_look_different() {
        let mut w = watch("twins");
        send(&w, "a", "UserPromptSubmit", r#","prompt":"Fix the login""#);
        send(&w, "b", "UserPromptSubmit", r#","prompt":"Write the tests""#);
        send(&w, "c", "UserPromptSubmit", r#","prompt":"x","session_title":"Paper""#);
        w.look(false, true);
        let mut names: Vec<String> = w.sessions.iter().map(|s| w.title(s)).collect();
        names.sort();
        assert_eq!(names, ["Paper", "site “Fix the login”", "site “Write the tests”"]);
        send(&w, "b", "UserPromptSubmit", r#","prompt":"Fix the login""#);
        w.look(false, true);
        let mut names: Vec<String> = w.sessions.iter().map(|s| w.title(s)).collect();
        names.sort();
        assert_eq!(names, ["Paper", "site 1", "site 2"]);
    }

    #[test]
    fn thirty_sessions() {
        let mut w = watch("thirty");
        let texts = |w: &Watch| -> Vec<String> {
            w.menu().0.into_iter().filter_map(|i| match i {
                Item::Row(r) if r.look.is_some() => Some(r.text),
                Item::More { text, rows, .. } => Some(format!("{text} [{}]", rows.len())),
                _ => None,
            }).collect()
        };
        for i in 0..30 {
            send(&w, &format!("{i:02}"), "UserPromptSubmit", &format!(r#","session_title":"s{i:02}""#));
        }
        after(&mut w, 0.0);
        assert_eq!(texts(&w), ["30 working [30]"]);
        for i in 0..12 {
            send(&w, &format!("{i:02}"), "Stop", "");
        }
        for i in 12..18 {
            send(&w, &format!("{i:02}"), "PermissionRequest", r#","tool_name":"Bash","permission_mode":"default""#);
        }
        send(&w, "18", "Interrupt", "");
        after(&mut w, 0.0);
        let list = texts(&w);
        assert_eq!(list.len(), 20, "6 that need the user, 12 done, one line for the working ones, and one idle");
        assert_eq!(list[..6], ["s12", "s13", "s14", "s15", "s16", "s17"], "who waits longest comes first");
        assert_eq!(list[18..], ["11 working [11]", "s18"]);
        // One call for all of them.
        assert_eq!(after(&mut w, 2.0).len(), 1);
        assert!(w.waiting.is_empty());

        // What follows closely is gathered, and old news is dropped.
        for i in [19, 20, 21] {
            send(&w, &i.to_string(), "Stop", "");
        }
        after(&mut w, 0.0);
        assert!(after(&mut w, 2.0).is_empty(), "too soon after the last call");
        send(&w, "21", "UserPromptSubmit", "");
        assert_eq!(after(&mut w, 4.0), ["2 sessions are done | s20 and s19 | Purr"]);

        // Nine of them are not worth folding.
        for i in 9..30 {
            send(&w, &format!("{i:02}"), "SessionEnd", r#","reason":"clear""#);
        }
        for i in 0..9 {
            send(&w, &format!("{i:02}"), "UserPromptSubmit", "");
        }
        after(&mut w, 0.0);
        assert_eq!(texts(&w).len(), 9);
    }

    #[test]
    fn calls_put_together() {
        let call = |t: &str| Call { about: None, is_urgent: true, title: t.into(), body: String::new(), plain: String::new(), is_limit: false, is_exempt: false, link: String::new(), is_watched: false, made: 0.0 };
        let names = |n: usize| some_names(&["a", "b", "c", "d", "e"][..n].iter().map(|t| call(t)).collect::<Vec<_>>());
        assert_eq!([names(2), names(3), names(5)], ["a and b", "a, b and c", "a, b and 3 more"]);
        let mut w = watch("together");
        for i in 0..5 {
            send(&w, &format!("n{i}"), "PermissionRequest", &format!(r#","tool_name":"Bash","permission_mode":"default","cwd2":{i}"#));
            send(&w, &format!("d{i}"), "UserPromptSubmit", "");
            send(&w, &format!("d{i}"), "Stop", "");
        }
        after(&mut w, 0.0);
        let told = after(&mut w, 2.0);
        assert!(told.len() == 1 && told[0].starts_with("5 sessions need you, 5 done | ") && told[0].ends_with(" and 3 more | Pspsps"), "{told:?}");
    }

    #[test]
    fn a_lost_computer_is_told_once() {
        let mut w = watch("lost");
        w.link.devices.add("PC", "", "key", None).unwrap();
        w.store.incoming(&serde_json::json!({"sessions": [{"id": "x", "project": "site", "base": "working", "eventTime": 1.0, "age": 600.0, "quiet": 5.0}]}), "PC");
        w.look(false, true);
        assert!(w.lost_computers(|| true).is_empty() && w.lost.is_empty(), "it wasn't there yet");
        w.link.devices.note_answer("PC");
        assert!(w.lost_computers(|| true).is_empty());
        assert_eq!(w.describe(&w.sessions[0]), ("working".into(), "10 min".into()));
        w.link.devices.forget_answers();
        assert!(w.lost_computers(|| true).is_empty(), "a short break");
        assert_eq!(w.describe(&w.sessions[0]).0, "lost contact while working");
        w.lost.get_mut("PC").unwrap().as_mut().unwrap().since -= 130.0;
        assert_eq!(w.lost_computers(|| true), [("PC".to_owned(), "This computer can't be reached any more, and a session was still working there.".to_owned())]);
        assert!(w.lost_computers(|| true).is_empty());
        w.link.devices.note_answer("PC");
        w.lost_computers(|| true);
        w.link.devices.forget_answers();
        w.lost_computers(|| true);
        w.lost.get_mut("PC").unwrap().as_mut().unwrap().since -= 130.0;
        assert!(w.lost_computers(|| false).is_empty(), "this computer is the one that is away");
    }

    #[test]
    fn calling_the_phone() {
        let mut w = watch("phone");
        let ask = r#","tool_name":"Bash","permission_mode":"default""#;
        let press = |w: &mut Watch, id: &str, name: &str, more: &str| {
            send(w, id, name, more);
            after(w, 0.0);
            after(w, 2.0);
            w.phoned -= 10.0;
        };
        press(&mut w, "a", "PermissionRequest", ask);
        assert_eq!(w.phone(false), None, "not set up");
        for key in [PHONE_USER, PHONE_APP] {
            w.settings.set(key, "a1".repeat(15));
        }
        w.settings.set(PHONE, true);
        press(&mut w, "a", "UserPromptSubmit", "");
        press(&mut w, "a", "PermissionRequest", ask);
        assert_eq!(w.phone(true), None, "the user is here");
        let told = w.phone(false).unwrap();
        assert_eq!((told.title.as_str(), told.body.as_str(), told.is_urgent, told.link.as_str()), ("site", "Claude wants to use Bash.", true, ""));
        assert_eq!(w.phone(false), None, "once");

        // Answered before the user left.
        press(&mut w, "a", "UserPromptSubmit", "");
        press(&mut w, "a", "PermissionRequest", ask);
        assert_eq!(w.phone(true), None);
        press(&mut w, "a", "PostToolUse", r#","tool_name":"Bash""#);
        assert_eq!(w.phone(false), None);

        // Done is only news for a while.
        press(&mut w, "a", "Stop", "");
        assert_eq!(w.phone(true), None);
        w.for_phone[0].made -= STALE + 1.0;
        assert_eq!(w.phone(false), None);

        // Without names. Several at once are one message.
        w.settings.set(PHONE_NAMES, false);
        for id in ["b", "c"] {
            send(&w, id, "PermissionRequest", ask);
        }
        after(&mut w, 0.0);
        after(&mut w, 9.0);
        assert_eq!(w.phone(false).unwrap(), Message { title: "Pspsps".into(), body: "2 sessions need you.".into(), is_urgent: true, link: String::new() });

        // A problem stops the calls until the user has seen to it.
        w.settings.set(PHONE_PROBLEM, "Pushover says: no.");
        press(&mut w, "d", "PermissionRequest", ask);
        assert_eq!(w.phone(false), None);
        assert!(w.sections().iter().any(|s| s.settings.iter().any(|s| s.note == "Pushover says: no." && s.is_wrong)));
        assert!(w.menu().0.iter().any(|i| matches!(i, Item::Row(r) if r.text == "Your phone can't be called")));
    }

    #[test]
    fn only_one_computer_calls_the_phone() {
        let mut w = watch("one-phone");
        w.link.devices.add("PC", "", "key", None).unwrap();
        w.link.devices.note_answer("PC");
        for key in [PHONE_USER, PHONE_APP] {
            w.settings.set(key, "a1".repeat(15));
        }
        w.settings.set(PHONE, true);
        let mut time = 1.0;
        let mut ask = |w: &mut Watch, is_used: bool, calls_phone: bool| {
            time += 1.0;
            w.link.devices.note_presence("PC", &serde_json::json!({"isUsed": is_used, "callsPhone": calls_phone}));
            for needs in [vec![], vec!["main/Bash"]] {
                time += 1.0;
                w.store.incoming(&serde_json::json!({"sessions": [{"id": "x", "project": "site", "base": "working", "needs": needs, "eventTime": time, "remote": "session_01Ab"}]}), "PC");
                after(w, 0.0);
            }
            after(w, 9.0);
            w.phoned -= 10.0;
            w.phone(false)
        };
        assert_eq!(ask(&mut w, false, false).unwrap().link, "https://claude.ai/code/session_01Ab");
        assert_eq!(ask(&mut w, true, false), None, "the user is at the other computer");
        assert_eq!(ask(&mut w, false, true), None, "the other computer calls by itself");
    }
}
