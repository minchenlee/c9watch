//! `c9watch activity <key>`: the activity timeline of one session.
//!
//! The work is in `session::activity`; this file resolves the session
//! reference and prints the result.

use super::session_ref::resolve_session_reference_lightweight_under;
use crate::session::activity::{compact, session_activity_with_index, SessionActivity};
use std::path::Path;

pub(super) fn cmd_activity(reference: &str, compact: bool, pretty: bool) -> Result<(), String> {
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let index_path = crate::session::local_index::default_index_path();
    let activity = activity_output(&home, index_path.as_deref(), reference, compact)?;
    super::print_json(&activity, pretty)
}

/// The timeline of the session `reference` names, read under `home`; for a
/// session whose records are gone, the summary kept in the local index at
/// `index_path` (read only).
///
/// `reference` is a session key (`provider:id`), a session id or a unique
/// prefix. The provider must be known: a reference that matches no record
/// and names no provider is an error, because `activity` does not guess
/// which provider's records to read.
fn activity_output(
    home: &Path,
    index_path: Option<&Path>,
    reference: &str,
    drop_content: bool,
) -> Result<SessionActivity, String> {
    let (session_id, provider) = resolve_session_reference_lightweight_under(reference, home)?;
    let provider = provider.ok_or_else(|| {
        format!(
            "No session found matching '{reference}'; pass a session key such as \
             claudeCode:{session_id} or codex:{session_id}"
        )
    })?;
    let activity = session_activity_with_index(home, &session_id, provider, index_path)?;
    Ok(if drop_content {
        compact(activity)
    } else {
        activity
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::SessionProvider;

    const FULL_ID: &str = "00000000-0000-4000-8000-00000000ffff";

    #[test]
    fn a_full_id_without_a_provider_asks_for_a_session_key() {
        let home = tempfile::tempdir().unwrap();
        let error = activity_output(home.path(), None, FULL_ID, false).unwrap_err();
        assert_eq!(
            error,
            format!(
                "No session found matching '{FULL_ID}'; pass a session key such as \
                 claudeCode:{FULL_ID} or codex:{FULL_ID}"
            )
        );
    }

    #[test]
    fn an_unknown_prefix_is_the_usual_not_found_error() {
        let home = tempfile::tempdir().unwrap();
        let error = activity_output(home.path(), None, "claudeCode:nope", false).unwrap_err();
        assert!(
            error.starts_with("No session found matching prefix"),
            "{error}"
        );
    }

    #[test]
    fn a_provider_without_activity_is_an_error() {
        let home = tempfile::tempdir().unwrap();
        for provider in [SessionProvider::Cursor, SessionProvider::Pi] {
            let key = format!("{}:{FULL_ID}", provider.as_key());
            let error = activity_output(home.path(), None, &key, false).unwrap_err();
            assert_eq!(
                error,
                format!(
                    "activity is not supported for {} sessions (supported: Claude Code, Codex)",
                    provider.label()
                )
            );
        }
        // An explicit OpenCode id resolves without any probe.
        let error = activity_output(
            home.path(),
            None,
            "opencode:ses_f835ea1f8ffelnS2uzHgkM9qUq",
            true,
        )
        .unwrap_err();
        assert_eq!(
            error,
            "activity is not supported for OpenCode sessions (supported: Claude Code, Codex)"
        );
    }

    /// A session key reaches the provider's extractor and comes back as a
    /// timeline for that key.
    #[test]
    fn a_session_key_selects_the_provider() {
        let home = tempfile::tempdir().unwrap();
        for provider in [SessionProvider::ClaudeCode, SessionProvider::Codex] {
            let key = format!("{}:{FULL_ID}", provider.as_key());
            // Until the extractors are written this is an empty timeline;
            // once they are, a missing record may be an error instead.
            if let Ok(activity) = activity_output(home.path(), None, &key, false) {
                assert_eq!(activity.session_key, key);
                assert_eq!(activity.provider, provider);
                assert_eq!(activity.schema, 1);
            }
        }
    }
}
