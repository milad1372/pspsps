//! What Mac and Linux have in common.
use crate::core::{Local, Place};
use std::net::Ipv4Addr;

/// The Tailscale address of this computer, if Tailscale is connected.
pub fn tailscale_address() -> Option<Ipv4Addr> {
    let mut first: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a linked list that stays valid until freeifaddrs.
    unsafe {
        if libc::getifaddrs(&mut first) != 0 {
            return None;
        }
        let mut found = None;
        let mut next = first;
        while let Some(item) = next.as_ref() {
            next = item.ifa_next;
            if item.ifa_addr.is_null() || i32::from((*item.ifa_addr).sa_family) != libc::AF_INET {
                continue;
            }
            let name = std::ffi::CStr::from_ptr(item.ifa_name).to_string_lossy();
            let address = Ipv4Addr::from(u32::from_be((*item.ifa_addr.cast::<libc::sockaddr_in>()).sin_addr.s_addr));
            if (name.starts_with("utun") || name.starts_with("tailscale")) && crate::link::is_tailscale(address) {
                found = Some(address);
            }
        }
        libc::freeifaddrs(first);
        found
    }
}

pub fn local_time() -> Local {
    // SAFETY: localtime_r only fills the structure that it gets.
    let t = unsafe {
        let (now, mut t) = (libc::time(std::ptr::null_mut()), std::mem::zeroed::<libc::tm>());
        libc::localtime_r(&now, &mut t);
        t
    };
    Local { year: i64::from(t.tm_year) + 1900, month: i64::from(t.tm_mon) + 1, day: i64::from(t.tm_mday), seconds: i64::from(t.tm_hour * 3600 + t.tm_min * 60 + t.tm_sec) }
}

pub fn is_running(pid: u32) -> bool {
    // SAFETY: signal 0 only checks whether the process exists.
    let answer = unsafe { libc::kill(pid as i32, 0) };
    answer == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Claude Code starts hooks through a shell, so skip shells to find Claude Code itself.
/// `look` gives a process's parent, name and start time.
pub fn claude_process(look: impl Fn(u32) -> Option<(u32, String, f64)>) -> Place {
    // SAFETY: getppid has no conditions.
    let mut pid = unsafe { libc::getppid() } as u32;
    for _ in 0..5 {
        let Some((parent, name, start)) = (pid > 1).then(|| look(pid)).flatten() else { break };
        if !["sh", "bash", "zsh", "dash", "fish", "env"].contains(&name.as_str()) {
            return Place { pid, pid_start: start, ..Place::default() };
        }
        pid = parent;
    }
    Place::default()
}

/// A small program for a terminal: goes to the session's folder and continues it. It deletes itself.
/// The user's own shell starts Claude Code, because it knows where that is.
pub fn write_resume_script(place: &Place, id: &str) -> Result<std::path::PathBuf, String> {
    let folder = place.folder.replace('\'', "'\\''");
    let text = format!(
        "#!/bin/sh\nrm -f \"$0\"\ncd -- '{folder}' 2>/dev/null || cd\n\"${{SHELL:-/bin/sh}}\" -ic 'claude --resume {id}' && exit\n\
         echo\necho 'If this session did not open, run: claude --resume {id}'\nprintf 'Press Return to close. '\nread -r _\n");
    let file = crate::app::root().join("open").join(format!("{id}.command"));
    let trouble = |e: std::io::Error| format!("The session couldn't be opened. {e}");
    std::fs::create_dir_all(file.parent().unwrap_or(&file)).and_then(|()| crate::core::write_whole(&file, text.as_bytes())).map_err(trouble)?;
    crate::core::only_for_me(&file, 0o700);
    Ok(file)
}

/// Runs a small command and returns what it printed.
pub fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(program).args(args).stderr(std::process::Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && !text.is_empty()).then_some(text)
}
