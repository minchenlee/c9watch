//! `c9watch doctor`: per provider, the version on this machine, the last
//! verified version, and whether c9watch can read and understand the
//! records. Local only: no network (an OpenCode server the user configured
//! is asked for its health, as `list` does), and nothing is written.

use super::{
    check_data_root, data_root, data_roots, display_root, find_on_path, probe_version,
    record_files_under, registry, version_is_verified, HarnessEntry, RootState, Support,
    VerifiedLine,
};
use crate::session::record_health::{self, RecordHealth};
use crate::session::SessionProvider;
use serde::Serialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Newest record files read per provider.
pub const RECORD_FILES_PER_PROVIDER: usize = 20;
/// Bytes read from the end of each record file.
pub const RECORD_TAIL_BYTES: u64 = 1024 * 1024;
/// Bytes read from the start of a record file for the harness version.
const RECORD_HEAD_BYTES: u64 = 64 * 1024;
/// Time `<binary> --version` may take.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum HarnessState {
    /// The installed version is on the verified line.
    Verified,
    /// Installed, but the version is not verified or not known.
    Unverified,
    /// The data exists but c9watch cannot read it: case (c).
    Unreadable,
    /// No binary, no data.
    NotInstalled,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum VersionSource {
    /// `<binary> --version`.
    Binary,
    /// The OpenCode server's health reply.
    Server,
    /// The newest record file.
    Record,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderHealth {
    pub provider: SessionProvider,
    pub label: String,
    pub support: Support,
    /// Whether the Monitor hint may name this harness (registry
    /// `monitorHint`). Settings and `doctor` show every harness.
    pub monitor_hint: bool,
    pub state: HarnessState,
    pub installed_version: Option<String>,
    pub installed_version_source: Option<VersionSource>,
    pub verified_version: String,
    pub verified_line: VerifiedLine,
    pub data_root: String,
    pub data_root_state: RootState,
    pub files_scanned: u32,
    pub records_scanned: u64,
    /// (a): records of types c9watch does not know, by type.
    pub unknown_record_types: BTreeMap<String, u64>,
    pub unreadable_records: u64,
    /// (b): record files whose last status record c9watch cannot read.
    pub uncertain_sessions: u64,
    pub reasons: Vec<Reason>,
}

/// The `doctor` report. The CLI prints it with `schema` in front
/// (`cli::contract::versioned`, contract v1); the app gets it as is.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub providers: Vec<ProviderHealth>,
}

/// Everything `doctor` reads from the process, so tests can set it.
pub struct DoctorEnv {
    pub home: PathBuf,
    pub xdg_data_home: Option<PathBuf>,
    pub path_var: Option<OsString>,
    /// Folders searched after `path_var` (the app's install folders; empty
    /// for the CLI, which has the shell's `PATH`).
    pub install_dirs: Vec<PathBuf>,
    pub probe_timeout: Duration,
    /// The configured OpenCode server: `None` when none is configured,
    /// else its version or why it could not be read.
    pub opencode_server: Option<Result<String, String>>,
    /// `COPILOT_HOME`, which c9watch does not follow (M9).
    pub copilot_home: Option<OsString>,
    /// An `opencode` process may be running: only then is its database
    /// opened (as for every other reader).
    pub opencode_running: bool,
}

impl DoctorEnv {
    /// The real environment. Asks a configured OpenCode server for its
    /// health once.
    pub fn from_process() -> Result<Self, String> {
        Ok(Self {
            home: dirs::home_dir().ok_or("Failed to get home directory")?,
            xdg_data_home: std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
            path_var: std::env::var_os("PATH"),
            install_dirs: Vec::new(),
            probe_timeout: PROBE_TIMEOUT,
            opencode_server: crate::session::opencode::server_check(),
            copilot_home: std::env::var_os("COPILOT_HOME"),
            opencode_running: crate::session::opencode_db::may_be_running_now(),
        })
    }
}

/// The doctor report for this machine.
pub fn doctor() -> Result<DoctorReport, String> {
    Ok(report(&DoctorEnv::from_process()?))
}

/// How long the app keeps a report before a plain read runs the checks
/// again. Settings › About and "Check now" always run them.
pub const APP_REPORT_MAX_AGE: Duration = Duration::from_secs(6 * 60 * 60);

/// The app's last report. One check runs at a time; a read while one runs
/// waits for it and gets its result.
pub struct DoctorCache<R: Clone = DoctorReport> {
    last: std::sync::Mutex<Option<(std::time::Instant, R)>>,
    running: std::sync::Mutex<()>,
}

impl<R: Clone> Default for DoctorCache<R> {
    fn default() -> Self {
        Self {
            last: std::sync::Mutex::new(None),
            running: std::sync::Mutex::new(()),
        }
    }
}

impl<R: Clone> DoctorCache<R> {
    /// The cached report when it is younger than `max_age` and `force` is
    /// off; else the result of `make`, which is then cached.
    pub fn get(
        &self,
        force: bool,
        max_age: Duration,
        make: impl FnOnce() -> Result<R, String>,
    ) -> Result<R, String> {
        let started = std::time::Instant::now();
        let _running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        {
            let last = self.last.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((at, report)) = last.as_ref() {
                // A check that finished while this read waited is fresh.
                if *at >= started || (!force && at.elapsed() < max_age) {
                    return Ok(report.clone());
                }
            }
        }
        let report = make()?;
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((std::time::Instant::now(), report.clone()));
        Ok(report)
    }
}

/// The doctor report for the app: also looks in the harnesses' install
/// folders, which a Finder-launched app's `PATH` lacks.
pub fn doctor_for_app() -> Result<DoctorReport, String> {
    let mut env = DoctorEnv::from_process()?;
    env.install_dirs = super::app_install_dirs(&env.home);
    Ok(report(&env))
}

pub fn report(env: &DoctorEnv) -> DoctorReport {
    DoctorReport {
        providers: registry()
            .providers
            .iter()
            .map(|entry| provider_health(entry, env))
            .collect(),
    }
}

fn provider_health(entry: &HarnessEntry, env: &DoctorEnv) -> ProviderHealth {
    let xdg = env.xdg_data_home.as_deref();
    let root = data_root(entry, &env.home, xdg);
    let shown_root = display_root(entry, &env.home, xdg);
    let (root_state, root_reason) = check_data_root(entry, &env.home, xdg);
    let mut reasons = Vec::new();
    let mut unreadable = false;
    if let Some(message) = root_reason {
        unreadable = true;
        reasons.push(Reason {
            code: "dataRootUnreadable",
            message,
        });
    }

    let mut health = RecordHealth::default();
    let mut files_scanned = 0u32;
    let mut uncertain_sessions = 0u64;
    let mut record_version = None;
    if root_state == RootState::Readable {
        let roots = data_roots(entry, &env.home, xdg);
        for file in record_files_under(entry, &roots, RECORD_FILES_PER_PROVIDER) {
            let Some((file_health, version)) = scan_record_file(entry, &file) else {
                continue;
            };
            files_scanned += 1;
            health.add_counts(&file_health);
            if file_health.uncertain.is_some() {
                uncertain_sessions += 1;
            }
            if record_version.is_none() {
                record_version = version;
            }
        }
    }

    let path = super::path_with(env.path_var.as_deref(), &env.install_dirs);
    let binary_found = entry
        .binaries
        .iter()
        .any(|b| find_on_path(b, path.as_deref()).is_some());
    let mut installed: Option<(String, VersionSource)> = None;
    if entry.version_probe && binary_found {
        installed = probe_version(&entry.binaries, path.as_deref(), env.probe_timeout)
            .map(|v| (v, VersionSource::Binary));
    }

    let mut not_verified: Option<String> = None;
    if let Some(adapter) = crate::session::adapters::registry().find(entry.provider) {
        adapter.doctor_checks(&mut DoctorChecks {
            env,
            root: &root,
            shown_root: &shown_root,
            root_state: root_state.clone(),
            binary_found,
            unreadable: &mut unreadable,
            reasons: &mut reasons,
            installed: &mut installed,
            not_verified: &mut not_verified,
        });
    }
    if installed.is_none() {
        installed = record_version.map(|v| (v, VersionSource::Record));
    }

    let present = root_state != RootState::Missing || binary_found || installed.is_some();
    let verified = not_verified.is_none()
        && installed.as_ref().is_some_and(|(v, _)| {
            version_is_verified(v, &entry.verified_version, entry.verified_line)
        });
    let state = if unreadable {
        HarnessState::Unreadable
    } else if !present {
        HarnessState::NotInstalled
    } else if verified {
        HarnessState::Verified
    } else {
        HarnessState::Unverified
    };
    if state == HarnessState::Unverified {
        reasons.push(Reason {
            code: "notVerified",
            message: not_verified.unwrap_or_else(|| {
                not_verified_message(entry, installed.as_ref().map(|(v, _)| v.as_str()))
            }),
        });
    }
    if !health.unknown_types.is_empty() {
        let n: u64 = health.unknown_types.values().sum();
        reasons.push(Reason {
            code: "unknownRecordTypes",
            message: format!(
                "{n} {} of a type c9watch does not know. Status is shown as usual.",
                plural(n, "record", "records")
            ),
        });
    }
    if health.unreadable_records > 0 {
        let n = health.unreadable_records;
        reasons.push(Reason {
            code: "unreadableRecords",
            message: format!("{n} {} could not be read.", plural(n, "record", "records")),
        });
    }
    if uncertain_sessions > 0 {
        reasons.push(Reason {
            code: "uncertainSessions",
            message: format!(
                "{uncertain_sessions} {} c9watch cannot tell.",
                plural(
                    uncertain_sessions,
                    "session has a status",
                    "sessions have a status"
                )
            ),
        });
    }

    ProviderHealth {
        provider: entry.provider,
        label: entry.label.clone(),
        support: entry.support,
        monitor_hint: entry.monitor_hint,
        state,
        installed_version_source: installed.as_ref().map(|(_, s)| *s),
        installed_version: installed.map(|(v, _)| v),
        verified_version: entry.verified_version.clone(),
        verified_line: entry.verified_line,
        data_root: shown_root,
        data_root_state: root_state,
        files_scanned,
        records_scanned: health.records,
        unknown_record_types: health.unknown_types,
        unreadable_records: health.unreadable_records,
        uncertain_sessions,
        reasons,
    }
}

/// What one harness's own doctor checks see and may change
/// (`ProviderAdapter::doctor_checks`).
pub struct DoctorChecks<'a> {
    pub env: &'a DoctorEnv,
    /// The data root, and as shown to the user.
    pub root: &'a Path,
    pub shown_root: &'a str,
    pub root_state: RootState,
    /// One of the harness's binaries is on the search path.
    pub binary_found: bool,
    /// Set to make the harness unreadable (case (c)).
    pub unreadable: &'a mut bool,
    pub reasons: &'a mut Vec<Reason>,
    /// The installed version and where it was read, if known yet.
    pub installed: &'a mut Option<(String, VersionSource)>,
    /// Set when the installed version is not compared with the verified
    /// one, with the reason shown instead (an OpenCode server, M8).
    pub not_verified: &'a mut Option<String>,
}

fn plural<'a>(n: u64, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 {
        one
    } else {
        many
    }
}

pub(crate) fn no_server_reason() -> Reason {
    Reason {
        code: "openCodeNoServer",
        message: "c9watch reads OpenCode through its server, and none is configured.".into(),
    }
}

pub(crate) fn opencode_server_reason(error: &str) -> Reason {
    if error == crate::session::opencode::MALFORMED_RESPONSE {
        Reason {
            code: "openCodeServerUnreadable",
            message: "The OpenCode server answered in a form c9watch cannot read. With no server set, c9watch reads OpenCode 2 from its database.".into(),
        }
    } else {
        Reason {
            code: "openCodeServerFailed",
            message: format!("The OpenCode server could not be read: {error}."),
        }
    }
}

/// The sentence for an unverified provider.
pub fn not_verified_message(entry: &HarnessEntry, installed: Option<&str>) -> String {
    if entry.verified_version.is_empty() {
        return format!("No version of {} is verified yet.", entry.label);
    }
    let range = verified_range(entry);
    match installed {
        Some(v) => format!(
            "{} {v} is installed; c9watch is verified with {range}.",
            entry.label
        ),
        None => {
            format!("The installed version could not be found; c9watch is verified with {range}.")
        }
    }
}

/// `2.1.x`, `2.x`, or the exact version.
pub fn verified_range(entry: &HarnessEntry) -> String {
    let parts: Vec<&str> = entry
        .verified_version
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .split('.')
        .collect();
    match entry.verified_line {
        VerifiedLine::Exact => entry.verified_version.clone(),
        VerifiedLine::Minor if parts.len() >= 2 => format!("{}.{}.x", parts[0], parts[1]),
        VerifiedLine::Major if !parts.is_empty() => format!("{}.x", parts[0]),
        _ => entry.verified_version.clone(),
    }
}

/// Record health of one file (the last [`RECORD_TAIL_BYTES`]) and the
/// harness version written in it, if the registry names where.
fn scan_record_file(entry: &HarnessEntry, path: &Path) -> Option<(RecordHealth, Option<String>)> {
    let open = || {
        let file = std::fs::File::open(path).ok()?;
        file.metadata().ok()?.is_file().then_some(file)
    };
    let health = record_health::scan_tail(entry.provider, open()?, RECORD_TAIL_BYTES).ok()?;
    let version = entry.record_version.as_deref().and_then(|field| {
        let pointer = format!("/{}", field.replace('.', "/"));
        let read = |lines: Vec<String>| {
            lines.iter().rev().find_map(|line| {
                let value: serde_json::Value = serde_json::from_str(line).ok()?;
                value
                    .pointer(&pointer)
                    .and_then(|v| v.as_str())
                    .and_then(super::parse_version)
            })
        };
        // The tail first (the newest version), then the head (Codex
        // writes it once, in the first line).
        read(record_health::tail_lines(open()?, RECORD_TAIL_BYTES).ok()?)
            .or_else(|| read(head_lines(open()?).ok()?))
    });
    Some((health, version))
}

fn head_lines(file: std::fs::File) -> std::io::Result<Vec<String>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(RECORD_HEAD_BYTES).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let complete = match text.rfind('\n') {
        Some(i) => &text[..i],
        None => return Ok(Vec::new()),
    };
    Ok(complete.split('\n').map(str::to_string).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus")
    }

    /// A home with every file-based corpus sample, and an OpenCode 2
    /// database built from the OpenCode sample.
    pub(crate) fn corpus_home(tmp: &Path) -> PathBuf {
        let home = tmp.join("home");
        for dir in ["claude-code", "codex", "cursor", "pi"] {
            crate::session::corpus_support::copy_tree(&corpus().join(dir).join("home"), &home);
        }
        let db = home.join(".local/share/opencode/opencode.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let sql = std::fs::read_to_string(corpus().join("opencode/opencode.sql")).unwrap();
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch(&sql)
            .unwrap();
        home
    }

    fn env(home: PathBuf) -> DoctorEnv {
        DoctorEnv {
            home,
            xdg_data_home: None,
            path_var: None,
            install_dirs: Vec::new(),
            probe_timeout: Duration::from_secs(5),
            opencode_server: None,
            copilot_home: None,
            opencode_running: true,
        }
    }

    #[test]
    fn the_app_cache_runs_the_checks_only_when_asked_or_old() {
        let cache = DoctorCache::<u32>::default();
        let runs = std::cell::Cell::new(0);
        let make = || {
            runs.set(runs.get() + 1);
            Ok(runs.get())
        };
        let hour = Duration::from_secs(3600);
        assert_eq!(cache.get(false, hour, make), Ok(1));
        assert_eq!(cache.get(false, hour, make), Ok(1));
        assert_eq!(cache.get(true, hour, make), Ok(2));
        assert_eq!(cache.get(false, Duration::ZERO, make), Ok(3));
        assert_eq!(cache.get(false, hour, || Err("x".into())), Ok(3));
        assert_eq!(cache.get(true, hour, || Err("x".into())), Err("x".into()));
        assert_eq!(cache.get(false, hour, make), Ok(3));
        assert_eq!(runs.get(), 3);
    }

    #[test]
    fn the_app_looks_in_install_dirs_after_path() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("install");
        std::fs::create_dir_all(&bin).unwrap();
        let pi = bin.join("pi");
        std::fs::write(&pi, "#!/bin/sh\necho 1.3.4\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&pi, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut e = env(tmp.path().join("home"));
        let without = super::report(&e);
        assert_eq!(
            by_provider(&without, SessionProvider::Pi).state,
            HarnessState::NotInstalled
        );
        e.install_dirs = vec![bin];
        let with = super::report(&e);
        let pi = by_provider(&with, SessionProvider::Pi);
        assert_eq!(pi.installed_version.as_deref(), Some("1.3.4"));
        assert_eq!(pi.state, HarnessState::Verified);
    }

    fn by_provider(report: &DoctorReport, p: SessionProvider) -> &ProviderHealth {
        report.providers.iter().find(|h| h.provider == p).unwrap()
    }

    /// `Reported` is not a harness: no registry entry, so neither `doctor`
    /// nor the unreadable-source check (and with them the Monitor hint)
    /// ever names it.
    #[test]
    fn reported_sessions_are_not_a_harness() {
        let tmp = tempfile::tempdir().unwrap();
        let home = corpus_home(tmp.path());
        assert!(crate::harness::registry()
            .providers
            .iter()
            .all(|e| e.provider != SessionProvider::Reported));
        let report = super::report(&env(home.clone()));
        assert!(report
            .providers
            .iter()
            .all(|h| h.provider != SessionProvider::Reported));
        let unreadable = crate::harness::unreadable_sources(
            crate::session::ProviderFilter::ALL,
            Some(&home),
            Vec::new(),
        );
        assert!(unreadable
            .iter()
            .all(|u| u.provider != SessionProvider::Reported));
    }

    #[test]
    fn the_corpus_reads_with_record_versions_only() {
        let tmp = tempfile::tempdir().unwrap();
        let report = super::report(&env(corpus_home(tmp.path())));
        assert_eq!(report.providers.len(), registry().providers.len());
        let claude = by_provider(&report, SessionProvider::ClaudeCode);
        assert_eq!(claude.state, HarnessState::Verified);
        assert_eq!(claude.installed_version.as_deref(), Some("2.1.329"));
        assert_eq!(claude.installed_version_source, Some(VersionSource::Record));
        assert_eq!(claude.records_scanned, 188);
        let codex = by_provider(&report, SessionProvider::Codex);
        assert_eq!(codex.state, HarnessState::Verified);
        assert_eq!(codex.installed_version.as_deref(), Some("0.171.0"));
        for p in [SessionProvider::Cursor, SessionProvider::Pi] {
            let h = by_provider(&report, p);
            assert_eq!(h.state, HarnessState::Unverified, "{p:?}");
            assert_eq!(h.installed_version, None);
        }
        // M8: the OpenCode 2 database is read; its newest session names the
        // version that wrote it.
        let opencode = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(opencode.state, HarnessState::Verified);
        assert_eq!(opencode.installed_version.as_deref(), Some("2.0.15"));
        assert_eq!(
            opencode.installed_version_source,
            Some(VersionSource::Record)
        );
        assert!(opencode.reasons.is_empty(), "{:?}", opencode.reasons);
        for h in &report.providers {
            assert!(h.unknown_record_types.is_empty(), "{:?}", h.provider);
            assert_eq!(h.uncertain_sessions, 0);
        }
    }

    #[test]
    fn an_empty_home_is_not_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let report = super::report(&env(tmp.path().to_path_buf()));
        for h in &report.providers {
            assert_eq!(h.state, HarnessState::NotInstalled, "{:?}", h.provider);
            assert!(h.reasons.is_empty());
        }
    }

    #[test]
    fn an_opencode_server_error_is_unreadable() {
        let tmp = tempfile::tempdir().unwrap();
        let mut e = env(tmp.path().to_path_buf());
        e.opencode_server = Some(Err(crate::session::opencode::MALFORMED_RESPONSE.into()));
        let report = super::report(&e);
        let h = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(h.state, HarnessState::Unreadable);
        assert_eq!(h.reasons[0].code, "openCodeServerUnreadable");
        e.opencode_server = Some(Ok("1.18.32".into()));
        let report = super::report(&e);
        let h = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(h.state, HarnessState::Unverified);
        assert_eq!(h.installed_version_source, Some(VersionSource::Server));
        // M8 review, finding 8: the verified version applies to the
        // database; a server is never compared with it, even on its line.
        let server_reason = "c9watch is verified with OpenCode 2.0.x read from its database; \
                             the OpenCode server you set is not verified.";
        assert_eq!(h.reasons[0].code, "notVerified");
        assert_eq!(h.reasons[0].message, server_reason);
        e.opencode_server = Some(Ok("2.0.15".into()));
        let report = super::report(&e);
        let h = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(h.state, HarnessState::Unverified);
        assert_eq!(h.reasons[0].message, server_reason);
    }

    /// M8 review, finding 1: with OpenCode not running, its WAL database
    /// (side files gone) is not opened by `doctor`; it says so, and the
    /// folder is left as it was.
    #[test]
    fn doctor_does_not_open_a_closed_wal_database() {
        let tmp = tempfile::tempdir().unwrap();
        let home = corpus_home(tmp.path());
        let db = home.join(".local/share/opencode/opencode.db");
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch("PRAGMA journal_mode = WAL;")
            .unwrap();
        let listing = || {
            let mut n: Vec<_> = std::fs::read_dir(db.parent().unwrap())
                .unwrap()
                .map(|e| {
                    let e = e.unwrap();
                    let meta = e.metadata().unwrap();
                    (e.file_name(), meta.len(), meta.modified().unwrap())
                })
                .collect();
            n.sort();
            n
        };
        let before = listing();
        let report = super::report(&env(home.clone()));
        let h = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(listing(), before);
        assert_eq!(h.state, HarnessState::Unverified);
        assert_eq!(h.installed_version, None);
        assert_eq!(
            h.reasons.iter().map(|r| r.code).collect::<Vec<_>>(),
            ["openCodeDatabaseNotChecked", "notVerified"]
        );
        assert_eq!(
            h.reasons[0].message,
            "c9watch reads ~/.local/share/opencode/opencode.db only while OpenCode is running."
        );
    }

    /// Mac acceptance (2026-12-05): with OpenCode closed but its side files
    /// left behind, opening the database read-only still rewrote the `-shm`
    /// index (SQLite's first connection rebuilds it). `doctor` now opens
    /// the database only while OpenCode may be running, as `list` does.
    #[test]
    fn doctor_leaves_leftover_side_files_alone_while_opencode_is_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let home = corpus_home(tmp.path());
        let db = home.join(".local/share/opencode/opencode.db");
        let side = |suffix: &str| {
            let mut name = db.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        };
        {
            // A writer that has the database open in WAL mode: its side
            // files exist. Copy them as a closed OpenCode would leave them.
            let writer = rusqlite::Connection::open(&db).unwrap();
            writer
                .execute_batch("PRAGMA journal_mode = WAL; PRAGMA wal_autocheckpoint = 0;")
                .unwrap();
            writer
                .execute_batch("UPDATE session_v2 SET title = title;")
                .unwrap();
            let kept = tmp.path().join("kept");
            std::fs::create_dir_all(&kept).unwrap();
            for suffix in ["", "-wal", "-shm"] {
                std::fs::copy(side(suffix), kept.join(format!("db{suffix}"))).unwrap();
            }
            drop(writer);
            for suffix in ["", "-wal", "-shm"] {
                std::fs::copy(kept.join(format!("db{suffix}")), side(suffix)).unwrap();
            }
        }
        assert!(side("-wal").is_file() && side("-shm").is_file());
        let listing = || {
            let mut n: Vec<_> = std::fs::read_dir(db.parent().unwrap())
                .unwrap()
                .map(|e| {
                    let e = e.unwrap();
                    let meta = e.metadata().unwrap();
                    (e.file_name(), meta.len(), meta.modified().unwrap())
                })
                .collect();
            n.sort();
            n
        };
        let shm = || std::fs::read(side("-shm")).unwrap();
        let (before, shm_before) = (listing(), shm());
        std::thread::sleep(Duration::from_millis(20));
        let mut e = env(home.clone());
        e.opencode_running = false;
        let report = super::report(&e);
        let h = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(listing(), before);
        assert_eq!(shm(), shm_before);
        assert_eq!(
            h.reasons.iter().map(|r| r.code).collect::<Vec<_>>(),
            ["openCodeDatabaseNotChecked", "notVerified"]
        );

        // The same files with OpenCode running are read (2.0.15).
        let report = super::report(&env(home));
        let h = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(h.installed_version.as_deref(), Some("2.0.15"));
    }

    /// Mac acceptance (2026-12-05): the first `opencode` on the search path
    /// (Homebrew's 1.18.32) is not the one that writes the database
    /// (~/.opencode/bin's 2.0.15). The database's version is the one
    /// checked, and doctor says the two differ.
    #[test]
    fn the_database_version_wins_over_another_opencode_on_the_path() {
        let tmp = tempfile::tempdir().unwrap();
        let home = corpus_home(tmp.path());
        let bin = tmp.path().join("brew");
        std::fs::create_dir_all(&bin).unwrap();
        let opencode = bin.join("opencode");
        std::fs::write(&opencode, "#!/bin/sh\necho 1.18.32\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&opencode, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut e = env(home);
        e.path_var = Some(bin.clone().into_os_string());
        let report = super::report(&e);
        let h = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(h.installed_version.as_deref(), Some("2.0.15"));
        assert_eq!(h.installed_version_source, Some(VersionSource::Record));
        assert_eq!(h.state, HarnessState::Verified);
        assert_eq!(
            h.reasons.iter().map(|r| r.code).collect::<Vec<_>>(),
            ["openCodeBinaryDiffers"]
        );
        assert_eq!(
            h.reasons[0].message,
            "The opencode found first on the search path is 1.18.32; the database was last written by OpenCode 2.0.15, which is the version checked."
        );

        // A binary of the same version: nothing to say.
        std::fs::write(&opencode, "#!/bin/sh\necho 2.0.15\n").unwrap();
        let report = super::report(&e);
        let h = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(h.installed_version.as_deref(), Some("2.0.15"));
        assert!(h.reasons.is_empty(), "{:?}", h.reasons);
    }

    /// M8: an OpenCode database c9watch cannot read (an unknown layout, or
    /// locked by a writer) is unreadable, with the reason; an OpenCode 1
    /// database still needs a server.
    #[test]
    fn an_opencode_database_that_cannot_be_read_is_unreadable() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_path_buf();
        let db = home.join(".local/share/opencode/opencode.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE session_v2 (id TEXT); CREATE TABLE session_message (id TEXT);",
        )
        .unwrap();
        let report = super::report(&env(home.clone()));
        let h = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(h.state, HarnessState::Unreadable);
        assert_eq!(h.reasons[0].code, "openCodeDatabaseUnknown");
        assert_eq!(
            h.reasons[0].message,
            "~/.local/share/opencode/opencode.db has an OpenCode database layout c9watch does not know."
        );

        conn.execute_batch(
            "DROP TABLE session_v2; DROP TABLE session_message; CREATE TABLE session (id TEXT);",
        )
        .unwrap();
        let report = super::report(&env(home.clone()));
        let h = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(h.reasons[0].code, "openCodeNoServer");

        let sql = std::fs::read_to_string(corpus().join("opencode/opencode.sql")).unwrap();
        conn.execute_batch(&sql).unwrap();
        conn.execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;")
            .unwrap();
        let report = super::report(&env(home));
        let h = by_provider(&report, SessionProvider::Opencode);
        assert_eq!(h.state, HarnessState::Unreadable);
        assert_eq!(h.reasons[0].code, "openCodeDatabaseLocked");
    }

    #[test]
    fn verified_ranges_read_well() {
        use crate::harness::entry;
        assert_eq!(verified_range(entry(SessionProvider::ClaudeCode)), "2.1.x");
        assert_eq!(
            not_verified_message(entry(SessionProvider::Codex), Some("0.172.0")),
            "Codex 0.172.0 is installed; c9watch is verified with 0.171.x."
        );
        assert_eq!(
            not_verified_message(entry(SessionProvider::Cursor), Some("2026.10.14-0f9edde")),
            "No version of Cursor is verified yet."
        );
    }
}
