//! The user's choices, in one small file.
use crate::core::{only_for_me, write_whole};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const SOUND_NEEDS: &str = "soundWhenNeeded";
pub const SOUND_DONE: &str = "soundWhenDone";
pub const NOTIFY: &str = "notifications";
pub const CAT: &str = "catEars";
pub const PULSE: &str = "pulse";
pub const FINISHED_FIRST: &str = "finishedBeforeWorking";
pub const SOUNDS_FOR_OTHERS: &str = "soundsForOthers";
pub const NEEDS_SOUND: &str = "needsSound";
pub const DONE_SOUND: &str = "doneSound";
pub const FOUND_MY_SOUND: &str = "foundMySound";
/// Call a second time when the user doesn't come.
pub const CALL_AGAIN: &str = "callAgain";
/// No sounds and notifications until this time.
pub const MUTED_UNTIL: &str = "mutedUntil";
/// Call the phone too, with these keys. A problem stops it until the user has seen to it.
pub const PHONE: &str = "phone";
pub const PHONE_USER: &str = "phoneUser";
pub const PHONE_APP: &str = "phoneApp";
pub const PHONE_NAMES: &str = "phoneNames";
pub const PHONE_PROBLEM: &str = "phoneProblem";
/// Include what Claude asks, in calls to the phone and on connected computers.
pub const PHONE_QUESTIONS: &str = "phoneQuestions";
pub const SHARE_QUESTIONS: &str = "shareQuestions";
/// No calls between these hours, except about these projects. Until the last time, the user has turned them off.
pub const QUIET_HOURS: &str = "quietHours";
pub const QUIET_FROM: &str = "quietFrom";
pub const QUIET_UNTIL: &str = "quietUntil";
pub const QUIET_EXCEPT: &str = "quietExcept";
pub const QUIET_OFF: &str = "quietOffUntil";
/// Ask GitHub once a day for a newer Pspsps, and install it without asking.
pub const LOOK_FOR_UPDATES: &str = "lookForUpdates";
pub const INSTALL_UPDATES: &str = "installUpdates";
pub const LAST_LOOK: &str = "lastLook";
/// The version that ran last.
pub const LAST_VERSION: &str = "lastVersion";
/// The app was connected to Claude Code before.
pub const SET_UP: &str = "setUp";
/// The user said "Not Now".
pub const NOT_NOW: &str = "notNow";

pub struct Settings {
    /// Whether there was a file with choices when the app started.
    pub was_there: bool,
    path: PathBuf,
    data: Mutex<Map<String, Value>>,
}

impl Settings {
    pub fn open(root: &Path) -> Settings {
        let path = root.join("settings.json");
        let read = std::fs::read(&path).ok().and_then(|d| serde_json::from_slice(&d).ok());
        let mut data = match read {
            Some(Value::Object(data)) => data,
            _ => Map::new(),
        };
        // The name it had in the first Windows app.
        if let Some(old) = data.remove("soundsForMac") {
            data.entry(SOUNDS_FOR_OTHERS).or_insert(old);
        }
        Settings { was_there: path.exists(), path, data: Mutex::new(data) }
    }

    fn get(&self, key: &str) -> Option<Value> {
        self.data.lock().unwrap().get(key).cloned()
    }

    pub fn flag(&self, key: &str) -> bool {
        self.get(key).and_then(|v| v.as_bool()).unwrap_or(!matches!(key, NOTIFY | FOUND_MY_SOUND | SET_UP | NOT_NOW | PHONE | PHONE_QUESTIONS | SHARE_QUESTIONS | QUIET_HOURS | INSTALL_UPDATES))
    }

    pub fn number(&self, key: &str) -> f64 {
        let default = match key {
            QUIET_FROM => 22.0,
            QUIET_UNTIL => 7.0,
            _ => 0.0,
        };
        self.get(key).and_then(|v| v.as_f64()).unwrap_or(default)
    }

    pub fn names(&self, key: &str) -> Vec<String> {
        self.get(key).and_then(|v| v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())).unwrap_or_default()
    }
    /// Puts a name in the list, or takes it out.
    pub fn flip_name(&self, key: &str, name: &str) {
        let mut all = self.names(key);
        if let Some(at) = all.iter().position(|n| n == name) {
            all.remove(at);
        } else {
            all.push(name.into());
        }
        self.set(key, all);
    }

    pub fn text(&self, key: &str) -> String {
        let default = match key {
            NEEDS_SOUND => "Pspsps",
            DONE_SOUND => "Purr",
            _ => "",
        };
        self.get(key).and_then(|v| v.as_str().map(String::from)).unwrap_or_else(|| default.into())
    }

    pub fn set(&self, key: &str, value: impl Into<Value>) {
        let mut data = self.data.lock().unwrap();
        data.insert(key.into(), value.into());
        self.save(&data);
    }

    pub fn take_text(&self, key: &str) -> Option<String> {
        let mut data = self.data.lock().unwrap();
        let old = data.shift_remove(key)?;
        self.save(&data);
        old.as_str().map(String::from)
    }

    fn save(&self, data: &Map<String, Value>) {
        if let Ok(text) = serde_json::to_vec_pretty(data) {
            let _ = write_whole(&self.path, &text);
            only_for_me(&self.path, 0o600);
        }
    }
}
