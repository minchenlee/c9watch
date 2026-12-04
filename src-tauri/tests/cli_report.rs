//! `c9watch report` end to end through the real binary (roadmap M10): a
//! report written by one process is listed by another, and a harness
//! payload is folded in silently. Each run uses a temp HOME and data folder
//! and a PATH with no harness on it.

#![cfg(unix)]

use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_c9watch");

struct Env {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Env {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        std::fs::create_dir_all(root.join("h")).unwrap();
        Env { _dir: dir, root }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(args)
            .env_clear()
            .env("HOME", self.root.join("h"))
            .env("XDG_DATA_HOME", self.root.join("xdg"))
            .env("PATH", "/usr/bin:/bin")
            .env("C9WATCH_ENGINE_HOME", self.root.join("e"))
            .current_dir(&self.root);
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).stdin(Stdio::null()).output().unwrap()
    }

    fn run_stdin(&self, args: &[&str], input: &[u8]) -> Output {
        let mut child = self
            .cmd(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    }

    /// Where `dirs::data_dir()` points for this HOME.
    fn reports_dir(&self) -> PathBuf {
        let data = if cfg!(target_os = "macos") {
            self.root.join("h/Library/Application Support")
        } else {
            self.root.join("xdg")
        };
        data.join("com.minchenlee.c9watch/reports")
    }

    /// The one state file whose name starts with `prefix`.
    fn state_file(&self, prefix: &str) -> PathBuf {
        let found: Vec<PathBuf> = std::fs::read_dir(self.reports_dir())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                name.starts_with(prefix) && name.ends_with(".json")
            })
            .collect();
        assert_eq!(found.len(), 1, "{found:?}");
        found.into_iter().next().unwrap()
    }

    /// Whether the state file whose name starts with `prefix` holds an
    /// open wait. No file: no wait.
    fn open_waits(&self, prefix: &str) -> bool {
        let Ok(entries) = std::fs::read_dir(self.reports_dir()) else {
            return false;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            let file = path.file_name().unwrap().to_string_lossy().into_owned();
            if file.starts_with(prefix) && file.ends_with(".json") {
                let state: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                return state["state"] != "ended"
                    && state["waits"].as_array().is_some_and(|w| !w.is_empty());
            }
        }
        false
    }

    fn reported_rows(&self) -> Vec<Value> {
        let out = self.run(&["list", "--compact"]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let list: Value = serde_json::from_slice(&out.stdout).unwrap();
        list["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["provider"] == "reported")
            .cloned()
            .collect()
    }
}

fn silent_success(out: &Output) {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stdout.is_empty(), "report printed {:?}", out.stdout);
}

#[test]
fn a_reported_source_is_listed_updated_and_removed() {
    let env = Env::new();
    assert!(env.reported_rows().is_empty());
    silent_success(&env.run(&[
        "report",
        "--source",
        "my-agent",
        "--session",
        "run-1",
        "--state",
        "waiting",
        "--tool",
        "shell",
        "--project",
        "/work/demo",
    ]));
    let rows = env.reported_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["sessionKey"], "reported:my-agent/run-1");
    assert_eq!(rows[0]["status"], "NeedsAttention");
    assert_eq!(rows[0]["pendingToolName"], "shell");
    assert_eq!(rows[0]["reportedSource"], "my-agent");
    assert_eq!(rows[0]["projectPath"], "/work/demo");

    silent_success(&env.run(&[
        "report",
        "--source",
        "my-agent",
        "--session",
        "run-1",
        "--state",
        "working",
    ]));
    assert_eq!(env.reported_rows()[0]["status"], "Working");

    // `--provider` reads only adapters: report-only rows are left out.
    let out = env.run(&["list", "--provider", "codex"]);
    let list: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(list["sessions"].as_array().unwrap().is_empty());

    silent_success(&env.run(&[
        "report",
        "--source",
        "my-agent",
        "--session",
        "run-1",
        "--state",
        "ended",
    ]));
    assert!(env.reported_rows().is_empty());

    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&env.reports_dir()) & 0o077, 0);
    assert_eq!(mode(&env.state_file("my-agent.run-1.")) & 0o077, 0);
}

/// An invalid value is a usage error (exit 2, contract v1): parser text on
/// stderr, nothing written.
#[test]
fn a_bad_flag_report_is_a_usage_error_and_writes_nothing() {
    let env = Env::new();
    for args in [
        &["--source", "Bad", "--session", "s", "--state", "idle"][..],
        &[
            "--source",
            "a",
            "--session",
            "s",
            "--state",
            "idle",
            "--tool",
            "shell",
        ],
        &["--dry-run"],
    ] {
        let out = env.run(&[&["report"][..], args].concat());
        assert_eq!(out.status.code(), Some(2), "{args:?} {out:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(!out.stderr.is_empty(), "{args:?}");
    }
    let out = env.run(&[
        "report",
        "--source",
        "Bad",
        "--session",
        "s",
        "--state",
        "idle",
    ]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("invalid source"));
    let out = env.run(&["report", "--dry-run"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("--install"));
    assert!(!env.reports_dir().exists());
}

/// `tree` lists a reported session as a root without children.
#[test]
fn tree_shows_a_reported_session_as_a_root() {
    let env = Env::new();
    silent_success(&env.run(&[
        "report",
        "--source",
        "my-agent",
        "--session",
        "run-1",
        "--state",
        "working",
    ]));
    for compact in [false, true] {
        let args: &[&str] = if compact {
            &["tree", "--compact"]
        } else {
            &["tree"]
        };
        let out = env.run(args);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let tree: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(tree["schema"], 1);
        let roots: Vec<&Value> = tree["roots"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["provider"] == "reported")
            .collect();
        assert_eq!(roots.len(), 1, "{tree}");
        assert_eq!(roots[0]["key"], "reported:my-agent/run-1", "{tree}");
        assert!(
            roots[0]["children"].as_array().is_none_or(|c| c.is_empty()),
            "{tree}"
        );
    }
}

#[test]
fn a_harness_payload_is_folded_silently_and_never_answers() {
    let env = Env::new();
    let id = "019f0000-0000-7000-8000-0000000e2e01";
    let payload = serde_json::json!({
        "session_id": id, "cwd": "/work/demo", "hook_event_name": "PermissionRequest",
        "model": "m", "turn_id": "t", "tool_name": "Bash",
        "tool_input": {"command": "secret-command"}, "permission_mode": "default",
    });
    silent_success(&env.run_stdin(
        &["report", "--from", "codex"],
        payload.to_string().as_bytes(),
    ));
    assert!(out_is_empty_stderr(
        &env.run_stdin(&["report", "--from", "codex"], b"garbage")
    ));
    let state = std::fs::read_to_string(env.state_file(&format!("codex.{id}."))).unwrap();
    assert!(state.contains("\"toolName\":\"Bash\""), "{state}");
    assert!(!state.contains("secret-command"), "{state}");
    // A Codex report is not a row of its own: the Codex adapter owns it.
    assert!(env.reported_rows().is_empty());
}

#[test]
fn view_and_activity_say_a_reported_session_has_no_conversation() {
    let env = Env::new();
    silent_success(&env.run(&[
        "report",
        "--source",
        "my-agent",
        "--session",
        "run-1",
        "--state",
        "idle",
    ]));
    for command in ["view", "activity"] {
        for reference in ["reported:my-agent/run-1", "my-agent/run-1"] {
            let out = env.run(&[command, reference]);
            assert_eq!(out.status.code(), Some(1), "{command} {reference}");
            let err: Value = serde_json::from_slice(&out.stderr).unwrap();
            assert_eq!(
                err["error"],
                "a reported session has no conversation: c9watch keeps only its status"
            );
        }
    }
}

fn out_is_empty_stderr(out: &Output) -> bool {
    out.status.code() == Some(0) && out.stdout.is_empty() && out.stderr.is_empty()
}

#[test]
fn the_codex_installer_runs_only_on_its_command_and_is_removable() {
    let env = Env::new();
    let codex = env.root.join("h/.codex");
    std::fs::create_dir_all(&codex).unwrap();
    let file = codex.join("hooks.json");
    let theirs = serde_json::json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "say done"}]}]}});
    std::fs::write(&file, theirs.to_string()).unwrap();

    // Reporting never installs anything.
    silent_success(&env.run(&[
        "report",
        "--source",
        "my-agent",
        "--session",
        "s",
        "--state",
        "idle",
    ]));
    silent_success(&env.run_stdin(&["report", "--from", "codex"], b"{}"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs.to_string());

    let dry = env.run(&["report", "--install", "codex", "--dry-run"]);
    assert_eq!(dry.status.code(), Some(0), "{dry:?}");
    let text = String::from_utf8(dry.stdout).unwrap();
    assert!(
        text.contains(&format!("Codex hooks file: {}", file.display())),
        "{text}"
    );
    assert!(text.contains(" report --from codex"), "{text}");
    assert!(text.contains("Dry run: nothing written."), "{text}");
    assert!(text.contains("/hooks"), "{text}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs.to_string());

    let out = env.run(&["report", "--install", "codex"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let installed: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(installed["hooks"]["Stop"][0], theirs["hooks"]["Stop"][0]);
    let command = installed["hooks"]["PermissionRequest"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(command, format!("'{BIN}' report --from codex"));

    let again = env.run(&["report", "--install", "codex"]);
    assert!(String::from_utf8(again.stdout)
        .unwrap()
        .contains("already installed"));

    let out = env.run(&["report", "--uninstall", "codex"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let left: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(left, theirs);

    // A file it cannot parse is refused and left as it is.
    std::fs::write(&file, b"{ broken").unwrap();
    let out = env.run(&["report", "--install", "codex"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(std::fs::read(&file).unwrap(), b"{ broken");

    let out = env.run(&[
        "report",
        "--dry-run",
        "--source",
        "a",
        "--session",
        "s",
        "--state",
        "idle",
    ]);
    assert_eq!(out.status.code(), Some(2));
}

/// Whether a manifest line span (`"24"` or `"15-23"`) holds the 1-based
/// `line`.
fn covers(lines: &str, line: usize) -> bool {
    let (a, b) = lines.split_once('-').unwrap_or((lines, lines));
    (a.parse::<usize>().unwrap()..=b.parse::<usize>().unwrap()).contains(&line)
}

#[test]
fn a_manifest_span_is_one_line_or_a_range() {
    assert!(covers("24", 24) && !covers("24", 23) && !covers("24", 25));
    assert!(covers("15-23", 15) && covers("15-23", 23) && !covers("15-23", 24));
}

impl Env {
    /// A mid-turn Codex rollout for each `(id, parent)` under this HOME, as
    /// a desktop thread (listed while freshly written, with no process
    /// check).
    fn codex_rollouts(&self, threads: &[(&str, Option<&str>)]) {
        let day = self
            .root
            .join("h/.codex/sessions")
            .join(chrono::Local::now().format("%Y/%m/%d").to_string());
        std::fs::create_dir_all(&day).unwrap();
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        for (id, parent) in threads {
            let source = match parent {
                None => serde_json::json!("vscode"),
                Some(parent) => {
                    serde_json::json!({"subagent": {"thread_spawn": {"parent_thread_id": parent}}})
                }
            };
            let lines = [
                serde_json::json!({"timestamp": now, "type": "session_meta", "payload":
                    {"id": id, "cwd": "/tmp/cli-report-codex", "source": source,
                     "originator": "codex_vscode"}}),
                serde_json::json!({"timestamp": now, "type": "event_msg", "payload":
                    {"type": "user_message", "message": "hello"}}),
                serde_json::json!({"timestamp": now, "type": "event_msg", "payload":
                    {"type": "task_started"}}),
            ];
            let text: Vec<String> = lines.iter().map(Value::to_string).collect();
            std::fs::write(
                day.join(format!("rollout-2026-12-04T10-00-00-{id}.jsonl")),
                text.join("\n") + "\n",
            )
            .unwrap();
        }
    }

    /// The listed Codex rows, by lowercase id.
    fn codex_rows(&self) -> std::collections::HashMap<String, Value> {
        let out = self.run(&["list", "--compact"]);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let list: Value = serde_json::from_slice(&out.stdout).unwrap();
        list["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["provider"] == "codex")
            .map(|s| (s["id"].as_str().unwrap().to_ascii_lowercase(), s.clone()))
            .collect()
    }
}

/// Every captured Codex 0.174.0 hook file (core/tests/fixtures/hook-events/
/// captured-2026-12-04) through the real `c9watch report --from codex`,
/// one process per line as Codex runs the hook: each run exits 0 and prints
/// nothing; after each line each session has an open wait in its own file
/// exactly where the manifest (from the owner's capture notes) says it
/// waits for approval (a subagent's wait is in the subagent's file only),
/// and the binary's `list` shows each row's status as the manifest says,
/// with `attentionFrom` on a parent that shows only its subagent's wait.
/// Entries the manifest does not assert are skipped.
#[test]
fn captured_codex_hook_files_run_end_to_end() {
    let set = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("core/tests/fixtures/hook-events/captured-2026-12-04");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(set.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["origin"], "captured");
    let cases = manifest["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 5);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let text = std::fs::read_to_string(set.join(case["file"].as_str().unwrap())).unwrap();
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let first: Value = serde_json::from_str(lines[0]).unwrap();
        let mut sessions = vec![(
            first["session_id"].as_str().unwrap().to_ascii_lowercase(),
            case["expectedStatus"].as_array().unwrap().clone(),
        )];
        if let Some(others) = case["expectedStatusOf"].as_object() {
            for (id, list) in others {
                sessions.push((id.to_ascii_lowercase(), list.as_array().unwrap().clone()));
            }
        }
        let mismatch = |id: &str, line: usize| {
            case["knownMismatch"].as_array().and_then(|list| {
                list.iter().find_map(|m| {
                    (m["session"].as_str().unwrap().eq_ignore_ascii_case(id)
                        && covers(m["lines"].as_str().unwrap(), line))
                    .then(|| m["adapterShows"].as_str().unwrap().to_string())
                })
            })
        };
        let env = Env::new();
        let root = sessions[0].0.clone();
        let threads: Vec<(&str, Option<&str>)> = sessions
            .iter()
            .enumerate()
            .map(|(k, (id, _))| (id.as_str(), (k > 0).then_some(root.as_str())))
            .collect();
        env.codex_rollouts(&threads);
        let mut asserted = 0;
        for (i, line) in lines.iter().enumerate() {
            silent_success(&env.run_stdin(&["report", "--from", "codex"], line.as_bytes()));
            let own: Vec<bool> = sessions
                .iter()
                .map(|(id, _)| env.open_waits(&format!("codex.{id}.")))
                .collect();
            let rows = env.codex_rows();
            for (k, (id, list)) in sessions.iter().enumerate() {
                let Some(want) = list[i].as_str() else {
                    continue;
                };
                let at = format!("{name} line {}: session {id}", i + 1);
                let want = mismatch(id, i + 1).unwrap_or_else(|| want.to_string());
                let row = rows.get(id).unwrap_or_else(|| panic!("{at}: not listed"));
                // What `report` wrote: the session's own file. The parent's
                // row shows its subagents' waits too (`attentionFrom`).
                let inherited = k == 0 && !own[0] && own[1..].iter().any(|w| *w);
                assert_eq!(
                    own[k] || inherited,
                    want == "NeedsAttention",
                    "{at}: open wait, expected {want}"
                );
                if want == "notWaitingForApproval" {
                    assert_ne!(row["status"], "NeedsAttention", "{at}");
                } else {
                    assert_eq!(row["status"], want.as_str(), "{at}");
                }
                assert_eq!(
                    row.get("attentionFrom").and_then(Value::as_str),
                    inherited.then_some("subagent"),
                    "{at}: attentionFrom"
                );
                asserted += 1;
            }
        }
        assert!(asserted > 0, "{name}");
    }
}

/// A grandchild's prompt through the binary: the captured subagent's
/// request (line 14) moved onto a subagent of the subagent. The grandchild
/// owns the wait; both ancestors show it, marked `attentionFrom`, and
/// `status` counts them in `attentionInherited`.
#[test]
fn a_grandchilds_prompt_shows_on_every_ancestor() {
    const ROOT: &str = "00000000-0000-7000-8000-000000000027";
    const CHILD: &str = "00000000-0000-7000-8000-000000000034";
    const GRAND: &str = "00000000-0000-7000-8000-0000000000aa";
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "core/tests/fixtures/hook-events/captured-2026-12-04/codex/subagent-denied-then-approved.jsonl",
    ))
    .unwrap();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let env = Env::new();
    env.codex_rollouts(&[(ROOT, None), (CHILD, Some(ROOT)), (GRAND, Some(CHILD))]);
    silent_success(&env.run_stdin(&["report", "--from", "codex"], lines[0].as_bytes()));
    let ask = lines[13].replace(CHILD, GRAND);
    silent_success(&env.run_stdin(&["report", "--from", "codex"], ask.as_bytes()));
    let rows = env.codex_rows();
    for (id, from) in [
        (ROOT, Some("subagent")),
        (CHILD, Some("subagent")),
        (GRAND, None),
    ] {
        let row = &rows[id];
        assert_eq!(row["status"], "NeedsAttention", "{id}");
        assert_eq!(
            row.get("attentionFrom").and_then(Value::as_str),
            from,
            "{id}"
        );
    }
    let out = env.run(&["status"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let status: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(status["byStatus"]["NeedsAttention"], 3);
    assert_eq!(status["attentionInherited"], 2);
}
