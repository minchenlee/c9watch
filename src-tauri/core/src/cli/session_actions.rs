//! `c9watch open` and `c9watch rename`: the two session actions the app
//! has besides stop.
//!
//! `open` focuses the terminal, pane or editor a live session runs in
//! (`actions::open_session_by_key`, the same code the app's Open button
//! and the phone's `openSession` run). The pid and project path come from
//! c9watch's own detection, never from the caller.
//!
//! `rename` gives a session a title (`session::rename`, the same code as
//! the app's rename): Claude Code's own `custom-title` record plus
//! c9watch's custom titles file. It works on past sessions too.

use super::contract;
use super::session_ref::{resolve_session_reference_lightweight, split_provider_scoped};
use crate::session::{self, DetectedSession, SessionProvider};

/// What `open` was given and the live session it names.
///
/// `reference` is a PID, a session key (`provider:id`), a full session id
/// or a unique prefix of one (optionally `provider:prefix`). Only live
/// sessions that detection reports count.
pub(super) fn live_session_key(
    reference: &str,
    sessions: &[DetectedSession],
) -> Result<String, String> {
    let reference = reference.trim();
    if reference.is_empty() {
        return Err("session required: a PID, a session key or a session id prefix".into());
    }
    if let Ok(pid) = reference.parse::<u32>() {
        let keys = unique_keys(sessions.iter().filter(|s| s.pid == pid));
        return match keys.as_slice() {
            [key] => Ok(key.clone()),
            [] => Err(format!("No live session runs as PID {pid}")),
            _ => Err(format!(
                "PID {pid} runs {} sessions ({}); name one by its key",
                keys.len(),
                keys.join(", ")
            )),
        };
    }
    let (provider, prefix) = split_provider_scoped(reference)
        .map_or((None, reference), |(provider, rest)| (Some(provider), rest));
    let keys = unique_keys(sessions.iter().filter(|s| {
        provider.is_none_or(|p| p == s.provider)
            && s.session_id
                .as_deref()
                .is_some_and(|id| id.starts_with(prefix))
    }));
    // A full key or id wins over longer ids it is a prefix of.
    let exact: Vec<String> = keys
        .iter()
        .filter(|key| key.split_once(':').is_some_and(|(_, id)| id == prefix))
        .cloned()
        .collect();
    let keys = if exact.is_empty() { keys } else { exact };
    match keys.as_slice() {
        [key] => Ok(key.clone()),
        [] => Err(format!("No live session matches '{reference}'")),
        _ => Err(format!(
            "Ambiguous session reference '{reference}' matches {} live sessions: {}",
            keys.len(),
            keys.join(", ")
        )),
    }
}

fn unique_keys<'a>(sessions: impl Iterator<Item = &'a DetectedSession>) -> Vec<String> {
    let mut keys: Vec<String> = sessions.filter_map(DetectedSession::identity_key).collect();
    keys.sort();
    keys.dedup();
    keys
}

/// What `open` prints once the jump ran: `{schema, opened: true, sessionKey}`.
pub(super) fn open_output(
    reference: &str,
    resolve: impl FnOnce() -> Result<Vec<DetectedSession>, String>,
    open: impl FnOnce(&str, Vec<DetectedSession>) -> Result<(), String>,
) -> Result<serde_json::Value, String> {
    let sessions = resolve()?;
    let key = live_session_key(reference, &sessions)?;
    open(&key, sessions)?;
    Ok(serde_json::json!({
        "schema": contract::OUTPUT_SCHEMA,
        "opened": true,
        "sessionKey": key,
    }))
}

pub(super) fn cmd_open(reference: &str, pretty: bool) -> Result<(), String> {
    let output = open_output(
        reference,
        || {
            session::create_session_source()
                .detect()
                .map(|(detected, _)| detected)
                .map_err(|e| format!("Failed to detect sessions: {e}"))
        },
        |key, sessions| crate::actions::open_session_by_key(key, None, || Ok(sessions)),
    )?;
    super::print_json(&output, pretty)
}

/// The longest title `rename` takes, in characters.
pub(super) const MAX_TITLE_CHARS: usize = 200;

/// Checks the new title: one line, not blank, at most [`MAX_TITLE_CHARS`].
pub(super) fn checked_title(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("the new name is empty".into());
    }
    if name.chars().any(char::is_control) {
        return Err("the new name must be one line without control characters".into());
    }
    if name.chars().count() > MAX_TITLE_CHARS {
        return Err(format!(
            "the new name is longer than {MAX_TITLE_CHARS} characters"
        ));
    }
    Ok(name.to_string())
}

/// What `rename` prints: `{schema, renamed: true, sessionKey, name}`.
/// `write` stores the title for the resolved session id.
pub(super) fn rename_output(
    resolved: (String, Option<SessionProvider>),
    reference: &str,
    name: &str,
    write: impl FnOnce(&str, &str) -> Result<(), String>,
) -> Result<serde_json::Value, String> {
    let name = checked_title(name)?;
    let (session_id, provider) = resolved;
    let Some(provider) = provider else {
        return Err(format!(
            "cannot tell which harness '{reference}' belongs to; name it as claudeCode:<session-id>"
        ));
    };
    session::validate_rename_provider(Some(provider))?;
    write(&session_id, &name)?;
    Ok(serde_json::json!({
        "schema": contract::OUTPUT_SCHEMA,
        "renamed": true,
        "sessionKey": session::SessionIdentity::new(provider, session_id).key(),
        "name": name,
    }))
}

pub(super) fn cmd_rename(reference: &str, name: &str, pretty: bool) -> Result<(), String> {
    // Check the name before any record is read.
    checked_title(name)?;
    let resolved = resolve_session_reference_lightweight(reference)?;
    let output = rename_output(resolved, reference, name, |id, title| {
        session::rename::write_session_title(id, title)
    })?;
    super::print_json(&output, pretty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn detected(pid: u32, provider: SessionProvider, id: &str) -> DetectedSession {
        let mut s = DetectedSession::with_legacy_defaults(
            pid,
            PathBuf::from("/work/proj"),
            PathBuf::from("/work/proj"),
            Some(id.to_string()),
            "proj".into(),
        );
        s.provider = provider;
        s
    }

    fn live() -> Vec<DetectedSession> {
        vec![
            detected(10, SessionProvider::ClaudeCode, "aaaa1111-0000"),
            detected(11, SessionProvider::ClaudeCode, "aaaa2222-0000"),
            detected(12, SessionProvider::Codex, "bbbb1111-0000"),
            detected(13, SessionProvider::Codex, "aaaa1111-0000"),
        ]
    }

    #[test]
    fn resolves_a_pid_a_key_and_a_unique_prefix() {
        let live = live();
        assert_eq!(
            live_session_key("11", &live).unwrap(),
            "claudeCode:aaaa2222-0000"
        );
        assert_eq!(
            live_session_key("codex:aaaa1111-0000", &live).unwrap(),
            "codex:aaaa1111-0000"
        );
        assert_eq!(
            live_session_key("bbbb", &live).unwrap(),
            "codex:bbbb1111-0000"
        );
        assert_eq!(
            live_session_key("claudeCode:aaaa1", &live).unwrap(),
            "claudeCode:aaaa1111-0000"
        );
    }

    #[test]
    fn refuses_an_ambiguous_or_unknown_reference() {
        let live = live();
        let err = live_session_key("aaaa", &live).unwrap_err();
        assert!(err.contains("matches 3 live sessions"), "{err}");
        // The same id under two providers needs the key.
        let err = live_session_key("aaaa1111-0000", &live).unwrap_err();
        assert!(err.contains("Ambiguous"), "{err}");
        assert!(live_session_key("cccc", &live)
            .unwrap_err()
            .contains("No live session"));
        assert!(live_session_key("99", &live)
            .unwrap_err()
            .contains("PID 99"));
        assert!(live_session_key("  ", &live).is_err());
    }

    #[test]
    fn open_runs_the_jump_for_the_resolved_key_only() {
        let mut ran = None;
        let out = open_output(
            "bbbb",
            || Ok(live()),
            |key, _| {
                ran = Some(key.to_string());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(ran.as_deref(), Some("codex:bbbb1111-0000"));
        assert_eq!(out["opened"], true);
        assert_eq!(out["sessionKey"], "codex:bbbb1111-0000");
        assert_eq!(out["schema"], 1);
        crate::cli::contract::tests::assert_valid("open", &out, "open_output");
        // Nothing runs when the reference names no live session.
        let err = open_output("zzzz", || Ok(live()), |_, _| panic!("must not open"));
        assert!(err.is_err());
    }

    #[test]
    fn rename_checks_the_name_and_the_provider_before_writing() {
        let never = |_: &str, _: &str| -> Result<(), String> { panic!("must not write") };
        let claude = ("abc".to_string(), Some(SessionProvider::ClaudeCode));
        assert!(rename_output(claude.clone(), "abc", "  ", never).is_err());
        assert!(rename_output(claude.clone(), "abc", "two\nlines", never).is_err());
        let long = "x".repeat(MAX_TITLE_CHARS + 1);
        assert!(rename_output(claude.clone(), "abc", &long, never).is_err());
        let codex = ("abc".to_string(), Some(SessionProvider::Codex));
        assert!(rename_output(codex, "abc", "name", never)
            .unwrap_err()
            .contains("only supported for Claude Code"));
        assert!(rename_output(("abc".into(), None), "abc", "name", never)
            .unwrap_err()
            .contains("claudeCode:<session-id>"));

        let mut wrote = None;
        let out = rename_output(claude, "abc", "  Fix the login bug ", |id, name| {
            wrote = Some((id.to_string(), name.to_string()));
            Ok(())
        })
        .unwrap();
        assert_eq!(wrote, Some(("abc".into(), "Fix the login bug".into())));
        assert_eq!(out["sessionKey"], "claudeCode:abc");
        assert_eq!(out["name"], "Fix the login bug");
        assert_eq!(out["renamed"], true);
        crate::cli::contract::tests::assert_valid("rename", &out, "rename_output");
    }
}
