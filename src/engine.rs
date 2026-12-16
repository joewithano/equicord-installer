//! Everything that isn't UI: settings, running commands, build tools, Discord Phoenix
//! detection, and asking GitHub for the newest commit on Equicord-2's dev branch.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const OWNER: &str = "Equicord";
pub const REPO: &str = "Equicord-2";
pub const BRANCH: &str = "dev";
pub const REPO_URL: &str = "https://github.com/Equicord/Equicord-2";
pub const WEBSITE: &str = "https://equicord.org";
pub const SUPPORT_URL: &str = "https://equicord.org/discord";

/// A failed step, with an optional tail of command output for the error popup.
#[derive(Debug, Clone)]
pub struct OpError {
    pub message: String,
    pub detail: Option<String>,
}

impl OpError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into(), detail: None }
    }
    pub fn with_detail(message: impl Into<String>, detail: impl Into<String>) -> Self {
        Self { message: message.into(), detail: Some(detail.into()) }
    }
}

pub type OpResult<T> = Result<T, OpError>;

// ---------------- paths ----------------

pub fn local_app_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs_home().join(".local").join("share"))
}

fn dirs_home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Same folder the earlier C# versions used, so the existing build and settings carry over.
pub fn data_dir() -> PathBuf {
    local_app_data().join("EquicordManager")
}
pub fn repo_dir() -> PathBuf {
    data_dir().join("Equicord-2")
}
fn settings_path() -> PathBuf {
    data_dir().join("settings.ini")
}
pub fn injector_exe() -> PathBuf {
    repo_dir().join("target").join("release").join("equicord-inject.exe")
}
pub fn loader_dll() -> PathBuf {
    repo_dir().join("target").join("release").join("equicord.dll")
}

// ---------------- settings ----------------

pub mod keys {
    pub const BUILT_COMMIT: &str = "BuiltCommit";
    pub const INSTALLED_COMMIT: &str = "InstalledCommit";
    pub const WANT_INJECTED: &str = "WantInjected";
    pub const AUTO_CHECK: &str = "AutoCheck";
    pub const START_WITH_WINDOWS: &str = "StartWithWindows";
    pub const TRAY_HINT_SHOWN: &str = "TrayHintShown";
    pub const BRANDING: &str = "ApplyBranding";
}

fn settings() -> &'static Mutex<BTreeMap<String, String>> {
    static S: OnceLock<Mutex<BTreeMap<String, String>>> = OnceLock::new();
    S.get_or_init(|| {
        let mut map = BTreeMap::new();
        if let Ok(text) = fs::read_to_string(settings_path()) {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    map.insert(k.trim().to_string(), v.trim().to_string());
                }
            }
        }
        Mutex::new(map)
    })
}

pub fn get(key: &str) -> String {
    settings().lock().unwrap().get(key).cloned().unwrap_or_default()
}

pub fn set(key: &str, value: &str) {
    let mut map = settings().lock().unwrap();
    map.insert(key.to_string(), value.to_string());
    let _ = fs::create_dir_all(data_dir());
    let text: String = map.iter().map(|(k, v)| format!("{k}={v}\r\n")).collect();
    let _ = fs::write(settings_path(), text);
}

pub fn flag(key: &str, default: bool) -> bool {
    match get(key).as_str() {
        "" => default,
        v => v == "1",
    }
}

pub fn set_flag(key: &str, value: bool) {
    set(key, if value { "1" } else { "0" });
}

// ---------------- logging to the UI ----------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Output,
    Command,
    Step,
    Error,
    Info,
}

pub type LogSink = Arc<dyn Fn(LogKind, String) + Send + Sync>;

fn sink() -> &'static Mutex<Option<LogSink>> {
    static S: OnceLock<Mutex<Option<LogSink>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

pub fn set_log_sink(f: LogSink) {
    *sink().lock().unwrap() = Some(f);
}

pub fn log(kind: LogKind, line: impl Into<String>) {
    let line = line.into();
    let f = sink().lock().unwrap().clone();
    if let Some(f) = f {
        f(kind, line);
    }
}

// ---------------- running commands ----------------

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A command line run through `cmd.exe /d /s /c "…"` so .cmd shims (pnpm, npm) resolve.
fn shell(command_line: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("cmd.exe");
        c.raw_arg(format!("/d /s /c \"{command_line}\""));
        c.creation_flags(CREATE_NO_WINDOW);
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = Command::new("sh");
        c.arg("-c").arg(command_line);
        c
    }
}

fn running_pid() -> &'static Mutex<Option<u32>> {
    static P: OnceLock<Mutex<Option<u32>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(None))
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            match chars.peek() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    for c in chars.by_ref() {
                        if c == '\u{7}' {
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// Runs a command, streams its output to the activity log, and returns the exit code
/// plus the captured output.
pub fn run(command_line: &str, work_dir: Option<&Path>, stdin: Option<&str>, env: &[(&str, String)]) -> (i32, String) {
    log(LogKind::Command, format!("> {command_line}"));
    let dir = work_dir.map(Path::to_path_buf).unwrap_or_else(data_dir);
    let _ = fs::create_dir_all(&dir);
    let mut cmd = shell(command_line);
    cmd.current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("NO_COLOR", "1")
        .env("FORCE_COLOR", "0")
        .env("CARGO_TERM_COLOR", "never")
        .env("CARGO_TERM_PROGRESS_WHEN", "never")
        .env("CI", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            log(LogKind::Error, format!("Couldn't start the command: {e}"));
            return (-1, String::new());
        }
    };
    *running_pid().lock().unwrap() = Some(child.id());

    if let Some(mut input) = child.stdin.take() {
        if let Some(text) = stdin {
            let _ = input.write_all(text.as_bytes());
        }
        // dropping closes stdin
    }

    let captured = Arc::new(Mutex::new(String::new()));
    let mut readers = Vec::new();
    let out = child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>);
    let err = child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>);
    for stream in [out, err].into_iter().flatten() {
        let captured = captured.clone();
        readers.push(std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = strip_ansi(String::from_utf8_lossy(&buf).trim_end_matches(['\n', '\r']));
                        {
                            let mut c = captured.lock().unwrap();
                            c.push_str(&line);
                            c.push('\n');
                        }
                        if !line.trim().is_empty() {
                            log(LogKind::Output, line);
                        }
                    }
                }
            }
        }));
    }
    let status = child.wait();
    for r in readers {
        let _ = r.join();
    }
    *running_pid().lock().unwrap() = None;
    let code = status.ok().and_then(|s| s.code()).unwrap_or(-1);
    let text = captured.lock().unwrap().clone();
    (code, text)
}

fn tail(text: &str, lines: usize) -> String {
    let v: Vec<&str> = text.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect();
    v[v.len().saturating_sub(lines)..].join("\n")
}

pub fn run_or_fail(command_line: &str, what: &str, work_dir: Option<&Path>, stdin: Option<&str>, env: &[(&str, String)]) -> OpResult<()> {
    let (code, output) = run(command_line, work_dir, stdin, env);
    if code != 0 {
        return Err(OpError::with_detail(format!("{what} failed (exit code {code})."), tail(&output, 12)));
    }
    Ok(())
}

/// Runs quietly and returns trimmed stdout, or None if the command failed.
pub fn query(command_line: &str, work_dir: Option<&Path>) -> Option<String> {
    let mut cmd = shell(command_line);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(d) = work_dir {
        cmd.current_dir(d);
    } else {
        cmd.current_dir(dirs_home());
    }
    let out = cmd.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Stops whatever command is running (used when the user exits mid-build).
pub fn kill_running() {
    if let Some(pid) = *running_pid().lock().unwrap() {
        let mut c = Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &pid.to_string()]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        let _ = c.spawn();
    }
}

// ---------------- PATH ----------------

/// Re-reads PATH from the registry so tools winget installed a moment ago are found
/// without restarting the app.
pub fn refresh_path() {
    let mut parts: Vec<String> = Vec::new();
    let mut add = |s: &str| {
        for piece in s.split(';') {
            let p = expand_env(piece.trim());
            if !p.is_empty() && !parts.iter().any(|x| x.trim_end_matches('\\').eq_ignore_ascii_case(p.trim_end_matches('\\'))) {
                parts.push(p);
            }
        }
    };
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::*;
        if let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment") {
            if let Ok(v) = k.get_value::<String, _>("Path") {
                add(&v);
            }
        }
        if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Environment") {
            if let Ok(v) = k.get_value::<String, _>("Path") {
                add(&v);
            }
        }
    }
    let home = dirs_home();
    let local = local_app_data();
    let roaming = std::env::var("APPDATA").unwrap_or_default();
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    add(&home.join(".cargo").join("bin").to_string_lossy());
    add(&local.join(r"Microsoft\WinGet\Links").to_string_lossy());
    add(&local.join("pnpm").to_string_lossy());
    if !roaming.is_empty() {
        add(&format!(r"{roaming}\npm"));
    }
    add(&format!(r"{pf}\Git\cmd"));
    add(&format!(r"{pf}\nodejs"));
    add(&std::env::var("PATH").unwrap_or_default());
    let sep = if cfg!(windows) { ";" } else { ":" };
    // SAFETY: called before worker threads read PATH concurrently; set_var is only racy
    // against simultaneous env access on other threads.
    unsafe { std::env::set_var("PATH", parts.join(sep)) };
}

fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            match std::env::var(name) {
                Ok(v) => out.push_str(&v),
                Err(_) => {
                    out.push('%');
                    out.push_str(name);
                    out.push('%');
                }
            }
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

// ---------------- build tools ----------------

pub struct Prereq {
    pub name: &'static str,
    pub winget_id: &'static str,
    pub winget_extra: &'static str,
    pub why: &'static str,
    pub check: fn() -> bool,
}

fn has(cmd: &str) -> bool {
    query(cmd, None).is_some()
}

fn node_ok() -> bool {
    let Some(v) = query("node --version", None) else { return false };
    let v = v.trim_start_matches('v');
    let mut it = v.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let (major, minor) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
    major > 22 || (major == 22 && minor >= 18)
}

fn msvc_ok() -> bool {
    let pf86 = std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
    let vswhere = format!(r"{pf86}\Microsoft Visual Studio\Installer\vswhere.exe");
    if !Path::new(&vswhere).exists() {
        return false;
    }
    query(&format!("\"{vswhere}\" -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath"), None)
        .is_some_and(|s| !s.is_empty())
}

pub static PREREQS: &[Prereq] = &[
    Prereq { name: "Git", winget_id: "Git.Git", winget_extra: "", why: "downloads the Equicord source", check: || has("git --version") },
    Prereq {
        name: "Visual Studio C++ Build Tools",
        winget_id: "Microsoft.VisualStudio.2022.BuildTools",
        winget_extra: " --override \"--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended\"",
        why: "C compiler for the plugin engine (large download, ~3 GB)",
        check: msvc_ok,
    },
    Prereq { name: "Rust", winget_id: "Rustlang.Rustup", winget_extra: "", why: "compiles Equicord", check: || has("cargo --version") },
    Prereq { name: "just", winget_id: "Casey.Just", winget_extra: "", why: "runs the build recipes", check: || has("just --version") },
    Prereq { name: "Node.js 22.18+", winget_id: "OpenJS.NodeJS.LTS", winget_extra: "", why: "bundles the plugins", check: node_ok },
    Prereq { name: "pnpm", winget_id: "pnpm.pnpm", winget_extra: "", why: "installs plugin dependencies", check: || has("pnpm --version") },
];

pub fn missing_prereqs() -> Vec<&'static Prereq> {
    refresh_path();
    PREREQS.iter().filter(|p| !(p.check)()).collect()
}

pub fn install_prereq(p: &Prereq) -> OpResult<()> {
    if !has("winget --version") {
        return Err(OpError::with_detail(
            "winget isn't available, so the build tools can't be installed automatically.",
            format!("Install \"App Installer\" from the Microsoft Store, or install {} yourself, then try again.", p.name),
        ));
    }
    // winget asks for admin permission (UAC) itself when a package needs it.
    run(
        &format!(
            "winget install --id {} -e --source winget --accept-source-agreements --accept-package-agreements --disable-interactivity{}",
            p.winget_id, p.winget_extra
        ),
        None,
        None,
        &[],
    );
    refresh_path();
    if p.winget_id == "Rustlang.Rustup" && !has("cargo --version") && has("rustup --version") {
        run("rustup default stable", None, None, &[]);
        refresh_path();
    }
    Ok(())
}

// ---------------- repo + build ----------------

pub fn repo_exists() -> bool {
    repo_dir().join(".git").is_dir()
}

pub fn local_head() -> Option<String> {
    if repo_exists() { query("git rev-parse HEAD", Some(&repo_dir())) } else { None }
}

pub fn sync_repo() -> OpResult<()> {
    let _ = fs::create_dir_all(data_dir());
    let dir = repo_dir();
    if !repo_exists() {
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
        return run_or_fail(
            &format!("git clone --branch {BRANCH} {REPO_URL}.git \"{}\"", dir.display()),
            "Downloading Equicord",
            None,
            None,
            &[],
        );
    }
    run_or_fail(&format!("git fetch origin {BRANCH}"), "Fetching the latest Equicord", Some(&dir), None, &[])?;
    // A managed copy of the repo, so force it to match GitHub's dev branch exactly.
    run_or_fail(&format!("git checkout -f -B {BRANCH} origin/{BRANCH}"), "Updating the source", Some(&dir), None, &[])
}

pub fn build() -> OpResult<()> {
    let dir = repo_dir();
    // Equicord tracks the newest stable Rust, but rustup keeps whatever stable it installed back
    // then. Update it so new language features compile.
    if has("rustup --version") {
        run_or_fail("rustup update stable --no-self-update", "Updating Rust (rustup update stable)", Some(&dir), None, &[])?;
    }
    run_or_fail("just setup", "Installing plugin dependencies (just setup)", Some(&dir), None, &[])?;
    run_or_fail("just build", "Building Equicord (just build)", Some(&dir), None, &[])?;
    if !injector_exe().exists() || !loader_dll().exists() {
        return Err(OpError::new("The build finished but equicord-inject.exe or equicord.dll is missing."));
    }
    Ok(())
}

pub fn inject(brand: bool) -> OpResult<()> {
    if !injector_exe().exists() {
        return Err(OpError::new("Equicord hasn't been built yet."));
    }
    // The injector asks "apply Equicord branding? [Y/n]" on stdin.
    run_or_fail(
        &format!("\"{}\" --install", injector_exe().display()),
        "Installing Equicord into Discord Phoenix",
        Some(&repo_dir()),
        Some(if brand { "y\n" } else { "n\n" }),
        &injector_env(),
    )
}

pub fn uninject() -> OpResult<()> {
    if !injector_exe().exists() {
        return Err(OpError::with_detail(
            "equicord-inject.exe is missing, so Equicord can't be removed from here.",
            "Use Reinstall / Repair first to rebuild it, then Uninstall.",
        ));
    }
    run_or_fail(
        &format!("\"{}\" --uninstall", injector_exe().display()),
        "Removing Equicord from Discord Phoenix",
        Some(&repo_dir()),
        None,
        &injector_env(),
    )
}

// ---------------- Discord Phoenix ----------------

const CHANNELS: [&str; 4] = ["Discord", "DiscordPTB", "DiscordCanary", "DiscordDevelopment"];

fn standalone_dir() -> PathBuf {
    local_app_data().join("DiscordPhoenix").join("app")
}

/// An old standalone install (before discord-packaging.json existed) can't be patched.
fn usable_standalone() -> bool {
    standalone_dir().join("discord-packaging.json").exists()
}

/// Mirrors equicord-inject's app_dir(): the standalone install wins, else the newest
/// phoenix-x.y.z folder of a launcher channel.
pub fn phoenix_app_dir() -> Option<PathBuf> {
    if usable_standalone() {
        return Some(standalone_dir());
    }
    let local = local_app_data();
    for channel in CHANNELS {
        let root = local.join(channel);
        let Ok(entries) = fs::read_dir(&root) else { continue };
        let mut best: Option<(Vec<u32>, PathBuf)> = None;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Some(ver) = name.strip_prefix("phoenix-") else { continue };
            let Ok(parts) = ver.split('.').map(str::parse::<u32>).collect::<Result<Vec<_>, _>>() else { continue };
            let dir = e.path();
            if !phoenix_exe(&dir).is_some_and(|p| p.exists()) {
                continue;
            }
            if best.as_ref().is_none_or(|(b, _)| parts > *b) {
                best = Some((parts, dir));
            }
        }
        if let Some((_, dir)) = best {
            return Some(dir);
        }
    }
    None
}

pub fn phoenix_exe(app_dir: &Path) -> Option<PathBuf> {
    let json = fs::read_to_string(app_dir.join("discord-packaging.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&json).ok()?;
    let name = v.get("runtime_executable")?.as_str()?;
    if name.is_empty() || name.contains("..") {
        return None;
    }
    Some(app_dir.join(name.replace('/', "\\")))
}

pub fn is_injected(app_dir: &Path) -> bool {
    app_dir.join("version.dll").exists()
}

pub fn channel_label(app_dir: &Path) -> String {
    let parent = app_dir.parent().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let suffix = match parent.as_str() {
        "DiscordPTB" => " (PTB)",
        "DiscordCanary" => " (Canary)",
        "DiscordDevelopment" => " (Development)",
        _ => "",
    };
    format!("Discord Phoenix{suffix}")
}

/// equicord-inject always prefers %LOCALAPPDATA%\DiscordPhoenix\app when that folder exists, even
/// when it's a stale copy. In that case run it with LOCALAPPDATA pointed at a folder that only
/// links to the launcher installs, so it picks the Phoenix that's actually used.
fn injector_env() -> Vec<(&'static str, String)> {
    if !standalone_dir().exists() || usable_standalone() {
        return Vec::new();
    }
    let local = local_app_data();
    let shim = data_dir().join("phoenix-locator");
    let _ = fs::create_dir_all(&shim);
    for channel in CHANNELS {
        let real = local.join(channel);
        let link = shim.join(channel);
        if real.is_dir() && !link.exists() {
            query(&format!("mklink /J \"{}\" \"{}\"", link.display(), real.display()), None);
        }
    }
    log(
        LogKind::Info,
        format!(
            "Skipping the old standalone Discord Phoenix in {} (it's missing discord-packaging.json) and using {}",
            standalone_dir().display(),
            phoenix_app_dir().map(|p| p.display().to_string()).unwrap_or_default()
        ),
    );
    vec![("LOCALAPPDATA", shim.to_string_lossy().to_string())]
}

/// Process IDs whose executable lives inside the Phoenix folder.
#[cfg(windows)]
pub fn phoenix_pids(app_dir: &Path) -> Vec<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};

    let prefix = format!("{}\\", app_dir.to_string_lossy().trim_end_matches('\\')).to_lowercase();
    let mut pids = Vec::new();
    // SAFETY: standard ToolHelp enumeration; every handle opened here is closed below.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return pids;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut entry) != 0;
        while ok {
            let pid = entry.th32ProcessID;
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !h.is_null() {
                let mut buf = [0u16; 1024];
                let mut size = buf.len() as u32;
                if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) != 0 {
                    let path = String::from_utf16_lossy(&buf[..size as usize]).to_lowercase();
                    if path.starts_with(&prefix) {
                        pids.push(pid);
                    }
                }
                CloseHandle(h);
            }
            ok = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
    }
    pids
}

#[cfg(not(windows))]
pub fn phoenix_pids(_app_dir: &Path) -> Vec<u32> {
    Vec::new()
}

pub fn close_phoenix(app_dir: &Path) -> OpResult<()> {
    let pids = phoenix_pids(app_dir);
    if pids.is_empty() {
        return Ok(());
    }
    log(LogKind::Info, "Closing Discord Phoenix...");
    for pid in &pids {
        query(&format!("taskkill /PID {pid}"), None);
    }
    std::thread::sleep(std::time::Duration::from_millis(2500));
    for pid in phoenix_pids(app_dir) {
        query(&format!("taskkill /F /PID {pid}"), None);
    }
    for _ in 0..20 {
        if phoenix_pids(app_dir).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    if !phoenix_pids(app_dir).is_empty() {
        return Err(OpError::new("Discord Phoenix is still running. Close it completely (check the system tray) and try again."));
    }
    std::thread::sleep(std::time::Duration::from_millis(500)); // let Windows release file locks
    Ok(())
}

pub fn launch_phoenix(app_dir: &Path) {
    if let Some(exe) = phoenix_exe(app_dir) {
        let _ = Command::new(exe).current_dir(app_dir).spawn();
    }
}

pub fn open_url(url: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("explorer.exe").arg(url).creation_flags(CREATE_NO_WINDOW).spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
}

// ---------------- GitHub ----------------

#[derive(Clone, Debug, Default)]
pub struct CommitInfo {
    pub sha: String,
    pub title: String,
}

impl CommitInfo {
    pub fn short(&self) -> &str {
        &self.sha[..self.sha.len().min(7)]
    }
}

#[derive(Clone, Debug, Default)]
pub struct UpdateInfo {
    pub latest: CommitInfo,
    /// How many commits the installed build is behind (None if unknown).
    pub behind: Option<u32>,
    pub changes: Vec<String>,
}

/// Fetches JSON from GitHub's API with Windows' built-in curl.exe (no TLS library needed).
fn github_json(path: &str) -> OpResult<serde_json::Value> {
    let url = format!("https://api.github.com/repos/{OWNER}/{REPO}/{path}");
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let out = query(
        &format!("{curl} -sSfL --max-time 20 -H \"Accept: application/vnd.github+json\" -H \"User-Agent: EquicordInstaller/{VERSION}\" \"{url}\""),
        None,
    )
    .ok_or_else(|| OpError::new("Couldn't reach GitHub."))?;
    serde_json::from_str(&out).map_err(|e| OpError::new(format!("GitHub sent an unexpected reply: {e}")))
}

fn parse_commit(v: &serde_json::Value) -> CommitInfo {
    CommitInfo {
        sha: v["sha"].as_str().unwrap_or_default().to_string(),
        title: v["commit"]["message"].as_str().unwrap_or_default().lines().next().unwrap_or_default().trim().to_string(),
    }
}

pub fn latest_commit() -> OpResult<CommitInfo> {
    match github_json(&format!("commits/{BRANCH}")) {
        Ok(v) if v["sha"].is_string() => Ok(parse_commit(&v)),
        other => {
            // Rate-limited or the API is down: fall back to git itself.
            if let Some(r) = query(&format!("git ls-remote {REPO_URL}.git refs/heads/{BRANCH}"), None) {
                if let Some(sha) = r.split_whitespace().next() {
                    return Ok(CommitInfo { sha: sha.to_string(), title: String::new() });
                }
            }
            match other {
                Err(e) => Err(e),
                Ok(_) => Err(OpError::new("GitHub didn't return the latest commit.")),
            }
        }
    }
}

pub fn check_for_update(installed: &str) -> OpResult<UpdateInfo> {
    let latest = latest_commit()?;
    let mut info = UpdateInfo { latest, behind: None, changes: Vec::new() };
    if installed.is_empty() || installed == info.latest.sha {
        return Ok(info);
    }
    if let Ok(cmp) = github_json(&format!("compare/{installed}...{}", info.latest.sha)) {
        info.behind = cmp["ahead_by"].as_u64().map(|n| n as u32);
        if let Some(commits) = cmp["commits"].as_array() {
            info.changes = commits.iter().rev().map(|c| parse_commit(c).title).collect();
        }
    }
    Ok(info)
}

// ---------------- start with Windows ----------------

pub fn set_start_with_windows(on: bool) {
    #[cfg(windows)]
    {
        use winreg::RegKey;
        use winreg::enums::*;
        if let Ok(k) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Run", KEY_SET_VALUE) {
            if on {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = k.set_value("EquicordManager", &format!("\"{}\" --tray", exe.display()));
                }
            } else {
                let _ = k.delete_value("EquicordManager");
            }
        }
    }
    #[cfg(not(windows))]
    let _ = on;
}
