//! Lightweight session reference resolution (full id, prefix, or provider-scoped key)
//! that scans session files on disk instead of running full detection.

use crate::session;

#[cfg(test)]
fn resolve_session_id_lightweight_under(
    prefix: &str,
    home_dir: &std::path::Path,
) -> Result<String, String> {
    resolve_session_reference_lightweight_under(prefix, home_dir).map(|(id, _)| id)
}

/// Resolve a raw ID/prefix while retaining the provider namespace when it is
/// discoverable. A full ID that cannot be enumerated keeps `None` for
/// backwards compatibility with older installations; conversation lookup can
/// then use its legacy provider fallback.
pub(super) fn resolve_session_reference_lightweight(
    prefix: &str,
) -> Result<(String, Option<session::SessionProvider>), String> {
    let home_dir = dirs::home_dir().ok_or("Failed to get home directory")?;
    resolve_session_reference_lightweight_under(prefix, &home_dir)
}

/// [`resolve_session_reference_lightweight`] with the records read under
/// the user home `home_dir`.
pub(super) fn resolve_session_reference_lightweight_under(
    reference: &str,
    home_dir: &std::path::Path,
) -> Result<(String, Option<session::SessionProvider>), String> {
    let (provider_filter, prefix) = split_provider_scoped(reference)
        .map_or((None, reference), |(provider, raw_prefix)| {
            (Some(provider), raw_prefix)
        });
    let registry = session::adapters::registry();
    // A provider-scoped full id the provider recognises (OpenCode's) does
    // not depend on a listing (the monitor's freshness window).
    if let Some(provider) = provider_filter {
        if registry
            .find(provider)
            .is_some_and(|a| a.is_full_session_reference(prefix))
        {
            return Ok((prefix.to_string(), provider_filter));
        }
    }

    // Each provider in the reference's scope lists its matching ids; one
    // whose source could not be read says why.
    let mut matches: Vec<session::SessionIdentity> = Vec::new();
    let mut scope = Vec::new();
    let mut unread = Vec::new();
    for adapter in registry.adapters() {
        if provider_filter.is_some_and(|p| p != adapter.provider()) {
            continue;
        }
        // A reports-only provider (`reported`) has no ids to list.
        if adapter.capabilities().reports_only() {
            continue;
        }
        scope.push(adapter.provider().label());
        match adapter.reference_ids_checked(home_dir, prefix) {
            Ok(ids) => matches.extend(
                ids.into_iter()
                    .map(|id| session::SessionIdentity::new(adapter.provider(), id)),
            ),
            Err(reason) => unread.push(reason),
        }
    }

    resolve_session_reference_matches(
        reference,
        prefix,
        provider_filter,
        matches,
        &scope_text(&scope),
        &unread,
    )
}

/// `Claude Code, Codex and Pi`.
fn scope_text(labels: &[&str]) -> String {
    match labels {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Parse the canonical provider-scoped key emitted by `list`/`watch`.
/// Unknown prefixes remain ordinary raw references for backwards compatibility.
pub(super) fn split_provider_scoped(reference: &str) -> Option<(session::SessionProvider, &str)> {
    let (provider, raw_prefix) = reference.split_once(':')?;
    if raw_prefix.is_empty() {
        return None;
    }
    Some((session::SessionProvider::from_key(provider)?, raw_prefix))
}

fn resolve_session_reference_matches(
    reference: &str,
    raw_prefix: &str,
    provider_filter: Option<session::SessionProvider>,
    mut matches: Vec<session::SessionIdentity>,
    scope: &str,
    unread: &[String],
) -> Result<(String, Option<session::SessionProvider>), String> {
    matches.sort_by_key(|identity| identity.key());
    matches.dedup();

    match matches.len() {
        0 => {
            // If it looks like a full UUID, let it through (might be a valid ID
            // in a project dir we couldn't enumerate). Otherwise, fail clearly.
            if raw_prefix.len() >= 32 {
                Ok((raw_prefix.to_string(), provider_filter))
            } else {
                let mut message =
                    format!("No session found matching prefix '{reference}' across {scope}");
                for reason in unread {
                    message.push_str("; ");
                    message.push_str(reason.trim_end_matches('.'));
                }
                Err(message)
            }
        }
        1 => {
            let identity = matches.into_iter().next().unwrap();
            Ok((identity.session_id, Some(identity.provider)))
        }
        n => Err(format!(
            "Ambiguous session ID prefix '{reference}' matches {n} sessions across {scope}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::source::SessionProvider;

    #[test]
    fn split_provider_scoped_accepts_every_provider_key() {
        for provider in SessionProvider::ALL {
            let reference = format!("{}:abc", provider.as_key());
            assert_eq!(split_provider_scoped(&reference), Some((provider, "abc")));
        }
        assert_eq!(split_provider_scoped("bogus:abc"), None);
        assert_eq!(split_provider_scoped("codex:"), None);
        assert_eq!(split_provider_scoped("abc"), None);
    }

    #[test]
    fn explicit_opencode_id_bypasses_recent_session_discovery() {
        let home = tempfile::tempdir().unwrap();
        let id = "ses_f835ea1f8ffelnS2uzHgkM9qUq";
        let result = super::resolve_session_reference_lightweight_under(
            &format!("opencode:{id}"),
            home.path(),
        )
        .unwrap();
        assert_eq!(result, (id.to_string(), Some(SessionProvider::Opencode)));
        let scoped = format!("{id}?directory=%2Farchive%2F%E4%B8%AD%E6%96%87");
        let result = super::resolve_session_reference_lightweight_under(
            &format!("opencode:{scoped}"),
            home.path(),
        )
        .unwrap();
        assert_eq!(result, (scoped, Some(SessionProvider::Opencode)));
    }

    #[test]
    fn session_prefix_resolves_unique_codex_id() {
        let home = tempfile::tempdir().unwrap();
        let sessions = home.path().join(".codex/sessions/2026/07/13");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(
            sessions.join("rollout-codex-unique.jsonl"),
            r#"{"timestamp":"2026-07-13T02:03:04Z","type":"session_meta","payload":{"id":"codex-unique-thread","cwd":"/tmp/codex","source":"cli","originator":"codex-tui"}}"#,
        )
        .unwrap();

        assert_eq!(
            resolve_session_id_lightweight_under("codex-unique", home.path()).unwrap(),
            "codex-unique-thread"
        );
    }

    #[test]
    fn session_prefix_reports_ambiguity_across_providers() {
        let home = tempfile::tempdir().unwrap();
        let claude_project = home.path().join(".claude/projects/project");
        std::fs::create_dir_all(&claude_project).unwrap();
        std::fs::write(claude_project.join("shared-claude-session.jsonl"), "").unwrap();
        let codex_sessions = home.path().join(".codex/sessions/2026/07/13");
        std::fs::create_dir_all(&codex_sessions).unwrap();
        std::fs::write(
            codex_sessions.join("rollout-shared-codex.jsonl"),
            r#"{"timestamp":"2026-07-13T02:03:04Z","type":"session_meta","payload":{"id":"shared-codex-thread","cwd":"/tmp/codex","source":"cli","originator":"codex-tui"}}"#,
        )
        .unwrap();

        let error = resolve_session_id_lightweight_under("shared", home.path()).unwrap_err();

        assert!(error.contains("Ambiguous session ID prefix 'shared'"));
        assert!(error.contains("matches 2 sessions"));
        assert!(error.contains(&format!("across {}", all_providers())));
    }

    #[test]
    fn exact_same_id_is_ambiguous_across_provider_namespaces() {
        let home = tempfile::tempdir().unwrap();
        let same_id = "same-provider-id";
        let claude_project = home.path().join(".claude/projects/project");
        std::fs::create_dir_all(&claude_project).unwrap();
        std::fs::write(claude_project.join(format!("{same_id}.jsonl")), "").unwrap();

        let codex_sessions = home.path().join(".codex/sessions/2026/07/13");
        std::fs::create_dir_all(&codex_sessions).unwrap();
        std::fs::write(
            codex_sessions.join("rollout-same-provider-id.jsonl"),
            format!(
                r#"{{"timestamp":"2026-07-13T02:03:04Z","type":"session_meta","payload":{{"id":"{same_id}","cwd":"/tmp/codex","source":"cli","originator":"codex-tui"}}}}"#
            ),
        )
        .unwrap();

        let error = resolve_session_reference_lightweight_under(same_id, home.path()).unwrap_err();
        assert!(error.contains("matches 2 sessions"));

        let (resolved_id, provider) =
            resolve_session_reference_lightweight_under(&format!("codex:{same_id}"), home.path())
                .unwrap();
        assert_eq!(resolved_id, same_id);
        assert_eq!(provider, Some(SessionProvider::Codex));
    }

    #[test]
    fn session_prefix_reports_no_match_across_providers() {
        let home = tempfile::tempdir().unwrap();
        let error = resolve_session_id_lightweight_under("missing", home.path()).unwrap_err();

        assert_eq!(
            error,
            format!(
                "No session found matching prefix 'missing' across {}",
                all_providers()
            )
        );
        assert!(!error.contains(';'));
    }

    /// Every provider of the registry, as the message names them. The
    /// first five give M8's wording; a provider added after them is
    /// appended with no edit here.
    fn all_providers() -> String {
        let labels: Vec<&str> = crate::session::adapters::registry()
            .adapters()
            .filter(|a| !a.capabilities().reports_only())
            .map(|a| a.provider().label())
            .collect();
        let text = scope_text(&labels);
        assert_eq!(
            text,
            "Claude Code, Codex, Cursor, Pi, OpenCode, Copilot, Grok Build CLI, oh-my-pi and Antigravity"
        );
        text
    }

    #[test]
    fn the_scope_names_every_provider_searched() {
        assert_eq!(scope_text(&["Codex"]), "Codex");
        assert_eq!(
            scope_text(&["Claude Code", "Codex"]),
            "Claude Code and Codex"
        );
        assert_eq!(
            scope_text(&["Claude Code", "Codex", "Pi"]),
            "Claude Code, Codex and Pi"
        );
    }

    /// Finding 4 of the M8 review: a prefix that matches nothing while the
    /// OpenCode database is locked says the database could not be read.
    #[test]
    fn a_locked_opencode_database_is_named_when_no_session_matches() {
        use crate::session::opencode_db::{test_support::with_processes, OpencodeProcesses};
        let home = tempfile::tempdir().unwrap();
        let db = home.path().join(".local/share/opencode/opencode.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let sql = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/corpus/opencode/opencode.sql"),
        )
        .unwrap();
        let writer = rusqlite::Connection::open(&db).unwrap();
        writer.execute_batch(&sql).unwrap();
        writer
            .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE;")
            .unwrap();
        let error = with_processes(OpencodeProcesses::Live(vec![Some(0)]), || {
            resolve_session_id_lightweight_under("opencode:ses_0004", home.path())
        })
        .unwrap_err();
        assert_eq!(
            error,
            "No session found matching prefix 'opencode:ses_0004' across OpenCode; \
             ~/.local/share/opencode/opencode.db is locked by another program; \
             c9watch reads it again on the next check"
        );
        drop(writer);
        let found = with_processes(OpencodeProcesses::Live(vec![Some(0)]), || {
            resolve_session_id_lightweight_under("opencode:ses_0004", home.path())
        })
        .unwrap();
        assert!(found.starts_with("ses_0004"));
    }
}
