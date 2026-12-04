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

use super::session_ref::split_provider_scoped;
use crate::session::activity::{
    compact, session_activity_in, session_ids_in, SessionActivity, ACTIVITY_PROVIDERS,
};
use crate::session::{SessionIdentity, SessionProvider};
use std::path::Path;

pub(super) fn cmd_activity(reference: &str, compact: bool, pretty: bool) -> Result<(), String> {
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let activity = activity_output(&home, reference, compact)?;
    super::print_json(&activity, pretty)
}

/// The timeline of the session `reference` names, read under `home`.
fn activity_output(
    home: &Path,
    reference: &str,
    drop_content: bool,
) -> Result<SessionActivity, String> {
    let (session_id, provider) = resolve(home, reference)?;
    let activity = session_activity_in(home, &session_id, provider)?;
    Ok(if drop_content {
        compact(activity)
    } else {
        activity
    })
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
fn resolve(home: &Path, reference: &str) -> Result<(String, SessionProvider), String> {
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
        Some((provider, prefix)) if ACTIVITY_PROVIDERS.contains(&provider) => {
            (vec![provider], prefix)
        }
        Some((provider, prefix)) => return Ok((prefix.to_string(), provider)),
        None => (ACTIVITY_PROVIDERS.to_vec(), reference),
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
        for provider in ACTIVITY_PROVIDERS {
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
}
