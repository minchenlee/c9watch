//! Wakes the app's poll when a harness writes a record.
//!
//! The app detects every 3.5 s, so a change showed up 1.75 s late on
//! average. A [`ChangeSignal`] watches the folders the harnesses write
//! (FSEvents on macOS, inotify on Linux) and ends the wait between two
//! polls early when one of them changes. The 3.5 s poll stays: a folder
//! that cannot be watched, an event the system drops and everything that
//! is not a file (a process that exits) are still seen by it.
//!
//! A poll is never started sooner than [`SHORTEST_WAIT`] after the last
//! one, so a harness that writes all the time costs at most two polls a
//! second.

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The least time between two polls that file events ask for.
pub const SHORTEST_WAIT: Duration = Duration::from_millis(500);

/// Set to anything to keep the fixed 3.5 s poll alone.
pub const DISABLE_ENV: &str = "C9WATCH_NO_FILE_EVENTS";

/// The most folders one root may hold on a system that watches each folder
/// on its own (inotify). A bigger root is left to the poll.
#[cfg(not(target_os = "macos"))]
const MAX_FOLDERS_PER_ROOT: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Root {
    path: PathBuf,
    recursive: bool,
}

#[derive(Default)]
struct Flag {
    changed: Mutex<bool>,
    wake: Condvar,
}

impl Flag {
    fn raise(&self) {
        *self.changed.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.wake.notify_all();
    }
}

/// Ends the wait between two polls when a watched folder changes.
pub struct ChangeSignal {
    flag: Arc<Flag>,
    watcher: Option<RecommendedWatcher>,
    /// Roots that were missing or could not be watched yet.
    pending: Vec<Root>,
    watched: usize,
}

impl ChangeSignal {
    /// A signal that never ends a wait early.
    pub fn disabled() -> Self {
        Self {
            flag: Arc::default(),
            watcher: None,
            pending: Vec::new(),
            watched: 0,
        }
    }

    /// The signal for the harness folders of the user's home, or a
    /// disabled one when [`DISABLE_ENV`] is set or there is no home.
    pub fn for_user_home() -> Self {
        if std::env::var_os(DISABLE_ENV).is_some() {
            return Self::disabled();
        }
        let Some(home) = dirs::home_dir() else {
            return Self::disabled();
        };
        let xdg_data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
        let claude_config = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
        Self::watching(roots_for(
            &home,
            xdg_data_home.as_deref(),
            claude_config.as_deref(),
            super::report::default_report_dir().as_deref(),
        ))
    }

    fn watching(roots: Vec<Root>) -> Self {
        let flag = Arc::new(Flag::default());
        let raised = Arc::clone(&flag);
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            // A read of a file is not a change; anything else is, and so
            // is an error (events were lost).
            let is_read = matches!(&event, Ok(event) if event.kind.is_access());
            if !is_read {
                raised.raise();
            }
        })
        .ok();
        let mut signal = Self {
            flag,
            watcher,
            pending: roots,
            watched: 0,
        };
        signal.watch_pending();
        signal
    }

    /// How many roots are watched now.
    pub fn watched_roots(&self) -> usize {
        self.watched
    }

    /// Tries the roots that are not watched yet (a harness installed or
    /// first run after the app started). What was written before a watch
    /// began is not reported, so this runs only where a poll follows.
    fn watch_pending(&mut self) {
        let Some(watcher) = self.watcher.as_mut() else {
            self.pending.clear();
            return;
        };
        let mut watched = 0;
        self.pending.retain(|root| {
            if !root.path.is_dir() {
                return true;
            }
            if !small_enough(root) {
                // Left to the poll for good.
                return false;
            }
            let mode = if root.recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            if watcher.watch(&root.path, mode).is_ok() {
                watched += 1;
                false
            } else {
                true
            }
        });
        self.watched += watched;
    }

    /// Waits for `longest`, or less when a watched folder changes: then
    /// until [`SHORTEST_WAIT`] has passed since the call. True when a
    /// change ended the wait.
    pub fn wait(&mut self, longest: Duration) -> bool {
        self.wait_between(SHORTEST_WAIT.min(longest), longest)
    }

    fn wait_between(&mut self, shortest: Duration, longest: Duration) -> bool {
        let start = Instant::now();
        let woke = {
            let mut changed = self.flag.changed.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if *changed {
                    break true;
                }
                let Some(left) = longest.checked_sub(start.elapsed()) else {
                    break false;
                };
                changed = self
                    .flag
                    .wake
                    .wait_timeout(changed, left)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        };
        if woke {
            if let Some(left) = shortest.checked_sub(start.elapsed()) {
                std::thread::sleep(left);
            }
        } else {
            self.watch_pending();
        }
        // The poll that follows reads everything written up to now.
        *self.flag.changed.lock().unwrap_or_else(|e| e.into_inner()) = false;
        woke
    }
}

/// Whether `root` can be watched without one watch per folder running
/// into the system's limit.
fn small_enough(root: &Root) -> bool {
    #[cfg(target_os = "macos")]
    {
        let _ = root;
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        if !root.recursive {
            return true;
        }
        let mut folders = 1usize;
        let mut stack = vec![root.path.clone()];
        while let Some(folder) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    folders += 1;
                    if folders > MAX_FOLDERS_PER_ROOT {
                        return false;
                    }
                    stack.push(entry.path());
                }
            }
        }
        true
    }
}

/// The folders whose changes can change what a poll finds: the data roots
/// of the harness registry, Claude Code's list of running sessions, and
/// the reports of the harness hooks.
fn roots_for(
    home: &Path,
    xdg_data_home: Option<&Path>,
    claude_config: Option<&Path>,
    report_dir: Option<&Path>,
) -> Vec<Root> {
    let mut roots: Vec<Root> = Vec::new();
    let mut add = |path: PathBuf, recursive: bool| {
        if !roots.iter().any(|root| root.path == path) {
            roots.push(Root { path, recursive });
        }
    };
    for entry in &crate::harness::registry().providers {
        for root in crate::harness::data_roots(entry, home, xdg_data_home) {
            if entry.record_files.is_some() {
                add(root, true);
            } else if let Some(parent) = root.parent() {
                // A database file: its folder also holds the write-ahead log.
                add(parent.to_path_buf(), false);
            }
        }
    }
    let claude = claude_config.map_or_else(|| home.join(".claude"), Path::to_path_buf);
    add(claude.join("sessions"), false);
    if let Some(report_dir) = report_dir {
        add(report_dir.to_path_buf(), false);
    }
    roots
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(20);
    const SHORT: Duration = Duration::from_millis(50);

    fn signal_for(paths: &[(&Path, bool)]) -> ChangeSignal {
        ChangeSignal::watching(
            paths
                .iter()
                .map(|(path, recursive)| Root {
                    path: path.to_path_buf(),
                    recursive: *recursive,
                })
                .collect(),
        )
    }

    /// Runs `write` on another thread shortly after the wait began.
    fn wait_while(signal: &mut ChangeSignal, write: impl FnOnce() + Send + 'static) -> bool {
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            write();
        });
        let woke = signal.wait_between(Duration::ZERO, LONG);
        writer.join().unwrap();
        woke
    }

    #[test]
    fn a_write_below_a_watched_folder_ends_the_wait() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let transcript = project.join("a.jsonl");
        std::fs::write(&transcript, "{}\n").unwrap();
        let mut signal = signal_for(&[(dir.path(), true)]);
        assert_eq!(signal.watched_roots(), 1);

        let started = Instant::now();
        let path = transcript.clone();
        assert!(wait_while(&mut signal, move || {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            file.write_all(b"{}\n").unwrap();
        }));
        assert!(started.elapsed() < LONG / 2);

        // A new file in a folder made after the watch began.
        let later = dir.path().join("later");
        assert!(wait_while(&mut signal, move || {
            std::fs::create_dir_all(&later).unwrap();
            std::fs::write(later.join("b.jsonl"), "{}\n").unwrap();
        }));
    }

    #[test]
    fn reading_a_file_does_not_end_the_wait() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("a.jsonl");
        std::fs::write(&transcript, "{}\n").unwrap();
        let mut signal = signal_for(&[(dir.path(), true)]);
        // Let the events of the write above pass.
        while signal.wait_between(Duration::ZERO, Duration::from_millis(300)) {}

        let path = transcript.clone();
        let woke = {
            let reader = std::thread::spawn(move || {
                let _ = std::fs::read(&path).unwrap();
                let _ = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
                let _ = std::fs::metadata(&path).unwrap();
            });
            let woke = signal.wait_between(Duration::ZERO, Duration::from_millis(400));
            reader.join().unwrap();
            woke
        };
        assert!(!woke);
    }

    #[test]
    fn a_change_never_starts_a_poll_before_the_shortest_wait() {
        let dir = tempfile::tempdir().unwrap();
        let mut signal = signal_for(&[(dir.path(), true)]);
        std::fs::write(dir.path().join("a.jsonl"), "{}\n").unwrap();
        // Give the event time to arrive, so the wait below starts raised.
        std::thread::sleep(Duration::from_millis(200));
        let started = Instant::now();
        assert!(signal.wait_between(Duration::from_millis(300), LONG));
        assert!(started.elapsed() >= Duration::from_millis(300));
    }

    #[test]
    fn a_folder_that_appears_later_is_watched_after_a_full_wait() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("sessions");
        let mut signal = signal_for(&[(&root, true)]);
        assert_eq!(signal.watched_roots(), 0);
        assert!(!signal.wait_between(Duration::ZERO, SHORT));

        std::fs::create_dir_all(&root).unwrap();
        // The full wait, which a poll follows, finds the folder.
        assert!(!signal.wait_between(Duration::ZERO, SHORT));
        assert_eq!(signal.watched_roots(), 1);

        let file = root.join("a.jsonl");
        assert!(wait_while(&mut signal, move || {
            std::fs::write(file, "{}\n").unwrap();
        }));
    }

    #[test]
    fn a_disabled_signal_waits_the_whole_time() {
        let mut signal = ChangeSignal::disabled();
        let started = Instant::now();
        assert!(!signal.wait_between(Duration::ZERO, SHORT));
        assert!(started.elapsed() >= SHORT);
    }

    #[test]
    fn the_roots_are_the_registry_data_roots_and_the_live_folders() {
        let home = Path::new("/home/u");
        let roots = roots_for(home, None, None, Some(Path::new("/data/reports")));
        let recursive = |path: &str| Root {
            path: PathBuf::from(path),
            recursive: true,
        };
        let flat = |path: &str| Root {
            path: PathBuf::from(path),
            recursive: false,
        };
        assert!(roots.contains(&recursive("/home/u/.claude/projects")));
        assert!(roots.contains(&recursive("/home/u/.codex/sessions")));
        assert!(roots.contains(&recursive("/home/u/.grok/agent-host/sessions")));
        // OpenCode's database is watched by its folder.
        assert!(roots.contains(&flat("/home/u/.local/share/opencode")));
        assert!(roots.contains(&flat("/home/u/.claude/sessions")));
        assert!(roots.contains(&flat("/data/reports")));

        let configured = roots_for(home, None, Some(Path::new("/cfg")), None);
        assert!(configured.contains(&flat("/cfg/sessions")));
        assert!(!configured.contains(&flat("/home/u/.claude/sessions")));
    }
}
