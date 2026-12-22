//! Golden tests for the in-process detection commands (C1a-36): `list`,
//! `status`, `watch` and `wait` print what they printed before the
//! CLI became an engine client. An engine build runs them with `--direct`;
//! any other build (the release CLI) runs them as they are. Both compare
//! against the same fixtures in `core/tests/fixtures/cli-golden/`.
//!
//! Each run uses a temp HOME and a PATH of a stand-in `claude` (never the
//! real one) whose `agents --json` lists one session on a live `sleep`.
//! `UPDATE_GOLDEN=1` rewrites the fixtures. `self` is left out: its
//! output depends on whether the test runs under a Claude Code process.
//!
//! `activity` is different: its golden files are the raw JSON the command
//! prints with `--pretty` for the corpus records in `core/tests/corpus/`,
//! compared byte for byte with nothing normalized (see [`activity_case`]).

#![cfg(unix)]

#[path = "../core/tests/support/corpus.rs"]
mod corpus_support;

use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_c9watch");
const SID: &str = "11111111-2222-3333-4444-555555555555";

/// `--version` gets a version CLI detection accepts, `agents --json` prints
/// `agents.json` next to the script, and anything else fails.
const FAKE_CLAUDE: &str = r#"#!/bin/sh
case "$1" in
  --version) echo "2.1.312 (Claude Code)"; exit 0 ;;
  agents) cat "$(dirname "$0")/agents.json"; exit 0 ;;
esac
exit 1
"#;

struct Golden {
    _dir: tempfile::TempDir,
    root: PathBuf,
    sleeper: Child,
}

impl Golden {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        for d in ["h", "bin", "work/proj"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let claude = root.join("bin/claude");
        std::fs::write(&claude, FAKE_CLAUDE).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sleeper = Command::new("sleep").arg("300").spawn().unwrap();
        // A start time at or after the process's own keeps the pid-reuse
        // check quiet.
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
            + 1000;
        let agents = serde_json::json!([{
            "pid": sleeper.id(),
            "cwd": root.join("work/proj"),
            "kind": "interactive",
            "startedAt": now_ms,
            "sessionId": SID,
            "name": "golden",
            "status": "busy",
        }]);
        std::fs::write(root.join("bin/agents.json"), agents.to_string()).unwrap();
        Golden {
            _dir: dir,
            root,
            sleeper,
        }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args)
            .env_clear()
            .env("HOME", self.root.join("h"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("bin").display()),
            )
            .env("C9WATCH_ENGINE_HOME", self.root.join("e"))
            .current_dir(&self.root)
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    /// Replace what differs between runs: the temp root, pids and times.
    fn normalize(&self, v: Value) -> Value {
        let root = self.root.display().to_string();
        match v {
            Value::String(s) => Value::String(s.replace(&root, "<ROOT>")),
            Value::Array(a) => Value::Array(a.into_iter().map(|x| self.normalize(x)).collect()),
            Value::Object(o) => Value::Object(
                o.into_iter()
                    .map(|(k, x)| {
                        let x = match k.as_str() {
                            "pid" => Value::String("<PID>".into()),
                            "modified" | "timestamp" => Value::String("<TIME>".into()),
                            _ => self.normalize(x),
                        };
                        (k, x)
                    })
                    .collect(),
            ),
            other => other,
        }
    }

    /// One command's result as `{"exit", "stdout", "stderr"}`, each stream
    /// parsed as JSON lines.
    fn result(&self, out: &Output) -> Value {
        let lines = |b: &[u8]| -> Value {
            String::from_utf8_lossy(b)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    self.normalize(
                        serde_json::from_str(l).unwrap_or_else(|_| Value::String(l.to_string())),
                    )
                })
                .collect()
        };
        serde_json::json!({
            "exit": out.status.code(),
            "stdout": lines(&out.stdout),
            "stderr": lines(&out.stderr),
        })
    }

    /// The engine home stays untouched: `--direct` never starts an engine.
    fn assert_no_engine(&self) {
        assert!(
            !self.root.join("e").exists(),
            "a direct command touched the engine home"
        );
    }
}

impl Drop for Golden {
    fn drop(&mut self) {
        let _ = self.sleeper.kill();
        let _ = self.sleeper.wait();
    }
}

fn check(name: &str, got: &Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("core/tests/fixtures/cli-golden")
        .join(format!("{}.json", name));
    let text = serde_json::to_string_pretty(got).unwrap() + "\n";
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "missing golden {:?} ({}); run with UPDATE_GOLDEN=1",
            path, e
        )
    });
    assert_eq!(text, want, "golden {} differs", name);
}

#[test]
fn list_status_and_wait_match_the_golden_output() {
    let g = Golden::new();
    // `list.json` is the printed object itself (normalized), so the roadmap
    // check `jq '.schema == 1'` reads the output; exit code and stderr are
    // asserted here instead of being stored.
    let out = g.run(&["list"]);
    let result = g.result(&out);
    assert_eq!(result["exit"], 0, "list: {result}");
    assert_eq!(result["stderr"], serde_json::json!([]), "list: {result}");
    assert_eq!(result["stdout"].as_array().map(Vec::len), Some(1));
    check("list", &result["stdout"][0]);

    let cases: &[(&str, &[&str])] = &[
        ("list-compact", &["list", "--compact"]),
        ("list-status-match", &["list", "--status", "connecting"]),
        ("list-status-none", &["list", "--status", "Working"]),
        // `list-status-none`: a valid status no live session has (the
        // stand-in session is Connecting), so an empty list with exit 0.
        // A status name that is not one of the four is a usage error
        // (exit 2, text naming the four values), not an empty list.
        (
            "list-status-unknown",
            &["list", "--status", "NeedsPermission"],
        ),
        (
            "list-project-none",
            &["list", "--project", "no-such-project"],
        ),
        ("status", &["status"]),
        ("status-project", &["status", "--project", "proj"]),
        (
            "wait-done",
            &["wait", "1111", "--until", "done", "--timeout", "30"],
        ),
        (
            "wait-missing",
            &["wait", "9999", "--until", "done", "--timeout", "30"],
        ),
    ];
    for (name, args) in cases {
        let out = g.run(args);
        check(name, &g.result(&out));
    }
    g.assert_no_engine();
}

/// An `--alert-*` flag out of its bounds is a usage error (contract v1):
/// exit 2, the argument parser's text on stderr, nothing on stdout.
#[test]
fn watch_alert_flags_out_of_bounds_are_usage_errors() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [
        &["watch", "--alert-stalled", "0"][..],
        &["watch", "--alert-waiting", "1441"],
        &["watch", "--alert-cost", "0"],
    ] {
        let out = run_in_home(tmp.path(), args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(out.stdout, b"", "{args:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(args[1]), "{args:?}: {stderr}");
        assert!(
            serde_json::from_str::<Value>(&stderr).is_err(),
            "not a JSON error"
        );
    }
}

#[test]
fn watch_matches_the_golden_output() {
    let g = Golden::new();
    let mut child = g
        .cmd(&["watch", "--compact"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let line = rx.recv_timeout(Duration::from_secs(60));
    let _ = child.kill();
    let _ = child.wait();
    let line = line.expect("watch printed no line in 60 s");
    let got = g.normalize(serde_json::from_str(&line).unwrap());
    check("watch-started", &got);
    g.assert_no_engine();
}

/// Runs `c9watch activity <provider_key>:<corpus session> --pretty` (and
/// `--compact` when asked) with HOME set to a copy of the provider's corpus
/// `home`, and compares stdout with `core/tests/fixtures/cli-golden/<golden>.json`
/// byte for byte. Timestamps are not normalized: the records are fixed, so
/// the output is too. Returns stdout.
///
/// The command must write nothing: the copied home is the same, file for
/// file and byte for byte, before and after (no `~/.codex` cache file, no
/// new directory).
///
/// The core's unit tests compare `session_activity_in` with the uncompacted
/// files (`session::activity::test_support::assert_matches_golden`).
fn activity_case(corpus_dir: &str, provider_key: &str, golden: &str, compact: bool) -> String {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let corpus_root = manifest_dir.join("core/tests/corpus");
    let tmp = tempfile::tempdir().unwrap();
    let home = corpus_support::stage_home(&corpus_root, corpus_dir, tmp.path());
    let id = corpus_support::sample_session_id(&corpus_root, corpus_dir);
    let key = format!("{provider_key}:{id}");
    let before = corpus_support::tree_snapshot(&home);
    let mut args = vec!["activity", key.as_str(), "--pretty"];
    if compact {
        args.push("--compact");
    }
    let out = Command::new(BIN)
        .args(&args)
        .env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("C9WATCH_ENGINE_HOME", tmp.path().join("e"))
        .current_dir(tmp.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "activity {key}: {stderr}");
    assert_eq!(stderr, "", "activity {key} wrote to stderr");
    let stdout = String::from_utf8(out.stdout).unwrap();
    corpus_support::check_raw_golden(
        &manifest_dir.join("core/tests/fixtures/cli-golden"),
        golden,
        &stdout,
    );
    assert!(
        !tmp.path().join("e").exists(),
        "activity touched the engine home"
    );
    assert!(
        corpus_support::tree_snapshot(&home) == before,
        "activity {key} changed the home directory"
    );
    assert!(!home.join(".codex/c9watch-archive-cache.json").exists());
    stdout
}

#[test]
fn activity_claude_code_matches_the_golden_output() {
    activity_case("claude-code", "claudeCode", "activity-claude-code", false);
}

#[test]
fn activity_codex_matches_the_golden_output() {
    activity_case("codex", "codex", "activity-codex", false);
}

/// `--compact` prints no conversation content: no command text and no
/// subagent description. Everything else is the uncompacted output.
#[test]
fn activity_compact_matches_the_golden_output_and_has_no_command_text() {
    let cases = [
        ("claude-code", "claudeCode", "activity-claude-code"),
        ("codex", "codex", "activity-codex"),
    ];
    for (corpus_dir, provider_key, golden) in cases {
        let full = activity_case(corpus_dir, provider_key, golden, false);
        let compact = activity_case(corpus_dir, provider_key, &format!("{golden}-compact"), true);
        assert!(!compact.contains("\"command\":"), "{golden}: {compact}");
        assert!(!compact.contains("\"description\":"), "{golden}: {compact}");
        assert!(!compact.contains("\"truncated\":"), "{golden}: {compact}");
        assert!(!compact.contains("\"target\":"), "{golden}: {compact}");
        // The command texts of the full output are all gone.
        let full_value: Value = serde_json::from_str(&full).unwrap();
        for event in full_value["events"].as_array().unwrap() {
            if let Some(text) = event["command"].as_str() {
                assert!(!compact.contains(text), "{golden}: {text}");
            }
        }
        // Without the command fields, the two are the same.
        let mut stripped = full_value.clone();
        for event in stripped["events"].as_array_mut().unwrap() {
            let event = event.as_object_mut().unwrap();
            event.remove("command");
            event.remove("truncated");
            event.remove("description");
            event.remove("target");
        }
        assert_eq!(
            serde_json::from_str::<Value>(&compact).unwrap(),
            stripped,
            "{golden}"
        );
    }
}

/// A provider without an activity extractor is an error with exit code 1,
/// not an empty timeline.
#[test]
fn activity_for_an_unsupported_provider_exits_1() {
    let tmp = tempfile::tempdir().unwrap();
    let out = Command::new(BIN)
        .args(["activity", "cursor:00000000-0000-4000-8000-000000030001"])
        .env_clear()
        .env("HOME", tmp.path())
        .env("PATH", "/usr/bin:/bin")
        .current_dir(tmp.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    let stderr: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(
        stderr["error"],
        "activity is not supported for Cursor sessions (supported: Claude Code, Codex)"
    );
    // Nothing was created in the home directory.
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 0);
}

// ── Doctor (M2) ─────────────────────────────────────────────────────

/// Writes an executable `#!/bin/sh` script `name` into `bin` that prints
/// `version_line` for `--version` and fails for anything else. Only these
/// stand-ins are on PATH: no real harness binary is ever run.
fn fake_harness(bin: &Path, name: &str, version_line: &str) {
    let path = bin.join(name);
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ] && [ $# -eq 1 ]; then echo \"{version_line}\"; exit 0; fi\necho \"$*\" >> \"$(dirname \"$0\")/unexpected-args\"\nexit 1\n"
    );
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// `doctor` on a home with every corpus sample: the four `home` trees, and
/// an OpenCode 2 database built from `opencode.sql` with no server
/// configured. PATH holds stand-ins for `claude` (2.1.329, the verified
/// version), `codex` (0.172.0, one minor version past the verified 0.171.0)
/// and `pi` (1.3.0); Cursor and OpenCode have no binary (OpenCode's version
/// is read from its database since M8, so it is verified). Compared byte
/// for byte with `doctor.json`; the home is unchanged afterwards (the
/// database is opened read-only).
#[test]
fn doctor_matches_the_golden_output() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let corpus_root = manifest_dir.join("core/tests/corpus");
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    for dir in ["claude-code", "codex", "cursor", "pi"] {
        corpus_support::copy_tree(&corpus_root.join(dir).join("home"), &home);
    }
    let db = home.join(".local/share/opencode/opencode.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let sql = std::fs::read_to_string(corpus_root.join("opencode/opencode.sql")).unwrap();
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch(&sql)
        .unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    fake_harness(&bin, "claude", "2.1.329 (Claude Code)");
    fake_harness(&bin, "codex", "codex-cli 0.172.0");
    fake_harness(&bin, "pi", "1.3.0");
    let before = corpus_support::tree_snapshot(&home);

    let out = Command::new(BIN)
        .args(["doctor", "--pretty"])
        .env_clear()
        .env("HOME", &home)
        .env("PATH", &bin)
        .env("C9WATCH_ENGINE_HOME", tmp.path().join("e"))
        .current_dir(tmp.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "doctor: {stderr}");
    assert_eq!(stderr, "");
    let stdout = String::from_utf8(out.stdout).unwrap();
    corpus_support::check_raw_golden(
        &manifest_dir.join("core/tests/fixtures/cli-golden"),
        "doctor",
        &stdout,
    );
    assert!(
        !bin.join("unexpected-args").exists(),
        "a harness was run with more than --version"
    );
    assert!(
        corpus_support::tree_snapshot(&home) == before,
        "doctor changed the home directory"
    );

    // The roadmap's first-layer check, on the same output.
    let report: Value = serde_json::from_str(&stdout).unwrap();
    let providers = report["providers"].as_array().unwrap();
    assert!(providers.len() >= 5);
    let mut keys: Vec<&str> = providers
        .iter()
        .map(|p| p["provider"].as_str().unwrap())
        .collect();
    // `dedup` drops only adjacent repeats: sort first.
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), providers.len());
    for p in providers {
        assert!(p["verifiedVersion"].is_string());
        assert!(["verified", "unverified", "unreadable", "notInstalled"]
            .contains(&p["state"].as_str().unwrap()));
    }
    let state =
        |key: &str| providers.iter().find(|p| p["provider"] == key).unwrap()["state"].clone();
    assert_eq!(state("claudeCode"), "verified");
    assert_eq!(state("codex"), "unverified");
    assert_eq!(state("cursor"), "unverified");
    assert_eq!(state("pi"), "verified");
    assert_eq!(state("opencode"), "verified");
}

// ── Contract v1 (roadmap M4) ────────────────────────────────────────

/// The four file-based corpus homes merged into one (their session ids do
/// not collide), with every file's mtime set to one fixed time so that
/// `history`, `search` and `cost` print the same thing on every run. The
/// records' content is not changed.
fn merged_corpus_home(tmp: &Path) -> PathBuf {
    let corpus_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("core/tests/corpus");
    let home = tmp.join("home");
    for provider in ["claude-code", "codex", "cursor", "pi"] {
        corpus_support::copy_tree(&corpus_root.join(provider).join("home"), &home);
    }
    // 2026-01-01T00:00:00Z
    let fixed = std::time::UNIX_EPOCH + Duration::from_secs(1_767_225_600);
    let mut pending = vec![home.clone()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                std::fs::File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(fixed)
                    .unwrap();
            }
        }
    }
    home
}

/// Runs the CLI-only binary with `HOME` set to `home` and no `claude` on PATH.
fn run_in_home(home: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("C9WATCH_ENGINE_HOME", home.join("engine-home"))
        .current_dir(home)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// `{"exit", "stdout", "stderr"}` of one run, each stream as JSON values,
/// with `root` replaced by `<ROOT>` and nothing else changed.
fn raw_result(out: &Output, root: &Path) -> Value {
    let root = root.display().to_string();
    let values = |b: &[u8]| -> Value {
        let text = String::from_utf8_lossy(b).replace(&root, "<ROOT>");
        let mut values = Vec::new();
        let mut stream = serde_json::Deserializer::from_str(&text).into_iter::<Value>();
        while let Some(next) = stream.next() {
            match next {
                Ok(value) => values.push(value),
                Err(_) => {
                    // Not JSON (a usage error from the argument parser):
                    // keep the rest as text lines.
                    let rest = &text[stream.byte_offset()..];
                    values.extend(
                        rest.lines()
                            .filter(|l| !l.trim().is_empty())
                            .map(|l| Value::String(l.to_string())),
                    );
                    break;
                }
            }
        }
        Value::Array(values)
    };
    serde_json::json!({
        "exit": out.status.code(),
        "stdout": cursor_paths_replaced(values(&out.stdout)),
        "stderr": values(&out.stderr),
    })
}

/// The Cursor transcript has no cwd: the core decodes the project folder
/// name against this machine's file system, so the project fields of a
/// Cursor row differ between machines (see `tests/corpus/README.md`).
fn cursor_paths_replaced(value: Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.into_iter().map(cursor_paths_replaced).collect()),
        Value::Object(map) => {
            let cursor = map.get("provider").and_then(Value::as_str) == Some("cursor");
            Value::Object(
                map.into_iter()
                    .map(|(k, v)| match k.as_str() {
                        "project" | "projectName" | "projectPath" if cursor => {
                            (k, Value::String("<MACHINE>".into()))
                        }
                        _ => (k, cursor_paths_replaced(v)),
                    })
                    .collect(),
            )
        }
        other => other,
    }
}

const CLAUDE_SAMPLE: &str = "claudeCode:00000000-0000-4000-8000-000000000001";
const CODEX_SAMPLE: &str = "codex:00000000-0000-7000-8000-000000010001";
const PI_SAMPLE: &str = "pi:00000000-0000-7000-8000-000000020001";

/// The read commands on the corpus records: each output is compared with a
/// golden file, and `core/src/cli/contract.rs` validates every golden
/// against its schema in `docs/schema/`.
#[test]
fn corpus_commands_match_the_golden_output() {
    let tmp = tempfile::tempdir().unwrap();
    let home = merged_corpus_home(tmp.path());
    // A task list built here (no tasks are in the corpus records).
    let tasks = home.join(".claude/tasks/00000000-0000-4000-8000-000000000001");
    std::fs::create_dir_all(&tasks).unwrap();
    std::fs::write(
        tasks.join("1.json"),
        r#"{"id":"1","subject":"synthetic task","status":"in_progress","blocks":[],"blockedBy":[]}"#,
    )
    .unwrap();
    let cases: &[(&str, &[&str])] = &[
        ("history", &["history"]),
        ("history-envelope", &["history", "--envelope"]),
        ("search", &["search", "redacted", "-n", "3"]),
        ("view-claude-code", &["view", CLAUDE_SAMPLE, "--last", "3"]),
        ("view-codex", &["view", CODEX_SAMPLE, "--last", "3"]),
        ("tasks", &["tasks", CLAUDE_SAMPLE]),
        ("cost-daily", &["cost", "--daily"]),
        ("cost-daily-envelope", &["cost", "--daily", "--envelope"]),
        ("cost-weekly-envelope", &["cost", "--weekly", "--envelope"]),
        ("cost-session", &["cost", "--session", PI_SAMPLE]),
        ("stop-not-claude-code", &["stop", CODEX_SAMPLE]),
        (
            "activity-claude-code-since",
            &["activity", CLAUDE_SAMPLE, "--since", "2026-01-01T00:05:00Z"],
        ),
        ("open-no-live-session", &["open", CLAUDE_SAMPLE]),
        (
            "rename-not-claude-code",
            &["rename", CODEX_SAMPLE, "A title"],
        ),
        (
            "rename-claude-code",
            &["rename", CLAUDE_SAMPLE, "  Synthetic title "],
        ),
    ];
    for (name, args) in cases {
        let out = run_in_home(&home, args);
        check(name, &raw_result(&out, tmp.path()));
    }
    // `rename` wrote Claude Code's own title record into the transcript.
    let mut titled = false;
    let mut dirs = vec![home.join(".claude/projects")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if std::fs::read_to_string(&path)
                .is_ok_and(|text| text.contains("\"customTitle\":\"Synthetic title\""))
            {
                titled = true;
            }
        }
    }
    assert!(titled, "no custom-title record after rename");

    // `usage` with no harness signed in: every provider is listed, each
    // with a message and no windows (the messages name paths that differ
    // by platform, so there is no golden).
    let out = run_in_home(&home, &["usage"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let usage: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(usage["schema"], 1);
    let providers: Vec<&str> = usage["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            assert_eq!(p["windows"], serde_json::json!([]), "{p}");
            assert!(p["message"].is_string(), "{p}");
            p["provider"].as_str().unwrap()
        })
        .collect();
    assert_eq!(providers, ["claudeCode", "codex", "cursor"]);
}

/// Scripts written before contract v1 keep working: `history` and
/// `cost --daily`/`--weekly` still print a bare array (`history | jq '.[]'`),
/// and `--envelope` holds the same items.
#[test]
fn array_outputs_stay_arrays_and_envelope_is_opt_in() {
    let tmp = tempfile::tempdir().unwrap();
    let home = merged_corpus_home(tmp.path());
    for args in [
        &["history"][..],
        &["cost", "--daily"],
        &["cost", "--weekly"],
    ] {
        let bare: Value = serde_json::from_slice(&run_in_home(&home, args).stdout).unwrap();
        let items = bare
            .as_array()
            .unwrap_or_else(|| panic!("{args:?}: {bare}"));
        assert!(!items.is_empty(), "{args:?}");
        let mut with = args.to_vec();
        with.push("--envelope");
        let wrapped: Value = serde_json::from_slice(&run_in_home(&home, &with).stdout).unwrap();
        assert_eq!(wrapped["schema"], 1, "{with:?}");
        assert_eq!(&wrapped["items"], &bare, "{with:?}");
        assert_eq!(wrapped.as_object().unwrap().len(), 2, "{with:?}");
    }
}

/// `c9watch schema <name>` prints `docs/schema/<name>.schema.json` byte for
/// byte, for every file in that folder, and an unknown name is a usage error.
#[test]
fn schema_prints_every_schema_file() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/schema");
    let tmp = tempfile::tempdir().unwrap();
    let mut names = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        let name = file
            .strip_suffix(".schema.json")
            .unwrap_or_else(|| panic!("{file}: not a .schema.json file"))
            .to_string();
        let out = run_in_home(tmp.path(), &["schema", &name]);
        assert_eq!(out.status.code(), Some(0), "schema {name}");
        assert_eq!(out.stderr, b"", "schema {name}");
        assert_eq!(
            out.stdout,
            std::fs::read(&path).unwrap(),
            "schema {name} differs from {file}"
        );
        names.push(name);
    }
    // Every command that prints JSON has a schema.
    for command in [
        "list", "status", "self", "view", "history", "search", "stop", "watch", "wait", "tasks",
        "activity", "cost", "index", "tree", "doctor", "usage", "open", "rename",
    ] {
        assert!(
            names.iter().any(|n| n == command),
            "no schema for {command}"
        );
    }
    let out = run_in_home(tmp.path(), &["schema", "no-such-command"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(out.stdout, b"");
}

/// `scripts/examples/wait-for-turn.sh` (the example of
/// `docs/cli-contract.md`) runs against this binary: the live stand-in
/// session is not working, so `wait --until done` is met at once. Skipped
/// when `jq` is not installed.
#[test]
fn example_wait_script_runs() {
    let Some(jq_dir) = ["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"]
        .into_iter()
        .find(|dir| Path::new(dir).join("jq").exists())
    else {
        eprintln!("jq is not installed: example_wait_script_runs skipped");
        return;
    };
    let g = Golden::new();
    std::os::unix::fs::symlink(BIN, g.root.join("bin/c9watch")).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/examples/wait-for-turn.sh");
    // The environment of `Golden::cmd`, with jq on PATH.
    let run = |session: &str| {
        Command::new("/bin/sh")
            .arg(&script)
            .args([session, "30"])
            .env_clear()
            .env("HOME", g.root.join("h"))
            .env(
                "PATH",
                format!("{}:{jq_dir}:/usr/bin:/bin", g.root.join("bin").display()),
            )
            .env("C9WATCH_ENGINE_HOME", g.root.join("e"))
            .current_dir(&g.root)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };
    let out = run("1111");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        stdout,
        format!("claudeCode:{SID} is Connecting\nno activity record for claudeCode:{SID}\n")
    );
    let out = run("9999");
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(out.stdout, b"");
}

/// An unknown first argument is a usage error with exit code 2. (This is the
/// CLI-only binary; the GUI build's choice between app and CLI is the unit
/// test `cli::dispatch_tests::unknown_subcommand_exits_nonzero`.)
#[test]
fn unknown_subcommand_is_a_usage_error() {
    let tmp = tempfile::tempdir().unwrap();
    for args in [&["frobnicate"][..], &["lsit", "--compact"], &[""]] {
        let out = run_in_home(tmp.path(), args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(out.stdout, b"", "{args:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("unrecognized subcommand"),
            "{args:?}: {stderr}"
        );
    }
}

// ── Local index (M14) ───────────────────────────────────────────────

use c9watch_lib::session::local_index::{
    index_path_in, CostDayInput, IndexTitle, LocalIndex, SessionMetaInput, SourceRef, TitleSource,
};
use c9watch_lib::session::{activity::ActivitySummary, SessionIdentity, SessionProvider};

const GONE_ID: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const KEPT_ID: &str = "bbbbbbbb-0000-4000-8000-000000000002";

/// A temp HOME and data directory for the `index` commands. The binary
/// gets only these (`env_clear`), so `dirs::data_dir()` resolves under the
/// temp root on every platform: `$XDG_DATA_HOME` on Linux,
/// `$HOME/Library/Application Support` on macOS.
struct IndexHome {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl IndexHome {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        std::fs::create_dir_all(root.join("h")).unwrap();
        IndexHome { _dir: dir, root }
    }

    fn home(&self) -> PathBuf {
        self.root.join("h")
    }

    /// Where the binary looks for the index under this temp root.
    fn index_path(&self) -> PathBuf {
        let data_dir = if cfg!(target_os = "macos") {
            self.home().join("Library/Application Support")
        } else {
            self.root.join("xdg")
        };
        index_path_in(&data_dir)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(BIN)
            .args(args)
            .env_clear()
            .env("HOME", self.home())
            .env("XDG_DATA_HOME", self.root.join("xdg"))
            .env("PATH", "/usr/bin:/bin")
            .env("C9WATCH_ENGINE_HOME", self.root.join("e"))
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// `{"exit", "stdout", "stderr"}` with the index path shown as
    /// `<INDEX>`, the rest of the temp root as `<ROOT>` and the history
    /// timestamps as `<TIME>`.
    fn result(&self, out: &Output) -> Value {
        let index = self.index_path().display().to_string();
        let root = self.root.display().to_string();
        fn walk(v: Value, index: &str, root: &str) -> Value {
            match v {
                Value::String(s) => {
                    Value::String(s.replace(index, "<INDEX>").replace(root, "<ROOT>"))
                }
                Value::Array(a) => {
                    Value::Array(a.into_iter().map(|x| walk(x, index, root)).collect())
                }
                Value::Object(o) => Value::Object(
                    o.into_iter()
                        .map(|(k, x)| {
                            let x = match k.as_str() {
                                "timestamp" if x.is_u64() => Value::String("<TIME>".into()),
                                _ => walk(x, index, root),
                            };
                            (k, x)
                        })
                        .collect(),
                ),
                other => other,
            }
        }
        let lines = |b: &[u8]| -> Value {
            String::from_utf8_lossy(b)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    walk(
                        serde_json::from_str(l).unwrap_or_else(|_| Value::String(l.to_string())),
                        &index,
                        &root,
                    )
                })
                .collect()
        };
        let stdout = String::from_utf8_lossy(&out.stdout);
        // `--pretty` output is one JSON document over many lines.
        let stdout = match serde_json::from_str::<Value>(&stdout) {
            Ok(value) => Value::Array(vec![walk(value, &index, &root)]),
            Err(_) => lines(&out.stdout),
        };
        serde_json::json!({
            "exit": out.status.code(),
            "stdout": stdout,
            "stderr": lines(&out.stderr),
        })
    }

    /// Index one Claude Code session as an import would, then delete its
    /// transcript and mark it gone; and one Codex session marked gone whose
    /// file is still there (it must not come back).
    fn import_then_delete(&self) {
        let transcript = self
            .home()
            .join(".claude/projects/-work-app")
            .join(format!("{GONE_ID}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        let kept = self.home().join("elsewhere/rollout-kept.jsonl");
        std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
        std::fs::write(&kept, "{}\n").unwrap();

        let mut index = LocalIndex::open(&self.index_path()).unwrap();
        let gone = SessionIdentity::new(SessionProvider::ClaudeCode, GONE_ID);
        let input = SessionMetaInput {
            project: Some("/work/app".into()),
            project_name: Some("app".into()),
            surface: Some("cli".into()),
            agent_kind: Some("root".into()),
            // `None`: the title policy stores no title, so the gone rows
            // in the goldens have none.
            title: IndexTitle::new("Release prep", TitleSource::Custom),
            started_ms: Some(1_762_077_000_000),
            last_activity_ms: Some(1_762_077_600_000),
            source: SourceRef::stat(&transcript),
            ..SessionMetaInput::new(gone.clone())
        };
        index.upsert_session(&input, 1).unwrap();
        let day = CostDayInput {
            date: "2025-11-02".into(),
            model: "claude-sonnet-4-5".into(),
            timestamp: "2025-11-02T09:50:00Z".into(),
            cost: 1.25,
            cost_available: true,
            input_tokens: 1000,
            cached_input_tokens: 200,
            output_tokens: 300,
            reasoning_output_tokens: 0,
            total_tokens: 1300,
            counting: 2,
        };
        index.merge_cost_days(&gone, &[day], 1).unwrap();
        let summary = ActivitySummary {
            started_at: Some("2025-11-02T09:50:00Z".into()),
            ended_at: Some("2025-11-02T10:00:00Z".into()),
            turns: 2,
            files_changed: vec!["/work/app/src/main.rs".into()],
            file_edits: 3,
            commands: 4,
            active_ms: 120_000,
            ..ActivitySummary::default()
        };
        index.set_activity(&gone, &summary, "fp", 1).unwrap();

        let kept_id = SessionIdentity::new(SessionProvider::Codex, KEPT_ID);
        let kept_input = SessionMetaInput {
            project: Some("/work/other".into()),
            last_activity_ms: Some(1_762_077_600_000),
            source: SourceRef::stat(&kept),
            ..SessionMetaInput::new(kept_id.clone())
        };
        index.upsert_session(&kept_input, 1).unwrap();

        std::fs::remove_file(&transcript).unwrap();
        index.mark_source_gone(&gone, 2).unwrap();
        index.mark_source_gone(&kept_id, 2).unwrap();
    }

    /// What a write would change: the database bytes, and the WAL's bytes
    /// (empty or absent when nothing was written since the last
    /// checkpoint). A read-only SQLite handle may create an empty `-wal`
    /// and a `-shm` next to a WAL database; that is not a write.
    fn index_files(&self) -> (Vec<u8>, Vec<u8>) {
        let path = self.index_path();
        let wal = PathBuf::from(format!("{}-wal", path.display()));
        (
            std::fs::read(&path).unwrap(),
            std::fs::read(wal).unwrap_or_default(),
        )
    }
}

/// The user's real index, which no test may create.
fn real_index_state() -> Option<std::time::SystemTime> {
    c9watch_lib::session::local_index::default_index_path()
        .and_then(|path| std::fs::metadata(path).ok())
        .and_then(|m| m.modified().ok())
}

#[test]
fn index_status_and_clear_without_yes_create_nothing() {
    let real_before = real_index_state();
    let h = IndexHome::new();
    for (name, args) in [
        ("index-status-missing", &["index", "status"][..]),
        ("index-clear-without-yes", &["index", "clear"][..]),
    ] {
        let out = h.run(args);
        check(name, &h.result(&out));
    }
    assert!(!h.index_path().exists(), "a read created the index");
    assert!(
        !h.index_path().parent().unwrap().exists(),
        "a read created the data directory"
    );

    // With an index: `clear` without --yes leaves it as it was.
    h.import_then_delete();
    let before = h.index_files();
    let out = h.run(&["index", "clear"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(h.index_files(), before);
    let status: Value = serde_json::from_slice(&h.run(&["index", "status"]).stdout).unwrap();
    assert_eq!(status["exists"], true);
    assert_eq!(status["sessions"], 2);
    assert_eq!(status["goneSessions"], 2);
    assert_eq!(status["readOnly"], false);

    let out = h.run(&["index", "clear", "--yes"]);
    assert_eq!(out.status.code(), Some(0));
    let cleared: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(cleared["removed"], 2);
    let status: Value = serde_json::from_slice(&h.run(&["index", "status"]).stdout).unwrap();
    assert_eq!(status["sessions"], 0);

    assert!(!h.root.join("e").exists(), "index touched the engine home");
    if real_before.is_none() {
        assert_eq!(real_index_state(), None, "a test created the real index");
    }
}

/// The object outputs of `index` (contract v1): `status` of an index, `clear
/// --yes`, and `update` on an empty home (so the counts do not depend on
/// the clock against the retention). `fileBytes` depends on the SQLite
/// build and is set to 0 before the comparison.
#[test]
fn index_outputs_match_the_golden_output() {
    let real_before = real_index_state();
    let h = IndexHome::new();
    h.import_then_delete();
    let mut status = h.result(&h.run(&["index", "status"]));
    assert!(status["stdout"][0]["fileBytes"].as_u64().unwrap() > 0);
    status["stdout"][0]["fileBytes"] = Value::from(0);
    check("index-status", &status);
    check(
        "index-clear",
        &h.result(&h.run(&["index", "clear", "--yes"])),
    );

    let empty = IndexHome::new();
    check(
        "index-update",
        &empty.result(&empty.run(&["index", "update"])),
    );
    assert!(empty.index_path().exists());
    if real_before.is_none() {
        assert_eq!(real_index_state(), None, "a test created the real index");
    }
}

/// After an import and the deletion of the transcript, `history`, `cost`
/// and `activity` still show the session, marked `sourceGone`, and never
/// write the index.
#[test]
fn a_deleted_session_survives_in_history_cost_and_activity() {
    let real_before = real_index_state();
    let h = IndexHome::new();
    h.import_then_delete();
    let before = h.index_files();
    let gone_key = format!("claudeCode:{GONE_ID}");
    let kept_key = format!("codex:{KEPT_ID}");
    let cases: [(&str, Vec<&str>); 4] = [
        ("index-gone-history", vec!["history"]),
        ("index-gone-cost", vec!["cost"]),
        (
            "index-gone-cost-session",
            vec!["cost", "--session", &gone_key],
        ),
        ("index-gone-activity", vec!["activity", &gone_key]),
    ];
    for (name, args) in &cases {
        let out = h.run(args);
        assert_eq!(out.status.code(), Some(0), "{name}: {out:?}");
        check(name, &h.result(&out));
    }
    // The Codex row is marked gone but its file exists: not brought back.
    let out = h.run(&["activity", &kept_key]);
    assert_eq!(out.status.code(), Some(1));
    let history = String::from_utf8(h.run(&["history"]).stdout).unwrap();
    assert!(!history.contains(KEPT_ID), "{history}");

    assert_eq!(h.index_files(), before, "a read changed the index files");
    assert!(!h.home().join(".claude/cost-cache.json").exists());
    if real_before.is_none() {
        assert_eq!(real_index_state(), None, "a test created the real index");
    }
}

/// `tree` and `wait --children` on the stand-in Claude Code session, with
/// a synthetic transcript (made up here, not a corpus record) that holds one
/// Agent tool call. The session itself is idle; its subagent runs until the
/// transcript gets the call's result.
#[test]
fn tree_and_wait_children_follow_a_running_subagent() {
    use std::io::Write;

    let g = Golden::new();
    // The session of `Golden::new`, but idle.
    let agents = serde_json::json!([{
        "pid": g.sleeper.id(),
        "cwd": g.root.join("work/proj"),
        "kind": "interactive",
        "startedAt": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
            + 1000,
        "sessionId": SID,
        "name": "golden",
        "status": "idle",
    }]);
    std::fs::write(g.root.join("bin/agents.json"), agents.to_string()).unwrap();
    let cwd = g.root.join("work/proj").display().to_string();
    let encoded: String = cwd
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let dir = g.root.join("h/.claude/projects").join(encoded);
    std::fs::create_dir_all(&dir).unwrap();
    let transcript = dir.join(format!("{SID}.jsonl"));
    let line = |v: Value| v.to_string() + "\n";
    let prompt = line(serde_json::json!({
        "type": "user", "uuid": "u0", "timestamp": "2026-01-01T00:00:00.000Z",
        "sessionId": SID, "cwd": cwd,
        "message": {"role": "user", "content": "synthetic prompt"}
    }));
    let call = line(serde_json::json!({
        "type": "assistant", "uuid": "u1", "parentUuid": "u0",
        "timestamp": "2026-01-01T00:00:01.000Z", "sessionId": SID, "cwd": cwd,
        "message": {"id": "m1", "role": "assistant", "model": "claude",
            "content": [{"type": "tool_use", "id": "toolu_synthetic_01", "name": "Agent",
                "input": {"subagent_type": "Explore", "description": "Synthetic: find the callers",
                    "prompt": "synthetic"}}],
            "stop_reason": "tool_use", "stop_sequence": null}
    }));
    std::fs::write(&transcript, prompt + &call).unwrap();

    check("tree-claude-code-subagent", &g.result(&g.run(&["tree"])));
    // `view --subagent` reads the same call: running, no result yet.
    check(
        "view-claude-code-subagent",
        &g.result(&g.run(&["view", SID, "--subagent", "toolu_synthetic_01"])),
    );

    // Plain `wait --until done` is met at once: the session is not Working.
    let plain = g.run(&["wait", "1111", "--until", "done", "--timeout", "30"]);
    assert_eq!(plain.status.code(), Some(0));
    // With --children it keeps waiting while the subagent runs.
    let children = [
        "wait",
        "1111",
        "--children",
        "--until",
        "done",
        "--timeout",
        "4",
    ];
    let out = g.run(&children);
    assert_eq!(out.status.code(), Some(124), "{:?}", g.result(&out));
    assert!(out.stdout.is_empty());
    let append = |text: String| {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&transcript)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    };
    let waited = [
        "wait",
        "1111",
        "--children",
        "--until",
        "done",
        "--timeout",
        "30",
    ];

    // The call never gets a result, but the parent moves on: a later
    // prompt and an `end_turn`. Its age is not what counts (it was as old
    // above): the turn boundary after it is. `tree` marks it `stale` and
    // `wait --children` no longer waits for it.
    append(line(serde_json::json!({
        "type": "user", "uuid": "u2", "parentUuid": "u1",
        "timestamp": "2026-01-01T01:00:00.000Z", "sessionId": SID, "cwd": cwd,
        "message": {"role": "user", "content": "synthetic next prompt"}
    })));
    append(line(serde_json::json!({
        "type": "assistant", "uuid": "u3", "parentUuid": "u2",
        "timestamp": "2026-01-01T01:00:01.000Z", "sessionId": SID, "cwd": cwd,
        "message": {"id": "m2", "role": "assistant", "model": "claude",
            "content": [{"type": "text", "text": "synthetic reply"}],
            "stop_reason": "end_turn", "stop_sequence": null}
    })));
    check(
        "tree-claude-code-subagent-stale",
        &g.result(&g.run(&["tree", "--compact"])),
    );
    check("wait-children-stale", &g.result(&g.run(&waited)));

    // A new call after that boundary is waited for again.
    append(line(serde_json::json!({
        "type": "assistant", "uuid": "u4", "parentUuid": "u3",
        "timestamp": "2026-01-01T01:00:02.000Z", "sessionId": SID, "cwd": cwd,
        "message": {"id": "m3", "role": "assistant", "model": "claude",
            "content": [{"type": "tool_use", "id": "toolu_synthetic_02", "name": "Task",
                "input": {"subagent_type": "Plan", "description": "Synthetic: plan the fix",
                    "prompt": "synthetic"}}],
            "stop_reason": "tool_use", "stop_sequence": null}
    })));
    let out = g.run(&children);
    assert_eq!(out.status.code(), Some(124), "{:?}", g.result(&out));

    // Its result arrives: the tree is done. Written now, so the completed
    // call is still listed (60 s retention) and printed as completed.
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    append(line(serde_json::json!({
        "type": "user", "uuid": "u5", "parentUuid": "u4",
        "timestamp": now, "sessionId": SID, "cwd": cwd,
        "message": {"role": "user", "content": [{"type": "tool_result",
            "tool_use_id": "toolu_synthetic_02", "content": "synthetic result"}]}
    })));
    check("wait-children-done", &g.result(&g.run(&waited)));

    // No single live session (here a subagent key): exit 4.
    let sub = format!("claudeCode:{SID}#toolu_synthetic_01");
    let out = g.run(&["wait", &sub, "--children", "--until", "done"]);
    assert_eq!(out.status.code(), Some(4), "{:?}", g.result(&out));
    g.assert_no_engine();
}
