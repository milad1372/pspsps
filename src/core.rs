//! Session states and where they are kept. The same on every system.
use serde_json::{Map, Value, json};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default, Hash)]
pub enum Status {
    #[default]
    Idle,
    Working,
    Done,
    Needs,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Needs => "needs you",
            Status::Done => "done",
            Status::Working => "working",
            Status::Idle => "idle",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Status::Needs => "needs",
            Status::Done => "done",
            Status::Working => "working",
            Status::Idle => "idle",
        }
    }
    fn from_key(key: &str) -> Status {
        match key {
            "needs" => Status::Needs,
            "done" => Status::Done,
            "working" => Status::Working,
            _ => Status::Idle,
        }
    }
}

/// One thing that happened in a Claude Code session.
#[derive(Clone, Debug, Default)]
pub struct Event {
    pub session: String,
    /// Hook event name, such as "Stop".
    pub name: String,
    pub project: String,
    pub tool: String,
    /// Empty for the main conversation.
    pub agent: String,
    /// Notification type, start source, end reason, error type or permission mode.
    pub kind: String,
    /// Claude ended its turn but left a background job running.
    pub jobs: bool,
    /// Claude ended its turn with a question to the user.
    pub asks: bool,
    /// What Claude asks, if this event says so.
    pub question: String,
    /// When the usage limit that stopped Claude resets, or 0.
    pub back_at: f64,
    pub time: f64,
    /// The folder that Claude is in, with its full path.
    pub folder: String,
    /// The name that the user gave the session. Only some events say whether it has one.
    pub title: Option<String>,
    /// How the user's message starts.
    pub topic: String,
}

/// The program that runs a session, so that we notice when it quits and can bring it forward.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub pid: u32,
    pub pid_start: f64,
    /// Mac: the bundle identifier of the app.
    pub app: String,
    /// Windows: the process that owns the window.
    pub host: u32,
    pub host_start: f64,
    /// The full path of the project. It never leaves this computer.
    pub folder: String,
    /// How Claude Code was started, such as "cli" or "claude-vscode".
    pub entry: String,
}

impl Place {
    /// The Claude app and VS Code keep a session in view after they end its program.
    fn is_own_app(&self) -> bool {
        self.entry.contains("desktop") || self.entry.contains("vscode")
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub id: String,
    /// Empty for this computer.
    pub machine: String,
    pub project: String,
    /// What the main conversation is doing.
    pub base: Status,
    /// Things waiting for the user.
    pub needs: Vec<String>,
    pub jobs: bool,
    /// The program has gone; kept only to show "done".
    pub closed: bool,
    /// The user has looked at it since its last event.
    pub seen: bool,
    /// Hidden; kept briefly so that late events are ignored.
    pub ended: bool,
    /// The clock of the computer that sent the event.
    pub event_time: f64,
    /// The clock of this computer.
    pub updated: f64,
    /// The session's name at claude.ai/code while Remote Control is on, so that another computer can open it.
    pub remote: String,
    /// The name that the user gave the session, if any.
    pub name: String,
    /// How the user's last message starts, to tell sessions in one folder apart. It never leaves this computer.
    pub topic: String,
    /// Why Claude stopped, as Claude Code calls it, or "gone" when the program quit without a word.
    /// `LIMIT_OVER` is good news instead: a session that a usage limit stopped can go on.
    pub error: String,
    /// What Claude asks. It leaves this computer only if the user wants that.
    pub question: String,
    /// When the usage limit that stopped Claude resets, by this computer's clock, or 0.
    pub back_at: f64,
    /// When its status last changed, when the user last sent a message, and when anything last happened.
    /// These use the clock of this computer, and are 0 when unknown.
    pub since: f64,
    pub started: f64,
    pub heard: f64,
    pub place: Place,
}

/// The need of a session that ended its turn with a question. Earlier versions know this name too.
const ASKED: &str = "main/AskUserQuestion";

/// In place of an error: the usage limit has reset.
pub const LIMIT_OVER: &str = "limit_over";
/// Claude Code usually goes on by itself soon after the reset, so give it this long.
const LIMIT_SLACK: f64 = 120.0;
/// The longest question that is kept.
const QUESTION: usize = 200;

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

/// Without control characters, and at most this many characters.
pub fn clean(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// An ID that is safe in a command or a web address, or nothing.
pub fn safe_id(id: &str) -> String {
    let is_safe = (1..=100).contains(&id.len()) && !id.starts_with('-') && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
    if is_safe { id.into() } else { String::new() }
}

pub fn same_moment(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.0005
}

pub fn text<'a>(o: &'a Value, key: &str) -> &'a str {
    o.get(key).and_then(Value::as_str).unwrap_or("")
}
pub fn flag(o: &Value, key: &str) -> bool {
    o.get(key).and_then(Value::as_bool).unwrap_or(false)
}
pub fn number(o: &Value, key: &str) -> f64 {
    o.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}
pub fn list<'a>(o: &'a Value, key: &str) -> &'a [Value] {
    o.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

impl Session {
    pub fn new(id: &str) -> Session {
        Session { id: id.into(), ..Session::default() }
    }
    pub fn status(&self) -> Status {
        if self.needs.is_empty() { self.base } else { Status::Needs }
    }
    /// The usage limit that had stopped it is over.
    pub fn can_go_on(&self) -> bool {
        self.error == LIMIT_OVER
    }
    /// When a usage limit still holds it: how long, in words.
    pub fn limit(&self, now: f64) -> Option<String> {
        (self.back_at > 0.0).then(|| match how_long(self.back_at - now) {
            time if time.is_empty() => "usage limit, resets about now".into(),
            time => format!("usage limit, resets in {time}"),
        })
    }
    pub fn failed(&self) -> bool {
        self.needs.iter().any(|n| n == "main/error")
    }
    /// Claude ended its turn with a question, so nothing is lost when its program quits.
    fn asked_at_the_end(&self) -> bool {
        self.base == Status::Done && self.needs.iter().any(|n| n == ASKED)
    }
    /// An answered question is not kept.
    fn forget_question(&mut self) {
        if !self.needs.iter().any(|n| n.ends_with("/AskUserQuestion") || n.ends_with("/elicitation")) {
            self.question.clear();
        }
    }
    pub fn is_here(&self) -> bool {
        self.machine.is_empty()
    }
    pub fn key(&self) -> String {
        format!("{}/{}", self.machine, self.id)
    }
    /// When it began what it is doing now, or 0. Work counts from the user's message, not from the last approval.
    pub fn clock(&self) -> f64 {
        if self.status() == Status::Working && self.started > 0.0 { self.started } else { self.since }
    }
    /// How long a working session has been silent, if that is long enough to wonder.
    pub fn quiet(&self, now: f64) -> Option<f64> {
        let silent = now - self.heard;
        (self.status() == Status::Working && self.heard > 0.0 && silent > QUIET).then_some(silent)
    }

    pub fn why(&self) -> &'static str {
        match self.error.as_str() {
            "rate_limit" => "usage or rate limit",
            "authentication_failed" => "sign-in problem",
            "oauth_org_not_allowed" => "sign-in not allowed by your organization",
            "account_on_hold" => "account on hold",
            "billing_error" => "billing problem",
            "invalid_request" => "request refused",
            "model_not_found" => "model not found",
            "server_error" => "problem at Claude's servers",
            "max_output_tokens" => "answer too long",
            "cloud_credential_error" => "cloud sign-in problem",
            "gone" => "Claude Code quit",
            "limit_wait_ended" => "won't continue by itself after the usage limit",
            _ => "error",
        }
    }

    /// What a red session is waiting for.
    pub fn wish(&self) -> String {
        let mut tools = self.needs.iter().filter_map(|n| n.split_once('/')).map(|n| n.1);
        match tools.rfind(|t| *t != "notice") {
            Some("AskUserQuestion") => "has a question".into(),
            Some("ExitPlanMode") => "has a plan to approve".into(),
            Some("elicitation") => "has a form to fill in".into(),
            Some(tool) if !tool.is_empty() => format!("wants to use {}", tool.rsplit("__").next().unwrap_or(tool)),
            _ => Status::Needs.word().into(),
        }
    }

    pub fn label(&self) -> String {
        if self.failed() {
            return format!("stopped ({})", self.why());
        }
        match self.status() {
            Status::Needs if self.can_go_on() => return "can continue, press Enter there".into(),
            Status::Done if self.can_go_on() => return "can continue".into(),
            Status::Needs => return self.wish(),
            _ => {}
        }
        let jobs = self.jobs && matches!(self.status(), Status::Done | Status::Idle);
        format!("{}{}", self.status().word(), if jobs { ", job still running" } else { "" })
    }

    /// What another computer is told.
    pub fn shared(&self) -> Map<String, Value> {
        let o = json!({
            "id": self.id, "project": self.project, "base": self.base.key(), "needs": self.needs,
            "jobs": self.jobs, "closed": self.closed, "eventTime": self.event_time, "remote": self.remote,
            "name": self.name, "error": self.error,
        });
        match o {
            Value::Object(o) => o,
            _ => Map::new(),
        }
    }
    fn full(&self) -> Value {
        let mut o = self.shared();
        for (key, value) in [
            ("machine", json!(self.machine)),
            ("ended", json!(self.ended)),
            ("seen", json!(self.seen)),
            ("updated", json!(self.updated)),
            ("pid", json!(self.place.pid)),
            ("pidStart", json!(self.place.pid_start)),
            ("app", json!(self.place.app)),
            ("host", json!(self.place.host)),
            ("hostStart", json!(self.place.host_start)),
            ("folder", json!(self.place.folder)),
            ("topic", json!(self.topic)),
            ("since", json!(self.since)),
            ("started", json!(self.started)),
            ("heard", json!(self.heard)),
            ("question", json!(self.question)),
            ("backAt", json!(self.back_at)),
            ("entry", json!(self.place.entry)),
        ] {
            o.insert(key.into(), value);
        }
        Value::Object(o)
    }
    pub fn from_json(o: &Value) -> Session {
        Session {
            id: clean(text(o, "id"), 100),
            machine: clean(text(o, "machine"), 64),
            project: clean(text(o, "project"), 60),
            base: Status::from_key(text(o, "base")),
            needs: list(o, "needs").iter().filter_map(Value::as_str).take(20).map(|n| clean(n, 140)).collect(),
            jobs: flag(o, "jobs"),
            closed: flag(o, "closed"),
            seen: flag(o, "seen"),
            ended: flag(o, "ended"),
            event_time: number(o, "eventTime"),
            updated: number(o, "updated"),
            remote: safe_id(text(o, "remote")),
            name: clean(text(o, "name"), 60),
            topic: clean(text(o, "topic"), 60),
            error: clean(text(o, "error"), 40),
            question: clean(text(o, "question"), QUESTION + 1),
            back_at: number(o, "backAt"),
            since: number(o, "since"),
            started: number(o, "started"),
            heard: number(o, "heard"),
            place: Place {
                pid: number(o, "pid") as u32,
                pid_start: number(o, "pidStart"),
                app: clean(text(o, "app"), 200),
                host: number(o, "host") as u32,
                host_start: number(o, "hostStart"),
                folder: clean(text(o, "folder"), 4096),
                entry: clean(text(o, "entry"), 40),
            },
        }
    }
}

/// A working session that is silent for this many seconds may be stuck.
pub const QUIET: f64 = 1800.0;

/// A time in words, or nothing for less than a minute.
pub fn how_long(seconds: f64) -> String {
    let minutes = (seconds / 60.0) as u64;
    match (minutes / 60, minutes % 60) {
        (0, 0) => String::new(),
        (0, m) => format!("{m} min"),
        (h, 0) if h < 24 => format!("{h} h"),
        (h, m) if h < 24 => format!("{h} h {m} min"),
        (h, _) if h < 48 => "1 day".into(),
        (h, _) => format!("{} days", h / 24),
    }
}

/// The first words of a message, at most 32 characters. Commands and pasted markup say little.
fn first_words(message: &str) -> String {
    let words = message.split_whitespace().take(12).collect::<Vec<_>>().join(" ");
    if words.starts_with(['/', '<']) { String::new() } else { shorten(&words, 32) }
}

/// At most this many characters, cut between two words where that is possible.
pub fn shorten(words: &str, max: usize) -> String {
    let words = clean(words, max + 1);
    if words.chars().count() <= max {
        return words;
    }
    let cut: String = words.chars().take(max).collect();
    let end = cut.rfind(' ').filter(|e| *e > max / 3).unwrap_or(cut.len());
    format!("{}…", cut[..end].trim_end_matches([',', ' ']))
}

fn is_question(tool: &str) -> bool {
    matches!(tool, "AskUserQuestion" | "ExitPlanMode")
}

/// Applies one event to a session.
pub fn apply(e: &Event, old: Option<&Session>, now: f64) -> Session {
    let mut s = old.cloned().unwrap_or_else(|| Session::new(&e.session));
    // Hooks run side by side, so events can arrive out of order. After ten minutes, trust the newer
    // arrival, in case the clock was changed.
    if old.is_some() && e.time < s.event_time && now - s.updated < 600.0 {
        return s;
    }
    let (before, event_before, mut limit_over) = (s.status(), s.event_time, false);
    s.heard = now;
    if let Some(title) = &e.title {
        s.name.clone_from(title);
    }
    if !e.topic.is_empty() {
        s.topic.clone_from(&e.topic);
    }
    let main = e.agent.is_empty();
    let who = if main { "main" } else { e.agent.as_str() };
    let tool = format!("{who}/{}", e.tool);
    if s.project.is_empty() || e.name == "SessionStart" {
        s.project = e.project.clone();
    }

    let touch = |s: &mut Session| {
        s.event_time = e.time;
        s.updated = now;
        s.ended = false;
        s.closed = false;
        s.seen = false;
    };
    fn add(s: &mut Session, key: String) {
        if !s.needs.contains(&key) {
            s.needs.push(key);
        }
    }
    fn clear(s: &mut Session, key: &str) {
        s.needs.retain(|n| n != key);
    }
    fn clear_all(s: &mut Session, owner: &str) {
        s.needs.retain(|n| !n.strip_prefix(owner).is_some_and(|rest| rest.starts_with('/')));
    }

    match e.name.as_str() {
        "SessionStart" => {
            touch(&mut s);
            if e.kind != "compact" {
                s.base = Status::Idle;
                s.needs.clear();
            }
        }
        "UserPromptSubmit" => {
            touch(&mut s);
            s.base = Status::Working;
            s.needs.clear();
            s.jobs = false;
            s.back_at = 0.0;
            (s.started, s.since) = (now, now);
        }
        "PreToolUse" if is_question(&e.tool) => {
            touch(&mut s);
            add(&mut s, tool);
            s.question.clone_from(&e.question);
        }
        "PermissionRequest" => {
            let asks = !matches!(e.kind.as_str(), "auto" | "bypassPermissions" | "dontAsk");
            if asks || is_question(&e.tool) {
                touch(&mut s);
                add(&mut s, tool);
                if !e.question.is_empty() {
                    s.question.clone_from(&e.question);
                }
            }
        }
        "PostToolUse" | "PostToolUseFailure" | "PermissionDenied" | "PostToolBatch" if main || !s.needs.is_empty() => {
            touch(&mut s);
            if e.name == "PostToolBatch" { clear_all(&mut s, who) } else { clear(&mut s, &tool) }
            clear(&mut s, "main/notice");
            if main {
                if s.asked_at_the_end() {
                    clear(&mut s, ASKED); // Claude went on by itself
                }
                if s.failed() {
                    clear(&mut s, "main/error");
                }
                s.back_at = 0.0;
                s.base = Status::Working;
            }
        }
        "Elicitation" => {
            touch(&mut s);
            add(&mut s, format!("{who}/elicitation"));
            s.question.clone_from(&e.question);
        }
        "ElicitationResult" => {
            touch(&mut s);
            clear(&mut s, &format!("{who}/elicitation"));
            clear(&mut s, "main/notice");
        }
        "Notification" => match e.kind.as_str() {
            "permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog" | "agent_needs_input" => {
                touch(&mut s);
                add(&mut s, "main/notice".into());
            }
            // Claude Code waits for a usage limit by itself, and says how that ended.
            "quota_auto_resume_fired" => {
                touch(&mut s);
                (s.base, s.back_at, limit_over) = (Status::Working, 0.0, true);
                s.needs.clear();
                s.started = now;
            }
            "quota_auto_resume_stale" => {
                touch(&mut s);
                (s.base, s.back_at, limit_over) = (Status::Done, 0.0, true);
                s.needs = vec!["main/notice".into()];
            }
            "quota_auto_resume_disabled" => {
                touch(&mut s);
                s.base = Status::Done;
                s.needs = vec!["main/error".into()];
                s.error = "limit_wait_ended".into();
            }
            // Claude is back at its prompt but no Stop arrived, as after an interrupt.
            "idle_prompt" if s.base == Status::Working => {
                touch(&mut s);
                s.base = Status::Idle;
                s.needs.clear();
            }
            _ => {}
        },
        "Stop" => {
            touch(&mut s);
            s.base = Status::Done;
            s.jobs = e.jobs;
            s.back_at = 0.0;
            clear_all(&mut s, "main");
            if e.asks {
                add(&mut s, ASKED.into());
                s.question.clone_from(&e.question);
            }
        }
        "StopFailure" => {
            touch(&mut s);
            s.base = Status::Done;
            s.needs = vec!["main/error".into()];
            s.error.clone_from(&e.kind);
            s.back_at = e.back_at;
        }
        "Interrupt" => {
            touch(&mut s);
            s.base = Status::Idle;
            s.needs.clear();
        }
        "SessionEnd" => {
            if s.error == "gone" {
                s.needs.clear(); // it did say so, only later than its program went
                s.base = Status::Idle;
            }
            let unseen = s.base == Status::Done && (e.kind == "other" || e.kind.is_empty());
            if s.asked_at_the_end() && !s.place.is_own_app() {
                clear(&mut s, ASKED); // the user closed the terminal, question and all
                s.base = Status::Idle;
            }
            touch(&mut s);
            if unseen { s.closed = true } else { s.ended = true }
        }
        _ => {}
    }
    if limit_over {
        s.error = LIMIT_OVER.into();
    } else if !s.failed() && s.event_time != event_before {
        s.error.clear();
    }
    s.forget_question();
    let has_new_question = !s.question.is_empty() && old.is_none_or(|o| o.question != s.question);
    if s.status() != before || has_new_question {
        s.since = now;
    }
    s
}

/// A usage limit that is over is news, unless Claude is already back at work.
pub fn after_limit(s: &Session, now: f64) -> Option<Session> {
    if !s.is_here() || s.ended || s.back_at <= 0.0 || now < s.back_at + LIMIT_SLACK {
        return None;
    }
    let calm = Session { back_at: 0.0, ..s.clone() };
    Some(if s.status() == Status::Working { calm } else {
        // The time makes it something new for the other computers too.
        Session { base: Status::Done, needs: vec![], error: LIMIT_OVER.into(), seen: false, event_time: now, updated: now, since: now, ..calm }
    })
}

/// What the user has seen no longer needs a colour.
pub fn acknowledge(old: &Session, including_needs: bool) -> Session {
    let mut s = old.clone();
    if including_needs && !s.needs.is_empty() {
        s.needs.clear();
        s.seen = true;
    }
    if s.base == Status::Done && s.needs.is_empty() {
        s.base = Status::Idle;
        s.seen = true;
        if s.closed && s.is_here() {
            s.updated = now(); // it stays in the list for a while, so that the user can continue it
        } else {
            s.ended |= s.closed;
        }
    }
    if !s.failed() {
        s.error.clear();
    }
    s.forget_question();
    if s.status() != old.status() {
        s.since = now();
    }
    s
}

/// Tidies up a session whose program quit without saying so. Returns None to delete it.
pub fn prune(s: &Session, now: f64, is_alive: impl Fn(&Place) -> bool) -> Option<Session> {
    const HOUR: f64 = 3600.0;
    if !s.is_here() {
        return Some(s.clone()); // the other computer looks after its own sessions
    }
    let age = now - s.updated;
    let own_app = s.place.is_own_app();
    let unknown = s.place.pid == 0;
    let waits_for_limit = s.back_at > 0.0;
    if s.ended {
        return (age <= 900.0).then(|| s.clone());
    }
    if s.closed && s.status() == Status::Idle && age > HOUR && !waits_for_limit {
        return None;
    }
    if age > 24.0 * HOUR && (unknown || s.closed) && !waits_for_limit {
        return None;
    }
    if !unknown && !s.closed && !is_alive(&s.place) {
        let closed = Session { closed: true, ..s.clone() };
        return match s.status() {
            Status::Done => Some(closed),
            Status::Needs if s.asked_at_the_end() => {
                Some(if own_app { closed } else { Session { base: Status::Idle, needs: vec![], question: String::new(), since: now, updated: now, ..closed } })
            }
            // A closed terminal says goodbye first, so this one broke. Other apps end their programs when they like.
            Status::Working | Status::Needs if !own_app && !s.failed() && now - s.heard < 12.0 * HOUR => {
                Some(Session { base: Status::Done, needs: vec!["main/error".into()], error: "gone".into(), since: now, updated: now, ..closed })
            }
            Status::Needs if s.failed() => Some(closed),
            _ => None,
        };
    }
    // The program is unknown and it went silent mid-task: stop claiming that it is working.
    if unknown && age > 12.0 * HOUR && matches!(s.status(), Status::Working | Status::Needs) {
        return None;
    }
    Some(s.clone())
}

pub fn overall(all: impl IntoIterator<Item = Status>, finished_first: bool) -> Status {
    let rank = |s: Status| match s {
        Status::Idle => 0,
        Status::Working => if finished_first { 1 } else { 2 },
        Status::Done => if finished_first { 2 } else { 1 },
        Status::Needs => 3,
    };
    all.into_iter().max_by_key(|s| rank(*s)).unwrap_or_default()
}

/// Writes a file in one step, so that nobody ever reads half of it.
pub fn write_whole(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = PathBuf::from(temporary);
    fs::write(&temporary, data)?;
    fs::rename(&temporary, path).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

#[cfg(unix)]
pub fn only_for_me(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}
/// On Windows the app's folder is already private to the user.
#[cfg(not(unix))]
pub fn only_for_me(_: &Path, _: u32) {}

/// Sessions live in small files, so hooks work even while the app is closed.
pub struct Store {
    pub root: PathBuf,
    sessions: PathBuf,
}

impl Store {
    pub fn open(root: &Path) -> io::Result<Store> {
        let sessions = root.join("sessions");
        fs::create_dir_all(&sessions)?;
        only_for_me(&sessions, 0o700);
        Ok(Store { root: root.into(), sessions })
    }

    fn file(&self, id: &str, machine: &str) -> PathBuf {
        let own = if cfg!(target_os = "macos") { "mac" } else { "pc" };
        let name = if machine.is_empty() { format!("{own}_{id}") } else { format!("other-{machine}_{id}") };
        let name: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).take(150).collect();
        self.sessions.join(name + ".json")
    }

    fn locked<T>(&self, work: impl FnOnce() -> T) -> T {
        let path = self.root.join("lock");
        let mut held: Option<File> = None;
        for _ in 0..500 {
            // An older version may hold the file in a way that keeps others from opening it.
            match OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&path) {
                Ok(file) => {
                    held = file.lock().is_ok().then_some(file);
                    break;
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        let result = work();
        drop(held);
        result
    }

    fn read(path: &Path) -> Option<Session> {
        let value: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        let s = Session::from_json(&value);
        (!s.id.is_empty()).then_some(s)
    }

    fn write(s: &Session, path: &Path) {
        let _ = write_whole(path, s.full().to_string().as_bytes());
    }

    fn all(&self) -> Vec<(PathBuf, Session)> {
        let Ok(found) = fs::read_dir(&self.sessions) else { return vec![] };
        found
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .filter_map(|p| Store::read(&p).map(|s| (p, s)))
            .collect()
    }

    /// When something in the folder last changed.
    pub fn changed(&self) -> Option<SystemTime> {
        fs::metadata(&self.sessions).and_then(|m| m.modified()).ok()
    }

    pub fn record(&self, e: &Event, place: &Place, remote: &str) {
        self.locked(|| {
            let path = self.file(&e.session, "");
            let mut s = apply(e, Store::read(&path).as_ref(), now());
            if place.pid > 0 {
                (s.place.pid, s.place.pid_start) = (place.pid, place.pid_start);
            }
            if place.host > 0 {
                (s.place.host, s.place.host_start) = (place.host, place.host_start);
            }
            for (new, kept) in [(&place.app, &mut s.place.app), (&place.folder, &mut s.place.folder), (&place.entry, &mut s.place.entry)] {
                if !new.is_empty() {
                    kept.clone_from(new);
                }
            }
            // Empty again as soon as Remote Control is off.
            s.remote = remote.into();
            if s.updated > 0.0 {
                Store::write(&s, &path);
            }
        });
    }

    pub fn visible(&self) -> Vec<Session> {
        let mut all: Vec<Session> = self.all().into_iter().map(|p| p.1).filter(|s| !s.ended).collect();
        all.sort_by(|a, b| b.updated.total_cmp(&a.updated));
        all
    }

    pub fn acknowledge(&self, s: &Session, including_needs: bool) {
        self.locked(|| {
            let path = self.file(&s.id, &s.machine);
            // Leave it alone if something new happened after the user looked.
            if let Some(current) = Store::read(&path).filter(|c| same_moment(c.event_time, s.event_time)) {
                let after = acknowledge(&current, including_needs);
                if after != current {
                    Store::write(&after, &path);
                }
            }
        });
    }

    pub fn tidy(&self, is_alive: impl Fn(&Place) -> bool) {
        self.locked(|| {
            for (path, s) in self.all() {
                match prune(after_limit(&s, now()).as_ref().unwrap_or(&s), now(), &is_alive) {
                    None => drop(fs::remove_file(path)),
                    Some(kept) if kept != s => Store::write(&kept, &path),
                    _ => {}
                }
            }
        });
    }

    /// What this computer tells another: its own sessions, and which of the other's were seen here.
    /// Questions only go along if the user wants that.
    pub fn outgoing(&self, machine: &str, with_questions: bool) -> Value {
        let mut all: Vec<Session> = self.locked(|| self.all()).into_iter().map(|p| p.1).collect();
        all.sort_by(|a, b| b.updated.total_cmp(&a.updated));
        let mine: Vec<Value> = all.iter().filter(|s| s.is_here() && !s.ended && !(s.closed && s.status() == Status::Idle)).take(100).map(|s| {
            // Two computers' clocks can differ, so tell how long ago instead of when.
            let mut o = s.shared();
            for (key, time) in [("age", s.clock()), ("quiet", s.heard)] {
                if time > 0.0 {
                    o.insert(key.into(), json!((now() - time).max(0.0).round()));
                }
            }
            if s.back_at > 0.0 {
                o.insert("backIn".into(), json!((s.back_at - now()).max(0.0).round()));
            }
            if with_questions && !s.question.is_empty() {
                o.insert("question".into(), json!(s.question));
            }
            Value::Object(o)
        }).collect();
        let seen: Vec<Value> = all.iter().filter(|s| !s.is_here() && s.machine == machine && s.seen).take(100)
            .map(|s| json!({"id": s.id, "eventTime": s.event_time})).collect();
        json!({"sessions": mine, "seen": seen})
    }

    /// Takes in what another computer says: its sessions replace the ones we had, and what was seen there is seen here.
    pub fn incoming(&self, from: &Value, machine: &str) {
        self.locked(|| {
            let mut kept = vec![];
            for item in list(from, "sessions").iter().take(100) {
                let mut s = Session::from_json(item);
                if s.id.is_empty() {
                    continue;
                }
                (s.machine, s.updated, s.place, s.ended, s.seen) = (machine.into(), now(), Place::default(), false, false);
                let ago = |key: &str| item.get(key).and_then(Value::as_f64).filter(|t| (0.0..1e8).contains(t)).map_or(0.0, |t| now() - t);
                (s.since, s.heard, s.started) = (ago("age"), ago("quiet"), 0.0);
                s.back_at = item.get("backIn").and_then(Value::as_f64).filter(|t| (0.0..1e7).contains(t)).map_or(0.0, |t| now() + t);
                s.topic.clear();
                let path = self.file(&s.id, machine);
                kept.push(path.clone());
                if let Some(old) = Store::read(&path).filter(|o| same_moment(o.event_time, s.event_time)) {
                    // Seen here, but the other computer hasn't heard that yet; or simply nothing new.
                    if old.seen || (old.shared() == s.shared() && old.question == s.question && (old.heard - s.heard).abs() < 60.0) {
                        continue;
                    }
                }
                Store::write(&s, &path);
            }
            for (path, s) in self.all() {
                if s.machine == machine && !kept.contains(&path) {
                    let _ = fs::remove_file(path);
                }
            }
            for item in list(from, "seen").iter().take(100) {
                let path = self.file(&clean(text(item, "id"), 100), "");
                if let Some(mine) = Store::read(&path).filter(|m| !m.seen && same_moment(m.event_time, number(item, "eventTime"))) {
                    Store::write(&acknowledge(&mine, true), &path);
                }
            }
        });
    }

    /// Drops the sessions of computers that are no longer connected.
    pub fn keep_only(&self, machines: &[String]) {
        self.locked(|| {
            for (path, s) in self.all() {
                if !s.is_here() && !machines.contains(&s.machine) {
                    let _ = fs::remove_file(path);
                }
            }
        });
    }
}

/// The question to the user that ends an answer, if there is one. Claude Code reports such an answer as finished.
///
/// It looks at the last paragraph, and before that only past lists and tables, such as the choices under a question.
pub fn question_in(answer: &str) -> Option<String> {
    let mut paragraphs: Vec<Vec<&str>> = vec![vec![]];
    let mut in_code = false;
    for line in answer.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            in_code = !in_code;
            paragraphs.push(vec![]);
        } else if line.is_empty() {
            paragraphs.push(vec![]);
        } else if !in_code {
            let new_kind = paragraphs.last().and_then(|p| p.last()).is_some_and(|last| is_item(last) != is_item(line));
            if new_kind {
                paragraphs.push(vec![]);
            }
            if let Some(p) = paragraphs.last_mut() {
                p.push(line);
            }
        }
    }
    for p in paragraphs.iter().rev().filter(|p| !p.is_empty()) {
        let items = is_item(p[0]);
        let found: Vec<String> = if items {
            p.iter().filter(|line| !line.starts_with(['|', '>'])).flat_map(|line| questions(line)).collect()
        } else {
            questions(&p.join(" "))
        };
        if !found.is_empty() {
            return Some(shorten(&found.join(" "), QUESTION));
        }
        if !items {
            return None;
        }
    }
    None
}

/// A line of a list, a table or a quote.
fn is_item(line: &str) -> bool {
    let after_number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    line.starts_with(['|', '>']) || ["- ", "* ", "+ ", "• "].iter().any(|mark| line.starts_with(mark))
        || (after_number.len() < line.len() && (after_number.starts_with(". ") || after_number.starts_with(") ")))
}

/// The questions in a paragraph, as plain text.
fn questions(paragraph: &str) -> Vec<String> {
    struct Sentence {
        text: String,
        /// The same without code in backticks, which may hold words and marks of its own.
        spoken: String,
        asks: bool,
    }
    let empty = || Sentence { text: String::new(), spoken: String::new(), asks: false };
    let has_code = paragraph.matches('`').count().is_multiple_of(2);
    let (mut all, mut now, mut letters, mut in_code) = (vec![], empty(), paragraph.chars().peekable(), false);
    while let Some(c) = letters.next() {
        now.text.push(c);
        if c == '`' {
            in_code = has_code && !in_code;
        }
        if in_code || c == '`' {
            continue;
        }
        now.spoken.push(c);
        if !matches!(c, '.' | '!' | '?' | '؟' | '。' | '！' | '？') {
            continue;
        }
        while let Some(mark) = letters.next_if(|c| matches!(c, '*' | '_' | ')' | ']' | '?' | '!')) {
            now.text.push(mark);
        }
        // Not inside a web address or a name, and not somebody else's question in quotation marks.
        if matches!(c, '。' | '！' | '？') || letters.peek().is_none_or(|next| next.is_whitespace()) {
            now.asks = matches!(c, '?' | '؟' | '？');
            all.push(std::mem::replace(&mut now, empty()));
        }
    }
    if !now.text.trim().is_empty() {
        all.push(now);
    }
    let last = all.len().wrapping_sub(1);
    all.iter().enumerate().filter(|(i, s)| {
        let spoken = s.spoken.to_lowercase().replace('’', "'");
        let has_word = |words: &[&str]| spoken.split(|c: char| !c.is_alphanumeric()).any(|w| words.contains(&w));
        if s.asks {
            // "Why did it fail? The key was old." asks nothing. "Should I push? If not, I'll wait." does.
            !spoken.contains("anything else") && (*i == last || has_word(&["you", "your", "i", "me", "we"]))
        } else {
            *i == last && ["let me know which", "let me know whether", "tell me which", "tell me whether", "please confirm"].iter().any(|w| spoken.contains(w))
        }
    }).map(|(_, s)| without_marks(&s.text)).collect()
}

/// Text without the marks that make it bold, a link, code or an item of a list.
fn without_marks(text: &str) -> String {
    let mut text = text.trim();
    if is_item(text) {
        text = text.split_once(' ').map_or(text, |t| t.1);
    }
    let (mut plain, mut rest) = (String::new(), text.trim_start_matches(['#', ' ']));
    // [words](address)
    while let Some((before, after)) = rest.split_once('[') {
        let Some((words, address)) = after.split_once("](").filter(|(words, a)| !words.contains('[') && a.contains(')')) else { break };
        plain = plain + before + words;
        rest = address.split_once(')').map_or("", |a| a.1);
    }
    (plain + rest).replace(['`', '*'], "").trim().into()
}

/// A local date, and the seconds since midnight.
#[derive(Clone, Copy, Debug)]
pub struct Local {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub seconds: i64,
}

/// Days since the start of 1970.
fn day_number(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let (era, of_era) = (year.div_euclid(400), year.rem_euclid(400));
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// How many seconds from now a usage limit resets, read from Claude Code's own words:
/// "You've hit your 5-hour limit · resets 3:45pm", or "resets Jan 3, 3pm" when it is another day.
pub fn resets_in(message: &str, now: &Local) -> Option<f64> {
    const DAY: i64 = 86400;
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    const WEEK: [&str; 7] = ["thu", "fri", "sat", "sun", "mon", "tue", "wed"]; // 1 January 1970 was a Thursday
    let message = message.to_lowercase();
    let after = message.split_once("reset")?.1;
    let words: Vec<&str> = after.split(['(', '\n']).next()?.split([' ', ',', '·', '\u{a0}', '\u{202f}']).filter(|w| !w.is_empty()).take(8).collect();
    let starts = |list: &[&str], word: &str| if word.len() < 3 || word.contains(|c: char| !c.is_ascii_alphabetic()) { None } else { list.iter().position(|m| word.starts_with(m)) };
    let (mut month, mut day, mut weekday, mut time) = (None, None, None, None);
    for (i, word) in words.iter().enumerate() {
        let is_half = |w: &str| w.starts_with("am") || w.starts_with("pm");
        let digits = word.len() - word.trim_start_matches(|c: char| c.is_ascii_digit() || c == ':').len();
        let (number, mut rest) = word.split_at(digits);
        if number.is_empty() {
            month = month.or(starts(&MONTHS, word));
            weekday = weekday.or(starts(&WEEK, word));
            continue;
        }
        if rest.is_empty() && let Some(next) = words.get(i + 1).filter(|w| is_half(w)) {
            rest = next;
        }
        let (hour, minute) = number.split_once(':').unwrap_or((number, "0"));
        let (Ok(hour), Ok(minute)) = (hour.parse::<i64>(), minute.parse::<i64>()) else { continue };
        if is_half(rest) && (1..=12).contains(&hour) && minute < 60 {
            time = Some((hour % 12 + if rest.starts_with('p') { 12 } else { 0 }) * 3600 + minute * 60);
        } else if number.contains(':') && hour < 24 && minute < 60 {
            time = Some(hour * 3600 + minute * 60);
        } else if (1..=31).contains(&hour) {
            day = Some(hour);
        }
        if time.is_some() {
            break;
        }
    }
    let (time, today) = (time?, day_number(now.year, now.month, now.day));
    let days = match (month, day, weekday) {
        (Some(month), Some(day), _) => {
            let of = |year| day_number(year, month as i64 + 1, day) - today;
            Some(if of(now.year) < -180 { of(now.year + 1) } else { of(now.year) })
        }
        (_, _, Some(weekday)) => Some((weekday as i64 - today).rem_euclid(7)),
        _ => None,
    };
    let left = match days {
        Some(days) => days * DAY + time - now.seconds,
        // Only a time is the next such time, but one that has just gone by is now.
        None => Some((time - now.seconds).rem_euclid(DAY)).filter(|left| *left < DAY - 1800).unwrap_or(0),
    };
    (-3600..=32 * DAY).contains(&left).then_some(left.max(0) as f64)
}

/// What Claude asks with this event.
fn question_of(o: &Value, name: &str) -> String {
    let asked = match name {
        "Elicitation" => text(o, "message").to_owned(),
        _ => {
            let all: Vec<&str> = o.get("tool_input").map(|i| list(i, "questions")).unwrap_or_default().iter().map(|q| text(q, "question")).collect();
            all.join(" ")
        }
    };
    shorten(&asked.split_whitespace().collect::<Vec<_>>().join(" "), QUESTION)
}

/// Reads what Claude Code hands to a hook.
pub fn event_from_hook(data: &str, time: f64) -> Option<Event> {
    let o: Value = serde_json::from_str(data.trim_start_matches('\u{feff}')).ok()?;
    let (session, name) = (clean(text(&o, "session_id"), 100), text(&o, "hook_event_name").to_owned());
    if session.is_empty() || name.is_empty() {
        return None;
    }
    let folder = text(&o, "cwd").trim_end_matches(['/', '\\']);
    let kind = match name.as_str() {
        "Notification" => "notification_type",
        "SessionStart" => "source",
        "SessionEnd" => "reason",
        "StopFailure" => "error",
        _ => "permission_mode",
    };
    let ending = if name == "Stop" { question_in(text(&o, "last_assistant_message")) } else { None };
    let back_in = || {
        let now = crate::platform::local_time();
        [text(&o, "last_assistant_message"), text(&o, "error_details")].iter().find_map(|m| resets_in(m, &now))
    };
    Some(Event {
        session,
        project: clean(folder.rsplit(if cfg!(windows) { &['/', '\\'][..] } else { &['/'][..] }).next().unwrap_or(""), 60),
        tool: text(&o, "tool_name").into(),
        agent: text(&o, "agent_id").into(),
        kind: text(&o, kind).into(),
        asks: ending.is_some(),
        question: ending.unwrap_or_else(|| question_of(&o, &name)),
        back_at: if name == "StopFailure" && text(&o, "error") == "rate_limit" { back_in().map_or(0.0, |left| time + left) } else { 0.0 },
        jobs: list(&o, "background_tasks").iter().any(|t| text(t, "status") == "running"),
        folder: clean(text(&o, "cwd"), 4096),
        title: matches!(name.as_str(), "SessionStart" | "UserPromptSubmit").then(|| clean(text(&o, "session_title"), 60)),
        topic: if name == "UserPromptSubmit" { first_words(text(&o, "prompt")) } else { String::new() },
        name,
        time,
    })
}
