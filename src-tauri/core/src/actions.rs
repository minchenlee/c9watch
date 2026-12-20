use crate::session::DetectedSession;
use std::collections::HashMap;
use std::process::Command;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::jump::{
    self, plan_jump, AppSurface, JumpPlan, JumpStep, KittyWindow, Location, Multiplexer,
    WezTermPane,
};

/// The strongest native target supported by the existing focus mechanism.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OpenTarget {
    Terminal,
    Project,
    Application,
}

fn open_target_for_app(app: &str, exact_tty: bool, project_opener: bool) -> OpenTarget {
    if exact_tty && matches!(app, "Terminal" | "iTerm" | "iTerm2") {
        OpenTarget::Terminal
    } else if project_opener {
        OpenTarget::Project
    } else {
        OpenTarget::Application
    }
}

/// How long a cached open target is used before it is computed again, even
/// when every process it was derived from is still alive. The liveness check
/// misses two cases: an ancestor that `exec`s another program, and a pid
/// that was reused between two polls. Both are rare; this bounds how long
/// their stale target can stay. The per-pid spread keeps the entries of one
/// poll from all expiring in the same later poll.
const OPEN_TARGET_TTL: Duration = Duration::from_secs(5 * 60);
const OPEN_TARGET_TTL_SPREAD_SECS: u64 = 60;
const OPEN_TARGET_CACHE_MAX_ENTRIES: usize = 512;

/// What the process-tree walk of a session found. It can only change when a
/// process in the chain exits, so it is what the cache keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProcessTreeFacts {
    /// The GUI application the session runs in.
    app: String,
    /// Whether the session has a tty in Terminal or iTerm2.
    exact_tty: bool,
    /// Whether a jump selects the session's exact pane without a tty: a
    /// tmux or Herdr pane, a WezTerm pane, or a kitty window with remote
    /// control on.
    exact_pane: bool,
}

struct CachedOpenTarget<T> {
    target: T,
    /// Every pid the process-tree walks read. The target can only change
    /// when one of them exits (a parent that exits re-parents its child).
    chain: Vec<u32>,
    /// When the session's process started, as detection reports it. A pid
    /// that went to a new process between two polls has another value.
    started: Option<u64>,
    computed_at: Instant,
}

/// Process-tree facts by session pid, for the open target.
///
/// Computing a target walks the process tree with one `ps` child per field
/// per step (about 150 children per poll for 35 sessions). The session list
/// asks for every session's target on every poll, so the result is kept
/// while the processes it came from are alive.
struct OpenTargetCache<T = ProcessTreeFacts> {
    entries: HashMap<u32, CachedOpenTarget<T>>,
}

impl<T> Default for OpenTargetCache<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<T: Clone> OpenTargetCache<T> {
    fn get_or_compute(
        &mut self,
        pid: u32,
        started: Option<u64>,
        now: Instant,
        alive: impl Fn(u32) -> bool,
        compute: impl FnOnce(&mut Vec<u32>) -> Option<T>,
    ) -> Option<T> {
        if let Some(entry) = self.entries.get(&pid) {
            let ttl =
                OPEN_TARGET_TTL + Duration::from_secs(pid as u64 % OPEN_TARGET_TTL_SPREAD_SECS);
            if entry.started == started
                && now.saturating_duration_since(entry.computed_at) < ttl
                && entry.chain.iter().all(|&p| alive(p))
            {
                return Some(entry.target.clone());
            }
            self.entries.remove(&pid);
        }
        let mut chain = Vec::new();
        // A failed lookup (`ps` did not run) is not kept: the next poll tries again.
        let target = compute(&mut chain)?;
        if !chain.contains(&pid) {
            chain.push(pid);
        }
        if self.entries.len() >= OPEN_TARGET_CACHE_MAX_ENTRIES {
            self.entries
                .retain(|_, e| e.chain.iter().all(|&p| alive(p)));
            if self.entries.len() >= OPEN_TARGET_CACHE_MAX_ENTRIES {
                self.entries.clear();
            }
        }
        self.entries.insert(
            pid,
            CachedOpenTarget {
                target: target.clone(),
                chain,
                started,
                computed_at: now,
            },
        );
        Some(target)
    }
}

static OPEN_TARGET_CACHE: LazyLock<Mutex<OpenTargetCache>> =
    LazyLock::new(|| Mutex::new(OpenTargetCache::default()));

/// Whether the open target cache holds an entry for `pid`.
#[cfg(test)]
pub(crate) fn open_target_cache_has(pid: u32) -> bool {
    OPEN_TARGET_CACHE
        .lock()
        .map(|cache| cache.entries.contains_key(&pid))
        .unwrap_or(false)
}

/// The open target of a session, for the session list. Cached per pid and
/// process start time (see `OpenTargetCache`); `open_session` itself never
/// reads the cache.
pub fn session_open_target(
    pid: u32,
    process_start_secs: Option<u64>,
    can_open: bool,
) -> Option<OpenTarget> {
    if !can_open || pid == 0 {
        return None;
    }
    let mut cache = match OPEN_TARGET_CACHE.lock() {
        Ok(cache) => cache,
        Err(poisoned) => poisoned.into_inner(),
    };
    open_target_with(
        &mut cache,
        pid,
        process_start_secs,
        Instant::now(),
        crate::session::pid_check::pid_is_alive,
        |chain| walk_process_tree(pid, chain),
        |app| is_jetbrains_ide(app) || get_app_cli(app).is_some(),
    )
}

/// The open target from the cached process-tree walk (`walk` runs when the
/// cache has no usable entry) and `has_project_opener`, which is asked on
/// every call: an IDE launcher can be installed or removed while the
/// session runs.
fn open_target_with(
    cache: &mut OpenTargetCache<ProcessTreeFacts>,
    pid: u32,
    process_start_secs: Option<u64>,
    now: Instant,
    alive: impl Fn(u32) -> bool,
    walk: impl FnOnce(&mut Vec<u32>) -> Option<ProcessTreeFacts>,
    has_project_opener: impl FnOnce(&str) -> bool,
) -> Option<OpenTarget> {
    let facts = cache.get_or_compute(pid, process_start_secs, now, alive, walk)?;
    if facts.exact_pane {
        return Some(OpenTarget::Terminal);
    }
    let project_opener = has_project_opener(&facts.app);
    Some(open_target_for_app(
        &facts.app,
        facts.exact_tty,
        project_opener,
    ))
}

/// Walk the process tree of `pid` for its application and tty. Pushes every
/// pid it reads onto `visited`.
fn walk_process_tree(pid: u32, visited: &mut Vec<u32>) -> Option<ProcessTreeFacts> {
    let app = find_parent_app_visiting(pid, visited).ok()?;
    #[cfg(target_os = "macos")]
    let exact_tty = matches!(app.as_str(), "Terminal" | "iTerm" | "iTerm2")
        // A tty lookup that did not run fails the whole lookup, so the
        // cache does not keep `Application` for a session that has a tty.
        && session_tty_walk(pid, visited, ps_field).ok()?.is_some();
    #[cfg(not(target_os = "macos"))]
    let exact_tty = false;
    let exact_pane = session_exact_pane(pid, &app);
    Some(ProcessTreeFacts {
        app,
        exact_tty,
        exact_pane,
    })
}

/// Open the native target: the exact tmux/Herdr pane plus the terminal that
/// shows it, the exact tty for Terminal/iTerm2, a unique working directory for
/// Ghostty, the project for IDE openers, the application otherwise. A project
/// open never selects an IDE terminal. See `crate::jump` for the decisions.
pub fn open_session(pid: u32, project_path: String) -> Result<(), String> {
    if pid == 0 {
        return Err("This session does not expose a focusable terminal process".to_string());
    }
    check_open_path(&project_path)?;
    let location = resolve_location(pid, Some(&project_path), 0)?;

    crate::debug_log::log_info(&format!(
        "[open_session] PID {} path {} -> {:?}",
        pid, project_path, location
    ));

    // Supacode: the session's env carries its worktree/tab/surface IDs,
    // so we can focus the exact surface via the bundled `supacode` CLI (macOS only)
    #[cfg(target_os = "macos")]
    if matches!(&location, Location::App(s) if s.app == "supacode") {
        return focus_supacode_session(pid);
    }

    run_jump_plan(&plan_jump(&location))
}

/// Whether a jump can select the pane of `pid` from its environment alone.
fn session_exact_pane(pid: u32, app: &str) -> bool {
    if session_multiplexer(pid).is_some() {
        return true;
    }
    let (wezterm, kitty) = terminal_pane_ids(app, &process_env(pid));
    wezterm.is_some() || kitty.is_some()
}

/// Nesting limit for multiplexers (tmux in Herdr in tmux ...).
const MAX_JUMP_DEPTH: u8 = 3;

/// The multiplexer that owns this process's pane, if any, with its env.
fn session_multiplexer(pid: u32) -> Option<(Multiplexer, HashMap<String, String>)> {
    let env = process_env(pid);
    let tmux_server = env.get("TMUX").and_then(|t| jump::tmux_server_pid(t));
    let herdr_pane = env.contains_key("HERDR_PANE_ID");
    if tmux_server.is_none() && !herdr_pane {
        return None;
    }
    let kind = jump::innermost_multiplexer(&process_ancestors(pid), tmux_server, herdr_pane)?;
    Some((kind, env))
}

/// Gather the facts `plan_jump` needs, from the session process outwards.
fn resolve_location(pid: u32, project_path: Option<&str>, depth: u8) -> Result<Location, String> {
    if depth < MAX_JUMP_DEPTH {
        match session_multiplexer(pid) {
            Some((Multiplexer::Tmux, env)) => {
                if let Some(location) = resolve_tmux(&env, depth) {
                    return Ok(location);
                }
            }
            Some((Multiplexer::Herdr, env)) => {
                if let Some(pane) = env.get("HERDR_PANE_ID") {
                    let socket = env.get("HERDR_SOCKET_PATH").cloned();
                    let outer = herdr_client_pid(socket.as_deref())
                        .and_then(|client| resolve_location(client, None, depth + 1).ok())
                        .map(Box::new);
                    return Ok(Location::Herdr {
                        // The path comes from another process, and it is
                        // run: take it only when it names a `herdr` file.
                        bin: env
                            .get("HERDR_BIN_PATH")
                            .filter(|p| {
                                jump::is_herdr_bin_path(p) && std::path::Path::new(p).is_file()
                            })
                            .cloned()
                            .unwrap_or_else(|| {
                                find_bin(
                                    "herdr",
                                    &[
                                        "/opt/homebrew/bin/herdr",
                                        "/usr/local/bin/herdr",
                                        "/usr/bin/herdr",
                                    ],
                                )
                            }),
                        socket,
                        pane: pane.clone(),
                        outer,
                    });
                }
            }
            None => {}
        }
    }

    let app = find_parent_app(pid)?;
    #[cfg(target_os = "macos")]
    let tty = if matches!(app.as_str(), "Terminal" | "iTerm" | "iTerm2") {
        get_session_tty(pid)
    } else {
        None
    };
    #[cfg(not(target_os = "macos"))]
    let tty = None;

    // Only the session itself is tied to the project; a multiplexer client's
    // cwd says nothing about which window or tab it is in.
    // These ids come from the environment of the process itself, so they
    // also hold for a multiplexer client.
    let (wezterm, kitty) = terminal_pane_ids(&app, &process_env(pid));
    let mut surface = AppSurface {
        app: app.clone(),
        tty,
        wezterm,
        kitty,
        ..Default::default()
    };
    if let Some(path) = project_path {
        if is_jetbrains_ide(&app) {
            let scheme = jetbrains_url_scheme(&app).unwrap_or("idea");
            let root = find_jetbrains_project_root(path);
            surface.jetbrains_url = Some(format!(
                "{}://open?file={}",
                scheme,
                encode_path_for_url(&root)
            ));
        } else if let Some(cli) = get_app_cli(&app) {
            surface.cli = Some(cli);
            surface.project_path = Some(path.to_string());
        } else if cfg!(target_os = "macos") && app == "Ghostty" {
            let resolved = std::fs::canonicalize(path).ok();
            surface.ghostty_cwds =
                jump::ghostty_cwd_candidates(path, resolved.as_deref().and_then(|p| p.to_str()));
        }
    }
    // Ghostty 1.4 names each terminal's tty, also for a multiplexer client.
    #[cfg(target_os = "macos")]
    if app == "Ghostty" {
        surface.ghostty_tty = get_session_tty(pid);
    }
    Ok(Location::App(surface))
}

fn resolve_tmux(env: &HashMap<String, String>, depth: u8) -> Option<Location> {
    let socket = jump::tmux_socket(env.get("TMUX")?)?.to_string();
    let pane = env.get("TMUX_PANE")?.clone();
    let bin = find_tmux_bin();
    let tmux = |args: &[&str]| -> Option<String> {
        let out = Command::new(&bin)
            .arg("-S")
            .arg(&socket)
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).to_string())
    };
    let pane_session = tmux(&["display-message", "-p", "-t", &pane, "#{session_name}"])?;
    let clients = tmux(&[
        "list-clients",
        "-F",
        "#{client_tty}\t#{session_name}\t#{client_activity}",
    ])
    .unwrap_or_default();
    let chosen = jump::choose_tmux_client(&clients, pane_session.trim());
    let outer = chosen
        .as_ref()
        .and_then(|(tty, _)| process_on_tty(tty, "tmux"))
        .and_then(|client| resolve_location(client, None, depth + 1).ok())
        .map(Box::new);
    Some(Location::Tmux {
        bin,
        socket,
        pane,
        switch_client: chosen.and_then(|(tty, switch)| switch.then_some(tty)),
        outer,
    })
}

/// The WezTerm pane or kitty window of a process, from its environment. The
/// app has to be the one that set the variables: a terminal started from
/// inside WezTerm inherits `WEZTERM_PANE` without being that pane.
fn terminal_pane_ids(
    app: &str,
    env: &HashMap<String, String>,
) -> (Option<WezTermPane>, Option<KittyWindow>) {
    let wezterm = (app == "WezTerm")
        .then(|| {
            env.get("WEZTERM_PANE")
                .and_then(|v| jump::wezterm_pane_id(v))
        })
        .flatten()
        .map(|pane| WezTermPane {
            bin: find_bin(
                "wezterm",
                &[
                    "/Applications/WezTerm.app/Contents/MacOS/wezterm",
                    "/opt/homebrew/bin/wezterm",
                    "/usr/local/bin/wezterm",
                    "/usr/bin/wezterm",
                ],
            ),
            pane: pane.to_string(),
            socket: env.get("WEZTERM_UNIX_SOCKET").cloned(),
        });
    // Without `KITTY_LISTEN_ON` kitty takes no commands from outside.
    let kitty = (app == "kitty")
        .then(|| {
            let listen_on = env.get("KITTY_LISTEN_ON").filter(|v| !v.is_empty())?;
            let window = env
                .get("KITTY_WINDOW_ID")
                .and_then(|v| jump::kitty_window_id(v))?;
            Some(KittyWindow {
                bin: find_bin(
                    "kitten",
                    &[
                        "/Applications/kitty.app/Contents/MacOS/kitten",
                        "/opt/homebrew/bin/kitten",
                        "/usr/local/bin/kitten",
                        "/usr/bin/kitten",
                    ],
                ),
                listen_on: listen_on.clone(),
                window: window.to_string(),
            })
        })
        .flatten();
    (wezterm, kitty)
}

/// GUI apps do not inherit a shell PATH, so look in the usual install places.
fn find_bin(name: &str, places: &[&str]) -> String {
    places
        .iter()
        .find(|p| std::path::Path::new(p).exists())
        .map(|p| p.to_string())
        .unwrap_or_else(|| name.to_string())
}

/// GUI apps do not inherit a shell PATH, so look in the usual install places.
fn find_tmux_bin() -> String {
    [
        "/opt/homebrew/bin/tmux",
        "/usr/local/bin/tmux",
        "/usr/bin/tmux",
        "/run/current-system/sw/bin/tmux",
    ]
    .iter()
    .find(|p| std::path::Path::new(p).exists())
    .map(|p| p.to_string())
    .unwrap_or_else(|| "tmux".to_string())
}

/// First Herdr client attached to the session that owns `socket`.
fn herdr_client_pid(socket: Option<&str>) -> Option<u32> {
    let out = Command::new("ps")
        .args(["-axo", "pid=,tty=,command="])
        .output()
        .ok()?;
    let session = jump::herdr_session_name(socket);
    jump::herdr_clients(&String::from_utf8_lossy(&out.stdout), session.as_deref())
        .first()
        .map(|(pid, _)| *pid)
}

/// The pid of a process named `name` whose controlling tty is `tty`.
fn process_on_tty(tty: &str, name: &str) -> Option<u32> {
    let tty = tty.strip_prefix("/dev/").unwrap_or(tty);
    let out = Command::new("ps")
        .args(["-t", tty, "-o", "pid=,comm="])
        .output()
        .ok()?;
    jump::process_named(&String::from_utf8_lossy(&out.stdout), name)
}

/// `(pid, command)` for the process and its ancestors, nearest first.
pub(crate) fn process_ancestors(pid: u32) -> Vec<(u32, String)> {
    let mut chain = Vec::new();
    let mut current = pid;
    for _ in 0..20 {
        let Some((ppid, comm)) = parent_and_command(current) else {
            break;
        };
        chain.push((current, comm));
        match ppid.parse::<u32>() {
            Ok(ppid) if ppid > 1 => current = ppid,
            _ => break,
        }
    }
    chain
}

/// The parent pid (as `ps` prints it) and command of a process: from the
/// process table when it lists the pid, from one `ps` for that pid
/// otherwise. `None` when `ps` did not run or does not know the pid.
fn parent_and_command(pid: u32) -> Option<(String, String)> {
    if let Some(row) = process_table().and_then(|table| table.get(&pid).cloned()) {
        return Some((row.ppid, row.comm));
    }
    let out = Command::new("ps")
        .args(["-o", "ppid=,comm=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let (ppid, comm) = line.split_once(char::is_whitespace)?;
    Some((ppid.trim().to_string(), comm.trim().to_string()))
}

/// Run the steps of a jump plan in order; stop at the first failure.
fn run_jump_plan(plan: &JumpPlan) -> Result<(), String> {
    for step in &plan.steps {
        match step {
            JumpStep::Run {
                program,
                args,
                env,
                fallback_app,
            } => {
                // A program that cannot be started (not installed where a
                // GUI app looks) counts as a failed run.
                let failure = match Command::new(program)
                    .args(args)
                    .envs(env.iter().map(|(k, v)| (k, v)))
                    .output()
                {
                    Ok(out) if out.status.success() => None,
                    Ok(out) => Some(String::from_utf8_lossy(&out.stderr).trim().to_string()),
                    Err(e) => Some(format!("Failed to run {}: {}", program, e)),
                };
                if let Some(error) = failure {
                    crate::debug_log::log_error(&format!(
                        "[open_session] {} {:?} failed: {}",
                        program, args, error
                    ));
                    match fallback_app {
                        Some(app) => activate_app_fallback(app)?,
                        None => return Err(format!("Could not jump to the session: {}", error)),
                    }
                }
            }
            JumpStep::AppleScript {
                script,
                require_found,
            } => {
                let result = run_applescript(script)?;
                crate::debug_log::log_info(&format!("[open_session] AppleScript: {}", result));
                if *require_found && result != "found" {
                    return Err("The session's exact terminal tab was not found".to_string());
                }
            }
            JumpStep::Activate(app) => activate_app_fallback(app)?,
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn run_applescript(script: &str) -> Result<String, String> {
    let output = Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|e| format!("Failed to run AppleScript: {}", e))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(not(target_os = "macos"))]
fn run_applescript(_script: &str) -> Result<String, String> {
    Err("AppleScript is only available on macOS".to_string())
}

/// All environment variables of a running process (current user only).
#[cfg(target_os = "macos")]
pub(crate) fn process_env(pid: u32) -> HashMap<String, String> {
    // No entries also means "not read": a process that rewrote its argv
    // leaves nothing where the environment is expected.
    match procargs2(pid).and_then(|raw| jump::parse_procargs2_env(&raw)) {
        Some(env) if !env.is_empty() => env.into_iter().collect(),
        _ => process_env_from_ps(pid),
    }
}

/// The kernel's copy of a process's arguments and environment.
#[cfg(target_os = "macos")]
fn procargs2(pid: u32) -> Option<Vec<u8>> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let mut argmax: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: `mib` names two levels, and `argmax` with `len` is a valid
    // buffer of one c_int for the kernel to fill.
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&mut argmax as *mut libc::c_int).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if ok != 0 || argmax <= 0 {
        return None;
    }
    let mut buf = vec![0u8; usize::try_from(argmax).ok()?];
    let mut size = buf.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: `mib` names three levels, and `buf` is `size` writable bytes;
    // the kernel sets `size` to the bytes it wrote.
    let ok = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if ok != 0 {
        return None;
    }
    buf.truncate(size);
    Some(buf)
}

/// Fallback when the kernel does not hand out the environment. `ps eww`
/// separates entries with spaces, so a value that has a space is cut there.
#[cfg(target_os = "macos")]
fn process_env_from_ps(pid: u32) -> HashMap<String, String> {
    let Ok(output) = Command::new("ps")
        .args(["eww", "-o", "command=", "-p", &pid.to_string()])
        .output()
    else {
        return HashMap::new();
    };
    // Later words win, so env overrides look-alike arguments.
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .filter_map(|word| word.split_once('='))
        .filter(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[cfg(target_os = "linux")]
pub(crate) fn process_env(pid: u32) -> HashMap<String, String> {
    std::fs::read(format!("/proc/{}/environ", pid))
        .map(|raw| {
            raw.split(|b| *b == 0)
                .filter_map(|kv| {
                    let kv = String::from_utf8_lossy(kv);
                    let (k, v) = kv.split_once('=')?;
                    Some((k.to_string(), v.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn process_env(_pid: u32) -> HashMap<String, String> {
    HashMap::new()
}

/// Editor CLIs (`code`, `cursor`, `zed`, ...) get the project path as an
/// argument. One that starts with `-` would be read as an option, such as
/// `--install-extension=...`, so it is refused.
pub fn check_open_path(project_path: &str) -> Result<(), String> {
    if project_path.starts_with('-') {
        return Err(format!("{project_path:?} is not a project path"));
    }
    Ok(())
}

/// Open the session whose key is `key`. Like stop, the pid and project path
/// come from `resolve` (c9watch's own detection), never from the caller;
/// `expect_pid`, when given, only has to agree with the detected pid.
pub fn open_session_by_key(
    key: &str,
    expect_pid: Option<u32>,
    resolve: impl FnOnce() -> Result<Vec<DetectedSession>, String>,
) -> Result<(), String> {
    open_session_by_key_with(key, expect_pid, resolve, open_session)
}

fn open_session_by_key_with(
    key: &str,
    expect_pid: Option<u32>,
    resolve: impl FnOnce() -> Result<Vec<DetectedSession>, String>,
    open: impl FnOnce(u32, String) -> Result<(), String>,
) -> Result<(), String> {
    let sessions = resolve()?;
    let session = sessions
        .iter()
        .find(|s| s.identity_key().as_deref() == Some(key))
        .ok_or_else(|| format!("No running session matches {key}"))?;
    if !session.can_open || session.pid == 0 {
        return Err("This session cannot be opened through c9watch".to_string());
    }
    if expect_pid.is_some_and(|pid| pid != session.pid) {
        return Err(format!(
            "Session {key} is no longer running as that process; not opening it"
        ));
    }
    let project_path = session.project_path.to_string_lossy().into_owned();
    check_open_path(&project_path)?;
    open(session.pid, project_path)
}

/// How long one read of the process table is reused. Listing sessions asks
/// for the parent, tty and command of every session's process and of each
/// of its ancestors; one `ps` for the whole table answers all of them. A
/// pid the table does not list (a process started since) is asked for
/// directly, so the age only bounds how late a changed parent or tty of a
/// listed pid is seen.
const PROCESS_TABLE_TTL: Duration = Duration::from_secs(1);

/// One process as `ps` prints it. The fields keep `ps`'s own text, so a
/// lookup gives what `ps -o <field>= -p <pid>` gives.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ProcessRow {
    ppid: String,
    tty: String,
    comm: String,
}

type ProcessTable = std::sync::Arc<HashMap<u32, ProcessRow>>;

/// The last read and when it was made; a failed read is kept too, so a
/// missing `ps` is not started again for every lookup.
static PROCESS_TABLE: Mutex<Option<(Instant, Option<ProcessTable>)>> = Mutex::new(None);

/// Rows of `ps -axo pid=,ppid=,tty=,comm=`. The command comes last because
/// it can hold spaces (`/Applications/Visual Studio Code.app/...`).
fn parse_process_table(text: &str) -> HashMap<u32, ProcessRow> {
    text.lines()
        .filter_map(|line| {
            let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
            let (ppid, rest) = rest.trim_start().split_once(char::is_whitespace)?;
            let rest = rest.trim_start();
            // A row can have an empty command; then the tty is the last word.
            let (tty, comm) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            Some((
                pid.parse().ok()?,
                ProcessRow {
                    ppid: ppid.to_string(),
                    tty: tty.to_string(),
                    comm: comm.trim().to_string(),
                },
            ))
        })
        .collect()
}

/// The process table, read at most once per [`PROCESS_TABLE_TTL`]. `None`
/// when `ps` did not run or printed nothing; callers then ask per pid.
fn process_table() -> Option<ProcessTable> {
    let mut cached = PROCESS_TABLE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((read_at, table)) = cached.as_ref() {
        if read_at.elapsed() < PROCESS_TABLE_TTL {
            return table.clone();
        }
    }
    let table = read_process_table().map(std::sync::Arc::new);
    *cached = Some((Instant::now(), table.clone()));
    table
}

fn read_process_table() -> Option<HashMap<u32, ProcessRow>> {
    let output = Command::new("ps")
        .args(["-axww", "-o", "pid=,ppid=,tty=,comm="])
        .output()
        .ok()?;
    let table = parse_process_table(&String::from_utf8_lossy(&output.stdout));
    (output.status.success() && !table.is_empty()).then_some(table)
}

/// Read one `ps -o <field>=` column for a process, trimmed: from the
/// process table when it lists the pid, from one `ps` for that pid
/// otherwise. Errors only when `ps` cannot be spawned; an unknown pid
/// yields "".
fn ps_field(pid: u32, field: &str) -> Result<String, String> {
    if let Some(row) = process_table().and_then(|table| table.get(&pid).cloned()) {
        match field {
            "ppid" => return Ok(row.ppid),
            "tty" => return Ok(row.tty),
            "comm" => return Ok(row.comm),
            _ => {}
        }
    }
    ps_field_of_pid(pid, field)
}

/// One `ps -o <field>= -p <pid>`.
fn ps_field_of_pid(pid: u32, field: &str) -> Result<String, String> {
    let output = Command::new("ps")
        .arg("-o")
        .arg(format!("{}=", field))
        .arg("-p")
        .arg(pid.to_string())
        .output()
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Walk up the process tree to find a tty (Claude may be a child process)
#[cfg(target_os = "macos")]
fn get_session_tty(pid: u32) -> Option<String> {
    get_session_tty_visiting(pid, &mut Vec::new())
}

/// `get_session_tty`, pushing every pid it reads onto `visited`.
#[cfg(target_os = "macos")]
fn get_session_tty_visiting(pid: u32, visited: &mut Vec<u32>) -> Option<String> {
    session_tty_walk(pid, visited, ps_field).ok().flatten()
}

/// Walk up the process tree to find a tty, reading each process field with
/// `field`. `Err` when a lookup did not run, which is not the same as
/// `Ok(None)`, a process tree with no tty.
#[cfg(target_os = "macos")]
fn session_tty_walk(
    pid: u32,
    visited: &mut Vec<u32>,
    field: impl Fn(u32, &str) -> Result<String, String>,
) -> Result<Option<String>, String> {
    let mut current_pid = pid;
    for _ in 0..10 {
        visited.push(current_pid);
        let tty = field(current_pid, "tty")?;
        if !tty.is_empty() && tty != "??" {
            return Ok(Some(tty));
        }
        let Ok(ppid) = field(current_pid, "ppid")?.parse::<u32>() else {
            return Ok(None);
        };
        if ppid <= 1 {
            break;
        }
        current_pid = ppid;
    }
    Ok(None)
}

/// Read a single environment variable from a running process.
/// Only visible for processes owned by the current user, which is the case
/// for the sessions c9watch monitors.
#[cfg(target_os = "macos")]
fn get_process_env(pid: u32, key: &str) -> Option<String> {
    process_env(pid).remove(key)
}

/// Locate the `supacode` CLI bundled with the app
#[cfg(target_os = "macos")]
fn get_supacode_cli() -> Option<String> {
    let paths = [
        "/Applications/supacode.app/Contents/Resources/bin/supacode",
        "/usr/local/bin/supacode",
    ];
    paths
        .iter()
        .find(|p| std::path::Path::new(p).exists())
        .map(|p| p.to_string())
}

/// Focus the exact Supacode tab + surface owning a Claude session.
///
/// Supacode injects SUPACODE_WORKTREE_ID / SUPACODE_TAB_ID / SUPACODE_SURFACE_ID
/// into every surface's shell, so the Claude process's own environment says
/// exactly where it lives. The bundled `supacode` CLI does the focusing.
#[cfg(target_os = "macos")]
fn focus_supacode_session(pid: u32) -> Result<(), String> {
    let worktree = get_process_env(pid, "SUPACODE_WORKTREE_ID");
    let tab = get_process_env(pid, "SUPACODE_TAB_ID");
    let surface = get_process_env(pid, "SUPACODE_SURFACE_ID");

    crate::debug_log::log_info(&format!(
        "[open_session] Supacode coords for PID {}: worktree={:?} tab={:?} surface={:?}",
        pid, worktree, tab, surface
    ));

    // Bring the app to the front first so the focused surface is visible
    activate_app_fallback("supacode")?;

    let (Some(worktree), Some(tab)) = (worktree, tab) else {
        // Env not visible (or an older Supacode without the vars) —
        // app-level activation is the best we can do
        return Ok(());
    };

    let Some(cli) = get_supacode_cli() else {
        crate::debug_log::log_error("[open_session] Supacode CLI not found");
        return Ok(());
    };

    let mut tab_cmd = Command::new(&cli);
    tab_cmd
        .arg("tab")
        .arg("focus")
        .arg("--worktree")
        .arg(&worktree)
        .arg("--tab")
        .arg(&tab)
        .arg("--timeout")
        .arg("5");
    if let Err(e) = tab_cmd.output() {
        crate::debug_log::log_error(&format!("[open_session] supacode tab focus failed: {}", e));
        return Ok(());
    }

    if let Some(surface) = surface {
        let mut surface_cmd = Command::new(&cli);
        surface_cmd
            .arg("surface")
            .arg("focus")
            .arg("--worktree")
            .arg(&worktree)
            .arg("--tab")
            .arg(&tab)
            .arg("--surface")
            .arg(&surface)
            .arg("--timeout")
            .arg("5");
        if let Err(e) = surface_cmd.output() {
            crate::debug_log::log_error(&format!(
                "[open_session] supacode surface focus failed: {}",
                e
            ));
        }
    }

    Ok(())
}

/// Platform-specific fallback to activate/focus an application
#[cfg(target_os = "macos")]
fn activate_app_fallback(app_name: &str) -> Result<(), String> {
    // Activate the app and restore any minimized windows.
    // macOS `activate` alone does NOT un-minimize windows from the Dock,
    // so we use System Events to set AXMinimized to false.
    //
    // This fallback is used by terminals without a dedicated code path or CLI:
    // Ghostty, Alacritty, kitty, Warp, Hyper, WezTerm, etc.
    // (iTerm2 and macOS Terminal have their own tty-matching focus functions;
    // VS Code/Cursor/Zed use CLI.)
    //
    // Notes:
    // - Unminimizes ALL windows of the app, not just the target one.
    // - AXMinimized requires Accessibility permission and may throw;
    //   wrapped in try/end try so `activate` always succeeds regardless.
    let script = format!(
        r#"
        tell application "{app}" to activate
        try
            tell application "System Events"
                tell process "{app}"
                    repeat with w in windows
                        if value of attribute "AXMinimized" of w is true then
                            set value of attribute "AXMinimized" of w to false
                        end if
                    end repeat
                end tell
            end tell
        end try
        "#,
        app = app_name
    );
    let output = Command::new("osascript")
        .arg("-e")
        .arg(&script)
        .output()
        .map_err(|e| format!("Failed to execute osascript: {}", e))?;

    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        crate::debug_log::log_error(&format!("[open_session] AppleScript error: {}", error));
    }
    Ok(())
}

/// Linux fallback: try xdg-open or xdotool to raise window
#[cfg(target_os = "linux")]
fn activate_app_fallback(app_name: &str) -> Result<(), String> {
    // Try xdotool to find and activate a window by name
    let search_name = match app_name {
        "Visual Studio Code" => "Visual Studio Code",
        "Cursor" => "Cursor",
        "Grok Build" => "Grok Build",
        "Windsurf" => "Windsurf",
        "Zed" => "Zed",
        "Sublime Text" => "Sublime Text",
        "PhpStorm" => "PhpStorm",
        "IntelliJ IDEA" | "IntelliJ IDEA CE" => "IntelliJ IDEA",
        "WebStorm" => "WebStorm",
        "PyCharm" | "PyCharm CE" => "PyCharm",
        "GoLand" => "GoLand",
        "CLion" => "CLion",
        "Rider" => "Rider",
        "RubyMine" => "RubyMine",
        "DataGrip" => "DataGrip",
        "Android Studio" => "Android Studio",
        "Aqua" => "Aqua",
        "Fleet" => "Fleet",
        "RustRover" => "RustRover",
        _ => app_name,
    };

    let output = Command::new("xdotool")
        .arg("search")
        .arg("--name")
        .arg(search_name)
        .arg("windowactivate")
        .output();

    match output {
        Ok(out) => {
            if out.status.success() {
                crate::debug_log::log_info(&format!(
                    "[open_session] xdotool activated window for: {}",
                    search_name
                ));
                return Ok(());
            }
            crate::debug_log::log_warn(&format!(
                "[open_session] xdotool failed, window not found for: {}",
                search_name
            ));
        }
        Err(_) => {
            crate::debug_log::log_warn("[open_session] xdotool not available");
        }
    }

    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn activate_app_fallback(_app_name: &str) -> Result<(), String> {
    Ok(())
}

/// Percent-encode a file path for use in a URL query parameter
fn encode_path_for_url(path: &str) -> String {
    path.chars()
        .map(|c| match c {
            ' ' => "%20".to_string(),
            '#' => "%23".to_string(),
            '%' => "%25".to_string(),
            '&' => "%26".to_string(),
            '?' => "%3F".to_string(),
            _ => c.to_string(),
        })
        .collect()
}

/// Walk up from a directory to find the JetBrains project root (contains `.idea/`).
///
/// When a Claude session starts in a subfolder (e.g., `/monorepo/backend`),
/// the actual JetBrains project root may be an ancestor containing `.idea/`.
/// In monorepos, multiple directories may have `.idea/`, so we use the topmost
/// one to match the root project that JetBrains has open.
/// Returns the original path if no `.idea/` is found.
fn find_jetbrains_project_root(path: &str) -> String {
    let mut current = std::path::PathBuf::from(path);
    let mut topmost: Option<String> = None;
    loop {
        if current.join(".idea").is_dir() {
            topmost = Some(current.to_string_lossy().to_string());
        }
        if !current.pop() {
            break;
        }
    }
    topmost.unwrap_or_else(|| path.to_string())
}

/// Map JetBrains IDE app names to their registered URL scheme.
/// Returns `None` for non-JetBrains IDEs.
fn jetbrains_url_scheme(app_name: &str) -> Option<&'static str> {
    match app_name {
        "PhpStorm" => Some("phpstorm"),
        "IntelliJ IDEA" | "IntelliJ IDEA CE" => Some("idea"),
        "WebStorm" => Some("webstorm"),
        "PyCharm" | "PyCharm CE" => Some("pycharm"),
        "GoLand" => Some("goland"),
        "CLion" => Some("clion"),
        "Rider" => Some("rider"),
        "RubyMine" => Some("rubymine"),
        "DataGrip" => Some("datagrip"),
        "Android Studio" => Some("studio"),
        "Aqua" => Some("aqua"),
        "Fleet" => Some("fleet"),
        "RustRover" => Some("rustrover"),
        _ => None,
    }
}

/// Map a JetBrains IDE app name to its macOS `.app` bundle name.
/// Community Edition variants ("IntelliJ IDEA CE", "PyCharm CE") share the
/// bundle name of the base IDE. The CLI binary name equals the URL scheme
/// from `jetbrains_url_scheme`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn jetbrains_app_dir_name(app_name: &str) -> &str {
    app_name.strip_suffix(" CE").unwrap_or(app_name)
}

/// Get the JetBrains Toolbox scripts directory
#[cfg(target_os = "macos")]
fn get_jetbrains_toolbox_scripts_dir() -> Option<String> {
    dirs::home_dir().map(|home| {
        home.join("Library/Application Support/JetBrains/Toolbox/scripts")
            .to_string_lossy()
            .to_string()
    })
}

/// Get the CLI path for an application if available
#[cfg(target_os = "macos")]
fn get_app_cli(app_name: &str) -> Option<String> {
    let cli_paths: &[(&str, &[&str])] = &[
        ("Zed", &["/Applications/Zed.app/Contents/MacOS/cli"]),
        (
            "Visual Studio Code",
            &[
                "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code",
                "/usr/local/bin/code",
            ],
        ),
        (
            "Cursor",
            &[
                "/Applications/Cursor.app/Contents/Resources/app/bin/cursor",
                "/Applications/Cursor.app/Contents/Resources/app/bin/code",
                "/usr/local/bin/cursor",
            ],
        ),
        (
            "Grok Build",
            &[
                "/Applications/Grok Build.app/Contents/Resources/app/bin/cursor",
                "/Applications/Grok Build.app/Contents/Resources/app/bin/code",
                "/usr/local/bin/cursor",
            ],
        ),
        (
            "Windsurf",
            &[
                "/Applications/Windsurf.app/Contents/Resources/app/bin/windsurf",
                "/Applications/Windsurf.app/Contents/Resources/app/bin/code",
            ],
        ),
    ];

    for (name, paths) in cli_paths {
        if *name == app_name {
            for path in *paths {
                if std::path::Path::new(path).exists() {
                    return Some(path.to_string());
                }
            }
        }
    }

    // JetBrains IDEs: check Toolbox scripts dir, then ~/Applications, then /Applications
    let jetbrains_cli =
        jetbrains_url_scheme(app_name).map(|bin_name| (bin_name, jetbrains_app_dir_name(app_name)));

    if let Some((bin_name, app_dir_name)) = jetbrains_cli {
        // 1. JetBrains Toolbox scripts directory
        if let Some(scripts_dir) = get_jetbrains_toolbox_scripts_dir() {
            let toolbox_path = format!("{}/{}", scripts_dir, bin_name);
            if std::path::Path::new(&toolbox_path).exists() {
                return Some(toolbox_path);
            }
        }

        // 2. ~/Applications (Toolbox install location)
        if let Some(home) = dirs::home_dir() {
            let user_app_path = home
                .join(format!(
                    "Applications/{}.app/Contents/MacOS/{}",
                    app_dir_name, bin_name
                ))
                .to_string_lossy()
                .to_string();
            if std::path::Path::new(&user_app_path).exists() {
                return Some(user_app_path);
            }
        }

        // 3. /Applications (manual install location)
        let system_app_path = format!(
            "/Applications/{}.app/Contents/MacOS/{}",
            app_dir_name, bin_name
        );
        if std::path::Path::new(&system_app_path).exists() {
            return Some(system_app_path);
        }
    }

    None
}

/// Get the JetBrains Toolbox scripts directory on Linux
#[cfg(target_os = "linux")]
fn get_jetbrains_toolbox_scripts_dir() -> Option<String> {
    dirs::home_dir().map(|home| {
        home.join(".local/share/JetBrains/Toolbox/scripts")
            .to_string_lossy()
            .to_string()
    })
}

/// Get the CLI path for an application on Linux
#[cfg(target_os = "linux")]
fn get_app_cli(app_name: &str) -> Option<String> {
    let cli_paths: &[(&str, &[&str])] = &[
        ("Zed", &["/usr/bin/zed", "/usr/local/bin/zed"]),
        (
            "Visual Studio Code",
            &["/usr/bin/code", "/usr/local/bin/code", "/snap/bin/code"],
        ),
        ("Cursor", &["/usr/bin/cursor", "/usr/local/bin/cursor"]),
        (
            "Windsurf",
            &["/usr/bin/windsurf", "/usr/local/bin/windsurf"],
        ),
        (
            "Sublime Text",
            &["/usr/bin/subl", "/usr/local/bin/subl", "/snap/bin/subl"],
        ),
    ];

    for (name, paths) in cli_paths {
        if *name == app_name {
            for path in *paths {
                if std::path::Path::new(path).exists() {
                    return Some(path.to_string());
                }
            }
        }
    }

    // JetBrains IDEs: check Toolbox scripts dir, then standard paths
    let jetbrains_bin = jetbrains_url_scheme(app_name);

    if let Some(bin_name) = jetbrains_bin {
        // 1. JetBrains Toolbox scripts directory
        if let Some(scripts_dir) = get_jetbrains_toolbox_scripts_dir() {
            let toolbox_path = format!("{}/{}", scripts_dir, bin_name);
            if std::path::Path::new(&toolbox_path).exists() {
                return Some(toolbox_path);
            }
        }

        // 2. Standard paths
        for prefix in &["/usr/local/bin", "/snap/bin", "/usr/bin"] {
            let path = format!("{}/{}", prefix, bin_name);
            if std::path::Path::new(&path).exists() {
                return Some(path);
            }
        }
    }

    // Fallback: try to find the binary via `which`
    let bin_name = match app_name {
        "Zed" => Some("zed"),
        "Visual Studio Code" => Some("code"),
        "Cursor" => Some("cursor"),
        "Windsurf" => Some("windsurf"),
        "Sublime Text" => Some("subl"),
        "PhpStorm" => Some("phpstorm"),
        "IntelliJ IDEA" | "IntelliJ IDEA CE" => Some("idea"),
        "WebStorm" => Some("webstorm"),
        "PyCharm" | "PyCharm CE" => Some("pycharm"),
        "GoLand" => Some("goland"),
        "CLion" => Some("clion"),
        "Rider" => Some("rider"),
        "RubyMine" => Some("rubymine"),
        "DataGrip" => Some("datagrip"),
        "Android Studio" => Some("studio"),
        "Aqua" => Some("aqua"),
        "Fleet" => Some("fleet"),
        "RustRover" => Some("rustrover"),
        _ => None,
    };

    if let Some(name) = bin_name {
        if let Ok(output) = Command::new("which").arg(name).output() {
            if output.status.success() {
                let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !path.is_empty() {
                    return Some(path);
                }
            }
        }
    }

    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn get_app_cli(_app_name: &str) -> Option<String> {
    None
}

/// Find the parent GUI application for a given process ID
/// The app a session's process runs in (a terminal or an editor), as
/// "Open" finds it.
pub fn host_app_of(pid: u32) -> Option<String> {
    find_parent_app(pid).ok()
}

fn find_parent_app(pid: u32) -> Result<String, String> {
    find_parent_app_visiting(pid, &mut Vec::new())
}

/// `find_parent_app`, pushing every pid it reads onto `visited`.
fn find_parent_app_visiting(pid: u32, visited: &mut Vec<u32>) -> Result<String, String> {
    let mut current_pid = pid;

    crate::debug_log::log_info(&format!("[open_session] Starting with PID: {}", pid));

    // Walk up the process tree to find a GUI application
    for i in 0..20 {
        visited.push(current_pid);
        // Get the command/path for current process
        let comm =
            ps_field(current_pid, "comm").map_err(|e| format!("Failed to execute ps: {}", e))?;
        crate::debug_log::log_info(&format!(
            "[open_session] Step {}: PID {} -> comm: {}",
            i, current_pid, comm
        ));

        // Check if this is a known GUI application
        if let Some(app_name) = get_app_name(&comm) {
            crate::debug_log::log_info(&format!("[open_session] Found app: {}", app_name));
            return Ok(app_name.to_string());
        }

        // Get parent PID
        let ppid: u32 = ps_field(current_pid, "ppid")
            .map_err(|e| format!("Failed to execute ps: {}", e))?
            .parse()
            .unwrap_or(1);
        crate::debug_log::log_info(&format!("[open_session] Parent PID: {}", ppid));

        // Move to parent
        if ppid <= 1 {
            // get_app_name(&comm) already returned None above, so stop here.
            crate::debug_log::log_info("[open_session] Reached root");
            break;
        }
        current_pid = ppid;
    }

    // Platform-specific fallback
    #[cfg(target_os = "macos")]
    {
        crate::debug_log::log_warn("[open_session] Falling back to Terminal");
        Ok("Terminal".to_string())
    }
    #[cfg(target_os = "linux")]
    {
        crate::debug_log::log_warn("[open_session] Falling back to xterm");
        Ok("xterm".to_string())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Ok("Terminal".to_string())
    }
}

/// Map process command names to application names
fn get_app_name(comm: &str) -> Option<&'static str> {
    // macOS: Check for .app bundle paths (e.g., /Applications/Zed.app/Contents/MacOS/zed)
    #[cfg(target_os = "macos")]
    {
        let comm_lower = comm.to_lowercase();
        // The Herdr Core app: its terminals are children of `herdr-core`,
        // and the window that shows them is Herdr.app. Neither has a way
        // to focus one terminal from outside, so the app is the target.
        if comm_lower.ends_with("/herdr-core")
            || comm_lower.contains("/herdr core.app/")
            || comm_lower.contains("/herdr.app/")
        {
            return Some("Herdr");
        }
        if comm_lower.contains(".app/") || comm_lower.contains(".app") {
            if comm_lower.contains("zed.app") {
                return Some("Zed");
            }
            // Supacode's surfaces run under a zmx helper that re-parents to
            // launchd, but its binary path still lives inside supacode.app.
            // Must be checked BEFORE VS Code: "supacode.app" contains "code.app".
            if comm_lower.contains("supacode.app") {
                return Some("supacode");
            }
            if comm_lower.contains("visual studio code.app") || comm_lower.contains("code.app") {
                return Some("Visual Studio Code");
            }
            if comm_lower.contains("cursor.app") {
                return Some("Cursor");
            }
            // Cursor's desktop app was renamed Grok Build (2026-11-30): same
            // bundle id and data folders, new bundle name.
            if comm_lower.contains("grok build.app") {
                return Some("Grok Build");
            }
            if comm_lower.contains("windsurf.app") {
                return Some("Windsurf");
            }
            if comm_lower.contains("iterm.app") || comm_lower.contains("iterm2.app") {
                return Some("iTerm");
            }
            if comm_lower.contains("terminal.app") {
                return Some("Terminal");
            }
            if comm_lower.contains("alacritty.app") {
                return Some("Alacritty");
            }
            if comm_lower.contains("kitty.app") {
                return Some("kitty");
            }
            if comm_lower.contains("ghostty.app") {
                return Some("Ghostty");
            }
            if comm_lower.contains("warp.app") {
                return Some("Warp");
            }
            if comm_lower.contains("hyper.app") {
                return Some("Hyper");
            }
            if comm_lower.contains("sublime text.app") {
                return Some("Sublime Text");
            }
            // JetBrains IDEs (check CE variants before non-CE to avoid false matches)
            if comm_lower.contains("intellij idea ce.app") {
                return Some("IntelliJ IDEA CE");
            }
            if comm_lower.contains("intellij idea.app") {
                return Some("IntelliJ IDEA");
            }
            if comm_lower.contains("pycharm ce.app") {
                return Some("PyCharm CE");
            }
            if comm_lower.contains("pycharm.app") {
                return Some("PyCharm");
            }
            if comm_lower.contains("phpstorm.app") {
                return Some("PhpStorm");
            }
            if comm_lower.contains("webstorm.app") {
                return Some("WebStorm");
            }
            if comm_lower.contains("goland.app") {
                return Some("GoLand");
            }
            if comm_lower.contains("clion.app") {
                return Some("CLion");
            }
            if comm_lower.contains("rider.app") {
                return Some("Rider");
            }
            if comm_lower.contains("rubymine.app") {
                return Some("RubyMine");
            }
            if comm_lower.contains("datagrip.app") {
                return Some("DataGrip");
            }
            if comm_lower.contains("android studio.app") {
                return Some("Android Studio");
            }
            if comm_lower.contains("aqua.app") {
                return Some("Aqua");
            }
            if comm_lower.contains("fleet.app") {
                return Some("Fleet");
            }
            if comm_lower.contains("rustrover.app") {
                return Some("RustRover");
            }
        }
    }

    // macOS: iTerm2 uses a server process like iTermServer-3.6.6
    // The path looks like: ~/Library/Application Support/iTerm2/iTermServer-X.Y.Z
    #[cfg(target_os = "macos")]
    {
        let comm_lower = comm.to_lowercase();
        if comm_lower.contains("itermserver") || comm_lower.contains("/iterm2/") {
            return Some("iTerm");
        }
    }

    // Extract the base name from the path
    let base_name = comm.rsplit('/').next().unwrap_or(comm);

    match base_name.to_lowercase().as_str() {
        // Terminals (cross-platform names)
        "terminal" => Some("Terminal"),
        "iterm2" | "iterm" => Some("iTerm"),
        "alacritty" => Some("Alacritty"),
        "kitty" => Some("kitty"),
        "warp" => Some("Warp"),
        "hyper" => Some("Hyper"),
        "gnome-terminal-server" | "gnome-terminal" => Some("GNOME Terminal"),
        "konsole" => Some("Konsole"),
        "xfce4-terminal" => Some("Xfce Terminal"),
        "xterm" => Some("xterm"),
        "foot" => Some("foot"),
        "wezterm" | "wezterm-gui" => Some("WezTerm"),
        "tilix" => Some("Tilix"),
        "terminator" => Some("Terminator"),
        "ghostty" => Some("Ghostty"),

        // IDEs
        "zed" | "zed-editor" => Some("Zed"),
        "code" | "code helper" | "electron" => Some("Visual Studio Code"),
        "cursor" => Some("Cursor"),
        "windsurf" => Some("Windsurf"),

        // JetBrains IDEs
        "phpstorm" => Some("PhpStorm"),
        "idea" => Some("IntelliJ IDEA"),
        "webstorm" => Some("WebStorm"),
        "pycharm" => Some("PyCharm"),
        "goland" => Some("GoLand"),
        "clion" => Some("CLion"),
        "rider" => Some("Rider"),
        "rubymine" => Some("RubyMine"),
        "datagrip" => Some("DataGrip"),
        "studio" => Some("Android Studio"),
        "aqua" => Some("Aqua"),
        "fleet" => Some("Fleet"),
        "rustrover" => Some("RustRover"),

        // Other editors
        "sublime_text" | "subl" => Some("Sublime Text"),
        "atom" => Some("Atom"),

        _ => None,
    }
}

/// Returns true if the app_name is a JetBrains IDE
fn is_jetbrains_ide(app_name: &str) -> bool {
    jetbrains_url_scheme(app_name).is_some()
}

/// How far the start time re-read before a stop may drift from the one
/// recorded at detection. Both come from the same process table, so only
/// rounding separates them; a reused pid starts much later.
const STOP_START_TOLERANCE_SECS: u64 = 1;

/// Confirms the process holding a pid is the one detection saw. Either start
/// time missing is a refusal: without it a reused pid can't be ruled out.
pub fn verify_stop_target(recorded: Option<u64>, actual: Option<u64>) -> Result<(), String> {
    match (recorded, actual) {
        (Some(recorded), Some(actual))
            if recorded.abs_diff(actual) <= STOP_START_TOLERANCE_SECS =>
        {
            Ok(())
        }
        (Some(_), Some(_)) => {
            Err("The process has changed since it was detected; not stopping it".to_string())
        }
        _ => Err("Cannot confirm the process start time; not stopping it".to_string()),
    }
}

/// Start time (seconds since the epoch) of a running pid, as detection
/// records it in `DetectedSession::process_start_secs`.
pub fn process_start_secs(pid: u32) -> Option<u64> {
    crate::session::detector_cli::process_start_times(&[pid])
        .get(&pid)
        .copied()
}

/// Stop the Claude Code session whose key (`claudeCode:<sessionId>`) is
/// `key`. The pid comes from `resolve` (c9watch's own detection), never from
/// the caller; `expect_pid`, when given, only has to agree with it.
/// Returns the pid that was signalled.
pub fn stop_session_by_key(
    key: &str,
    expect_pid: Option<u32>,
    resolve: impl FnOnce() -> Result<Vec<DetectedSession>, String>,
    start_time_of: impl Fn(u32) -> Option<u64>,
) -> Result<u32, String> {
    stop_session_by_key_with(key, expect_pid, resolve, start_time_of, send_sigterm)
}

pub(crate) fn stop_session_by_key_with(
    key: &str,
    expect_pid: Option<u32>,
    resolve: impl FnOnce() -> Result<Vec<DetectedSession>, String>,
    start_time_of: impl Fn(u32) -> Option<u64>,
    signal: impl FnOnce(u32) -> Result<(), String>,
) -> Result<u32, String> {
    let sessions = resolve()?;
    // Without a pid to agree with (`c9watch stop <key>`), a key that more
    // than one stoppable process reports is ambiguous: `list` shows only one
    // of them, so signal none and name the pids.
    if expect_pid.is_none() {
        let pids: Vec<String> = sessions
            .iter()
            .filter(|s| s.identity_key().as_deref() == Some(key) && is_stoppable(s))
            .map(|s| s.pid.to_string())
            .collect();
        if pids.len() > 1 {
            return Err(format!(
                "{key} matches {} processes (PIDs {}); not stopping any: stop one by PID",
                pids.len(),
                pids.join(", ")
            ));
        }
    }
    let session = sessions
        .iter()
        .find(|s| s.identity_key().as_deref() == Some(key))
        .ok_or_else(|| format!("No running session matches {key}"))?;
    if !is_stoppable(session) {
        return Err("This session cannot be stopped through c9watch".to_string());
    }
    if expect_pid.is_some_and(|pid| pid != session.pid) {
        return Err(format!(
            "Session {key} is no longer running as that process; not stopping it"
        ));
    }
    stop_detected(session, start_time_of, signal)
}

/// Stop the Claude Code session running as `pid`. Only a pid that detection
/// reports for a stoppable session is accepted. Kept for `c9watch stop <pid>`.
pub fn stop_session_by_pid(
    pid: u32,
    resolve: impl FnOnce() -> Result<Vec<DetectedSession>, String>,
    start_time_of: impl Fn(u32) -> Option<u64>,
) -> Result<(), String> {
    stop_session_by_pid_with(pid, resolve, start_time_of, send_sigterm)
}

pub(crate) fn stop_session_by_pid_with(
    pid: u32,
    resolve: impl FnOnce() -> Result<Vec<DetectedSession>, String>,
    start_time_of: impl Fn(u32) -> Option<u64>,
    signal: impl FnOnce(u32) -> Result<(), String>,
) -> Result<(), String> {
    let sessions = resolve()?;
    let session = sessions
        .iter()
        .find(|s| s.pid == pid && is_stoppable(s))
        .ok_or_else(|| format!("PID {pid} is not a Claude Code session c9watch can stop"))?;
    stop_detected(session, start_time_of, signal).map(|_| ())
}

fn is_stoppable(session: &DetectedSession) -> bool {
    is_stoppable_in(crate::session::adapters::registry(), session)
}

/// Whether `session` can be stopped: its provider in `registry` has the
/// `stop` capability, the session allows it, and a process is behind it.
pub(crate) fn is_stoppable_in(
    registry: &crate::session::adapters::Registry,
    session: &DetectedSession,
) -> bool {
    registry
        .find(session.provider)
        .is_some_and(|a| a.capabilities().stop)
        && session.can_stop
        && session.pid != 0
}

fn stop_detected(
    session: &DetectedSession,
    start_time_of: impl Fn(u32) -> Option<u64>,
    signal: impl FnOnce(u32) -> Result<(), String>,
) -> Result<u32, String> {
    let pid = session.pid;
    verify_stop_target(session.process_start_secs, start_time_of(pid))?;
    crate::debug_log::log_info(&format!("[stop_session] Stopping PID: {}", pid));
    signal(pid)?;
    crate::debug_log::log_info("[stop_session] SIGTERM sent successfully");
    Ok(pid)
}

/// Gracefully terminate `pid` with SIGTERM. SIGTERM is preferred over SIGINT
/// as Claude Code may trap SIGINT for its own use.
#[cfg(unix)]
pub(crate) fn send_sigterm(pid: u32) -> Result<(), String> {
    // pid 0 and negative pids signal process groups (-1: every process this
    // user owns), and pid 1 is init; a u32 above i32::MAX wraps negative.
    let target = libc::pid_t::try_from(pid)
        .ok()
        .filter(|&p| p > 1)
        .ok_or_else(|| format!("Refusing to signal PID {pid}"))?;
    if unsafe { libc::kill(target, libc::SIGTERM) } == 0 {
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    crate::debug_log::log_error(&format!("[stop_session] SIGTERM failed: {}", error));
    Err(match error.raw_os_error() {
        Some(libc::ESRCH) => format!("Process {pid} is no longer running"),
        Some(libc::EPERM) => format!("Not permitted to stop process {pid}"),
        _ => format!("Failed to stop process {pid}: {error}"),
    })
}

#[cfg(not(unix))]
pub(crate) fn send_sigterm(pid: u32) -> Result<(), String> {
    Err(format!(
        "Stopping process {pid} is not supported on this platform"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionProvider;

    fn cache_lookup(
        cache: &mut OpenTargetCache<OpenTarget>,
        now: Instant,
        dead: &[u32],
        computes: &std::cell::Cell<u32>,
        result: Option<OpenTarget>,
    ) -> Option<OpenTarget> {
        cache.get_or_compute(
            100,
            None,
            now,
            |pid| !dead.contains(&pid),
            |chain| {
                computes.set(computes.get() + 1);
                chain.extend([100, 50, 7]);
                result
            },
        )
    }

    #[test]
    fn open_target_is_reused_while_its_process_chain_is_alive() {
        let mut cache = OpenTargetCache::default();
        let computes = std::cell::Cell::new(0);
        let t0 = Instant::now();
        let first = cache_lookup(&mut cache, t0, &[], &computes, Some(OpenTarget::Terminal));
        // A later compute would give another target; the live entry wins.
        let second = cache_lookup(
            &mut cache,
            t0 + Duration::from_secs(4),
            &[],
            &computes,
            Some(OpenTarget::Project),
        );
        assert_eq!(first, Some(OpenTarget::Terminal));
        assert_eq!(second, Some(OpenTarget::Terminal));
        assert_eq!(computes.get(), 1);
    }

    #[test]
    fn open_target_is_computed_again_when_an_ancestor_exits() {
        let mut cache = OpenTargetCache::default();
        let computes = std::cell::Cell::new(0);
        let t0 = Instant::now();
        cache_lookup(&mut cache, t0, &[], &computes, Some(OpenTarget::Terminal));
        // Pid 50 (an ancestor in the chain) is gone: the session was re-parented.
        let after = cache_lookup(
            &mut cache,
            t0 + Duration::from_secs(4),
            &[50],
            &computes,
            Some(OpenTarget::Application),
        );
        assert_eq!(after, Some(OpenTarget::Application));
        assert_eq!(computes.get(), 2);
    }

    /// The session's own process is in the chain. When it exits, its entry
    /// is not served again, also not to a new process with the same pid.
    #[test]
    fn open_target_of_an_exited_session_is_not_reused() {
        let mut cache = OpenTargetCache::default();
        let computes = std::cell::Cell::new(0);
        let t0 = Instant::now();
        cache_lookup(&mut cache, t0, &[], &computes, Some(OpenTarget::Terminal));
        // Pid 100 (the session) exited; the lookup finds nothing.
        let after = cache_lookup(
            &mut cache,
            t0 + Duration::from_secs(4),
            &[100],
            &computes,
            None,
        );
        assert_eq!(after, None);
        assert_eq!(computes.get(), 2);
        assert!(!cache.entries.contains_key(&100));
    }

    /// The pid went to a new process between two polls, so no lookup saw it
    /// dead and every pid of the old chain is alive. The start time tells
    /// the two processes apart.
    #[test]
    fn open_target_is_not_reused_for_a_new_process_with_the_same_pid() {
        let mut cache = OpenTargetCache::default();
        let t0 = Instant::now();
        let lookup = |cache: &mut OpenTargetCache<OpenTarget>, started, result| {
            cache.get_or_compute(
                100,
                started,
                t0,
                |_| true,
                |chain| {
                    chain.extend([100, 50, 7]);
                    Some(result)
                },
            )
        };
        assert_eq!(
            lookup(&mut cache, Some(1000), OpenTarget::Terminal),
            Some(OpenTarget::Terminal)
        );
        // The same process: reused.
        assert_eq!(
            lookup(&mut cache, Some(1000), OpenTarget::Project),
            Some(OpenTarget::Terminal)
        );
        // A later start time: another process.
        assert_eq!(
            lookup(&mut cache, Some(1060), OpenTarget::Project),
            Some(OpenTarget::Project)
        );
        // A start time that became unknown is not proof of the same process.
        assert_eq!(
            lookup(&mut cache, None, OpenTarget::Application),
            Some(OpenTarget::Application)
        );
    }

    /// Only the process-tree walk is cached. Whether the IDE has a project
    /// launcher is a file on disk that can come and go while the session
    /// runs, so it is looked up on every call.
    #[test]
    fn open_target_follows_the_ide_launcher_without_a_new_walk() {
        let mut cache = OpenTargetCache::default();
        let walks = std::cell::Cell::new(0);
        let t0 = Instant::now();
        let lookup = |cache: &mut OpenTargetCache<ProcessTreeFacts>, launcher: bool| {
            open_target_with(
                cache,
                100,
                Some(1000),
                t0,
                |_| true,
                |chain| {
                    walks.set(walks.get() + 1);
                    chain.extend([100, 50]);
                    Some(ProcessTreeFacts {
                        app: "Visual Studio Code".to_string(),
                        exact_tty: false,
                        exact_pane: false,
                    })
                },
                |app| {
                    assert_eq!(app, "Visual Studio Code");
                    launcher
                },
            )
        };
        assert_eq!(lookup(&mut cache, true), Some(OpenTarget::Project));
        // The launcher was removed while the session runs.
        assert_eq!(lookup(&mut cache, false), Some(OpenTarget::Application));
        // And installed again.
        assert_eq!(lookup(&mut cache, true), Some(OpenTarget::Project));
        assert_eq!(walks.get(), 1);
    }

    #[test]
    fn open_target_is_computed_again_after_its_ttl() {
        let mut cache = OpenTargetCache::default();
        let computes = std::cell::Cell::new(0);
        let t0 = Instant::now();
        cache_lookup(&mut cache, t0, &[], &computes, Some(OpenTarget::Terminal));
        let before_ttl = t0 + OPEN_TARGET_TTL - Duration::from_secs(1);
        cache_lookup(
            &mut cache,
            before_ttl,
            &[],
            &computes,
            Some(OpenTarget::Project),
        );
        assert_eq!(computes.get(), 1);
        let after_ttl = t0 + OPEN_TARGET_TTL + Duration::from_secs(OPEN_TARGET_TTL_SPREAD_SECS);
        let after = cache_lookup(
            &mut cache,
            after_ttl,
            &[],
            &computes,
            Some(OpenTarget::Project),
        );
        assert_eq!(after, Some(OpenTarget::Project));
        assert_eq!(computes.get(), 2);
    }

    #[test]
    fn failed_open_target_lookup_is_not_cached() {
        let mut cache = OpenTargetCache::default();
        let computes = std::cell::Cell::new(0);
        let t0 = Instant::now();
        assert_eq!(cache_lookup(&mut cache, t0, &[], &computes, None), None);
        let retry = cache_lookup(&mut cache, t0, &[], &computes, Some(OpenTarget::Terminal));
        assert_eq!(retry, Some(OpenTarget::Terminal));
        assert_eq!(computes.get(), 2);
    }

    #[test]
    fn open_target_walk_records_the_pids_it_read() {
        let mut visited = Vec::new();
        let own = std::process::id();
        find_parent_app_visiting(own, &mut visited).expect("ps should run");
        assert_eq!(visited.first(), Some(&own));
        assert!(visited.len() >= 2, "own process has a parent: {visited:?}");
    }

    /// A `ps` that cannot run is not "no tty": the caller must be able to
    /// tell the two apart, so it does not keep `Application` for a session
    /// that has a tty.
    #[cfg(target_os = "macos")]
    #[test]
    fn tty_walk_reports_a_ps_that_did_not_run() {
        let mut visited = Vec::new();
        let failed = session_tty_walk(7, &mut visited, |_, _| Err("spawn failed".to_string()));
        assert!(failed.is_err());

        // No tty on the process, and the parent lookup fails.
        let failed = session_tty_walk(7, &mut Vec::new(), |_, field| match field {
            "tty" => Ok("??".to_string()),
            _ => Err("spawn failed".to_string()),
        });
        assert!(failed.is_err());

        // A real "no tty": every lookup ran.
        let none = session_tty_walk(7, &mut Vec::new(), |_, field| match field {
            "tty" => Ok("??".to_string()),
            _ => Ok("1".to_string()),
        });
        assert_eq!(none, Ok(None));

        // The tty of an ancestor.
        let mut visited = Vec::new();
        let found = session_tty_walk(7, &mut visited, |pid, field| match (pid, field) {
            (7, "tty") => Ok("??".to_string()),
            (7, "ppid") => Ok("5".to_string()),
            (5, "tty") => Ok("ttys003".to_string()),
            _ => Err("not asked".to_string()),
        });
        assert_eq!(found, Ok(Some("ttys003".to_string())));
        assert_eq!(visited, vec![7, 5]);
    }

    #[test]
    fn ps_field_reads_own_comm() {
        let comm = ps_field(std::process::id(), "comm").expect("ps should run");
        assert!(!comm.is_empty());
    }

    #[test]
    fn ps_field_reads_own_ppid() {
        let ppid: u32 = ps_field(std::process::id(), "ppid")
            .expect("ps should run")
            .parse()
            .expect("ppid should parse as u32");
        assert!(ppid > 0);
    }

    #[test]
    fn process_table_rows_keep_what_ps_prints() {
        let table = parse_process_table(concat!(
            "  501     1 ??       /Applications/Visual Studio Code.app/Contents/MacOS/Electron\n",
            " 7001   501 ttys003  -zsh\n",
            "72345  7001 ttys003  claude\n",
            "   88     1 ?        \n",
            "not a row\n",
        ));
        assert_eq!(table.len(), 4);
        assert_eq!(
            table[&501],
            ProcessRow {
                ppid: "1".to_string(),
                tty: "??".to_string(),
                comm: "/Applications/Visual Studio Code.app/Contents/MacOS/Electron".to_string(),
            }
        );
        assert_eq!(table[&72345].ppid, "7001");
        assert_eq!(table[&72345].tty, "ttys003");
        assert_eq!(table[&72345].comm, "claude");
        assert_eq!(table[&88].tty, "?");
        assert_eq!(table[&88].comm, "");
    }

    #[test]
    fn the_process_table_agrees_with_ps_for_one_pid() {
        let own = std::process::id();
        let table = read_process_table().expect("ps should list processes");
        let row = table.get(&own).expect("the table lists this process");
        for (field, value) in [("ppid", &row.ppid), ("tty", &row.tty), ("comm", &row.comm)] {
            assert_eq!(
                value,
                &ps_field_of_pid(own, field).expect("ps should run"),
                "{field}"
            );
        }
    }

    #[test]
    fn ancestors_start_at_the_process_itself() {
        let own = std::process::id();
        let chain = process_ancestors(own);
        assert_eq!(chain.first().map(|(pid, _)| *pid), Some(own));
        let parent = ps_field_of_pid(own, "ppid").expect("ps should run");
        if let Some((pid, _)) = chain.get(1) {
            assert_eq!(pid.to_string(), parent);
        }
    }

    #[test]
    fn native_return_guarantee_matches_the_surface() {
        for app in ["Visual Studio Code", "Cursor", "Windsurf", "Zed"] {
            assert_eq!(open_target_for_app(app, true, true), OpenTarget::Project);
        }
        for app in ["Terminal", "iTerm", "iTerm2"] {
            assert_eq!(open_target_for_app(app, true, false), OpenTarget::Terminal);
            assert_eq!(
                open_target_for_app(app, false, false),
                OpenTarget::Application
            );
        }
        assert_eq!(
            open_target_for_app("supacode", false, false),
            OpenTarget::Application
        );
        assert_eq!(session_open_target(0, None, true), None);
        assert_eq!(session_open_target(123, None, false), None);
    }

    #[test]
    fn verify_stop_target_accepts_only_a_matching_start_time() {
        assert!(verify_stop_target(Some(1_000), Some(1_000)).is_ok());
        assert!(verify_stop_target(Some(1_000), Some(1_001)).is_ok());
        assert!(verify_stop_target(Some(1_000), Some(1_100)).is_err());
        assert!(verify_stop_target(None, Some(1_000)).is_err());
        assert!(verify_stop_target(Some(1_000), None).is_err());
    }

    const KEY: &str = "claudeCode:stop-fixture";

    fn stoppable(pid: u32, start: u64) -> DetectedSession {
        DetectedSession {
            process_start_secs: Some(start),
            ..DetectedSession::with_legacy_defaults(
                pid,
                "/tmp".into(),
                "/tmp/proj".into(),
                Some("stop-fixture".to_string()),
                "proj".to_string(),
            )
        }
    }

    /// Runs a by-key stop of `KEY` against `sessions` with a recording
    /// signal; the process table reports every pid as started at 1000.
    fn stop_key(
        sessions: Vec<DetectedSession>,
        expect_pid: Option<u32>,
    ) -> (Result<u32, String>, Vec<u32>) {
        let mut signalled = Vec::new();
        let result = stop_session_by_key_with(
            KEY,
            expect_pid,
            || Ok(sessions),
            |_| Some(1_000),
            |pid| {
                signalled.push(pid);
                Ok(())
            },
        );
        (result, signalled)
    }

    #[test]
    fn stop_by_key_signals_the_detected_pid() {
        let (result, signalled) = stop_key(vec![stoppable(4242, 1_000)], Some(4242));
        assert_eq!(result, Ok(4242));
        assert_eq!(signalled, [4242]);
    }

    #[test]
    fn stop_by_key_refuses_without_signalling() {
        let mut no_stop = stoppable(4242, 1_000);
        no_stop.can_stop = false;
        let mut codex = stoppable(4242, 1_000);
        codex.provider = SessionProvider::Codex;
        let cases = [
            (vec![], None),                          // key not detected
            (vec![no_stop], None),                   // can_stop = false
            (vec![codex], None),                     // not Claude Code
            (vec![stoppable(4242, 1_000)], Some(7)), // caller's pid disagrees
            (vec![stoppable(4242, 1_500)], None),    // pid now another process
        ];
        for (sessions, expect_pid) in cases {
            let (result, signalled) = stop_key(sessions, expect_pid);
            assert!(result.is_err());
            assert!(signalled.is_empty());
        }
    }

    #[test]
    fn stop_by_pid_accepts_only_a_detected_stoppable_pid() {
        let mut codex = stoppable(5555, 1_000);
        codex.provider = SessionProvider::Codex;
        let detected = vec![stoppable(4242, 1_000), codex];
        let mut signalled = Vec::new();
        for pid in [9999, 5555, 4242] {
            let result = stop_session_by_pid_with(
                pid,
                || Ok(detected.clone()),
                |_| Some(1_000),
                |pid| {
                    signalled.push(pid);
                    Ok(())
                },
            );
            assert_eq!(result.is_ok(), pid == 4242, "pid {pid}");
        }
        assert_eq!(signalled, [4242]);
    }

    /// Runs a by-key open of `KEY` against `sessions` with a recording opener.
    fn open_key(
        sessions: Vec<DetectedSession>,
        expect_pid: Option<u32>,
    ) -> (Result<(), String>, Vec<(u32, String)>) {
        let mut opened = Vec::new();
        let result = open_session_by_key_with(
            KEY,
            expect_pid,
            || Ok(sessions),
            |pid, path| {
                opened.push((pid, path));
                Ok(())
            },
        );
        (result, opened)
    }

    #[test]
    fn open_by_key_uses_the_detected_pid_and_project_path() {
        let (result, opened) = open_key(vec![stoppable(4242, 1_000)], Some(4242));
        assert_eq!(result, Ok(()));
        assert_eq!(opened, [(4242, "/tmp/proj".to_string())]);
    }

    #[test]
    fn open_by_key_refuses_without_opening() {
        let mut no_open = stoppable(4242, 1_000);
        no_open.can_open = false;
        let mut dash = stoppable(4242, 1_000);
        dash.project_path = "--install-extension=evil".into();
        let cases = [
            (vec![], None),                          // key not detected
            (vec![no_open], None),                   // can_open = false
            (vec![stoppable(0, 1_000)], None),       // no focusable process
            (vec![stoppable(4242, 1_000)], Some(7)), // caller's pid disagrees
            (vec![dash], None),                      // path reads as an option
        ];
        for (sessions, expect_pid) in cases {
            let (result, opened) = open_key(sessions, expect_pid);
            assert!(result.is_err());
            assert!(opened.is_empty());
        }
    }

    #[test]
    fn open_paths_that_start_with_a_dash_are_rejected() {
        assert!(check_open_path("-r").is_err());
        assert!(check_open_path("--install-extension=x").is_err());
        assert!(
            check_open_path("").is_ok(),
            "a terminal focus needs no path"
        );
        assert!(check_open_path("/Users/me/project").is_ok());
        assert!(check_open_path("relative/dir").is_ok());
        assert!(open_session(4242, "--goto=x".into())
            .unwrap_err()
            .contains("not a project path"));
    }

    #[cfg(unix)]
    #[test]
    fn send_sigterm_refuses_group_and_init_pids() {
        for pid in [0, 1, u32::MAX, i32::MAX as u32 + 1] {
            assert!(send_sigterm(pid).unwrap_err().starts_with("Refusing"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn stop_checks_a_real_process_start_time_before_signalling() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        let actual = process_start_secs(pid).expect("child start time");

        let wrong = vec![stoppable(pid, actual + 100)];
        let result = stop_session_by_key(KEY, Some(pid), || Ok(wrong), process_start_secs);
        assert!(result.is_err());
        assert!(child.try_wait().unwrap().is_none(), "child must survive");

        let right = vec![stoppable(pid, actual)];
        let result = stop_session_by_key(KEY, Some(pid), || Ok(right), process_start_secs);
        assert_eq!(result, Ok(pid));
        let status = child.wait().unwrap();
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(libc::SIGTERM));
    }

    /// A value with a space, such as a tmux socket under "Application
    /// Support", is read whole. The stand-in is this test binary: macOS
    /// does not show the environment of its own programs (`/bin/sleep`,
    /// `/bin/zsh`) on every machine, and agents are not such programs.
    #[cfg(target_os = "macos")]
    #[test]
    fn process_env_keeps_a_value_with_spaces() {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "actions::tests::stand_in_process_for_the_env_test",
                "--ignored",
            ])
            .env("C9WATCH_JUMP_TEST", "/tmp/my sock/default,412,0")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let env = process_env(child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(
            env.get("C9WATCH_JUMP_TEST").map(String::as_str),
            Some("/tmp/my sock/default,412,0")
        );
    }

    /// Not a test: the process `process_env_keeps_a_value_with_spaces` reads.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn stand_in_process_for_the_env_test() {
        if std::env::var_os("C9WATCH_JUMP_TEST").is_some() {
            std::thread::sleep(Duration::from_secs(30));
        }
    }

    /// The Herdr Core app runs its terminals under `herdr-core`; the window
    /// the user sees belongs to Herdr.
    #[cfg(target_os = "macos")]
    #[test]
    fn herdr_core_terminals_belong_to_the_herdr_app() {
        for comm in [
            "/Users/me/.local/share/herdr-core/active/Herdr Core.app/Contents/MacOS/herdr-core",
            "/Users/me/.local/bin/herdr-core",
            "/Users/me/Applications/Herdr.app/Contents/MacOS/Herdr",
        ] {
            assert_eq!(get_app_name(comm), Some("Herdr"), "{comm}");
        }
        // The `herdr` multiplexer CLI is not the app.
        assert_eq!(get_app_name("/opt/homebrew/bin/herdr"), None);
    }

    /// Read-only: prints the plan for this test process without running it.
    /// `cargo test --lib print_jump_plan -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn print_jump_plan_for_current_process() {
        let location = resolve_location(std::process::id(), Some("/tmp"), 0);
        println!("{:#?}", location.map(|l| plan_jump(&l)));
    }

    #[test]
    #[ignore] // This test requires manual verification
    fn test_open_session() {
        // Use current process PID for testing
        let result = open_session(std::process::id(), "/tmp".to_string());
        println!("Result: {:?}", result);
    }

    #[test]
    fn test_get_app_name_terminals() {
        assert_eq!(get_app_name("alacritty"), Some("Alacritty"));
        assert_eq!(get_app_name("kitty"), Some("kitty"));
        assert_eq!(get_app_name("/usr/bin/kitty"), Some("kitty"));
        assert_eq!(get_app_name("ghostty"), Some("Ghostty"));
    }

    #[test]
    fn test_get_app_name_ides() {
        assert_eq!(get_app_name("code"), Some("Visual Studio Code"));
        assert_eq!(get_app_name("zed"), Some("Zed"));
        assert_eq!(get_app_name("cursor"), Some("Cursor"));
    }

    #[test]
    fn test_get_app_name_all_terminals() {
        assert_eq!(get_app_name("warp"), Some("Warp"));
        assert_eq!(get_app_name("hyper"), Some("Hyper"));
        assert_eq!(get_app_name("iterm2"), Some("iTerm"));
        assert_eq!(get_app_name("iterm"), Some("iTerm"));
        assert_eq!(get_app_name("terminal"), Some("Terminal"));
        assert_eq!(get_app_name("wezterm"), Some("WezTerm"));
        assert_eq!(get_app_name("wezterm-gui"), Some("WezTerm"));
        assert_eq!(get_app_name("foot"), Some("foot"));
        assert_eq!(get_app_name("gnome-terminal"), Some("GNOME Terminal"));
        assert_eq!(
            get_app_name("gnome-terminal-server"),
            Some("GNOME Terminal")
        );
        assert_eq!(get_app_name("konsole"), Some("Konsole"));
        assert_eq!(get_app_name("xfce4-terminal"), Some("Xfce Terminal"));
        assert_eq!(get_app_name("xterm"), Some("xterm"));
        assert_eq!(get_app_name("tilix"), Some("Tilix"));
        assert_eq!(get_app_name("terminator"), Some("Terminator"));
        assert_eq!(get_app_name("/usr/bin/warp"), Some("Warp"));
    }

    #[test]
    fn test_get_app_name_all_ides() {
        assert_eq!(get_app_name("windsurf"), Some("Windsurf"));
        assert_eq!(get_app_name("zed-editor"), Some("Zed"));
        assert_eq!(get_app_name("sublime_text"), Some("Sublime Text"));
        assert_eq!(get_app_name("subl"), Some("Sublime Text"));
        assert_eq!(get_app_name("atom"), Some("Atom"));
        assert_eq!(get_app_name("code helper"), Some("Visual Studio Code"));
        assert_eq!(get_app_name("electron"), Some("Visual Studio Code"));
    }

    #[test]
    fn test_get_app_name_jetbrains_binary_names() {
        assert_eq!(get_app_name("phpstorm"), Some("PhpStorm"));
        assert_eq!(get_app_name("idea"), Some("IntelliJ IDEA"));
        assert_eq!(get_app_name("webstorm"), Some("WebStorm"));
        assert_eq!(get_app_name("pycharm"), Some("PyCharm"));
        assert_eq!(get_app_name("goland"), Some("GoLand"));
        assert_eq!(get_app_name("clion"), Some("CLion"));
        assert_eq!(get_app_name("rider"), Some("Rider"));
        assert_eq!(get_app_name("rubymine"), Some("RubyMine"));
        assert_eq!(get_app_name("datagrip"), Some("DataGrip"));
        assert_eq!(get_app_name("studio"), Some("Android Studio"));
        assert_eq!(get_app_name("aqua"), Some("Aqua"));
        assert_eq!(get_app_name("fleet"), Some("Fleet"));
        assert_eq!(get_app_name("rustrover"), Some("RustRover"));
    }

    #[test]
    fn test_get_app_name_unknown_returns_none() {
        assert_eq!(get_app_name("unknown_editor"), None);
        assert_eq!(get_app_name(""), None);
        assert_eq!(get_app_name("vim"), None);
        assert_eq!(get_app_name("emacs"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_get_app_name_macos_app_paths() {
        assert_eq!(
            get_app_name("/Applications/Zed.app/Contents/MacOS/zed"),
            Some("Zed")
        );
        assert_eq!(
            get_app_name("/Applications/Visual Studio Code.app/Contents/MacOS/Electron"),
            Some("Visual Studio Code")
        );
        assert_eq!(
            get_app_name("/Applications/Cursor.app/Contents/MacOS/Cursor"),
            Some("Cursor")
        );
        assert_eq!(
            get_app_name("/Applications/Grok Build.app/Contents/MacOS/Cursor"),
            Some("Grok Build")
        );
        assert_eq!(
            get_app_name("/Applications/Windsurf.app/Contents/MacOS/Windsurf"),
            Some("Windsurf")
        );
        assert_eq!(
            get_app_name("/Applications/iTerm.app/Contents/MacOS/iTerm2"),
            Some("iTerm")
        );
        assert_eq!(
            get_app_name("/Applications/Alacritty.app/Contents/MacOS/alacritty"),
            Some("Alacritty")
        );
        assert_eq!(
            get_app_name("/Applications/kitty.app/Contents/MacOS/kitty"),
            Some("kitty")
        );
        assert_eq!(
            get_app_name("/Applications/Warp.app/Contents/MacOS/warp"),
            Some("Warp")
        );
        assert_eq!(
            get_app_name("/Applications/Hyper.app/Contents/MacOS/Hyper"),
            Some("Hyper")
        );
        assert_eq!(
            get_app_name("/Applications/Sublime Text.app/Contents/MacOS/sublime_text"),
            Some("Sublime Text")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_get_app_name_jetbrains_app_paths() {
        assert_eq!(
            get_app_name("/Applications/PhpStorm.app/Contents/MacOS/phpstorm"),
            Some("PhpStorm")
        );
        assert_eq!(
            get_app_name("/Applications/WebStorm.app/Contents/MacOS/webstorm"),
            Some("WebStorm")
        );
        assert_eq!(
            get_app_name("/Applications/GoLand.app/Contents/MacOS/goland"),
            Some("GoLand")
        );
        assert_eq!(
            get_app_name("/Applications/CLion.app/Contents/MacOS/clion"),
            Some("CLion")
        );
        assert_eq!(
            get_app_name("/Applications/Rider.app/Contents/MacOS/rider"),
            Some("Rider")
        );
        assert_eq!(
            get_app_name("/Applications/RubyMine.app/Contents/MacOS/rubymine"),
            Some("RubyMine")
        );
        assert_eq!(
            get_app_name("/Applications/DataGrip.app/Contents/MacOS/datagrip"),
            Some("DataGrip")
        );
        assert_eq!(
            get_app_name("/Applications/Android Studio.app/Contents/MacOS/studio"),
            Some("Android Studio")
        );
        assert_eq!(
            get_app_name("/Applications/Aqua.app/Contents/MacOS/aqua"),
            Some("Aqua")
        );
        assert_eq!(
            get_app_name("/Applications/Fleet.app/Contents/MacOS/fleet"),
            Some("Fleet")
        );
        assert_eq!(
            get_app_name("/Applications/RustRover.app/Contents/MacOS/rustrover"),
            Some("RustRover")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_get_app_name_ce_ordering_guard() {
        // Without this ordering guard, a path containing "IntelliJ IDEA CE.app"
        // would match the "intellij idea.app" check first (since CE path is a superset),
        // incorrectly returning "IntelliJ IDEA" instead of "IntelliJ IDEA CE".
        assert_eq!(
            get_app_name("/Applications/IntelliJ IDEA CE.app/Contents/MacOS/idea"),
            Some("IntelliJ IDEA CE")
        );
        assert_eq!(
            get_app_name("/Applications/IntelliJ IDEA.app/Contents/MacOS/idea"),
            Some("IntelliJ IDEA")
        );
        assert_eq!(
            get_app_name("/Applications/PyCharm CE.app/Contents/MacOS/pycharm"),
            Some("PyCharm CE")
        );
        assert_eq!(
            get_app_name("/Applications/PyCharm.app/Contents/MacOS/pycharm"),
            Some("PyCharm")
        );
    }

    #[test]
    fn test_jetbrains_cli_bin_and_app_dir() {
        // (app name, CLI binary, macOS .app bundle name) as previously
        // hard-coded in get_app_cli on macOS and Linux.
        let cases = [
            ("PhpStorm", "phpstorm", "PhpStorm"),
            ("IntelliJ IDEA", "idea", "IntelliJ IDEA"),
            ("IntelliJ IDEA CE", "idea", "IntelliJ IDEA"),
            ("WebStorm", "webstorm", "WebStorm"),
            ("PyCharm", "pycharm", "PyCharm"),
            ("PyCharm CE", "pycharm", "PyCharm"),
            ("GoLand", "goland", "GoLand"),
            ("CLion", "clion", "CLion"),
            ("Rider", "rider", "Rider"),
            ("RubyMine", "rubymine", "RubyMine"),
            ("DataGrip", "datagrip", "DataGrip"),
            ("Android Studio", "studio", "Android Studio"),
            ("Aqua", "aqua", "Aqua"),
            ("Fleet", "fleet", "Fleet"),
            ("RustRover", "rustrover", "RustRover"),
        ];
        for (app, bin, dir) in cases {
            assert_eq!(jetbrains_url_scheme(app), Some(bin), "bin for {app}");
            assert_eq!(jetbrains_app_dir_name(app), dir, "app dir for {app}");
        }
        assert_eq!(jetbrains_url_scheme("Zed"), None);
        assert_eq!(jetbrains_url_scheme("Visual Studio Code"), None);
    }

    #[test]
    fn test_is_jetbrains_ide() {
        assert!(is_jetbrains_ide("PhpStorm"));
        assert!(is_jetbrains_ide("IntelliJ IDEA"));
        assert!(is_jetbrains_ide("IntelliJ IDEA CE"));
        assert!(is_jetbrains_ide("WebStorm"));
        assert!(is_jetbrains_ide("PyCharm"));
        assert!(is_jetbrains_ide("PyCharm CE"));
        assert!(is_jetbrains_ide("GoLand"));
        assert!(is_jetbrains_ide("CLion"));
        assert!(is_jetbrains_ide("Rider"));
        assert!(is_jetbrains_ide("RubyMine"));
        assert!(is_jetbrains_ide("DataGrip"));
        assert!(is_jetbrains_ide("Android Studio"));
        assert!(is_jetbrains_ide("Aqua"));
        assert!(is_jetbrains_ide("Fleet"));
        assert!(is_jetbrains_ide("RustRover"));

        assert!(!is_jetbrains_ide("Visual Studio Code"));
        assert!(!is_jetbrains_ide("Cursor"));
        assert!(!is_jetbrains_ide("Zed"));
        assert!(!is_jetbrains_ide("iTerm"));
        assert!(!is_jetbrains_ide("Terminal"));
    }

    #[test]
    fn test_encode_path_for_url() {
        assert_eq!(
            encode_path_for_url("/Users/foo/project"),
            "/Users/foo/project"
        );
        assert_eq!(
            encode_path_for_url("/Users/John Smith/My Project"),
            "/Users/John%20Smith/My%20Project"
        );
        assert_eq!(encode_path_for_url("/path/with#hash"), "/path/with%23hash");
        assert_eq!(encode_path_for_url("/path/with&amp"), "/path/with%26amp");
    }

    #[test]
    fn test_find_jetbrains_project_root() {
        // No .idea anywhere — returns original path
        assert_eq!(
            find_jetbrains_project_root("/tmp/nonexistent/sub"),
            "/tmp/nonexistent/sub"
        );

        // Root path — returns as-is
        assert_eq!(find_jetbrains_project_root("/"), "/");
    }

    #[test]
    fn test_jetbrains_url_scheme() {
        assert_eq!(jetbrains_url_scheme("PhpStorm"), Some("phpstorm"));
        assert_eq!(jetbrains_url_scheme("IntelliJ IDEA"), Some("idea"));
        assert_eq!(jetbrains_url_scheme("IntelliJ IDEA CE"), Some("idea"));
        assert_eq!(jetbrains_url_scheme("WebStorm"), Some("webstorm"));
        assert_eq!(jetbrains_url_scheme("PyCharm"), Some("pycharm"));
        assert_eq!(jetbrains_url_scheme("PyCharm CE"), Some("pycharm"));
        assert_eq!(jetbrains_url_scheme("GoLand"), Some("goland"));
        assert_eq!(jetbrains_url_scheme("CLion"), Some("clion"));
        assert_eq!(jetbrains_url_scheme("Rider"), Some("rider"));
        assert_eq!(jetbrains_url_scheme("RubyMine"), Some("rubymine"));
        assert_eq!(jetbrains_url_scheme("DataGrip"), Some("datagrip"));
        assert_eq!(jetbrains_url_scheme("Android Studio"), Some("studio"));
        assert_eq!(jetbrains_url_scheme("Aqua"), Some("aqua"));
        assert_eq!(jetbrains_url_scheme("Fleet"), Some("fleet"));
        assert_eq!(jetbrains_url_scheme("RustRover"), Some("rustrover"));
        assert_eq!(jetbrains_url_scheme("Visual Studio Code"), None);
        assert_eq!(jetbrains_url_scheme("Unknown IDE"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_get_app_name_iterm_server_process() {
        assert_eq!(
            get_app_name("/Users/user/Library/Application Support/iTerm2/iTermServer-3.6.6"),
            Some("iTerm")
        );
        assert_eq!(get_app_name("iTermServer-3.5.0"), Some("iTerm"));
    }
}
