//! Whether a Codex thread waits for the user, asked of Codex's own managed
//! app-server daemon.
//!
//! Codex writes no rollout record for an approval request or a question:
//! `ExecApprovalRequest`, `ApplyPatchApprovalRequest`, `RequestPermissions`,
//! `RequestUserInput` and `ElicitationRequest` are transient events
//! (`codex-rs/rollout/src/policy.rs`). A plain `codex` TUI runs its thread
//! inside the shared managed daemon (`codex app-server --listen unix://
//! --managed-daemon`), and that daemon knows each loaded thread's status:
//! `{"type":"active","activeFlags":["waitingOnApproval"|"waitingOnUserInput"]}`,
//! `{"type":"active","activeFlags":[]}` or `{"type":"idle"}`
//! (`app-server-protocol/src/protocol/v2/thread.rs`, `ThreadStatus`).
//!
//! The daemon listens on `$CODEX_HOME/app-server-control/app-server-control.sock`
//! (`app-server-transport/src/transport/mod.rs`): JSON-RPC over a WebSocket
//! on that Unix socket, the way Codex's own daemon client probes it
//! (`app-server-daemon/src/client.rs`). c9watch sends `initialize`,
//! `initialized`, `thread/loaded/list`, then a metadata-only `thread/read`
//! for each loaded thread it shows as Working, and closes. Checked against
//! a real Codex CLI 0.179.0 run (`tests/fixtures/codex-daemon/0.179.0`).
//!
//! What is touched: the socket only, only while a Codex row is Working,
//! with short timeouts. Nothing is written to Codex's files. Any failure
//! (no socket, a refused or slow daemon, a reply of another shape) leaves
//! the rollout-based status as it was.
//!
//! Not covered: a TUI that runs its thread in its own process (any `-c`
//! override, `--profile`, `--oss`, `--no-daemon`), `codex exec`, and the IDE
//! extension or desktop app with their own app-server: their threads are
//! not loaded in the managed daemon, so the 35 s guess still applies.

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// What the daemon says about a loaded thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexDaemonStatus {
    /// A turn runs and nothing waits for the user.
    Active,
    /// An approval prompt is open.
    WaitingOnApproval,
    /// A question (`request_user_input`) or an MCP elicitation is open.
    WaitingOnUserInput,
    /// No turn runs.
    Idle,
}

/// Asks about threads. Injected so tests never reach a real daemon.
pub(crate) trait CodexDaemonProbe: Send {
    /// The status of each thread in `ids` that the daemon has loaded.
    fn statuses(&mut self, ids: &HashSet<String>) -> HashMap<String, CodexDaemonStatus>;
}

/// `$CODEX_HOME/app-server-control/app-server-control.sock`.
pub(crate) fn socket_path(codex_home: &Path) -> PathBuf {
    codex_home
        .join("app-server-control")
        .join("app-server-control.sock")
}

/// The status of a `thread/read` reply, or of its `thread.status`; `None`
/// for `notLoaded`, `systemError` or anything c9watch does not know.
pub(crate) fn parse_status(status: &Value) -> Option<CodexDaemonStatus> {
    match status.get("type")?.as_str()? {
        "idle" => Some(CodexDaemonStatus::Idle),
        "active" => {
            let flags: Vec<&str> = status
                .get("activeFlags")?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .collect();
            Some(if flags.contains(&"waitingOnApproval") {
                CodexDaemonStatus::WaitingOnApproval
            } else if flags.contains(&"waitingOnUserInput") {
                CodexDaemonStatus::WaitingOnUserInput
            } else {
                CodexDaemonStatus::Active
            })
        }
        _ => None,
    }
}

/// The thread status in a `thread/read` response message.
pub(crate) fn status_of_read_reply(reply: &Value) -> Option<CodexDaemonStatus> {
    parse_status(reply.get("result")?.get("thread")?.get("status")?)
}

/// The thread ids in a `thread/loaded/list` response message.
pub(crate) fn loaded_ids(reply: &Value) -> Option<HashSet<String>> {
    Some(
        reply
            .get("result")?
            .get("data")?
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    )
}

/// The real probe, on the daemon's control socket.
pub(crate) struct SocketDaemonProbe {
    socket: PathBuf,
}

impl SocketDaemonProbe {
    pub(crate) fn new(codex_home: &Path) -> Self {
        Self {
            socket: socket_path(codex_home),
        }
    }
}

/// One request: a local daemon answers in milliseconds.
const IO_TIMEOUT: Duration = Duration::from_millis(500);
/// The whole exchange of one pass.
const PASS_BUDGET: Duration = Duration::from_millis(1500);
/// Threads read in one pass.
const MAX_READS: usize = 32;
/// Messages skipped while waiting for one response (notifications).
const MAX_SKIPPED: usize = 64;

#[cfg(unix)]
mod exchange {
    use super::*;
    use std::os::unix::net::UnixStream;
    use tungstenite::{Message, WebSocket};

    /// Sockets with a connect still running on its helper thread.
    static CONNECTING: std::sync::Mutex<Vec<std::path::PathBuf>> =
        std::sync::Mutex::new(Vec::new());

    /// Marks `socket` as connecting; false when a connect to it still runs.
    fn start_connecting(socket: &Path) -> bool {
        let mut pending = CONNECTING.lock().unwrap_or_else(|e| e.into_inner());
        if pending.iter().any(|p| p == socket) {
            return false;
        }
        pending.push(socket.to_path_buf());
        true
    }

    fn done_connecting(socket: &Path) {
        let mut pending = CONNECTING.lock().unwrap_or_else(|e| e.into_inner());
        pending.retain(|p| p != socket);
    }

    /// Connects within [`IO_TIMEOUT`] and the pass deadline. A Unix socket
    /// connect blocks with no timeout when the daemon stops accepting and its
    /// listen queue is full, so it runs on a helper thread; a connect to the
    /// same socket still blocked from an earlier pass means no new one (no thread piles up),
    /// and the session keeps its rollout status.
    fn connect(socket: &Path, deadline: Instant) -> Option<UnixStream> {
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .min(IO_TIMEOUT);
        if wait.is_zero() || !start_connecting(socket) {
            return None;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let path = socket.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("c9watch-codex-daemon-connect".into())
            .spawn(move || {
                let result = UnixStream::connect(&path);
                done_connecting(&path);
                let _ = tx.send(result);
            });
        if spawned.is_err() {
            done_connecting(socket);
            return None;
        }
        rx.recv_timeout(wait).ok()?.ok()
    }

    /// A daemon that stops accepting: once its listen queue is full a
    /// connect would block for good; every attempt still returns in time.
    #[cfg(test)]
    #[test]
    fn a_daemon_that_stops_accepting_cannot_stall_a_pass() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("app-server-control.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let mut held = Vec::new();
        let mut refused = 0;
        for _ in 0..10_000 {
            let started = Instant::now();
            match connect(&path, started + PASS_BUDGET) {
                Some(stream) => held.push(stream),
                None => refused += 1,
            }
            assert!(started.elapsed() < IO_TIMEOUT + Duration::from_millis(500));
            if refused >= 3 {
                break;
            }
        }
        assert!(refused >= 3, "the queue never filled ({} held)", held.len());
    }

    pub(super) struct Session {
        ws: WebSocket<UnixStream>,
        deadline: Instant,
        next_id: u64,
    }

    impl Session {
        pub(super) fn open(socket: &Path, deadline: Instant) -> Option<Self> {
            let stream = connect(socket, deadline)?;
            stream.set_read_timeout(Some(IO_TIMEOUT)).ok()?;
            stream.set_write_timeout(Some(IO_TIMEOUT)).ok()?;
            let (ws, _) = tungstenite::client::client("ws://localhost/", stream).ok()?;
            let mut session = Self {
                ws,
                deadline,
                next_id: 0,
            };
            session.call(
                "initialize",
                json!({"clientInfo": {"name": "c9watch", "title": "c9watch",
                    "version": env!("CARGO_PKG_VERSION")}}),
            )?;
            session.notify("initialized")?;
            Some(session)
        }

        fn send(&mut self, value: Value) -> Option<()> {
            self.ws.send(Message::Text(value.to_string())).ok()
        }

        fn notify(&mut self, method: &str) -> Option<()> {
            self.send(json!({"jsonrpc": "2.0", "method": method}))
        }

        /// Sends one request and returns its response; notifications the
        /// daemon sends meanwhile are skipped.
        pub(super) fn call(&mut self, method: &str, params: Value) -> Option<Value> {
            self.next_id += 1;
            let id = self.next_id;
            self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
            for _ in 0..MAX_SKIPPED {
                if Instant::now() >= self.deadline {
                    return None;
                }
                let message = self.ws.read().ok()?;
                let Message::Text(text) = message else {
                    continue;
                };
                let Ok(value) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if value.get("id").and_then(Value::as_u64) == Some(id) {
                    return Some(value);
                }
            }
            None
        }

        pub(super) fn close(mut self) {
            let _ = self.ws.close(None);
            let _ = self.ws.flush();
        }
    }
}

impl CodexDaemonProbe for SocketDaemonProbe {
    #[cfg(unix)]
    fn statuses(&mut self, ids: &HashSet<String>) -> HashMap<String, CodexDaemonStatus> {
        let mut found = HashMap::new();
        if ids.is_empty() || !self.socket.exists() {
            return found;
        }
        let deadline = Instant::now() + PASS_BUDGET;
        let Some(mut session) = exchange::Session::open(&self.socket, deadline) else {
            return found;
        };
        let loaded = session
            .call("thread/loaded/list", json!({}))
            .as_ref()
            .and_then(loaded_ids)
            .unwrap_or_default();
        let mut wanted: Vec<&String> = ids.iter().filter(|id| loaded.contains(*id)).collect();
        wanted.sort();
        for id in wanted.into_iter().take(MAX_READS) {
            let Some(reply) = session.call("thread/read", json!({"threadId": id})) else {
                break;
            };
            if let Some(status) = status_of_read_reply(&reply) {
                found.insert(id.clone(), status);
            }
        }
        session.close();
        found
    }

    #[cfg(not(unix))]
    fn statuses(&mut self, _ids: &HashSet<String>) -> HashMap<String, CodexDaemonStatus> {
        HashMap::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/codex-daemon/0.179.0"
    );

    fn fixture(name: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap())
            .unwrap()
    }

    #[test]
    fn captured_replies_parse() {
        assert_eq!(
            status_of_read_reply(&fixture("read-waiting-on-approval.json")),
            Some(CodexDaemonStatus::WaitingOnApproval)
        );
        assert_eq!(
            status_of_read_reply(&fixture("read-active-after-approval.json")),
            Some(CodexDaemonStatus::Active)
        );
        assert_eq!(
            status_of_read_reply(&fixture("read-idle.json")),
            Some(CodexDaemonStatus::Idle)
        );
        assert_eq!(
            loaded_ids(&fixture("loaded-list.json")).unwrap(),
            HashSet::from(["01a289e0-2e57-7130-b55d-e730dca312aa".to_string()])
        );
    }

    #[test]
    fn statuses_c9watch_does_not_know_are_ignored() {
        assert_eq!(
            parse_status(&json!({"type": "active", "activeFlags": ["waitingOnUserInput"]})),
            Some(CodexDaemonStatus::WaitingOnUserInput)
        );
        assert_eq!(
            parse_status(&json!({"type": "active", "activeFlags": ["somethingNew"]})),
            Some(CodexDaemonStatus::Active)
        );
        assert_eq!(parse_status(&json!({"type": "notLoaded"})), None);
        assert_eq!(parse_status(&json!({"type": "systemError"})), None);
        assert_eq!(parse_status(&json!({"type": "active"})), None);
        assert_eq!(parse_status(&json!("idle")), None);
    }

    #[test]
    fn socket_is_under_codex_home() {
        assert_eq!(
            socket_path(Path::new("/h/.codex")),
            PathBuf::from("/h/.codex/app-server-control/app-server-control.sock")
        );
    }

    /// A fake daemon on a Unix socket that speaks the same WebSocket
    /// JSON-RPC: answers `initialize`, sends a notification first, lists
    /// one loaded thread and reports it waiting on approval.
    #[cfg(unix)]
    #[test]
    fn talks_to_a_daemon_over_the_control_socket() {
        use std::os::unix::net::UnixListener;
        use tungstenite::Message;
        let tmp = tempfile::tempdir().unwrap();
        let socket = socket_path(tmp.path());
        std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&socket).unwrap();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let mut methods = Vec::new();
            loop {
                let Ok(message) = ws.read() else { break };
                let Message::Text(text) = message else {
                    if matches!(message, Message::Close(_)) {
                        break;
                    }
                    continue;
                };
                let request: Value = serde_json::from_str(&text).unwrap();
                let method = request["method"].as_str().unwrap().to_string();
                methods.push((method.clone(), request["params"].clone()));
                let Some(id) = request.get("id").cloned() else {
                    continue;
                };
                let result = match method.as_str() {
                    "initialize" => {
                        ws.send(Message::Text(
                            json!({"method": "configWarning", "params": {}}).to_string(),
                        ))
                        .unwrap();
                        json!({"userAgent": "codex-tui/0.179.0"})
                    }
                    "thread/loaded/list" => {
                        json!({"data": ["t-loaded", "t-other"], "nextCursor": null})
                    }
                    "thread/read" => {
                        json!({"thread": {"id": request["params"]["threadId"],
                            "status": {"type": "active", "activeFlags": ["waitingOnApproval"]}}})
                    }
                    _ => json!({}),
                };
                ws.send(Message::Text(
                    json!({"id": id, "result": result}).to_string(),
                ))
                .unwrap();
            }
            methods
        });
        let mut probe = SocketDaemonProbe::new(tmp.path());
        let ids = HashSet::from(["t-loaded".to_string(), "t-not-loaded".to_string()]);
        let found = probe.statuses(&ids);
        assert_eq!(
            found,
            HashMap::from([("t-loaded".to_string(), CodexDaemonStatus::WaitingOnApproval)])
        );
        let methods = server.join().unwrap();
        let names: Vec<&str> = methods.iter().map(|(m, _)| m.as_str()).collect();
        assert_eq!(
            names,
            [
                "initialize",
                "initialized",
                "thread/loaded/list",
                "thread/read"
            ]
        );
        // Metadata only: no turns are asked for.
        assert_eq!(methods[3].1, json!({"threadId": "t-loaded"}));
    }

    #[test]
    fn no_socket_and_no_ids_ask_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let mut probe = SocketDaemonProbe::new(tmp.path());
        assert!(probe.statuses(&HashSet::from(["t".to_string()])).is_empty());
        assert!(probe.statuses(&HashSet::new()).is_empty());
    }
}
