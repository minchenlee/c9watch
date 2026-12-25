//! Replays the sanitized harness records in `tests/corpus/` through the real
//! detectors and `enrich_detected_sessions`, and compares the result with
//! each provider's `manifest.json`.
//!
//! The expectations (`expectedStatus`, `sessionId`, `cwd`, `lines`,
//! `conversationMessages`, `toolCalls`, `harnessVersion`) are read from the
//! manifest at test time. A missing manifest, an empty `samples` list, a
//! missing field or a `null` where a value is required fails the test.
//!
//! What is injected, and what is not:
//!
//! - The record is copied byte for byte into a tempdir that mirrors the home
//!   layout; the copy is compared with the corpus file before the replay.
//! - Clock: the records are old on purpose, and every detector drops a
//!   transcript that was not written recently. The copy's mtime is set to
//!   one minute ago. The timestamps inside the record are not touched.
//! - Process table: a live agent process is injected through the same seams
//!   `accuracy_matrix` uses (a fake process row for Claude Code, open-file
//!   evidence for Codex and Cursor, a process probe for Pi). Each test also
//!   replays without the live process and expects no row, so a pass cannot
//!   come from the mtime alone.
//!
//! OpenCode keeps its sessions in SQLite. Its sample is SQL text, loaded into
//! a database under a temp home and read by the real database reader
//! (roadmap M8). The clock is injected instead of an mtime: the reader runs
//! one minute after the session's last write, read from the rows. An
//! `opencode` process is injected through the reader's process probe. See
//! `tests/corpus/README.md`.
//!
//! The daily workflow `.github/workflows/harness-drift.yml` runs this module
//! with `cargo test -p c9watch-core --lib corpus_replay`.

use super::agent_liveness::{OpenFileEvidence, OpenFileProbe};
use super::enrichment::{enrich_detected_sessions, Session};
use super::pi_liveness::{PiProcessEvidence, PiProcessProbe};
use super::source::{DetectedSession, DetectionDiagnostics, SessionProvider, SessionSource};
use super::{MessageType, SessionStatus};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Every provider's corpus folder, in the harness registry's order (M7: a
/// provider added there has its manifest checked here too). A provider
/// with `corpusDir: null` has no real record yet and is skipped.
fn corpus_providers() -> impl Iterator<Item = &'static str> {
    crate::harness::registry()
        .providers
        .iter()
        .filter_map(|entry| entry.corpus_dir.as_deref())
}

/// The transcript copy was last written this long ago.
const TRANSCRIPT_AGE: Duration = Duration::from_secs(60);
/// The injected agent process started this long ago.
const PROCESS_UPTIME_SECS: i64 = 2 * 60 * 60;
const CLAUDE_PID: u32 = 4_100_077;

fn corpus_dir(provider: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("corpus")
        .join(provider)
}

/// One provider's manifest and its first sample.
struct Corpus {
    provider: &'static str,
    manifest: Value,
    sample: Value,
}

impl Corpus {
    fn load(provider: &'static str) -> Self {
        let path = corpus_dir(provider).join("manifest.json");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: cannot read the manifest: {e}", path.display()));
        assert!(!text.trim().is_empty(), "{}: is empty", path.display());
        let manifest: Value = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("{}: is not JSON: {e}", path.display()));
        assert_eq!(
            manifest["provider"].as_str(),
            Some(provider),
            "{}: `provider` must be {provider:?}",
            path.display()
        );
        let samples = manifest["samples"]
            .as_array()
            .unwrap_or_else(|| panic!("{}: `samples` must be a list", path.display()));
        assert_eq!(
            samples.len(),
            1,
            "{}: this test replays exactly one sample; add a replay for each new one",
            path.display()
        );
        let sample = samples[0].clone();
        Self {
            provider,
            manifest,
            sample,
        }
    }

    fn str(&self, key: &str) -> &str {
        self.sample[key]
            .as_str()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| {
                panic!(
                    "{}/manifest.json: the sample needs a non-empty string `{key}`",
                    self.provider
                )
            })
    }

    fn count(&self, key: &str) -> usize {
        self.sample[key].as_u64().unwrap_or_else(|| {
            panic!(
                "{}/manifest.json: the sample needs a number `{key}`",
                self.provider
            )
        }) as usize
    }

    /// `expectedStatus`, which must name a [`SessionStatus`].
    fn expected_status(&self) -> SessionStatus {
        let raw = self.str("expectedStatus");
        serde_json::from_value(Value::String(raw.to_string())).unwrap_or_else(|_| {
            panic!(
                "{}/manifest.json: `expectedStatus` {raw:?} is not a SessionStatus",
                self.provider
            )
        })
    }

    /// `toolCalls`: tool name → number of calls.
    fn tool_calls(&self) -> BTreeMap<String, usize> {
        let map = self.sample["toolCalls"].as_object().unwrap_or_else(|| {
            panic!(
                "{}/manifest.json: the sample needs an object `toolCalls`",
                self.provider
            )
        });
        assert!(
            !map.is_empty(),
            "{}/manifest.json: `toolCalls` is empty",
            self.provider
        );
        map.iter()
            .map(|(name, count)| {
                let count = count.as_u64().unwrap_or_else(|| {
                    panic!(
                        "{}/manifest.json: `toolCalls.{name}` must be a number",
                        self.provider
                    )
                });
                (name.clone(), count as usize)
            })
            .collect()
    }

    fn record_path(&self) -> PathBuf {
        corpus_dir(self.provider).join(self.str("file"))
    }

    fn record_text(&self) -> String {
        let path = self.record_path();
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: cannot read the record: {e}", path.display()));
        assert!(!text.trim().is_empty(), "{}: is empty", path.display());
        text
    }

    /// Checks the facts about the record file that need no replay: its line
    /// count, and that the harness version in the manifest is the one in the
    /// record (or is declared as not recorded).
    fn check_record_facts(&self, version_marker: Option<&str>) {
        let text = self.record_text();
        assert_eq!(
            text.lines().count(),
            self.count("lines"),
            "{}: line count of the record",
            self.provider
        );
        let source = self.manifest["harnessVersionSource"]
            .as_str()
            .unwrap_or_else(|| {
                panic!(
                    "{}/manifest.json: needs `harnessVersionSource`",
                    self.provider
                )
            });
        match (version_marker, self.manifest.get("harnessVersion")) {
            (Some(marker), Some(Value::String(version))) => {
                let needle = format!("\"{marker}\":\"{version}\"");
                assert!(
                    text.contains(&needle),
                    "{}: the record does not contain {needle}",
                    self.provider
                );
            }
            // The record carries no harness version, and the owner inferred
            // it from elsewhere (for Pi: the install time); the source says so.
            (None, Some(Value::String(version))) if source.starts_with("inferred") => {
                assert!(
                    !version.is_empty(),
                    "{}: empty `harnessVersion`",
                    self.provider
                )
            }
            (None, Some(Value::Null)) => assert!(
                source.starts_with("not recorded"),
                "{}/manifest.json: a null `harnessVersion` needs a `harnessVersionSource` that \
                 starts with \"not recorded\"",
                self.provider
            ),
            (marker, version) => panic!(
                "{}/manifest.json: `harnessVersion` is {version:?}, but the record {}",
                self.provider,
                match marker {
                    Some(marker) => format!("has a `{marker}` field"),
                    None => "has no version field".to_string(),
                }
            ),
        }
    }

    /// Copies `<provider>/home` into `tmp/home`, checks the copy of the
    /// record is byte-identical, and ages it by [`TRANSCRIPT_AGE`].
    fn stage(&self, tmp: &Path) -> Staged {
        let corpus_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
        let home = super::corpus_support::stage_home(&corpus_root, self.provider, tmp);
        let relative = self.str("file");
        let relative = relative.strip_prefix("home/").unwrap_or_else(|| {
            panic!(
                "{}/manifest.json: `file` must be under home/",
                self.provider
            )
        });
        let record = home.join(relative);
        assert_eq!(
            std::fs::read(&record).unwrap(),
            std::fs::read(self.record_path()).unwrap(),
            "{}: the staged record must be the corpus record, unchanged",
            self.provider
        );
        std::fs::File::options()
            .write(true)
            .open(&record)
            .unwrap()
            .set_modified(SystemTime::now() - TRANSCRIPT_AGE)
            .unwrap();
        Staged { home, record }
    }

    /// Asserts the replayed row against the manifest.
    fn assert_row(&self, sessions: &[Session], provider: SessionProvider) {
        let id = self.str("sessionId");
        let session = sessions.iter().find(|s| s.id == id).unwrap_or_else(|| {
            panic!(
                "{}: session {id} is not listed with a live process; listed: {:?}",
                self.provider,
                sessions.iter().map(|s| &s.id).collect::<Vec<_>>()
            )
        });
        assert_eq!(session.provider, provider, "{}: provider", self.provider);
        assert_eq!(
            session.status,
            self.expected_status(),
            "{}: status of {id} (manifest `expectedStatus`)",
            self.provider
        );
        // A Cursor transcript has no cwd. Without `state.vscdb` the core
        // decodes the folder name against the local file system
        // (`decode_cursor_project_key`), so the path depends on the machine.
        if provider != SessionProvider::Cursor {
            assert_eq!(
                session.project_path,
                self.str("cwd"),
                "{}: project path of {id} (manifest `cwd`)",
                self.provider
            );
        }
    }

    /// Compares what `c9watch list` prints for the replayed rows (the same
    /// `cli::list_output` the command uses, full form, no filter) with
    /// `tests/fixtures/cli-golden/list-<provider>.json` (roadmap M4: a `list`
    /// golden per provider). Replaced before the comparison: the temp dir
    /// (`<ROOT>`), `modified` (the copy's mtime) and, for Cursor, the
    /// machine-dependent project path and name.
    #[cfg(feature = "cli")]
    fn check_list_golden(&self, sessions: Vec<Session>, tmp: &Path) {
        let output =
            crate::cli::list_output(sessions, DetectionDiagnostics::default(), None, None, false);
        let mut normalized = output;
        // macOS temp dirs are reached through a link (/var -> /private/var).
        let canonical = std::fs::canonicalize(tmp).unwrap_or_else(|_| tmp.to_path_buf());
        for root in [canonical, tmp.to_path_buf()] {
            let root = root.display().to_string();
            normalized = normalize_list_output(normalized, &root, self.provider);
        }
        let text = serde_json::to_string_pretty(&normalized).unwrap() + "\n";
        let golden_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli-golden");
        super::corpus_support::check_raw_golden(
            &golden_dir,
            &format!("list-{}", self.provider),
            &text,
        );
    }

    fn assert_hidden(&self, sessions: &[Session]) {
        let id = self.str("sessionId");
        assert!(
            sessions.iter().all(|s| s.id != id),
            "{}: session {id} must not be listed without a live process",
            self.provider
        );
    }

    /// Asserts what `c9watch view` shows for the record: the number of
    /// messages, and the number of tool calls.
    fn assert_conversation(&self, message_types: &[MessageType]) {
        assert_eq!(
            message_types.len(),
            self.count("conversationMessages"),
            "{}: conversation messages (manifest `conversationMessages`)",
            self.provider
        );
        let tool_uses = message_types
            .iter()
            .filter(|kind| **kind == MessageType::ToolUse)
            .count();
        assert_eq!(
            tool_uses,
            self.tool_calls().values().sum::<usize>(),
            "{}: tool calls in the conversation (sum of manifest `toolCalls`)",
            self.provider
        );
    }
}

/// What `c9watch list` prints for a replayed row, with what differs between
/// runs replaced (see [`Corpus::check_list_golden`]).
#[cfg(feature = "cli")]
fn normalize_list_output(value: Value, root: &str, provider: &str) -> Value {
    match value {
        Value::String(s) => Value::String(s.replace(root, "<ROOT>")),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|v| normalize_list_output(v, root, provider))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, v)| {
                    let v = match key.as_str() {
                        // The copy's mtime, set to one minute before the run.
                        "modified" => Value::String("<TIME>".into()),
                        // Decoded from the folder name against this machine's
                        // file system (see `assert_row`).
                        "projectPath" | "sessionName" if provider == "cursor" => {
                            Value::String("<MACHINE>".into())
                        }
                        _ => normalize_list_output(v, root, provider),
                    };
                    (key, v)
                })
                .collect(),
        ),
        other => other,
    }
}

struct Staged {
    home: PathBuf,
    record: PathBuf,
}

fn enrich(detected: Vec<DetectedSession>) -> Vec<Session> {
    enrich_detected_sessions(detected, DetectionDiagnostics::default())
        .unwrap()
        .0
}

/// Open transcripts that the injected agent processes hold.
struct FixedOpenFiles(HashSet<String>);

impl OpenFileProbe for FixedOpenFiles {
    fn scan(&mut self) -> OpenFileEvidence {
        OpenFileEvidence::Open(self.0.clone())
    }
}

struct FixedPiProcesses(HashMap<String, Vec<Option<i64>>>);

impl PiProcessProbe for FixedPiProcesses {
    fn scan(&mut self) -> PiProcessEvidence {
        PiProcessEvidence::Live(self.0.clone())
    }
}

// ── Claude Code ─────────────────────────────────────────────────────

/// `~/.claude/sessions/<pid>.json`, the row a running Claude Code keeps.
fn write_claude_registry(claude_dir: &Path, corpus: &Corpus, start: chrono::DateTime<chrono::Utc>) {
    let sessions = claude_dir.join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(
        sessions.join(format!("{CLAUDE_PID}.json")),
        serde_json::json!({
            "pid": CLAUDE_PID, "sessionId": corpus.str("sessionId"), "cwd": corpus.str("cwd"),
            "startedAt": start.timestamp_millis() + 2000,
            "procStart": start.format("%a %b %e %H:%M:%S %Y").to_string(),
            "pidDomain": "darwin", "kind": "interactive", "entrypoint": "cli",
            "version": corpus.manifest["harnessVersion"], "status": "idle",
        })
        .to_string(),
    )
    .unwrap();
}

fn claude_conversation_types(corpus: &Corpus, home: &Path) -> Vec<MessageType> {
    super::conversation::get_conversation_data_in(
        home,
        corpus.str("sessionId"),
        Some(SessionProvider::ClaudeCode),
        true,
        &mut |_, _| {},
    )
    .unwrap()
    .messages
    .into_iter()
    .map(|m| m.message_type)
    .collect()
}

/// The legacy backend: the status comes from the transcript itself.
#[test]
fn claude_code_record_replays_to_the_expected_status() {
    let corpus = Corpus::load("claude-code");
    corpus.check_record_facts(Some("version"));
    let tmp = tempfile::tempdir().unwrap();
    let staged = corpus.stage(tmp.path());
    let claude_dir = staged.home.join(".claude");
    let start = chrono::Utc::now() - chrono::Duration::seconds(PROCESS_UPTIME_SECS);
    write_claude_registry(&claude_dir, &corpus, start);
    let detect = |processes: &[(u32, PathBuf, u64)]| {
        enrich(super::detector::test_support::detect_with_processes(
            &claude_dir,
            processes,
        ))
    };

    let live = detect(&[(
        CLAUDE_PID,
        PathBuf::from(corpus.str("cwd")),
        start.timestamp() as u64,
    )]);
    corpus.assert_row(&live, SessionProvider::ClaudeCode);
    #[cfg(feature = "cli")]
    corpus.check_list_golden(live, tmp.path());
    corpus.assert_hidden(&detect(&[]));
    corpus.assert_conversation(&claude_conversation_types(&corpus, &staged.home));
}

/// The CLI backend (`claude agents --json`): the status word comes from the
/// injected CLI row, so this checks that the record is matched and listed,
/// not that the record alone decides the status.
#[cfg(unix)]
#[test]
fn claude_code_record_is_listed_by_the_cli_backend() {
    use super::detector_cli::test_support::{fixture_cli, with_process_table};
    let corpus = Corpus::load("claude-code");
    let tmp = tempfile::tempdir().unwrap();
    let staged = corpus.stage(tmp.path());
    let start = chrono::Utc::now() - chrono::Duration::seconds(PROCESS_UPTIME_SECS);
    write_claude_registry(&staged.home.join(".claude"), &corpus, start);
    std::fs::write(
        tmp.path().join("cli-output.json"),
        serde_json::json!([{
            "pid": CLAUDE_PID, "cwd": corpus.str("cwd"), "kind": "interactive",
            "startedAt": start.timestamp_millis() + 2000,
            "sessionId": corpus.str("sessionId"), "status": "idle",
        }])
        .to_string()
            + "\n",
    )
    .unwrap();
    let start_secs = start.timestamp() as u64;
    let detect = |alive: fn(u32) -> bool| {
        let mut source = with_process_table(
            fixture_cli(tmp.path()),
            staged.home.clone(),
            alive,
            move |pids| pids.iter().map(|&pid| (pid, start_secs)).collect(),
        );
        enrich(source.detect().unwrap().0)
    };

    corpus.assert_row(&detect(|_| true), SessionProvider::ClaudeCode);
    // The symlink to the fake CLI already exists for the second run.
    std::fs::remove_file(tmp.path().join("claude-fixture")).unwrap();
    corpus.assert_hidden(&detect(|_| false));
}

// ── Codex ───────────────────────────────────────────────────────────

#[test]
fn codex_record_replays_to_the_expected_status() {
    let corpus = Corpus::load("codex");
    corpus.check_record_facts(Some("cli_version"));
    let tmp = tempfile::tempdir().unwrap();
    let staged = corpus.stage(tmp.path());
    let sessions_root = super::codex_archive::default_sessions_root(&staged.home);
    let rollout = staged
        .record
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let detect = |open: HashSet<String>| {
        let mut source = super::codex::CodexSessionSource::at_root(sessions_root.clone())
            .with_process_probe(Box::new(FixedOpenFiles(open)));
        enrich(source.detect().unwrap().0)
    };

    let live = detect(HashSet::from([rollout]));
    corpus.assert_row(&live, SessionProvider::Codex);
    #[cfg(feature = "cli")]
    corpus.check_list_golden(live, tmp.path());
    corpus.assert_hidden(&detect(HashSet::new()));

    let messages = super::codex::find_codex_conversation_under_with_progress(
        &sessions_root,
        corpus.str("sessionId"),
        true,
        &mut |_, _| {},
    )
    .unwrap();
    let types: Vec<_> = messages.into_iter().map(|m| m.message_type).collect();
    corpus.assert_conversation(&types);
}

/// Codex compresses a rollout it has not written for a week
/// (`rollout_file`). Every reader of past sessions says about it what it
/// said before.
#[test]
fn a_compressed_codex_record_reads_the_same_everywhere() {
    use super::{activity, codex, codex_archive, cost, history, review, rollout_file};
    let corpus = Corpus::load("codex");
    let tmp = tempfile::tempdir().unwrap();
    let staged = corpus.stage(tmp.path());
    let home = staged.home.as_path();
    let id = corpus.str("sessionId");
    let read = || {
        let entries = history::get_history_in(home).unwrap();
        let hits = history::deep_search_under(home, "redacted text 9", false, false).unwrap();
        let costs = cost::codex_cost_records(home);
        assert_eq!((entries.len(), hits.len()), (1, 1));
        assert!(!costs.is_empty());
        let conversation = codex::find_codex_conversation_under_with_progress(
            &codex_archive::default_sessions_root(home),
            id,
            true,
            &mut |_, _| {},
        );
        serde_json::json!({
            "history": entries,
            "search": hits,
            "cost": costs,
            "conversation": conversation.unwrap(),
            "activity": activity::session_activity_in(home, id, SessionProvider::Codex).unwrap(),
            "review": review::session_review_in(home, id, SessionProvider::Codex).unwrap(),
            "ids": super::codex_session_ids(home, &id[..8]),
        })
    };
    let plain = read();
    let compressed = rollout_file::test_support::compress_for_test(&staged.record);
    assert!(compressed.exists() && !staged.record.exists());
    assert_eq!(read(), plain);
}

// ── Cursor ──────────────────────────────────────────────────────────

#[test]
fn cursor_record_replays_to_the_expected_status() {
    let corpus = Corpus::load("cursor");
    corpus.check_record_facts(None);
    let tmp = tempfile::tempdir().unwrap();
    let staged = corpus.stage(tmp.path());
    let projects_root = staged.home.join(".cursor").join("projects");
    let id = corpus.str("sessionId").to_string();
    // The chat store folder of an Agent CLI chat, `chats/<hash>/<id>/`, which
    // the injected process holds open. The core never computes `<hash>`: it
    // lists every folder under `chats/` and keys a chat by `<id>` only
    // (`cli_chat_ids`), so the folder name does not affect the result. The
    // name used here is the md5 of the manifest's cwd, `/Users/dev/project`,
    // which is what Cursor names the folder.
    let chats = staged.home.join(".cursor").join("chats");
    std::fs::create_dir_all(chats.join("9ee4496e04c03ffd37051cea68b03998").join(&id)).unwrap();
    let detect = |open: HashSet<String>| {
        let mut source = super::cursor::CursorSessionSource::at_root(projects_root.clone())
            .with_process_probe(Box::new(FixedOpenFiles(open)), chats.clone());
        enrich(source.detect().unwrap().0)
    };

    let live = detect(HashSet::from([id]));
    corpus.assert_row(&live, SessionProvider::Cursor);
    #[cfg(feature = "cli")]
    corpus.check_list_golden(live, tmp.path());
    corpus.assert_hidden(&detect(HashSet::new()));

    let messages = super::cursor::find_cursor_conversation_under(
        &projects_root,
        corpus.str("sessionId"),
        true,
        &mut |_, _| {},
    )
    .unwrap();
    let types: Vec<_> = messages.into_iter().map(|m| m.message_type).collect();
    corpus.assert_conversation(&types);
}

// ── Pi ──────────────────────────────────────────────────────────────

#[test]
fn pi_record_replays_to_the_expected_status() {
    let corpus = Corpus::load("pi");
    corpus.check_record_facts(None);
    let tmp = tempfile::tempdir().unwrap();
    let staged = corpus.stage(tmp.path());
    let root = super::pi::pi_sessions_root(&staged.home);
    let started_ms = chrono::Utc::now().timestamp_millis() - PROCESS_UPTIME_SECS * 1000;
    let detect = |processes: Vec<Option<i64>>| {
        let live = HashMap::from([(corpus.str("cwd").to_string(), processes)]);
        let mut source = super::pi::PiSessionSource::at_root(root.clone())
            .with_process_probe(Box::new(FixedPiProcesses(live)));
        enrich(source.detect().unwrap().0)
    };

    let live = detect(vec![Some(started_ms)]);
    corpus.assert_row(&live, SessionProvider::Pi);
    #[cfg(feature = "cli")]
    corpus.check_list_golden(live, tmp.path());
    corpus.assert_hidden(&detect(vec![]));

    let messages = super::pi::read_pi_conversation_under_with_tools(
        &staged.home,
        corpus.str("sessionId"),
        true,
    )
    .unwrap();
    let types: Vec<_> = messages.into_iter().map(|m| m.message_type).collect();
    corpus.assert_conversation(&types);
}

// ── OpenCode ────────────────────────────────────────────────────────

/// The OpenCode sample loaded into a database under a temp home and read
/// by the database reader behind `c9watch list` with no server configured
/// (roadmap M8): listed with its status while an `opencode` process runs,
/// not listed without one. Also checks the rows against the manifest and
/// reads the conversation with the function behind `c9watch view`.
#[test]
fn opencode_record_replays_to_the_expected_status() {
    use super::opencode_db::test_support::FixedProcesses;
    use super::opencode_db::{OpencodeDbSource, OpencodeProcesses};
    let corpus = Corpus::load("opencode");
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let (db, shown) = super::opencode_db::database_path(&home);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(&corpus.record_text())
        .expect("opencode.sql must load into an empty SQLite database");
    let count = |table: &str| -> usize {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap() as usize
    };
    let rows = corpus.sample["rows"]
        .as_object()
        .expect("opencode/manifest.json: the sample needs an object `rows`");
    assert_eq!(
        rows.len(),
        3,
        "opencode/manifest.json: `rows` names 3 tables"
    );
    for (table, expected) in rows {
        assert_eq!(
            count(table),
            expected.as_u64().expect("a row count") as usize,
            "opencode: rows in {table}"
        );
    }
    let id = corpus.str("sessionId");
    let (version, last_write): (String, i64) = conn
        .query_row(
            "SELECT version, max(time_updated, coalesce(time_idle, 0), \
             (SELECT max(time_updated) FROM session_message WHERE session_id = ?1)) \
             FROM session_v2 WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap_or_else(|e| panic!("opencode: session {id} is not in session_v2: {e}"));
    assert_eq!(
        Some(version.as_str()),
        corpus.manifest["harnessVersion"].as_str(),
        "opencode: `harnessVersion` is the `version` column of the session row"
    );
    drop(conn);

    // One minute after the last write, with an OpenCode that has run for
    // two hours.
    let now = last_write + TRANSCRIPT_AGE.as_millis() as i64;
    let detect = |processes: OpencodeProcesses| {
        let mut source = OpencodeDbSource::at(
            db.clone(),
            shown.clone(),
            Box::new(FixedProcesses(processes)),
        );
        enrich(source.detect_at(now).unwrap())
    };
    let live = detect(OpencodeProcesses::Live(vec![Some(
        now - PROCESS_UPTIME_SECS * 1000,
    )]));
    corpus.assert_row(&live, SessionProvider::Opencode);
    #[cfg(feature = "cli")]
    corpus.check_list_golden(live, tmp.path());
    corpus.assert_hidden(&detect(OpencodeProcesses::Live(vec![])));

    let messages = super::opencode_db::conversation(
        &db,
        &shown,
        id,
        true,
        &OpencodeProcesses::Live(vec![Some(0)]),
    )
    .unwrap();
    let types: Vec<_> = messages
        .messages
        .into_iter()
        .map(|m| m.message_type)
        .collect();
    corpus.assert_conversation(&types);
}

/// The OpenCode sample is the same session, with the same status, in the
/// two paths that read OpenCode with no server configured: the commands'
/// detection (`c9watch list`, through the adapter) and the app's poll that
/// feeds the Monitor (`DetectorState::detect`). Both use the shared
/// database reader of the provider source owners.
#[test]
fn opencode_record_is_the_same_session_in_list_and_the_monitor() {
    use super::opencode_db::test_support::FixedProcesses;
    use super::opencode_db::{OpencodeDbSource, OpencodeProcesses};
    use super::owners::ProviderSourceOwners;
    let corpus = Corpus::load("opencode");
    assert!(
        !super::opencode::server_configured(),
        "this replay is for OpenCode with no server configured"
    );
    let tmp = tempfile::tempdir().unwrap();
    let (db, shown) = super::opencode_db::database_path(&tmp.path().join("home"));
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(&corpus.record_text()).unwrap();
    let last_write: i64 = conn
        .query_row(
            "SELECT max(time_updated) FROM session_message WHERE session_id = ?1",
            [corpus.str("sessionId")],
            |row| row.get(0),
        )
        .unwrap();
    drop(conn);
    let now = last_write + TRANSCRIPT_AGE.as_millis() as i64;
    let owners = ProviderSourceOwners::from_test_sources(None, None, None).with_opencode_db(
        OpencodeDbSource::at(
            db.clone(),
            shown.clone(),
            Box::new(FixedProcesses(OpencodeProcesses::Live(vec![Some(
                now - PROCESS_UPTIME_SECS * 1000,
            )]))),
        )
        .with_clock(now),
    );

    let listed = enrich(
        super::adapters::adapter(SessionProvider::Opencode)
            .detect_checked(&owners)
            .unwrap()
            .sessions,
    );
    corpus.assert_row(&listed, SessionProvider::Opencode);

    struct NoClaude;
    impl SessionSource for NoClaude {
        fn detect(
            &mut self,
        ) -> Result<(Vec<DetectedSession>, DetectionDiagnostics), super::source::SessionDetectorError>
        {
            Ok((Vec::new(), DetectionDiagnostics::default()))
        }
        fn backend_name(&self) -> &'static str {
            "none"
        }
    }
    let mut monitor =
        super::DetectorState::for_test(Box::new(NoClaude), super::BackendMode::ForceLegacy)
            .with_provider_sources(owners);
    let (polled, _) = monitor.detect().unwrap();
    let polled = enrich(polled);
    corpus.assert_row(&polled, SessionProvider::Opencode);
    let key = |sessions: &[Session]| {
        sessions
            .iter()
            .map(|s| (s.id.clone(), s.status.clone(), s.project_path.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(key(&listed), key(&polled));

    // Finding 3 of the M8 review: while a writer keeps the database
    // locked, the poll keeps the card (stale, never gone) and names the
    // database in its unreadable sources, from the owners it polls.
    let writer = rusqlite::Connection::open(&db).unwrap();
    writer
        .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;")
        .unwrap();
    let (kept, diagnostics) = monitor.detect().unwrap();
    let kept = enrich(kept);
    assert_eq!(key(&kept), key(&polled));
    assert_eq!(
        kept[0].source_health,
        Some(super::source::SourceHealth::Stale)
    );
    // (The test owners have no Codex, Cursor or Pi source: those count as
    // failed here.)
    let opencode_unreadable = |diagnostics: &DetectionDiagnostics| {
        diagnostics
            .unreadable_sources
            .iter()
            .filter(|u| u.provider == SessionProvider::Opencode)
            .map(|u| u.reason.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        opencode_unreadable(&diagnostics),
        [format!(
            "{shown} is locked by another program; c9watch reads it again on the next check."
        )]
    );
    assert!(!monitor
        .failed_providers()
        .contains(&SessionProvider::Opencode));
    drop(writer);
    let (back, diagnostics) = monitor.detect().unwrap();
    assert_eq!(key(&enrich(back)), key(&polled));
    assert!(opencode_unreadable(&diagnostics).is_empty());
}

// ── The corpus as a whole ───────────────────────────────────────────

/// The fields the daily version check (`scripts/harness-drift.mjs`) reads.
#[test]
fn every_manifest_names_its_latest_version_source() {
    for provider in corpus_providers() {
        let corpus = Corpus::load(provider);
        let source = &corpus.manifest["latestVersionSource"];
        let kind = source["type"].as_str().unwrap_or_else(|| {
            panic!("{provider}/manifest.json: needs `latestVersionSource.type`")
        });
        let key = match kind {
            "npm" => "package",
            "cursor-install-script" => "url",
            other => panic!("{provider}/manifest.json: unknown source type {other:?}"),
        };
        assert!(
            source[key].as_str().is_some_and(|value| !value.is_empty()),
            "{provider}/manifest.json: `latestVersionSource.{key}` is missing"
        );
        assert!(
            matches!(
                corpus.manifest.get("harnessVersion"),
                Some(Value::String(_) | Value::Null)
            ),
            "{provider}/manifest.json: `harnessVersion` must be a string or null"
        );
    }
}
