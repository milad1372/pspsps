//! The connection to other computers.
//!
//! Two computers are connected once one of them shows a code and the other enters it. After that, the
//! one that entered the code always calls, and the one that showed it always listens.
use crate::core::{Store, clean, flag, only_for_me, text, write_whole};
use crate::platform;
use crate::Version;
use crate::settings::{NEEDS_SOUND, SHARE_QUESTIONS, Settings};
use crate::sounds;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const PORT: u16 = 47615;
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the system has no random numbers");
    bytes
}

/// Lower-case letters and digits, five random bits each.
fn random_text<const N: usize>() -> String {
    random::<N>().iter().map(|b| b"abcdefghijkmnpqrstuvwxyz23456789"[(b & 31) as usize] as char).collect()
}

fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len() && !a.is_empty() && a.bytes().zip(b.bytes()).fold(0, |sum, (x, y)| sum | (x ^ y)) == 0
}

/// Whether this is one of the addresses that Tailscale hands out (100.64.0.0/10).
pub fn is_tailscale(a: Ipv4Addr) -> bool {
    let [first, second, ..] = a.octets();
    first == 100 && second >> 6 == 1
}

/// Ten characters: the Tailscale address of the computer that shows them (22 bits) and a one-time secret (28 bits).
pub mod code {
    use super::*;

    pub fn make(address: Ipv4Addr) -> String {
        let host = u64::from(u32::from(address) & 0x3F_FFFF);
        let bits = host << 28 | u64::from(u32::from_le_bytes(random()) & 0xFFF_FFFF);
        (0..10).map(|i| LETTERS[(bits >> (45 - i * 5) & 31) as usize] as char).collect()
    }

    /// What was typed, without dashes and spaces, and with letters that look like numbers put right.
    pub fn normal(typed: &str) -> String {
        typed.chars().filter(char::is_ascii_alphanumeric).map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        }).collect()
    }

    /// The address in a code, or None if this can't be a code.
    pub fn address(typed: &str) -> Option<Ipv4Addr> {
        let code = normal(typed);
        if code.len() != 10 {
            return None;
        }
        let bits = code.bytes().try_fold(0u64, |sum, c| Some(sum << 5 | LETTERS.iter().position(|l| *l == c)? as u64))?;
        Some(Ipv4Addr::from(100 << 24 | 64 << 16 | (bits >> 28) as u32))
    }

    pub fn grouped(code: &str) -> String {
        format!("{}-{}", &code[..5], &code[5..])
    }
}

// The connected computers

#[derive(Clone, Debug, Default)]
pub struct Device {
    /// What this computer calls it: its own name, plus a number if two are the same.
    pub name: String,
    pub key: String,
    /// Tells apart two computers with the same name; version 2.1 has none.
    pub id: String,
    /// Set when this computer makes the calls.
    pub address: Option<Ipv4Addr>,
}

/// What each computer tells the others about its user, so that only one of them calls the phone, and only
/// when the user is at none of them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Presence {
    pub is_used: bool,
    pub calls_phone: bool,
}

#[derive(Default)]
struct Known {
    list: Vec<Device>,
    /// What each computer last said about itself.
    said: HashMap<String, Presence>,
    /// The version of each computer's Pspsps. Those before 3.6 don't say.
    versions: HashMap<String, Option<Version>>,
    heard: HashMap<String, Instant>,
    refused: HashSet<String>,
}

pub struct Devices {
    path: PathBuf,
    /// A random name for this computer that never changes, even if the computer is renamed.
    pub own_id: String,
    known: Mutex<Known>,
}

impl Devices {
    pub fn open(root: &Path, settings: &Settings) -> Devices {
        let path = root.join("devices.json");
        let read: Value = std::fs::read(&path).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        let list = read.as_array().into_iter().flatten().map(|o| Device {
            name: text(o, "name").into(),
            key: text(o, "key").into(),
            id: text(o, "id").into(),
            address: text(o, "address").parse().ok(),
        }).filter(|d| !d.name.is_empty() && !d.key.is_empty()).collect();

        let id_file = root.join("computer-id");
        let saved = std::fs::read_to_string(&id_file).ok().or_else(|| settings.take_text("computerId")).unwrap_or_default();
        let own_id = if saved.len() == 20 { saved } else { random_text::<20>() };
        let _ = write_whole(&id_file, own_id.as_bytes());

        let devices = Devices { path, own_id, known: Mutex::new(Known { list, ..Known::default() }) };
        // Version 2.1 for Windows knew one Mac and kept it with the settings.
        if let (Some(key), Some(address), Some(name)) = (settings.take_text("macKey"), settings.take_text("macAddress"), settings.take_text("macName")) {
            let _ = devices.add(&name, "", &key, address.parse().ok());
        }
        devices
    }

    fn save(&self, known: &Known) -> std::io::Result<()> {
        let list: Vec<Value> = known.list.iter().map(|d| {
            let mut o = json!({"name": d.name, "key": d.key});
            if !d.id.is_empty() {
                o["id"] = json!(d.id);
            }
            if let Some(address) = d.address {
                o["address"] = json!(address.to_string());
            }
            o
        }).collect();
        write_whole(&self.path, &serde_json::to_vec_pretty(&list)?)?;
        only_for_me(&self.path, 0o600);
        Ok(())
    }

    pub fn names(&self) -> Vec<String> {
        self.known.lock().unwrap().list.iter().map(|d| d.name.clone()).collect()
    }
    fn to_call(&self) -> Vec<Device> {
        let known = self.known.lock().unwrap();
        known.list.iter().filter(|d| d.address.is_some() && !known.refused.contains(&d.key)).cloned().collect()
    }
    fn any_callers(&self) -> bool {
        self.known.lock().unwrap().list.iter().any(|d| d.address.is_none())
    }
    fn has_key(&self, key: &str) -> bool {
        self.known.lock().unwrap().list.iter().any(|d| d.key == key)
    }
    pub fn is_online(&self, name: &str) -> bool {
        self.known.lock().unwrap().heard.get(name).is_some_and(|at| at.elapsed() < Duration::from_secs(60))
    }
    /// What a computer that is there last said about itself.
    pub fn presence(&self, name: &str) -> Presence {
        if self.is_online(name) { self.known.lock().unwrap().said.get(name).copied().unwrap_or_default() } else { Presence::default() }
    }
    pub(crate) fn note_presence(&self, name: &str, from: &Value) {
        let said = Presence { is_used: flag(from, "isUsed"), calls_phone: flag(from, "callsPhone") };
        let mut known = self.known.lock().unwrap();
        known.said.insert(name.into(), said);
        known.versions.insert(name.into(), crate::claude::parse_version(&clean(text(from, "version"), 20)));
    }
    /// The version of a computer that is there: None if it hasn't said anything yet, Some(None) if it is too old to say.
    pub fn version(&self, name: &str) -> Option<Option<Version>> {
        if self.is_online(name) { self.known.lock().unwrap().versions.get(name).copied() } else { None }
    }
    pub fn is_refused(&self, name: &str) -> bool {
        let known = self.known.lock().unwrap();
        known.list.iter().any(|d| d.name == name && known.refused.contains(&d.key))
    }
    #[cfg(test)]
    pub fn forget_answers(&self) {
        self.known.lock().unwrap().heard.clear();
    }
    pub(crate) fn note_answer(&self, name: &str) {
        self.known.lock().unwrap().heard.insert(name.into(), Instant::now());
    }
    fn note_refusal(&self, key: &str) {
        self.known.lock().unwrap().refused.insert(key.into());
    }

    /// Saves a new connection in place of an older one with the same computer. Returns its name here.
    pub fn add(&self, name: &str, id: &str, key: &str, address: Option<Ipv4Addr>) -> std::io::Result<String> {
        let mut known = self.known.lock().unwrap();
        known.list.retain(|d| !(!d.id.is_empty() && d.id == id || d.name == name && (d.id.is_empty() || id.is_empty())));
        let mut unique = name.to_owned();
        for number in 2.. {
            if !known.list.iter().any(|d| d.name.to_lowercase() == unique.to_lowercase()) {
                break;
            }
            unique = format!("{name} {number}");
        }
        known.heard.remove(&unique);
        known.list.push(Device { name: unique.clone(), key: key.into(), id: id.into(), address });
        self.save(&known)?;
        Ok(unique)
    }

    fn remove(&self, name: &str) -> Option<Device> {
        let mut known = self.known.lock().unwrap();
        let at = known.list.iter().position(|d| d.name == name)?;
        let gone = known.list.remove(at);
        known.heard.remove(name);
        let _ = self.save(&known);
        Some(gone)
    }

    /// The name that belongs to a caller's key. Also notes that the computer is there.
    fn owner_of(&self, key: &str) -> Option<String> {
        let mut known = self.known.lock().unwrap();
        let name = known.list.iter().find(|d| d.address.is_none() && same_secret(&d.key, key))?.name.clone();
        known.heard.insert(name.clone(), Instant::now());
        Some(name)
    }
}

// The code that this computer is showing now

#[derive(Default)]
struct Shown {
    code: String,
    ends: Option<Instant>,
    tries_left: u32,
    joined: Option<String>,
}

#[derive(Default)]
pub struct Pairing(Mutex<Shown>);

impl Pairing {
    fn begin(&self, address: Ipv4Addr) -> String {
        let code = code::make(address);
        *self.0.lock().unwrap() = Shown { code: code.clone(), ends: Some(Instant::now() + Duration::from_secs(600)), tries_left: 5, joined: None };
        code
    }
    fn end(&self) {
        *self.0.lock().unwrap() = Shown::default();
    }
    /// The computer that used the code.
    pub fn new_device(&self) -> Option<String> {
        self.0.lock().unwrap().joined.clone()
    }
    /// Zero when the code no longer works.
    pub fn seconds_left(&self) -> u64 {
        let shown = self.0.lock().unwrap();
        match shown.ends {
            Some(ends) if shown.tries_left > 0 && !shown.code.is_empty() => ends.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u64,
            _ => 0,
        }
    }
    /// A code works once, for ten minutes, and stops after five wrong tries.
    fn accept(&self, typed: &str) -> bool {
        if self.seconds_left() == 0 {
            return false;
        }
        let mut shown = self.0.lock().unwrap();
        if !same_secret(typed, &shown.code) {
            shown.tries_left = shown.tries_left.saturating_sub(1);
            return false;
        }
        shown.code.clear();
        true
    }
    #[cfg(test)]
    pub fn expire(&self) {
        self.0.lock().unwrap().ends = Some(Instant::now());
    }
}

// Everything the app needs to know about other computers

struct Listening {
    address: Ipv4Addr,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
    listening: Option<Listening>,
    showing: bool,
    listen_until: Option<Instant>,
    running: HashSet<String>,
    news: u64,
    stopped: bool,
}

pub struct Link {
    pub store: Arc<Store>,
    pub devices: Devices,
    pub pairing: Pairing,
    settings: Arc<Settings>,
    own_name: String,
    own: Mutex<Presence>,
    state: Mutex<State>,
    wake: Condvar,
}

impl Link {
    pub fn new(store: Arc<Store>, settings: Arc<Settings>, own_name: String) -> Arc<Link> {
        let devices = Devices::open(&store.root, &settings);
        store.keep_only(&devices.names());
        Arc::new(Link { store, devices, pairing: Pairing::default(), settings, own_name, own: Mutex::default(), state: Mutex::default(), wake: Condvar::new() })
    }

    /// Starts calling new connections, and listens when that is needed. Runs again every ten seconds.
    pub fn update(self: &Arc<Link>) {
        self.update_at(platform::tailscale_address());
    }

    pub fn update_at(self: &Arc<Link>, address: Option<Ipv4Addr>) {
        let mut state = self.state.lock().unwrap();
        if state.stopped {
            return;
        }
        for device in self.devices.to_call() {
            if state.running.insert(device.key.clone()) {
                let me = self.clone();
                thread::spawn(move || me.keep_calling(&device));
            }
        }
        self.wake.notify_all();
        self.listen(&mut state, address);
    }

    /// Listens only while a computer calls this one or a code is shown, and only on its Tailscale address.
    fn listen(self: &Arc<Link>, state: &mut State, address: Option<Ipv4Addr>) {
        let wanted = state.showing || self.devices.any_callers() || state.listen_until.is_some_and(|t| Instant::now() < t);
        if !wanted {
            if let Some(old) = state.listening.take() {
                old.stop.store(true, Ordering::Relaxed);
            }
            return;
        }
        // Keep the old listener while Tailscale reconnects; replace it if the address changed.
        let Some(address) = address.filter(|a| state.listening.as_ref().is_none_or(|l| l.address != *a)) else { return };
        if let Some(old) = state.listening.take() {
            old.stop.store(true, Ordering::Relaxed);
        }
        // The last listener may still be closing.
        for _ in 0..12 {
            if let Ok(listener) = TcpListener::bind((address, PORT)) {
                let stop = Arc::new(AtomicBool::new(false));
                let (me, stopped) = (self.clone(), stop.clone());
                thread::spawn(move || me.serve(&listener, &stopped));
                state.listening = Some(Listening { address, stop });
                return;
            }
            if !state.showing {
                return; // tried again in ten seconds
            }
            thread::sleep(Duration::from_millis(60));
        }
    }

    pub fn stop(&self) {
        let mut state = self.state.lock().unwrap();
        state.stopped = true;
        if let Some(old) = state.listening.take() {
            old.stop.store(true, Ordering::Relaxed);
        }
        self.wake.notify_all();
    }

    /// Something changed here, so tell the others now.
    pub fn hurry(&self) {
        self.state.lock().unwrap().news += 1;
        self.wake.notify_all();
    }

    /// Ends a connection and tells the other computer. If that one makes the calls, it finds out at its
    /// next call, so this computer listens for another minute.
    pub fn disconnect(self: &Arc<Link>, name: &str) {
        let Some(gone) = self.devices.remove(name) else { return };
        self.store.keep_only(&self.devices.names());
        match gone.address {
            Some(address) => drop(thread::spawn(move || call(address, "POST /bye", Some(&gone.key), Some(&json!({})), 8))),
            None => self.state.lock().unwrap().listen_until = Some(Instant::now() + Duration::from_secs(60)),
        }
        self.update();
    }

    // Showing a code

    /// Starts listening and returns the code, or None if this computer can't listen.
    pub fn show_code(self: &Arc<Link>, address: Ipv4Addr) -> Option<String> {
        let mut state = self.state.lock().unwrap();
        state.showing = true;
        self.listen(&mut state, Some(address));
        if state.listening.is_none() {
            state.showing = false;
            return None;
        }
        Some(self.pairing.begin(address))
    }

    pub fn stop_showing(self: &Arc<Link>) {
        self.pairing.end();
        self.state.lock().unwrap().showing = false;
        self.update();
    }

    /// Answers a computer that sent a code. Returns None if the code is wrong.
    fn welcome(&self, ask: &Value) -> Option<Value> {
        let name = clean(text(ask, "machine"), 40).trim().to_owned();
        if name.is_empty() || !self.pairing.accept(text(ask, "code")) {
            return None;
        }
        let key = random_text::<40>();
        let name = self.devices.add(&name, &clean(text(ask, "id"), 40), &key, None).ok()?;
        self.store.keep_only(&self.devices.names());
        self.pairing.0.lock().unwrap().joined = Some(name);
        Some(json!({"key": key, "machine": self.own_name, "id": self.devices.own_id}))
    }

    // Listening

    fn serve(&self, listener: &TcpListener, stop: &AtomicBool) {
        let _ = listener.set_nonblocking(true);
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((client, _)) => self.serve_one(client),
                Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(100)),
                Err(_) => thread::sleep(Duration::from_millis(500)),
            }
        }
    }

    fn serve_one(&self, mut client: TcpStream) {
        let _ = client.set_nonblocking(false);
        let _ = client.set_write_timeout(Some(Duration::from_secs(10)));
        let (status, answer) = match self.handle(&mut client) {
            Ok(answer) => ("200 OK", answer),
            Err(status) => (status, json!({})),
        };
        let body = answer.to_string();
        let head = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        if client.write_all((head + &body).as_bytes()).is_err() {
            return;
        }
        // Closing while the caller is still sending could cost it the answer, so read the rest for a moment first.
        let _ = client.shutdown(Shutdown::Write);
        let _ = client.set_read_timeout(Some(Duration::from_millis(250)));
        let (started, mut rest) = (Instant::now(), [0; 16384]);
        while started.elapsed() < Duration::from_millis(500) && client.read(&mut rest).is_ok_and(|n| n > 0) {}
    }

    /// Everything but pairing needs the key of a connected computer.
    fn handle(&self, client: &mut TcpStream) -> Result<Value, &'static str> {
        const LATE: &str = "408 Request Timeout";
        const LARGE: &str = "413 Too Large";
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut data = vec![];
        let mut more = |data: &mut Vec<u8>| {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(LATE);
            }
            let _ = client.set_read_timeout(Some(left));
            let mut buffer = [0; 8192];
            match client.read(&mut buffer) {
                Ok(0) => Err("400 Bad Request"),
                Ok(count) => {
                    data.extend_from_slice(&buffer[..count]);
                    Ok(())
                }
                Err(_) => Err(LATE),
            }
        };
        let head_end = loop {
            match find(&data, b"\r\n\r\n") {
                Some(at) => break at,
                None if data.len() >= 16384 => return Err(LARGE),
                None => more(&mut data)?,
            }
        };
        let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
        let mut lines = head.split("\r\n");
        let request = lines.next().unwrap_or("");
        let headers: HashMap<String, &str> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.to_ascii_lowercase(), v.trim())).collect();
        let device = headers.get("x-pspsps-key").and_then(|key| self.devices.owner_of(key));
        if device.is_none() && !request.starts_with("POST /pair ") {
            return Err("401 Unauthorized");
        }
        let expected = headers.get("content-length").map_or(Some(0), |n| n.parse::<usize>().ok());
        let expected = expected.filter(|n| *n <= if device.is_none() { 1024 } else { 262_144 }).ok_or(LARGE)?;
        while data.len() - head_end - 4 < expected {
            more(&mut data)?;
        }
        let body: Value = serde_json::from_slice(&data[head_end + 4..head_end + 4 + expected]).unwrap_or_default();
        let path = request.rsplit_once(' ').map_or("", |r| r.0);
        match (path, device) {
            ("POST /pair", _) => self.welcome(&body).ok_or("403 Forbidden"),
            ("POST /sync", Some(device)) => {
                self.devices.note_presence(&device, &body);
                self.store.incoming(&body, &device);
                Ok(self.outgoing(&device))
            }
            ("POST /bye", Some(device)) => {
                self.devices.remove(&device);
                self.store.keep_only(&self.devices.names());
                Ok(json!({}))
            }
            ("GET /sounds", Some(_)) => Ok(sounds::own_recordings(&self.store.root)),
            _ => Err("404 Not Found"),
        }
    }

    // Entering a code

    /// Uses the code that another computer shows. Returns that computer's name, or what went wrong.
    pub fn join(self: &Arc<Link>, typed: &str) -> Result<String, String> {
        let address = code::address(typed).ok_or("That doesn't look like a code. It has ten letters and numbers, like 4K7QX-2M9TB.")?;
        if platform::tailscale_address() == Some(address) {
            return Err("That is this computer's own code. Type it on the other computer, or type the other computer's code here.".into());
        }
        let ask = json!({"code": code::normal(typed), "machine": self.own_name, "id": self.devices.own_id});
        let answer = call(address, "POST /pair", None, Some(&ask), 10).map_err(|e| match e {
            CallError::Refused => "The other computer didn't accept that code. Check it, or show a new one there.",
            CallError::NoAnswer => "The other computer didn't answer. Check that it is awake and still shows the code, and that Tailscale is connected on both.",
        })?;
        let (key, name) = (text(&answer, "key"), clean(text(&answer, "machine"), 60).trim().to_owned());
        if key.len() < 32 || !key.bytes().all(|c| c.is_ascii_alphanumeric()) || name.is_empty() {
            return Err("The other computer sent an answer this app doesn't know. Install the newest Pspsps on both computers.".into());
        }
        let name = self.devices.add(&name, &clean(text(&answer, "id"), 40), key, Some(address)).map_err(|e| format!("The connection couldn't be saved. {e}"))?;
        self.store.keep_only(&self.devices.names());
        // The other computer's own recordings, so that both sound the same. Nice to have.
        if let Ok(Value::Object(found)) = call(address, "GET /sounds", Some(key), None, 20) {
            self.keep_sounds(&found);
        }
        self.update();
        Ok(name)
    }

    fn keep_sounds(&self, found: &Map<String, Value>) {
        sounds::keep_recordings(&self.store.root, found);
        if found.contains_key("My pspsps") && self.settings.text(NEEDS_SOUND) == "Pspsps" {
            self.settings.set(NEEDS_SOUND, "My pspsps");
        }
    }

    // Keeping in touch

    fn keep_calling(&self, device: &Device) {
        while !self.state.lock().unwrap().stopped && self.devices.has_key(&device.key) {
            let known = self.state.lock().unwrap().news;
            let pause = match self.sync(device) {
                Ok(()) => if self.store.visible().iter().any(|s| s.status() != Default::default()) { 2 } else { 5 },
                Err(CallError::Refused) => {
                    self.devices.note_refusal(&device.key);
                    break;
                }
                Err(CallError::NoAnswer) => 10,
            };
            let state = self.state.lock().unwrap();
            let _ = self.wake.wait_timeout_while(state, Duration::from_secs(pause), |s| !s.stopped && s.news == known && self.devices.has_key(&device.key));
        }
        self.state.lock().unwrap().running.remove(&device.key);
    }

    /// The sessions, and whether the user is at this computer.
    fn outgoing(&self, name: &str) -> Value {
        let (mut all, own) = (self.store.outgoing(name, self.settings.flag(SHARE_QUESTIONS)), *self.own.lock().unwrap());
        all["isUsed"] = json!(own.is_used);
        all["callsPhone"] = json!(own.calls_phone);
        all["version"] = json!(env!("CARGO_PKG_VERSION"));
        all
    }
    pub fn set_presence(&self, own: Presence) {
        *self.own.lock().unwrap() = own;
    }

    fn sync(&self, device: &Device) -> Result<(), CallError> {
        let address = device.address.ok_or(CallError::NoAnswer)?;
        let answer = call(address, "POST /sync", Some(&device.key), Some(&self.outgoing(&device.name)), 8)?;
        if self.devices.has_key(&device.key) {
            self.devices.note_answer(&device.name);
            self.devices.note_presence(&device.name, &answer);
            self.store.incoming(&answer, &device.name);
        }
        Ok(())
    }
}

fn find(data: &[u8], wanted: &[u8]) -> Option<usize> {
    data.windows(wanted.len()).position(|w| w == wanted)
}

#[derive(Debug)]
enum CallError {
    Refused,
    NoAnswer,
}
impl From<std::io::Error> for CallError {
    fn from(_: std::io::Error) -> CallError {
        CallError::NoAnswer
    }
}

/// One small HTTP request. Plain sockets keep proxies out of the way; Tailscale encrypts the connection.
fn call(address: Ipv4Addr, request: &str, key: Option<&str>, body: Option<&Value>, seconds: u64) -> Result<Value, CallError> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut stream = TcpStream::connect_timeout(&SocketAddr::from((address, PORT)), Duration::from_secs(seconds))?;
    let content = body.map(Value::to_string).unwrap_or_default();
    let mut head = format!("{request} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n", content.len());
    if let Some(key) = key {
        head += &format!("X-Pspsps-Key: {key}\r\n");
    }
    stream.set_write_timeout(Some(Duration::from_secs(seconds)))?;
    stream.write_all((head + "\r\n" + &content).as_bytes())?;

    // The other side closes the connection after its answer.
    let (mut data, mut buffer) = (vec![], [0; 65536]);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || data.len() > 50_000_000 {
            return Err(CallError::NoAnswer);
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut buffer)? {
            0 => break,
            count => data.extend_from_slice(&buffer[..count]),
        }
    }
    let split = find(&data, b"\r\n\r\n").ok_or(CallError::NoAnswer)?;
    match String::from_utf8_lossy(&data[..split]).split(' ').nth(1) {
        Some("200") => serde_json::from_slice(&data[split + 4..]).map_err(|_| CallError::NoAnswer),
        Some("401" | "403") => Err(CallError::Refused),
        _ => Err(CallError::NoAnswer),
    }
}

