//! `list`, `status` and `tree` answered by the running app.
//!
//! A command of its own starts cold: it runs `claude agents --json`, reads
//! the process table and opens every live transcript, about 200 ms with 30
//! sessions. The app has all of that warm, and a detection there takes a
//! few milliseconds. While the app runs it listens on a Unix socket in its
//! data folder; these three commands send it their arguments and print what
//! it answers.
//!
//! The app does not hand over a stored list. It runs a detection for the
//! request, with its own detector (the one behind its window), and renders
//! the output with the functions the command itself uses. So the answer is
//! as fresh as the command's own, and agrees with what the app shows.
//!
//! The command falls back to its own detection when no app listens, when
//! the app is another c9watch version, when it declines (`--provider`), or
//! when it does not answer in time. `C9WATCH_NO_APP=1` skips the app.
//!
//! The socket is `live.sock`, readable and writable by the user only. A
//! request can only ask for these three read-only outputs.

use super::{Cli, Commands};
use crate::session::enrichment::Session;
use crate::session::DetectionDiagnostics;
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// File name of the socket, in the app's data folder.
pub const SOCKET_NAME: &str = "live.sock";

/// Environment variable that makes a command do its own detection.
pub const NO_APP_ENV: &str = "C9WATCH_NO_APP";

/// Version of the request and answer lines.
const PROTOCOL: u32 = 1;

/// A request line is this long at most.
const MAX_REQUEST_BYTES: u64 = 64 * 1024;

/// An answer is this long at most.
const MAX_ANSWER_BYTES: u64 = 64 * 1024 * 1024;

/// How long a command waits for the app before it detects on its own.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);

/// How long the app waits for a request line.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(1);

/// Requests answered at once; one more is declined.
const MAX_CONNECTIONS: usize = 8;

/// One live detection: the sessions and the diagnostics of it.
pub type Detection = Result<(Vec<Session>, DetectionDiagnostics), String>;

#[derive(Debug, Serialize, Deserialize)]
struct Request {
    protocol: u32,
    /// The c9watch version of the command.
    version: String,
    /// The command's arguments, without the program name.
    args: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Answer {
    /// What the command prints, without the line end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stdout: Option<String>,
    /// Why the app does not answer this request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    declined: Option<String>,
}

impl Answer {
    fn declined(why: impl Into<String>) -> Self {
        Self {
            stdout: None,
            declined: Some(why.into()),
        }
    }
}

/// `live.sock` under the user's data folder.
pub fn default_socket_path() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| {
        dir.join(crate::session::local_index::DATA_DIR_NAME)
            .join(SOCKET_NAME)
    })
}

/// The arguments this process was started with, for [`ask_app`]. `entry`
/// records them when they parse.
static ARGS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

pub(super) fn remember_args(args: &[std::ffi::OsString]) {
    let text: Option<Vec<String>> = args
        .iter()
        .skip(1)
        .map(|arg| arg.to_str().map(str::to_string))
        .collect();
    if let Some(text) = text {
        let _ = ARGS.set(text);
    }
}

/// Whether the app answers `command`: the three session-list outputs, for
/// every provider.
fn answerable(command: &Commands) -> bool {
    match command {
        Commands::List { detect, .. }
        | Commands::Status { detect, .. }
        | Commands::Tree { detect, .. } => detect.providers.is_empty(),
        _ => false,
    }
}

/// What `cli` prints for the sessions of one detection, or `None` for a
/// command the app does not answer.
fn render(cli: &Cli, detect: &dyn Fn() -> Detection) -> Option<Result<String, String>> {
    if !answerable(&cli.command) {
        return None;
    }
    let (sessions, diagnostics) = match detect() {
        Ok(detected) => detected,
        Err(error) => return Some(Err(error)),
    };
    Some(match &cli.command {
        Commands::List {
            project,
            status,
            compact,
            group,
            ..
        } => super::json_text(
            &super::list_value(
                sessions,
                diagnostics,
                project.as_deref(),
                status.as_deref(),
                *compact,
                *group,
            ),
            cli.pretty,
        ),
        Commands::Status { project, .. } => super::json_text(
            &super::status_value(&sessions, project.as_deref()),
            cli.pretty,
        ),
        Commands::Tree { compact, detect } => {
            super::tree::tree_text(sessions, diagnostics, *compact, detect.filter(), cli.pretty)
        }
        _ => return None,
    })
}

/// The app's answer to one request line.
fn answer(line: &str, detect: &dyn Fn() -> Detection) -> Answer {
    let Ok(request) = serde_json::from_str::<Request>(line) else {
        return Answer::declined("not a request");
    };
    if request.protocol != PROTOCOL || request.version != env!("CARGO_PKG_VERSION") {
        return Answer::declined("another c9watch version");
    }
    let args = std::iter::once("c9watch".to_string()).chain(request.args);
    let Ok(cli) = Cli::try_parse_from(args) else {
        return Answer::declined("arguments the app does not read");
    };
    match render(&cli, detect) {
        Some(Ok(stdout)) => Answer {
            stdout: Some(stdout),
            declined: None,
        },
        // The command reports its own error, from its own detection.
        Some(Err(error)) => Answer::declined(error),
        None => Answer::declined("not a command the app answers"),
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// Listens on `path` and answers requests with `detect`, on threads of
    /// its own. An error when another process already listens there, or
    /// the socket cannot be made.
    pub fn serve(
        path: &Path,
        detect: impl Fn() -> Detection + Send + Sync + 'static,
    ) -> std::io::Result<()> {
        if UnixStream::connect(path).is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                "another c9watch answers on this socket",
            ));
        }
        // A socket file nobody listens on: left by an app that was killed.
        let _ = std::fs::remove_file(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let listener = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        let _ = SERVED.set(path.to_path_buf());
        let detect: Arc<dyn Fn() -> Detection + Send + Sync> = Arc::new(detect);
        let open = Arc::new(AtomicUsize::new(0));
        std::thread::Builder::new()
            .name("c9watch-live".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else {
                        continue;
                    };
                    let detect = Arc::clone(&detect);
                    let open = Arc::clone(&open);
                    let busy = open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS;
                    let spawned = std::thread::Builder::new()
                        .name("c9watch-live-request".into())
                        .spawn({
                            let open = Arc::clone(&open);
                            move || {
                                handle(stream, busy, detect.as_ref());
                                open.fetch_sub(1, Ordering::SeqCst);
                            }
                        });
                    if spawned.is_err() {
                        open.fetch_sub(1, Ordering::SeqCst);
                    }
                }
            })?;
        Ok(())
    }

    fn handle(stream: UnixStream, busy: bool, detect: &(dyn Fn() -> Detection + Send + Sync)) {
        let _ = stream.set_read_timeout(Some(REQUEST_TIMEOUT));
        let _ = stream.set_write_timeout(Some(ANSWER_TIMEOUT));
        let mut line = String::new();
        let read = BufReader::new((&stream).take(MAX_REQUEST_BYTES)).read_line(&mut line);
        let answer = match read {
            Ok(_) if busy => Answer::declined("busy"),
            Ok(_) if line.ends_with('\n') => answer(&line, &|| detect()),
            _ => Answer::declined("not a request"),
        };
        if let Ok(mut text) = serde_json::to_vec(&answer) {
            text.push(b'\n');
            let _ = (&stream).write_all(&text);
        }
    }

    /// What the app listening on `path` prints for `args`, or `None` when
    /// the command has to detect on its own.
    pub fn ask_at(path: &Path, args: &[String]) -> Option<String> {
        let mut stream = UnixStream::connect(path).ok()?;
        stream.set_read_timeout(Some(ANSWER_TIMEOUT)).ok()?;
        stream.set_write_timeout(Some(ANSWER_TIMEOUT)).ok()?;
        let mut request = serde_json::to_vec(&Request {
            protocol: PROTOCOL,
            version: env!("CARGO_PKG_VERSION").to_string(),
            args: args.to_vec(),
        })
        .ok()?;
        request.push(b'\n');
        stream.write_all(&request).ok()?;
        let mut text = Vec::new();
        (&stream)
            .take(MAX_ANSWER_BYTES)
            .read_to_end(&mut text)
            .ok()?;
        // A whole answer ends with a line end; a cut one is not used.
        if text.last() != Some(&b'\n') {
            return None;
        }
        serde_json::from_slice::<Answer>(&text).ok()?.stdout
    }
}

/// The socket this process listens on, once [`serve`] succeeded.
static SERVED: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Removes the socket this process listens on, for the app's quit. A
/// process that is killed leaves the file: a command that finds nobody
/// behind it detects on its own, and the next app start replaces it.
pub fn stop() {
    if let Some(path) = SERVED.get() {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(unix)]
pub use unix::serve;

/// Without Unix sockets the app does not listen.
#[cfg(not(unix))]
pub fn serve(
    _path: &Path,
    _detect: impl Fn() -> Detection + Send + Sync + 'static,
) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "no Unix socket on this system",
    ))
}

/// What the running app prints for this process's command, or `None` when
/// the command has to detect on its own.
pub(super) fn ask_app(command: &Commands) -> Option<String> {
    if !answerable(command) || std::env::var_os(NO_APP_ENV).is_some_and(|v| !v.is_empty()) {
        return None;
    }
    #[cfg(unix)]
    {
        unix::ask_at(&default_socket_path()?, ARGS.get()?)
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// A detection with the app's own detector, for [`serve`]: the lock is held
/// for the detection step only, as the app's poll does.
pub fn detect_with(
    detector: std::sync::Arc<std::sync::Mutex<crate::session::DetectorState>>,
) -> impl Fn() -> Detection + Send + Sync + 'static {
    move || {
        let detected = {
            let mut state = detector
                .lock()
                .map_err(|_| "the detector is not usable".to_string())?;
            state.detect()
        };
        let (detected, diagnostics) = detected.map_err(|e| format!("Detect failed: {e}"))?;
        crate::session::enrichment::enrich_detected_sessions(detected, diagnostics)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn fixture_detection() -> Detection {
        Ok((
            vec![
                Session::fixture("s1", crate::session::SessionStatus::Working),
                Session::fixture("s2", crate::session::SessionStatus::WaitingForInput),
            ],
            DetectionDiagnostics::default(),
        ))
    }

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    /// What the command itself prints for the fixture sessions.
    fn own(words: &[&str]) -> String {
        let cli =
            Cli::try_parse_from(std::iter::once("c9watch").chain(words.iter().copied())).unwrap();
        render(&cli, &fixture_detection).unwrap().unwrap()
    }

    #[test]
    fn the_app_answers_list_status_and_tree_as_the_command_prints_them() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join(SOCKET_NAME);
        serve(&socket, fixture_detection).unwrap();
        for words in [
            &["list"][..],
            &["list", "--compact"],
            &["--pretty", "list", "--group", "project"],
            &["status"],
            &["tree"],
            &["tree", "--compact"],
        ] {
            let answered = unix::ask_at(&socket, &args(words)).expect("answered");
            assert_eq!(answered, own(words), "{words:?}");
            assert!(answered.contains("s1"), "{words:?}");
        }
        let mode = std::fs::metadata(&socket).unwrap().permissions();
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777,
            0o600
        );
    }

    #[test]
    fn the_app_declines_what_it_does_not_answer() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join(SOCKET_NAME);
        serve(&socket, fixture_detection).unwrap();
        // One provider only: the command detects that provider itself.
        assert_eq!(
            unix::ask_at(&socket, &args(&["list", "--provider", "codex"])),
            None
        );
        // Not a session-list command, and never one that changes anything.
        assert_eq!(unix::ask_at(&socket, &args(&["history"])), None);
        assert_eq!(unix::ask_at(&socket, &args(&["stop", "s1"])), None);
        assert_eq!(unix::ask_at(&socket, &args(&["no-such-command"])), None);

        let line = |request: &Request| serde_json::to_string(request).unwrap();
        let declined = |request: &Request| answer(&line(request), &fixture_detection).declined;
        let good = Request {
            protocol: PROTOCOL,
            version: env!("CARGO_PKG_VERSION").to_string(),
            args: args(&["list"]),
        };
        assert_eq!(declined(&good), None);
        assert!(declined(&Request {
            version: "0.0.1".into(),
            ..serde_json::from_str(&line(&good)).unwrap()
        })
        .is_some());
        assert!(declined(&Request {
            protocol: PROTOCOL + 1,
            ..serde_json::from_str(&line(&good)).unwrap()
        })
        .is_some());
        assert!(answer("not json", &fixture_detection).declined.is_some());
    }

    #[test]
    fn a_detection_that_fails_leaves_the_command_to_report_it() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join(SOCKET_NAME);
        serve(&socket, || Err("no claude".to_string())).unwrap();
        assert_eq!(unix::ask_at(&socket, &args(&["list"])), None);
    }

    #[test]
    fn no_app_and_a_stale_socket_file_mean_no_answer() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join(SOCKET_NAME);
        assert_eq!(unix::ask_at(&socket, &args(&["list"])), None);

        // A file left by an app that is gone: nobody answers, and the next
        // app takes the path over.
        drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
        assert!(socket.exists());
        assert_eq!(unix::ask_at(&socket, &args(&["list"])), None);
        serve(&socket, fixture_detection).unwrap();
        assert!(unix::ask_at(&socket, &args(&["list"])).is_some());

        // A second app does not take over a socket that is answered.
        let second = serve(&socket, fixture_detection);
        assert_eq!(second.unwrap_err().kind(), std::io::ErrorKind::AddrInUse);
    }
}
