//! What c9watch knows about each harness it reads (roadmap M2): the
//! registry in `registry.json`, version checks, and source checks.
//!
//! `registry.json` is the one place that lists, per provider: the label,
//! the corpus folder, whether support is full or a preview, the last
//! verified version and how far from it still counts as verified
//! (`verifiedLine`), the binaries whose `--version` may be run
//! (`versionProbe` turns that off for one provider), where the records
//! live, and the record types c9watch knows. `c9watch doctor`, Settings ›
//! About and the compatibility page all read it.
//!
//! `dataRoot` and `recordFiles` are one string or a list ([`OneOrMany`]):
//! a harness that keeps its records in more than one folder lists them
//! all, and every `recordFiles` pattern is looked for under every root.

#[cfg(test)]
mod doc_lists;
pub mod doctor;

use crate::session::SessionProvider;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

/// How much of a version must match `verifiedVersion` to count as verified.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum VerifiedLine {
    /// The same version string.
    Exact,
    /// The same first two numbers (`2.1.x`).
    Minor,
    /// The same first number (`2.x`).
    Major,
}

impl VerifiedLine {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Minor => "minor",
            Self::Major => "major",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Support {
    Supported,
    Preview,
}

/// Where `dataRoot` starts.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DataRootBase {
    /// The home directory.
    #[default]
    Home,
    /// `$XDG_DATA_HOME`, else `~/.local/share` (OpenCode's own rule).
    XdgData,
}

/// One string, or a list of them (never empty). Written back the way it
/// was read: one value as a plain string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OneOrMany(Vec<String>);

impl OneOrMany {
    /// The one value, or the list in the order given. Panics on an empty
    /// list (the registry never has one: a parse error).
    pub fn new(values: Vec<String>) -> Self {
        assert!(!values.is_empty(), "a OneOrMany is never empty");
        Self(values)
    }

    /// The first value (the only one in the single form).
    pub fn first(&self) -> &str {
        &self.0[0]
    }

    /// Every value, in order.
    pub fn all(&self) -> &[String] {
        &self.0
    }
}

impl Serialize for OneOrMany {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0.as_slice() {
            [one] => one.serialize(serializer),
            many => many.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for OneOrMany {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Form {
            One(String),
            Many(Vec<String>),
        }
        match Form::deserialize(deserializer)? {
            Form::One(one) => Ok(Self(vec![one])),
            Form::Many(many) if !many.is_empty() => Ok(Self(many)),
            Form::Many(_) => Err(serde::de::Error::custom("an empty list")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HarnessEntry {
    pub provider: SessionProvider,
    pub label: String,
    /// The short badge of dense rows (`providerShortLabel` in
    /// `src/lib/provider.ts`, which reads it from here).
    pub short_label: String,
    /// The provider's colour in the UI, the same everywhere: `text` on
    /// badges, menu markers and dense-row tags, `fill` in charts. Never a
    /// status colour (tested in `scripts/test-provider-colors.mjs`); the
    /// macOS widget repeats `text` in `Theme.providerColor` (tested).
    pub color: ProviderColor,
    /// The name `c9watch --help` uses when it is not the label ("Cursor
    /// Agent"). See [`cli_about`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help_label: Option<String>,
    /// What `c9watch tree` links for this harness, as the docs' coverage
    /// table says it ("subagents, teammates"; "no links" without the
    /// `subagents` capability, tested). Docs only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_links: Option<String>,
    /// The provider's folder under `tests/corpus` (roadmap M3). `null`: no
    /// real record exists yet, so nothing can be verified: the entry must
    /// then be a preview with an empty `verifiedVersion` (tested), and the
    /// daily version check and the corpus tests skip it.
    pub corpus_dir: Option<String>,
    pub support: Support,
    /// `harnessVersion` of the corpus manifest; empty when none is known.
    pub verified_version: String,
    pub verified_line: VerifiedLine,
    pub verified_line_reason: String,
    pub binaries: Vec<String>,
    /// Whether `<binary> --version` may be run. Off: the version is read
    /// from the records only.
    pub version_probe: bool,
    /// Whether the Monitor hint may name this harness. Default on.
    #[serde(default = "default_true")]
    pub monitor_hint: bool,
    /// Why `monitorHint` is off.
    #[serde(default)]
    pub monitor_hint_reason: Option<String>,
    /// Dotted JSON path of the harness version inside a record, if any.
    pub record_version: Option<String>,
    /// What only some providers have and the UI asks about. The adapter's
    /// [`Capabilities`](crate::session::adapters::Capabilities) decide; this
    /// repeats them for the frontend, which reads this file (tested).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<Feature>,
    /// The shell command that continues a session in its project folder,
    /// with `{id}` for the session id. `None`: not known, and the UI offers
    /// the id only. Never guess one: a wrong command starts a new session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_command: Option<String>,
    /// The folder (or, for OpenCode, the database file) the data is in, or
    /// several folders.
    pub data_root: OneOrMany,
    #[serde(default)]
    pub data_root_base: DataRootBase,
    /// `/`-separated patterns of record files under each `dataRoot`; `*`
    /// matches within one path segment. `None`: the data is not record
    /// files.
    pub record_files: Option<OneOrMany>,
    pub known_record_types: Vec<String>,
}

/// `features` of a registry entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Feature {
    /// The activity timeline (`c9watch activity`).
    Activity,
    /// The review card (`c9watch review`).
    Review,
}

/// `color` of a registry entry: two `#rrggbb` values of one hue.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderColor {
    pub text: String,
    pub fill: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Registry {
    pub schema: u32,
    pub about: String,
    pub providers: Vec<HarnessEntry>,
}

fn default_true() -> bool {
    true
}

/// Folders a harness installer puts its binary in, searched after `PATH` by
/// the app: a macOS app started from Finder, the Dock or a login item gets
/// launchd's short `PATH`, which holds none of them. The Claude Code ones
/// are `claude_path`'s; the rest are the other harnesses' installers and the
/// usual global package folders. Version managers (nvm, fnm, asdf) put
/// binaries in per-version folders and are not searched.
pub fn app_install_dirs(home: &Path) -> Vec<PathBuf> {
    let mut dirs = crate::claude_path::candidate_dirs(home);
    for extra in [
        home.join(".opencode").join("bin"),
        home.join(".bun").join("bin"),
        home.join(".npm-global").join("bin"),
        home.join(".volta").join("bin"),
        home.join(".cargo").join("bin"),
    ] {
        if !dirs.contains(&extra) {
            dirs.push(extra);
        }
    }
    dirs
}

/// `path_var` with `extra` folders appended, for `find_on_path`.
pub fn path_with(
    path_var: Option<&std::ffi::OsStr>,
    extra: &[PathBuf],
) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = path_var
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    for dir in extra {
        if !dirs.contains(dir) {
            dirs.push(dir.clone());
        }
    }
    if dirs.is_empty() {
        return None;
    }
    std::env::join_paths(dirs).ok()
}

pub const REGISTRY_JSON: &str = include_str!("registry.json");

static REGISTRY: LazyLock<Registry> =
    LazyLock::new(|| serde_json::from_str(REGISTRY_JSON).expect("embedded harness registry"));

pub fn registry() -> &'static Registry {
    &REGISTRY
}

/// The top-level `about` line of `c9watch --help`: every harness of the
/// registry in order, by its `helpLabel` or label, a preview marked
/// "(preview)".
pub fn cli_about() -> String {
    about_line(&registry().providers)
}

/// The help of the detection commands' `--provider` flag: every
/// registry key, in order.
pub fn provider_flag_help() -> String {
    provider_flag_line(&registry().providers)
}

fn provider_flag_line(entries: &[HarnessEntry]) -> String {
    let keys: Vec<&str> = entries.iter().map(|e| e.provider.as_key()).collect();
    format!(
        "Read only these providers: {}. Repeat the flag or separate names with commas. Default: every provider",
        keys.join(", ")
    )
}

/// A help line that names the providers whose adapter declares `has`:
/// "`text` (Claude Code, Codex, Pi)", by `helpLabel` or label, in registry
/// order.
pub fn help_with_providers(
    text: &str,
    has: fn(&crate::session::adapters::Capabilities) -> bool,
) -> String {
    let names: Vec<&str> = registry()
        .providers
        .iter()
        .filter(|e| has(&crate::session::adapters::capabilities(e.provider)))
        .map(|e| e.help_label.as_deref().unwrap_or(&e.label))
        .collect();
    format!("{text} ({})", names.join(", "))
}

/// The name the help and the docs use: `helpLabel` or label, "(preview)"
/// for a preview harness.
fn help_name(e: &HarnessEntry) -> String {
    let name = e.help_label.as_deref().unwrap_or(&e.label);
    match e.support {
        Support::Supported => name.to_string(),
        Support::Preview => format!("{name} (preview)"),
    }
}

/// "Claude Code, Codex and Pi": every entry's [`help_name`], in order.
fn agent_list(entries: &[HarnessEntry]) -> String {
    let names: Vec<String> = entries.iter().map(help_name).collect();
    and_list(&names)
}

/// "a, b and c".
fn and_list(names: &[String]) -> String {
    match names.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// The `list` golden of a harness, `list-<key in kebab case>`
/// (`list-claude-code`), whether or not it exists.
#[cfg(test)]
pub(crate) fn list_golden_name(e: &HarnessEntry) -> String {
    let mut name = String::from("list-");
    for c in e.provider.as_key().chars() {
        if c.is_ascii_uppercase() {
            name.push('-');
            name.push(c.to_ascii_lowercase());
        } else {
            name.push(c);
        }
    }
    name
}

fn about_line(entries: &[HarnessEntry]) -> String {
    format!("Monitor coding-agent sessions: {}", agent_list(entries))
}

/// The registry entry of `provider`. Every provider of
/// [`SessionProvider::ALL`] has one (tested). `Reported` has none, on
/// purpose: it is not a harness c9watch reads (a hook states the status
/// through `c9watch report`), so it has no version, data root or record
/// types, and `doctor`, `unreadableSources` and the Monitor hint never name
/// it. Nothing calls this with `Reported`.
pub fn entry(provider: SessionProvider) -> &'static HarnessEntry {
    registry()
        .providers
        .iter()
        .find(|e| e.provider == provider)
        .expect("every provider is in the harness registry")
}

// ── Versions ────────────────────────────────────────────────────────

/// The first version-shaped token of `text` (`2.1.329`, `0.171.0-alpha.1`,
/// `2026.10.14-0f9edde`), at most 64 characters.
pub fn parse_version(text: &str) -> Option<String> {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\d+(?:\.\d+)+(?:-[0-9A-Za-z][0-9A-Za-z.]*)?").expect("version regex")
    });
    RE.find(text)
        .map(|m| m.as_str())
        .filter(|v| v.len() <= 64)
        .map(str::to_string)
}

/// As [`parse_version`], but the first line that names `name` (any case)
/// and holds a version wins, so a wrapper that prints its runtime's version
/// first (`Node.js v22.11.0`) is not taken for the harness. Falls back to
/// the first version of `text`.
pub fn parse_version_named(text: &str, name: &str) -> Option<String> {
    let name = name.to_lowercase();
    if !name.is_empty() {
        if let Some(version) = text
            .lines()
            .filter(|line| line.to_lowercase().contains(&name))
            .find_map(parse_version)
        {
            return Some(version);
        }
    }
    parse_version(text)
}

fn numbers(version: &str) -> Option<Vec<u64>> {
    let core = version.split(['-', '+']).next()?;
    core.split('.').map(|part| part.parse().ok()).collect()
}

/// Whether `installed` counts as verified against `verified` on `line`.
/// An empty `verified` verifies nothing.
pub fn version_is_verified(installed: &str, verified: &str, line: VerifiedLine) -> bool {
    if verified.is_empty() || installed.is_empty() {
        return false;
    }
    let width = match line {
        VerifiedLine::Exact => return installed == verified,
        VerifiedLine::Minor => 2,
        VerifiedLine::Major => 1,
    };
    match (numbers(installed), numbers(verified)) {
        (Some(a), Some(b)) if a.len() >= width && b.len() >= width => a[..width] == b[..width],
        _ => false,
    }
}

/// Runs `<binary> --version` for the first of `binaries` found on `path_var`
/// and returns the version it prints. No shell and no other argument; stdin
/// is closed, stderr dropped, stdout read up to 4 KiB. The process runs in
/// its own process group, and the whole group is killed once `timeout` has
/// passed, also when a background child it left holds stdout open. `None`
/// when no binary is found or it prints no version.
pub fn probe_version(
    binaries: &[String],
    path_var: Option<&std::ffi::OsStr>,
    timeout: Duration,
) -> Option<String> {
    let binary = binaries
        .iter()
        .find_map(|name| find_on_path(name, path_var))?;
    run_version(&binary, timeout)
}

/// The first executable file named `name` in the folders of `path_var`.
/// Only plain names are looked up (no `/`).
pub fn find_on_path(name: &str, path_var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    if name.is_empty() || name.contains('/') {
        return None;
    }
    std::env::split_paths(path_var?)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable_file(candidate))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn run_version(binary: &Path, timeout: Duration) -> Option<String> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use wait_timeout::ChildExt;
    let deadline = std::time::Instant::now() + timeout;
    let mut command = Command::new(binary);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own group, so a timeout can stop what it started too.
        command.process_group(0);
    }
    let mut child = loop {
        match command.spawn() {
            Ok(child) => break child,
            // Linux: the file is still open for writing somewhere, as when it
            // is being installed, or another thread forked while writing it.
            // That passes quickly, so try again until the deadline.
            #[cfg(unix)]
            Err(e)
                if e.raw_os_error() == Some(libc::ETXTBSY)
                    && std::time::Instant::now() + Duration::from_millis(20) < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return None,
        }
    };
    let timeout = deadline.saturating_duration_since(std::time::Instant::now());
    let stdout = child.stdout.take()?;
    // Read on a thread so a chatty child cannot block on a full pipe. Each
    // read comes back on a channel as it happens, not only at EOF: a process
    // can hold the pipe open after the binary exits, also one outside its
    // group that killing the group does not end, and what the binary printed
    // before it exited is already in the pipe and read by then.
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut stdout = stdout.take(4096);
        let mut chunk = [0u8; 4096];
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(chunk[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        // Dropping `tx` here tells the receiver the pipe is done.
    });
    let finished = matches!(child.wait_timeout(timeout), Ok(Some(_)));
    let buf = match finished {
        true => {
            let mut buf = Vec::new();
            let mut ended = false;
            loop {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                match rx.recv_timeout(remaining) {
                    Ok(chunk) => buf.extend_from_slice(&chunk),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        ended = true;
                        break;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                }
            }
            if !ended {
                kill_group(&mut child);
                // The binary has exited, so its output is in the pipe: take
                // whatever the reader still hands over, for 200 ms in all.
                let grace = std::time::Instant::now() + Duration::from_millis(200);
                while let Ok(chunk) =
                    rx.recv_timeout(grace.saturating_duration_since(std::time::Instant::now()))
                {
                    buf.extend_from_slice(&chunk);
                }
            }
            Some(buf)
        }
        false => {
            kill_group(&mut child);
            None
        }
    };
    let _ = child.wait();
    let name = binary.file_name()?.to_string_lossy();
    parse_version_named(&String::from_utf8_lossy(&buf?), &name)
}

/// Kills the process group `child` leads (unix), else `child` alone.
fn kill_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    if let Ok(pid) = libc::pid_t::try_from(child.id()) {
        // SAFETY: kill(2) with a negative pid signals that process group;
        // the group was created for this child (process_group(0)).
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

// ── Sources ─────────────────────────────────────────────────────────

/// The first `dataRoot` of `entry` for this home (the only one of every
/// harness so far).
pub fn data_root(entry: &HarnessEntry, home: &Path, xdg_data_home: Option<&Path>) -> PathBuf {
    root_under(entry, entry.data_root.first(), home, xdg_data_home)
}

/// Every `dataRoot` of `entry` for this home, in order.
pub fn data_roots(entry: &HarnessEntry, home: &Path, xdg_data_home: Option<&Path>) -> Vec<PathBuf> {
    entry
        .data_root
        .all()
        .iter()
        .map(|root| root_under(entry, root, home, xdg_data_home))
        .collect()
}

fn root_under(
    entry: &HarnessEntry,
    root: &str,
    home: &Path,
    xdg_data_home: Option<&Path>,
) -> PathBuf {
    match entry.data_root_base {
        DataRootBase::Home => home.join(root),
        DataRootBase::XdgData => xdg_data_home
            .filter(|p| p.is_absolute())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| home.join(".local").join("share"))
            .join(root),
    }
}

/// The data roots of `entry` that hold record files, for this home. Empty
/// for a harness whose data is not record files (OpenCode).
pub fn record_roots(
    entry: &HarnessEntry,
    home: &Path,
    xdg_data_home: Option<&Path>,
) -> Vec<PathBuf> {
    if entry.record_files.is_none() {
        return Vec::new();
    }
    data_roots(entry, home, xdg_data_home)
}

/// `dataRoot` as shown to the user: `~/…` under the home directory; several
/// roots joined by ", ".
pub fn display_root(entry: &HarnessEntry, home: &Path, xdg_data_home: Option<&Path>) -> String {
    data_roots(entry, home, xdg_data_home)
        .iter()
        .map(|root| match root.strip_prefix(home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => root.display().to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RootState {
    Missing,
    Readable,
    Unreadable,
}

/// Whether the data of `entry` can be read: a folder that lists, or for
/// OpenCode a file that opens. A missing root is `Missing`, not an error.
/// The reason, when unreadable, is a short sentence without OS error text.
/// With several roots: the first unreadable one, else readable when one
/// is, else missing.
pub fn check_data_root(
    entry: &HarnessEntry,
    home: &Path,
    xdg_data_home: Option<&Path>,
) -> (RootState, Option<String>) {
    let mut state = (RootState::Missing, None);
    for root in data_roots(entry, home, xdg_data_home) {
        let shown = match root.strip_prefix(home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => root.display().to_string(),
        };
        match check_one_root(entry, root, shown) {
            unreadable @ (RootState::Unreadable, _) => return unreadable,
            readable @ (RootState::Readable, _) => state = readable,
            (RootState::Missing, _) => {}
        }
    }
    state
}

fn check_one_root(
    entry: &HarnessEntry,
    root: PathBuf,
    shown: String,
) -> (RootState, Option<String>) {
    let meta = match std::fs::metadata(&root) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (RootState::Missing, None),
        Err(_) => {
            return (
                RootState::Unreadable,
                Some(format!("{shown} could not be opened.")),
            )
        }
    };
    if entry.record_files.is_none() {
        // A file (the OpenCode database).
        return if meta.is_file() && std::fs::File::open(&root).is_ok() {
            (RootState::Readable, None)
        } else {
            (
                RootState::Unreadable,
                Some(format!("{shown} could not be opened.")),
            )
        };
    }
    if !meta.is_dir() {
        return (
            RootState::Unreadable,
            Some(format!("{shown} is not a folder.")),
        );
    }
    match std::fs::read_dir(&root) {
        Ok(_) => (RootState::Readable, None),
        Err(_) => (
            RootState::Unreadable,
            Some(format!("{shown} could not be listed.")),
        ),
    }
}

/// A source that could not be read in one detection pass: (c).
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UnreadableSource {
    pub provider: SessionProvider,
    pub reason: String,
}

/// The unreadable source for a detection error. The error text is not
/// repeated (it can hold paths and OS wording), except where the provider
/// writes its own (`ProviderAdapter::detection_failure_reason`: OpenCode).
pub fn detection_failure(provider: SessionProvider, error: &str) -> UnreadableSource {
    let reason = crate::session::adapters::registry()
        .find(provider)
        .and_then(|adapter| adapter.detection_failure_reason(error))
        .unwrap_or_else(|| format!("{} could not be read.", provider.label()));
    UnreadableSource { provider, reason }
}

/// The data roots of the providers in `filter` that exist but cannot be
/// read, plus `failures` (providers whose detection returned an error).
/// One entry per provider; a detection error wins over the root check.
pub fn unreadable_sources(
    filter: crate::session::ProviderFilter,
    home: Option<&Path>,
    failures: Vec<UnreadableSource>,
) -> Vec<UnreadableSource> {
    unreadable_sources_with(crate::session::adapters::registry(), filter, home, failures)
}

/// [`unreadable_sources`] for the providers of `registry`, each with its
/// adapter's harness entry, in the registry's order.
pub fn unreadable_sources_with(
    adapters: &crate::session::adapters::Registry,
    filter: crate::session::ProviderFilter,
    home: Option<&Path>,
    failures: Vec<UnreadableSource>,
) -> Vec<UnreadableSource> {
    let mut out = failures;
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    if let Some(home) = home {
        // A reports-only provider has no entry and no data root.
        for adapter in adapters
            .adapters()
            .filter(|a| !a.capabilities().reports_only())
        {
            let entry = adapter.harness();
            if !filter.includes(entry.provider) || out.iter().any(|u| u.provider == entry.provider)
            {
                continue;
            }
            match check_data_root(entry, home, xdg.as_deref()) {
                (RootState::Unreadable, Some(reason)) => out.push(UnreadableSource {
                    provider: entry.provider,
                    reason,
                }),
                // A root that opens can still be unreadable to its
                // adapter (OpenCode 2 without a server: owner decision 8).
                (RootState::Readable, _) => {
                    let problem = adapter.readable_root_problem(
                        &data_root(entry, home, xdg.as_deref()),
                        &display_root(entry, home, xdg.as_deref()),
                    );
                    if let Some(reason) = problem {
                        out.push(UnreadableSource {
                            provider: entry.provider,
                            reason,
                        })
                    }
                }
                _ => {}
            }
        }
    }
    out.sort_by_key(|u| adapters.adapters().position(|a| a.provider() == u.provider));
    out
}

/// Record files of `entry` under `root`, newest first (by modification
/// time, then path), at most `limit`.
pub fn record_files(entry: &HarnessEntry, root: &Path, limit: usize) -> Vec<PathBuf> {
    record_files_under(entry, std::slice::from_ref(&root.to_path_buf()), limit)
}

/// [`record_files`] under every one of `roots`, as one list.
pub fn record_files_under(entry: &HarnessEntry, roots: &[PathBuf], limit: usize) -> Vec<PathBuf> {
    let Some(patterns) = entry.record_files.as_ref() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for root in roots {
        for pattern in patterns.all() {
            let segments: Vec<&str> = pattern.split('/').collect();
            walk(root, &segments, &mut found);
        }
    }
    found.sort();
    found.dedup();
    let mut stamped: Vec<(std::time::SystemTime, PathBuf)> = found
        .into_iter()
        .filter_map(|p| {
            let meta = std::fs::metadata(&p).ok()?;
            meta.is_file()
                .then(|| (meta.modified().unwrap_or(std::time::UNIX_EPOCH), p))
        })
        .collect();
    stamped.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    stamped.into_iter().take(limit).map(|(_, p)| p).collect()
}

fn walk(dir: &Path, segments: &[&str], out: &mut Vec<PathBuf>) {
    let Some((first, rest)) = segments.split_first() else {
        return;
    };
    // Bound the walk: no folder of these trees needs more entries.
    const MAX_ENTRIES: usize = 20_000;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten().take(MAX_ENTRIES) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !segment_matches(first, name) {
            continue;
        }
        let path = entry.path();
        if rest.is_empty() {
            out.push(path);
        } else if entry.file_type().is_ok_and(|t| t.is_dir()) {
            walk(&path, rest, out);
        }
    }
}

/// `*` matches any run of characters within one segment.
fn segment_matches(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == name;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !name.starts_with(first) || !name[first.len()..].ends_with(last) {
        return false;
    }
    let mut rest = &name[first.len()..name.len() - last.len()];
    for part in &parts[1..parts.len() - 1] {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    true
}

/// The harness table of `website/src/content/docs/compatibility.md`,
/// rendered from the registry. `compatibility_page_matches_the_registry`
/// fails when the page drifts and prints this text to paste.
/// `; or the <label> server you set` for a harness whose adapter also
/// reads its server (OpenCode, M8); nothing for a database only.
fn server_you_set(e: &HarnessEntry) -> String {
    let server = crate::session::adapters::capabilities(e.provider)
        .data_sources
        .contains(&crate::session::adapters::DataSource::Server);
    if server {
        format!("; or the {} server you set", e.label)
    } else {
        String::new()
    }
}

pub fn compatibility_table() -> String {
    let mut out = String::from(
        "| Agent | Status | Last verified version | Versions treated as verified | Records read from |\n|---|---|---|---|---|\n",
    );
    for e in &registry().providers {
        let status = match e.support {
            Support::Supported => "Supported",
            Support::Preview => "Preview",
        };
        let (version, range) = if e.verified_version.is_empty() {
            ("Not verified yet".to_string(), "None".to_string())
        } else {
            let range = match e.verified_line {
                VerifiedLine::Exact => format!("{} only", e.verified_version),
                _ => doctor::verified_range(e),
            };
            (e.verified_version.clone(), range)
        };
        let root = match (e.record_files.as_ref(), e.data_root_base) {
            // No record files: a database, read-only, or the harness's
            // server when the user sets one (OpenCode, M8) and the adapter
            // reads one.
            (None, DataRootBase::XdgData) => format!(
                "{} (or under `$XDG_DATA_HOME`), read-only{}",
                e.data_root
                    .all()
                    .iter()
                    .map(|root| format!("`~/.local/share/{root}`"))
                    .collect::<Vec<_>>()
                    .join(", "),
                server_you_set(e)
            ),
            (None, DataRootBase::Home) => format!(
                "{}, read-only{}",
                e.data_root
                    .all()
                    .iter()
                    .map(|root| format!("`~/{root}`"))
                    .collect::<Vec<_>>()
                    .join(", "),
                server_you_set(e)
            ),
            (Some(_), DataRootBase::Home) => e
                .data_root
                .all()
                .iter()
                .map(|root| format!("`~/{root}`"))
                .collect::<Vec<_>>()
                .join(", "),
            (Some(_), DataRootBase::XdgData) => format!(
                "{} (or under `$XDG_DATA_HOME`)",
                e.data_root
                    .all()
                    .iter()
                    .map(|root| format!("`~/.local/share/{root}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        out.push_str(&format!(
            "| {} | {status} | {version} | {range} | {root} |\n",
            e.label
        ));
    }
    out
}

#[cfg(test)]
const COMPAT_START: &str = "<!-- harness-registry:start -->\n";
#[cfg(test)]
const COMPAT_END: &str = "<!-- harness-registry:end -->";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionProvider;

    /// Owner, 2026-12-04: the Monitor hint never names Cursor (until Grok
    /// Build). OpenCode is verified since M8 but stays out of the hint until
    /// the owner decides (M8 review).
    #[test]
    fn cursor_and_opencode_are_left_out_of_the_hint() {
        let hinted: Vec<SessionProvider> = registry()
            .providers
            .iter()
            .filter(|e| e.monitor_hint)
            .map(|e| e.provider)
            .collect();
        assert_eq!(
            hinted,
            [
                SessionProvider::ClaudeCode,
                SessionProvider::Codex,
                SessionProvider::Pi,
                // M9 review: hinted while unverified, so the hint says a
                // status may be wrong (owner to confirm).
                SessionProvider::Copilot,
            ]
        );
        assert_eq!(entry(SessionProvider::Opencode).verified_version, "2.0.15");
        assert_eq!(entry(SessionProvider::Cursor).verified_version, "");
    }

    #[test]
    fn app_install_dirs_are_searched_after_path() {
        let home = Path::new("/h");
        let dirs = app_install_dirs(home);
        assert_eq!(dirs[0], home.join(".local/bin"));
        assert!(dirs.contains(&home.join(".opencode/bin")));
        let joined = path_with(Some(std::ffi::OsStr::new("/usr/bin")), &dirs).unwrap();
        let split: Vec<PathBuf> = std::env::split_paths(&joined).collect();
        assert_eq!(split[0], Path::new("/usr/bin"));
        assert_eq!(split.len(), 1 + dirs.len());
        assert_eq!(path_with(None, &[]), None);
    }

    #[test]
    fn compatibility_page_matches_the_registry() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../website/src/content/docs/compatibility.md");
        let doc = std::fs::read_to_string(&path).unwrap();
        let start = doc.find(COMPAT_START).expect("start marker") + COMPAT_START.len();
        let end = doc.find(COMPAT_END).expect("end marker");
        let expected = compatibility_table();
        // M8: OpenCode is read from its database, or from a server the user
        // sets.
        assert!(expected.contains(
            "| `~/.local/share/opencode/opencode.db` (or under `$XDG_DATA_HOME`), read-only; or the OpenCode server you set |\n"
        ));
        assert!(
            doc[start..end] == expected,
            "compatibility.md is out of date; replace the text between the markers with:\n\n{expected}"
        );
    }

    fn corpus_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus")
    }

    #[test]
    fn every_provider_has_one_registry_entry_in_provider_order() {
        let keys: Vec<SessionProvider> = registry().providers.iter().map(|e| e.provider).collect();
        assert_eq!(keys, SessionProvider::ALL.to_vec());
        for provider in SessionProvider::ALL {
            assert_eq!(entry(provider).label, provider.label());
        }
    }

    /// The short badges are distinct, upper case and short: the frontend
    /// shows them in dense rows (`providerShortLabel`).
    #[test]
    fn short_labels_are_distinct_short_capitals() {
        let mut seen = std::collections::HashSet::new();
        for e in &registry().providers {
            let s = &e.short_label;
            assert!(
                (2..=3).contains(&s.len()) && s.chars().all(|c| c.is_ascii_uppercase()),
                "{:?}: {s:?}",
                e.provider
            );
            assert!(seen.insert(s.clone()), "{s} is used twice");
        }
    }

    /// The `--help` line is built from the registry. The first five entries
    /// give the hand-written text, byte for byte (M1's, and M8's with
    /// OpenCode supported); a provider added after them is appended.
    #[test]
    fn the_help_about_line_is_built_from_the_registry() {
        assert_eq!(
            about_line(&registry().providers[..5]),
            "Monitor coding-agent sessions: Claude Code, Codex, Cursor Agent, Pi and OpenCode"
        );
        assert_eq!(cli_about(), about_line(&registry().providers));
        assert_eq!(
            about_line(&registry().providers[..1]),
            "Monitor coding-agent sessions: Claude Code"
        );
        assert_eq!(
            provider_flag_line(&registry().providers[..5]),
            "Read only these providers: claudeCode, codex, cursor, pi, opencode. Repeat the flag or separate names with commas. Default: every provider"
        );
        assert_eq!(
            provider_flag_help(),
            provider_flag_line(&registry().providers)
        );
        // The `history`, `search` and `cost` lines M4 wrote by hand.
        assert!(help_with_providers("x", |c| c.history)
            .starts_with("x (Claude Code, Codex, Cursor Agent, Pi"));
        assert!(help_with_providers("x", |c| c.cost).starts_with("x (Claude Code, Codex, Pi"));
    }

    /// `verifiedVersion` is the corpus manifest's `harnessVersion` (M3's
    /// "last verified version"), or empty when the manifest has none.
    #[test]
    fn verified_versions_match_the_corpus_manifests() {
        for e in &registry().providers {
            assert!(!e.verified_line_reason.is_empty());
            let Some(corpus_dir) = &e.corpus_dir else {
                // No real record yet: nothing can be verified, and the
                // harness is a preview until a record lands in the corpus.
                assert_eq!(e.verified_version, "", "{:?}", e.provider);
                assert_eq!(e.support, Support::Preview, "{:?}", e.provider);
                continue;
            };
            let path = corpus_root().join(corpus_dir).join("manifest.json");
            let manifest: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(manifest["provider"], corpus_dir.as_str(), "{path:?}");
            let want = manifest["harnessVersion"].as_str().unwrap_or("");
            // Empty: nothing verified on purpose (Cursor). Never a version
            // the corpus does not hold.
            if !e.verified_version.is_empty() {
                assert_eq!(e.verified_version, want, "{:?}", e.provider);
            }
            assert_eq!(
                e.monitor_hint,
                e.monitor_hint_reason.is_none(),
                "{:?}",
                e.provider
            );
            assert!(!e.verified_line_reason.is_empty());
        }
    }

    /// The registry's roots are the ones the detectors read.
    #[test]
    fn data_roots_are_the_detectors_roots() {
        let home = Path::new("/h");
        let root = |p| data_root(entry(p), home, None);
        assert_eq!(
            root(SessionProvider::Codex),
            crate::session::codex_sessions_root(home)
        );
        assert_eq!(
            root(SessionProvider::Pi),
            crate::session::pi::pi_sessions_root(home)
        );
        assert_eq!(
            root(SessionProvider::ClaudeCode),
            home.join(".claude/projects")
        );
        assert_eq!(root(SessionProvider::Cursor), home.join(".cursor/projects"));
        assert_eq!(
            root(SessionProvider::Opencode),
            home.join(".local/share/opencode/opencode.db")
        );
        assert_eq!(
            data_root(
                entry(SessionProvider::Opencode),
                home,
                Some(Path::new("/x"))
            ),
            Path::new("/x/opencode/opencode.db")
        );
    }

    /// Every record type in the corpus is known: the verified records are
    /// case (a)-free by definition.
    #[test]
    fn every_corpus_record_type_is_known() {
        for e in registry()
            .providers
            .iter()
            .filter(|e| e.record_files.is_some())
        {
            let Some(corpus_dir) = &e.corpus_dir else {
                continue;
            };
            let root = data_root(e, &corpus_root().join(corpus_dir).join("home"), None);
            let files = record_files(e, &root, 100);
            assert!(
                !files.is_empty(),
                "{:?}: no corpus record found",
                e.provider
            );
            for file in files {
                let health = crate::session::record_health::scan_tail(
                    e.provider,
                    std::fs::File::open(&file).unwrap(),
                    1 << 24,
                )
                .unwrap();
                assert!(health.records > 0);
                assert!(
                    health.unknown_types.is_empty(),
                    "{:?}: {:?}",
                    e.provider,
                    health.unknown_types
                );
                assert_eq!(health.unreadable_records, 0);
                assert_eq!(health.uncertain, None, "{:?}", e.provider);
            }
        }
    }

    #[test]
    fn versions_parse_from_version_output() {
        assert_eq!(
            parse_version("2.1.329 (Claude Code)\n").as_deref(),
            Some("2.1.329")
        );
        assert_eq!(
            parse_version("codex-cli 0.172.0").as_deref(),
            Some("0.172.0")
        );
        assert_eq!(
            parse_version("2026.10.14-0f9edde\n").as_deref(),
            Some("2026.10.14-0f9edde")
        );
        assert_eq!(parse_version("no version"), None);
    }

    #[test]
    fn the_version_next_to_the_harness_name_wins() {
        let text = "Node.js v22.11.0\nclaude 2.1.329\n";
        assert_eq!(parse_version(text).as_deref(), Some("22.11.0"));
        assert_eq!(
            parse_version_named(text, "claude").as_deref(),
            Some("2.1.329")
        );
        assert_eq!(
            parse_version_named("2.1.329 (Claude Code)\n", "claude").as_deref(),
            Some("2.1.329")
        );
        // No line names it: the first version.
        assert_eq!(
            parse_version_named("2026.10.14-0f9edde\n", "cursor-agent").as_deref(),
            Some("2026.10.14-0f9edde")
        );
        assert_eq!(parse_version_named("no version", "pi"), None);
    }

    /// The review's case: the binary exits but leaves a background child
    /// holding stdout. The probe still ends by its deadline.
    #[cfg(unix)]
    #[test]
    fn the_version_probe_ends_when_a_background_child_holds_stdout() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("forkingharness");
        std::fs::write(&script, "#!/bin/sh\nsleep 30 &\necho 4.5.6\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::ffi::OsString::from(tmp.path());
        let started = std::time::Instant::now();
        let version = probe_version(
            &["forkingharness".into()],
            Some(&path),
            Duration::from_secs(2),
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "took {:?}",
            started.elapsed()
        );
        assert_eq!(version.as_deref(), Some("4.5.6"));
    }

    /// The stdout pipe can also be held by a process outside the binary's
    /// group, which killing the group does not end: a child that leaves the
    /// group, or (macOS, where a new pipe is made close-on-exec in a second
    /// step) a process another thread started in that window. What the
    /// binary printed before it exited still counts.
    #[cfg(unix)]
    #[test]
    fn the_version_probe_keeps_the_output_when_a_process_outside_the_group_holds_stdout() {
        use std::os::unix::fs::PermissionsExt;
        if find_on_path("perl", std::env::var_os("PATH").as_deref()).is_none() {
            eprintln!("skipped: no perl to leave the process group with");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("escapingharness");
        std::fs::write(
            &script,
            "#!/bin/sh\nperl -e 'setpgrp(0, 0); sleep 20' &\necho 4.5.6\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::ffi::OsString::from(tmp.path());
        let started = std::time::Instant::now();
        let version = probe_version(
            &["escapingharness".into()],
            Some(&path),
            Duration::from_secs(2),
        );
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "took {:?}",
            started.elapsed()
        );
        assert_eq!(version.as_deref(), Some("4.5.6"));
    }

    #[test]
    fn verified_lines_compare_the_right_parts() {
        use VerifiedLine::*;
        assert!(version_is_verified("2.1.340", "2.1.329", Minor));
        assert!(!version_is_verified("2.2.0", "2.1.329", Minor));
        assert!(version_is_verified("2.9.0", "2.1.329", Major));
        assert!(!version_is_verified("3.0.0", "2.1.329", Major));
        assert!(version_is_verified("1.3.0", "1.3.0", Exact));
        assert!(!version_is_verified("1.3.1", "1.3.0", Exact));
        assert!(!version_is_verified("1.3.0", "", Minor));
        assert!(!version_is_verified("2026.10.14-0f9edde", "", Exact));
        assert!(version_is_verified("0.171.2-alpha.1", "0.171.0", Minor));
    }

    #[test]
    fn segments_match_stars() {
        assert!(segment_matches("*", "abc"));
        assert!(segment_matches("rollout-*.jsonl", "rollout-1.jsonl"));
        assert!(!segment_matches("rollout-*.jsonl", "x-1.jsonl"));
        assert!(segment_matches("*.jsonl", "a.jsonl"));
        assert!(!segment_matches("*.jsonl", "a.json"));
        assert!(segment_matches("agent-transcripts", "agent-transcripts"));
    }

    #[test]
    fn a_root_that_is_a_file_is_unreadable_and_a_missing_one_is_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let e = entry(SessionProvider::Codex);
        assert_eq!(
            check_data_root(e, tmp.path(), None),
            (RootState::Missing, None)
        );
        std::fs::create_dir_all(tmp.path().join(".codex")).unwrap();
        std::fs::write(tmp.path().join(".codex/sessions"), "not a folder").unwrap();
        assert_eq!(
            check_data_root(e, tmp.path(), None),
            (
                RootState::Unreadable,
                Some("~/.codex/sessions is not a folder.".into())
            )
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_version_probe_runs_only_the_binary_with_version() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("fakeharness");
        // Prints its arguments, so the test sees exactly what was passed.
        std::fs::write(&script, "#!/bin/sh\necho \"9.8.7 args:$*\"\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::ffi::OsString::from(tmp.path());
        assert_eq!(
            probe_version(
                &["missing".into(), "fakeharness".into()],
                Some(&path),
                Duration::from_secs(5)
            )
            .as_deref(),
            Some("9.8.7")
        );
        let slow = tmp.path().join("slowharness");
        std::fs::write(&slow, "#!/bin/sh\nsleep 5\necho 1.2.3\n").unwrap();
        std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            probe_version(
                &["slowharness".into()],
                Some(&path),
                Duration::from_millis(200)
            ),
            None
        );
        assert_eq!(find_on_path("../fakeharness", Some(&path)), None);
    }

    /// Every `dataRoot` and `recordFiles` writes back in the form it was
    /// written in (one string stays a string); the entries there are today
    /// all have one root.
    #[test]
    fn the_registry_keeps_the_form_of_its_data_roots() {
        let raw: serde_json::Value = serde_json::from_str(REGISTRY_JSON).unwrap();
        for (e, raw) in registry()
            .providers
            .iter()
            .zip(raw["providers"].as_array().unwrap())
        {
            assert_eq!(serde_json::to_value(&e.data_root).unwrap(), raw["dataRoot"]);
            assert_eq!(
                serde_json::to_value(&e.record_files).unwrap(),
                raw["recordFiles"]
            );
        }
    }

    #[test]
    fn features_are_the_adapters_capabilities() {
        for e in &registry().providers {
            let c = crate::session::adapters::capabilities(e.provider);
            assert!(c.activity || !c.review, "{}: no timeline", e.label);
            let mut expected = Vec::new();
            if c.activity {
                expected.push(Feature::Activity);
            }
            if c.review {
                expected.push(Feature::Review);
            }
            assert_eq!(e.features, expected, "{}", e.label);
        }
    }

    /// The UI puts the id in unquoted.
    #[test]
    fn resume_commands_start_the_harness_and_hold_the_id_once() {
        for e in &registry().providers {
            let Some(command) = &e.resume_command else {
                continue;
            };
            let words: Vec<_> = command.split(' ').collect();
            assert!(e.binaries.iter().any(|b| b == words[0]), "{command}");
            assert_eq!(words.iter().filter(|w| **w == "{id}").count(), 1);
            assert_eq!(command.matches("{id}").count(), 1, "{command}");
        }
    }

    /// A synthetic entry with two roots and two patterns: both forms read,
    /// the list writes back as a list, an empty list is an error.
    #[test]
    fn data_roots_and_record_files_may_be_lists() {
        let mut raw: serde_json::Value = serde_json::to_value(entry(SessionProvider::Pi)).unwrap();
        raw["dataRoot"] = serde_json::json!([".fake/a", ".fake/b"]);
        raw["recordFiles"] = serde_json::json!(["*.jsonl", "s/*.jsonl"]);
        let e: HarnessEntry = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(e.data_root.all(), [".fake/a", ".fake/b"]);
        assert_eq!(e.data_root.first(), ".fake/a");
        assert_eq!(
            serde_json::to_value(&e).unwrap()["dataRoot"],
            raw["dataRoot"]
        );
        raw["dataRoot"] = serde_json::json!([]);
        assert!(serde_json::from_value::<HarnessEntry>(raw).is_err());

        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        assert_eq!(check_data_root(&e, home, None), (RootState::Missing, None));
        assert_eq!(display_root(&e, home, None), "~/.fake/a, ~/.fake/b");
        assert_eq!(
            data_roots(&e, home, None),
            [home.join(".fake/a"), home.join(".fake/b")]
        );
        std::fs::create_dir_all(home.join(".fake/b/s")).unwrap();
        std::fs::write(home.join(".fake/b/s/one.jsonl"), "{}\n").unwrap();
        std::fs::write(home.join(".fake/b/two.jsonl"), "{}\n").unwrap();
        assert_eq!(check_data_root(&e, home, None), (RootState::Readable, None));
        let mut files = record_files_under(&e, &data_roots(&e, home, None), 10);
        files.sort();
        assert_eq!(
            files,
            [
                home.join(".fake/b/s/one.jsonl"),
                home.join(".fake/b/two.jsonl")
            ]
        );
        assert_eq!(record_roots(&e, home, None).len(), 2);
        // A root that is a file, not a folder, is unreadable, whichever.
        std::fs::create_dir_all(home.join(".fake")).unwrap();
        std::fs::write(home.join(".fake/a"), "").unwrap();
        assert_eq!(check_data_root(&e, home, None).0, RootState::Unreadable);
    }
}
