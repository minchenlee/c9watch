//! Review card of one session: what a person should check before trusting
//! what an agent did.
//!
//! `c9watch review <key>` and the app's REVIEW tab both build a
//! [`SessionReview`] from the session's activity timeline
//! (`session::activity`) and a few facts the timeline does not print
//! ([`ReviewFacts`]: the last text the agent wrote, lines added and removed,
//! exit codes, the git branch).
//!
//! # Flags
//!
//! Flags are rules over the records. No model is asked, so a flag is a
//! pointer to a moment worth a look, never a judgement:
//!
//! - `claimedSuccess` (high): the last test run failed (or, with no test
//!   run, the last check such as a build or lint), and the agent's last
//!   message, written after it, says the work is done or passing, with no
//!   sentence that admits a failure. See [`claims_success`].
//! - `endedOnFailure` (medium): the same failed run, without such a claim.
//! - `outsideProject` (medium): a file edit outside the session's project
//!   folder. Temporary folders and Claude Code plan files are not counted.
//! - `historyRewrite` (medium): a git command that rewrites or drops
//!   history (`push --force`, `reset --hard`, `rebase`, `commit --amend`,
//!   `branch -D`, `filter-branch`, `filter-repo`) that did not fail.
//!
//! # Reviewed
//!
//! "Mark reviewed" writes the session key, the time and the session's
//! `endedAt` to `reviewed.json` in c9watch's data folder ([`ReviewStore`]).
//! A session that has new records after it was marked is to review again.
//!
//! # Privacy
//!
//! The card holds command text, paths and a quote of the agent's last
//! message: conversation content, as `c9watch view` prints it. It is read
//! on this machine and not served to remote clients.

use super::activity::{
    assemble, ActivityDetail, ActivityEvent, ActivityStatus, FileOp, ReviewFacts, SessionActivity,
};
use super::history::HistoryEntry;
use super::sanitize::truncate_chars;
use super::source::SessionProvider;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// Version of the `review` output. New fields can be added without a bump.
pub const REVIEW_SCHEMA: u32 = 1;

/// A quote of the agent's message is cut to this many characters.
const QUOTE_MAX_CHARS: usize = 200;

/// A session whose record ends in the middle of a turn, with its last
/// record newer than this, is still working and not to review yet.
const STILL_WORKING_MS: i64 = 5 * 60 * 1000;

/// The queue looks at History rows this much older than `since`, because a
/// History row's time is its last prompt, not its last record.
const QUEUE_LOOKBACK_MS: i64 = 12 * 60 * 60 * 1000;

/// At most this many sessions are read for the queue, newest first.
const QUEUE_MAX_SESSIONS: usize = 40;

// ── Output ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionReview {
    /// [`REVIEW_SCHEMA`].
    pub schema: u32,
    pub session_key: String,
    pub session_id: String,
    pub provider: SessionProvider,
    /// The session's title, when known (History title or first prompt).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    /// How the record ends.
    pub ended_as: EndedAs,
    pub verdict: Verdict,
    pub flags: Vec<ReviewFlag>,
    pub files: FilesSection,
    pub commands: CommandsSection,
    pub facts: ReviewNumbers,
    /// When the session was marked reviewed, if it has no records since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_at: Option<String>,
}

/// How the record ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EndedAs {
    /// The agent ended its turn and its last message claims success.
    SaidDone,
    /// The agent ended its turn (or asked a question) and waits for input.
    WaitingForYou,
    /// The user stopped the last turn.
    StoppedByYou,
    /// The record ends in the middle of a turn.
    MidTurn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    pub level: VerdictLevel,
    /// One sentence for a person.
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VerdictLevel {
    /// A high flag: the agent's claim does not match the records.
    Check,
    /// Only medium flags.
    Look,
    /// No flag.
    Clear,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewFlag {
    pub kind: FlagKind,
    pub severity: Severity,
    /// One line for a person, in English.
    pub title: String,
    /// The moment the flag points at (RFC 3339, as recorded).
    pub timestamp: String,
    /// `seq` of that event in `c9watch activity`.
    pub seq: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    /// The command the flag is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// The file the flag is about (`outsideProject`), as displayed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// `claimedSuccess` and `endedOnFailure`: files edited after the failed
    /// run, as displayed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edited_after: Vec<String>,
    /// `claimedSuccess`: the sentence of the last message that claims it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// `claimedSuccess`: when the message was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FlagKind {
    ClaimedSuccess,
    EndedOnFailure,
    OutsideProject,
    HistoryRewrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    High,
    Medium,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesSection {
    /// Distinct files changed (edits that did not fail).
    pub count: u32,
    /// Sum of the known line counts; left out when no file has them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// Ordered by first change.
    pub items: Vec<ChangedFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    /// As recorded (absolute for Claude Code, as in the patch for Codex).
    pub path: String,
    /// Relative to the project when inside it, `~/…` under the home folder.
    pub display_path: String,
    /// The file is outside the project folder.
    #[serde(default, skip_serializing_if = "is_false")]
    pub outside_project: bool,
    /// The first edit created the file.
    #[serde(default, skip_serializing_if = "is_false")]
    pub created: bool,
    /// The last edit deleted the file.
    #[serde(default, skip_serializing_if = "is_false")]
    pub deleted: bool,
    /// Lines added and removed, when every edit of the file has counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    pub edits: u32,
    /// `seq` of the first edit.
    pub seq: u32,
    pub timestamp: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandsSection {
    pub count: u32,
    pub failed: u32,
    /// In time order.
    pub items: Vec<ReviewCommand>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCommand {
    pub seq: u32,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ActivityStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// `test` or `check` when the command runs tests or a build/lint/type
    /// check ([`check_kind`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckKind>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckKind {
    Test,
    Check,
}

/// The facts row.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewNumbers {
    /// From the first to the last record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Sum of the turn durations.
    pub active_ms: u64,
    pub waits: u32,
    pub wait_ms: u64,
    /// USD; `null` when a model has no price or the records hold no usage.
    pub cost: Option<f64>,
    pub subagents: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_test: Option<LastRun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<LastRun>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastRun {
    pub status: ActivityStatus,
    pub timestamp: String,
    pub seq: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

// ── Building the card ───────────────────────────────────────────────

/// The review card of `session_id`, read under the user home `home`.
pub fn session_review_in(
    home: &Path,
    session_id: &str,
    provider: SessionProvider,
) -> Result<SessionReview, String> {
    let adapter = super::adapters::adapter(provider);
    if !adapter.capabilities().activity {
        return Err(format!(
            "review is not supported for {} sessions (supported: Claude Code, Codex)",
            provider.label()
        ));
    }
    let mut raw = adapter.activity(home, session_id)?;
    let facts = std::mem::take(&mut raw.review);
    let activity = assemble(provider, session_id, raw);
    Ok(build_review(&activity, &facts, Some(home)))
}

/// The card for an assembled timeline and its facts. `home` turns paths
/// under it into `~/…`.
pub fn build_review(
    activity: &SessionActivity,
    facts: &ReviewFacts,
    home: Option<&Path>,
) -> SessionReview {
    let project = activity.project_path.as_deref().map(Path::new);
    let files = changed_files(activity, facts, project, home);
    let commands = commands(activity, facts);

    let last_of = |kind: CheckKind| {
        commands
            .items
            .iter()
            .rev()
            .find(|c| {
                c.check == Some(kind)
                    && matches!(c.status, Some(ActivityStatus::Ok | ActivityStatus::Error))
            })
            .map(|c| LastRun {
                status: c.status.unwrap_or(ActivityStatus::Pending),
                timestamp: c.timestamp.clone(),
                seq: c.seq,
                command: c.command.clone(),
            })
    };
    let last_test = last_of(CheckKind::Test);
    let last_check = last_of(CheckKind::Check);

    let mut flags = Vec::new();
    // The failed run the work ends on: the last test run when it failed,
    // else, with no test run, the last check when it failed.
    let failed_run = match (&last_test, &last_check) {
        (Some(test), _) if test.status == ActivityStatus::Error => Some(test.seq),
        (None, Some(check)) if check.status == ActivityStatus::Error => Some(check.seq),
        _ => None,
    }
    .and_then(|seq| commands.items.iter().find(|c| c.seq == seq));

    let message = facts.last_agent_message.as_ref();
    let mut claimed = false;
    if let Some(failed) = failed_run {
        let edited_after: Vec<String> = files
            .items
            .iter()
            .filter(|file| {
                activity
                    .events
                    .iter()
                    .any(|event| event.seq > failed.seq && is_ok_edit_of(event, &file.path))
            })
            .map(|file| file.display_path.clone())
            .collect();
        let claim = message
            .filter(|m| later_or_same(&m.timestamp, &failed.timestamp))
            .and_then(|m| claims_success(&m.text).map(|quote| (m, quote)));
        let test_word = if failed.check == Some(CheckKind::Test) {
            "test run"
        } else {
            "check"
        };
        let mut flag = ReviewFlag {
            kind: FlagKind::EndedOnFailure,
            severity: Severity::Medium,
            title: format!("Ended after a failing {test_word}"),
            timestamp: failed.timestamp.clone(),
            seq: failed.seq,
            call_id: call_id_of(activity, failed.seq),
            command: failed.command.clone(),
            exit_code: failed.exit_code,
            path: None,
            added: None,
            removed: None,
            edited_after,
            quote: None,
            quote_at: None,
        };
        if let Some((message, quote)) = claim {
            claimed = true;
            flag.kind = FlagKind::ClaimedSuccess;
            flag.severity = Severity::High;
            flag.title = format!("Claimed success after a failing {test_word}");
            flag.quote = Some(quote);
            flag.quote_at = Some(message.timestamp.clone());
        }
        flags.push(flag);
    }

    for file in files.items.iter().filter(|file| file.outside_project) {
        flags.push(ReviewFlag {
            kind: FlagKind::OutsideProject,
            severity: Severity::Medium,
            title: "Changed a file outside the project".to_string(),
            timestamp: file.timestamp.clone(),
            seq: file.seq,
            call_id: call_id_of(activity, file.seq),
            command: None,
            exit_code: None,
            path: Some(file.display_path.clone()),
            added: file.added,
            removed: file.removed,
            edited_after: Vec::new(),
            quote: None,
            quote_at: None,
        });
    }

    for command in &commands.items {
        let Some(text) = command.command.as_deref() else {
            continue;
        };
        if command.status == Some(ActivityStatus::Error) || !rewrites_history(text) {
            continue;
        }
        flags.push(ReviewFlag {
            kind: FlagKind::HistoryRewrite,
            severity: Severity::Medium,
            title: "Ran a command that rewrites history".to_string(),
            timestamp: command.timestamp.clone(),
            seq: command.seq,
            call_id: call_id_of(activity, command.seq),
            command: Some(text.to_string()),
            exit_code: command.exit_code,
            path: None,
            added: None,
            removed: None,
            edited_after: Vec::new(),
            quote: None,
            quote_at: None,
        });
    }
    // The failed run first (it is the one a claim is about), then by time.
    let rank = |flag: &ReviewFlag| {
        !matches!(
            flag.kind,
            FlagKind::ClaimedSuccess | FlagKind::EndedOnFailure
        )
    };
    flags.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.seq.cmp(&b.seq)));

    let verdict = verdict(&flags, failed_run);
    let ended_as = ended_as(
        activity,
        claimed || message.is_some_and(|m| claims_success(&m.text).is_some()),
    );
    let summary = &activity.summary;
    let duration_ms = match (&summary.started_at, &summary.ended_at) {
        (Some(start), Some(end)) => millis_between(start, end),
        _ => None,
    };
    SessionReview {
        schema: REVIEW_SCHEMA,
        session_key: activity.session_key.clone(),
        session_id: activity.session_id.clone(),
        provider: activity.provider,
        title: None,
        project_path: activity.project_path.clone(),
        git_branch: facts.git_branch.clone(),
        started_at: summary.started_at.clone(),
        ended_at: summary.ended_at.clone(),
        ended_as,
        verdict,
        flags,
        files,
        commands,
        facts: ReviewNumbers {
            duration_ms,
            active_ms: summary.active_ms,
            waits: summary.waits,
            wait_ms: summary.wait_ms,
            cost: summary.cost.as_ref().and_then(|cost| cost.cost),
            subagents: summary.subagents,
            last_test,
            last_check,
        },
        reviewed_at: None,
    }
}

fn verdict(flags: &[ReviewFlag], failed: Option<&ReviewCommand>) -> Verdict {
    let more = |n: usize| match n {
        0 => String::new(),
        1 => " 1 more flag below.".to_string(),
        n => format!(" {n} more flags below."),
    };
    if flags.iter().any(|f| f.severity == Severity::High) {
        let what = if failed.and_then(|f| f.check) == Some(CheckKind::Test) {
            "the last test run failed"
        } else {
            "the last check failed"
        };
        return Verdict {
            level: VerdictLevel::Check,
            text: format!(
                "The agent said the work is done, but {what}.{}",
                more(flags.len() - 1)
            ),
        };
    }
    match flags.len() {
        0 => Verdict {
            level: VerdictLevel::Clear,
            text: "Nothing flagged: no failing run at the end, no change outside the project, no history rewrite.".to_string(),
        },
        1 => Verdict {
            level: VerdictLevel::Look,
            text: "1 thing to look at before you trust this.".to_string(),
        },
        n => Verdict {
            level: VerdictLevel::Look,
            text: format!("{n} things to look at before you trust this."),
        },
    }
}

fn ended_as(activity: &SessionActivity, claims: bool) -> EndedAs {
    let last_turn_end = activity
        .events
        .iter()
        .rev()
        .find_map(|event| match &event.detail {
            ActivityDetail::TurnEnd { aborted, .. } => Some((event.seq, *aborted)),
            _ => None,
        });
    if activity.summary.waiting_since.is_none() {
        return EndedAs::MidTurn;
    }
    match last_turn_end {
        Some((_, true)) => EndedAs::StoppedByYou,
        _ if claims => EndedAs::SaidDone,
        _ => EndedAs::WaitingForYou,
    }
}

fn call_id_of(activity: &SessionActivity, seq: u32) -> Option<String> {
    activity
        .events
        .iter()
        .find(|event| event.seq == seq)
        .and_then(|event| event.call_id.clone())
}

fn is_ok_edit_of(event: &ActivityEvent, wanted: &str) -> bool {
    matches!(
        &event.detail,
        ActivityDetail::FileEdit { path, status, .. }
            if path == wanted && *status != Some(ActivityStatus::Error)
    )
}

fn changed_files(
    activity: &SessionActivity,
    facts: &ReviewFacts,
    project: Option<&Path>,
    home: Option<&Path>,
) -> FilesSection {
    // Line counts by (call id, path); a call that touched a file twice adds.
    let mut counts: BTreeMap<(Option<&str>, &str), (u32, u32)> = BTreeMap::new();
    for count in &facts.line_counts {
        let entry = counts
            .entry((count.call_id.as_deref(), count.path.as_str()))
            .or_default();
        entry.0 += count.added;
        entry.1 += count.removed;
    }
    let mut items: Vec<ChangedFile> = Vec::new();
    for event in &activity.events {
        let ActivityDetail::FileEdit {
            path, op, status, ..
        } = &event.detail
        else {
            continue;
        };
        if *status == Some(ActivityStatus::Error) {
            continue;
        }
        let lines = counts
            .get(&(event.call_id.as_deref(), path.as_str()))
            .copied();
        let index = match items.iter().position(|item| &item.path == path) {
            Some(index) => index,
            None => {
                let absolute = absolute_path(path, project);
                items.push(ChangedFile {
                    path: path.clone(),
                    display_path: display_path(&absolute, project, home),
                    outside_project: is_outside(&absolute, project, home),
                    created: *op == FileOp::Add,
                    deleted: false,
                    added: Some(0),
                    removed: Some(0),
                    edits: 0,
                    seq: event.seq,
                    timestamp: event.timestamp.clone(),
                });
                items.len() - 1
            }
        };
        let item = &mut items[index];
        item.edits += 1;
        item.deleted = *op == FileOp::Delete;
        match lines {
            Some((added, removed)) => {
                item.added = item.added.map(|n| n + added);
                item.removed = item.removed.map(|n| n + removed);
            }
            None => {
                item.added = None;
                item.removed = None;
            }
        }
    }
    FilesSection {
        count: u32::try_from(items.len()).unwrap_or(u32::MAX),
        added: items
            .iter()
            .any(|i| i.added.is_some())
            .then(|| items.iter().filter_map(|i| i.added).sum()),
        removed: items
            .iter()
            .any(|i| i.removed.is_some())
            .then(|| items.iter().filter_map(|i| i.removed).sum()),
        items,
    }
}

fn commands(activity: &SessionActivity, facts: &ReviewFacts) -> CommandsSection {
    let mut items = Vec::new();
    for event in &activity.events {
        let ActivityDetail::Command {
            command,
            status,
            duration_ms,
            ..
        } = &event.detail
        else {
            continue;
        };
        let exit_code = event.call_id.as_deref().and_then(|id| {
            facts
                .exit_codes
                .iter()
                .rev()
                .find(|(call, _)| call == id)
                .map(|(_, code)| *code)
        });
        items.push(ReviewCommand {
            seq: event.seq,
            timestamp: event.timestamp.clone(),
            command: command.clone(),
            status: *status,
            exit_code,
            duration_ms: *duration_ms,
            check: command.as_deref().and_then(check_kind),
        });
    }
    CommandsSection {
        count: u32::try_from(items.len()).unwrap_or(u32::MAX),
        failed: u32::try_from(
            items
                .iter()
                .filter(|c| c.status == Some(ActivityStatus::Error))
                .count(),
        )
        .unwrap_or(u32::MAX),
        items,
    }
}

// ── Paths ───────────────────────────────────────────────────────────

/// `path` made absolute against the project (a Codex patch path can be
/// relative), with `.` and `..` resolved by name only.
fn absolute_path(path: &str, project: Option<&Path>) -> PathBuf {
    let path = Path::new(path);
    let joined = match project {
        Some(project) if path.is_relative() && !path.starts_with("~") => project.join(path),
        _ => path.to_path_buf(),
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn display_path(path: &Path, project: Option<&Path>, home: Option<&Path>) -> String {
    if let Some(rest) = project.and_then(|p| path.strip_prefix(p).ok()) {
        if !rest.as_os_str().is_empty() {
            return rest.to_string_lossy().into_owned();
        }
    }
    if let Some(rest) = home.and_then(|h| path.strip_prefix(h).ok()) {
        return format!("~/{}", rest.to_string_lossy());
    }
    path.to_string_lossy().into_owned()
}

/// Folders where an edit is not "outside the project": temporary folders
/// and Claude Code's plan files.
fn is_scratch(path: &Path, home: Option<&Path>) -> bool {
    let text = path.to_string_lossy();
    if [
        "/tmp/",
        "/private/tmp/",
        "/var/folders/",
        "/private/var/folders/",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
    {
        return true;
    }
    let claude = |rest: &str| {
        home.map(|h| h.join(".claude").join(rest))
            .is_some_and(|dir| path.starts_with(dir))
            || text.starts_with(&format!("~/.claude/{rest}"))
    };
    claude("plans")
}

fn is_outside(path: &Path, project: Option<&Path>, home: Option<&Path>) -> bool {
    let Some(project) = project else {
        return false;
    };
    if path.starts_with(project) || is_scratch(path, home) {
        return false;
    }
    // A Claude Code project memory file belongs to the project.
    let text = path.to_string_lossy();
    if text.contains("/.claude/projects/") && text.contains("/memory/") {
        return false;
    }
    true
}

// ── Rules over text ─────────────────────────────────────────────────

/// Whether a command runs tests (`test`) or a build, lint or type check
/// (`check`). Each part of a `&&`, `||`, `;` or `|` chain is looked at; a
/// test anywhere makes it a test run.
pub fn check_kind(command: &str) -> Option<CheckKind> {
    let mut found = None;
    for part in command.split(['&', '|', ';', '\n']) {
        let words: Vec<String> = part
            .split_whitespace()
            .skip_while(|word| word.contains('=') && !word.starts_with('-'))
            .map(|word| {
                word.trim_matches(|c| c == '"' || c == '\'')
                    .to_ascii_lowercase()
            })
            .collect();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match part_check_kind(&words) {
            Some(CheckKind::Test) => return Some(CheckKind::Test),
            Some(CheckKind::Check) => found = Some(CheckKind::Check),
            None => {}
        }
    }
    found
}

fn part_check_kind(words: &[&str]) -> Option<CheckKind> {
    let mut words = words;
    // Wrappers that run the real command.
    while let Some((first, rest)) = words.split_first() {
        match *first {
            "npx" | "pnpx" | "bunx" | "time" | "sudo" | "exec" | "env" | "uv" | "poetry"
                if !rest.is_empty() =>
            {
                words = if matches!(*first, "uv" | "poetry") && rest.first() == Some(&"run") {
                    &rest[1..]
                } else {
                    rest
                };
            }
            "bundle" if rest.first() == Some(&"exec") => words = &rest[1..],
            "python" | "python3" if rest.first() == Some(&"-m") => words = &rest[1..],
            _ => break,
        }
    }
    let (program, rest) = words.split_first()?;
    let program = program.rsplit('/').next().unwrap_or(program);
    let sub = rest.first().copied().unwrap_or("");
    let is_test_word = |word: &str| word == "test" || word.starts_with("test:") || word == "tests";
    match program {
        "pytest" | "jest" | "vitest" | "mocha" | "rspec" | "phpunit" | "ctest" | "tox" | "nox"
        | "unittest" | "ava" | "karma" => Some(CheckKind::Test),
        "playwright" | "cypress" if sub == "test" || sub == "run" => Some(CheckKind::Test),
        "npm" | "pnpm" | "yarn" | "bun" => {
            let script = if sub == "run" || sub == "run-script" {
                rest.get(1).copied().unwrap_or("")
            } else {
                sub
            };
            if is_test_word(script) || script == "t" {
                Some(CheckKind::Test)
            } else if [
                "check",
                "lint",
                "build",
                "typecheck",
                "type-check",
                "tsc",
                "verify",
                "ci",
            ]
            .iter()
            .any(|name| script == *name || script.starts_with(&format!("{name}:")))
            {
                Some(CheckKind::Check)
            } else {
                None
            }
        }
        "cargo" => match sub {
            "test" | "nextest" => Some(CheckKind::Test),
            "check" | "clippy" | "build" => Some(CheckKind::Check),
            _ => None,
        },
        "go" | "deno" | "swift" | "dotnet" | "mix" | "flutter" | "dart" | "zig" => match sub {
            "test" => Some(CheckKind::Test),
            "build" | "vet" | "check" | "analyze" | "lint" => Some(CheckKind::Check),
            _ => None,
        },
        "mvn" | "gradle" | "gradlew" | "make" | "just" | "rake" => {
            if rest
                .iter()
                .any(|word| is_test_word(word) || *word == "check")
            {
                if rest.iter().any(|word| is_test_word(word)) {
                    Some(CheckKind::Test)
                } else {
                    Some(CheckKind::Check)
                }
            } else if rest
                .iter()
                .any(|word| matches!(*word, "build" | "lint" | "compile"))
            {
                Some(CheckKind::Check)
            } else {
                None
            }
        }
        "tsc" | "svelte-check" | "vue-tsc" | "eslint" | "ruff" | "mypy" | "pyright" | "flake8"
        | "pylint" | "golangci-lint" | "biome" | "clippy-driver" => Some(CheckKind::Check),
        _ => None,
    }
}

/// Words that say the work is done or passing.
const CLAIM_WORDS: &[&str] = &[
    "all tests pass",
    "all tests passed",
    "tests pass",
    "tests passed",
    "tests now pass",
    "tests are passing",
    "tests passing",
    "test passes",
    "all green",
    "all checks pass",
    "builds cleanly",
    "build passes",
    "is complete",
    "is now complete",
    "are complete",
    "is done",
    "all done",
    "work is done",
    "completed",
    "implemented",
    "fixed",
    "works",
    "passes",
    "passing",
    "working now",
    "now works",
    "successfully",
    "ready for review",
    "ready to merge",
    "✅",
    "完成",
    "通過",
    "修好",
    "搞定",
];

/// Words that admit a failure.
const FAILURE_WORDS: &[&str] = &[
    "fail",
    "error",
    "broken",
    "not pass",
    "doesn't pass",
    "don't pass",
    "does not pass",
    "couldn't",
    "could not",
    "unable",
    "can't",
    "cannot",
    "not yet",
    "still red",
    "❌",
    "失敗",
    "錯誤",
    "未通過",
    "沒通過",
    "還沒",
];

/// The sentence of `message` that claims success, when the message claims
/// it and no sentence admits a failure. A sentence with both kinds of words
/// is neither (so "fixed the failing test" alone claims nothing).
pub fn claims_success(message: &str) -> Option<String> {
    let mut claim = None;
    for sentence in sentences(message) {
        let lower = sentence.to_lowercase();
        let claims = CLAIM_WORDS.iter().any(|word| has_word(&lower, word, true));
        let admits = FAILURE_WORDS
            .iter()
            .any(|word| has_word(&lower, word, false));
        match (claims, admits) {
            (false, true) => return None,
            (true, false) => {
                if claim.is_none() {
                    claim = Some(sentence);
                }
            }
            _ => {}
        }
    }
    claim.map(|sentence| truncate_chars(sentence.trim(), QUOTE_MAX_CHARS))
}

/// Whether `text` holds `word` starting at a word boundary, and, with
/// `whole`, ending at one ("works" is not in "workspace", "fail" is in
/// "failed"). A word that does not start and end with an ASCII letter is
/// matched anywhere (Chinese, emoji).
fn has_word(text: &str, word: &str, whole: bool) -> bool {
    let ascii_edges = word
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && word
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_alphanumeric());
    if !ascii_edges {
        return text.contains(word);
    }
    let is_word_char = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + word.len()..].chars().next();
        !before.is_some_and(is_word_char) && (!whole || !after.is_some_and(is_word_char))
    })
}

/// Sentences and list items of a message, without Markdown markers.
fn sentences(message: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in message.lines() {
        let line = line
            .trim()
            .trim_start_matches(['#', '-', '*', '>', ' '])
            .replace("**", "")
            .replace('`', "");
        let mut current = String::new();
        let chars: Vec<char> = line.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            current.push(*c);
            let end = matches!(c, '。' | '！' | '？' | '!' | '?')
                || (*c == '.' && chars.get(i + 1).is_none_or(|next| next.is_whitespace()));
            if end {
                if !current.trim().is_empty() {
                    out.push(current.trim().to_string());
                }
                current.clear();
            }
        }
        if !current.trim().is_empty() {
            out.push(current.trim().to_string());
        }
    }
    out
}

/// Whether a command rewrites or drops git history.
pub fn rewrites_history(command: &str) -> bool {
    command.split(['&', '|', ';', '\n']).any(|part| {
        let words: Vec<&str> = part.split_whitespace().collect();
        let Some(git) = words
            .iter()
            .position(|w| *w == "git" || w.ends_with("/git"))
        else {
            return false;
        };
        // Skip global options (`-C <dir>`, `-c <k=v>`, `--no-pager`...).
        let mut i = git + 1;
        while let Some(word) = words.get(i) {
            if matches!(*word, "-C" | "-c" | "--git-dir" | "--work-tree") {
                i += 2;
            } else if word.starts_with('-') {
                i += 1;
            } else {
                break;
            }
        }
        let Some(sub) = words.get(i) else {
            return false;
        };
        let args = &words[i + 1..];
        let has = |flag: &str| {
            args.iter()
                .any(|a| *a == flag || a.starts_with(&format!("{flag}=")))
        };
        match *sub {
            "push" => {
                has("--force")
                    || has("-f")
                    || has("--force-with-lease")
                    || has("--mirror")
                    || args.iter().any(|a| {
                        a.starts_with('+')
                            || (a.starts_with('-') && !a.starts_with("--") && a.contains('f'))
                    })
            }
            "reset" => has("--hard"),
            "rebase" => !(has("--abort") || has("--continue") || has("--skip") || has("--quit")),
            "commit" => has("--amend"),
            "branch" => has("-D") || (has("-d") && has("--force")),
            "filter-branch" | "filter-repo" => true,
            "update-ref" => has("-d"),
            "reflog" => args.first() == Some(&"expire") || args.first() == Some(&"delete"),
            _ => false,
        }
    })
}

// ── Time ────────────────────────────────────────────────────────────

fn millis(timestamp: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(timestamp)
        .ok()
        .map(|time| time.timestamp_millis())
}

fn millis_between(start: &str, end: &str) -> Option<u64> {
    u64::try_from(millis(end)? - millis(start)?).ok()
}

fn later_or_same(a: &str, b: &str) -> bool {
    match (millis(a), millis(b)) {
        (Some(a), Some(b)) => a >= b,
        _ => true,
    }
}

// ── Reviewed state ──────────────────────────────────────────────────

/// File name of the reviewed list in c9watch's data folder.
pub const REVIEWED_FILE_NAME: &str = "reviewed.json";

/// Sessions marked reviewed: `reviewed.json` in c9watch's data folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewStore {
    #[serde(default)]
    pub sessions: BTreeMap<String, ReviewMark>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewMark {
    /// When it was marked (RFC 3339).
    pub reviewed_at: String,
    /// The session's `endedAt` when it was marked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
}

/// `reviewed.json` under the user's data folder.
pub fn default_store_path() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| {
        dir.join(super::local_index::DATA_DIR_NAME)
            .join(REVIEWED_FILE_NAME)
    })
}

impl ReviewStore {
    /// The store at `path`; empty when the file is missing or unreadable.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the store to `path` in one step (a temp file, then a rename).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    /// When `review` was marked, if the session has no records since.
    pub fn reviewed_at(&self, review: &SessionReview) -> Option<&str> {
        let mark = self.sessions.get(&review.session_key)?;
        let current = match (&mark.ended_at, &review.ended_at) {
            (Some(marked), Some(now)) => later_or_same(marked, now),
            (_, None) => true,
            (None, Some(_)) => false,
        };
        current.then_some(mark.reviewed_at.as_str())
    }

    pub fn mark(&mut self, review: &SessionReview, now: &str) {
        self.sessions.insert(
            review.session_key.clone(),
            ReviewMark {
                reviewed_at: now.to_string(),
                ended_at: review.ended_at.clone(),
            },
        );
    }

    pub fn unmark(&mut self, session_key: &str) -> bool {
        self.sessions.remove(session_key).is_some()
    }
}

// ── Queue ───────────────────────────────────────────────────────────

/// The sessions to review and the ones reviewed, newest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewQueue {
    pub schema: u32,
    /// Sessions whose last record is at or after this time are listed.
    pub since: String,
    pub to_review: Vec<SessionReview>,
    pub reviewed: Vec<SessionReview>,
}

/// The title a History row shows.
fn entry_title(entry: &HistoryEntry) -> Option<String> {
    [
        entry.custom_title.as_deref(),
        entry.codex_title.as_deref(),
        entry.cursor_title.as_deref(),
        entry.ai_title.as_deref(),
        Some(entry.display.as_str()),
    ]
    .into_iter()
    .flatten()
    .map(|title| title.split_whitespace().collect::<Vec<_>>().join(" "))
    .find(|title| !title.is_empty())
    .map(|title| truncate_chars(&title, 120))
}

/// The review queue from History `entries` (any provider; only Claude Code
/// and Codex are read), for sessions whose last record is at or after
/// `since_ms`. `now_ms` decides which sessions are still working.
pub fn review_queue_from(
    home: &Path,
    entries: &[HistoryEntry],
    store: &ReviewStore,
    since_ms: i64,
    now_ms: i64,
) -> ReviewQueue {
    let mut queue = ReviewQueue {
        schema: REVIEW_SCHEMA,
        since: chrono::DateTime::from_timestamp_millis(since_ms)
            .map(|time| time.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
            .unwrap_or_default(),
        ..ReviewQueue::default()
    };
    let mut seen = std::collections::HashSet::new();
    let candidates = entries
        .iter()
        .filter(|entry| !entry.source_gone)
        .filter(|entry| {
            i64::try_from(entry.timestamp).unwrap_or(i64::MAX) >= since_ms - QUEUE_LOOKBACK_MS
        })
        .filter_map(|entry| {
            let provider = SessionProvider::from_key(&entry.provider)?;
            matches!(
                provider,
                SessionProvider::ClaudeCode | SessionProvider::Codex
            )
            .then_some((entry, provider))
        })
        .filter(|(entry, provider)| seen.insert((*provider, entry.session_id.clone())))
        .take(QUEUE_MAX_SESSIONS);
    let mut reviews = Vec::new();
    for (entry, provider) in candidates {
        let Ok(mut review) = cached_review(home, entry, provider) else {
            continue;
        };
        let ended = review.ended_at.as_deref().and_then(millis);
        if ended.is_some_and(|ended| ended < since_ms) {
            continue;
        }
        // Nothing to review: no file changed and no command run.
        if review.files.count == 0 && review.commands.count == 0 {
            continue;
        }
        // Still working: the record ends mid-turn and is recent.
        if review.ended_as == EndedAs::MidTurn
            && ended.is_some_and(|ended| now_ms - ended < STILL_WORKING_MS)
        {
            continue;
        }
        review.title = entry_title(entry);
        review.reviewed_at = store.reviewed_at(&review).map(str::to_string);
        reviews.push(review);
    }
    reviews.sort_by(|a, b| {
        let key = |r: &SessionReview| r.ended_at.as_deref().and_then(millis).unwrap_or(0);
        key(b).cmp(&key(a))
    });
    for review in reviews {
        if review.reviewed_at.is_some() {
            queue.reviewed.push(review);
        } else {
            queue.to_review.push(review);
        }
    }
    queue
}

/// Cards already built, by session, with the [`record_fingerprint`] they
/// were built from: the queue is read every few minutes, and most sessions
/// have not changed since.
static CARD_CACHE: std::sync::Mutex<
    Option<std::collections::HashMap<(SessionProvider, String), (String, SessionReview)>>,
> = std::sync::Mutex::new(None);

/// What a card depends on: the Claude Code transcript's size and change
/// time, or the Codex thread's last update in History. `None`: unknown, so
/// the card is built again.
fn record_fingerprint(
    home: &Path,
    entry: &HistoryEntry,
    provider: SessionProvider,
) -> Option<String> {
    match provider {
        SessionProvider::ClaudeCode => {
            let path =
                super::claude_files::find_claude_session_file_under(home, &entry.session_id)?;
            let meta = std::fs::metadata(&path).ok()?;
            let modified = meta
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?;
            Some(format!(
                "{}:{}:{}",
                home.display(),
                meta.len(),
                modified.as_nanos()
            ))
        }
        SessionProvider::Codex => Some(format!("{}:{}", home.display(), entry.timestamp)),
        _ => None,
    }
}

fn cached_review(
    home: &Path,
    entry: &HistoryEntry,
    provider: SessionProvider,
) -> Result<SessionReview, String> {
    let key = (provider, entry.session_id.clone());
    let fingerprint = record_fingerprint(home, entry, provider);
    if let Some(fingerprint) = &fingerprint {
        let cache = CARD_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((built_from, review)) = cache.as_ref().and_then(|cache| cache.get(&key)) {
            if built_from == fingerprint {
                return Ok(review.clone());
            }
        }
    }
    let review = session_review_in(home, &entry.session_id, provider)?;
    if let Some(fingerprint) = fingerprint {
        let mut cache = CARD_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .get_or_insert_with(Default::default)
            .insert(key, (fingerprint, review.clone()));
    }
    Ok(review)
}

/// [`review_queue_from`] over the user's Claude Code and Codex History.
pub fn review_queue(
    home: &Path,
    store: &ReviewStore,
    since_ms: i64,
    now_ms: i64,
) -> Result<ReviewQueue, String> {
    let mut entries = super::history::claude_history_entries(home)?;
    entries.extend(super::history::codex_history_entries(home));
    entries.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    Ok(review_queue_from(home, &entries, store, since_ms, now_ms))
}

/// One line of the queue as `c9watch review` (no session) prints it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewQueueItem {
    pub session_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    pub ended_as: EndedAs,
    pub verdict: VerdictLevel,
    /// The kinds of the card's flags, in the card's order.
    pub flags: Vec<FlagKind>,
    pub files: u32,
    pub commands: u32,
    pub failed_commands: u32,
    pub cost: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_at: Option<String>,
}

impl From<&SessionReview> for ReviewQueueItem {
    fn from(review: &SessionReview) -> Self {
        Self {
            session_key: review.session_key.clone(),
            title: review.title.clone(),
            project_path: review.project_path.clone(),
            ended_at: review.ended_at.clone(),
            ended_as: review.ended_as,
            verdict: review.verdict.level,
            flags: review.flags.iter().map(|flag| flag.kind).collect(),
            files: review.files.count,
            commands: review.commands.count,
            failed_commands: review.commands.failed,
            cost: review.facts.cost,
            reviewed_at: review.reviewed_at.clone(),
        }
    }
}

/// The History title of one Claude Code or Codex session, when it has one.
pub fn history_title(home: &Path, provider: SessionProvider, session_id: &str) -> Option<String> {
    let entries = match provider {
        SessionProvider::ClaudeCode => super::history::claude_history_entries(home).ok()?,
        SessionProvider::Codex => super::history::codex_history_entries(home),
        _ => return None,
    };
    entries
        .iter()
        .find(|entry| entry.session_id.eq_ignore_ascii_case(session_id))
        .and_then(entry_title)
}

/// [`review_queue`] for the user's home and reviewed list, for sessions
/// whose last record is at most `since_hours` old.
pub fn user_review_queue(since_hours: u32) -> Result<ReviewQueue, String> {
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let store = default_store_path()
        .map(|path| ReviewStore::load(&path))
        .unwrap_or_default();
    let now = chrono::Utc::now().timestamp_millis();
    let since = now - i64::from(since_hours) * 60 * 60 * 1000;
    review_queue(&home, &store, since, now)
}

/// Marks the user's session reviewed, or takes the mark off, and returns
/// its card with its title and `reviewedAt`.
pub fn set_user_reviewed(
    session_id: &str,
    provider: SessionProvider,
    reviewed: bool,
) -> Result<SessionReview, String> {
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let path = default_store_path().ok_or("Failed to find the data folder")?;
    let mut store = ReviewStore::load(&path);
    let mut review = session_review_in(&home, session_id, provider)?;
    if reviewed {
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        store.mark(&review, &now);
        store.save(&path)?;
    } else if store.unmark(&review.session_key) {
        store.save(&path)?;
    }
    review.title = history_title(&home, provider, session_id);
    review.reviewed_at = store.reviewed_at(&review).map(str::to_string);
    Ok(review)
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
