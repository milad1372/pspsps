//! The same program is the app, the hook command that Claude Code runs, and the installer.
#![cfg_attr(windows, windows_subsystem = "windows")]
use pspsps::{app, claude, core, platform};
use std::io::Read;

/// Never prints and never fails, so it cannot affect Claude Code.
fn run_hook() {
    let started = core::now();
    let mut data = vec![];
    let _ = std::io::stdin().read_to_end(&mut data);
    if let (Some(event), Ok(store)) = (core::event_from_hook(&String::from_utf8_lossy(&data), started), core::Store::open(&app::root())) {
        let env = |key: &str| std::env::var(key).unwrap_or_default();
        // Where the session started, which stays the same when Claude moves to another folder.
        let start = Some(env("CLAUDE_PROJECT_DIR")).filter(|f| !f.is_empty()).unwrap_or(event.folder.clone());
        let place = core::Place { folder: start, entry: env("CLAUDE_CODE_ENTRYPOINT"), ..platform::find_place() };
        store.record(&event, &place, &core::safe_id(&env("CLAUDE_CODE_BRIDGE_SESSION_ID")));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |word: &str| args.iter().any(|a| a == word);
    if has(claude::MARK) {
        return run_hook();
    }
    let result = match args.first().map(String::as_str) {
        Some("version") => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        // An update that the running app has downloaded and checked.
        #[cfg(windows)]
        Some("install") => platform::finish_update(),
        #[cfg(target_os = "linux")]
        Some("install") => platform::install().map(|text| println!("{text}")),
        #[cfg(target_os = "linux")]
        Some("uninstall") => {
            platform::ask_to_quit();
            platform::remove_itself().map(|()| println!("Pspsps was removed."))
        }
        // For install.sh and uninstall.sh on a Mac.
        Some("add-hooks") => std::env::current_exe().map_err(|e| e.to_string())
            .and_then(|me| claude::update_hooks(Some(&me.to_string_lossy()), claude::version())).map(|text| println!("{text}")),
        Some("remove-hooks") => claude::update_hooks(None, None).map(|text| println!("{text}")),
        _ => start(has("--welcome")),
    };
    if let Err(problem) = result {
        platform_say(&problem);
        std::process::exit(1);
    }
}

fn start(welcome: bool) -> Result<(), String> {
    #[cfg(windows)]
    if !platform::is_installed() && std::env::var_os("PSPSPS_NO_INSTALL").is_none() {
        return platform::offer_to_install();
    }
    if !platform::is_only_one() {
        return Err("Pspsps is already running. Look for the cat next to the clock.".into());
    }
    app::run(welcome)
}

#[cfg(windows)]
fn platform_say(text: &str) {
    platform::say(text);
}
#[cfg(not(windows))]
fn platform_say(text: &str) {
    eprintln!("{text}");
}
