//! Snapshot file for the macOS desktop widget (`macos-widget/`).
//!
//! The widget extension cannot call into the app, so the polling loop writes a
//! small JSON summary that the widget reads on each timeline refresh. Labels
//! and buckets follow `src/lib/status-utils.ts` and `src/lib/session-utils.ts`,
//! so the widget says the same thing as the Classic session card.

use crate::polling::Session;
use crate::session::away::WaitingFor;
use crate::session::SessionStatus;
use serde::Serialize;
use std::path::{Path, PathBuf};

const WIDGET_GROUP: &str = "group.com.minchenlee.c9watch";
const WIDGET_BUNDLE_ID: &str = "com.minchenlee.c9watch.widget";
const SNAPSHOT_FILE: &str = "widget.json";

/// Snapshot schema version. Bump when a field changes meaning.
const SNAPSHOT_VERSION: u32 = 2;

/// Status bucket the widget maps to a `--status-*` color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum StatusKind {
    Working,
    Permission,
    Input,
    Connecting,
    None,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WidgetSnapshot {
    version: u32,
    has_session: bool,
    provider: String,
    title: String,
    status: String,
    status_kind: StatusKind,
    project: String,
    latest_message: String,
    working_count: usize,
    approval_count: usize,
    waiting_count: usize,
}

/// The fields of a session the widget needs. Kept separate from `Session` so
/// the selection and label rules are testable without a full session.
pub(crate) struct WidgetSession<'a> {
    pub provider_label: &'static str,
    pub title: &'a str,
    pub status: &'a SessionStatus,
    /// c9watch cannot tell the status (roadmap M2): shown as "Unknown" and
    /// counted in no bucket.
    pub uncertain: bool,
    /// NeedsAttention only from a subagent's wait (`attentionFrom`): counted
    /// as working, the prompt is counted on the subagent's own row.
    pub attention_inherited: bool,
    pub waiting_for: Option<&'a WaitingFor>,
    pub pending_tool_name: Option<&'a str>,
    pub project_path: &'a str,
    pub latest_message: &'a str,
    pub modified: &'a str,
}

impl<'a> WidgetSession<'a> {
    fn from_session(session: &'a Session) -> Self {
        Self {
            provider_label: provider_label(session.provider),
            title: display_title(session),
            status: &session.status,
            uncertain: session.is_uncertain(),
            attention_inherited: crate::session::transitions::attention_inherited(session),
            waiting_for: session.waiting_for.as_ref(),
            pending_tool_name: session.pending_tool_name.as_deref(),
            project_path: &session.project_path,
            latest_message: &session.latest_message,
            modified: &session.modified,
        }
    }
}

/// Uppercase badge text, as `PROVIDERS[].label` in `src/lib/provider.ts`.
fn provider_label(provider: crate::session::SessionProvider) -> &'static str {
    use crate::session::SessionProvider as P;
    match provider {
        P::ClaudeCode => "CLAUDE CODE",
        P::Codex => "CODEX",
        P::Cursor => "CURSOR",
        P::Pi => "PI",
        P::Opencode => "OPENCODE",
        // No source name here: the badge's fallback text, like a web client
        // below the metadata level sees it.
        P::Reported => "REPORTED",
    }
}

/// `sessionDisplayTitle` in `src/lib/session-utils.ts`; a reported session
/// has none, so its `<source>/<session>` id names it, as on its card.
fn display_title(session: &Session) -> &str {
    let title = pick_title(
        [
            session.custom_title.as_deref(),
            session.official_name.as_deref(),
            session.codex_title.as_deref(),
            session.cursor_title.as_deref(),
            session.ai_title.as_deref(),
            session.summary.as_deref(),
        ],
        &session.first_prompt,
    );
    if title.is_empty() && session.provider == crate::session::SessionProvider::Reported {
        return &session.id;
    }
    title
}

/// The first non-empty field, else `first_prompt`, like the `||` chain in
/// `sessionDisplayTitle` (whitespace-only strings count as set there too).
fn pick_title<'a, const N: usize>(fields: [Option<&'a str>; N], first_prompt: &'a str) -> &'a str {
    fields
        .into_iter()
        .flatten()
        .find(|value| !value.is_empty())
        .unwrap_or(first_prompt)
}

/// Compare `modified` timestamps as times; fall back to text when either
/// does not parse as RFC 3339.
fn cmp_modified(a: &str, b: &str) -> std::cmp::Ordering {
    match (
        chrono::DateTime::parse_from_rfc3339(a),
        chrono::DateTime::parse_from_rfc3339(b),
    ) {
        (Ok(a), Ok(b)) => a.cmp(&b),
        _ => a.cmp(b),
    }
}

fn is_question_tool(name: Option<&str>) -> bool {
    matches!(name, Some("Question" | "AskUserQuestion"))
}

/// The session card's status text: `waitingForLabel` first, then
/// `getSessionStatusLabel`.
fn status_label(session: &WidgetSession<'_>) -> String {
    if session.uncertain {
        return "Unknown".into();
    }
    match session.waiting_for {
        Some(WaitingFor::Approval { tool }) => return format!("Approval: {tool}"),
        Some(WaitingFor::Question) => return "Question".into(),
        Some(WaitingFor::Attention) => return "Needs attention".into(),
        Some(WaitingFor::Input) => return "Idle, your turn".into(),
        None => {}
    }
    match session.status {
        SessionStatus::Working => "Working".into(),
        SessionStatus::NeedsAttention if is_question_tool(session.pending_tool_name) => {
            "Waiting for Response".into()
        }
        SessionStatus::NeedsAttention => "Approval Required".into(),
        SessionStatus::WaitingForInput => "Ready".into(),
        SessionStatus::Connecting => "Connecting".into(),
    }
}

fn status_kind(status: &SessionStatus) -> StatusKind {
    match status {
        SessionStatus::Working => StatusKind::Working,
        SessionStatus::NeedsAttention => StatusKind::Permission,
        SessionStatus::WaitingForInput => StatusKind::Input,
        SessionStatus::Connecting => StatusKind::Connecting,
    }
}

/// The session that needs the user most: attention, then working, then
/// connecting, then idle; newest first within a status.
fn status_priority(status: &SessionStatus) -> u8 {
    match status {
        SessionStatus::NeedsAttention => 0,
        SessionStatus::Working => 1,
        SessionStatus::Connecting => 2,
        SessionStatus::WaitingForInput => 3,
    }
}

pub(crate) fn build_snapshot(sessions: &[WidgetSession<'_>]) -> WidgetSnapshot {
    // Buckets as `countStatusBuckets` in status-utils.ts.
    let (mut working, mut approval, mut waiting) = (0, 0, 0);
    for session in sessions {
        if session.uncertain {
            continue;
        }
        match session.status {
            SessionStatus::Working | SessionStatus::Connecting => working += 1,
            SessionStatus::NeedsAttention if session.attention_inherited => working += 1,
            SessionStatus::NeedsAttention => approval += 1,
            SessionStatus::WaitingForInput => waiting += 1,
        }
    }

    let selected = sessions.iter().min_by(|a, b| {
        status_priority(a.status)
            .cmp(&status_priority(b.status))
            .then_with(|| cmp_modified(b.modified, a.modified))
    });

    let Some(session) = selected else {
        return WidgetSnapshot {
            version: SNAPSHOT_VERSION,
            has_session: false,
            provider: "C9WATCH".into(),
            title: "No active sessions".into(),
            status: "Idle".into(),
            status_kind: StatusKind::None,
            project: String::new(),
            latest_message: "Start a Claude Code or Codex session.".into(),
            working_count: working,
            approval_count: approval,
            waiting_count: waiting,
        };
    };

    let project = Path::new(session.project_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();

    WidgetSnapshot {
        version: SNAPSHOT_VERSION,
        has_session: true,
        provider: session.provider_label.into(),
        title: session.title.into(),
        status: status_label(session),
        status_kind: status_kind(session.status),
        project: project.into(),
        latest_message: session.latest_message.into(),
        working_count: working,
        approval_count: approval,
        waiting_count: waiting,
    }
}

fn destinations(home: &Path) -> [PathBuf; 2] {
    [
        home.join("Library/Group Containers")
            .join(WIDGET_GROUP)
            .join(SNAPSHOT_FILE),
        home.join("Library/Containers")
            .join(WIDGET_BUNDLE_ID)
            .join("Data/Library/Application Support/c9watch")
            .join(SNAPSHOT_FILE),
    ]
}

/// Write to a temporary file, then rename, so the widget never reads a
/// half-written file.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| std::io::Error::other("snapshot path has no parent"))?;
    std::fs::create_dir_all(directory)?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, data)?;
    std::fs::rename(&temporary, path)
}

/// Write the widget snapshot for the current sessions.
pub fn publish(sessions: &[Session]) {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return;
    };
    let views: Vec<_> = sessions.iter().map(WidgetSession::from_session).collect();
    let Ok(data) = serde_json::to_vec(&build_snapshot(&views)) else {
        return;
    };
    for path in destinations(&home) {
        if let Err(error) = write_atomic(&path, &data) {
            crate::debug_log::log_warn(&format!(
                "Failed to update desktop widget data at {}: {error}",
                path.display()
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session<'a>(status: &'a SessionStatus, modified: &'a str) -> WidgetSession<'a> {
        WidgetSession {
            provider_label: "CLAUDE CODE",
            title: "Fix widget styles",
            status,
            uncertain: false,
            attention_inherited: false,
            waiting_for: None,
            pending_tool_name: None,
            project_path: "/Users/me/src/c9watch",
            latest_message: "Rebased onto main.",
            modified,
        }
    }

    #[test]
    fn empty_list_gives_idle_snapshot() {
        let snapshot = build_snapshot(&[]);
        assert!(!snapshot.has_session);
        assert_eq!(snapshot.status_kind, StatusKind::None);
        assert_eq!(
            (
                snapshot.working_count,
                snapshot.approval_count,
                snapshot.waiting_count
            ),
            (0, 0, 0)
        );
    }

    #[test]
    fn attention_wins_over_newer_working_session() {
        let working = SessionStatus::Working;
        let attention = SessionStatus::NeedsAttention;
        let approval = WaitingFor::Approval {
            tool: "Bash".into(),
        };
        let mut needs = session(&attention, "2026-11-30T09:00:00Z");
        needs.waiting_for = Some(&approval);
        needs.title = "Deploy";
        let sessions = [session(&working, "2026-11-30T10:00:00Z"), needs];

        let snapshot = build_snapshot(&sessions);
        assert_eq!(snapshot.title, "Deploy");
        assert_eq!(snapshot.status, "Approval: Bash");
        assert_eq!(snapshot.status_kind, StatusKind::Permission);
        assert_eq!((snapshot.working_count, snapshot.approval_count), (1, 1));
    }

    /// One subagent prompt, shown on the subagent's row and (inherited) on
    /// its parent's: one approval, as `countStatusBuckets`.
    #[test]
    fn a_subagent_prompt_is_one_approval() {
        let attention = SessionStatus::NeedsAttention;
        let mut parent = session(&attention, "2026-11-30T10:00:00Z");
        parent.attention_inherited = true;
        let child = session(&attention, "2026-11-30T09:00:00Z");
        let snapshot = build_snapshot(&[parent, child]);
        assert_eq!((snapshot.working_count, snapshot.approval_count), (1, 1));
    }

    /// Roadmap M2: an uncertain session is "Unknown" and not counted as
    /// working.
    #[test]
    fn an_uncertain_session_is_unknown_and_not_working() {
        let connecting = SessionStatus::Connecting;
        let working = SessionStatus::Working;
        let unsure = || {
            let mut s = session(&connecting, "2026-11-30T10:00:00Z");
            s.uncertain = true;
            s
        };
        let snapshot = build_snapshot(&[unsure()]);
        assert_eq!(snapshot.status, "Unknown");
        assert_eq!(snapshot.working_count, 0);
        let sessions = [unsure(), session(&working, "2026-11-30T09:00:00Z")];
        assert_eq!(build_snapshot(&sessions).working_count, 1);
    }

    #[test]
    fn labels_follow_status_utils() {
        let cases = [
            (SessionStatus::Working, None, "Working"),
            (SessionStatus::Connecting, None, "Connecting"),
            (SessionStatus::WaitingForInput, None, "Ready"),
            (
                SessionStatus::NeedsAttention,
                Some("AskUserQuestion"),
                "Waiting for Response",
            ),
            (
                SessionStatus::NeedsAttention,
                Some("Bash"),
                "Approval Required",
            ),
        ];
        for (status, tool, expected) in cases {
            let mut view = session(&status, "");
            view.pending_tool_name = tool;
            assert_eq!(status_label(&view), expected);
        }
        let status = SessionStatus::WaitingForInput;
        let mut idle = session(&status, "");
        idle.waiting_for = Some(&WaitingFor::Input);
        assert_eq!(status_label(&idle), "Idle, your turn");
    }

    #[test]
    fn newest_by_time_not_by_string() {
        let working = SessionStatus::Working;
        let mut older = session(&working, "2026-11-30T10:00:00Z");
        older.title = "older";
        let mut newer = session(&working, "2026-11-30T10:00:00.500+00:00");
        newer.title = "newer";
        assert_eq!(build_snapshot(&[older, newer]).title, "newer");
    }

    #[test]
    fn every_provider_has_the_badge_label() {
        use crate::session::SessionProvider as P;
        let labels: Vec<_> = [
            P::ClaudeCode,
            P::Codex,
            P::Cursor,
            P::Pi,
            P::Opencode,
            P::Reported,
        ]
        .map(provider_label)
        .to_vec();
        assert_eq!(
            labels,
            [
                "CLAUDE CODE",
                "CODEX",
                "CURSOR",
                "PI",
                "OPENCODE",
                "REPORTED"
            ]
        );
    }

    #[test]
    fn title_order_matches_session_display_title() {
        // `||` in sessionDisplayTitle: empty strings fall through,
        // whitespace does not, and firstPrompt is the last resort.
        assert_eq!(
            pick_title([Some(""), Some("   "), Some("x")], "prompt"),
            "   "
        );
        assert_eq!(pick_title([None, Some(""), None], "prompt"), "prompt");
    }

    /// The Swift widget decodes `macos-widget/Fixtures/widget.json`; this test
    /// keeps that fixture equal to what the app writes.
    #[test]
    fn json_matches_widget_fixture() {
        let status = SessionStatus::Working;
        let snapshot = build_snapshot(&[session(&status, "2026-11-30T10:00:00Z")]);
        let actual: serde_json::Value = serde_json::to_value(&snapshot).unwrap();
        let fixture_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../macos-widget/Fixtures/widget.json");
        let fixture: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&fixture_path).unwrap()).unwrap();
        assert_eq!(actual, fixture, "update {}", fixture_path.display());
    }

    #[test]
    fn atomic_write_replaces_file() {
        let dir = std::env::temp_dir().join(format!("c9-widget-test-{}", std::process::id()));
        let path = dir.join("nested/widget.json");
        write_atomic(&path, b"{\"a\":1}").unwrap();
        write_atomic(&path, b"{\"a\":2}").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"a\":2}");
        assert!(!path.with_extension("json.tmp").exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
