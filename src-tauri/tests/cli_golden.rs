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
    ];
    for (name, args) in cases {
        let out = run_in_home(&home, args);
        check(name, &raw_result(&out, tmp.path()));
    }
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
        "activity", "cost",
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
    assert_eq!(out.status.code(), Some(2));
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
