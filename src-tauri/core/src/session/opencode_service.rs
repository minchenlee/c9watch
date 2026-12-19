//! OpenCode prompts that wait for the user, read from OpenCode's own local
//! background service (OpenCode 2.6).
//!
//! OpenCode keeps a pending permission request and a pending question (a
//! "form") in memory only: `permission.asked` and the form events are
//! ephemeral (`packages/schema/src/permission.ts`, `form.ts`), and the
//! database shows the turn as in flight. The background service that the
//! OpenCode TUI and `opencode run` use by default answers for them:
//!
//! - It advertises itself in a registration file, `service.json` (or
//!   `service-<channel>.json`) under `$XDG_STATE_HOME/opencode`, else
//!   `~/.local/state/opencode`, mode 0600: `url`, `pid`, `version` and the
//!   service's `password`. OpenCode calls that file "the complete discovery
//!   contract" (`packages/client/src/effect/service.ts`).
//! - `GET /api/permission/request?location[directory]=<dir>` lists the
//!   pending permission requests of a directory, and
//!   `GET /api/form?location[directory]=<dir>` its pending forms. Each entry
//!   names its `sessionID` (`packages/protocol/src/groups/permission.ts`,
//!   `form.ts`). Both use HTTP basic auth, user `opencode`
//!   (`packages/server/src/auth.ts`).
//!
//! What is touched: only a loopback `http` URL is ever called, with the
//! password from the file, and only while the service's pid runs. A
//! request goes out only for a directory that has a session in flight in
//! the database, so an idle OpenCode costs nothing. Every failure (no
//! file, a dead pid, a refused or slow request, a reply that is not this
//! shape) reads as "nothing pending": the session keeps the database's
//! status.
//!
//! Not covered: a TUI started with `--standalone` (or `--server <url>`)
//! runs a private server that writes no registration file, so its prompts
//! still read as Working.

use reqwest::blocking::Client;
use serde::Deserialize;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// One request; a loopback service answers in milliseconds.
const REQUEST_TIMEOUT: Duration = Duration::from_millis(500);
/// All the requests of one pass together.
const PASS_BUDGET: Duration = Duration::from_millis(1500);
/// Directories asked about in one pass.
const MAX_DIRECTORIES: usize = 16;
/// A registration file larger than this is not OpenCode's.
const MAX_REGISTRATION_BYTES: u64 = 16 * 1024;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

/// Which sessions wait for the user. Injected so tests never call a real
/// service.
pub(crate) trait OpencodeWaitProbe: Send {
    /// The ids, among the sessions in flight in `directories`, of those
    /// with a pending permission request or question.
    fn pending(&mut self, directories: &BTreeSet<String>) -> HashSet<String>;
}

/// No service: nothing is ever pending (tests, replays).
pub(crate) struct NoWaits;

impl OpencodeWaitProbe for NoWaits {
    fn pending(&mut self, _: &BTreeSet<String>) -> HashSet<String> {
        HashSet::new()
    }
}

/// The registration file's fields c9watch reads.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub(crate) struct Registration {
    pub url: String,
    pub pid: i64,
    #[serde(default)]
    pub password: Option<String>,
}

/// `$XDG_STATE_HOME/opencode`, else `<home>/.local/state/opencode`
/// (`packages/util/src/global-roots.ts`).
pub(crate) fn state_dir(home: &Path, xdg_state_home: Option<&Path>) -> PathBuf {
    match xdg_state_home.filter(|p| p.is_absolute()) {
        Some(state) => state.join("opencode"),
        None => home.join(".local").join("state").join("opencode"),
    }
}

/// `service.json` or `service-<channel>.json`
/// (`packages/cli/src/services/service-config.ts`, `filename`).
fn is_registration_name(name: &str) -> bool {
    if name == "service.json" {
        return true;
    }
    name.strip_prefix("service-")
        .and_then(|rest| rest.strip_suffix(".json"))
        .is_some_and(|channel| {
            !channel.is_empty()
                && channel
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        })
}

/// Every registration file in `dir` that parses, sorted by file name.
pub(crate) fn registrations(dir: &Path) -> Vec<Registration> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_registration_name))
        .map(|e| e.path())
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|path| {
            let meta = std::fs::metadata(&path).ok()?;
            if !meta.is_file() || meta.len() > MAX_REGISTRATION_BYTES {
                return None;
            }
            serde_json::from_slice(&std::fs::read(&path).ok()?).ok()
        })
        .collect()
}

/// The service's base URL when it is plain `http` on a loopback host: the
/// password is never sent anywhere else.
pub(crate) fn loopback_url(raw: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(raw).ok()?;
    if url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let host = url.host_str()?;
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let loopback = match bare.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => host.eq_ignore_ascii_case("localhost"),
    };
    loopback.then_some(url)
}

#[cfg(unix)]
fn pid_runs(pid: i64) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    // SAFETY: signal 0 only checks that the process exists.
    let rc = unsafe { libc::kill(pid, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn pid_runs(_pid: i64) -> bool {
    true
}

#[derive(Deserialize)]
struct Listed {
    data: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "sessionID")]
    session_id: String,
}

/// The session ids of one list reply (`{"location":…, "data":[{"sessionID":…}]}`).
/// `None` for anything else.
pub(crate) fn pending_ids(body: &[u8]) -> Option<Vec<String>> {
    let listed: Listed = serde_json::from_slice(body).ok()?;
    Some(listed.data.into_iter().map(|e| e.session_id).collect())
}

/// The real probe: the registration files under the state directory.
pub(crate) struct ServiceWaits {
    dir: PathBuf,
    client: Option<Client>,
}

impl ServiceWaits {
    pub(crate) fn new(home: &Path) -> Self {
        let xdg = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
        Self::at(state_dir(home, xdg.as_deref()))
    }

    pub(crate) fn at(dir: PathBuf) -> Self {
        Self { dir, client: None }
    }

    fn client(&mut self) -> Option<&Client> {
        if self.client.is_none() {
            self.client = Client::builder()
                .timeout(REQUEST_TIMEOUT)
                .connect_timeout(REQUEST_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .pool_max_idle_per_host(1)
                .pool_idle_timeout(Duration::from_secs(5))
                .no_proxy()
                .build()
                .ok();
        }
        self.client.as_ref()
    }
}

fn get_ids(
    client: &Client,
    base: &reqwest::Url,
    password: Option<&str>,
    path: &[&str],
    directory: &str,
    deadline: Instant,
) -> Option<Vec<String>> {
    let left = deadline.checked_duration_since(Instant::now())?;
    let mut url = base.clone();
    url.path_segments_mut().ok()?.pop_if_empty().extend(path);
    url.query_pairs_mut()
        .append_pair("location[directory]", directory);
    let mut request = client.get(url).timeout(left.min(REQUEST_TIMEOUT));
    if let Some(password) = password.filter(|p| !p.is_empty()) {
        request = request.basic_auth("opencode", Some(password));
    }
    let response = request.send().ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut body = Vec::new();
    use std::io::Read;
    response
        .take(MAX_RESPONSE_BYTES as u64 + 1)
        .read_to_end(&mut body)
        .ok()?;
    if body.len() > MAX_RESPONSE_BYTES {
        return None;
    }
    pending_ids(&body)
}

impl OpencodeWaitProbe for ServiceWaits {
    fn pending(&mut self, directories: &BTreeSet<String>) -> HashSet<String> {
        let mut found = HashSet::new();
        if directories.is_empty() {
            return found;
        }
        let services: Vec<(reqwest::Url, Option<String>)> = registrations(&self.dir)
            .into_iter()
            .filter(|r| pid_runs(r.pid))
            .filter_map(|r| Some((loopback_url(&r.url)?, r.password)))
            .collect();
        if services.is_empty() {
            return found;
        }
        let Some(client) = self.client().cloned() else {
            return found;
        };
        let deadline = Instant::now() + PASS_BUDGET;
        for (base, password) in &services {
            for directory in directories.iter().take(MAX_DIRECTORIES) {
                for path in [&["api", "permission", "request"][..], &["api", "form"][..]] {
                    if let Some(ids) = get_ids(
                        &client,
                        base,
                        password.as_deref(),
                        path,
                        directory,
                        deadline,
                    ) {
                        found.extend(ids);
                    }
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    const FIXTURES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/opencode-service/2.6.4"
    );

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(Path::new(FIXTURES).join(name)).unwrap()
    }

    #[test]
    fn captured_replies_name_the_waiting_sessions() {
        assert_eq!(
            pending_ids(fixture("permission-pending.json").as_bytes()).unwrap(),
            vec!["ses_d762dc8cdffepHghfIvwmMKdtC".to_string()]
        );
        assert_eq!(
            pending_ids(fixture("form-pending.json").as_bytes()).unwrap(),
            vec!["ses_d762d5b8bffePsgJ6gbYBhCvq4".to_string()]
        );
        assert!(
            pending_ids(fixture("permission-after-reply.json").as_bytes())
                .unwrap()
                .is_empty()
        );
        assert!(pending_ids(b"<html>").is_none());
    }

    #[test]
    fn registration_file_names_and_shape() {
        assert!(is_registration_name("service.json"));
        assert!(is_registration_name("service-local.json"));
        assert!(is_registration_name("service-feat.x_1.json"));
        assert!(!is_registration_name("service-.json"));
        assert!(!is_registration_name("service-a/b.json"));
        assert!(!is_registration_name("service.json.tmp"));
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("service.json"), fixture("service.json")).unwrap();
        std::fs::write(tmp.path().join("service-x.json"), "not json").unwrap();
        std::fs::write(tmp.path().join("other.json"), fixture("service.json")).unwrap();
        let found = registrations(tmp.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].url, "http://127.0.0.1:49374");
        assert_eq!(found[0].password.as_deref(), Some("fixture-password"));
    }

    #[test]
    fn state_dir_follows_xdg() {
        let home = Path::new("/home/u");
        assert_eq!(
            state_dir(home, None),
            PathBuf::from("/home/u/.local/state/opencode")
        );
        assert_eq!(
            state_dir(home, Some(Path::new("/x/state"))),
            PathBuf::from("/x/state/opencode")
        );
        assert_eq!(
            state_dir(home, Some(Path::new("relative"))),
            PathBuf::from("/home/u/.local/state/opencode")
        );
    }

    #[test]
    fn only_plain_loopback_urls_get_the_password() {
        for ok in [
            "http://127.0.0.1:49374",
            "http://localhost:4096/",
            "http://[::1]:4096",
            "http://127.5.0.1:1",
        ] {
            assert!(loopback_url(ok).is_some(), "{ok}");
        }
        for bad in [
            "https://127.0.0.1:4096",
            "http://example.com:4096",
            "http://10.0.0.2:4096",
            "http://localhost.evil.com",
            "http://u:p@127.0.0.1:1",
            "http://127.0.0.1:1/?x=1",
            "unix:///tmp/sock",
        ] {
            assert!(loopback_url(bad).is_none(), "{bad}");
        }
    }

    /// A one-shot loopback server: answers each request from `reply(path)`
    /// and records the request lines and auth headers.
    fn serve(
        requests: usize,
        reply: impl Fn(&str) -> (u16, String) + Send + 'static,
    ) -> (
        String,
        std::thread::JoinHandle<Vec<(String, Option<String>)>>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..requests {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let mut auth = None;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = header.strip_prefix("authorization: ") {
                        auth = Some(v.trim().to_string());
                    }
                }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let (code, body) = reply(&path);
                write!(
                    stream,
                    "HTTP/1.1 {code} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                seen.push((path, auth));
            }
            seen
        });
        (url, handle)
    }

    fn registration_dir(url: &str, pid: u32) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("service.json"),
            serde_json::json!({"id": "x", "version": "2.6.4", "url": url, "pid": pid,
                "password": "fixture-password"})
            .to_string(),
        )
        .unwrap();
        tmp
    }

    #[test]
    fn asks_each_directory_for_permissions_and_forms_with_basic_auth() {
        let (url, server) = serve(2, |path| {
            if path.starts_with("/api/permission/request") {
                (200, fixture("permission-pending.json"))
            } else {
                (200, fixture("form-pending.json"))
            }
        });
        let tmp = registration_dir(&url, std::process::id());
        let mut probe = ServiceWaits::at(tmp.path().to_path_buf());
        let dirs: BTreeSet<String> = ["/tmp/oc-probe".to_string()].into();
        let found = probe.pending(&dirs);
        assert_eq!(
            found,
            HashSet::from([
                "ses_d762dc8cdffepHghfIvwmMKdtC".to_string(),
                "ses_d762d5b8bffePsgJ6gbYBhCvq4".to_string()
            ])
        );
        let seen = server.join().unwrap();
        assert_eq!(
            seen[0].0,
            "/api/permission/request?location%5Bdirectory%5D=%2Ftmp%2Foc-probe"
        );
        assert_eq!(
            seen[1].0,
            "/api/form?location%5Bdirectory%5D=%2Ftmp%2Foc-probe"
        );
        // base64("opencode:fixture-password")
        let expected = "Basic b3BlbmNvZGU6Zml4dHVyZS1wYXNzd29yZA==";
        assert!(seen.iter().all(|(_, a)| a.as_deref() == Some(expected)));
    }

    #[test]
    fn errors_and_a_dead_pid_read_as_nothing_pending() {
        let (url, server) = serve(2, |_| (401, "{}".into()));
        let tmp = registration_dir(&url, std::process::id());
        let dirs: BTreeSet<String> = ["/tmp/oc-probe".to_string()].into();
        assert!(ServiceWaits::at(tmp.path().to_path_buf())
            .pending(&dirs)
            .is_empty());
        server.join().unwrap();

        // A pid that does not run: no request at all (nothing listens).
        let tmp = registration_dir("http://127.0.0.1:9", i32::MAX as u32);
        assert!(ServiceWaits::at(tmp.path().to_path_buf())
            .pending(&dirs)
            .is_empty());

        // No directory in flight: no request.
        let tmp = registration_dir("http://127.0.0.1:9", std::process::id());
        assert!(ServiceWaits::at(tmp.path().to_path_buf())
            .pending(&BTreeSet::new())
            .is_empty());
    }
}
