//! Calls the user's phone through Pushover, a service that can play the user's own sounds there.
//! The calls go through the system's own curl, which knows the system's certificates and proxies.
use crate::core::write_whole;
use crate::platform;
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// The names that the user gives the two sounds at Pushover.
pub const SOUNDS: [&str; 2] = ["pspsps", "purr"];
/// How long both keys are.
pub const KEY: usize = 30;

#[derive(Clone, PartialEq)]
pub struct Keys {
    pub user: String,
    pub app: String,
}

impl Keys {
    /// Only what can be keys, so that nothing else ever leaves this computer in their place.
    pub fn new(user: &str, app: &str) -> Option<Keys> {
        let is_key = |k: &str| k.len() == KEY && k.bytes().all(|c| c.is_ascii_alphanumeric());
        (is_key(user) && is_key(app)).then(|| Keys { user: user.into(), app: app.into() })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub title: String,
    pub body: String,
    pub is_urgent: bool,
    /// A session's address at claude.ai/code, or nothing.
    pub link: String,
}

#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// Trying again won't help. This is what Pushover said.
    Refused(String),
    NoAnswer,
}

/// Which of our sounds the user has uploaded.
pub type Uploaded = [bool; 2];

/// A line of curl's own settings, which it reads from its input, so that no key shows in the list of programs.
fn setting(name: &str, value: &str) -> String {
    let mut safe = String::new();
    for c in value.chars() {
        match c {
            '\\' | '"' => safe.extend(['\\', c]),
            '\n' => safe.push_str("\\n"),
            c if c.is_control() => safe.push(' '),
            c => safe.push(c),
        }
    }
    format!("{name} = \"{safe}\"\n")
}

fn request(path: &str, fields: &[(&str, &str)], is_get: bool) -> Result<Value, Trouble> {
    let mut config = setting("url", &format!("https://api.pushover.net/1/{path}"));
    config += "silent\nproto = \"=https\"\nconnect-timeout = 10\nmax-time = 25\nwrite-out = \"\\n%{http_code}\"\n";
    if is_get {
        config += "get\n";
    }
    for (name, value) in fields {
        config += &setting("data-urlencode", &format!("{name}={value}"));
    }
    let mut command = Command::new(platform::curl());
    platform::hide_console(&mut command);
    let child = command.args(["-q", "--config", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let mut child = child.map_err(|_| Trouble::Refused("This needs the program curl, which this computer doesn't have.".into()))?;
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(config.as_bytes());
    }
    let out = child.wait_with_output().map_err(|_| Trouble::NoAnswer)?;
    read_answer(&String::from_utf8_lossy(&out.stdout))
}

/// The answer, with the number that curl puts on a line of its own at the end.
fn read_answer(text: &str) -> Result<Value, Trouble> {
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", text));
    let answer: Value = serde_json::from_str(body).unwrap_or_default();
    match code.trim().parse::<u16>().unwrap_or(0) {
        200 if answer["status"] == 1 => Ok(answer),
        429 => Err(Trouble::Refused("You have used all of this month's messages.".into())),
        200 | 400..=499 => {
            let why: Vec<&str> = answer["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let why = crate::core::clean(&why.join(", "), 140);
            Err(Trouble::Refused(if why.is_empty() { "Pushover refused this. Check both keys.".into() } else { format!("Pushover says: {why}.") }))
        }
        _ => Err(Trouble::NoAnswer),
    }
}

/// Checks the keys, sees which sounds are there, and makes the phone call once.
pub fn connect(keys: &Keys) -> Result<Uploaded, Trouble> {
    request("users/validate.json", &[("token", &keys.app), ("user", &keys.user)], false)?;
    let uploaded = uploaded(keys)?;
    let hello = Message { title: "Pspsps".into(), body: "This is how a session calls you.".into(), is_urgent: true, link: String::new() };
    send_once(keys, &hello, uploaded)?;
    Ok(uploaded)
}

pub fn uploaded(keys: &Keys) -> Result<Uploaded, Trouble> {
    let answer = request("sounds.json", &[("token", &keys.app)], true)?;
    Ok(SOUNDS.map(|name| answer["sounds"].get(name).is_some()))
}

fn send_once(keys: &Keys, message: &Message, uploaded: Uploaded) -> Result<(), Trouble> {
    let which = usize::from(!message.is_urgent);
    // Yesterday's calls are of no use, so they go by themselves.
    let mut fields = vec![("token", keys.app.as_str()), ("user", &keys.user), ("title", &message.title), ("message", &message.body), ("ttl", "86400")];
    // Without our sound, the user's usual one plays.
    if uploaded[which] {
        fields.push(("sound", SOUNDS[which]));
    }
    if !message.link.is_empty() {
        fields.extend([("url", message.link.as_str()), ("url_title", "Open the session")]);
    }
    request("messages.json", &fields, false).map(drop)
}

/// Tries three times when there is no answer. Returns which sounds are there now.
pub fn send(keys: &Keys, message: &Message, mut there: Uploaded) -> Result<Uploaded, Trouble> {
    // The user may have uploaded a sound since.
    if !there[usize::from(!message.is_urgent)] && let Ok(now) = uploaded(keys) {
        there = now;
    }
    for wait in [10, 30, 0] {
        match send_once(keys, message, there) {
            Err(Trouble::NoAnswer) if wait > 0 => std::thread::sleep(Duration::from_secs(wait)),
            answer => return answer.map(|()| there),
        }
    }
    Err(Trouble::NoAnswer)
}

/// Puts what the user uploads to Pushover in a folder of its own.
pub fn write_files(root: &Path) -> std::io::Result<PathBuf> {
    let folder = root.join("phone");
    std::fs::create_dir_all(&folder)?;
    write_whole(&folder.join("pspsps.mp3"), include_bytes!("../assets/pspsps.mp3"))?;
    write_whole(&folder.join("purr.mp3"), include_bytes!("../assets/purr.mp3"))?;
    write_whole(&folder.join("icon.png"), include_bytes!("../assets/icon-256.png"))?;
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_settings() {
        assert!(Keys::new(&"a1".repeat(15), &"Z".repeat(30)).is_some());
        assert!(Keys::new(&"a1".repeat(15), &"Z".repeat(29)).is_none());
        assert!(Keys::new(&"a\"".repeat(15), &"Z".repeat(30)).is_none());
        assert_eq!(setting("data-urlencode", "message=a \"b\" \\ c\nurl = x"), "data-urlencode = \"message=a \\\"b\\\" \\\\ c\\nurl = x\"\n");
    }

    #[test]
    fn answers() {
        assert!(read_answer("{\"status\":1,\"request\":\"x\"}\n200").is_ok());
        let refused = |text: &str| match read_answer(text) {
            Err(Trouble::Refused(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(refused("{\"user\":\"invalid\",\"errors\":[\"user identifier is invalid\"],\"status\":0}\n400"), "Pushover says: user identifier is invalid.");
        assert_eq!(refused("{}\n429"), "You have used all of this month's messages.");
        assert_eq!(refused("\n403"), "Pushover refused this. Check both keys.");
        assert_eq!([read_answer("\n000"), read_answer(""), read_answer("oops\n502")].map(|a| a.unwrap_err()), [Trouble::NoAnswer, Trouble::NoAnswer, Trouble::NoAnswer]);
    }
}
