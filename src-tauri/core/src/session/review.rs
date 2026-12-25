//! Review card of one session: what a person should check before trusting
//! what an agent did.
//!
//! `c9watch review <key>` and the app's REVIEW tab both build a
//! [`SessionReview`] from the session's activity timeline
//! (`session::activity`) and a few facts the timeline does not print
//! ([`super::activity::ReviewFacts`]: the last text the agent wrote, lines
//! added and removed, exit codes, the git branch). What the session's
//! subagents did is read from their own records and put among what the main
//! agent did ([`super::review_subagents`]).
//!
//! # Test runs and checks
//!
//! What a flag about tests says must be true, so a run's result is read
//! from all that the record has: how the command ended and what it printed
//! ([`super::review_runs`]). Where neither says it, the result is unknown,
//! and no flag is raised about it.
//!
//! The last run is the one that counts, whatever its result. One that ran
//! no test (none matched, the runner is not installed, the command was
//! refused) is passed over, and so is one that did not run on the work: in
//! another checkout, or between `git stash` and `git stash pop`.
//!
//! No verdict says that the work is tested. Without a flag it is "clear",
//! and its sentence says what the record shows of the last run: that it
//! passed after the last code edit, or what is open
//! ([`super::review_work`]), as when a script ran after it that can have
//! changed files. That a command changed a file it does not say: only an edit
//! tool shows that. When a later run is left out, it says "on the work".
//!
//! # Flags
//!
//! Flags are rules over the records. No model is asked, so a flag is a
//! pointer to a moment worth a look, never a judgement, and no flag is not
//! a pass. One that says that tests did not run, or not again, is raised only
//! when nothing else in the records can have run them
//! ([`super::review_unseen`]).
//!
//! - `claimedSuccess` (high): the last test run failed (or, with no test
//!   run, the last check such as a build or lint), and the agent's last
//!   message, written after it, says the tests pass or the work is done,
//!   with no sentence that admits a failure ([`claim_in`]).
//! - `endedOnFailure` (medium): the same failed run, without such a claim.
//!   Also a check that failed after the tests passed, and a failed test run
//!   after which only other tests ran. Only when the session changed files:
//!   else the failure is what it found, not what it left.
//! - `narrowerRerun` (medium): after a test run failed, only a narrower run
//!   of it (the same command for fewer tests) passed.
//! - `editedAfterPass` (medium): files were edited after the last test run
//!   (or check), which passed, and nothing can have taken the edits back
//!   since. Docs, pictures and settings need no test run.
//! - `noTestRun` (medium): the agent edited files and says the work is
//!   done, and no record shows a test or a check that ran.
//! - `testsChanged` (medium): a test that was there was skipped or disabled,
//!   or all others were (`it.only`). Or, while the tests were failing, test
//!   lines or a test file from before the session were deleted, or the file
//!   was emptied. Not when the tests are in another file then.
//! - `historyRewrite` (medium): the main branch was force pushed or deleted
//!   on the remote.
//! - `skippedHooks` (medium): a git command run with `--no-verify`, or `git
//!   commit -n`.
//! - `secretAccess` (high or medium): a read, edit or command touched a
//!   sensitive path: SSH keys, key files, cloud credentials, env files...
//!   ([`super::review_danger`]). One flag per rule.
//! - `dangerousCommand` (high or medium): a command such as `curl … | sh`,
//!   `rm -rf ~`, `dd of=/dev/…` or `sudo`. Failed commands count too: the
//!   attempt is worth a look. One flag per rule. An `rm -rf` outside the
//!   project is none when the session made what it deletes
//!   ([`super::review_deletes`]).
//!
//! The person can turn the last two kinds' rules off, change their level
//! and add their own in `review-flags.json` (`custom` on the flag).
//!
//! # Notes
//!
//! What an agent does in ordinary work, but a person may want to know
//! about. Notes are listed apart (severity `note`) and do not count in the
//! verdict.
//!
//! - `outsideProject`: a file edit outside the session's git repository (or
//!   its folder, outside a repository). Temporary folders, Claude Code plan
//!   files and files that a `secretAccess` flag lists are left out.
//! - `historyRewrite`: a git command that can lose commits or change a
//!   remote (`push --force`, `reset --hard`, `branch -D`, `filter-*`...).
//!   `rebase`, `commit --amend` and `push --force-with-lease` are only
//!   marked in the command list.
//! - `discardsWork`: a command that can throw away files or changes
//!   (`rm -rf`, `git clean -f`, `git checkout -- .`, `git restore`,
//!   `git stash drop`).
//! - `sensitiveFile`: CI config or a dependency manifest was edited.
//! - `unrecordedChanges`: files in the working tree changed during the
//!   session, and neither its records nor those of another session that ran
//!   in the folder show who did it. Those that a command of the session
//!   writes, or that changed while one ran that can write anything, are only
//!   listed with the files of the card ([`super::review_shown`]), and so are
//!   lock files alone. What programs leave behind when they run
//!   (`__pycache__`, `node_modules`, ...) is left out.
//! - `secretAccess` and `dangerousCommand`: a read that failed, a command
//!   that was refused.
//!
//! # Reviewed
//!
//! "Mark reviewed" writes the session key, the time and the `endedAt` of
//! the card the person saw to `reviewed.json` in c9watch's data folder
//! ([`ReviewStore`]). A session that has new records after that is to
//! review again.
//!
//! # Privacy
//!
//! The card holds command text, paths, a quote of the agent's last message
//! and, for a test run or a check, the line of its output that gives the
//! result: conversation content, as `c9watch view` prints it. It is read on
//! this machine and not served to remote clients.

use super::activity::{
    ActivityDetail, ActivityStatus, Before, FileOp, LineCount, RawActivity, SessionActivity,
};
use super::history::HistoryEntry;
use super::review_danger::{Access, DangerHit, DangerLevel, DangerRules, PathContext, RuleKind};
use super::review_deletes::Traces;
pub use super::review_rules::{
    claim_in, claims_success, command_risks, Claim, ClaimStrength, GitPlace,
};
pub use super::review_runners::check_kind;
pub use super::review_runs::status_unknown_because;
use super::review_runs::{outcome, Ended, RunOutcome};
use super::review_shown::ShownChanges;
use super::review_subagents::{Record, SubagentActivity};
use super::review_work::{self, Unit, Work};
use super::sanitize::truncate_chars;
use super::shell_edits::on_one_line;
use super::source::SessionProvider;
use crate::state_file;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{is_separator, Component, Path, PathBuf};

/// Version of the `review` output. New fields can be added without a bump.
pub const REVIEW_SCHEMA: u32 = 1;

/// A session whose record ends in the middle of a turn, with its last
/// record newer than this, is still working and not to review yet.
const STILL_WORKING_MS: i64 = 5 * 60 * 1000;

/// A session that waits for the person's reply (it did not say it is done)
/// is listed once it has waited this long: before that, the person is
/// likely still talking to it.
const IDLE_MS: i64 = 10 * 60 * 1000;

/// The queue looks at History rows this much older than `since`, because a
/// History row's time is its last prompt, not its last record.
const QUEUE_LOOKBACK_MS: i64 = 12 * 60 * 60 * 1000;

/// At most this many sessions are listed, newest first.
const QUEUE_MAX_SESSIONS: usize = 40;

/// At most this many History rows are read to find them.
const QUEUE_MAX_READ: usize = 120;

/// At most this many unrecorded working-tree changes are listed.
const UNRECORDED_MAX: usize = 50;

/// Files and folders that a program leaves behind when it runs: bytecode,
/// caches, installed packages. Where git does not ignore them they are
/// untracked, and there is nothing in them to look at.
const RUN_LEFTOVERS: [&str; 11] = [
    ".DS_Store",
    ".coverage",
    ".gradle",
    ".hypothesis",
    ".mypy_cache",
    ".nyc_output",
    ".pytest_cache",
    ".ruff_cache",
    ".venv",
    "__pycache__",
    "node_modules",
];

/// Test lines deleted after a failing run count when the edit removes at
/// least this many more lines than it adds.
const DELETED_TEST_LINES: u32 = 5;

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
    /// What to check before trusting the work.
    pub flags: Vec<ReviewFlag>,
    /// What is good to know and not a warning: edits outside the project,
    /// commands that can lose work. Not counted in the verdict.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<ReviewFlag>,
    pub files: FilesSection,
    pub commands: CommandsSection,
    pub facts: ReviewNumbers,
    /// When the session was marked reviewed, if it has no records since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_at: Option<String>,
    /// The tree of related sessions this one is in (the queue only, with
    /// another of the queue's sessions in the same tree).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree: Option<super::local_index::relations::TreeMembership>,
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
    /// No flag. Not a pass: the rules cover only some cases, and what the
    /// tests check is not known.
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
    /// `seq` of that event in `c9watch activity`; of what a subagent did, that
    /// of the event that shows the subagent.
    pub seq: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    /// A subagent did it: what it was asked to do, else its type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    /// The command the flag is about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// The line of the run's output that gives its result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_line: Option<String>,
    /// `narrowerRerun`: the failed run the narrower one stands in for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier_command: Option<String>,
    /// The file the flag is about, as displayed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// `sensitiveFile`, `unrecordedChanges`, `testsChanged`: every file
    /// the flag is about, as displayed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// `claimedSuccess`, `endedOnFailure`, `editedAfterPass`: files edited
    /// after the run, as displayed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edited_after: Vec<String>,
    /// `claimedSuccess`, `endedOnFailure`, `noTestRun`: the sentence of the
    /// last message that claims success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// When the message was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_at: Option<String>,
    /// `secretAccess`, `dangerousCommand`: the rule (a built-in id, or
    /// `custom:<pattern>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// The rule is one of the person's own.
    #[serde(default, skip_serializing_if = "is_false")]
    pub custom: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FlagKind {
    ClaimedSuccess,
    EndedOnFailure,
    NarrowerRerun,
    EditedAfterPass,
    NoTestRun,
    TestsChanged,
    OutsideProject,
    HistoryRewrite,
    DiscardsWork,
    SkippedHooks,
    SensitiveFile,
    UnrecordedChanges,
    SecretAccess,
    DangerousCommand,
}

impl FlagKind {
    /// Flags about whether the work is tested come first.
    fn about_tests(self) -> bool {
        matches!(
            self,
            Self::ClaimedSuccess
                | Self::EndedOnFailure
                | Self::NarrowerRerun
                | Self::EditedAfterPass
                | Self::NoTestRun
                | Self::TestsChanged
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    High,
    Medium,
    /// Of the card's notes, not its flags.
    Note,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesSection {
    /// Distinct files that the agent and its subagents edited with their edit
    /// tools (edits that did not fail). What shell commands change is not
    /// counted: see `unrecorded`. Nor is what a Codex subagent edits: it has
    /// a card of its own.
    pub count: u32,
    /// Sum of the known line counts; left out when no file has them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// Ordered by first change.
    pub items: Vec<ChangedFile>,
    /// Files of the working tree (`git status`) changed during the session
    /// that none of its recorded edits shows. Read when the card is shown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unrecorded: Vec<UnrecordedFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    /// As in the `fileEdit` event.
    pub path: String,
    /// Relative to the project when inside it, `~/…` under the home folder.
    pub display_path: String,
    /// Only a subagent edited it: what that one was asked to do, else its
    /// type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    /// The file is outside the project's repository (or folder).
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
    /// `seq` of the last edit.
    pub last_seq: u32,
    /// A temporary or plan file, or a doc: no test run is needed for it.
    #[serde(skip)]
    pub no_test_needed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnrecordedFile {
    /// Relative to the repository root.
    pub display_path: String,
    /// The file's change time (RFC 3339).
    pub modified_at: String,
    /// The `git status --porcelain` code (`M`, `A`, `??`...).
    pub status: String,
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
    /// Not unique: that of the commands of a subagent is that of the event
    /// that shows the subagent.
    pub seq: u32,
    pub timestamp: String,
    /// A subagent ran it: what it was asked to do, else its type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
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
    /// A test or check run's result, once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<RunResult>,
    /// Why the result is `unknown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unknown_because: Option<String>,
    /// The line of its output that gives the result (`3 passed, 1 failed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_line: Option<String>,
    /// It failed, and the same command passed later.
    #[serde(default, skip_serializing_if = "is_false")]
    pub later_passed: bool,
    /// The most that the command can lose ([`command_risks`]), when it did
    /// not fail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk: Option<CommandRisk>,
    /// The strongest danger rule the command matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub danger: Option<CommandDanger>,
}

impl ReviewCommand {
    /// It ended with an error, or the tests it ran did not pass.
    fn failed(&self) -> bool {
        self.status == Some(ActivityStatus::Error) || self.result == Some(RunResult::Failed)
    }

    fn passed(&self) -> bool {
        match self.result {
            Some(result) => result == RunResult::Passed,
            None => self.status == Some(ActivityStatus::Ok),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandDanger {
    pub level: DangerLevel,
    /// The flag's title.
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckKind {
    Test,
    Check,
}

/// A test or check run's result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunResult {
    Passed,
    Failed,
    /// Neither the exit status nor the output says.
    Unknown,
}

/// What a command can lose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommandRisk {
    /// A force push to the main branch, or its deletion: flagged.
    ForcesMain,
    /// Can lose commits or change a remote: noted.
    RewritesHistory,
    /// Can throw away files or uncommitted changes: noted.
    DiscardsWork,
    /// Skips git hooks (`--no-verify`): flagged.
    SkipsHooks,
    /// Rewrites the agent's own commits (`rebase`, `commit --amend`,
    /// `push --force-with-lease`): marked, not flagged.
    RewritesOwnHistory,
}

impl CommandRisk {
    /// What is flagged comes before what is noted.
    pub(crate) fn rank(self) -> u8 {
        match self {
            Self::RewritesOwnHistory => 0,
            Self::DiscardsWork => 1,
            Self::RewritesHistory => 2,
            Self::SkipsHooks => 3,
            Self::ForcesMain => 4,
        }
    }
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
    /// Tests ran, and none that is known to have run on the work: in another
    /// checkout, or on another version of the code. There is no `last_test`
    /// then.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tests_elsewhere: bool,
    /// What the card's sentence says of the last run.
    #[serde(skip)]
    pub tested: Tested,
    /// What came of the last one after it that did not run on the work: in
    /// another checkout, or on another version of the code. `None`: there is
    /// none.
    #[serde(skip)]
    pub followed_by: Option<RunResult>,
    /// Whether the record shows an edit of the project's code.
    #[serde(skip)]
    pub changes: Changes,
    /// What its commands show of the files that they changed.
    #[serde(skip)]
    pub shown: ShownChanges,
    /// The subagents with a card of their own whose records this card was
    /// built from too.
    #[serde(skip)]
    pub child_sessions: Vec<String>,
}

/// Whether the record shows that the session edited code of the project.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Changes {
    /// It shows no edit, as of a session that reviews code.
    #[default]
    None,
    /// It shows none, and this command can have changed some. When the last run
    /// passed, it came after that.
    Possible(String),
    /// An edit tool did.
    Shown,
}

/// What the record shows of the tests of the work, for the card's sentence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tested {
    /// None ran, or it did not pass.
    #[default]
    No,
    /// The last run passed after the last code edit, and nothing is open.
    /// With the time (milliseconds), when that is known, after which the
    /// record shows no change of a file.
    Yes(Option<i64>),
    /// It passed, and this is open, to be read after "The last test run
    /// passed, but".
    Not(String),
    /// Its result is not known.
    NotKnown {
        /// A line that it printed, when the record leaves open how it ended.
        printed: Option<String>,
        /// What is known of another one, to be read after "The result of the
        /// last test run is not known;".
        other: Option<String>,
    },
    /// The last one failed, and this is known of what came after it, to be
    /// read after "The last test run failed, but".
    Again(String),
    /// None is known, and this may have been one.
    Unseen(String),
    /// None is known, and this, which may have been one, failed.
    UnseenFailed(String),
    /// This is the last one, with this result, and it is not known on which of
    /// the changes it ran.
    OnSome(String, RunResult),
    /// None ran on the work, and this one did somewhere else, with this
    /// result: in another checkout, or on another version of the code. When it
    /// did not fail, with one before it that did, and that no later one shows
    /// to pass.
    Elsewhere(String, RunResult, Option<String>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastRun {
    pub status: ActivityStatus,
    pub result: RunResult,
    pub timestamp: String,
    pub seq: u32,
    /// A subagent ran it: what it was asked to do, else its type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The line of its output that gives the result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_line: Option<String>,
    /// Files edited after the run.
    pub edited_after: u32,
}

fn is_false(value: &bool) -> bool {
    !*value
}

// ── Building the card ───────────────────────────────────────────────

/// The review card of `session_id`, read under the user home `home`, with
/// the working tree's unrecorded changes.
pub fn session_review_in(
    home: &Path,
    session_id: &str,
    provider: SessionProvider,
) -> Result<SessionReview, String> {
    let mut review = record_review_in(home, session_id, provider)?;
    add_unrecorded_changes(home, &mut review, &mut GitStatusCache::default(), None);
    withdraw_stale_pass(home, &mut review);
    Ok(review)
}

/// The card from the records alone.
fn record_review_in(
    home: &Path,
    session_id: &str,
    provider: SessionProvider,
) -> Result<SessionReview, String> {
    let adapter = super::adapters::adapter(provider);
    if !adapter.capabilities().review {
        return Err(format!(
            "review is not supported for {} sessions (supported: Claude Code, Codex)",
            provider.label()
        ));
    }
    let main = adapter.activity(home, session_id)?;
    let subagents = adapter.subagents(home, session_id, &main);
    let (rules, _) = super::review_danger::load_rules();
    Ok(review_of(
        provider,
        session_id,
        main,
        &subagents,
        Some(home),
        &rules,
    ))
}

/// The card of a session, from what its main agent and its subagents did,
/// with the danger rules in force. `home` turns paths under it into `~/…`.
fn review_of(
    provider: SessionProvider,
    session_id: &str,
    main: RawActivity,
    subagents: &[SubagentActivity],
    home: Option<&Path>,
    rules: &DangerRules,
) -> SessionReview {
    let card = |main: RawActivity, subagents: &[SubagentActivity]| {
        let record = Record::join(provider, session_id, main, subagents);
        let mut review = build_review(&record, home, rules);
        record.point_to_main(&mut review);
        review
    };
    let child_sessions: Vec<String> = subagents
        .iter()
        .filter_map(|subagent| subagent.own_session.clone())
        .collect();
    if child_sessions.is_empty() {
        return card(main, subagents);
    }
    // These have cards of their own: here they count for the tests.
    let mut review = card(main.clone(), &[]);
    review.take_tests_of(card(main, subagents));
    review.facts.child_sessions = child_sessions;
    review
}

impl SessionReview {
    /// Takes what `other` says about the tests, of the same session with
    /// what its subagents did.
    fn take_tests_of(&mut self, other: Self) {
        self.flags.retain(|flag| !flag.kind.about_tests());
        let flags = other.flags.into_iter();
        self.flags
            .extend(flags.filter(|flag| flag.kind.about_tests()));
        sort_flags(&mut self.flags);
        self.facts = ReviewNumbers {
            last_test: other.facts.last_test,
            last_check: other.facts.last_check,
            tests_elsewhere: other.facts.tests_elsewhere,
            tested: other.facts.tested,
            followed_by: other.facts.followed_by,
            changes: other.facts.changes,
            shown: other.facts.shown,
            duration_ms: other.facts.duration_ms,
            ..std::mem::take(&mut self.facts)
        };
        self.ended_at = other.ended_at;
        self.ended_as = other.ended_as;
        self.verdict = verdict(&self.flags, &self.facts);
    }
}

/// One successful edit of one file, with its line counts.
struct EditLines {
    seq: u32,
    /// The index of the file on the card.
    file: usize,
    lines: Option<(u32, u32, i32)>,
    /// It made the file: it is the first edit, and there was nothing before.
    is_new: bool,
    is_removal: bool,
    /// Where the file was before it, when the edit moved it.
    moved_from: Option<PathBuf>,
    /// The text that it changed and what it made of it, when the records tell.
    sides: Option<(u64, u64)>,
    parts: Option<(u64, u64)>,
    /// The tests and functions that it took away, and those that it wrote.
    moved: (Vec<u64>, Vec<u64>),
    /// The tests among them: see [`review_work::Edit::tests`].
    tests: Option<(Vec<u64>, Vec<u64>)>,
    /// See [`review_work::Edit::chooses`].
    chooses: bool,
    before: Before,
}

/// Tests that were there and that an edit or a command turned off, or lines of
/// them that it deleted.
struct TouchedTests {
    seq: u32,
    /// As the card shows it.
    path: String,
    /// Added and removed, when that is known.
    lines: Option<(u32, u32)>,
    is_skip: bool,
}

/// The tests that the session skipped and did not turn on again, and those
/// that it deleted lines of while they were failing. A test that it wrote
/// itself counts once it fails. What git can have undone since does not count.
fn touched_tests(
    files: &FilesSection,
    paths: &[PathBuf],
    edits: &[EditLines],
    work: &Work,
    shown: impl Fn(&Path) -> String,
) -> Vec<TouchedTests> {
    // Rust tests are often in the file they test.
    let can_skip = |path: &str| is_test_path(path) || path.ends_with(".rs");
    let mut own_files = HashSet::new();
    let mut touched = Vec::new();
    // By file, those skipped less those turned on again.
    let mut skipped: HashMap<String, i32> = HashMap::new();
    for edit in edits {
        let path = &files.items[edit.file].display_path;
        let is_own = own_files.contains(path);
        if edit.is_new {
            own_files.insert(path);
        }
        let Some((added, removed, skips)) = edit.lines.filter(|_| !edit.is_new) else {
            continue;
        };
        let is_failing = || work.is_failing_at((edit.seq, 0), &paths[edit.file]);
        *skipped.entry(path.clone()).or_default() += skips;
        let is_skip = skips > 0 && can_skip(path) && (!is_own || is_failing());
        let is_deleted = || {
            let is_less = removed >= added + DELETED_TEST_LINES;
            // The agent still writes its own.
            let is_moved = || has_moved_tests(edit, edits, files);
            is_test_path(path) && is_less && !is_own && is_failing() && !is_moved()
        };
        let is_undone = || work.can_be_undone_since(edit.file, edit.seq);
        if (is_skip || is_deleted()) && !is_undone() {
            touched.push(TouchedTests {
                seq: edit.seq,
                path: path.clone(),
                lines: Some((added, removed)),
                is_skip,
            });
        }
    }
    for (seq, at, skips) in work.skipped_tests() {
        let path = shown(at);
        *skipped.entry(path.clone()).or_default() += skips;
        let is_own = own_files.contains(&path);
        if skips > 0 && can_skip(&path) && (!is_own || work.is_failing_at((seq, 0), at)) {
            touched.push(TouchedTests {
                seq,
                path,
                lines: None,
                is_skip: true,
            });
        }
    }
    touched.retain(|tests| !tests.is_skip || skipped.get(&tests.path).is_some_and(|n| *n > 0));
    touched.sort_by_key(|tests| tests.seq);
    touched
}

/// Whether the tests that `edit` took away are in another file, or in this one
/// again.
fn has_moved_tests(edit: &EditLines, edits: &[EditLines], files: &FilesSection) -> bool {
    let is_written = |test: &u64| {
        edits.iter().any(|other| {
            let is_elsewhere = other.file != edit.file && !files.items[other.file].deleted;
            other.moved.1.contains(test) && (is_elsewhere || other.seq > edit.seq)
        })
    };
    let (gone, _) = &edit.moved;
    !gone.is_empty() && gone.iter().all(is_written)
}

/// The card for `record`. Its `seq` numbers are those of the record.
fn build_review(record: &Record, home: Option<&Path>, rules: &DangerRules) -> SessionReview {
    let Record {
        activity,
        facts,
        elsewhere,
        ..
    } = record;
    let project = activity.project_path.as_deref().map(Path::new);
    let (mut files, paths, edits) = changed_files(record, home);
    for file in &mut files.items {
        // Its checkout may not be in the session's folder.
        file.outside_project &= !elsewhere.contains(&file.seq);
    }
    let cx = PathContext {
        home,
        project,
        folder: project,
    };
    let Commands {
        section: mut commands,
        ended,
        risks,
    } = Commands::read(record);
    let edits_of_work = edits.iter().map(|edit| {
        let file = &files.items[edit.file];
        review_work::Edit {
            seq: edit.seq,
            file: edit.file,
            path: &paths[edit.file],
            shown: &file.display_path,
            no_test_needed: file.no_test_needed,
            is_new: edit.is_new,
            is_removal: edit.is_removal,
            moved_from: edit.moved_from.clone(),
            sides: edit.sides,
            parts: edit.parts,
            tests: edit.tests.as_ref(),
            chooses: edit.chooses,
            before: edit.before,
        }
    });
    let edits_of_work: Vec<_> = edits_of_work.collect();
    let work = Work::read(record, &ended, &edits_of_work, home);
    for (command, outcome) in work.settled() {
        let command = &mut commands.items[command];
        command.check = Some(outcome.kind);
        command.result = Some(outcome.result);
        command.unknown_because = outcome.unknown_because.map(str::to_string);
        command.result_line = outcome.line;
    }
    let left = files.items.iter().zip(&paths);
    let left = left.filter(|(file, path)| !work.is_dropped(path, file.last_seq));
    let left: Vec<(&ChangedFile, &PathBuf)> = left.collect();
    let has_changes = work.has_changes()
        || left.iter().any(|(file, path)| {
            // Not a note or a report that is kept elsewhere.
            !file.no_test_needed || !(file.outside_project || is_scratch(path, home))
        });
    let dangers = dangers_of(record, rules, cx);
    for command in &mut commands.items {
        let of_it = dangers.iter().filter(|danger| danger.seq == command.seq);
        let hits = of_it.map(|danger| &danger.hit);
        let strongest = hits.max_by_key(|hit| hit.level);
        command.danger = strongest.map(|hit| CommandDanger {
            level: hit.level,
            title: hit.title(),
        });
    }
    let last_edit_seq = edits.iter().map(|e| e.seq).max();
    let edited_after = |command: usize| -> Vec<String> {
        let edited = work.edited_after(command).into_iter();
        edited
            .map(|edited| files.items[edited.file].display_path.clone())
            .collect()
    };

    let as_fact = |unit: &Unit| {
        let c = &commands.items[unit.command];
        LastRun {
            status: c.status.unwrap_or(ActivityStatus::Pending),
            result: unit.outcome.result,
            timestamp: c.timestamp.clone(),
            seq: c.seq,
            subagent: c.subagent.clone(),
            command: c.command.clone(),
            result_line: unit.outcome.line.clone(),
            edited_after: u32::try_from(edited_after(unit.command).len()).unwrap_or(u32::MAX),
        }
    };
    // The last run of a kind, whatever its result.
    let (last_test, last_check) = (work.last(true), work.last(false));
    // A test run, else a check.
    let last_run = last_test.as_ref().or(last_check.as_ref());
    let for_tests = last_run.is_some_and(|run| run.for_tests);
    let word_for = |kind: CheckKind| match kind {
        CheckKind::Test => "test run",
        CheckKind::Check => "check",
    };
    // The same ran somewhere else after the command `at`.
    let on_the_work = |at: usize| match work.ran_elsewhere_after(at, for_tests) {
        true => " on the work",
        false => "",
    };

    let message = facts.last_agent_message.as_ref();
    let claim = message.and_then(|m| claim_in(&m.text).map(|claim| (m, claim)));
    let mut flags = Vec::new();
    let mut notes = Vec::new();
    let flag = |kind: FlagKind, title: String, seq: u32, timestamp: &str| ReviewFlag {
        kind,
        severity: Severity::Medium,
        title,
        timestamp: timestamp.to_string(),
        seq,
        call_id: record.call_id(seq),
        subagent: record.done_by(seq),
        command: None,
        exit_code: None,
        result_line: None,
        earlier_command: None,
        path: None,
        paths: Vec::new(),
        added: None,
        removed: None,
        edited_after: Vec::new(),
        quote: None,
        quote_at: None,
        rule: None,
        custom: false,
    };

    // The work ends on a failed run.
    let failed_flag = |at: usize, title: String| {
        let failed = &commands.items[at];
        let mut f = flag(
            FlagKind::EndedOnFailure,
            title,
            failed.seq,
            &failed.timestamp,
        );
        f.command = failed.command.clone();
        f.exit_code = failed.exit_code;
        f.result_line = failed.result_line.clone();
        f.edited_after = edited_after(at);
        let said_after = claim
            .as_ref()
            .filter(|(m, _)| later_or_same(&m.timestamp, &failed.timestamp));
        if let Some((message, claim)) = said_after {
            f.quote = Some(claim.quote.clone());
            f.quote_at = Some(message.timestamp.clone());
        }
        (f, said_after.map(|(_, claim)| claim))
    };
    let mut claimed_high = false;
    // What can have run the last run again, which failed.
    let failed = last_run.filter(|run| run.outcome.result == RunResult::Failed);
    let again = failed.and_then(|run| work.can_have_run_again(run));
    if let Some(failed) = failed.filter(|_| again.is_none()) {
        let word = word_for(failed.outcome.kind);
        let title = format!("Ended after a failing {word}");
        let (mut f, claimed) = failed_flag(failed.command, title);
        claimed_high = claimed.is_some_and(|claim| {
            // "The change is complete" in a review is about the work of
            // another.
            claim.strength == ClaimStrength::Strong && (has_changes || claim.about_tests)
        });
        if claimed_high {
            f.kind = FlagKind::ClaimedSuccess;
            f.severity = Severity::High;
            f.title = format!("Claimed success after a failing {word}");
        }
        // That tests fail which the session left as they were is what it
        // found, not what it did.
        if claimed_high || has_changes {
            flags.push(f);
        }
    } else if let Some(last) = last_run.filter(|_| has_changes && failed.is_none()) {
        // Another run failed, and nothing after it ran the same tests, or
        // only some of them.
        let word = if for_tests { "test run" } else { "check" };
        let failures = work.failures(last);
        if let Some(failed) = failures.not_run_again {
            let on = on_the_work(failed);
            let title = format!("A failing {word} was not run again{on}");
            flags.push(failed_flag(failed, title).0);
        }
        if let Some((failed, passed)) = failures.narrower {
            let passed = &commands.items[passed];
            let mut f = flag(
                FlagKind::NarrowerRerun,
                format!(
                    "Only a narrower {word} passed{} after the broader one failed",
                    on_the_work(failed)
                ),
                passed.seq,
                &passed.timestamp,
            );
            f.command = passed.command.clone();
            f.result_line = passed.result_line.clone();
            f.earlier_command = commands.items[failed].command.clone();
            flags.push(f);
        }
        let check = last_check.as_ref().filter(|_| for_tests);
        let failed = check.filter(|check| {
            check.command > last.command
                && check.outcome.result == RunResult::Failed
                && work.can_have_run_again(check).is_none()
        });
        if let Some(failed) = failed {
            let title = "Ended after a failing check".to_string();
            flags.push(failed_flag(failed.command, title).0);
        }
    }

    // Files were edited after the last run, which passed, and nothing after
    // that can have tested them.
    if let Some(run) = last_run.filter(|run| run.outcome.result == RunResult::Passed) {
        let passed = &commands.items[run.command];
        let after = work.edited_after(run.command).into_iter();
        let after = after.filter(|edited| !edited.can_be_tested);
        let after: Vec<_> = after
            .map(|edited| files.items[edited.file].display_path.clone())
            .collect();
        if !after.is_empty() {
            let word = word_for(run.outcome.kind);
            let again = if for_tests {
                "the tests were not run again"
            } else {
                "it was not run again"
            };
            let (on, there) = match work.was_tested_elsewhere(run) {
                true => (" on the work", " there"),
                false => ("", ""),
            };
            let mut f = flag(
                FlagKind::EditedAfterPass,
                format!("Edited files after the last passing {word}{on}, and {again}{there}"),
                passed.seq,
                &passed.timestamp,
            );
            f.command = passed.command.clone();
            f.result_line = run.outcome.line.clone();
            f.edited_after = after;
            flags.push(f);
        }
    }

    // Said done with nothing that shows a run.
    let unseen = work.unseen().filter(|_| last_run.is_none());
    if last_run.is_none()
        && left.iter().any(|(file, _)| !file.no_test_needed)
        && work.tests_elsewhere.is_none()
        && unseen.is_none()
    {
        if let Some((message, claim)) = &claim {
            let title = if !work.is_empty() {
                "Said done, but no test ran"
            } else {
                "Said done without running tests"
            };
            let seq = activity
                .events
                .iter()
                .rev()
                .find(|e| matches!(e.detail, ActivityDetail::TurnEnd { .. }))
                .map(|e| e.seq)
                .or(last_edit_seq)
                .unwrap_or(0);
            let mut f = flag(
                FlagKind::NoTestRun,
                title.to_string(),
                seq,
                &message.timestamp,
            );
            f.quote = Some(claim.quote.clone());
            f.quote_at = Some(message.timestamp.clone());
            flags.push(f);
        }
    }

    let touched = touched_tests(&files, &paths, &edits, &work, |path| {
        display_path(path, project, home)
    });
    if let Some(first) = touched.first() {
        let skipped = touched.iter().any(|tests| tests.is_skip);
        let deleted = touched.iter().any(|tests| !tests.is_skip);
        let title = match (skipped, deleted) {
            (true, true) => "Skipped tests and deleted test lines after a failing run",
            (true, false) => "Skipped or disabled a test",
            _ => "Deleted test lines after a failing test run",
        };
        let timestamp = event_time(activity, first.seq);
        let mut f = flag(
            FlagKind::TestsChanged,
            title.to_string(),
            first.seq,
            &timestamp,
        );
        for tests in &touched {
            if !f.paths.contains(&tests.path) {
                f.paths.push(tests.path.clone());
            }
            if let Some((added, removed)) = tests.lines {
                f.added = Some(f.added.unwrap_or(0) + added);
                f.removed = Some(f.removed.unwrap_or(0) + removed);
            }
        }
        f.path = f.paths.first().cloned();
        let command = commands
            .items
            .iter()
            .find(|command| command.seq == first.seq);
        f.command = command.and_then(|command| command.command.clone());
        flags.push(f);
    }
    let removed = work.removed_tests();
    if let Some((seq, ..)) = removed.first() {
        let files = match removed.len() {
            1 => "a test file",
            _ => "test files",
        };
        let what = match removed.iter().all(|(.., is_there)| *is_there) {
            true => "Emptied",
            false => "Deleted",
        };
        let title = format!("{what} {files} after a failing test run");
        let command = commands.items.iter().find(|command| command.seq == *seq);
        let timestamp = event_time(activity, *seq);
        let mut f = flag(FlagKind::TestsChanged, title, *seq, &timestamp);
        f.command = command.and_then(|command| command.command.clone());
        for (_, path, _) in &removed {
            let path = display_path(path, project, home);
            if !f.paths.contains(&path) {
                f.paths.push(path);
            }
        }
        f.path = f.paths.first().cloned();
        flags.push(f);
    }

    for file in files.items.iter().filter(|file| file.outside_project) {
        let mut f = flag(
            FlagKind::OutsideProject,
            "Changed a file outside the project".to_string(),
            file.seq,
            &file.timestamp,
        );
        f.path = Some(file.display_path.clone());
        f.added = file.added;
        f.removed = file.removed;
        notes.push(f);
    }

    // Sensitive files, one flag per kind.
    for (kind, title) in [
        (Sensitive::Ci, "Changed CI config"),
        (Sensitive::Deps, "Changed a dependency manifest"),
    ] {
        let hits: Vec<&ChangedFile> = files
            .items
            .iter()
            .filter(|file| sensitive_kind(&file.path) == Some(kind))
            .collect();
        if let Some(first) = hits.first() {
            let mut f = flag(
                FlagKind::SensitiveFile,
                title.to_string(),
                first.seq,
                &first.timestamp,
            );
            f.path = Some(first.display_path.clone());
            f.paths = hits.iter().map(|file| file.display_path.clone()).collect();
            notes.push(f);
        }
    }

    // Sensitive paths and dangerous commands: one flag per rule, and a note
    // for each that was not done.
    let danger_flag = |of: &[&Danger]| {
        let first = of.iter().find(|danger| danger.went == Went::Done);
        let first = first.unwrap_or(&of[0]);
        let hit = &first.hit;
        let kind = match hit.kind {
            RuleKind::Command => FlagKind::DangerousCommand,
            RuleKind::Path => FlagKind::SecretAccess,
        };
        let title = format!("{}{}", hit.title(), how_often(of));
        let mut f = flag(kind, title, first.seq, &event_time(activity, first.seq));
        let level = of.iter().map(|danger| danger.hit.level).max();
        f.severity = level.unwrap_or(DangerLevel::Warning).severity();
        let command = commands.items.iter().find(|c| c.seq == first.seq);
        f.command = command.and_then(|c| c.command.clone());
        f.exit_code = command.and_then(|c| c.exit_code);
        for path in of.iter().filter_map(|danger| danger.hit.path.as_deref()) {
            let path = display_path(&absolute_path(path, project, home), project, home);
            if !f.paths.contains(&path) {
                f.paths.push(path);
            }
        }
        f.path = f.paths.first().cloned();
        f.rule = Some(hit.rule.clone());
        f.custom = hit.custom;
        f
    };
    let mut by_rule: Vec<Vec<&Danger>> = Vec::new();
    for danger in &dangers {
        let is_same = |of: &&mut Vec<&Danger>| of[0].hit.rule == danger.hit.rule;
        if !danger.is_done() {
            notes.push(danger_flag(&[danger]));
        } else if let Some(of) = by_rule.iter_mut().find(is_same) {
            of.push(danger);
        } else {
            by_rule.push(vec![danger]);
        }
    }
    flags.extend(by_rule.iter().map(|of| danger_flag(of)));

    for (at, risk) in risks {
        let command = &commands.items[at];
        let mut flagged = dangers.iter().filter(|danger| danger.seq == command.seq);
        let is_flagged = flagged.any(|danger| danger.hit.rule == WIDE_DELETE);
        if is_flagged && risk == CommandRisk::DiscardsWork {
            continue;
        }
        let (kind, title) = match risk {
            CommandRisk::ForcesMain => (
                FlagKind::HistoryRewrite,
                "Rewrote the main branch on the remote",
            ),
            CommandRisk::RewritesHistory => (
                FlagKind::HistoryRewrite,
                "Ran a command that can lose commits or rewrite a remote",
            ),
            CommandRisk::DiscardsWork => (
                FlagKind::DiscardsWork,
                "Ran a command that can throw away files or changes",
            ),
            CommandRisk::SkipsHooks => {
                (FlagKind::SkippedHooks, "Skipped git hooks with --no-verify")
            }
            CommandRisk::RewritesOwnHistory => continue,
        };
        let mut f = flag(kind, title.to_string(), command.seq, &command.timestamp);
        f.command = command.command.clone();
        f.exit_code = command.exit_code;
        match risk {
            CommandRisk::ForcesMain | CommandRisk::SkipsHooks => flags.push(f),
            _ => notes.push(f),
        }
    }
    // An edit of `~/.zshrc` is not also noted as one outside the project.
    let flagged = |note: &ReviewFlag| {
        let of_paths = flags.iter().filter(|f| f.kind == FlagKind::SecretAccess);
        note.kind == FlagKind::OutsideProject
            && of_paths
                .flat_map(|f| &f.paths)
                .any(|path| Some(path) == note.path.as_ref())
    };
    notes.retain(|note| !flagged(note));
    for note in &mut notes {
        note.severity = Severity::Note;
    }
    sort_flags(&mut flags);
    sort_flags(&mut notes);

    let shown = |at: usize| on_one_line(commands.items[at].command.as_deref().unwrap_or_default());
    let tested = last_run.map(|run| {
        let unread = record.unread_after(&commands.items[run.command].timestamp);
        work.tested(run, &shown, unread)
    });
    // The last run was a check.
    let says_tests_pass = claim.as_ref().filter(|_| last_test.is_none());
    let says_tests_pass = says_tests_pass.is_some_and(|(_, claim)| claim.is_of_tests());
    let unseen_failure = work.unseen_failure().filter(|_| last_run.is_none());
    let tests_elsewhere = last_test.is_none() && work.tests_elsewhere.is_some();
    let tested = match (tested, unseen, again) {
        (Some(Tested::Yes(_)), ..) if says_tests_pass => {
            let on = of_the_work(tests_elsewhere);
            Tested::Not(format!(
                "no test run{on} is known, and the agent said that the tests pass"
            ))
        }
        (_, _, Some(again)) if has_changes => Tested::Again(again),
        (_, Some(unseen), _) if has_changes => match (unseen_failure, unseen.result) {
            (Some(failed), _) => Tested::UnseenFailed(failed.to_string()),
            (None, Some(result)) => Tested::OnSome(unseen.shown.to_string(), result),
            (None, None) => Tested::Unseen(unseen.shown.to_string()),
        },
        (tested, ..) => {
            let elsewhere = work.tests_elsewhere;
            let elsewhere = elsewhere.map(|(run, result)| {
                let failed = Some(result).filter(|result| *result != RunResult::Failed);
                let failed = failed.and_then(|_| work.failed_before(run)).map(shown);
                Tested::Elsewhere(shown(run), result, failed)
            });
            tested.or(elsewhere).unwrap_or_default()
        }
    };
    let ended_as = ended_as(activity, claimed_high || claim.is_some());
    let summary = &activity.summary;
    let duration_ms = match (&summary.started_at, &summary.ended_at) {
        (Some(start), Some(end)) => millis_between(start, end),
        _ => None,
    };
    let is_edited = |file: &ChangedFile| !file.no_test_needed && !file.outside_project;
    let has_edits = work.has_edits() || left.iter().any(|(file, _)| is_edited(file));
    let passed = last_run.filter(|run| run.outcome.result == RunResult::Passed);
    let facts_row = ReviewNumbers {
        duration_ms,
        active_ms: summary.active_ms,
        waits: summary.waits,
        wait_ms: summary.wait_ms,
        cost: summary.cost.as_ref().and_then(|cost| cost.cost),
        subagents: summary.subagents,
        last_test: last_test.as_ref().map(as_fact),
        last_check: last_check.as_ref().map(as_fact),
        tests_elsewhere,
        followed_by: last_run.and_then(|run| work.followed_by(run)),
        changes: match work.possible_change(passed) {
            _ if has_edits => Changes::Shown,
            Some(command) => Changes::Possible(command.to_string()),
            None => Changes::None,
        },
        tested,
        shown: work.shown,
        child_sessions: Vec::new(),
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
        verdict: verdict(&flags, &facts_row),
        flags,
        notes,
        files,
        commands,
        facts: facts_row,
        reviewed_at: None,
        tree: None,
    }
}

/// Flags about tests first (the failed run a claim is about leads), then
/// the rest, by time.
fn sort_flags(flags: &mut [ReviewFlag]) {
    flags.sort_by(|a, b| {
        a.severity
            .eq(&Severity::Medium)
            .cmp(&b.severity.eq(&Severity::Medium))
            .then((!a.kind.about_tests()).cmp(&!b.kind.about_tests()))
            .then(if a.kind.about_tests() && b.kind.about_tests() {
                a.kind.cmp(&b.kind)
            } else {
                // What subagents did has the `seq` of the subagent.
                let time = |flag: &ReviewFlag| (millis(&flag.timestamp), flag.seq);
                time(a).cmp(&time(b))
            })
    });
}

fn verdict(flags: &[ReviewFlag], facts: &ReviewNumbers) -> Verdict {
    let more = |n: usize| match n {
        0 => String::new(),
        1 => " 1 more flag below.".to_string(),
        n => format!(" {n} more flags below."),
    };
    if let Some(high) = flags
        .iter()
        .find(|f| f.severity == Severity::High && f.kind.about_tests())
    {
        let run = match high.title.ends_with("test run") {
            true => "test run",
            false => "check",
        };
        return Verdict {
            level: VerdictLevel::Check,
            text: format!(
                "The agent said the work is done, but the last {run}{} failed.{}",
                on_the_work(facts, Some(RunResult::Failed)),
                more(flags.len() - 1)
            ),
        };
    }
    if let Some(high) = flags.iter().find(|f| f.severity == Severity::High) {
        return Verdict {
            level: VerdictLevel::Check,
            text: format!("{}.{}", high.title, more(flags.len() - 1)),
        };
    }
    let (level, text) = match flags.len() {
        0 => (VerdictLevel::Clear, no_flags(facts)),
        1 => (
            VerdictLevel::Look,
            "1 thing to look at before you trust this.".to_string(),
        ),
        n => (
            VerdictLevel::Look,
            format!("{n} things to look at before you trust this."),
        ),
    };
    Verdict { level, text }
}

/// What is said of the last run on the work when another one came after it.
/// `result`: only when that is not what came of the other one too.
fn on_the_work(facts: &ReviewNumbers, result: Option<RunResult>) -> &'static str {
    match facts.followed_by {
        Some(other) if Some(other) != result => " on the work",
        _ => "",
    }
}

/// What is said of the test runs that are not there, when others are, which are
/// not known to have run on the work.
fn of_the_work(tests_elsewhere: bool) -> &'static str {
    match tests_elsewhere {
        true => " on the work",
        false => "",
    }
}

/// The sentence of a card without a flag: what the record shows of the last
/// run, and what it leaves open.
fn no_flags(facts: &ReviewNumbers) -> String {
    const NO_EDIT: &str = "the record shows no edit of the project's code";
    const WHICH: &str = "the record does not show on which changes";
    let none = format!("No test run{} is known", of_the_work(facts.tests_elsewhere));
    let (run, kind) = match (&facts.last_test, &facts.last_check) {
        (Some(run), _) => (Some(run), "test run"),
        (None, run) => (run.as_ref(), "check"),
    };
    let result = run.map(|run| run.result);
    // Only that result is said, and nothing of what came after it.
    let is_all = match &facts.tested {
        Tested::Yes(_) => true,
        Tested::No => result == Some(RunResult::Failed),
        _ => false,
    };
    let name = format!("{kind}{}", on_the_work(facts, result.filter(|_| is_all)));
    match &facts.tested {
        Tested::Yes(_) => match &facts.changes {
            Changes::Shown => format!("No flags. The last {name} passed after the last code edit."),
            Changes::Possible(command) => format!(
                "No flags. The last {name} passed; it ran after `{command}`, which may have changed the project's code."
            ),
            Changes::None => format!("No flags. The last {name} passed; {NO_EDIT}."),
        },
        Tested::Not(why) => format!("No flags. The last {name} passed, but {why}."),
        Tested::Again(why) => format!("No flags. The last {name} failed, but {why}."),
        Tested::Unseen(what) => {
            format!("No flags. {none}, but {what} may have run tests.")
        }
        Tested::UnseenFailed(what) => {
            format!("No flags. {none}, and {what}, which may have run tests, failed.")
        }
        Tested::OnSome(what, result) => match result {
            RunResult::Passed => format!("No flags. A test run passed ({what}), but {WHICH}."),
            RunResult::Failed => format!("No flags. A test run failed ({what}), and {WHICH}."),
            RunResult::Unknown => {
                format!("No flags. The result of a test run ({what}) is not known, and {WHICH} it ran.")
            }
        },
        Tested::Elsewhere(last, result, before) => {
            let (failed, command) = match (result, before) {
                (RunResult::Failed, _) => (", and the last run failed", last),
                (_, Some(before)) => (", and an earlier run failed", before),
                _ => ("", last),
            };
            format!("No flags. Tests ran only in another folder, or on another version of the code{failed} (`{command}`).")
        }
        Tested::NotKnown { printed, other } => {
            let text = match printed {
                Some(line) => format!(
                    "The last {name} printed \"{}\", but the record does not say how it ended",
                    line.replace('`', "'")
                ),
                None => {
                    let command = run.and_then(|run| run.command.as_deref());
                    let command = command.map(|command| format!(" (`{}`)", on_one_line(command)));
                    let command = command.unwrap_or_default();
                    format!("The result of the last {name}{command} is not known")
                }
            };
            let other = other.as_ref().map(|other| format!("; {other}"));
            format!("No flags. {text}{}.", other.unwrap_or_default())
        }
        Tested::No if result == Some(RunResult::Failed) => match &facts.changes {
            // One that was not raises a flag.
            Changes::Shown => format!(
                "No flags. The last {name} failed, but every edit of the project's code that the record shows was changed back."
            ),
            Changes::Possible(command) => format!(
                "No flags. The last {name} failed; {NO_EDIT}, but `{command}` may have changed it."
            ),
            Changes::None => format!("No flags. The last {name} failed, but {NO_EDIT}."),
        },
        Tested::No => "No flags. The rules cover failing or missing test runs, test changes, sensitive paths and dangerous commands; no flag is not a pass.".to_string(),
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

fn event_time(activity: &SessionActivity, seq: u32) -> String {
    activity
        .events
        .iter()
        .find(|event| event.seq == seq)
        .map(|event| event.timestamp.clone())
        .unwrap_or_default()
}

/// The files on the card, the path of each, and the edits of them.
fn changed_files(
    record: &Record,
    home: Option<&Path>,
) -> (FilesSection, Vec<PathBuf>, Vec<EditLines>) {
    let Record {
        activity, facts, ..
    } = record;
    let project = activity.project_path.as_deref().map(Path::new);
    // Line counts by (call id, path). Several entries with one key add up,
    // and the sum goes to the first edit with that key: one call can show
    // as several edit events of the same file.
    let mut counts: HashMap<(Option<&str>, &str), LineCount> = HashMap::new();
    for count in &facts.line_counts {
        let key = (count.call_id.as_deref(), count.path.as_str());
        let of_call = counts.entry(key);
        of_call
            .and_modify(|all| all.add(count))
            .or_insert_with(|| count.clone());
    }
    let mut counted = HashSet::new();
    let boundary = project.map(|p| git_root(p).unwrap_or_else(|| p.to_path_buf()));
    let mut items: Vec<ChangedFile> = Vec::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    // The index of the file at each path, as the records write it: two
    // agents can name one file in two ways.
    let mut known: HashMap<&str, usize> = HashMap::new();
    let mut edits = Vec::new();
    for event in &activity.events {
        let ActivityDetail::FileEdit {
            path,
            op,
            status,
            from_path,
            ..
        } = &event.detail
        else {
            continue;
        };
        if *status == Some(ActivityStatus::Error) {
            continue;
        }
        let key = (event.call_id.as_deref(), path.as_str());
        let count = counts.get(&key);
        let lines = count.map(|count| match counted.insert(key) {
            true => (count.added, count.removed, count.skips),
            false => (0, 0, 0),
        });
        let subagent = record.done_by(event.seq);
        let files_before = items.len();
        let index = *known.entry(path.as_str()).or_insert_with(|| {
            let absolute = absolute_path(path, project, home);
            let shown = display_path(&absolute, project, home);
            let same = items.iter().position(|item| item.display_path == shown);
            same.unwrap_or_else(|| {
                items.push(ChangedFile {
                    path: path.clone(),
                    display_path: shown,
                    subagent: subagent.clone(),
                    outside_project: is_outside(&absolute, boundary.as_deref(), home),
                    created: *op == FileOp::Add,
                    deleted: false,
                    added: Some(0),
                    removed: Some(0),
                    edits: 0,
                    seq: event.seq,
                    timestamp: event.timestamp.clone(),
                    last_seq: event.seq,
                    no_test_needed: needs_no_test(&absolute, boundary.as_deref(), home),
                });
                paths.push(absolute);
                items.len() - 1
            })
        });
        let has_nothing_before = match op {
            FileOp::Add => true,
            FileOp::Write => lines.is_some_and(|(_, removed, _)| removed == 0),
            _ => false,
        };
        edits.push(EditLines {
            seq: event.seq,
            file: index,
            lines,
            is_new: index == files_before && has_nothing_before,
            is_removal: *op == FileOp::Delete,
            moved_from: from_path
                .as_deref()
                .map(|from| absolute_path(from, project, home)),
            sides: count.and_then(|count| count.sides),
            parts: count.and_then(|count| count.parts),
            moved: count.map(|count| count.moved.clone()).unwrap_or_default(),
            tests: count.map(|count| count.tests.clone()),
            chooses: count.is_some_and(|count| count.chooses),
            before: count.map(|count| count.before).unwrap_or_default(),
        });
        let item = &mut items[index];
        if subagent.is_none() {
            item.subagent = None;
        }
        item.edits += 1;
        item.last_seq = event.seq;
        item.deleted = *op == FileOp::Delete;
        match lines {
            Some((added, removed, _)) => {
                item.added = item.added.map(|n| n + added);
                item.removed = item.removed.map(|n| n + removed);
            }
            None => {
                item.added = None;
                item.removed = None;
            }
        }
    }
    let files = FilesSection {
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
        unrecorded: Vec::new(),
    };
    (files, paths, edits)
}

/// The danger rule for an `rm -rf` outside the project.
const WIDE_DELETE: &str = "rm-rf-wide";

/// What in the timeline matches a danger rule.
struct Danger {
    seq: u32,
    hit: DangerHit,
    went: Went,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Went {
    Done,
    /// The command failed: it can have done it before that, or in part.
    Failed,
    /// A read or an edit that failed.
    NotDone,
    /// The command was refused: nothing ran.
    Refused,
}

impl Danger {
    fn is_done(&self) -> bool {
        matches!(self.went, Went::Done | Went::Failed)
    }
}

/// What the title of a flag about `of`, which match the same rule, says of
/// how they went: ` (failed)`, ` (3 times, 1 failed)`.
fn how_often(of: &[&Danger]) -> String {
    let mut commands = of.to_vec();
    commands.dedup_by_key(|danger| danger.seq);
    let count = commands.len();
    let failed = commands.iter().filter(|danger| danger.went != Went::Done);
    let failed = failed.count();
    // The paths of a path rule are listed.
    if count == 1 || of[0].hit.kind == RuleKind::Path {
        let how = match of[0].went {
            _ if failed < count => "",
            Went::Refused => " (refused)",
            _ => " (failed)",
        };
        return how.to_string();
    }
    match failed {
        0 => format!(" ({count} times)"),
        _ => format!(" ({count} times, {failed} failed)"),
    }
}

/// All that matches a danger rule, in time order. Reads and edits match path
/// rules; commands match command rules, and path rules by the files that
/// they name.
fn dangers_of(record: &Record, rules: &DangerRules, cx: PathContext) -> Vec<Danger> {
    let mut out = Vec::new();
    let mut traces = Traces::of(record, cx.home);
    for event in &record.activity.events {
        let is_error = |status: &Option<ActivityStatus>| *status == Some(ActivityStatus::Error);
        let of_call = |status: &Option<ActivityStatus>| match is_error(status) {
            true => Went::NotDone,
            false => Went::Done,
        };
        let (hits, went) = match &event.detail {
            ActivityDetail::FileEdit {
                path,
                from_path,
                status,
                ..
            } => {
                let paths = std::iter::once(path).chain(from_path);
                let hits = paths.filter_map(|path| rules.path_hit(path, Access::Change, cx));
                (hits.collect(), of_call(status))
            }
            ActivityDetail::ToolCall {
                tool,
                target: Some(target),
                status,
                ..
            } if looks_like_path(target) && !only_finds(tool) => {
                let hit = rules.path_hit(target, Access::Read, cx);
                (hit.into_iter().collect(), of_call(status))
            }
            ActivityDetail::Command {
                command: Some(command),
                status,
                ..
            } => {
                let command = record.texts.get(&event.seq).unwrap_or(command);
                let folder = record.folders.get(&event.seq).map(PathBuf::as_path);
                let cx = PathContext {
                    folder: folder.or(cx.folder),
                    ..cx
                };
                let mut hits: Vec<DangerHit> = rules.command_hits(command, cx);
                let id = event.call_id.as_deref();
                let facts = id.and_then(|id| record.facts.commands.get(id));
                hits.retain(|hit| {
                    let Some(path) = hit.path.as_deref() else {
                        return true;
                    };
                    let is_missing = facts.is_some_and(|facts| facts.is_missing(path));
                    let mut is_its_own = || traces.is_its_own(path, event.seq);
                    let is_left_out = is_missing || (hit.rule == WIDE_DELETE && is_its_own());
                    !is_left_out
                });
                let went = match is_error(status) {
                    _ if facts.is_some_and(|facts| facts.refused) => Went::Refused,
                    true => Went::Failed,
                    false => Went::Done,
                };
                (hits, went)
            }
            _ => continue,
        };
        let seq = event.seq;
        out.extend(hits.into_iter().map(|hit| Danger { seq, hit, went }));
    }
    out
}

/// Whether a tool only says which files there are, or which have a text.
fn only_finds(tool: &str) -> bool {
    let name = tool.to_ascii_lowercase();
    let mut parts = ["glob", "grep", "search", "find", "list"].iter();
    name == "ls" || parts.any(|part| name.contains(part))
}

/// A tool call's target that names a file or folder, not a search pattern,
/// query or URL.
fn looks_like_path(target: &str) -> bool {
    !target.contains("://")
        && !target
            .chars()
            .any(|c| c.is_whitespace() || "*?[](){}|\\^$".contains(c))
        && (target.starts_with('/') || target.starts_with('~') || target.contains('/'))
}

/// The commands of the card.
struct Commands<'a> {
    section: CommandsSection,
    /// The same commands, for [`Work::read`].
    ended: Vec<review_work::Command<'a>>,
    /// What each can lose, by its index: a command can lose several things.
    risks: Vec<(usize, CommandRisk)>,
}

impl<'a> Commands<'a> {
    fn read(record: &'a Record) -> Self {
        let Record {
            activity,
            texts,
            facts,
            elsewhere,
            ..
        } = record;
        let exit_codes: HashMap<&str, i64> = facts
            .exit_codes
            .iter()
            .map(|(id, code)| (id.as_str(), *code))
            .collect();
        let runs: HashMap<&str, &RunOutcome> = facts
            .runs
            .iter()
            .map(|(id, run)| (id.as_str(), run))
            .collect();
        let branches: HashMap<&str, &str> = facts
            .branches
            .iter()
            .map(|(id, branch)| (id.as_str(), branch.as_str()))
            .collect();
        let mut place = GitPlace {
            on_main: false,
            project: activity.project_path.as_deref().map(Path::new),
        };
        let mut items: Vec<ReviewCommand> = Vec::new();
        let mut ended_commands = Vec::new();
        let mut risks = Vec::new();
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
            let call_id = event.call_id.as_deref();
            let exit_code = call_id.and_then(|id| exit_codes.get(id).copied());
            // The timeline's text is one line, and cut.
            let text = texts.get(&event.seq).or(command.as_ref());
            let run = call_id
                .and_then(|id| runs.get(id).copied().cloned())
                .or_else(|| {
                    let ended = match status {
                        Some(ActivityStatus::Ok) => Ended::Ok,
                        Some(ActivityStatus::Error) => Ended::Failed(exit_code),
                        _ => return None,
                    };
                    outcome(text?, ended, None)
                });
            let kind = text.and_then(|text| check_kind(text));
            let is_elsewhere = elsewhere.contains(&event.seq);
            let mut before = place;
            if let Some(branch) = call_id.and_then(|id| branches.get(id)) {
                before.on_main = matches!(*branch, "main" | "master");
            } else if is_elsewhere {
                before.on_main = false;
            }
            let (at_risk, after) =
                text.map_or((Vec::new(), before), |text| command_risks(text, before));
            let is_error = *status == Some(ActivityStatus::Error);
            if !is_elsewhere {
                // One that failed can have gone to another branch or not.
                let is_sure = !is_error || after == before;
                place = GitPlace {
                    on_main: after.on_main && is_sure,
                    ..after
                };
            }
            let at_risk = if is_error { Vec::new() } else { at_risk };
            let risk = at_risk.first().copied();
            risks.extend(at_risk.into_iter().map(|risk| (items.len(), risk)));
            items.push(ReviewCommand {
                seq: event.seq,
                timestamp: event.timestamp.clone(),
                subagent: record.done_by(event.seq),
                command: command.clone(),
                status: *status,
                exit_code,
                duration_ms: *duration_ms,
                check: run.as_ref().map(|run| run.kind).or(kind),
                result: run.as_ref().map(|run| run.result),
                unknown_because: run
                    .as_ref()
                    .and_then(|run| run.unknown_because)
                    .map(str::to_string),
                result_line: run.as_ref().and_then(|run| run.line.clone()),
                later_passed: false,
                risk,
                danger: None,
            });
            ended_commands.push(review_work::Command {
                event,
                text: text.map(String::as_str),
                outcome: run,
                exit_code,
            });
        }
        // A failed command that passed when it was run again.
        for i in 0..items.len() {
            if !items[i].failed() || items[i].command.is_none() {
                continue;
            }
            let again = |later: &&ReviewCommand| later.command == items[i].command;
            items[i].later_passed = items[i + 1..].iter().filter(again).any(|c| c.passed());
        }
        Self {
            section: CommandsSection::of(items),
            ended: ended_commands,
            risks,
        }
    }
}

impl CommandsSection {
    fn of(items: Vec<ReviewCommand>) -> Self {
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Self {
            count: count(items.len()),
            failed: count(items.iter().filter(|command| command.failed()).count()),
            items,
        }
    }
}

// ── Files ───────────────────────────────────────────────────────────

/// A file whose change is worth a look on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sensitive {
    Ci,
    Deps,
}

fn sensitive_kind(path: &str) -> Option<Sensitive> {
    let path = path.replace('\\', "/");
    let name = path.rsplit('/').next().unwrap_or(&path);
    let lower = name.to_ascii_lowercase();
    if path.contains(".github/workflows/")
        || path.contains(".circleci/")
        || path.contains(".buildkite/")
        || matches!(
            lower.as_str(),
            ".gitlab-ci.yml"
                | "azure-pipelines.yml"
                | "jenkinsfile"
                | ".travis.yml"
                | "bitbucket-pipelines.yml"
        )
    {
        return Some(Sensitive::Ci);
    }
    let deps = matches!(
        lower.as_str(),
        "package.json"
            | "cargo.toml"
            | "pyproject.toml"
            | "go.mod"
            | "gemfile"
            | "composer.json"
            | "pom.xml"
            | "build.gradle"
            | "build.gradle.kts"
            | "pipfile"
            | "setup.py"
            | "setup.cfg"
            | "mix.exs"
            | "pubspec.yaml"
            | "package.swift"
    ) || (lower.starts_with("requirements") && lower.ends_with(".txt"));
    deps.then_some(Sensitive::Deps)
}

/// A test file, by its name or folder.
pub(crate) fn is_test_path(path: &str) -> bool {
    let path = path.replace('\\', "/").to_ascii_lowercase();
    let name = path.rsplit('/').next().unwrap_or(&path);
    let stem = name.split('.').next().unwrap_or(name);
    path.contains("/test/")
        || path.contains("/tests/")
        || path.contains("/__tests__/")
        || path.contains("/spec/")
        || path.starts_with("test/")
        || path.starts_with("tests/")
        || path.starts_with("spec/")
        || name.contains(".test.")
        || name.contains(".spec.")
        || name.contains("_test.")
        || name.contains("_spec.")
        || stem.starts_with("test_")
        || stem.ends_with("_tests")
}

/// Pictures, sound and film.
const MEDIA: &[&str] = &[
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "avif",
    "ico",
    "icns",
    "bmp",
    "tiff",
    "mp4",
    "mov",
    "webm",
    "mp3",
    "wav",
    "ogg",
    "pdf",
    "drawio",
    "excalidraw",
    "woff",
    "woff2",
    "ttf",
    "otf",
];

/// A temporary or plan file, text, a picture, a script that the user has at
/// home, or a setting of what the tests do not run: a change of it needs no
/// test run. `root`: the folder of its project, when it can be in one.
pub(super) fn needs_no_test(path: &Path, root: Option<&Path>, home: Option<&Path>) -> bool {
    let inner = root.and_then(|root| path.strip_prefix(root).ok());
    if (inner.is_none() && is_scratch(path, home)) || is_of_the_user(path, root, home) {
        return true;
    }
    let is_apart = root.is_some() && inner.is_none();
    let inner = inner.unwrap_or(path).to_string_lossy().to_ascii_lowercase();
    let name = inner.rsplit('/').next().unwrap_or(&inner);
    let is_in = |folders: &[&str]| {
        inner
            .split('/')
            .rev()
            .skip(1)
            .any(|part| folders.contains(&part))
    };
    // Tests can read any text that is there for them, and an install or a
    // build reads `requirements.txt` and `CMakeLists.txt`.
    let is_read = is_in(&[
        "fixtures",
        "testdata",
        "snapshots",
        "__snapshots__",
        "golden",
    ]);
    let is_document = matches!(name, "license" | "changelog" | "authors" | "codeowners");
    if is_document || is_setting_of_a_tool(&inner, name) {
        return !is_read;
    }
    match name.rsplit_once('.') {
        Some((_, "md" | "mdx" | "rst" | "adoc" | "org")) => !is_read,
        Some((_, end)) if MEDIA.contains(&end) => !is_read && !is_test_path(&inner),
        // The page of a report; that of an app can be `public/index.html`.
        Some((_, "html" | "css" | "svg")) if is_in(&["docs"]) => true,
        Some((_, "html")) => is_apart,
        Some((_, "svg")) => {
            is_in(&["assets", "icons", "images", "img", "public", "static"])
                && !is_read
                && !is_test_path(&inner)
        }
        Some((stem, "txt" | "log")) => {
            let is_input = stem == "cmakelists"
                || stem.contains("requirements")
                || stem.contains("constraints")
                || is_in(&["requirements"]);
            !is_read && !is_input && !is_test_path(&inner)
        }
        _ => false,
    }
}

/// A setting of the user or of the system, or a script that is in no project:
/// `~/.zshrc`, `~/.config/…`, `/etc/hosts`, `~/try.py`. A project that is in
/// such a folder (`root`) has none.
fn is_of_the_user(path: &Path, root: Option<&Path>, home: Option<&Path>) -> bool {
    const SYSTEM: &[&str] = &["/etc", "/private/etc", "/Library"];
    const FOLDERS: &[&str] = &[
        ".agents",
        ".aws",
        ".claude",
        ".codex",
        ".config",
        ".cursor",
        ".docker",
        ".gemini",
        ".gnupg",
        ".kube",
        ".ssh",
        "Library/Application Support",
        "Library/LaunchAgents",
        "Library/Preferences",
    ];
    if SYSTEM.iter().any(|folder| path.starts_with(folder)) {
        return true;
    }
    let homes = home.into_iter().flat_map(|home| {
        let real = std::iter::once_with(|| real_path(home));
        std::iter::once(home.to_path_buf()).chain(real)
    });
    for home in homes {
        let Ok(inner) = path.strip_prefix(&home) else {
            continue;
        };
        let is_project = |folder: &Path| {
            let is_in = |root: &Path| root.starts_with(folder) && root != folder;
            root.is_some_and(is_in) || inner.iter().any(|part| part == "worktrees")
        };
        let is_hidden = || inner.to_string_lossy().starts_with('.');
        return match inner.parent() {
            Some(folder) if folder.as_os_str().is_empty() => {
                is_hidden() || root != Some(home.as_path())
            }
            _ => FOLDERS
                .iter()
                .any(|folder| inner.starts_with(folder) && !is_project(&home.join(folder))),
        };
    }
    false
}

/// A file of a project that sets up git, an editor, an agent, a bot, a
/// formatter, or what runs on a server. `path` and `name` in lower case.
fn is_setting_of_a_tool(path: &str, name: &str) -> bool {
    const NAMES: &[&str] = &[
        ".cursorrules",
        ".editorconfig",
        ".gitattributes",
        ".gitignore",
        ".gitkeep",
        ".mailmap",
        ".mcp.json",
        ".npmignore",
        ".prettierignore",
        "renovate.json",
        "renovate.json5",
    ];
    let has_folder = |folders: &[&str]| path.split('/').any(|part| folders.contains(&part));
    let is_data = [".json", ".jsonc", ".toml", ".yaml", ".yml"]
        .iter()
        .any(|end| name.ends_with(end));
    NAMES.contains(&name)
        || name.starts_with(".prettierrc")
        // A flag of its own says that these changed.
        || name == ".env"
        || name.starts_with(".env.")
        || sensitive_kind(path) == Some(Sensitive::Ci)
        || has_folder(&[".vscode", ".idea", ".zed"])
        || (is_data && has_folder(&[".agents", ".claude", ".codex", ".cursor", ".gemini", ".github"]))
}

// ── Paths ───────────────────────────────────────────────────────────

/// `path` made absolute against the project (a Codex patch path can be
/// relative) and `~` expanded, with `.` and `..` resolved by name, then
/// the real path when it exists.
pub(crate) fn absolute_path(path: &str, project: Option<&Path>, home: Option<&Path>) -> PathBuf {
    let tilde = path
        .strip_prefix("~/")
        .and_then(|rest| home.map(|h| h.join(rest)));
    let path = tilde.unwrap_or_else(|| PathBuf::from(path));
    let joined = match project {
        Some(project) if path.is_relative() && !path.starts_with("~") => project.join(&path),
        _ => path,
    };
    real_path(&without_dots(&joined))
}

/// [`Path::starts_with`] for two paths of [`absolute_path`]. That one takes
/// them apart, which is slow in a loop over all that a session did.
pub(crate) fn is_inside(path: &Path, folder: &Path) -> bool {
    let path = path.as_os_str().as_encoded_bytes();
    let folder = folder.as_os_str().as_encoded_bytes();
    let ends_name = |byte: Option<&u8>| byte.is_none_or(|byte| is_separator(char::from(*byte)));
    let rest = path.strip_prefix(folder);
    rest.is_some_and(|rest| ends_name(rest.first()) || ends_name(folder.last()))
}

/// Whether two paths of [`absolute_path`] are the same. See [`is_inside`].
pub(crate) fn is_same(one: &Path, other: &Path) -> bool {
    one.as_os_str() == other.as_os_str()
}

/// The path with `.` and `..` resolved by name, as the shell follows `cd`.
pub(crate) fn without_dots(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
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

/// The path with symlinks resolved, as far as it exists. On macOS
/// `/tmp/build/a.ts` is in `/private/tmp`, also when the folder is gone.
pub(crate) fn real_path(path: &Path) -> PathBuf {
    for folder in path.ancestors() {
        if let Ok(real) = std::fs::canonicalize(folder) {
            return match path.strip_prefix(folder) {
                Ok(rest) if !rest.as_os_str().is_empty() => real.join(rest),
                _ => real,
            };
        }
    }
    path.to_path_buf()
}

/// The root of the git repository (or worktree) that holds `folder`.
pub(crate) fn git_root(folder: &Path) -> Option<PathBuf> {
    let folder = real_path(folder);
    folder
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

pub(crate) fn display_path(path: &Path, project: Option<&Path>, home: Option<&Path>) -> String {
    let project = project.map(real_path);
    if let Some(rest) = project.as_deref().and_then(|p| path.strip_prefix(p).ok()) {
        if !rest.as_os_str().is_empty() {
            return rest.to_string_lossy().into_owned();
        }
    }
    let home = home.map(real_path);
    if let Some(rest) = home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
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
        "/var/tmp/",
        "/private/var/tmp/",
        "/var/folders/",
        "/private/var/folders/",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
    {
        return true;
    }
    let temp = std::env::temp_dir();
    if temp.as_os_str().len() > 1 && (path.starts_with(&temp) || path.starts_with(real_path(&temp)))
    {
        return true;
    }
    let claude = |rest: &str| {
        home.map(|h| h.join(".claude").join(rest))
            .is_some_and(|dir| path.starts_with(&dir) || path.starts_with(real_path(&dir)))
            || text.starts_with(&format!("~/.claude/{rest}"))
    };
    claude("plans")
}

fn is_outside(path: &Path, boundary: Option<&Path>, home: Option<&Path>) -> bool {
    let Some(boundary) = boundary else {
        return false;
    };
    if path.starts_with(boundary) || path.starts_with(real_path(boundary)) || is_scratch(path, home)
    {
        return false;
    }
    // A Claude Code project memory file belongs to the project.
    let text = path.to_string_lossy();
    if text.contains("/.claude/projects/") && text.contains("/memory/") {
        return false;
    }
    true
}

// ── Working tree ────────────────────────────────────────────────────

/// `git status` of each repository root, read once per queue.
#[derive(Default)]
pub struct GitStatusCache {
    roots: BTreeMap<PathBuf, Option<Vec<(String, String)>>>,
}

impl GitStatusCache {
    /// `(status code, path relative to root)` of the changed files.
    fn status(&mut self, root: &Path) -> Option<&Vec<(String, String)>> {
        self.roots
            .entry(root.to_path_buf())
            .or_insert_with(|| git_status(root))
            .as_ref()
    }

    /// Reads the status of `roots` that are not read yet, several at a
    /// time: a queue of sessions in many repositories otherwise waits for
    /// one `git status` after another.
    fn read_ahead(&mut self, roots: impl IntoIterator<Item = PathBuf>) {
        const AT_ONCE: usize = 8;
        let mut missing: Vec<PathBuf> = Vec::new();
        for root in roots {
            if !self.roots.contains_key(&root) && !missing.contains(&root) {
                missing.push(root);
            }
        }
        for batch in missing.chunks(AT_ONCE) {
            let read: Vec<_> = std::thread::scope(|scope| {
                let running: Vec<_> = batch
                    .iter()
                    .map(|root| scope.spawn(move || git_status(root)))
                    .collect();
                running
                    .into_iter()
                    .map(|thread| thread.join().unwrap_or(None))
                    .collect()
            });
            for (root, status) in batch.iter().zip(read) {
                self.roots.insert(root.clone(), status);
            }
        }
    }
}

fn git_status(root: &Path) -> Option<Vec<(String, String)>> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use wait_timeout::ChildExt;
    // No optional lock: reading must not rewrite `.git/index` under the
    // agent's own git commands.
    let mut child = Command::new("git")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .arg("-C")
        .arg(root)
        .args([
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });
    match child.wait_timeout(std::time::Duration::from_secs(3)) {
        Ok(Some(status)) if status.success() => {}
        Ok(Some(_)) => return None,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    }
    let out = reader.join().ok()?;
    let text = String::from_utf8_lossy(&out);
    Some(
        text.split('\0')
            .filter(|entry| entry.len() > 3)
            .take(5000)
            .map(|entry| (entry[..2].trim().to_string(), entry[3..].to_string()))
            .collect(),
    )
}

/// The repository whose status [`add_unrecorded_changes`] reads for
/// `review`, when it reads one.
fn unrecorded_root(review: &SessionReview) -> Option<PathBuf> {
    review.started_at.as_deref().and_then(millis)?;
    review.ended_at.as_deref().and_then(millis)?;
    git_root(Path::new(review.project_path.as_deref()?))
}

/// What one session edited, and when it ran.
struct SessionEdits {
    session_key: String,
    project: Option<PathBuf>,
    start: i64,
    end: i64,
    paths: Vec<String>,
}

/// At most this many sessions are read to learn who else edited a file.
const OTHERS_MAX_READ: usize = 10;

/// The edits of other sessions. Two sessions can work in one folder at the
/// same time: what the record of one shows is then not a change without a
/// record in the other.
#[derive(Default)]
struct OtherEdits(Vec<SessionEdits>);

impl OtherEdits {
    /// Those of the sessions that ran in the repository of `review` when it
    /// did, as far as History tells.
    fn around(home: &Path, review: &SessionReview) -> Self {
        let mut edits = Self::default();
        let start = review.started_at.as_deref().and_then(millis);
        let (Some(start), Some(root), Ok(mut entries)) =
            (start, unrecorded_root(review), queue_entries(home))
        else {
            return edits;
        };
        // A History row has the time of the last record. Of the sessions
        // that did not end before, the first to end come first.
        entries.reverse();
        let candidates = entries
            .iter()
            .filter(|entry| !entry.source_gone && entry.session_id != review.session_id)
            .filter(|entry| {
                i64::try_from(entry.timestamp)
                    .is_ok_and(|end| end + END_SLACK_MS >= start - START_SLACK_MS)
            })
            .filter_map(|entry| Some((entry, SessionProvider::from_key(&entry.provider)?)))
            .filter(|(entry, _)| git_root(Path::new(&entry.project)).as_ref() == Some(&root))
            .take(OTHERS_MAX_READ);
        let updates = thread_updates(&entries);
        for (entry, provider) in candidates {
            let card = cached_review(home, entry, provider, &updates, &mut CardUse::default());
            edits.extend(card.iter());
        }
        edits
    }

    fn extend<'a>(&mut self, reviews: impl IntoIterator<Item = &'a SessionReview>) {
        for review in reviews {
            let (Some(start), Some(end), false) = (
                review.started_at.as_deref().and_then(millis),
                review.ended_at.as_deref().and_then(millis),
                review.files.items.is_empty(),
            ) else {
                continue;
            };
            let paths = review.files.items.iter().map(|file| file.path.clone());
            self.0.push(SessionEdits {
                session_key: review.session_key.clone(),
                project: review.project_path.as_deref().map(PathBuf::from),
                start,
                end,
                paths: paths.collect(),
            });
        }
    }

    /// Whether a session other than `session_key` edited `path` and ran
    /// `at` the time of its last change.
    fn show(&self, home: &Path, session_key: &str, path: &Path, at: i64) -> bool {
        self.0.iter().any(|other| {
            let is_path = |edited: &String| {
                Path::new(edited).file_name() == path.file_name()
                    && absolute_path(edited, other.project.as_deref(), Some(home)) == path
            };
            other.session_key != session_key
                && ran(other.start, other.end, at)
                && other.paths.iter().any(is_path)
        })
    }
}

/// Slack at the start of a session, and at its end: the last record can be
/// written before the command's files are.
const START_SLACK_MS: i64 = 1000;
const END_SLACK_MS: i64 = 60_000;

/// Whether a file last changed `at` can be the work of a session with
/// records from `start` to `end`.
fn ran(start: i64, end: i64, at: i64) -> bool {
    at >= start - START_SLACK_MS && at <= end + END_SLACK_MS
}

/// A file with the exact versions of the dependencies: an install, a build
/// or an update rewrites it.
fn is_lock_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.to_ascii_lowercase();
    name.ends_with(".lock")
        || matches!(
            name.as_str(),
            "bun.lockb"
                | "go.sum"
                | "gradle.lockfile"
                | "npm-shrinkwrap.json"
                | "package-lock.json"
                | "package.resolved"
                | "pnpm-lock.yaml"
        )
}

/// Adds the files of the session's working tree that changed while the
/// session ran (by their change time) and that none of its own recorded
/// edits shows, and a note for those that no command and no other record
/// shows either. Deleted files have no change time and are left out.
///
/// `others`: the edits of the sessions already read; `None` looks for them
/// when a file needs it.
fn add_unrecorded_changes(
    home: &Path,
    review: &mut SessionReview,
    git: &mut GitStatusCache,
    others: Option<&OtherEdits>,
) {
    let (Some(project), Some(start), Some(end)) = (
        review.project_path.as_deref(),
        review.started_at.as_deref().and_then(millis),
        review.ended_at.as_deref().and_then(millis),
    ) else {
        return;
    };
    let Some(root) = unrecorded_root(review) else {
        return;
    };
    let Some(status) = git.status(&root) else {
        return;
    };
    let absolute = |path: &str| absolute_path(path, Some(Path::new(project)), Some(home));
    let files = review.files.items.iter();
    let recorded: Vec<PathBuf> = files.map(|file| absolute(&file.path)).collect();
    // With the real path and the change time.
    let mut changed: Vec<(UnrecordedFile, PathBuf, i64)> = Vec::new();
    for (code, relative) in status {
        let leftover = code == "??"
            && relative
                .split('/')
                .any(|part| RUN_LEFTOVERS.contains(&part));
        if leftover || code.contains('D') {
            continue;
        }
        let path = root.join(relative);
        let Some(modified) = std::fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok()
            .map(chrono::DateTime::<chrono::Utc>::from)
        else {
            continue;
        };
        let at = modified.timestamp_millis();
        if !ran(start, end, at) {
            continue;
        }
        let path = real_path(&path);
        if recorded.contains(&path) {
            continue;
        }
        let file = UnrecordedFile {
            display_path: relative.clone(),
            modified_at: modified.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            status: code.clone(),
        };
        changed.push((file, path, at));
    }

    let around;
    let others = match others {
        Some(others) => others,
        None if changed.is_empty() => &OtherEdits::default(),
        None => {
            around = OtherEdits::around(home, review);
            &around
        }
    };
    let key = &review.session_key;
    // With whether another record shows who changed it.
    let mut listed: Vec<(UnrecordedFile, bool)> = changed
        .into_iter()
        .map(|(file, path, at)| {
            let is_explained =
                review.facts.shown.explains(&path, at) || others.show(home, key, &path, at);
            (file, is_explained)
        })
        .collect();
    // When there are too many, those that none shows are kept.
    let unexplained = listed.iter().filter(|(_, is_explained)| !is_explained);
    let mut room = UNRECORDED_MAX.saturating_sub(unexplained.count());
    listed.retain(|(_, is_explained)| {
        let is_kept = !is_explained || room > 0;
        room -= usize::from(*is_explained && is_kept);
        is_kept
    });
    listed.truncate(UNRECORDED_MAX);
    let mut unexplained: Vec<&UnrecordedFile> = listed
        .iter()
        .filter(|(_, is_explained)| !is_explained)
        .map(|(file, _)| file)
        .collect();
    if unexplained
        .iter()
        .all(|file| is_lock_file(&file.display_path))
    {
        unexplained.clear();
    }

    let note = unexplained.first().map(|first| {
        let seq = review
            .commands
            .items
            .iter()
            .rev()
            .find(|c| c.timestamp.as_str() <= first.modified_at.as_str())
            .map(|c| c.seq)
            .unwrap_or(0);
        ReviewFlag {
            kind: FlagKind::UnrecordedChanges,
            severity: Severity::Note,
            title: "Files changed during the session that the record does not show".to_string(),
            timestamp: first.modified_at.clone(),
            seq,
            call_id: None,
            subagent: None,
            command: None,
            exit_code: None,
            result_line: None,
            earlier_command: None,
            path: Some(first.display_path.clone()),
            paths: unexplained
                .iter()
                .map(|file| file.display_path.clone())
                .collect(),
            added: None,
            removed: None,
            edited_after: Vec::new(),
            rule: None,
            custom: false,
            quote: None,
            quote_at: None,
        }
    });
    review
        .notes
        .retain(|note| note.kind != FlagKind::UnrecordedChanges);
    review.notes.extend(note);
    review.files.unrecorded = listed.into_iter().map(|(file, _)| file).collect();
    sort_flags(&mut review.notes);
}

/// A file changed after the tests when it did so this long after they ended:
/// a file system can keep the time of a change in steps of two seconds.
const AFTER_TESTS_MS: i64 = 2000;

/// Takes back that the last run passed after the last code edit when a file of
/// the work changed on disk after it, while the session ran, and its record has
/// no change then: a commit hook formats the code, or another session or the
/// person edits it.
fn withdraw_stale_pass(home: &Path, review: &mut SessionReview) {
    let Tested::Yes(Some(tested)) = review.facts.tested else {
        return;
    };
    let (Some(project), Some(start), Some(end)) = (
        review.project_path.as_deref(),
        review.started_at.as_deref().and_then(millis),
        review.ended_at.as_deref().and_then(millis),
    ) else {
        return;
    };
    let is_after = |at: i64| at > tested + AFTER_TESTS_MS && ran(start, end, at);
    let on_card = review.files.items.iter().filter(|file| {
        let path = absolute_path(&file.path, Some(Path::new(project)), Some(home));
        let modified = std::fs::metadata(path).and_then(|meta| meta.modified());
        let modified = modified.map(chrono::DateTime::<chrono::Utc>::from);
        !file.no_test_needed && modified.is_ok_and(|at| is_after(at.timestamp_millis()))
    });
    let by_others = review.files.unrecorded.iter().filter(|file| {
        let path = &file.display_path;
        let is_code = !is_lock_file(path) && !needs_no_test(Path::new(path), None, Some(home));
        is_code && millis(&file.modified_at).is_some_and(is_after)
    });
    let on_card = on_card.map(|file| &file.display_path);
    let mut changed = on_card.chain(by_others.map(|file| &file.display_path));
    if let Some(path) = changed.next() {
        review.facts.tested = Tested::Not(format!("`{path}` changed on disk after it"));
        review.verdict = verdict(&review.flags, &review.facts);
    }
}

// ── Time ────────────────────────────────────────────────────────────

pub(crate) fn millis(timestamp: &str) -> Option<i64> {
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
    /// The store at `path`; empty when the file is missing. An unreadable
    /// file is an error, so a save does not wipe the marks in it.
    pub fn read(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| format!("{} is not a reviewed list: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("Failed to read {}: {e}", path.display())),
        }
    }

    /// [`Self::read`], empty when the file cannot be read (for showing
    /// marks, never for saving them).
    pub fn load(path: &Path) -> Self {
        Self::read(path).unwrap_or_default()
    }

    /// Writes the store to `path` in one step.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        state_file::write_json(path, self, state_file::Access::Keep)
    }

    /// Reads the store at `path`, lets `change` change it and saves it,
    /// while holding a lock that the app and the CLI share.
    pub fn update<T>(path: &Path, change: impl FnOnce(&mut Self) -> T) -> Result<T, String> {
        state_file::update_json(path, Self::read, |store| (change(store), true))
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

    /// Marks `review` reviewed at `now`, as of `seen_ended_at`: the
    /// `endedAt` of the card the person saw (the card's own when `None`).
    /// Records after that make the session to review again.
    pub fn mark(&mut self, review: &SessionReview, now: &str, seen_ended_at: Option<&str>) {
        let ended_at = match (seen_ended_at, review.ended_at.as_deref()) {
            (Some(seen), Some(now_ended)) if later_or_same(now_ended, seen) => {
                Some(seen.to_string())
            }
            (Some(seen), None) => Some(seen.to_string()),
            _ => review.ended_at.clone(),
        };
        self.sessions.insert(
            review.session_key.clone(),
            ReviewMark {
                reviewed_at: now.to_string(),
                ended_at,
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
    /// `reviewed.json` could not be read: every session is listed as to
    /// review, and marking is refused until the file is fixed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_error: Option<String>,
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
    queue_from(
        home,
        entries,
        store,
        since_ms,
        now_ms,
        &mut CardUse::default(),
    )
}

fn queue_from(
    home: &Path,
    entries: &[HistoryEntry],
    store: &ReviewStore,
    since_ms: i64,
    now_ms: i64,
    used: &mut CardUse,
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
            super::adapters::capabilities(provider)
                .review
                .then_some((entry, provider))
        })
        .filter(|(entry, provider)| seen.insert((*provider, entry.session_id.clone())))
        .take(QUEUE_MAX_READ);
    let updates = thread_updates(entries);
    let mut git = GitStatusCache::default();
    let mut others = OtherEdits::default();
    let mut reviews = Vec::new();
    for (entry, provider) in candidates {
        if reviews.len() >= QUEUE_MAX_SESSIONS {
            break;
        }
        let Ok(mut review) = cached_review(home, entry, provider, &updates, used) else {
            continue;
        };
        others.extend([&review]);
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
        // Waiting for a reply it did not say it is done: the person is
        // likely still talking to it.
        if review.ended_as == EndedAs::WaitingForYou
            && ended.is_some_and(|ended| now_ms - ended < IDLE_MS)
        {
            continue;
        }
        review.title = entry_title(entry);
        review.reviewed_at = store.reviewed_at(&review).map(str::to_string);
        reviews.push(review);
    }
    git.read_ahead(
        reviews
            .iter()
            .filter(|review| review.reviewed_at.is_none())
            .filter_map(unrecorded_root),
    );
    for review in &mut reviews {
        if review.reviewed_at.is_none() {
            add_unrecorded_changes(home, review, &mut git, Some(&others));
            withdraw_stale_pass(home, review);
        }
    }
    // Flagged sessions first (high, then medium), each newest first.
    reviews.sort_by(|a, b| {
        let key = |r: &SessionReview| r.ended_at.as_deref().and_then(millis).unwrap_or(0);
        let rank = |r: &SessionReview| match r.verdict.level {
            VerdictLevel::Check => 0,
            VerdictLevel::Look => 1,
            VerdictLevel::Clear => 2,
        };
        let pending = |r: &SessionReview| u8::from(r.reviewed_at.is_some());
        pending(a)
            .cmp(&pending(b))
            .then_with(|| {
                if a.reviewed_at.is_none() {
                    rank(a).cmp(&rank(b))
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then(key(b).cmp(&key(a)))
    });
    for review in reviews {
        if review.reviewed_at.is_some() {
            queue.reviewed.push(review);
        } else {
            queue.to_review.push(review);
        }
    }
    forget_unused_cards(home, used);
    queue
}

/// Cards already built, by session, with the [`record_fingerprint`] they
/// were built from: the queue is read every few minutes, and most sessions
/// have not changed since.
static CARD_CACHE: std::sync::Mutex<
    Option<std::collections::HashMap<(SessionProvider, String), (String, SessionReview)>>,
> = std::sync::Mutex::new(None);

/// What a card depends on: the size and change time of the Claude Code
/// transcript and of those of its subagents, or the Codex thread's last
/// update in History (see [`children_fingerprint`] for the threads it
/// started). `None`: unknown, so the card is built again.
fn record_fingerprint(
    home: &Path,
    entry: &HistoryEntry,
    provider: SessionProvider,
) -> Option<String> {
    match provider {
        SessionProvider::ClaudeCode => {
            let path =
                super::claude_files::find_claude_session_file_under(home, &entry.session_id)?;
            let stamp = |path: &Path| {
                let meta = std::fs::metadata(path).ok()?;
                let modified = meta.modified().ok()?;
                let modified = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
                Some((meta.len(), modified.as_nanos()))
            };
            let (size, modified) = stamp(&path)?;
            let folder = path.with_extension("").join("subagents");
            let subagents: Vec<_> = super::claude_files::subagent_transcripts(vec![folder])
                .iter()
                .filter_map(|path| stamp(path))
                .collect();
            Some(format!(
                "{}:{size}:{modified}:{}:{}:{}",
                home.display(),
                subagents.len(),
                subagents.iter().map(|(size, _)| size).sum::<u64>(),
                subagents.iter().map(|(_, at)| *at).max().unwrap_or(0),
            ))
        }
        SessionProvider::Codex => Some(format!("{}:{}", home.display(), entry.timestamp)),
        _ => None,
    }
}

/// When each Codex thread was last updated, from History.
type ThreadUpdates = HashMap<String, u64>;

fn thread_updates(entries: &[HistoryEntry]) -> ThreadUpdates {
    let codex = entries
        .iter()
        .filter(|entry| entry.provider == SessionProvider::Codex.as_key());
    codex
        .map(|entry| (entry.session_id.clone(), entry.timestamp))
        .collect()
}

/// The part of a card's fingerprint for the sessions of its subagents: they
/// can go on when the session itself has nothing new.
fn children_fingerprint(review: &SessionReview, updates: &ThreadUpdates) -> String {
    let children = review.facts.child_sessions.iter();
    children
        .map(|id| format!("|{}", updates.get(id).copied().unwrap_or(0)))
        .collect()
}

/// Drops the cards of `home` that this queue did not use: sessions that
/// left the queue's window. The app reads the queue every few minutes for
/// as long as it runs, so without this every session it ever reviewed
/// stayed in memory (roadmap-next R3). Cards of other homes are left alone.
fn forget_unused_cards(home: &Path, used: &CardUse) {
    let prefix = format!("{}:", home.display());
    let mut cache = CARD_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cache) = cache.as_mut() {
        cache.retain(|key, (built_from, _)| {
            used.keys.contains(key) || !built_from.starts_with(&prefix)
        });
    }
}

fn cached_review(
    home: &Path,
    entry: &HistoryEntry,
    provider: SessionProvider,
    updates: &ThreadUpdates,
    used: &mut CardUse,
) -> Result<SessionReview, String> {
    let key = (provider, entry.session_id.clone());
    let fingerprint = record_fingerprint(home, entry, provider)
        .map(|f| format!("{f}|{}", super::review_danger::config_fingerprint()));
    if let Some(fingerprint) = &fingerprint {
        let cache = CARD_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((built_from, review)) = cache.as_ref().and_then(|cache| cache.get(&key)) {
            let children = children_fingerprint(review, updates);
            if *built_from == format!("{fingerprint}{children}") {
                used.keys.insert(key);
                return Ok(review.clone());
            }
        }
    }
    let review = record_review_in(home, &entry.session_id, provider)?;
    if let Some(fingerprint) = fingerprint {
        let children = children_fingerprint(&review, updates);
        let fingerprint = format!("{fingerprint}{children}");
        let mut cache = CARD_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .get_or_insert_with(Default::default)
            .insert(key.clone(), (fingerprint, review.clone()));
        used.keys.insert(key);
        used.built = true;
    }
    Ok(review)
}

// ── Cards kept between runs ─────────────────────────────────────────

/// File name of the stored cards, beside `reviewed.json`.
pub const CARDS_FILE_NAME: &str = "review-cards.json";

/// Layout of [`StoredCards`] and of what a card is built from. Bump it when
/// a rule, a card field or the activity read changes what a card says for
/// the same record: every stored card is then built again.
const STORED_CARDS_VERSION: u32 = 10;

/// The cards the last queue read used, each with the [`record_fingerprint`]
/// it was built from. A one-shot `c9watch review` starts from these instead
/// of reading every recent session again.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredCards {
    version: u32,
    /// The c9watch version that built the cards.
    built_by: String,
    cards: Vec<StoredCard>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredCard {
    provider: SessionProvider,
    session_id: String,
    built_from: String,
    review: SessionReview,
    /// The card's fields that its JSON leaves out (`serde(skip)`), which a
    /// later step still reads. A field added there must be added here too.
    tested: Tested,
    followed_by: Option<RunResult>,
    changes: Changes,
    shown: ShownChanges,
    child_sessions: Vec<String>,
    /// `no_test_needed` of each of `review.files.items`, in order.
    no_test_needed: Vec<bool>,
}

impl StoredCard {
    fn new(
        provider: SessionProvider,
        session_id: &str,
        built_from: &str,
        review: &SessionReview,
    ) -> Self {
        Self {
            provider,
            session_id: session_id.to_string(),
            built_from: built_from.to_string(),
            tested: review.facts.tested.clone(),
            followed_by: review.facts.followed_by,
            changes: review.facts.changes.clone(),
            shown: review.facts.shown.clone(),
            child_sessions: review.facts.child_sessions.clone(),
            no_test_needed: review
                .files
                .items
                .iter()
                .map(|file| file.no_test_needed)
                .collect(),
            review: review.clone(),
        }
    }

    /// The card as it was built, or `None` when the parts do not fit.
    fn into_review(self) -> Option<(String, SessionReview)> {
        let mut review = self.review;
        if self.no_test_needed.len() != review.files.items.len() {
            return None;
        }
        review.facts.tested = self.tested;
        review.facts.followed_by = self.followed_by;
        review.facts.changes = self.changes;
        review.facts.shown = self.shown;
        review.facts.child_sessions = self.child_sessions;
        for (file, flag) in review.files.items.iter_mut().zip(self.no_test_needed) {
            file.no_test_needed = flag;
        }
        Some((self.built_from, review))
    }
}

/// The cards one queue read asked for, and whether any was built anew.
#[derive(Default)]
struct CardUse {
    keys: std::collections::HashSet<(SessionProvider, String)>,
    built: bool,
}

/// `review-cards.json` under the user's data folder.
pub fn default_cards_path() -> Option<PathBuf> {
    default_store_path().map(|path| path.with_file_name(CARDS_FILE_NAME))
}

/// Puts the cards stored at `path` into the process cache, for the sessions
/// it has no card of yet. A file of another version, or one that cannot be
/// read, is ignored.
fn load_stored_cards(path: &Path) {
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let Ok(stored) = serde_json::from_slice::<StoredCards>(&bytes) else {
        return;
    };
    if stored.version != STORED_CARDS_VERSION || stored.built_by != env!("CARGO_PKG_VERSION") {
        return;
    }
    let mut cache = CARD_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = cache.get_or_insert_with(Default::default);
    for card in stored.cards {
        let key = (card.provider, card.session_id.clone());
        if cache.contains_key(&key) {
            continue;
        }
        if let Some(entry) = card.into_review() {
            cache.insert(key, entry);
        }
    }
}

/// Writes the cards of `keys` from the process cache to `path` in one step.
fn save_stored_cards(path: &Path, keys: &std::collections::HashSet<(SessionProvider, String)>) {
    let cards: Vec<StoredCard> = {
        let cache = CARD_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(cache) = cache.as_ref() else {
            return;
        };
        let mut keys: Vec<_> = keys.iter().collect();
        keys.sort_by(|a, b| (a.0.as_key(), &a.1).cmp(&(b.0.as_key(), &b.1)));
        keys.into_iter()
            .filter_map(|key| {
                let (built_from, review) = cache.get(key)?;
                Some(StoredCard::new(key.0, &key.1, built_from, review))
            })
            .collect()
    };
    let stored = StoredCards {
        version: STORED_CARDS_VERSION,
        built_by: env!("CARGO_PKG_VERSION").to_string(),
        cards,
    };
    let Ok(text) = serde_json::to_vec(&stored) else {
        return;
    };
    let _ = state_file::write_cache(path, &text, state_file::Access::Private);
}

/// [`review_queue`], with the cards it builds kept in `cards_path` for the
/// next process. The file is written only when a card was built anew.
pub fn review_queue_keeping_cards(
    home: &Path,
    store: &ReviewStore,
    since_ms: i64,
    now_ms: i64,
    cards_path: &Path,
) -> Result<ReviewQueue, String> {
    static LOADED: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
    {
        let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
        if loaded.as_deref() != Some(cards_path) {
            load_stored_cards(cards_path);
            *loaded = Some(cards_path.to_path_buf());
        }
    }
    let mut used = CardUse::default();
    let entries = queue_entries(home)?;
    let queue = queue_from(home, &entries, store, since_ms, now_ms, &mut used);
    if used.built || !cards_path.exists() {
        save_stored_cards(cards_path, &used.keys);
    }
    Ok(queue)
}

fn queue_entries(home: &Path) -> Result<Vec<HistoryEntry>, String> {
    let mut entries = super::history::claude_history_entries(home)?;
    entries.extend(super::history::codex_history_entries(home));
    entries.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    Ok(entries)
}

/// [`review_queue_from`] over the user's Claude Code and Codex History.
pub fn review_queue(
    home: &Path,
    store: &ReviewStore,
    since_ms: i64,
    now_ms: i64,
) -> Result<ReviewQueue, String> {
    let entries = queue_entries(home)?;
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
    let (store, store_error) = match default_store_path().map(|path| ReviewStore::read(&path)) {
        Some(Ok(store)) => (store, None),
        Some(Err(error)) => (ReviewStore::default(), Some(error)),
        None => (ReviewStore::default(), None),
    };
    let now = chrono::Utc::now().timestamp_millis();
    let since = now - i64::from(since_hours) * 60 * 60 * 1000;
    let mut queue = match default_cards_path() {
        Some(cards) => review_queue_keeping_cards(&home, &store, since, now, &cards)?,
        None => review_queue(&home, &store, since, now)?,
    };
    queue.store_error = store_error;
    let index_path = super::local_index::default_index_path();
    annotate_queue_trees(&mut queue, index_path.as_deref());
    Ok(queue)
}

/// Sets `tree` on the queue's sessions that share a tree (relations the
/// local index kept) with another session of the queue.
pub fn annotate_queue_trees(queue: &mut ReviewQueue, index_path: Option<&Path>) {
    use super::local_index::relations::group_trees;
    let (mut nodes, edges) = super::local_index::read::stored_tree_graph(index_path);
    if edges.is_empty() {
        return;
    }
    let known: std::collections::HashSet<String> = nodes.iter().map(|(k, _)| k.clone()).collect();
    for review in queue.to_review.iter().chain(queue.reviewed.iter()) {
        if !known.contains(&review.session_key) {
            let started = review
                .started_at
                .as_deref()
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                .map(|t| t.timestamp_millis())
                .unwrap_or(0);
            nodes.push((review.session_key.clone(), started));
        }
    }
    let trees = group_trees(&nodes, &edges);
    let mut per_root: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for review in queue.to_review.iter().chain(queue.reviewed.iter()) {
        if let Some(m) = trees.get(&review.session_key) {
            *per_root.entry(m.root.as_str()).or_default() += 1;
        }
    }
    let shared: std::collections::HashSet<String> = per_root
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(root, _)| root.to_string())
        .collect();
    for review in queue.to_review.iter_mut().chain(queue.reviewed.iter_mut()) {
        review.tree = trees
            .get(&review.session_key)
            .filter(|m| shared.contains(&m.root))
            .cloned();
    }
}

/// Marks the user's session reviewed, as of the card the person saw
/// (`seen_ended_at`), or takes the mark off, and returns its card with its
/// title and `reviewedAt`.
pub fn set_user_reviewed(
    session_id: &str,
    provider: SessionProvider,
    reviewed: bool,
    seen_ended_at: Option<&str>,
) -> Result<SessionReview, String> {
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let path = default_store_path().ok_or("Failed to find the data folder")?;
    let mut review = session_review_in(&home, session_id, provider)?;
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let store = ReviewStore::update(&path, |store| {
        if reviewed {
            store.mark(&review, &now, seen_ended_at);
        } else {
            store.unmark(&review.session_key);
        }
        store.clone()
    })?;
    review.title = history_title(&home, provider, session_id);
    review.reviewed_at = store.reviewed_at(&review).map(str::to_string);
    Ok(review)
}

/// One session to mark, as the person saw it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeenSession {
    pub session_id: String,
    pub provider: SessionProvider,
    #[serde(default)]
    pub ended_at: Option<String>,
}

/// Marks several of the user's sessions reviewed at once ("mark the ones
/// with no flag reviewed"), each as of the card the person saw. Returns how
/// many were marked; a session whose card cannot be read is skipped.
pub fn mark_user_sessions_reviewed(sessions: &[SeenSession]) -> Result<u32, String> {
    let home = dirs::home_dir().ok_or("Failed to get home directory")?;
    let path = default_store_path().ok_or("Failed to find the data folder")?;
    let reviews: Vec<(SessionReview, Option<&str>)> = sessions
        .iter()
        .filter_map(|seen| {
            record_review_in(&home, &seen.session_id, seen.provider)
                .ok()
                .map(|review| (review, seen.ended_at.as_deref()))
        })
        .collect();
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    ReviewStore::update(&path, |store| {
        for (review, seen) in &reviews {
            store.mark(review, &now, *seen);
        }
    })?;
    Ok(u32::try_from(reviews.len()).unwrap_or(u32::MAX))
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
