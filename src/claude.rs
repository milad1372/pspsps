//! Adds the status hooks to Claude Code's settings, and removes them again.
use crate::core::{flag, list, now, text, write_whole};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A harmless word in each command, used to find our hooks again.
pub const MARK: &str = "pspsps-hook";
/// The marks of older versions.
const OLD_MARKS: [&str; 2] = ["claude-light-hook", "Pspsps/hook.ps1"];
const EVENTS: [&str; 15] = [
    "SessionStart", "UserPromptSubmit", "PreToolUse", "PermissionRequest", "PostToolUse", "PostToolUseFailure", "PostToolBatch", "PermissionDenied",
    "Elicitation", "ElicitationResult", "Notification", "Stop", "StopFailure", "Interrupt", "SessionEnd",
];

fn settings_file() -> PathBuf {
    let folder = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|f| !f.is_empty()).map(PathBuf::from);
    let path = folder.unwrap_or_else(|| home().join(".claude")).join("settings.json");
    // Some people keep the real file elsewhere and link to it.
    fs::canonicalize(&path).ok().filter(|p| p != &path && path.is_symlink()).unwrap_or(path)
}

pub fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default()
}

fn is_ours(hook: &Value) -> bool {
    let mut all = text(hook, "command").replace('\\', "/");
    for word in list(hook, "args").iter().filter_map(Value::as_str) {
        all = all + " " + word;
    }
    all.contains(MARK) || OLD_MARKS.iter().any(|m| all.contains(m))
}

/// Removes only our entries and leaves everyone else's as they are.
fn strip(hooks: &mut Map<String, Value>) {
    hooks.retain(|_, groups| {
        let Some(groups) = groups.as_array_mut() else { return true };
        let before = groups.len();
        groups.retain_mut(|group| {
            let Some(inner) = group.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
            let count = inner.len();
            inner.retain(|h| !is_ours(h));
            inner.len() == count || !inner.is_empty()
        });
        groups.len() == before || !groups.is_empty()
    });
}

fn hook(program: &str, version: Option<(u32, u32, u32)>) -> Value {
    if cfg!(windows) {
        // Starts the app directly, without a shell or a window. Claude Code never waits for the cat.
        if version.is_none_or(|v| v >= (2, 1, 335)) {
            return json!({"type": "command", "command": program, "args": [MARK], "async": true, "timeout": 15});
        }
        let command = format!("\"{}\" {MARK}", program.replace('\\', "/"));
        return json!({"type": "command", "command": command, "async": true, "timeout": 15});
    }
    // "|| true": if the app is ever deleted, Claude Code carries on as normal.
    json!({"type": "command", "command": format!("\"{program}\" {MARK} >/dev/null 2>&1 || true"), "timeout": 5})
}

/// Adds our hooks, or removes them when there is no program. Returns what it did, or why it didn't.
pub fn update_hooks(program: Option<&str>, version: Option<(u32, u32, u32)>) -> Result<String, String> {
    if program.is_some_and(|p| p.contains(if cfg!(windows) { &['"', '$', '`'][..] } else { &['"', '$', '`', '\\'][..] })) {
        return Err("The app's path contains characters that are not safe in a command.".into());
    }
    let path = settings_file();
    let shown = path.display();
    let before = match fs::read_to_string(&path) {
        Ok(text) => text.trim_start_matches('\u{feff}').to_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{shown} couldn't be read, so nothing was changed. {e}")),
    };
    if before.trim().is_empty() && program.is_none() {
        return Ok("Claude Code had no settings to clean up.".into());
    }
    let mut settings: Map<String, Value> = if before.trim().is_empty() { Map::new() } else {
        serde_json::from_str(&before).map_err(|e| format!("{shown} is not valid JSON, so nothing was changed. {e}"))?
    };
    let was = settings.clone();
    let mut hooks = match settings.get("hooks") {
        None => Map::new(),
        Some(Value::Object(hooks)) => hooks.clone(),
        Some(_) => return Err(format!("{shown} has hooks in a form this app doesn't know, so nothing was changed.")),
    };
    strip(&mut hooks);
    if let Some(program) = program {
        for name in EVENTS {
            // Claude Code before 2.1.335 doesn't know the Interrupt event.
            if name == "Interrupt" && version.is_some_and(|v| v < (2, 1, 335)) {
                continue;
            }
            let mut group = Map::new();
            if name == "PreToolUse" {
                group.insert("matcher".into(), json!("AskUserQuestion|ExitPlanMode"));
            }
            group.insert("hooks".into(), json!([hook(program, version)]));
            if let Some(groups) = hooks.entry(name).or_insert_with(|| json!([])).as_array_mut() {
                groups.push(Value::Object(group));
            }
        }
    }
    if hooks.is_empty() { drop(settings.shift_remove("hooks")) } else { drop(settings.insert("hooks".into(), Value::Object(hooks))) }
    let disabled = if flag(&Value::Object(settings.clone()), "disableAllHooks") && program.is_some() {
        "\nNote: \"disableAllHooks\" is on in your settings, so the cat gets no status until you turn it off."
    } else { "" };
    if settings == was {
        return Ok(format!("Claude Code's settings were already right.{disabled}"));
    }
    let trouble = |e: std::io::Error| format!("{shown} couldn't be changed. {e}");
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(trouble)?;
    }
    if !before.is_empty() {
        let mut backup = path.clone().into_os_string();
        backup.push(format!(".before-pspsps-{}", stamp(now() as i64)));
        fs::copy(&path, backup).map_err(trouble)?;
    }
    let permissions = fs::metadata(&path).ok().map(|m| m.permissions());
    write_whole(&path, (serde_json::to_string_pretty(&settings).unwrap_or_default() + "\n").as_bytes()).map_err(trouble)?;
    if let Some(permissions) = permissions {
        let _ = fs::set_permissions(&path, permissions);
    }
    Ok(format!("Updated {shown}{disabled}"))
}

/// Whether Claude Code reports to this program.
pub fn is_connected(program: &Path) -> bool {
    let read = |d: Vec<u8>| serde_json::from_slice::<Value>(d.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&d)).ok();
    let Some(settings) = fs::read(settings_file()).ok().and_then(read) else { return false };
    let program = program.to_string_lossy().replace('\\', "/");
    EVENTS.iter().filter(|e| **e != "Interrupt").all(|event| {
        let groups = settings.pointer(&format!("/hooks/{event}")).and_then(Value::as_array);
        groups.into_iter().flatten().flat_map(|g| list(g, "hooks")).any(|h| is_ours(h) && text(h, "command").replace('\\', "/").contains(&program))
    })
}

pub fn all_disabled() -> bool {
    fs::read(settings_file()).ok().and_then(|d| serde_json::from_slice::<Value>(&d).ok()).is_some_and(|s| flag(&s, "disableAllHooks"))
}

/// A UTC time such as 20261229-184500.
fn stamp(seconds: i64) -> String {
    let (days, rest) = (seconds.div_euclid(86400), seconds.rem_euclid(86400));
    // Days since 1 March of year 0, so that a leap day comes last.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153;
    let (day, month) = (day_of_year - (153 * m + 2) / 5 + 1, if m < 10 { m + 3 } else { m - 9 });
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}-{:02}{:02}{:02}", rest / 3600, rest / 60 % 60, rest % 60)
}

/// The version of Claude Code, if its command can be found.
pub fn version() -> Option<(u32, u32, u32)> {
    let mut command = if cfg!(windows) { Command::new("cmd.exe") } else { Command::new("claude") };
    if cfg!(windows) {
        command.args(["/c", "claude", "--version"]);
    } else {
        // An app that starts at login doesn't know the paths that the user's terminal knows.
        let more = [home().join(".local/bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()];
        let path = std::env::var_os("PATH").unwrap_or_default();
        if let Ok(path) = std::env::join_paths(std::env::split_paths(&path).chain(more)) {
            command.env("PATH", path);
        }
        command.arg("--version");
    }
    crate::platform::hide_console(&mut command);
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let started = Instant::now();
    while child.try_wait().ok()?.is_none() {
        if started.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().ok()?;
    parse_version(&String::from_utf8_lossy(&output.stdout))
}

pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    text.split(|c: char| !c.is_ascii_digit() && c != '.').find_map(|word| {
        let mut parts = word.split('.').map(str::parse);
        Some((parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dates_and_versions() {
        assert_eq!(stamp(1_798_590_565), "20261230-002925");
        assert_eq!(stamp(951_782_400), "20000229-000000");
        assert_eq!(parse_version("2.1.358 (Claude Code)"), Some((2, 1, 358)));
        assert_eq!(parse_version("nothing"), None);
    }
}
