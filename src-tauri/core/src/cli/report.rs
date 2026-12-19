//! `c9watch report`: the command a harness hook runs (see docs/report.md).
//!
//! It writes one session's state under the app data folder and prints
//! nothing. It never answers a permission.

use crate::session::report::{
    self, apply_state, check_source, clean_id, clean_project_path, clean_tool_name, Ctx, Harness,
    ReportState,
};
use clap::ValueEnum;
use std::path::Path;

/// A harness whose hook payload `--from` reads on stdin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum FromHarness {
    Codex,
    Cursor,
    Grok,
    Qwen,
}

/// The state `--state` sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum StateArg {
    Working,
    Waiting,
    Idle,
    Ended,
}

/// A harness whose hook config `--install`/`--uninstall` can edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum InstallTarget {
    Codex,
}

#[derive(clap::Args, Debug, Clone)]
#[command(group = clap::ArgGroup::new("install_target").args(["install", "uninstall"]))]
pub struct ReportArgs {
    /// Read one hook event on stdin, as this harness sends it (codex, cursor, grok, qwen).
    /// Prints nothing and exits 0 whatever happens, so the hook never decides
    /// anything
    #[arg(long, value_enum, conflicts_with_all = ["source", "session", "state", "tool", "project", "install", "uninstall", "dry_run"])]
    pub from: Option<FromHarness>,

    /// Add c9watch's hooks to the harness's hook file (~/.codex/hooks.json),
    /// printing exactly what is added. Backs up the previous file; other
    /// entries stay as they are
    #[arg(long, value_enum, conflicts_with_all = ["uninstall", "source", "session", "state", "tool", "project"])]
    pub install: Option<InstallTarget>,

    /// Remove c9watch's hooks from the harness's hook file, printing what is
    /// removed. Backs up the previous file; other entries stay as they are
    #[arg(long, value_enum, conflicts_with_all = ["source", "session", "state", "tool", "project"])]
    pub uninstall: Option<InstallTarget>,

    /// With --install or --uninstall: print what would change and write nothing
    #[arg(long, requires = "install_target")]
    pub dry_run: bool,

    /// Source name for a harness c9watch has no adapter for: 1-32 of a-z, 0-9, '-'
    #[arg(long, value_parser = parse_source, required_unless_present_any = ["from", "install", "uninstall", "dry_run"])]
    pub source: Option<String>,

    /// Session id within the source: 1-128 of A-Z, a-z, 0-9, '_', '.', '-'
    #[arg(long, value_parser = parse_session, required_unless_present_any = ["from", "install", "uninstall", "dry_run"])]
    pub session: Option<String>,

    /// The session's state now
    #[arg(long, value_enum, required_unless_present_any = ["from", "install", "uninstall", "dry_run"])]
    pub state: Option<StateArg>,

    /// With `--state waiting`: the tool that waits for approval (a name only)
    #[arg(long, value_parser = parse_tool)]
    pub tool: Option<String>,

    /// Absolute project path (default: the current directory)
    #[arg(long, value_parser = parse_project)]
    pub project: Option<String>,
}

// An invalid value is a usage error (exit 2, contract v1), reported by the
// argument parser before anything is read or written.

fn parse_source(value: &str) -> Result<String, String> {
    if !Harness::is_adapter_source(value) {
        check_source(value)?;
    }
    Ok(value.to_string())
}

fn parse_session(value: &str) -> Result<String, String> {
    clean_id(value).ok_or_else(|| {
        format!("invalid session '{value}': use 1-128 of A-Z, a-z, 0-9, '_', '.', '-'")
    })
}

fn parse_tool(value: &str) -> Result<String, String> {
    clean_tool_name(value).ok_or_else(|| {
        "invalid tool name: use at most 64 of A-Z, a-z, 0-9, '_', '.', ':', '-'".into()
    })
}

fn parse_project(value: &str) -> Result<String, String> {
    clean_project_path(value).ok_or_else(|| "--project must be an absolute path".into())
}

/// What `view` and `activity` say for a reported session (the adapter's own
/// answer).
pub(super) use crate::session::adapters::reported::NO_CONVERSATION;

/// Whether `reference` names a reported session: its key
/// (`reported:<source>/<session>`) or its id (`<source>/<session>`, which no
/// adapter's id looks like).
pub(super) fn is_reported_reference(reference: &str) -> bool {
    if reference.starts_with("reported:") {
        return true;
    }
    reference.split_once('/').is_some_and(|(source, session)| {
        check_source(source).is_ok() && clean_id(session).as_deref() == Some(session)
    })
}

pub(super) fn cmd_report(args: ReportArgs) -> Result<(), String> {
    // Only this explicit command edits a harness config.
    if let Some(InstallTarget::Codex) = args.install.or(args.uninstall) {
        let text = crate::codex_hooks_install::run(args.install.is_some(), args.dry_run)?;
        println!("{text}");
        return Ok(());
    }
    if args.tool.is_some() && args.state.is_some_and(|state| state != StateArg::Waiting) {
        // A usage error, like the parser's own (exit 2).
        clap::Error::raw(
            clap::error::ErrorKind::ArgumentConflict,
            "--tool goes with --state waiting\n",
        )
        .exit();
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    let dir = report::default_report_dir();
    if let Some(harness) = args.from {
        // A hook's failure must not disturb the session: log, exit 0.
        let result = dir
            .ok_or_else(|| "cannot locate the app data folder".to_string())
            .and_then(|dir| report::ingest(harness.into(), std::io::stdin().lock(), &dir, now_ms));
        if let Err(error) = result {
            crate::debug_log::log_warn(&format!("report --from: {error}"));
        }
        return Ok(());
    }
    let dir = dir.ok_or("cannot locate the app data folder")?;
    let cwd = std::env::current_dir().ok();
    report_state(&args, &dir, cwd.as_deref(), now_ms)
}

impl From<FromHarness> for Harness {
    fn from(value: FromHarness) -> Self {
        match value {
            FromHarness::Codex => Harness::Codex,
            FromHarness::Cursor => Harness::Cursor,
            FromHarness::Grok => Harness::Grok,
            FromHarness::Qwen => Harness::Qwen,
        }
    }
}

/// The flag form: checks the arguments, then sets the state under `dir`.
pub(super) fn report_state(
    args: &ReportArgs,
    dir: &Path,
    cwd: Option<&Path>,
    now_ms: i64,
) -> Result<(), String> {
    let source = args.source.as_deref().ok_or("--source is required")?;
    if !Harness::is_adapter_source(source) {
        check_source(source)?;
    }
    let raw_session = args.session.as_deref().ok_or("--session is required")?;
    let mut session_id = clean_id(raw_session).ok_or_else(|| {
        format!("invalid session '{raw_session}': use 1-128 of A-Z, a-z, 0-9, '_', '.', '-'")
    })?;
    if source == Harness::Codex.source() {
        session_id = session_id.to_ascii_lowercase();
    }
    let state = match args.state.ok_or("--state is required")? {
        StateArg::Working => ReportState::Working,
        StateArg::Waiting => ReportState::Waiting,
        StateArg::Idle => ReportState::Idle,
        StateArg::Ended => ReportState::Ended,
    };
    let tool_name = match args.tool.as_deref() {
        Some(_) if state != ReportState::Waiting => {
            return Err("--tool goes with --state waiting".into())
        }
        Some(tool) => Some(
            clean_tool_name(tool)
                .ok_or("invalid tool name: use at most 64 of A-Z, a-z, 0-9, '_', '.', ':', '-'")?,
        ),
        None => None,
    };
    let unregistered = !Harness::is_adapter_source(source);
    let project_path = match args.project.as_deref() {
        Some(path) => Some(clean_project_path(path).ok_or("--project must be an absolute path")?),
        None => cwd.and_then(|p| p.to_str()).and_then(clean_project_path),
    }
    .filter(|_| unregistered);
    let ctx = Ctx {
        source: source.to_string(),
        session_id,
        project_path,
    };
    report::update(dir, &ctx, |current| {
        Some(apply_state(current, state, tool_name, &ctx, now_ms))
    })
}

#[cfg(test)]
mod tests {
    use super::super::session_json::{compact_session, full_session};
    use super::*;
    use crate::session::report::{ReportSnapshot, UNREGISTERED_TTL_MS};
    use crate::session::SessionStatus;

    /// Grok Build reads exit code 2 from a hook as deny the tool, block the
    /// prompt or block the stop, and a c9watch without `--from grok` exits 2
    /// (a usage error). Every documented Grok Build hook command keeps the
    /// `|| true` guard (docs/report.md, "Keep `|| true`").
    #[test]
    fn every_documented_grok_hook_command_keeps_its_guard() {
        fn walk(path: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(path) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name();
                if name == "node_modules" || name.to_string_lossy().starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    walk(&path, files);
                } else if path.extension().is_some_and(|e| {
                    ["md", "mdx", "astro", "json", "toml"]
                        .iter()
                        .any(|x| e == *x)
                }) {
                    files.push(path);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        for dir in ["docs", "website/src", "skills"] {
            walk(&root.join(dir), &mut files);
        }
        for file in ["README.md", "SKILLS.md", "CHANGELOG.md"] {
            files.push(root.join(file));
        }
        let mut commands = 0;
        for file in &files {
            let Ok(text) = std::fs::read_to_string(file) else {
                continue;
            };
            for (n, line) in text.lines().enumerate() {
                let mut rest = line;
                while let Some(at) = rest.find("c9watch report --from grok") {
                    let after = &rest[at + "c9watch report --from grok".len()..];
                    assert!(
                        after.starts_with(" || true"),
                        "{}:{}: a Grok Build hook command without `|| true`",
                        file.display(),
                        n + 1
                    );
                    commands += 1;
                    rest = after;
                }
            }
        }
        // The 13 events of the docs/report.md config and the docs/cli.md line.
        assert!(
            commands >= 14,
            "found only {commands} Grok Build hook commands"
        );
    }

    fn args(source: &str, session: &str, state: StateArg, tool: Option<&str>) -> ReportArgs {
        ReportArgs {
            from: None,
            install: None,
            uninstall: None,
            dry_run: false,
            source: Some(source.into()),
            session: Some(session.into()),
            state: Some(state),
            tool: tool.map(str::to_string),
            project: None,
        }
    }

    /// What `list` and `list --compact` print for the reported rows.
    fn listed(dir: &Path, now_ms: i64) -> (Vec<serde_json::Value>, Vec<serde_json::Value>) {
        let sessions = ReportSnapshot::load(dir, now_ms).unregistered_sessions();
        let compact = sessions.iter().map(compact_session).collect();
        let full = sessions.into_iter().map(full_session).collect();
        (compact, full)
    }

    /// The rows of reported sessions match the contract v1 schema files
    /// (`list` compact and full, `self`, `tree`), also the closed copies:
    /// `provider: "reported"` and `reportedSource` are named there. In the
    /// tree a reported session is a root with no children.
    #[test]
    fn reported_rows_match_the_schema_files() {
        use super::super::contract::{tests as contract, versioned};
        use crate::session::tree::{tree_json, SubagentsByParent, TreeSession};
        let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dir = tmp.path().join("reports");
        let t0 = 1_800_000_000_000;
        for (session, state, tool) in [
            ("run-1", StateArg::Waiting, Some("shell")),
            ("run-2", StateArg::Idle, None),
        ] {
            report_state(
                &args("my-agent", session, state, tool),
                &dir,
                Some(Path::new("/work/demo")),
                t0,
            )
            .unwrap();
        }
        let (compact, full) = listed(&dir, t0);
        assert_eq!(compact.len(), 2);
        let diagnostics = crate::session::source::DetectionDiagnostics::default();
        for (label, sessions) in [("compact", &compact), ("full", &full)] {
            let list =
                serde_json::json!({"schema": 1, "sessions": sessions, "diagnostics": diagnostics});
            contract::assert_valid("list", &list, label);
        }
        for session in &full {
            let own = serde_json::to_value(versioned(session)).unwrap();
            contract::assert_valid("self", &own, "reported full session");
        }

        let rows = ReportSnapshot::load(&dir, t0).unregistered_sessions();
        let nodes: Vec<TreeSession> = rows.iter().map(TreeSession::from_session).collect();
        for (compact_form, payloads) in [(true, &compact), (false, &full)] {
            let tree = tree_json(
                &nodes,
                payloads,
                &SubagentsByParent::new(),
                &diagnostics,
                compact_form,
            );
            let tree = serde_json::to_value(versioned(&tree)).unwrap();
            contract::assert_valid("tree", &tree, "reported tree");
            let roots = tree["roots"].as_array().unwrap();
            assert_eq!(roots.len(), 2, "{tree}");
            for root in roots {
                assert!(
                    root["children"].as_array().is_none_or(|c| c.is_empty()),
                    "{root}"
                );
            }
        }
        // `provider: "reported"` is named in every shared provider
        // definition (the schemas keep it an open string).
        assert!(
            contract::schema_value("list")["$defs"]["provider"]["description"]
                .as_str()
                .unwrap()
                .contains("reported")
        );
    }

    /// A source with no adapter appears through `report` alone: it has an
    /// identity, its status follows the reports, and it disappears when it
    /// Real Qwen Code 0.30.6 hook payloads (stub model; see the fixtures'
    /// README), fed one by one to `report --from qwen`: the status after
    /// each line.
    #[test]
    fn real_qwen_hooks_give_the_status_qwen_showed() {
        let real =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/qwen-hooks-real/0.30.6");
        let cases: [(&str, &[&str]); 2] = [
            (
                // Start, prompt, PreToolUse, idle_prompt (while the tool is
                // pending), PermissionRequest, permission_prompt, approved:
                // PostToolUse, Stop, idle_prompt, SessionEnd.
                "prompt-approved",
                &[
                    "WaitingForInput",
                    "Working",
                    "Working",
                    "Working",
                    "NeedsAttention",
                    "NeedsAttention",
                    "Working",
                    "WaitingForInput",
                    "WaitingForInput",
                    "gone",
                ],
            ),
            (
                // A declined prompt (no Stop), then three yolo turns, the
                // last with a 6 s tool run.
                "declined-then-yolo",
                &[
                    "WaitingForInput",
                    "WaitingForInput",
                    "Working",
                    "Working",
                    "Working",
                    "NeedsAttention",
                    "NeedsAttention",
                    "WaitingForInput",
                    "WaitingForInput",
                    "WaitingForInput",
                    "Working",
                    "Working",
                    "Working",
                    "Working",
                    "WaitingForInput",
                    "WaitingForInput",
                    "Working",
                    "Working",
                    "Working",
                    "Working",
                    "WaitingForInput",
                    "WaitingForInput",
                    "Working",
                    "Working",
                    "Working",
                    "Working",
                    "Working",
                    "WaitingForInput",
                    "WaitingForInput",
                ],
            ),
        ];
        for (case, want) in cases {
            // Canonical: on macOS the temp dir sits behind the /var symlink,
            // and a hook directory must not contain symlinks.
            let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
            let dir = tmp.path().join("reports");
            let text = std::fs::read_to_string(real.join(format!("{case}.jsonl"))).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines.len(), want.len(), "{case}");
            let t0 = 1_800_000_000_000;
            for (i, (line, want)) in lines.iter().zip(want).enumerate() {
                let now = t0 + i as i64 * 1_000;
                report::ingest(report::Harness::Qwen, line.as_bytes(), &dir, now).unwrap();
                let (rows, _) = listed(&dir, now);
                let got = rows
                    .first()
                    .map_or("gone", |r| r["status"].as_str().unwrap());
                assert_eq!(got, *want, "{case} line {}: {line}", i + 1);
                if got == "NeedsAttention" {
                    assert_eq!(rows[0]["pendingToolName"], "run_shell_command");
                }
                if let Some(row) = rows.first() {
                    assert_eq!(row["reportedSource"], "qwen");
                    assert_eq!(row["projectPath"], "/tmp/qwen-probe");
                }
            }
        }
    }

    /// ends or stops reporting.
    #[test]
    fn unregistered_source_reports_end_to_end() {
        let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dir = tmp.path().join("reports");
        let cwd = Path::new("/work/demo-project");
        let t0 = 1_800_000_000_000;

        report_state(
            &args("my-agent", "run-1", StateArg::Working, None),
            &dir,
            Some(cwd),
            t0,
        )
        .unwrap();
        let (compact, full) = listed(&dir, t0);
        assert_eq!(compact.len(), 1);
        let row = &compact[0];
        assert_eq!(row["sessionKey"], "reported:my-agent/run-1");
        assert_eq!(row["id"], "my-agent/run-1");
        assert_eq!(row["provider"], "reported");
        assert_eq!(row["reportedSource"], "my-agent");
        assert_eq!(row["status"], "Working");
        assert_eq!(row["projectPath"], "/work/demo-project");
        assert_eq!(row["sessionName"], "demo-project");
        assert_eq!(row["canStop"], false);
        assert!(row.get("pendingToolName").is_none());
        assert_eq!(full[0]["firstPrompt"], "");
        assert_eq!(full[0]["messageCount"], 0);

        report_state(
            &args("my-agent", "run-1", StateArg::Waiting, Some("shell")),
            &dir,
            Some(cwd),
            t0 + 1_000,
        )
        .unwrap();
        let (compact, _) = listed(&dir, t0 + 1_000);
        assert_eq!(compact[0]["status"], "NeedsAttention");
        assert_eq!(compact[0]["pendingToolName"], "shell");

        report_state(
            &args("my-agent", "run-1", StateArg::Working, None),
            &dir,
            Some(cwd),
            t0 + 2_000,
        )
        .unwrap();
        assert_eq!(listed(&dir, t0 + 2_000).0[0]["status"], "Working");
        report_state(
            &args("my-agent", "run-1", StateArg::Idle, None),
            &dir,
            Some(cwd),
            t0 + 3_000,
        )
        .unwrap();
        assert_eq!(listed(&dir, t0 + 3_000).0[0]["status"], "WaitingForInput");

        // Ended: gone at once.
        report_state(
            &args("my-agent", "run-1", StateArg::Ended, None),
            &dir,
            Some(cwd),
            t0 + 4_000,
        )
        .unwrap();
        assert!(listed(&dir, t0 + 4_000).0.is_empty());

        // A second session that stops reporting: gone once it expires.
        report_state(
            &args("my-agent", "run-2", StateArg::Working, None),
            &dir,
            Some(cwd),
            t0 + 5_000,
        )
        .unwrap();
        assert_eq!(listed(&dir, t0 + 5_000 + UNREGISTERED_TTL_MS).0.len(), 1);
        assert!(listed(&dir, t0 + 5_001 + UNREGISTERED_TTL_MS).0.is_empty());
    }

    /// Invalid values and `--dry-run` without a target are usage errors
    /// (exit 2, contract v1), refused by the parser; valid forms parse.
    #[test]
    fn invalid_report_arguments_are_usage_errors() {
        use clap::Parser;
        let parse = |rest: &[&str]| {
            let mut argv = vec!["c9watch", "report"];
            argv.extend_from_slice(rest);
            super::super::Cli::try_parse_from(argv)
        };
        for bad in [
            &["--source", "Bad Name", "--session", "s", "--state", "idle"][..],
            &["--source", "pi", "--session", "s", "--state", "idle"],
            &["--source", "x", "--session", "../s", "--state", "idle"],
            &[
                "--source",
                "x",
                "--session",
                "s",
                "--state",
                "waiting",
                "--tool",
                "rm -rf",
            ],
            &[
                "--source",
                "x",
                "--session",
                "s",
                "--state",
                "idle",
                "--project",
                "rel",
            ],
            &["--source", "x", "--session", "s", "--state", "nope"],
            &["--dry-run"],
            &[
                "--dry-run",
                "--source",
                "x",
                "--session",
                "s",
                "--state",
                "idle",
            ],
        ] {
            let error = parse(bad).err().unwrap_or_else(|| panic!("{bad:?} parsed"));
            assert_eq!(error.exit_code(), 2, "{bad:?}");
        }
        for good in [
            &[
                "--source",
                "x",
                "--session",
                "s",
                "--state",
                "waiting",
                "--tool",
                "shell",
            ][..],
            &[
                "--source",
                "codex",
                "--session",
                "S-1",
                "--state",
                "idle",
                "--project",
                "/w",
            ],
            &["--install", "codex", "--dry-run"],
            &["--uninstall", "codex", "--dry-run"],
            &["--from", "codex"],
        ] {
            assert!(parse(good).is_ok(), "{good:?}");
        }
    }

    #[test]
    fn flag_reports_are_checked() {
        let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dir = tmp.path().join("reports");
        let t0 = 1_800_000_000_000;
        let run = |a: ReportArgs| report_state(&a, &dir, Some(Path::new("/w")), t0);
        assert!(run(args("Bad Name", "s", StateArg::Working, None)).is_err());
        assert!(run(args("pi", "s", StateArg::Working, None)).is_err());
        assert!(run(args("x", "../s", StateArg::Working, None)).is_err());
        assert!(run(args("x", "s", StateArg::Working, Some("shell"))).is_err());
        assert!(run(args("x", "s", StateArg::Waiting, Some("rm -rf"))).is_err());
        let mut relative = args("x", "s", StateArg::Working, None);
        relative.project = Some("rel".into());
        assert!(run(relative).is_err());
        assert!(!dir.exists(), "a refused report writes nothing");

        // Codex and Cursor reports are accepted, but never listed as rows of
        // their own, and keep no project path.
        run(args(
            "codex",
            "019F0000-0000-7000-8000-00000000AAAA",
            StateArg::Waiting,
            None,
        ))
        .unwrap();
        let snapshot = ReportSnapshot::load(&dir, t0);
        assert!(snapshot.unregistered_sessions().is_empty());
        let record = snapshot
            .for_session(
                crate::session::SessionProvider::Codex,
                "019f0000-0000-7000-8000-00000000aaaa",
            )
            .unwrap();
        assert_eq!(record.project_path, None);
        assert_eq!(record.status(), Some(SessionStatus::NeedsAttention));
    }
}
