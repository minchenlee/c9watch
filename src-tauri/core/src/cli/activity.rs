//! `c9watch activity <key>`: the activity timeline of one session.
//!
//! The work is in `session::activity`; this file resolves the session
//! reference and prints the result.
//!
//! `activity` writes nothing. It does not use the reference resolution of
//! `view` and `tasks` (`session_ref`), because that lists Codex threads
//! through the archive, which writes `~/.codex/c9watch-archive-cache.json`,
//! and probes OpenCode over HTTP. It lists only the files of the providers
//! that have an activity extractor, by name (`session::activity::session_ids_in`).
//!
//! A session whose records are gone is answered from the local index (M14),
//! opened read only: the stored summary with `events: []` and
//! `sourceGone: true`. It is reached by a session key or a full id; a
//! shorter prefix only matches files, so it cannot name a gone session.

use super::session_ref::split_provider_scoped;
use crate::session::activity::{
    activity_providers, compact, session_activity_with_index, session_ids_in, SessionActivity,
};
use crate::session::local_index::read::gone_activity;
use crate::session::{SessionIdentity, SessionProvider};
use chrono::{DateTime, Utc};
use std::path::Path;

pub(super) fn cmd_activity(
    reference: &str,
    compact: bool,
    since: Option<Since>,
    pretty: bool,
) -> Result<(), String> {
    if super::report::is_reported_reference(reference) {
        return Err(super::report::NO_CONVERSATION.into());
    }
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let index_path = crate::session::local_index::default_index_path();
    let activity = activity_output_with_index(&home, index_path.as_deref(), reference, compact)?;
    match since {
        None => super::print_json(&activity, pretty),
        Some(since) => {
            let value = serde_json::to_value(&activity)
                .map_err(|e| format!("Failed to serialize output: {e}"))?;
            super::print_json(&since_window(value, since.at(Utc::now())), pretty)
        }
    }
}

/// `activity --since`: a time, or an age counted back from now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Since {
    At(DateTime<Utc>),
    Ago(chrono::Duration),
}

impl Since {
    /// The time this stands for, with `now` for an age.
    pub fn at(self, now: DateTime<Utc>) -> DateTime<Utc> {
        match self {
            Since::At(at) => at,
            Since::Ago(age) => now - age,
        }
    }
}

/// Reads `--since`: an RFC 3339 time (`2026-12-18T09:00:00Z`), Unix
/// milliseconds (`1766048400000`), or an age (`45s`, `30m`, `2h`, `1d`).
pub fn parse_since(value: &str) -> Result<Since, String> {
    let value = value.trim();
    if let Ok(at) = DateTime::parse_from_rfc3339(value) {
        return Ok(Since::At(at.with_timezone(&Utc)));
    }
    if let Ok(ms) = value.parse::<i64>() {
        return DateTime::from_timestamp_millis(ms)
            .map(Since::At)
            .ok_or_else(|| format!("{value} is not a time in Unix milliseconds"));
    }
    let split = value.len().saturating_sub(1);
    if let (Ok(n), Some(unit)) = (value[..split].parse::<i64>(), value.get(split..)) {
        let age = match unit {
            "s" => chrono::Duration::try_seconds(n),
            "m" => chrono::Duration::try_minutes(n),
            "h" => chrono::Duration::try_hours(n),
            "d" => chrono::Duration::try_days(n),
            _ => None,
        };
        if let Some(age) = age.filter(|_| n >= 0) {
            return Ok(Since::Ago(age));
        }
    }
    Err(format!(
        "expected an RFC 3339 time, Unix milliseconds, or an age such as 30m, 2h or 1d; got '{value}'"
    ))
}

/// `activity` output (`value`) with only the events at or after `since`,
/// and `window`: their totals. `summary` stays the whole session's.
pub(super) fn since_window(
    mut value: serde_json::Value,
    since: DateTime<Utc>,
) -> serde_json::Value {
    use serde_json::{json, Value};
    let after = |event: &Value| {
        event["timestamp"]
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .is_some_and(|t| t.with_timezone(&Utc) >= since)
    };
    let events: Vec<Value> = value["events"]
        .as_array()
        .map(|all| all.iter().filter(|e| after(e)).cloned().collect())
        .unwrap_or_default();
    let count = |kind: &str| events.iter().filter(|e| e["kind"] == kind).count();
    let mut files: Vec<&str> = Vec::new();
    for event in events.iter().filter(|e| e["kind"] == "fileEdit") {
        if let Some(path) = event["path"].as_str() {
            if !files.contains(&path) {
                files.push(path);
            }
        }
    }
    let failed = events
        .iter()
        .filter(|e| e["kind"] == "command" && e["status"] == "error")
        .count();
    let window = json!({
        "since": since.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "events": events.len(),
        "prompts": count("prompt"),
        "fileEdits": count("fileEdit"),
        "filesChanged": files,
        "commands": count("command"),
        "failedCommands": failed,
        "subagents": count("subagent"),
        "toolCalls": count("toolCall"),
        "waits": count("wait"),
        "turnEnds": count("turnEnd"),
    });
    if let Some(object) = value.as_object_mut() {
        object.insert("window".into(), window);
        object.insert("events".into(), Value::Array(events));
    }
    value
}

/// [`activity_output_with_index`] without a local index.
#[cfg(test)]
fn activity_output(
    home: &Path,
    reference: &str,
    drop_content: bool,
) -> Result<SessionActivity, String> {
    activity_output_with_index(home, None, reference, drop_content)
}

/// The timeline of the session `reference` names, read under `home`; for a
/// session whose records are gone, the summary kept in the local index at
/// `index_path` (read only).
fn activity_output_with_index(
    home: &Path,
    index_path: Option<&Path>,
    reference: &str,
    drop_content: bool,
) -> Result<SessionActivity, String> {
    let activity = match resolve(home, reference) {
        Ok((session_id, provider)) => {
            session_activity_with_index(home, &session_id, provider, index_path)?
        }
        Err(error) => gone_by_full_id(index_path, reference).ok_or(error)?,
    };
    Ok(if drop_content {
        compact(activity)
    } else {
        activity
    })
}

/// A full id without a provider that matches no file: the gone session the
/// index holds under that id, when exactly one provider has one. (With a
/// key, `resolve` passes a full id on and the extractor's error leads to
/// the same lookup.)
fn gone_by_full_id(index_path: Option<&Path>, reference: &str) -> Option<SessionActivity> {
    let index_path = index_path?;
    if reference.len() < 32 || split_provider_scoped(reference).is_some() {
        return None;
    }
    // `gone_activity` takes a Codex id in any case, as the live path does.
    let mut found: Vec<SessionActivity> = activity_providers()
        .iter()
        .filter_map(|provider| gone_activity(index_path, *provider, reference))
        .collect();
    (found.len() == 1).then(|| found.remove(0))
}

/// The session `reference` names: a session key (`provider:id`, the id or a
/// unique prefix of it), or an id or a unique prefix without a provider.
///
/// - A key of a provider without an extractor goes straight to its "not
///   supported" error.
/// - A key looks only at that provider's files. An id that matches no file
///   but is as long as a full id (32 characters or more) is passed on, and
///   the extractor says that it found no session.
/// - Without a provider, both providers' files are looked at. An id that is
///   in both is ambiguous: the key says which one.
/// - An id that equals one session's id is that session, even when longer
///   ids start with it.
/// - An empty reference, or a provider key with no id (`codex:`), is an
///   error.
pub(super) fn resolve(home: &Path, reference: &str) -> Result<(String, SessionProvider), String> {
    if reference.trim().is_empty() {
        return Err(
            "Empty session reference; pass a session key such as claudeCode:<id> or codex:<id>"
                .to_string(),
        );
    }
    if let Some(provider) = reference
        .strip_suffix(':')
        .and_then(SessionProvider::from_key)
    {
        return Err(format!(
            "No session id after '{reference}'; pass a session key such as {}:<id>",
            provider.as_key()
        ));
    }
    let (providers, prefix): (Vec<SessionProvider>, &str) = match split_provider_scoped(reference) {
        Some((provider, prefix)) if activity_providers().contains(&provider) => {
            (vec![provider], prefix)
        }
        Some((provider, prefix)) => return Ok((prefix.to_string(), provider)),
        None => (activity_providers(), reference),
    };
    let scoped = providers.len() == 1;
    let mut matches: Vec<SessionIdentity> = Vec::new();
    for provider in &providers {
        for id in session_ids_in(home, *provider, prefix)? {
            matches.push(SessionIdentity::new(*provider, id));
        }
    }
    let exact: Vec<&SessionIdentity> = matches
        .iter()
        .filter(|identity| identity.session_id == prefix)
        .collect();
    if let [identity] = exact.as_slice() {
        return Ok((identity.session_id.clone(), identity.provider));
    }
    let scope = providers
        .iter()
        .map(|provider| provider.label())
        .collect::<Vec<_>>()
        .join(" and ");
    match matches.as_slice() {
        [] if scoped && prefix.len() >= 32 => Ok((prefix.to_string(), providers[0])),
        [] if prefix.len() >= 32 => Err(format!(
            "No session found matching '{reference}'; pass a session key such as \
             claudeCode:{reference} or codex:{reference}"
        )),
        [] => Err(format!(
            "No session found matching prefix '{reference}' across {scope}"
        )),
        [identity] => Ok((identity.session_id.clone(), identity.provider)),
        many => Err(format!(
            "Ambiguous session ID prefix '{reference}' matches {} sessions across {scope}",
            many.len()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::activity::test_support::{corpus_session_id, staged_corpus_home};
    use crate::session::corpus_support::tree_snapshot;

    const FULL_ID: &str = "00000000-0000-4000-8000-00000000ffff";

    #[test]
    fn since_takes_a_time_milliseconds_or_an_age() {
        let now = DateTime::parse_from_rfc3339("2026-12-18T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let at = |v: &str| parse_since(v).unwrap().at(now).to_rfc3339();
        assert_eq!(at("2026-12-18T09:30:00+08:00"), "2026-12-18T01:30:00+00:00");
        assert_eq!(at("1797595200000"), "2026-12-18T12:00:00+00:00");
        assert_eq!(at("45s"), "2026-12-18T11:59:15+00:00");
        assert_eq!(at("30m"), "2026-12-18T11:30:00+00:00");
        assert_eq!(at("2h"), "2026-12-18T10:00:00+00:00");
        assert_eq!(at("1d"), "2026-12-17T12:00:00+00:00");
        for bad in ["", "soon", "2w", "-1h", "h", "2026-12-18"] {
            assert!(parse_since(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn since_window_keeps_later_events_and_counts_them() {
        let value = serde_json::json!({
            "schema": 1,
            "summary": {"commands": 3},
            "events": [
                {"seq": 0, "timestamp": "2026-01-01T00:00:00.000Z", "kind": "prompt"},
                {"seq": 1, "timestamp": "2026-01-01T00:10:00.000Z", "kind": "command", "status": "ok"},
                {"seq": 2, "timestamp": "2026-01-01T00:20:00.000Z", "kind": "command", "status": "error"},
                {"seq": 3, "timestamp": "2026-01-01T00:21:00.000Z", "kind": "fileEdit", "path": "/a"},
                {"seq": 4, "timestamp": "2026-01-01T00:22:00.000Z", "kind": "fileEdit", "path": "/a"},
                {"seq": 5, "timestamp": "2026-01-01T00:23:00.000Z", "kind": "fileEdit", "path": "/b"},
                {"seq": 6, "timestamp": "2026-01-01T00:24:00.000Z", "kind": "subagent"},
                {"seq": 7, "timestamp": "2026-01-01T00:25:00.000Z", "kind": "turnEnd"}
            ]
        });
        let since = DateTime::parse_from_rfc3339("2026-01-01T00:20:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let out = since_window(value, since);
        let seqs: Vec<i64> = out["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["seq"].as_i64().unwrap())
            .collect();
        assert_eq!(seqs, [2, 3, 4, 5, 6, 7]);
        assert_eq!(
            out["window"],
            serde_json::json!({
                "since": "2026-01-01T00:20:00.000Z",
                "events": 6, "prompts": 0, "fileEdits": 3, "filesChanged": ["/a", "/b"],
                "commands": 1, "failedCommands": 1, "subagents": 1, "toolCalls": 0,
                "waits": 0, "turnEnds": 1
            })
        );
        // The whole session's summary is kept as it was.
        assert_eq!(out["summary"]["commands"], 3);
    }

    #[test]
    fn a_full_id_without_a_provider_asks_for_a_session_key() {
        let home = tempfile::tempdir().unwrap();
        let error = activity_output(home.path(), FULL_ID, false).unwrap_err();
        assert_eq!(
            error,
            format!(
                "No session found matching '{FULL_ID}'; pass a session key such as \
                 claudeCode:{FULL_ID} or codex:{FULL_ID}"
            )
        );
    }

    #[test]
    fn an_unknown_prefix_is_a_not_found_error() {
        let home = tempfile::tempdir().unwrap();
        let cases = [
            ("claudeCode:nope", "across Claude Code"),
            ("codex:nope", "across Codex"),
            ("nope", "across Claude Code and Codex"),
        ];
        for (reference, scope) in cases {
            let error = activity_output(home.path(), reference, false).unwrap_err();
            assert_eq!(
                error,
                format!("No session found matching prefix '{reference}' {scope}")
            );
        }
    }

    /// Before: `""` was a prefix of every session ("Ambiguous ... matches
    /// 9 sessions"), and `claudeCode:` was searched as a literal prefix
    /// across both providers.
    #[test]
    fn an_empty_reference_or_a_key_without_an_id_is_an_error() {
        let (_tmp, home) = staged_corpus_home(SessionProvider::ClaudeCode);
        for reference in ["", "  "] {
            assert_eq!(
                activity_output(&home, reference, false).unwrap_err(),
                "Empty session reference; pass a session key such as claudeCode:<id> or codex:<id>"
            );
        }
        for (reference, key) in [
            ("claudeCode:", "claudeCode"),
            ("codex:", "codex"),
            ("cursor:", "cursor"),
        ] {
            assert_eq!(
                activity_output(&home, reference, false).unwrap_err(),
                format!("No session id after '{reference}'; pass a session key such as {key}:<id>")
            );
        }
    }

    /// Codex ids are listed in lower case and found in any case, also from
    /// a file named in upper case. Before: the lower-case id was listed,
    /// then "not found"; an upper-case prefix matched nothing.
    #[test]
    fn a_codex_id_in_any_case_resolves() {
        let home = tempfile::tempdir().unwrap();
        let id = "0199aaaa-0000-7000-8000-00000000000a";
        let upper = id.to_ascii_uppercase();
        let day = home.path().join(".codex/sessions/2026/03/01");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(
            day.join(format!("rollout-2026-03-01T10-00-00-{upper}.jsonl")),
            r#"{"timestamp":"2026-03-01T10:00:00.000Z","type":"session_meta","payload":{"id":"synthetic"}}"#,
        )
        .unwrap();
        for reference in [
            id.to_string(),
            upper.clone(),
            upper[..8].to_string(),
            format!("codex:{upper}"),
            format!("codex:{}", &id[..8]),
        ] {
            let activity = activity_output(home.path(), &reference, false).unwrap();
            assert_eq!(activity.session_key, format!("codex:{id}"), "{reference}");
        }
    }

    #[test]
    fn a_provider_without_activity_is_an_error() {
        let home = tempfile::tempdir().unwrap();
        for provider in [SessionProvider::Cursor, SessionProvider::Pi] {
            for id in [FULL_ID, "abc"] {
                let key = format!("{}:{id}", provider.as_key());
                let error = activity_output(home.path(), &key, false).unwrap_err();
                assert_eq!(
                    error,
                    format!(
                        "activity is not supported for {} sessions (supported: Claude Code, Codex)",
                        provider.label()
                    )
                );
            }
        }
        // An OpenCode key is not resolved at all: no HTTP probe.
        let error = activity_output(home.path(), "opencode:ses_f835ea1f8ffelnS2uzHgkM9qUq", true)
            .unwrap_err();
        assert_eq!(
            error,
            "activity is not supported for OpenCode sessions (supported: Claude Code, Codex)"
        );
    }

    /// A session key, a bare id and a prefix all reach the provider's
    /// extractor; a full id with no record gets the extractor's error.
    #[test]
    fn a_session_key_selects_the_provider() {
        for provider in activity_providers() {
            let (_tmp, home) = staged_corpus_home(provider);
            let id = corpus_session_id(provider);
            let key = format!("{}:{id}", provider.as_key());
            for reference in [
                key.clone(),
                id.clone(),
                id[..8].to_string(),
                format!("{}:{}", provider.as_key(), &id[..8]),
            ] {
                let activity = activity_output(&home, &reference, false).unwrap();
                assert_eq!(activity.session_key, key, "{reference}");
                assert_eq!(activity.provider, provider);
                assert_eq!(activity.schema, 1);
                assert!(!activity.events.is_empty());
            }
            let missing = format!("{}:{FULL_ID}", provider.as_key());
            let error = activity_output(&home, &missing, false).unwrap_err();
            let expected = match provider {
                SessionProvider::ClaudeCode => {
                    format!("No Claude Code transcript found for session {FULL_ID}")
                }
                _ => format!("Codex session {FULL_ID} not found"),
            };
            assert_eq!(error, expected);
        }
    }

    #[test]
    fn an_id_in_both_providers_needs_a_key_and_an_exact_id_wins() {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join(".claude/projects/-synthetic");
        std::fs::create_dir_all(&project).unwrap();
        let shared = "00000000-0000-7000-8000-0000000000aa";
        std::fs::write(project.join(format!("{shared}.jsonl")), "").unwrap();
        std::fs::write(project.join(format!("{shared}0.jsonl")), "").unwrap();
        std::fs::write(project.join(format!("agent-{shared}.jsonl")), "").unwrap();
        let sessions = home.path().join(".codex/sessions/2026/03/01");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(
            sessions.join(format!("rollout-2026-03-01T10-00-00-{shared}.jsonl")),
            "",
        )
        .unwrap();
        assert_eq!(
            resolve(home.path(), shared).unwrap_err(),
            format!(
                "Ambiguous session ID prefix '{shared}' matches 3 sessions across Claude Code and Codex"
            )
        );
        assert_eq!(
            resolve(home.path(), &format!("claudeCode:{shared}")).unwrap(),
            (shared.to_string(), SessionProvider::ClaudeCode)
        );
        assert_eq!(
            resolve(home.path(), &format!("codex:{shared}")).unwrap(),
            (shared.to_string(), SessionProvider::Codex)
        );
        assert_eq!(
            resolve(home.path(), &format!("claudeCode:{}", &shared[..10])).unwrap_err(),
            format!(
                "Ambiguous session ID prefix 'claudeCode:{}' matches 2 sessions across Claude Code",
                &shared[..10]
            )
        );
    }

    /// `activity` writes nothing under the home directory, whatever the
    /// reference, also with the records of both providers in one home
    /// (where the `view` resolver writes the Codex archive cache).
    #[test]
    fn activity_writes_nothing() {
        let (_claude_tmp, claude_home) = staged_corpus_home(SessionProvider::ClaudeCode);
        let (_codex_tmp, codex_home) = staged_corpus_home(SessionProvider::Codex);
        // The corpus homes can be merged: the ids are unique.
        crate::session::corpus_support::copy_tree(&codex_home, &claude_home);
        let home = claude_home;
        let claude = corpus_session_id(SessionProvider::ClaudeCode);
        let codex = corpus_session_id(SessionProvider::Codex);
        let before = tree_snapshot(&home);
        let references = [
            format!("claudeCode:{claude}"),
            format!("codex:{codex}"),
            format!("claudeCode:{}", &claude[..6]),
            format!("codex:{}", &codex[..6]),
            claude.clone(),
            codex.clone(),
            codex[..20].to_string(),
            format!("claudeCode:{FULL_ID}"),
            format!("codex:{FULL_ID}"),
            FULL_ID.to_string(),
            "nope".to_string(),
            "00000000".to_string(),
            format!("cursor:{FULL_ID}"),
        ];
        for reference in &references {
            for drop_content in [false, true] {
                let _ = activity_output(&home, reference, drop_content);
            }
            assert!(
                tree_snapshot(&home) == before,
                "{reference} wrote to the home"
            );
        }
        assert!(!home.join(".codex/c9watch-archive-cache.json").exists());
        // Both samples resolve in the merged home.
        assert!(activity_output(&home, &claude, false).is_ok());
        assert!(activity_output(&home, &codex, false).is_ok());
    }

    /// A session whose transcript is gone is answered from the local index
    /// by a session key and by a full id, not by a shorter prefix; nothing
    /// under the home or in the index is written.
    #[test]
    fn a_gone_session_is_answered_from_the_local_index() {
        use crate::session::activity::ActivitySummary;
        use crate::session::local_index::{index_path_in, LocalIndex, SessionMetaInput, SourceRef};

        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(home.join(".claude/projects/-work-app")).unwrap();
        let data = tempfile::tempdir().unwrap();
        let index_path = index_path_in(data.path());
        let identity = SessionIdentity::new(SessionProvider::ClaudeCode, FULL_ID);
        {
            let mut index = LocalIndex::open(&index_path).unwrap();
            let input = SessionMetaInput {
                project: Some("/work/app".into()),
                source: Some(SourceRef {
                    path: home
                        .join(format!(".claude/projects/-work-app/{FULL_ID}.jsonl"))
                        .to_string_lossy()
                        .into_owned(),
                    size: None,
                    mtime_ns: None,
                }),
                ..SessionMetaInput::new(identity.clone())
            };
            index.upsert_session(&input, 1).unwrap();
            let summary = ActivitySummary {
                turns: 2,
                commands: 3,
                ..ActivitySummary::default()
            };
            index.set_activity(&identity, &summary, "fp", 1).unwrap();
            index.mark_source_gone(&identity, 2).unwrap();
        }
        let before = tree_snapshot(&home);
        let index_before = std::fs::read(&index_path).unwrap();
        for reference in [format!("claudeCode:{FULL_ID}"), FULL_ID.to_string()] {
            for drop_content in [false, true] {
                let activity =
                    activity_output_with_index(&home, Some(&index_path), &reference, drop_content)
                        .unwrap();
                assert!(activity.source_gone, "{reference}");
                assert!(activity.events.is_empty());
                assert_eq!(activity.session_key, identity.key());
                assert_eq!(activity.summary.turns, 2);
            }
        }
        // A prefix only matches files: the gone session is not found.
        let error =
            activity_output_with_index(&home, Some(&index_path), &FULL_ID[..8], false).unwrap_err();
        assert!(
            error.starts_with("No session found matching prefix"),
            "{error}"
        );
        // Another provider's key does not reach this session.
        assert!(activity_output_with_index(
            &home,
            Some(&index_path),
            &format!("codex:{FULL_ID}"),
            false
        )
        .is_err());
        // Without the index, the M13 errors are unchanged.
        assert_eq!(
            activity_output(&home, &format!("claudeCode:{FULL_ID}"), false).unwrap_err(),
            format!("No Claude Code transcript found for session {FULL_ID}")
        );
        assert!(tree_snapshot(&home) == before, "activity wrote to the home");
        assert_eq!(std::fs::read(&index_path).unwrap(), index_before);
    }

    /// Review finding 4 (`cli_probe6.sh`): the live path matches a Codex id
    /// in any case, but a gone Codex session was reached only in lower
    /// case (the index stores the id as the rollout file name gives it).
    #[test]
    fn a_gone_codex_session_is_reached_by_an_id_in_any_case() {
        use crate::session::activity::ActivitySummary;
        use crate::session::local_index::{index_path_in, LocalIndex, SessionMetaInput, SourceRef};

        const CODEX_ID: &str = "0199aaaa-0000-7000-8000-00000000abcd";
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(home.join(".codex/sessions")).unwrap();
        let data = tempfile::tempdir().unwrap();
        let index_path = index_path_in(data.path());
        let identity = SessionIdentity::new(SessionProvider::Codex, CODEX_ID);
        {
            let mut index = LocalIndex::open(&index_path).unwrap();
            let input = SessionMetaInput {
                source: Some(SourceRef {
                    path: home
                        .join(format!(".codex/sessions/rollout-x-{CODEX_ID}.jsonl"))
                        .to_string_lossy()
                        .into_owned(),
                    size: None,
                    mtime_ns: None,
                }),
                ..SessionMetaInput::new(identity.clone())
            };
            index.upsert_session(&input, 1).unwrap();
            let summary = ActivitySummary {
                turns: 4,
                ..ActivitySummary::default()
            };
            index.set_activity(&identity, &summary, "fp", 1).unwrap();
            index.mark_source_gone(&identity, 2).unwrap();
        }
        let upper = CODEX_ID.to_ascii_uppercase();
        for reference in [
            format!("codex:{CODEX_ID}"),
            format!("codex:{upper}"),
            CODEX_ID.to_string(),
            upper.clone(),
        ] {
            let activity = activity_output_with_index(&home, Some(&index_path), &reference, false)
                .unwrap_or_else(|error| panic!("{reference}: {error}"));
            assert!(activity.source_gone, "{reference}");
            assert_eq!(activity.session_key, identity.key(), "{reference}");
            assert_eq!(activity.summary.turns, 4);
        }
        // Claude Code ids are not changed: the lower-case rule is Codex's.
        assert!(activity_output_with_index(
            &home,
            Some(&index_path),
            &format!("claudeCode:{upper}"),
            false
        )
        .is_err());
    }
}
