//! Makes the `claude` CLI reachable through `PATH` for every spawn c9watch makes.
//!
//! A macOS app started from Finder, the Dock or a login item inherits launchd's
//! minimal `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`), which contains none of the
//! places Claude Code installs to. Without this, the `claude agents --json`
//! probe fails and c9watch silently falls back to the legacy process scanner.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CLAUDE_EXE: &str = if cfg!(windows) {
    "claude.exe"
} else {
    "claude"
};

/// Adds the first usable well-known Claude Code install directory to `PATH`
/// when `claude` cannot already run through it.
///
/// Must run before any other thread starts, since it mutates the process
/// environment.
pub fn ensure_claude_on_path() {
    let Some(home) = dirs::home_dir() else {
        return;
    };
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut version = None;
    if let Some(updated) = augmented_path_with(&current, &candidate_dirs(&home), &mut version) {
        std::env::set_var("PATH", updated);
    }
    // An output that was not read says nothing about the version.
    if let Some(version) = version.filter(|v| !v.trim().is_empty()) {
        *CHECKED_VERSION.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((Instant::now(), version));
    }
}

/// How long the `claude --version` output of the PATH check stands in for
/// another run of the same command.
const CHECKED_VERSION_REUSE: Duration = Duration::from_secs(5);

/// What `claude --version` printed when [`ensure_claude_on_path`] checked
/// the `claude` that `PATH` now resolves to, and when.
static CHECKED_VERSION: std::sync::Mutex<Option<(Instant, String)>> = std::sync::Mutex::new(None);

/// The `claude --version` output of the PATH check, when it ran within
/// [`CHECKED_VERSION_REUSE`]. Given out once: the backend probe that
/// follows startup uses it, a later probe runs the command.
pub(crate) fn take_checked_version() -> Option<String> {
    let (checked_at, version) = CHECKED_VERSION
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()?;
    (checked_at.elapsed() < CHECKED_VERSION_REUSE).then_some(version)
}

/// Install locations in the order Claude Code's own installers use them:
/// native installer, legacy local install, Homebrew (Apple silicon, Intel).
pub(crate) fn candidate_dirs(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".local").join("bin"),
        home.join(".claude").join("local"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]
}

#[cfg(test)]
fn augmented_path(current: &OsStr, candidates: &[PathBuf]) -> Option<OsString> {
    augmented_path_with(current, candidates, &mut None)
}

/// The `PATH` to use when `claude` cannot run through `current`, or `None`
/// when it can or no candidate works. `version` gets the `--version`
/// output of the `claude` that the resulting `PATH` resolves to.
fn augmented_path_with(
    current: &OsStr,
    candidates: &[PathBuf],
    version: &mut Option<String>,
) -> Option<OsString> {
    let dirs: Vec<PathBuf> = std::env::split_paths(current).collect();
    let inherited_claude = dirs.iter().any(|d| d.join(CLAUDE_EXE).is_file());
    if inherited_claude {
        if let Some(output) = claude_version_output(Path::new(CLAUDE_EXE), current) {
            *version = Some(output);
            return None;
        }
    }
    for candidate in candidates {
        if !candidate.join(CLAUDE_EXE).is_file() {
            continue;
        }
        let mut updated = dirs.clone();
        if inherited_claude {
            // An executable but broken inherited shim would shadow an appended CLI.
            updated.insert(0, candidate.clone());
        } else {
            updated.push(candidate.clone());
        }
        let path = std::env::join_paths(updated).ok()?;
        if let Some(output) = claude_version_output(&candidate.join(CLAUDE_EXE), &path) {
            *version = Some(output);
            return Some(path);
        }
    }
    None
}

/// Runs `<exe> --version`: `None` unless it exits successfully within 2s,
/// otherwise what it printed (empty when that could not be read in time).
fn claude_version_output(exe: &Path, path: &OsStr) -> Option<String> {
    use std::io::Read;
    let mut child = Command::new(exe)
        .arg("--version")
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Read on a thread: a child that prints more than the pipe holds must
    // not block, and a process that keeps the pipe open after `claude`
    // exits must not hold up the answer. The version is in the first line.
    let (sender, received) = std::sync::mpsc::channel();
    if let Some(mut stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = (&mut stdout).take(4096).read_to_end(&mut text);
            let _ = sender.send(text);
            // Let the child finish writing whatever is left.
            let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        });
    }
    // A stale shim must not hang startup indefinitely.
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let text = received
                    .recv_timeout(Duration::from_millis(250))
                    .unwrap_or_default();
                return Some(String::from_utf8_lossy(&text).into_owned());
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::TempDir;

    struct Installations {
        _root: TempDir,
        inherited: PathBuf,
        candidates: Vec<PathBuf>,
    }

    impl Installations {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let inherited = root.path().join("inherited");
            let candidates = vec![
                root.path().join("home/.local/bin"),
                root.path().join("home/.claude/local"),
                root.path().join("opt/homebrew/bin"),
                root.path().join("usr/local/bin"),
            ];
            for dir in std::iter::once(&inherited).chain(&candidates) {
                fs::create_dir_all(dir).unwrap();
            }
            Self {
                _root: root,
                inherited,
                candidates,
            }
        }

        fn path(&self) -> OsString {
            std::env::join_paths([&self.inherited]).unwrap()
        }

        fn claude(dir: &Path, script: &str, mode: u32) {
            Self::script(dir, CLAUDE_EXE, script, mode);
            Self::prime(dir);
        }

        /// Writes `dir/name` without running it.
        fn script(dir: &Path, name: &str, body: &str, mode: u32) {
            let exe = dir.join(name);
            fs::write(&exe, body).unwrap();
            fs::set_permissions(exe, fs::Permissions::from_mode(mode)).unwrap();
        }

        /// Runs `dir/claude` once, with no deadline, before a test probes it.
        /// macOS checks each newly written executable on its first run, one
        /// at a time across the system: a probe measured ~0.3s alone and
        /// ~0.1s more per concurrent probe, so parallel tests pushed
        /// `claude_version_output` past its 2s deadline. Installed CLIs were checked
        /// long before c9watch starts, so the deadline itself stays.
        fn prime(dir: &Path) {
            let _ = Command::new(dir.join(CLAUDE_EXE))
                .arg("--version")
                .env("PATH", dir)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }

        fn working(dir: &Path) {
            Self::claude(dir, "#!/bin/sh\nprintf 'fixture-claude\\n'\n", 0o755);
        }

        fn assert_resolves_to(&self, dir: &Path) {
            let path = augmented_path(&self.path(), &self.candidates).unwrap();
            assert_eq!(
                std::env::split_paths(&path)
                    .filter(|p| p != &self.inherited)
                    .collect::<Vec<_>>(),
                vec![dir.to_path_buf()]
            );
            // Exercise the same bare-name lookup the later CLI probe uses.
            let output = Command::new(CLAUDE_EXE)
                .arg("--version")
                .env("PATH", path)
                .output()
                .unwrap();
            assert!(output.status.success());
            assert_eq!(output.stdout, b"fixture-claude\n");
        }
    }

    #[test]
    fn the_check_hands_over_the_version_of_the_claude_it_settled_on() {
        let installs = Installations::new();
        Installations::claude(
            &installs.inherited,
            "#!/bin/sh\nprintf '2.1.300 (Claude Code)\\n'\n",
            0o755,
        );
        let mut version = None;
        assert_eq!(
            augmented_path_with(&installs.path(), &installs.candidates, &mut version),
            None
        );
        assert_eq!(version.as_deref(), Some("2.1.300 (Claude Code)\n"));

        // A broken inherited shim: the version is the candidate's.
        let installs = Installations::new();
        Installations::claude(&installs.inherited, "#!/bin/sh\nexit 1\n", 0o755);
        Installations::claude(
            &installs.candidates[0],
            "#!/bin/sh\nprintf '2.1.301 (Claude Code)\\n'\n",
            0o755,
        );
        let mut version = None;
        assert!(
            augmented_path_with(&installs.path(), &installs.candidates, &mut version).is_some()
        );
        assert_eq!(version.as_deref(), Some("2.1.301 (Claude Code)\n"));
    }

    #[test]
    fn a_process_that_keeps_stdout_open_does_not_hold_up_the_check() {
        let installs = Installations::new();
        // The background `sleep` inherits stdout and outlives the script.
        Installations::claude(
            &installs.inherited,
            "#!/bin/sh\nsleep 30 &\nprintf '2.1.300 (Claude Code)\\n'\n",
            0o755,
        );
        let started = Instant::now();
        let output = claude_version_output(Path::new(CLAUDE_EXE), &installs.path());
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(
            output.is_some(),
            "the check passes: claude exited successfully"
        );
    }

    #[test]
    fn leaves_path_alone_when_claude_is_reachable() {
        let installs = Installations::new();
        Installations::working(&installs.inherited);
        Installations::working(&installs.candidates[0]);
        assert_eq!(augmented_path(&installs.path(), &installs.candidates), None);
    }

    #[test]
    fn appends_native_install_dir_to_launchd_path() {
        let installs = Installations::new();
        Installations::working(&installs.candidates[0]);
        Installations::working(&installs.candidates[2]);
        installs.assert_resolves_to(&installs.candidates[0]);
    }

    #[test]
    fn falls_back_to_homebrew_when_no_home_install() {
        let installs = Installations::new();
        Installations::working(&installs.candidates[2]);
        installs.assert_resolves_to(&installs.candidates[2]);
    }

    #[test]
    fn no_change_when_claude_is_not_installed_anywhere() {
        let installs = Installations::new();
        assert_eq!(augmented_path(&installs.path(), &installs.candidates), None);
    }

    #[test]
    fn skips_non_executable_candidate() {
        let installs = Installations::new();
        Installations::claude(&installs.candidates[0], "#!/bin/sh\nexit 0\n", 0o644);
        Installations::working(&installs.candidates[2]);
        installs.assert_resolves_to(&installs.candidates[2]);
    }

    #[test]
    fn skips_candidate_with_missing_interpreter() {
        let installs = Installations::new();
        // This PATH contains only fixture directories, so no installed Node can help.
        Installations::claude(&installs.candidates[0], "#!/usr/bin/env node\n", 0o755);
        Installations::working(&installs.candidates[2]);
        installs.assert_resolves_to(&installs.candidates[2]);
    }

    #[test]
    fn skips_unusable_inherited_shim_without_leaving_it_to_shadow_fallback() {
        let installs = Installations::new();
        Installations::claude(&installs.inherited, "#!/usr/bin/env node\n", 0o755);
        Installations::working(&installs.candidates[2]);
        installs.assert_resolves_to(&installs.candidates[2]);
    }

    #[test]
    fn skips_non_executable_inherited_file() {
        let installs = Installations::new();
        Installations::claude(&installs.inherited, "#!/bin/sh\nexit 0\n", 0o644);
        Installations::working(&installs.candidates[2]);
        installs.assert_resolves_to(&installs.candidates[2]);
    }

    #[test]
    fn probes_with_candidate_directory_on_path() {
        let installs = Installations::new();
        Installations::script(
            &installs.candidates[0],
            "node",
            "#!/bin/sh\nprintf 'fixture-claude\\n'\n",
            0o755,
        );
        // Priming `claude` also runs `node` through `env`.
        Installations::claude(&installs.candidates[0], "#!/usr/bin/env node\n", 0o755);
        installs.assert_resolves_to(&installs.candidates[0]);
    }

    #[test]
    fn skips_candidate_that_hangs_during_version_probe() {
        let installs = Installations::new();
        // Not primed: priming would never return.
        Installations::script(
            &installs.candidates[0],
            CLAUDE_EXE,
            "#!/bin/sh\nwhile :; do :; done\n",
            0o755,
        );
        Installations::working(&installs.candidates[2]);
        installs.assert_resolves_to(&installs.candidates[2]);
    }
}
