//! Windows: the taskbar icon, its menu, sounds and installing.
use super::{SharedMenu, Signal, Signals};
use crate::cat::Look;
use crate::claude;
use crate::core::{Local, Place, clean};
use crate::settings::Settings;
use crate::watch::{Action, Item};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::net::Ipv4Addr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Media::Audio::*;
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetTickCount};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const PULSE_STEPS: u32 = 14;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn from_wide(text: &[u16]) -> String {
    String::from_utf16_lossy(&text[..text.iter().position(|c| *c == 0).unwrap_or(text.len())])
}
/// Copies text into a fixed field, cut to fit.
fn put<const N: usize>(field: &mut [u16; N], text: &str) {
    let mut at = 0;
    for c in text.chars() {
        let mut units = [0; 2];
        let units = c.encode_utf16(&mut units);
        if at + units.len() >= N {
            break;
        }
        field[at..at + units.len()].copy_from_slice(units);
        at += units.len();
    }
    field[at] = 0;
}

pub fn data_folder() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map_or_else(|| claude::home().join("AppData/Local"), PathBuf::from).join("Pspsps")
}

pub fn computer_name() -> String {
    clean(&std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()), 60)
}

pub fn hide_console(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW);
}

pub fn open(target: &str) {
    // SAFETY: all strings end with a zero and live through the call.
    unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(target).as_ptr(), null(), null(), SW_SHOWNORMAL) };
}

/// Whether an app on this computer opens claude:// links.
pub fn has_claude_app() -> bool {
    let (name, mut length) = (wide("claude"), 0);
    // An app from an installer is in the registry; one from a package only answers to the second question.
    // SAFETY: the names end with a zero. Without a place for the answer, Windows only says whether there is one.
    unsafe {
        RegGetValueW(HKEY_CLASSES_ROOT, name.as_ptr(), wide("URL Protocol").as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), null_mut()) == ERROR_SUCCESS
            || (AssocQueryStringW(ASSOCF_IS_PROTOCOL, ASSOCSTR_FRIENDLYAPPNAME, name.as_ptr(), null(), null_mut(), &mut length) >= 0 && length > 1)
    }
}

pub fn migrate(_: &Settings) {}

/// The Tailscale address of this computer, if Tailscale is connected.
pub fn tailscale_address() -> Option<Ipv4Addr> {
    let mut buffer: Vec<u64> = vec![0; 4096];
    // SAFETY: the buffer is aligned and its size is given; the lists in it are only read while it lives.
    unsafe {
        for _ in 0..3 {
            let mut size = (buffer.len() * 8) as u32;
            let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
            match GetAdaptersAddresses(u32::from(AF_INET), flags, null(), buffer.as_mut_ptr().cast(), &mut size) {
                ERROR_SUCCESS => break,
                ERROR_BUFFER_OVERFLOW => buffer = vec![0; size as usize / 8 + 1024],
                _ => return None,
            }
        }
        let text = |p: *const u16| if p.is_null() { String::new() } else { from_wide(std::slice::from_raw_parts(p, (0..).take_while(|i| *p.add(*i) != 0).count())) };
        let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while let Some(adapter) = next.as_ref() {
            next = adapter.Next;
            if !(text(adapter.FriendlyName) + &text(adapter.Description)).to_lowercase().contains("tailscale") {
                continue;
            }
            let mut address = adapter.FirstUnicastAddress;
            while let Some(found) = address.as_ref() {
                address = found.Next;
                let socket = found.Address.lpSockaddr;
                if !socket.is_null() && (*socket).sa_family == AF_INET {
                    let ip = Ipv4Addr::from(u32::from_be((*socket.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr));
                    if crate::link::is_tailscale(ip) {
                        return Some(ip);
                    }
                }
            }
        }
    }
    None
}

// Processes

/// When a process started, or None if it can't be opened. The flag says that it has ended.
fn start_of(pid: u32) -> Option<(f64, bool)> {
    // SAFETY: the handle is closed again, and the times are written into our own variables.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let [made, ended, kernel, user] = &mut times;
        let fine = GetProcessTimes(handle, made, ended, kernel, user) != 0;
        let mut code = 0;
        let has_ended = GetExitCodeProcess(handle, &mut code) != 0 && code != STILL_ACTIVE as u32;
        CloseHandle(handle);
        let ticks = u64::from(times[0].dwHighDateTime) << 32 | u64::from(times[0].dwLowDateTime);
        // Windows counts tenths of microseconds since 1601.
        fine.then(|| ((ticks as f64 / 1e7 - 11_644_473_600.0) * 1000.0).round() / 1000.0).map(|t| (t, has_ended))
    }
}

pub fn is_alive(place: &Place) -> bool {
    match start_of(place.pid) {
        Some((start, has_ended)) => !has_ended && (start - place.pid_start).abs() < 1.0,
        // SAFETY: only reads this thread's last error.
        None => (unsafe { GetLastError() }) == ERROR_ACCESS_DENIED,
    }
}

/// The window that a program shows, as far as Windows can tell. One program can have several, so prefer one
/// whose title contains a word.
fn window_of(pid: u32, word: &str) -> HWND {
    struct Search<'a> {
        pid: u32,
        word: &'a str,
        found: HWND,
    }
    unsafe extern "system" fn check(window: HWND, search: LPARAM) -> i32 {
        // SAFETY: `search` is the address that window_of passed on, and it is still there.
        unsafe {
            let search = &mut *(search as *mut Search);
            let mut owner = 0;
            GetWindowThreadProcessId(window, &mut owner);
            if owner == search.pid && IsWindowVisible(window) != 0 && GetWindow(window, GW_OWNER).is_null() {
                let mut title = [0u16; 300];
                GetWindowTextW(window, title.as_mut_ptr(), 300);
                let is_it = search.word.is_empty() || from_wide(&title).to_lowercase().contains(search.word);
                if search.found.is_null() || is_it {
                    search.found = window;
                }
                return i32::from(!is_it);
            }
            1
        }
    }
    let mut search = Search { pid, word, found: null_mut() };
    // SAFETY: EnumWindows calls `check` only before it returns.
    unsafe { EnumWindows(Some(check), &raw mut search as LPARAM) };
    search.found
}

/// Finds Claude Code (the first ancestor that is not a shell) and the window it runs in.
pub fn find_place() -> Place {
    let mut parents: HashMap<u32, (u32, String)> = HashMap::new();
    // SAFETY: the entry has its size set, as Windows asks, and the snapshot is closed again.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Place::default();
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            parents.insert(entry.th32ProcessID, (entry.th32ParentProcessID, from_wide(&entry.szExeFile).to_lowercase()));
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    let mut place = Place::default();
    let (mut at, mut child_start) = (std::process::id(), f64::MAX);
    for _ in 0..15 {
        let Some(parent) = parents.get(&at).map(|p| p.0).filter(|p| *p > 4) else { break };
        let (Some((_, name)), Some((start, _))) = (parents.get(&parent), start_of(parent)) else { break };
        if start > child_start + 1.0 {
            break; // the real parent has gone and its number was reused
        }
        (at, child_start) = (parent, start);
        let is_shell = ["sh.exe", "bash.exe", "cmd.exe", "powershell.exe", "pwsh.exe", "conhost.exe", "env.exe"].contains(&name.as_str());
        if place.pid == 0 && !is_shell {
            (place.pid, place.pid_start) = (at, start);
        }
        if name == "explorer.exe" {
            break;
        }
        if place.pid != 0 && !window_of(at, "").is_null() {
            (place.host, place.host_start) = (at, start);
            place.app = name.trim_end_matches(".exe").into();
            break;
        }
    }
    place
}

pub fn bring_forward(place: &Place) {
    if place.host == 0 || !is_alive(&Place { pid: place.host, pid_start: place.host_start, ..Place::default() }) {
        return;
    }
    let window = window_of(place.host, &super::folder_name(&place.folder));
    if !window.is_null() {
        // SAFETY: Windows checks the handle itself.
        unsafe {
            if IsIconic(window) != 0 {
                ShowWindow(window, SW_RESTORE);
            }
            SetForegroundWindow(window);
        }
    }
}

/// Whether the user used the computer in the last minute.
pub fn is_used() -> bool {
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: the structure has its size set.
    unsafe { GetLastInputInfo(&mut last) != 0 && GetTickCount().wrapping_sub(last.dwTime) < 60_000 }
}

/// Windows 10 and later bring this along.
pub fn curl() -> PathBuf {
    PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("curl.exe")
}

/// Whether the session's window is in front, and the user used the computer in the last minute. `others` are the
/// places of the other sessions, because one window can hold several.
pub fn is_in_front(place: &Place, others: &[&Place]) -> bool {
    // SAFETY: Windows checks the window itself.
    unsafe {
        if place.host == 0 || !is_used() {
            return false;
        }
        let (window, mut owner, mut title) = (GetForegroundWindow(), 0, [0u16; 300]);
        GetWindowThreadProcessId(window, &mut owner);
        GetWindowTextW(window, title.as_mut_ptr(), 300);
        let folder = super::folder_name(&place.folder);
        owner == place.host && (!others.iter().any(|o| o.host == place.host) || (!folder.is_empty() && from_wide(&title).to_lowercase().contains(&folder)))
    }
}

/// Where the claude command is. Windows itself would also look in the current folder, which may be anyone's.
fn claude_program() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders = std::env::split_paths(&path).chain([claude::home().join(".local/bin")]).chain(std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("npm")));
    folders.filter(|f| f.is_absolute()).flat_map(|f| [f.join("claude.exe"), f.join("claude.cmd")]).find(|p| p.is_file())
}

pub fn continue_in_terminal(place: &Place, id: &str) -> Result<(), String> {
    let program = claude_program().ok_or_else(|| format!("The claude command wasn't found. To continue the session yourself, run:\n\nclaude --resume {id}"))?;
    let folder = Some(PathBuf::from(&place.folder)).filter(|f| f.is_absolute() && f.is_dir()).unwrap_or_else(claude::home);
    // /k keeps the window, so that the user can read what Claude Code said last.
    let line = format!("/s /k \"\"{}\" --resume {id}\"", program.display().to_string().replace('/', "\\"));
let terminal = std::env::var("ComSpec").unwrap_or_else(|_| "C:\\Windows\\System32\\cmd.exe".into());
    // SAFETY: all texts end with a zero and live through the call. The shell gives the terminal its own window,
    // input and output; a number above 32 means that it started.
    let answer = unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(&terminal).as_ptr(), wide(&line).as_ptr(), wide(&folder.to_string_lossy()).as_ptr(), SW_SHOWNORMAL) };
    if answer as usize > 32 { Ok(()) } else { Err(format!("The terminal couldn't start. To continue the session yourself, run:\n\nclaude --resume {id}")) }
}

pub fn reduces_motion() -> bool {
    let mut on: i32 = 1;
    // SAFETY: this setting is one number, written into `on`.
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    on == 0
}

// Sounds

pub fn has_system_sound(name: &str) -> bool {
    ["chimes", "ding", "notify", "tada"].contains(&name) && media(name).exists()
}
fn media(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Media").join(format!("{name}.wav"))
}
pub fn play_system_sound(name: &str) -> bool {
    let file = media(name);
    // SAFETY: the name ends with a zero; Windows copies it before it returns.
    file.exists() && unsafe { PlaySoundW(wide(&file.to_string_lossy()).as_ptr(), null_mut(), SND_FILENAME | SND_ASYNC | SND_NODEFAULT) } != 0
}
pub fn play(data: Cow<'static, [u8]>) {
    /// Windows reads the sound from here while it plays.
    static PLAYING: Mutex<Option<Cow<'static, [u8]>>> = Mutex::new(None);
    let mut playing = PLAYING.lock().unwrap();
    // SAFETY: the first call stops the old sound before its data goes; the new data stays until the next call.
    unsafe {
        PlaySoundW(null(), null_mut(), 0);
        let data = playing.insert(data);
        PlaySoundW(data.as_ptr().cast(), null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

// Starting with Windows, installing and removing

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub fn starts_at_login() -> bool {
    // SAFETY: both names end with a zero, and nothing is written.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide("Pspsps").as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), null_mut()) == ERROR_SUCCESS }
}

pub fn local_time() -> Local {
    // SAFETY: GetLocalTime only fills the structure that it gets.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    Local { year: t.wYear.into(), month: t.wMonth.into(), day: t.wDay.into(), seconds: i64::from(t.wHour) * 3600 + i64::from(t.wMinute) * 60 + i64::from(t.wSecond) }
}

pub fn set_starts_at_login(on: bool) -> Result<(), String> {
    let (key, name, value) = (wide(RUN), wide("Pspsps"), wide(&format!("\"{}\"", installed_path().display())));
    // SAFETY: the texts end with a zero, and the size is given in bytes.
    let answer = unsafe {
        if on {
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, value.as_ptr().cast(), value.len() as u32 * 2)
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr())
        }
    };
    if answer == ERROR_SUCCESS || (!on && answer == ERROR_FILE_NOT_FOUND) { Ok(()) } else { Err(std::io::Error::from_raw_os_error(answer as i32).to_string()) }
}

fn installed_path() -> PathBuf {
    crate::app::root().join("Pspsps.exe")
}

/// What Claude Code's hooks start.
pub fn program() -> PathBuf {
    if is_installed() { installed_path() } else { std::env::current_exe().unwrap_or_default() }
}

pub fn is_in_place() -> bool {
    is_installed()
}

pub fn is_installed() -> bool {
    let same = |a: PathBuf, b: PathBuf| fs::canonicalize(a).ok().zip(fs::canonicalize(b).ok()).is_some_and(|(a, b)| a == b);
    std::env::current_exe().is_ok_and(|me| same(me, installed_path()))
}

fn ask(text: &str, buttons: MESSAGEBOX_STYLE) -> bool {
    // SAFETY: both texts end with a zero.
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide("Pspsps").as_ptr(), buttons | MB_SETFOREGROUND) == IDOK }
}
pub fn say(text: &str) {
    ask(text, MB_OK);
}

/// The version that a program says it has.
fn version_of(file: &Path) -> Option<(u32, u32, u32)> {
    let name = wide(&file.to_string_lossy());
    // SAFETY: the buffer is as large as the system asks for, and the pointer that VerQueryValueW gives points into it.
    unsafe {
        let size = GetFileVersionInfoSizeW(name.as_ptr(), null_mut());
        let mut data = vec![0u8; size as usize];
        if size == 0 || GetFileVersionInfoW(name.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let (mut found, mut length) = (null_mut(), 0);
        if VerQueryValueW(data.as_ptr().cast(), wide("\\").as_ptr(), &mut found, &mut length) == 0 || (length as usize) < size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        let info = found.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        Some((info.dwFileVersionMS >> 16, info.dwFileVersionMS & 0xFFFF, info.dwFileVersionLS >> 16))
    }
}

pub fn offer_to_install() -> Result<(), String> {
    let update = installed_path().exists();
    let is_older = version_of(&installed_path()) > Some(crate::VERSION);
    let question = super::install_question(update, version_of(&installed_path()));
    // Going back to an older version is not what Return should do.
    if !ask(&question, MB_OKCANCEL | if is_older { MB_ICONWARNING | MB_DEFBUTTON2 } else { MB_ICONQUESTION }) {
        return Ok(());
    }
    install(update).map_err(|e| format!("Pspsps couldn't be installed.\n\n{e}"))?;
    Command::new(installed_path()).arg("--welcome").spawn().map(drop).map_err(|e| e.to_string())
}

/// Starts the new version, which then puts itself in this one's place.
pub fn install_update(file: &Path, _: &str) -> Result<(), String> {
    Command::new(file).arg("install").spawn().map(drop).map_err(|e| format!("Windows didn't start the new version. {e}"))
}

/// The new version's part of an update. Whatever happens, a cat runs afterwards.
pub fn finish_update() -> Result<(), String> {
    let result = install(true).map_err(|e| format!("Pspsps couldn't be updated.\n\n{e}"));
    let _ = Command::new(installed_path()).spawn();
    result
}

/// Copies the app to its own folder and connects it to Claude Code.
fn install(update: bool) -> Result<(), String> {
    let trouble = |e: std::io::Error| e.to_string();
    if !ask_to_quit() {
        return Err("The Pspsps that is running now didn't stop. Click the cat, choose Quit Pspsps, and open this again.".into());
    }
    let (root, to) = (crate::app::root(), installed_path());
    fs::create_dir_all(&root).map_err(trouble)?;
    let app = std::env::current_exe().and_then(fs::read).map_err(trouble)?;
    // A hook may be running the old copy right now. Windows allows it to be renamed, not replaced.
    let old = root.join(format!("Pspsps.exe.{}.old", crate::core::now() as u64));
    if to.exists() {
        fs::rename(&to, &old).map_err(trouble)?;
    }
    if let Err(e) = fs::write(&to, app) {
        let _ = fs::remove_file(&to);
        let _ = fs::rename(&old, &to);
        return Err(e.to_string());
    }
    claude::update_hooks(Some(&to.to_string_lossy()), claude::version())?;
    if !update {
        set_starts_at_login(true)?;
    }
    // The first version was a PowerShell script.
    for name in ["hook.ps1", "setup.ps1", "config.json"] {
        let _ = fs::remove_file(root.join(name));
    }
    let _ = fs::remove_dir_all(root.join("outbox"));
    Ok(())
}

pub fn remove_itself() -> Result<(), String> {
    claude::update_hooks(None, None)?;
    set_starts_at_login(false)?;
    let root = crate::app::root();
    for name in ["sessions", "sounds"] {
        let _ = fs::remove_dir_all(root.join(name));
    }
    for name in ["settings.json", "devices.json", "computer-id", "lock"] {
        let _ = fs::remove_file(root.join(name));
    }
    say(&format!("Pspsps was removed. You can now delete the app itself:\n\n{}", installed_path().display()));
    Ok(())
}

// One cat at a time. The names are the same as in version 2, so that each version can replace the other.

thread_local! {
    static QUIT: Cell<HANDLE> = const { Cell::new(null_mut()) };
}

pub fn is_only_one() -> bool {
    if let Ok(files) = fs::read_dir(crate::app::root()) {
        for file in files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "old")) {
            let _ = fs::remove_file(file);
        }
    }
    // SAFETY: both handles stay open until the app ends, which is what keeps the names taken.
    unsafe {
        let only = CreateMutexW(null(), 0, wide("Local\\PspspsApp").as_ptr());
        if !only.is_null() && !matches!(WaitForSingleObject(only, 0), WAIT_OBJECT_0 | WAIT_ABANDONED) {
            return false;
        }
        QUIT.set(CreateEventW(null(), 1, 0, wide("Local\\PspspsQuit").as_ptr()));
    }
    true
}

pub fn wants_to_quit() -> bool {
    let quit = QUIT.get();
    // SAFETY: the handle belongs to this thread's app.
    !quit.is_null() && unsafe { WaitForSingleObject(quit, 0) } == WAIT_OBJECT_0
}

/// Returns whether the running app, if there is one, has stopped.
fn ask_to_quit() -> bool {
    // SAFETY: the handles are closed again after use.
    unsafe {
        let quit = CreateEventW(null(), 1, 0, wide("Local\\PspspsQuit").as_ptr());
        let only = CreateMutexW(null(), 0, wide("Local\\PspspsApp").as_ptr());
        SetEvent(quit);
        let has_stopped = matches!(WaitForSingleObject(only, 8000), WAIT_OBJECT_0 | WAIT_ABANDONED);
        if has_stopped {
            ReleaseMutex(only);
        }
        ResetEvent(quit);
        CloseHandle(only);
        CloseHandle(quit);
        has_stopped
    }
}

// The taskbar icon

const ICON_ID: u32 = 1;
const CALL: u32 = WM_APP + 1;

/// A picture as Windows wants it: blue, green, red and alpha, with the colours already multiplied by the alpha.
fn bitmap(look: &Look, size: usize) -> HBITMAP {
    // SAFETY: Windows allocates size x size x 4 bytes for this description, and exactly that is written.
    unsafe {
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: size as i32, biHeight: -(size as i32), biPlanes: 1, biBitCount: 32, ..info.bmiHeader };
        let mut bits = null_mut();
        let image = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !image.is_null() && !bits.is_null() {
            let to = std::slice::from_raw_parts_mut(bits.cast::<u8>(), size * size * 4);
            for (to, p) in to.chunks_mut(4).zip(look.draw(size).rgba.chunks(4)) {
                let part = |c: u8| (u32::from(c) * u32::from(p[3]) / 255) as u8;
                to.copy_from_slice(&[part(p[2]), part(p[1]), part(p[0]), p[3]]);
            }
        }
        image
    }
}

fn icon(look: &Look, size: usize) -> HICON {
    // SAFETY: the icon gets its own copy of both bitmaps, so they are deleted here.
    unsafe {
        let color = bitmap(look, size);
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, vec![0u8; size.div_ceil(16) * 2 * size].as_ptr().cast());
        let icon = CreateIconIndirect(&ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color });
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}

struct Inner {
    signals: Signals,
    menu: SharedMenu,
    taskbar_made: u32,
    icon: Cell<HICON>,
    tip: RefCell<String>,
}

thread_local! {
    static INNER: RefCell<Option<std::rc::Rc<Inner>>> = const { RefCell::new(None) };
}

fn data(window: HWND, inner: &Inner) -> NOTIFYICONDATAW {
    // SAFETY: this structure may be all zeros.
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    (data.hWnd, data.uID, data.uCallbackMessage, data.hIcon) = (window, ICON_ID, CALL, inner.icon.get());
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    put(&mut data.szTip, &inner.tip.borrow());
    data
}

unsafe extern "system" fn handle(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let inner = INNER.with(|i| i.borrow().clone());
    if let Some(inner) = inner {
        if message == CALL && matches!(l as u32, WM_LBUTTONUP | WM_RBUTTONUP) {
            show_menu(window, &inner);
            return 0;
        }
        if message == inner.taskbar_made {
            // Explorer restarted, so the taskbar is new and empty.
            // SAFETY: the data is complete.
            unsafe { Shell_NotifyIconW(NIM_ADD, &data(window, &inner)) };
            return 0;
        }
    }
    // SAFETY: passes on exactly what Windows sent.
    unsafe { DefWindowProcW(window, message, w, l) }
}

/// Puts a cat in front of a line of the menu. The picture has to stay until the menu has closed.
fn picture(menu: HMENU, at: usize, look: &Look) -> HBITMAP {
    // SAFETY: the structure has its size set and is only read.
    unsafe {
        let image = bitmap(look, GetSystemMetrics(SM_CXMENUCHECK).max(16) as usize);
        let info = MENUITEMINFOW { cbSize: size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_BITMAP, hbmpItem: image, ..std::mem::zeroed() };
        SetMenuItemInfoW(menu, at as u32, 1, &info);
        image
    }
}

fn fill(menu: HMENU, items: &[Item], actions: &mut Vec<Action>, images: &mut Vec<HBITMAP>) {
    // Pictures and check marks share one column.
    // SAFETY: the structure has its size set and is only read.
    unsafe { SetMenuInfo(menu, &MENUINFO { cbSize: size_of::<MENUINFO>() as u32, fMask: MIM_STYLE, dwStyle: MNS_CHECKORBMP, ..std::mem::zeroed() }) };
    for (at, item) in items.iter().enumerate() {
        // An ampersand marks a shortcut key unless there are two.
        let text = |t: &str| wide(&t.replace('&', "&&"));
        // SAFETY: the texts live through each call; the images live until the menu has closed.
        unsafe {
            match item {
                Item::Line => AppendMenuW(menu, MF_SEPARATOR, 0, null()),
                Item::Label(label) => AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, text(label).as_ptr()),
                Item::More { text: label, look, rows } => {
                    let sub = CreatePopupMenu();
                    fill(sub, &rows.iter().cloned().map(Item::Row).collect::<Vec<_>>(), actions, images);
                    let done = AppendMenuW(menu, MF_POPUP, sub as usize, text(label).as_ptr());
                    images.push(picture(menu, at, look));
                    done
                }
                Item::Row(row) => {
                    actions.push(row.action.clone());
                    let mut label = row.text.clone();
                    if !row.detail.is_empty() {
                        label = format!("{label}: {}", row.detail);
                    }
                    if !row.time.is_empty() {
                        label = format!("{label}\t{}", row.time); // a tab puts the times in a column of their own
                    }
                    let done = AppendMenuW(menu, if row.checked == Some(true) { MF_CHECKED } else { MF_STRING }, actions.len(), text(&label).as_ptr());
                    if let Some(look) = &row.look {
                        images.push(picture(menu, at, look));
                    }
                    done
                }
            }
        };
    }
}

/// Shows the menu and waits until the user has chosen or clicked elsewhere.
fn show_menu(window: HWND, inner: &Inner) {
    let _ = inner.signals.send_event(Signal::MenuOpened);
    let (mut actions, mut images) = (vec![], vec![]);
    let items = inner.menu.lock().unwrap().clone();
    // SAFETY: the menu and its images are only used until TrackPopupMenu returns.
    let chosen = unsafe {
        let menu = CreatePopupMenu();
        fill(menu, &items, &mut actions, &mut images);
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        // Without this, the menu would stay when the user clicks elsewhere.
        SetForegroundWindow(window);
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, 0, window, null());
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
        for image in images {
            DeleteObject(image);
        }
        chosen
    };
    if let Some(action) = (chosen as usize).checked_sub(1).and_then(|i| actions.get(i)) {
        let _ = inner.signals.send_event(Signal::Chose(action.clone()));
    }
    let _ = inner.signals.send_event(Signal::MenuClosed);
}

pub struct Tray {
    window: HWND,
    inner: std::rc::Rc<Inner>,
    look: Cell<Option<Look>>,
    icons: RefCell<Vec<(Look, HICON)>>,
}

impl Tray {
    pub fn new(signals: Signals, menu: SharedMenu) -> Result<Tray, String> {
        let look = Look::still(Default::default(), true);
        // SAFETY: the class name lives through both calls, and `handle` has the form that Windows asks for.
        unsafe {
            let first = icon(&look, icon_size());
            let inner = std::rc::Rc::new(Inner { signals, menu, taskbar_made: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), icon: Cell::new(first), tip: RefCell::new("Pspsps".into()) });
            let (name, instance) = (wide("PspspsTray"), GetModuleHandleW(null()));
            let class = WNDCLASSW { lpfnWndProc: Some(handle), hInstance: instance, lpszClassName: name.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&class);
            // A hidden window, not a message-only one: those don't hear that the taskbar was made again.
            let window = CreateWindowExW(WS_EX_TOOLWINDOW, name.as_ptr(), name.as_ptr(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), instance, null());
            if window.is_null() {
                return Err(format!("The taskbar icon couldn't start. {}", std::io::Error::last_os_error()));
            }
            INNER.with(|i| i.replace(Some(inner.clone())));
            Shell_NotifyIconW(NIM_ADD, &data(window, &inner));
            Ok(Tray { window, inner, look: Cell::new(Some(look)), icons: RefCell::new(vec![(look, first)]) })
        }
    }

    pub fn show(&self, look: Look, tip: &str) {
        let tip = format!("Pspsps: {tip}");
        if self.look.get() == Some(look) && *self.inner.tip.borrow() == tip {
            return;
        }
        self.look.set(Some(look));
        self.inner.tip.replace(tip);
        let mut icons = self.icons.borrow_mut();
        let found = icons.iter().find(|i| i.0 == look).map(|i| i.1).unwrap_or_else(|| {
            let new = icon(&look, icon_size());
            icons.push((look, new));
            new
        });
        self.inner.icon.set(found);
        // SAFETY: the data is complete, and the icon stays in the list.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data(self.window, &self.inner)) };
    }

    pub fn notify(&self, title: &str, body: &str) {
        let mut data = data(self.window, &self.inner);
        data.uFlags |= NIF_INFO;
        data.dwInfoFlags = NIIF_NOSOUND;
        put(&mut data.szInfoTitle, title);
        put(&mut data.szInfo, body);
        // SAFETY: the data is complete.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }

    /// The menu is filled when it opens.
    pub fn menu_changed(&self) {}
    pub fn place_beside_clock(&self) {}
    pub fn tick(&self, _: &Path) {}
    pub fn allow_notifications(&self) {}
    pub fn come_forward(&self) {}
}

fn icon_size() -> usize {
    // SAFETY: only reads a number.
    unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as usize
}

impl Drop for Tray {
    fn drop(&mut self) {
        INNER.with(|i| i.replace(None));
        // SAFETY: the window and the icons belong to this object.
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &data(self.window, &self.inner));
            DestroyWindow(self.window);
            for (_, icon) in self.icons.borrow().iter() {
                DestroyIcon(*icon);
            }
        }
    }
}
