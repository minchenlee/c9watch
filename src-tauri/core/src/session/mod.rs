#[cfg(test)]
mod accuracy_matrix;
pub mod activity;
pub mod adapters;
mod agent_liveness;
pub mod alerts;
mod cache;
pub mod claude_files;
pub(crate) mod claude_usage;
pub use claude_files::{find_claude_session_file, find_claude_session_file_under};
pub mod agent_messages;
pub mod codex;
pub(crate) mod codex_daemon;
#[cfg(test)]
mod corpus_replay;
/// Corpus staging and golden comparison, shared with `src-tauri/tests/`.
#[cfg(test)]
#[path = "../../tests/support/corpus.rs"]
pub(crate) mod corpus_support;
pub mod cursor;
pub mod custom_names;
pub mod derived_from;
pub mod detector;
pub mod file_events;
#[cfg(test)]
mod health_replay;
pub mod herdr_core;
pub mod hidden_sessions;
#[cfg(test)]
mod hook_replay;
pub mod launched_by;
mod open_files;
pub mod opencode;
pub(crate) mod opencode_db;
pub(crate) mod opencode_service;
pub mod orchestrators;
mod parallel_lines;
pub mod parser;
pub mod permissions;
pub mod pi;
mod pi_liveness;
pub(crate) mod pid_check;
mod process_table;
pub(crate) mod record_health;
pub mod source;
pub mod status;
pub mod teammates;

pub(crate) use pid_check::pid_is_alive;

pub use custom_names::{CustomNames, CustomTitles};
pub use detector::LegacySessionSource;
pub use hidden_sessions::HiddenClaudeSession;
pub mod detector_cli;
pub use detector_cli::CliSessionSource;
pub mod changes;
mod command_files;
mod found_files;
mod git_output;
pub mod notification;
pub mod orchestrator;
pub mod rename;
pub mod repo;
pub mod report;
pub mod review;
mod review_code;
pub mod review_danger;
mod review_deletes;
mod review_launchers;
mod review_lists;
mod review_names;
mod review_options;
mod review_places;
mod review_programs;
mod review_rules;
mod review_runners;
pub mod review_runs;
mod review_scope;
mod review_sed;
mod review_shown;
pub mod review_subagents;
mod review_unseen;
mod review_work;
mod rollout_file;
pub mod scan_store;
mod shell;
mod shell_edits;
mod skipped_tests;
pub mod state;
pub mod tasks;
mod test_choice;
mod test_output;
pub mod transitions;

// Readers that the GUI and the engine both call; both need tokio.
#[cfg(feature = "gui")]
pub mod blocking;
#[cfg(any(feature = "gui", feature = "cli"))]
pub mod subscription_usage;
pub use parser::{
    extract_messages, parse_all_entries, parse_last_n_entries, parse_sessions_index, ImageBlock,
    MessageContent, MessageType, SessionEntry, SessionIndexEntry, SessionsIndex,
};
pub use permissions::PermissionChecker;
pub use source::{
    AgentKind, CliActivity, DetectedSession, DetectionDiagnostics, ProviderFilter, SessionIdentity,
    SessionKind, SessionProvider, SessionSource, SessionSurface,
};

/// Rename currently mutates Claude Code's native custom-title records.
/// Provider-aware callers must not accidentally route a Codex/Cursor ID into
/// that Claude-only write path. `None` remains a legacy Claude request, while
/// `validate_rename_request` adds the collision guard before any write.
pub fn validate_rename_provider(provider: Option<SessionProvider>) -> Result<(), String> {
    match provider {
        None => Ok(()),
        Some(provider) if adapters::capabilities(provider).rename => Ok(()),
        // The wording names the one provider with rename today.
        Some(provider) => Err(format!(
            "renaming is only supported for Claude Code sessions; got {provider:?}"
        )),
    }
}

pub(crate) fn validate_rename_request(
    provider: Option<SessionProvider>,
    session_id: &str,
    owners: &ProviderSourceOwners,
) -> Result<(), String> {
    validate_rename_provider(provider)?;
    if provider.is_none() && owners.has_non_claude_session(session_id) {
        return Err(format!(
            "renaming session {session_id} requires an explicit provider because the ID collides across providers"
        ));
    }
    Ok(())
}
pub use state::DetectorState;
pub use status::{
    determine_status, get_pending_tool_name, is_question_tool, SessionStatus, StatusCertainty,
};

pub mod history;
pub use history::{deep_search, get_history, DeepSearchHit, HistoryEntry};

mod codex_archive;
#[cfg(test)]
pub(crate) use codex_archive::default_sessions_root as codex_sessions_root;
pub mod cost;
pub mod local_index;
pub use cost::{get_cost_data, CostData};

/// Display name for a project path: its last component, or `"unknown"`.
pub(crate) fn project_name_from_path(path: &str) -> String {
    project_basename(path).unwrap_or("unknown").to_string()
}

/// The last component of a project path, when it has one.
pub(crate) fn project_basename(path: &str) -> Option<&str> {
    std::path::Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
}

pub(crate) fn codex_session_ids(home: &std::path::Path, prefix: &str) -> Vec<String> {
    codex_archive::load_default_listing(home)
        .into_iter()
        .filter(|snapshot| snapshot.thread_id.starts_with(prefix))
        .map(|snapshot| snapshot.thread_id)
        .collect()
}

pub(crate) fn cursor_session_ids(home: &std::path::Path, prefix: &str) -> Vec<String> {
    cursor::list_session_ids(home, prefix)
}

pub(crate) fn pi_session_ids(home: &std::path::Path, prefix: &str) -> Vec<String> {
    pi::pi_session_ids(home, prefix)
}

pub mod memory;
pub use memory::{get_memory_files, MemoryFile, ProjectMemory};

mod owners;
pub use owners::{global_provider_source_owners, ProviderSourceOwners};

pub mod enrichment;
pub use enrichment::{detect_and_enrich_sessions, Session};

pub mod sanitize;
pub use sanitize::strip_system_tags;

pub mod conversation;
pub mod sent_by;
pub mod tool_calls;
pub use conversation::{get_conversation_data, Conversation, ConversationMessage};

pub mod away;
pub mod subagents;
pub mod tree;
pub use subagents::{
    active_subagents_for_path, all_subagents_by_session, get_subagent_transcript, SubagentInfo,
    SubagentStatus, SubagentTranscript,
};

use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendMode {
    Auto,
    ForceCli,
    ForceLegacy,
}

pub fn mode_from_env() -> BackendMode {
    parse_mode(std::env::var("C9WATCH_DETECTOR_BACKEND").ok().as_deref())
}

fn parse_mode(value: Option<&str>) -> BackendMode {
    match value {
        Some("cli") => BackendMode::ForceCli,
        Some("legacy") => BackendMode::ForceLegacy,
        _ => BackendMode::Auto,
    }
}

pub(crate) fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            let candidate = &s[start..i];
            let parts: Vec<&str> = candidate.split('.').collect();
            if parts.len() == 3 {
                if let (Ok(maj), Ok(min), Ok(pat)) =
                    (parts[0].parse(), parts[1].parse(), parts[2].parse())
                {
                    return Some((maj, min, pat));
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn semver_supports_agents_json(v: (u32, u32, u32)) -> bool {
    // `claude agents --json` shipped in 2.1.145. 2.1.145–146 omit the `kind`
    // field (background-pinned sessions came in 2.1.147); CliAgent::kind has
    // a default so the older schema still parses.
    v >= (2, 1, 145)
}

pub fn probe_claude_supports_agents_json() -> bool {
    if !probe_version_supports() {
        return false;
    }
    probe_command_works()
}

/// `(size, modified ns, changed ns, identity)` of the file at `path`, when
/// that stamp is strong enough to tell an unchanged file from a replaced
/// one (`cache::has_strong_file_stamp`).
pub(crate) fn file_version(path: &std::path::Path) -> Option<(u64, u64, u64, u64)> {
    let version = cache::FileVersion::read(path).ok()?;
    version.supports_unchanged_fast_path().then_some(())?;
    Some((
        version.len,
        u64::try_from(version.modified_nanos).ok()?,
        u64::try_from(version.changed_nanos).ok()?,
        version.identity,
    ))
}

fn probe_version_supports() -> bool {
    use std::process::Stdio;
    use wait_timeout::ChildExt;
    // The PATH check at startup has just run the same `claude --version`.
    if let Some(output) = crate::claude_path::take_checked_version() {
        return parse_semver(&output)
            .map(semver_supports_agents_json)
            .unwrap_or(false);
    }
    let Ok(mut child) = Command::new("claude")
        .args(["--version"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    // Drain stdout on a bg thread to avoid pipe deadlock (same pattern as
    // detector_cli::detect). --version output is tiny, but the cost is trivial.
    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => return false,
    };
    let reader = std::thread::spawn(move || {
        let mut stdout = stdout;
        let mut buf = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut buf);
        buf
    });
    match child.wait_timeout(Duration::from_secs(2)) {
        Ok(Some(status)) if status.success() => {
            let buf = match reader.join() {
                Ok(b) => b,
                Err(_) => return false,
            };
            let s = String::from_utf8_lossy(&buf);
            parse_semver(&s)
                .map(semver_supports_agents_json)
                .unwrap_or(false)
        }
        _ => {
            let _ = child.kill();
            // Reap to avoid leaving a zombie on Unix.
            let _ = child.wait();
            let _ = reader.join();
            false
        }
    }
}

fn probe_command_works() -> bool {
    detector_cli::probe_agents_command()
}

pub fn create_session_source() -> Box<dyn SessionSource> {
    use crate::session::detector::LegacySessionSource;
    use crate::session::detector_cli::CliSessionSource;
    match mode_from_env() {
        BackendMode::ForceCli => Box::new(CliSessionSource::new()),
        BackendMode::ForceLegacy => Box::new(LegacySessionSource::new().expect("legacy ctor")),
        BackendMode::Auto => {
            if probe_claude_supports_agents_json() {
                Box::new(CliSessionSource::new())
            } else {
                Box::new(LegacySessionSource::new().expect("legacy ctor"))
            }
        }
    }
}

#[cfg(test)]
mod factory_tests {
    use super::*;

    #[test]
    fn rename_provider_validation_is_claude_only() {
        assert!(validate_rename_provider(None).is_ok());
        assert!(validate_rename_provider(Some(SessionProvider::ClaudeCode)).is_ok());
        assert!(validate_rename_provider(Some(SessionProvider::Codex)).is_err());
        assert!(validate_rename_provider(Some(SessionProvider::Cursor)).is_err());
    }

    #[test]
    fn legacy_rename_is_rejected_for_a_cross_provider_collision() {
        const SESSION_ID: &str = "cccccccc-cccc-cccc-cccc-cccccccccccc";
        let temp = tempfile::tempdir().unwrap();
        let transcript_dir = temp
            .path()
            .join("synthetic-project")
            .join("agent-transcripts")
            .join(SESSION_ID);
        std::fs::create_dir_all(&transcript_dir).unwrap();
        std::fs::write(
            transcript_dir.join(format!("{SESSION_ID}.jsonl")),
            r#"{"role":"user","message":{"content":[{"type":"text","text":"collision fixture"}]}}
"#,
        )
        .unwrap();

        let cursor =
            crate::session::cursor::CursorSessionSource::at_root(temp.path().to_path_buf());
        assert!(cursor.contains_session_id(SESSION_ID));
        let owners = ProviderSourceOwners::from_test_sources(None, Some(cursor), None);

        assert!(validate_rename_request(None, SESSION_ID, &owners).is_err());
        assert!(
            validate_rename_request(Some(SessionProvider::ClaudeCode), SESSION_ID, &owners).is_ok()
        );
    }

    #[test]
    fn parse_semver_extracts_triple_from_cc_output() {
        assert_eq!(parse_semver("2.1.150 (Claude Code)\n"), Some((2, 1, 150)));
    }

    #[test]
    fn parse_semver_handles_no_version_line() {
        assert_eq!(parse_semver("not a version string"), None);
    }

    #[test]
    fn parse_semver_handles_extra_text() {
        assert_eq!(
            parse_semver("Claude Code 2.2.0 — build abc"),
            Some((2, 2, 0))
        );
    }

    #[test]
    fn version_gate_accepts_2_1_145() {
        assert!(semver_supports_agents_json((2, 1, 145)));
    }

    #[test]
    fn version_gate_accepts_2_1_150() {
        assert!(semver_supports_agents_json((2, 1, 150)));
    }

    #[test]
    fn version_gate_accepts_2_2_0() {
        assert!(semver_supports_agents_json((2, 2, 0)));
    }

    #[test]
    fn version_gate_rejects_2_1_144() {
        assert!(!semver_supports_agents_json((2, 1, 144)));
    }

    #[test]
    fn mode_from_env_defaults_to_auto() {
        assert_eq!(parse_mode(None), BackendMode::Auto);
        assert_eq!(parse_mode(Some("garbage")), BackendMode::Auto);
        assert_eq!(parse_mode(Some("auto")), BackendMode::Auto);
    }

    #[test]
    fn mode_from_env_recognizes_cli_and_legacy() {
        assert_eq!(parse_mode(Some("cli")), BackendMode::ForceCli);
        assert_eq!(parse_mode(Some("legacy")), BackendMode::ForceLegacy);
    }
}
