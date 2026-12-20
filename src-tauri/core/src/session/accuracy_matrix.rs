//! Status accuracy matrix: source × scenario → what the dashboard shows.
//!
//! Each cell builds a tempdir fixture for one source in one scenario, runs it
//! through the real detector and `enrich_detected_sessions`, and checks the
//! session the scenario is about: listed with a [`SessionStatus`], or not
//! listed. Process tables (`claude agents --json` output, pid liveness, start
//! times, Pi's process probe) are injected; nothing reads the real
//! `~/.claude`, `~/.codex`, `~/.cursor` or `~/.pi` session data, nor the
//! real OpenCode database. Timestamps
//! are written relative to the real clock, since the status heuristics read
//! `Utc::now()` themselves.
//!
//! `MATRIX` is the single source of truth. `docs/accuracy-matrix.md` holds a
//! rendering of it, and `docs_table_matches_matrix` fails when they drift.
//!
//! # Adding or changing a cell
//!
//! 1. Edit the `Cell` in `MATRIX` (`expect` is the behaviour we want, not
//!    what the code does today).
//! 2. If the code can't do it yet, set `gap` to the reason and mark the
//!    cell's test `#[ignore = "route1-B: <same reason>"]`. To close a gap,
//!    set `gap: None` and remove the `#[ignore]`.
//! 3. Make `observe` build the fixture for that source and scenario.
//! 4. Add the cell to `scenario_tests!` below, or remove its `#[ignore]` attribute.
//! 5. Run `cargo test docs_table_matches_matrix`; it prints the table to
//!    paste into `docs/accuracy-matrix.md` when they differ.
//!
//! A new source or scenario is a new enum variant plus one cell per
//! scenario or source; `matrix_has_one_cell_per_source_and_scenario` checks
//! the grid is complete.
//!
//! The `(hook)` rows are the same fixtures with the user's opt-in hook
//! running `c9watch report` (roadmap M10): hook events are folded into a
//! temp report folder, read as a [`ReportSnapshot`] and passed to
//! `enrich_detected_sessions_with_reports`. The install-free rows above them
//! are unchanged: a hook does not remove their gaps.
//! The Codex (hook) cells feed real events captured from Codex CLI 0.174.0
//! (`captured-2026-12-04`), the Grok Build 1.x (hook) cells real events from
//! Grok Build 1.0.45 (`captured-grok-build-1.0.45`); the Cursor (hook) cells feed payloads written
//! from Cursor's documentation (never captured).
//!
//! The Copilot and Grok Build rows run on records made by hand from those
//! harnesses' published schema, source or bundle: no real record of either
//! has been read, and their labels say "synthetic records".

use super::agent_liveness::{OpenFileEvidence, OpenFileProbe};
use super::detector::encode_path_for_matching;
use super::enrichment::enrich_detected_sessions_with_reports;
use super::pi_liveness::{PiProcessEvidence, PiProcessProbe};
use super::report::{Harness, ReportSnapshot};
use super::source::{AgentKind, DetectedSession, DetectionDiagnostics, SessionSource};
use super::SessionStatus;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    ClaudeCli,
    ClaudeLegacy,
    Codex,
    /// Codex with the user's hook running `c9watch report --from codex`.
    CodexHook,
    Cursor,
    /// Cursor with the user's hook running `c9watch report --from cursor`.
    CursorHook,
    Pi,
    Opencode,
    Copilot,
    /// Grok Build 1.x (open-source CLI).
    GrokV1,
    /// Grok Build 1.x with the user's hook running `c9watch report --from grok`.
    GrokV1Hook,
    /// Grok Build 2.x (agent host).
    GrokV2,
    /// Antigravity CLI (`agy`).
    Antigravity,
}

const SOURCES: [Source; 12] = [
    Source::ClaudeCli,
    Source::ClaudeLegacy,
    Source::Codex,
    Source::CodexHook,
    Source::Cursor,
    Source::CursorHook,
    Source::Pi,
    Source::Opencode,
    Source::Copilot,
    Source::GrokV1,
    Source::GrokV1Hook,
    Source::GrokV2,
    Source::Antigravity,
];

impl Source {
    fn label(self) -> &'static str {
        match self {
            Source::ClaudeCli => "Claude Code (CLI backend)",
            Source::ClaudeLegacy => "Claude Code (legacy backend)",
            Source::Codex => "Codex",
            Source::CodexHook => "Codex (hook)",
            Source::Cursor => "Cursor",
            Source::CursorHook => "Cursor (hook)",
            Source::Pi => "Pi",
            Source::Opencode => "OpenCode",
            // No real record yet: the cells run on records made from the
            // 1.0.121 schema, and the label says so.
            Source::Copilot => "GitHub Copilot CLI (synthetic records)",
            // No real record yet: the cells run on records made from the
            // open-source 1.x and the 2.0.9 bundle.
            Source::GrokV1 => "Grok Build 1.x (synthetic records)",
            // Real hook events captured from Grok Build 1.0.45 on the
            // synthetic 1.x session records of the row above.
            Source::GrokV1Hook => "Grok Build 1.x (hook)",
            Source::GrokV2 => "Grok Build 2.x (synthetic records)",
            // Stores in the layout a real 1.6.1 wrote, with made-up values:
            // the real ones hold the user's home path and system prompt.
            Source::Antigravity => "Antigravity CLI (synthetic stores)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scenario {
    /// The agent is mid-turn.
    Working,
    /// The agent waits on the user: a permission prompt, or the CLI's
    /// `waiting` status.
    Waiting,
    /// The turn ended; the agent waits for the next prompt.
    Idle,
    /// The process is gone (hard kill) but its files remain.
    Killed,
    /// The process is gone and a newer process now holds its pid (or, for
    /// sources without pids, its place).
    PidReuse,
    /// A subagent spawned by a working root session. The cell checks the
    /// subagent's own row; the root must be listed in every case.
    Subagent,
}

const SCENARIOS: [Scenario; 6] = [
    Scenario::Working,
    Scenario::Waiting,
    Scenario::Idle,
    Scenario::Killed,
    Scenario::PidReuse,
    Scenario::Subagent,
];

impl Scenario {
    fn label(self) -> &'static str {
        match self {
            Scenario::Working => "working",
            Scenario::Waiting => "waiting",
            Scenario::Idle => "idle",
            Scenario::Killed => "killed",
            Scenario::PidReuse => "pid reuse",
            Scenario::Subagent => "subagent",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Expect {
    Listed(SessionStatus),
    /// No row for the session. For a Claude Code subagent this is correct:
    /// it shows in its parent's subagent panel, not as its own row.
    Hidden,
    /// The source has no such situation; the cell has no test.
    NotApplicable(&'static str),
}

struct Cell {
    source: Source,
    scenario: Scenario,
    expect: Expect,
    /// Why the code can't meet `expect` yet; the cell's test is ignored.
    gap: Option<&'static str>,
    /// The cell passes, but the detection is a heuristic with these known
    /// errors.
    heuristic: Option<&'static str>,
    /// The cell passes; a limit of the expected status the reader should
    /// know about.
    note: Option<&'static str>,
}

const fn cell(source: Source, scenario: Scenario, expect: Expect) -> Cell {
    Cell {
        source,
        scenario,
        expect,
        gap: None,
        heuristic: None,
        note: None,
    }
}

const fn gap(source: Source, scenario: Scenario, expect: Expect, why: &'static str) -> Cell {
    Cell {
        source,
        scenario,
        expect,
        gap: Some(why),
        heuristic: None,
        note: None,
    }
}

const fn heuristic(
    source: Source,
    scenario: Scenario,
    expect: Expect,
    errors: &'static str,
) -> Cell {
    Cell {
        source,
        scenario,
        expect,
        gap: None,
        heuristic: Some(errors),
        note: None,
    }
}

const fn noted(source: Source, scenario: Scenario, expect: Expect, note: &'static str) -> Cell {
    Cell {
        source,
        scenario,
        expect,
        gap: None,
        heuristic: None,
        note: Some(note),
    }
}

const fn not_applicable(source: Source, scenario: Scenario, why: &'static str) -> Cell {
    Cell {
        source,
        scenario,
        expect: Expect::NotApplicable(why),
        gap: None,
        heuristic: None,
        note: None,
    }
}

use Expect::{Hidden, Listed};
use Scenario as Sc;
use SessionStatus::{NeedsAttention, WaitingForInput, Working};
use Source as So;

const CODEX_APPROVAL_HEURISTIC: &str = "when the thread runs in Codex's managed app-server \
daemon (a plain `codex` TUI), c9watch asks the daemon (`thread/read` status `waitingOnApproval` / \
`waitingOnUserInput` over `$CODEX_HOME/app-server-control/app-server-control.sock`; checked \
against a real Codex CLI 0.179.0 run) and shows the prompt at once, with neither error below. \
Otherwise (a TUI with `-c`, `--profile`, `--no-daemon`, `codex exec`, IDE or desktop app) an \
escalated tool call with no later record for 35 s (`CODEX_ESCALATION_APPROVAL_DELAY_MS`) counts \
as waiting for approval. Known errors of that guess: (a) after the user approves, approval delay + \
the command's 30 s yield can pass 35 s and show NeedsAttention for a short time; (b) approvals \
without a marker (`apply_patch` outside the writable roots, untrusted-mode prompts) stay Working. \
`request_user_input` is exact. See docs/research/codex-approval-signal-2026-10.md";

const OPENCODE_PID_REUSE_HEURISTIC: &str = "OpenCode writes no pid. A turn in flight (the \
`time_suspended` claim) counts only while an `opencode` process runs that started before the \
session's last write (10 s grace). Known errors: (a) an OpenCode that dies mid-turn while another \
keeps running (the shared `opencode serve` the TUI starts, or a TUI that outlives its server) \
leaves its claim: Working until nothing was written to the session or its child sessions for 10 \
minutes, then uncertain; (b) a turn that a new OpenCode resumes at start is hidden until its \
first write";

const OPENCODE_LONG_TURN_NOTE: &str = "OpenCode writes nothing while a tool runs or a \
permission request waits. A turn in flight with no write to the session or its child sessions for \
10 minutes (`STALE_CLAIM_MS`) shows as uncertain, not Working: a tool run or a permission wait \
longer than that shows uncertain until OpenCode writes again (the shell tool's own timeout is 2 \
minutes by default)";

const OPENCODE_SERVICE_WAIT_NOTE: &str = "OpenCode keeps a pending permission request or \
question in memory only; the database shows the turn as in flight. c9watch asks OpenCode's local \
background service, found from its registration file `service.json` under \
`$XDG_STATE_HOME/opencode` (`GET /api/permission/request` and `GET /api/form` per directory with a \
turn in flight; checked against a real OpenCode 2.6.4 run, \
`tests/fixtures/opencode-service/2.6.4`). A TUI started with `--standalone` or `--server` runs a \
server that writes no registration file, so its prompts still show Working";

const COPILOT_LOCK_NOTE: &str = "a Copilot CLI that has the session open writes \
`inuse.<pid>.lock` in its session folder and removes it on a normal exit (real 1.0.128 runs); a \
lock whose process is gone, or whose pid now belongs to a process that started after the lock \
was written, hides the session; so does a 1.0.128 or later log with no lock beside it, once it is \
5 s old (the next Copilot CLI to start removes a killed one's locks). An older release with no \
lock keeps the old rule: listed until its log is 30 min (idle) or 4 h (working or waiting) old, or until \
`session.shutdown`";

const GROK_V1_APPROVAL_HEURISTIC: &str = "Grok Build 1.x writes `permission_requested` for \
every permission check, before it decides whether to ask (open-source grok-build 2bdd1d6, \
`acp_session_impl/tool_calls.rs:1824`). In `auto` mode a model call decides first, with a 30 s \
default timeout (`util/config/resolve/auto_mode.rs`), and the record does not say whether the \
session runs in `auto` or `ask` mode. So a check still open after 35 s (`GRACE_MS`, as the Codex \
guess) with no `permission_resolved`, outside yolo mode, counts as a prompt. Known errors: (a) a \
prompt shows only 35 s after it opened, and one answered sooner is never shown; (b) a classifier \
timeout raised in the config (up to 120 s) or a slow hook can show NeedsAttention for a check \
that was never shown. Real 1.0.45 logs (built from that source) match: a check allowed without \
asking is resolved within milliseconds, and the mode the user picks is saved only in the shared \
`~/.grok/config.toml`, not per session";

const GROK_V2_LONG_TURN_NOTE: &str = "a running Grok Build 2.x turn counts only while a process \
named by the session's `sessionHost` key runs and started no later than the session's last \
write (5 s margin; the name is not required, as the daemon is a bundled `node`). With no write \
for 10 minutes (`STALE_RUN_MS`) it shows as uncertain, not Working: a tool run or a prompt \
longer than that shows uncertain until Grok Build writes again (how often the agent host writes \
during a long tool run is not known). Hence no `stalled` alert for Grok Build, and a 2.x \
`waiting` alert of 10 minutes or more never fires (docs/alerts.md, note 12)";

const GROK_SUBAGENT_GAP: &str = "a Grok Build subagent runs as its own session that names its \
parent (1.x: `summary.json` `parent_session_id`; 2.x: a child session of the agent host), and \
c9watch does not link it from the files: a 1.x subagent session is not listed, and a 2.x one \
probably lists as a separate top-level row (its `meta.json` has no parent field; not checked)";
const COPILOT_PERMISSION_NOTE: &str = "a `permission.requested` with no \
`permission.completed` is a prompt at once from Copilot CLI 1.0.128 on: a real 1.0.128 log \
writes no request for a command that a permission rule or `--allow-all-tools` approves. For an \
older or unknown `copilotVersion` it counts only after 35 s (`PERMISSION_GRACE_MS`), since the \
1.0.121 schema does not say whether such requests are written. One with `resolvedByHook` never \
counts, and `abort`, `session.error`, a main-agent `assistant.turn_end` or a new `user.message` \
ends it. A pending `ask_user` tool is a question and counts at once. A wait with no write for 10 \
minutes shows as uncertain unless the session's lock shows its process runs";

const COPILOT_LONG_TURN_NOTE: &str = "a turn in flight with no write to `events.jsonl` for 10 \
minutes (`STALE_SECS`) shows as uncertain, not Working, unless the session's `inuse.<pid>.lock` \
names a running process (a session folder with no lock, from an older release, cannot tell a \
long tool run from a Copilot CLI that is gone). An ended turn (Idle) stays certain. Hence no \
`stalled` alert for Copilot (docs/alerts.md, note 9)";

const CURSOR_HOOK_GAP: &str = "no documented Cursor hook event marks a wait for approval \
(cursor.com/docs/hooks, read 2026-12-04). `beforeShellExecution` and `beforeMCPExecution` run \
before every command, approved or not, and are permission hooks that `report` must not be";

const MATRIX: &[Cell] = &[
    cell(So::ClaudeCli, Sc::Working, Listed(Working)),
    cell(So::ClaudeCli, Sc::Waiting, Listed(NeedsAttention)),
    cell(So::ClaudeCli, Sc::Idle, Listed(WaitingForInput)),
    cell(So::ClaudeCli, Sc::Killed, Hidden),
    cell(So::ClaudeCli, Sc::PidReuse, Hidden),
    cell(So::ClaudeCli, Sc::Subagent, Hidden),
    cell(So::ClaudeLegacy, Sc::Working, Listed(Working)),
    cell(So::ClaudeLegacy, Sc::Waiting, Listed(NeedsAttention)),
    cell(So::ClaudeLegacy, Sc::Idle, Listed(WaitingForInput)),
    cell(So::ClaudeLegacy, Sc::Killed, Hidden),
    cell(So::ClaudeLegacy, Sc::PidReuse, Hidden),
    cell(So::ClaudeLegacy, Sc::Subagent, Hidden),
    cell(So::Codex, Sc::Working, Listed(Working)),
    heuristic(
        So::Codex,
        Sc::Waiting,
        Listed(NeedsAttention),
        CODEX_APPROVAL_HEURISTIC,
    ),
    cell(So::Codex, Sc::Idle, Listed(WaitingForInput)),
    cell(So::Codex, Sc::Killed, Hidden),
    cell(So::Codex, Sc::PidReuse, Hidden),
    cell(So::Codex, Sc::Subagent, Listed(Working)),
    cell(So::CodexHook, Sc::Working, Listed(Working)),
    cell(So::CodexHook, Sc::Waiting, Listed(NeedsAttention)),
    cell(So::CodexHook, Sc::Idle, Listed(WaitingForInput)),
    cell(So::CodexHook, Sc::Killed, Hidden),
    cell(So::CodexHook, Sc::PidReuse, Hidden),
    cell(So::CodexHook, Sc::Subagent, Listed(Working)),
    cell(So::Cursor, Sc::Working, Listed(Working)),
    gap(
        So::Cursor,
        Sc::Waiting,
        Listed(NeedsAttention),
        "no approval signal is known in the Cursor transcript (records are role messages and \
`turn_ended`); not yet checked whether a pending `tool_use` is written before the prompt",
    ),
    cell(So::Cursor, Sc::Idle, Listed(WaitingForInput)),
    cell(So::Cursor, Sc::Killed, Hidden),
    cell(So::Cursor, Sc::PidReuse, Hidden),
    cell(So::Cursor, Sc::Subagent, Listed(Working)),
    cell(So::CursorHook, Sc::Working, Listed(Working)),
    gap(
        So::CursorHook,
        Sc::Waiting,
        Listed(NeedsAttention),
        CURSOR_HOOK_GAP,
    ),
    cell(So::CursorHook, Sc::Idle, Listed(WaitingForInput)),
    cell(So::CursorHook, Sc::Killed, Hidden),
    cell(So::CursorHook, Sc::PidReuse, Hidden),
    cell(So::CursorHook, Sc::Subagent, Listed(Working)),
    cell(So::Pi, Sc::Working, Listed(Working)),
    not_applicable(
        So::Pi,
        Sc::Waiting,
        "Pi 0.87.1 has no approval step: tools run with the process's OS permissions \
(pi-coding-agent docs/security.md:33, docs/how-pi-works.md:49), and the transcript has only \
user, assistant and toolResult messages (pi.rs:8-10). Only an extension can ask the user \
(docs/extensions.md:7); c9watch does not model extensions",
    ),
    cell(So::Pi, Sc::Idle, Listed(WaitingForInput)),
    cell(So::Pi, Sc::Killed, Hidden),
    cell(So::Pi, Sc::PidReuse, Hidden),
    not_applicable(
        So::Pi,
        Sc::Subagent,
        "Pi 0.87.1 has no built-in subagents (none in its docs); every Pi session is a root \
(pi.rs:317)",
    ),
    noted(
        So::Opencode,
        Sc::Working,
        Listed(Working),
        OPENCODE_LONG_TURN_NOTE,
    ),
    noted(
        So::Opencode,
        Sc::Waiting,
        Listed(NeedsAttention),
        OPENCODE_SERVICE_WAIT_NOTE,
    ),
    cell(So::Opencode, Sc::Idle, Listed(WaitingForInput)),
    cell(So::Opencode, Sc::Killed, Hidden),
    heuristic(
        So::Opencode,
        Sc::PidReuse,
        Hidden,
        OPENCODE_PID_REUSE_HEURISTIC,
    ),
    cell(So::Opencode, Sc::Subagent, Listed(Working)),
    noted(
        So::Copilot,
        Sc::Working,
        Listed(Working),
        COPILOT_LONG_TURN_NOTE,
    ),
    noted(
        So::Copilot,
        Sc::Waiting,
        Listed(NeedsAttention),
        COPILOT_PERMISSION_NOTE,
    ),
    cell(So::Copilot, Sc::Idle, Listed(WaitingForInput)),
    noted(So::Copilot, Sc::Killed, Hidden, COPILOT_LOCK_NOTE),
    noted(So::Copilot, Sc::PidReuse, Hidden, COPILOT_LOCK_NOTE),
    not_applicable(
        So::Copilot,
        Sc::Subagent,
        "a Copilot CLI subagent has no session of its own: its events go into the parent's \
`events.jsonl` with an `agentId` (session event schema of @github/copilot 1.0.121), and they do \
not move the parent's status (copilot.rs)",
    ),
    cell(So::GrokV1, Sc::Working, Listed(Working)),
    heuristic(
        So::GrokV1,
        Sc::Waiting,
        Listed(NeedsAttention),
        GROK_V1_APPROVAL_HEURISTIC,
    ),
    cell(So::GrokV1, Sc::Idle, Listed(WaitingForInput)),
    cell(So::GrokV1, Sc::Killed, Hidden),
    cell(So::GrokV1, Sc::PidReuse, Hidden),
    gap(
        So::GrokV1,
        Sc::Subagent,
        Listed(Working),
        GROK_SUBAGENT_GAP,
    ),
    cell(So::GrokV1Hook, Sc::Working, Listed(Working)),
    cell(So::GrokV1Hook, Sc::Waiting, Listed(NeedsAttention)),
    cell(So::GrokV1Hook, Sc::Idle, Listed(WaitingForInput)),
    cell(So::GrokV1Hook, Sc::Killed, Hidden),
    cell(So::GrokV1Hook, Sc::PidReuse, Hidden),
    gap(
        So::GrokV1Hook,
        Sc::Subagent,
        Listed(Working),
        GROK_SUBAGENT_GAP,
    ),
    noted(
        So::GrokV2,
        Sc::Working,
        Listed(Working),
        GROK_V2_LONG_TURN_NOTE,
    ),
    gap(
        So::GrokV2,
        Sc::Waiting,
        Listed(NeedsAttention),
        "Grok Build 2.x keeps no wait for approval on disk: the 2.0.9 agent host's stores hold the \
turn record (`running`) and nothing that says a prompt is open, so the session shows Working",
    ),
    cell(So::GrokV2, Sc::Idle, Listed(WaitingForInput)),
    cell(So::GrokV2, Sc::Killed, Hidden),
    cell(So::GrokV2, Sc::PidReuse, Hidden),
    gap(
        So::GrokV2,
        Sc::Subagent,
        Listed(Working),
        GROK_SUBAGENT_GAP,
    ),
    cell(So::Antigravity, Sc::Working, Listed(Working)),
    cell(So::Antigravity, Sc::Waiting, Listed(NeedsAttention)),
    cell(So::Antigravity, Sc::Idle, Listed(WaitingForInput)),
    cell(So::Antigravity, Sc::Killed, Hidden),
    cell(So::Antigravity, Sc::PidReuse, Hidden),
    gap(
        So::Antigravity,
        Sc::Subagent,
        Listed(Working),
        AGY_SUBAGENT_GAP,
    ),
];

const AGY_SUBAGENT_GAP: &str = "no Antigravity CLI subagent (`invoke_subagent`) has been \
recorded yet, so where its steps are kept is not known and c9watch does not list it";

fn lookup(source: Source, scenario: Scenario) -> &'static Cell {
    MATRIX
        .iter()
        .find(|c| c.source == source && c.scenario == scenario)
        .unwrap_or_else(|| panic!("no cell for {source:?} × {scenario:?}"))
}

/// Runs one cell and asserts its expectation.
fn check(source: Source, scenario: Scenario) {
    let cell = lookup(source, scenario);
    assert!(
        !matches!(cell.expect, Expect::NotApplicable(_)),
        "{source:?} × {scenario:?} is not applicable; it has no test"
    );
    let observed = observe(source, scenario);
    assert_eq!(
        observed,
        cell.expect,
        "{} × {}: dashboard shows {observed:?}, expected {:?}",
        source.label(),
        scenario.label(),
        cell.expect
    );
}

/// What the dashboard shows for the scenario's session.
fn observe(source: Source, scenario: Scenario) -> Expect {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let reports_dir = tmp.path().join("c9watch-reports");
    let fixture = match source {
        So::ClaudeCli => claude_cli(tmp.path(), scenario),
        So::ClaudeLegacy => claude_legacy(tmp.path(), scenario),
        So::Codex => codex(tmp.path(), scenario, 60),
        So::CodexHook => {
            hook_events(&reports_dir, Harness::Codex, &codex_hook_events(scenario));
            // The escalated call was written a second ago: far inside the
            // 35 s guess, so only the hook can show the wait.
            codex(tmp.path(), scenario, 1)
        }
        So::Cursor => cursor(tmp.path(), scenario),
        So::CursorHook => {
            hook_events(&reports_dir, Harness::Cursor, &cursor_hook_events(scenario));
            cursor(tmp.path(), scenario)
        }
        So::Pi => pi(tmp.path(), scenario),
        So::Opencode => opencode(tmp.path(), scenario),
        So::Copilot => copilot(tmp.path(), scenario),
        So::GrokV1 => grok_v1(tmp.path(), scenario),
        So::GrokV1Hook => {
            hook_events(&reports_dir, Harness::Grok, &grok_hook_events(scenario));
            // The permission check was written a second ago: far inside the
            // 35 s guess, so only the hook can show the wait.
            grok_v1_with(tmp.path(), scenario, 1_000)
        }
        So::GrokV2 => grok_v2(tmp.path(), scenario),
        So::Antigravity => antigravity(tmp.path(), scenario),
    };
    let reports = ReportSnapshot::load(&reports_dir, chrono::Utc::now().timestamp_millis());
    let (sessions, _) = enrich_detected_sessions_with_reports(
        fixture.detected,
        DetectionDiagnostics::default(),
        &reports,
    )
    .unwrap();
    if let Some(root) = &fixture.root_id {
        assert!(
            sessions.iter().any(|s| &s.id == root),
            "{} × {}: the subagent's root session must stay listed",
            source.label(),
            scenario.label()
        );
    }
    match sessions.iter().find(|s| s.id == fixture.subject_id) {
        Some(session) => {
            if scenario == Sc::Subagent {
                assert_eq!(session.agent_kind, AgentKind::Subagent);
            }
            Listed(session.status.clone())
        }
        None => Hidden,
    }
}

struct Fixture {
    detected: Vec<DetectedSession>,
    /// The session the scenario is about.
    subject_id: String,
    /// For `Subagent`: the root session that must stay listed.
    root_id: Option<String>,
}

fn now_rfc3339(ago_secs: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::seconds(ago_secs)).to_rfc3339()
}

fn set_age(path: &Path, age: Duration) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - age)
        .unwrap();
}

fn write_lines(path: &Path, lines: &[String]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, lines.join("\n") + "\n").unwrap();
}

// ── Claude Code ─────────────────────────────────────────────────────

const CLAUDE_SID: &str = "a11ce000-0000-4000-8000-00000000c1a0";
const CLAUDE_SUBAGENT_ID: &str = "agent-a11ce0000000c1a1";
const CLAUDE_PID: u32 = 4_100_041;
/// The Claude Code process started this long ago.
const CLAUDE_UPTIME_SECS: i64 = 2 * 60 * 60;

fn claude_cwd(scenario: Scenario) -> PathBuf {
    PathBuf::from(format!(
        "/fixture/accuracy-matrix/{}",
        scenario.label().replace(' ', "-")
    ))
}

/// Writes the session transcript under `claude_dir/projects/` and returns it.
fn write_claude_transcript(claude_dir: &Path, cwd: &Path, scenario: Scenario) -> PathBuf {
    let project = claude_dir
        .join("projects")
        .join(encode_path_for_matching(&cwd.to_string_lossy()));
    let transcript = project.join(format!("{CLAUDE_SID}.jsonl"));
    let user = |ago: i64, text: &str| {
        serde_json::json!({
            "type": "user", "uuid": format!("u{ago}"), "timestamp": now_rfc3339(ago),
            "sessionId": CLAUDE_SID,
            "message": {"role": "user", "content": text},
        })
        .to_string()
    };
    let lines = match scenario {
        Sc::Waiting => vec![
            user(60, "run the fixture tool"),
            serde_json::json!({
                "type": "assistant", "uuid": "a1", "timestamp": now_rfc3339(50),
                "sessionId": CLAUDE_SID,
                "message": {"role": "assistant", "model": "m", "id": "msg_wait",
                    "stop_reason": "tool_use", "content": [{
                    // No user setting can allow a tool by this name, so the
                    // call waits for a permission prompt.
                    "type": "tool_use", "id": "toolu_matrix", "name": "AccuracyMatrixFixtureTool",
                    "input": {},
                }]},
            })
            .to_string(),
        ],
        Sc::Idle => vec![
            user(3600, "say hi"),
            serde_json::json!({
                "type": "assistant", "uuid": "a1", "timestamp": now_rfc3339(3590),
                "sessionId": CLAUDE_SID,
                "message": {"role": "assistant", "model": "m", "id": "msg_idle",
                    "stop_reason": "end_turn",
                    "content": [{"type": "text", "text": "hi"}]},
            })
            .to_string(),
        ],
        _ => vec![user(1, "keep working")],
    };
    write_lines(&transcript, &lines);
    if scenario == Sc::Idle {
        set_age(&transcript, Duration::from_secs(3600));
    }
    if scenario == Sc::Subagent {
        write_lines(
            &project
                .join(CLAUDE_SID)
                .join("subagents")
                .join(format!("{CLAUDE_SUBAGENT_ID}.jsonl")),
            &[user(1, "explore the codebase")],
        );
    }
    transcript
}

/// `~/.claude/sessions/<pid>.json` as current Claude Code writes it.
fn write_claude_registry(claude_dir: &Path, cwd: &Path, status: &str) {
    let start = chrono::Utc::now() - chrono::Duration::seconds(CLAUDE_UPTIME_SECS);
    let sessions = claude_dir.join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::write(
        sessions.join(format!("{CLAUDE_PID}.json")),
        serde_json::json!({
            "pid": CLAUDE_PID, "sessionId": CLAUDE_SID, "cwd": cwd,
            "startedAt": start.timestamp_millis() + 2000,
            "procStart": start.format("%a %b %e %H:%M:%S %Y").to_string(),
            "pidDomain": "darwin", "kind": "interactive", "entrypoint": "cli",
            "version": "2.1.299", "status": status,
        })
        .to_string(),
    )
    .unwrap();
}

/// Start time of the process now holding `CLAUDE_PID`: the original Claude
/// Code, or for `PidReuse` a process started a minute ago.
fn claude_actual_start(scenario: Scenario) -> u64 {
    let ago = if scenario == Sc::PidReuse {
        60
    } else {
        CLAUDE_UPTIME_SECS
    };
    (chrono::Utc::now().timestamp() - ago) as u64
}

fn claude_subject(scenario: Scenario) -> (String, Option<String>) {
    if scenario == Sc::Subagent {
        (CLAUDE_SUBAGENT_ID.into(), Some(CLAUDE_SID.into()))
    } else {
        (CLAUDE_SID.into(), None)
    }
}

#[cfg(unix)]
fn claude_cli(tmp: &Path, scenario: Scenario) -> Fixture {
    use super::detector_cli::test_support::{fixture_cli, with_process_table};
    let home = tmp.join("home");
    let claude_dir = home.join(".claude");
    let cwd = claude_cwd(scenario);
    let status = match scenario {
        Sc::Waiting => "waiting",
        Sc::Idle => "idle",
        _ => "busy",
    };
    write_claude_transcript(&claude_dir, &cwd, scenario);
    write_claude_registry(&claude_dir, &cwd, status);
    let started_at = (chrono::Utc::now().timestamp() - CLAUDE_UPTIME_SECS) * 1000 + 2000;
    std::fs::write(
        tmp.join("cli-output.json"),
        serde_json::json!([{
            "pid": CLAUDE_PID, "cwd": cwd, "kind": "interactive", "startedAt": started_at,
            "sessionId": CLAUDE_SID, "status": status,
        }])
        .to_string()
            + "\n",
    )
    .unwrap();
    let alive: fn(u32) -> bool = if scenario == Sc::Killed {
        |_| false
    } else {
        |_| true
    };
    let actual_start = claude_actual_start(scenario);
    let mut source = with_process_table(fixture_cli(tmp), home, alive, move |pids| {
        pids.iter().map(|&pid| (pid, actual_start)).collect()
    });
    let (detected, _) = source.detect().unwrap();
    let (subject_id, root_id) = claude_subject(scenario);
    Fixture {
        detected,
        subject_id,
        root_id,
    }
}

#[cfg(not(unix))]
#[allow(clippy::unimplemented)]
fn claude_cli(_tmp: &Path, _scenario: Scenario) -> Fixture {
    unimplemented!("the fake `claude` binary is a shell script")
}

fn claude_legacy(tmp: &Path, scenario: Scenario) -> Fixture {
    let claude_dir = tmp.join(".claude");
    let cwd = claude_cwd(scenario);
    write_claude_transcript(&claude_dir, &cwd, scenario);
    write_claude_registry(&claude_dir, &cwd, "busy");
    let processes = if scenario == Sc::Killed {
        vec![]
    } else {
        vec![(CLAUDE_PID, cwd, claude_actual_start(scenario))]
    };
    let detected = super::detector::test_support::detect_with_processes(&claude_dir, &processes);
    let (subject_id, root_id) = claude_subject(scenario);
    Fixture {
        detected,
        subject_id,
        root_id,
    }
}

// ── Codex ───────────────────────────────────────────────────────────

const CODEX_ROOT: &str = "019f0000-0000-7000-8000-00000000c0de";
const CODEX_CHILD: &str = "019f0000-0000-7000-8000-00000000c0d1";

fn codex_event(event_type: &str, payload: serde_json::Value) -> String {
    serde_json::json!({"timestamp": now_rfc3339(5), "type": event_type, "payload": payload})
        .to_string()
}

fn codex_rollout(day: &Path, id: &str, meta: serde_json::Value, events: &[&str]) {
    let mut lines = vec![
        codex_event("session_meta", meta),
        codex_event(
            "event_msg",
            serde_json::json!({"type": "user_message", "message": "hello"}),
        ),
    ];
    lines.extend(
        events
            .iter()
            .map(|kind| codex_event("event_msg", serde_json::json!({"type": kind}))),
    );
    write_lines(
        &day.join(format!("rollout-2026-10-14T00-00-00-{id}.jsonl")),
        &lines,
    );
}

/// Open rollouts that injected `codex` processes hold.
struct FixedOpenFiles(OpenFileEvidence);

impl OpenFileProbe for FixedOpenFiles {
    fn scan(&mut self) -> OpenFileEvidence {
        self.0.clone()
    }
}

fn codex_rollout_name(id: &str) -> String {
    format!("rollout-2026-10-14T00-00-00-{id}.jsonl")
}

/// `call_age_secs`: how long ago the escalated call of `Waiting` was written.
fn codex(tmp: &Path, scenario: Scenario, call_age_secs: i64) -> Fixture {
    let day = tmp.join(chrono::Local::now().format("%Y/%m/%d").to_string());
    let root_meta = serde_json::json!({
        "id": CODEX_ROOT, "cwd": "/tmp/accuracy-matrix-codex", "source": "cli",
        "originator": "codex-tui",
    });
    let events: &[&str] = match scenario {
        Sc::Idle => &["task_started", "task_complete"],
        // Killed / PidReuse: the rollout is left mid-turn.
        _ => &["task_started"],
    };
    codex_rollout(&day, CODEX_ROOT, root_meta, events);
    let root_path = day.join(codex_rollout_name(CODEX_ROOT));
    if scenario == Sc::Waiting {
        // An escalated command, written `call_age_secs` ago, with no output
        // yet: the approval dialog is open.
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&root_path)
            .unwrap();
        // Codex writes `timestamp`, `type`, `payload` in this order, and the
        // monitor scanner relies on it (`json!` would sort the keys).
        let payload = serde_json::json!({"type": "function_call", "call_id": "call_matrix",
            "name": "exec_command",
            "arguments": r#"{"cmd":"touch probe.txt","sandbox_permissions":"require_escalated"}"#});
        let call = format!(
            r#"{{"timestamp":"{}","type":"response_item","payload":{payload}}}"#,
            now_rfc3339(call_age_secs)
        );
        std::io::Write::write_all(&mut file, format!("{call}\n").as_bytes()).unwrap();
    }
    if scenario == Sc::Subagent {
        codex_rollout(
            &day,
            CODEX_CHILD,
            serde_json::json!({
                "id": CODEX_CHILD, "cwd": "/tmp/accuracy-matrix-codex",
                "originator": "codex-tui", "session_id": CODEX_ROOT,
                "source": {"subagent": {"thread_spawn": {
                    "parent_thread_id": CODEX_ROOT, "agent_nickname": "Ada",
                    "agent_role": "explorer",
                }}},
            }),
            &["task_started"],
        );
    }
    // The root rollout was last written a minute ago.
    set_age(&root_path, Duration::from_secs(60));
    let open = match scenario {
        // No `codex` process holds the rollout any more.
        Sc::Killed => HashSet::new(),
        // A new `codex` in the same cwd (possibly on the old pid) holds its
        // own rollout.
        Sc::PidReuse => HashSet::from([codex_rollout_name("019f0000-0000-7000-8000-0000000000ff")]),
        _ => HashSet::from([codex_rollout_name(CODEX_ROOT)]),
    };
    let mut source = super::codex::CodexSessionSource::at_root(tmp.to_path_buf())
        .with_process_probe(Box::new(FixedOpenFiles(OpenFileEvidence::Open(open))));
    let (detected, _) = source.detect().unwrap();
    subject_fixture(detected, scenario, CODEX_ROOT, CODEX_CHILD)
}

fn subject_fixture(
    detected: Vec<DetectedSession>,
    scenario: Scenario,
    root: &str,
    child: &str,
) -> Fixture {
    let (subject_id, root_id) = if scenario == Sc::Subagent {
        (child.to_string(), Some(root.to_string()))
    } else {
        (root.to_string(), None)
    };
    Fixture {
        detected,
        subject_id,
        root_id,
    }
}

// ── Hooks (`c9watch report`) ────────────────────────────────────────

/// Folds hook payloads, as the harness would send them on stdin, into the
/// report folder through the same entry `c9watch report --from` uses.
fn hook_events(dir: &Path, harness: Harness, payloads: &[serde_json::Value]) {
    for payload in payloads {
        super::report::ingest(
            harness,
            payload.to_string().as_bytes(),
            dir,
            chrono::Utc::now().timestamp_millis(),
        )
        .unwrap();
    }
}

fn with_fields(mut base: serde_json::Value, extra: serde_json::Value) -> serde_json::Value {
    base.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    base
}

/// Codex hook payloads: real events captured from Codex CLI 0.174.0
/// (`tests/fixtures/hook-events/captured-2026-12-04`), with the captured
/// session and subagent ids replaced by this fixture's, in the payload and
/// in the rollout file name of `transcript_path`.
fn codex_hook_events(scenario: Scenario) -> Vec<serde_json::Value> {
    let (file, lines, ids): (&str, std::ops::RangeInclusive<usize>, &[(&str, &str)]) =
        match scenario {
            // A command that ran without a prompt, mid-turn.
            Sc::Working => ("tools-without-approval.jsonl", 1..=6, &[CAPTURED_TOOLS]),
            // The approval prompt is up (PermissionRequest, line 6); for
            // killed / pid reuse the process died there.
            Sc::Waiting | Sc::Killed | Sc::PidReuse => {
                ("approval-approved.jsonl", 1..=6, &[CAPTURED_APPROVAL])
            }
            // The turn ended (Stop, line 9).
            Sc::Idle => ("tools-without-approval.jsonl", 1..=9, &[CAPTURED_TOOLS]),
            // The subagent started and is mid-turn (before its prompt).
            Sc::Subagent => (
                "subagent-denied-then-approved.jsonl",
                1..=13,
                &[CAPTURED_PARENT, CAPTURED_CHILD],
            ),
        };
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/hook-events/captured-2026-12-04/codex")
        .join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    text.lines()
        .skip(lines.start() - 1)
        .take(lines.end() - lines.start() + 1)
        .map(|line| {
            let line = ids
                .iter()
                .fold(line.to_string(), |line, (from, to)| line.replace(from, to));
            serde_json::from_str(&line).unwrap()
        })
        .collect()
}

/// Grok Build hook payloads: real events captured from Grok Build 1.0.45
/// (`tests/fixtures/hook-events/captured-grok-build-1.0.45`), with the
/// captured session id replaced by this fixture's.
fn grok_hook_events(scenario: Scenario) -> Vec<serde_json::Value> {
    let (file, lines): (&str, std::ops::RangeInclusive<usize>) = match scenario {
        // A command allowed without a prompt ran, mid-turn.
        Sc::Working => ("allowed-without-prompt.jsonl", 1..=3),
        // The approval prompt is up (Notification permission_prompt,
        // line 4); for killed / pid reuse the process died there.
        Sc::Waiting | Sc::Killed | Sc::PidReuse => ("declined.jsonl", 1..=4),
        // The turn ended (Stop end_turn, line 4).
        Sc::Idle => ("allowed-without-prompt.jsonl", 1..=4),
        Sc::Subagent => unreachable!("a gap: not run"),
    };
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/hook-events/captured-grok-build-1.0.45/grok")
        .join(file);
    let text = std::fs::read_to_string(&path).unwrap();
    text.lines()
        .skip(lines.start() - 1)
        .take(lines.end() - lines.start() + 1)
        .map(|line| serde_json::from_str(&line.replace(CAPTURED_GROK, GROK_ID)).unwrap())
        .collect()
}

const CAPTURED_GROK: &str = "01a28a2e-4c7c-79c1-bad1-f66f7a07e7c1";

/// Captured ids and the fixture ids they stand for.
const CAPTURED_TOOLS: (&str, &str) = ("00000000-0000-7000-8000-000000000020", CODEX_ROOT);
const CAPTURED_APPROVAL: (&str, &str) = ("00000000-0000-7000-8000-000000000001", CODEX_ROOT);
const CAPTURED_PARENT: (&str, &str) = ("00000000-0000-7000-8000-000000000027", CODEX_ROOT);
const CAPTURED_CHILD: (&str, &str) = ("00000000-0000-7000-8000-000000000034", CODEX_CHILD);

/// Cursor hook payloads (fields from cursor.com/docs/hooks, read
/// 2026-12-04). Only events that are not permission hooks.
fn cursor_hook_events(scenario: Scenario) -> Vec<serde_json::Value> {
    let event = |name: &str, extra: serde_json::Value| {
        with_fields(
            serde_json::json!({"conversation_id": CURSOR_ROOT, "generation_id": "g1",
                "model": "m", "hook_event_name": name, "cursor_version": "1.0.0",
                "workspace_roots": ["/tmp/accuracy-matrix-cursor"]}),
            extra,
        )
    };
    let mut events = vec![event(
        "sessionStart",
        serde_json::json!({"session_id": CURSOR_ROOT, "is_background_agent": false,
            "composer_mode": "agent"}),
    )];
    match scenario {
        Sc::Working | Sc::Killed | Sc::PidReuse => {
            events.push(event(
                "afterAgentResponse",
                serde_json::json!({"text": "on it"}),
            ));
            events.push(event(
                "afterShellExecution",
                serde_json::json!({"command": "ls", "output": "", "duration": 12,
                    "sandbox": false}),
            ));
        }
        Sc::Waiting => panic!("route1-B: {CURSOR_HOOK_GAP}"),
        Sc::Idle => events.push(event(
            "stop",
            serde_json::json!({"status": "completed", "loop_count": 0}),
        )),
        Sc::Subagent => events.push(event(
            "subagentStart",
            serde_json::json!({"subagent_id": CURSOR_CHILD, "subagent_type": "explore",
                "task": "explore", "parent_conversation_id": CURSOR_ROOT}),
        )),
    }
    events
}

// ── Cursor ──────────────────────────────────────────────────────────

const CURSOR_ROOT: &str = "c0000000-0000-4000-8000-00000000c0e5";
const CURSOR_CHILD: &str = "c0000000-0000-4000-8000-00000000c0e6";

fn cursor_user(text: &str) -> String {
    serde_json::json!({"role": "user", "message": {"content": [{"type": "text",
        "text": format!("<user_query>\n{text}\n</user_query>")}]}})
    .to_string()
}

fn cursor_assistant(text: &str) -> String {
    serde_json::json!({"role": "assistant", "message": {"content": [{"type": "text", "text": text}]}})
        .to_string()
}

fn cursor(tmp: &Path, scenario: Scenario) -> Fixture {
    let session_dir = tmp
        .join("accuracy-matrix-cursor")
        .join("agent-transcripts")
        .join(CURSOR_ROOT);
    let mut lines = vec![cursor_user("fix it"), cursor_assistant("on it")];
    match scenario {
        Sc::Idle => lines.push(r#"{"type":"turn_ended","status":"success"}"#.into()),
        Sc::Waiting => panic!("route1-B: no Cursor approval signal is known yet"),
        _ => {}
    }
    let transcript = session_dir.join(format!("{CURSOR_ROOT}.jsonl"));
    write_lines(&transcript, &lines);
    // The transcript was last written a minute ago.
    set_age(&transcript, Duration::from_secs(60));
    // An Agent CLI chat: it has a chat store, `chats/<md5(cwd)>/<id>/`.
    let chats = tmp.join("cli-chats");
    std::fs::create_dir_all(
        chats
            .join("0b5e5d5b0ec0f4f2f7f5a1c3b0d0c0de")
            .join(CURSOR_ROOT),
    )
    .unwrap();
    if scenario == Sc::Subagent {
        write_lines(
            &session_dir
                .join("subagents")
                .join(format!("{CURSOR_CHILD}.jsonl")),
            &[cursor_user("explore"), cursor_assistant("looking")],
        );
    }
    let open: HashSet<String> = match scenario {
        // No Agent CLI process holds the chat store any more.
        Sc::Killed => HashSet::new(),
        // A new Agent CLI in the same cwd (possibly on the old pid) holds
        // its own chat.
        Sc::PidReuse => HashSet::from(["c0000000-0000-4000-8000-0000000000ff".to_string()]),
        _ => HashSet::from([CURSOR_ROOT.to_string()]),
    };
    let mut source = super::cursor::CursorSessionSource::at_root(tmp.to_path_buf())
        .with_process_probe(
            Box::new(FixedOpenFiles(OpenFileEvidence::Open(open))),
            chats,
        );
    let (detected, _) = source.detect().unwrap();
    subject_fixture(detected, scenario, CURSOR_ROOT, CURSOR_CHILD)
}

// ── Pi ──────────────────────────────────────────────────────────────

const PI_ID: &str = "01a06659-0000-4000-8000-0000000000e1";
const PI_CWD: &str = "/tmp/accuracy-matrix-pi";

struct FixedProbe(PiProcessEvidence);

impl PiProcessProbe for FixedProbe {
    fn scan(&mut self) -> PiProcessEvidence {
        self.0.clone()
    }
}

fn pi(tmp: &Path, scenario: Scenario) -> Fixture {
    let root = tmp.join(".pi").join("agent").join("sessions");
    let now_ms = chrono::Utc::now().timestamp_millis();
    let header = serde_json::json!({"type": "session",
        "session": {"id": PI_ID, "timestamp": now_ms - 600_000, "cwd": PI_CWD}});
    let user = serde_json::json!({"id": "m1", "timestamp": now_ms - 590_000, "type": "message",
        "message": {"role": "user", "content": [{"type": "text", "text": "fix it"}]}});
    let reply = match scenario {
        Sc::Idle => serde_json::json!({"id": "m2", "timestamp": now_ms - 580_000,
            "type": "message", "message": {"role": "assistant", "model": "m",
            "content": [{"type": "text", "text": "Done."}], "stopReason": "stop"}}),
        Sc::Waiting | Sc::Subagent => unreachable!("not applicable to Pi"),
        // Mid-tool: the toolCall has no result yet.
        _ => serde_json::json!({"id": "m2", "timestamp": now_ms - 580_000,
            "type": "message", "message": {"role": "assistant", "model": "m",
            "content": [{"type": "toolCall", "id": "c1", "name": "bash", "arguments": {}}]}}),
    };
    let transcript = root
        .join("--tmp-accuracy-matrix-pi--")
        .join(format!("2026-10-14T00-00-00-000Z_{PI_ID}.jsonl"));
    write_lines(
        &transcript,
        &[header.to_string(), user.to_string(), reply.to_string()],
    );
    // The transcript was last written a minute ago.
    set_age(&transcript, Duration::from_secs(60));
    let live: Vec<Option<i64>> = match scenario {
        Sc::Killed => vec![],
        // A new pi in the same cwd, started after the last write, cannot
        // be the process that wrote it.
        Sc::PidReuse => vec![Some(now_ms - 5_000)],
        _ => vec![Some(now_ms - 3_600_000)],
    };
    let evidence = PiProcessEvidence::Live(HashMap::from([(PI_CWD.to_string(), live)]));
    let mut source = super::pi::PiSessionSource::at_root(root)
        .with_process_probe(Box::new(FixedProbe(evidence)));
    let (detected, _) = source.detect().unwrap();
    Fixture {
        detected,
        subject_id: PI_ID.into(),
        root_id: None,
    }
}

// ── OpenCode ────────────────────────────────────────────────────────

const OPENCODE_ROOT: &str = "ses_0accuracymatrixroot00000000";
const OPENCODE_CHILD: &str = "ses_0accuracymatrixchild0000000";

/// An OpenCode 2 database with the corpus sample's DDL (OpenCode 2.0.15)
/// and made-up rows, read by the real database reader.
fn opencode(tmp: &Path, scenario: Scenario) -> Fixture {
    use super::opencode_db::test_support::{corpus_ddl, FixedProcesses};
    use super::opencode_db::{OpencodeDbSource, OpencodeProcesses};
    let now = chrono::Utc::now().timestamp_millis();
    let db = tmp.join("opencode.db");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(&corpus_ddl()).unwrap();
    conn.execute(
        "INSERT INTO project (id, worktree, time_created, time_updated, sandboxes) \
         VALUES ('prj_matrix', '/tmp/accuracy-matrix-opencode', ?1, ?1, '[]')",
        [now - 600_000],
    )
    .unwrap();
    let session = |id: &str, parent: Option<&str>, claimed: bool| {
        // The last write was a minute ago. A turn in flight holds the claim
        // (set when it started); a finished one has its idle outcome.
        conn.execute(
            "INSERT INTO session_v2 (id, project_id, parent_id, slug, directory, title, version, \
             time_created, time_updated, time_suspended, time_idle, idle_outcome) \
             VALUES (?1, 'prj_matrix', ?2, 's', '/tmp/accuracy-matrix-opencode', 'fix it', \
             '2.0.15', ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                id,
                parent,
                now - 600_000,
                now - 60_000,
                claimed.then_some(now - 90_000),
                (!claimed).then_some(now - 60_000),
                (!claimed).then_some("succeeded"),
            ],
        )
        .unwrap();
    };
    let claimed = scenario != Sc::Idle;
    session(OPENCODE_ROOT, None, claimed);
    if scenario == Sc::Subagent {
        session(OPENCODE_CHILD, Some(OPENCODE_ROOT), true);
    }
    drop(conn);
    let processes = match scenario {
        // No `opencode` process any more.
        Sc::Killed => OpencodeProcesses::Live(vec![]),
        // A new OpenCode (possibly on the old pid), started after the
        // session's last write.
        Sc::PidReuse => OpencodeProcesses::Live(vec![Some(now - 5_000)]),
        _ => OpencodeProcesses::Live(vec![Some(now - 3_600_000)]),
    };
    // OpenCode's service lists a pending permission request for the root
    // in the waiting scenario (the shape of the captured 2.6.4 reply).
    struct ServiceSays(Vec<String>);
    impl super::opencode_service::OpencodeWaitProbe for ServiceSays {
        fn pending(
            &mut self,
            _: &std::collections::BTreeSet<String>,
        ) -> std::collections::HashSet<String> {
            self.0.iter().cloned().collect()
        }
    }
    let pending = if scenario == Sc::Waiting {
        vec![OPENCODE_ROOT.to_string()]
    } else {
        vec![]
    };
    let mut source = OpencodeDbSource::at(
        db,
        "opencode.db".into(),
        Box::new(FixedProcesses(processes)),
    )
    .with_waits(Box::new(ServiceSays(pending)));
    let detected = source.detect().unwrap();
    subject_fixture(detected, scenario, OPENCODE_ROOT, OPENCODE_CHILD)
}

// ── GitHub Copilot CLI ──────────────────────────────────────────────

const COPILOT_ID: &str = "c0b1107c-0000-4000-8000-0000000000c1";
/// Above Linux's largest pid (4194304) and macOS's (99999).
const COPILOT_DEAD_PID: u32 = 4_300_077;

/// One `events.jsonl` line, in the shape of the 1.0.121 session event
/// schema. Made up for the test, like every Copilot record here.
fn copilot_event(kind: &str, ago: i64, data: serde_json::Value) -> String {
    serde_json::json!({"type": kind, "id": format!("{kind}-{ago}"), "parentId": null,
        "timestamp": now_rfc3339(ago), "data": data})
    .to_string()
}

fn copilot(tmp: &Path, scenario: Scenario) -> Fixture {
    let mut lines = vec![
        copilot_event(
            "session.start",
            600,
            serde_json::json!({"sessionId": COPILOT_ID, "version": 1,
                "producer": "copilot-agent", "copilotVersion": "1.0.128",
                "startTime": now_rfc3339(600),
                "context": {"cwd": "/tmp/accuracy-matrix-copilot"}}),
        ),
        copilot_event(
            "user.message",
            590,
            serde_json::json!({"content": "fix it"}),
        ),
        copilot_event(
            "assistant.turn_start",
            589,
            serde_json::json!({"turnId": "0"}),
        ),
    ];
    match scenario {
        Sc::Idle => lines.extend([
            copilot_event(
                "assistant.message",
                580,
                serde_json::json!({"messageId": "m1", "content": "Done."}),
            ),
            copilot_event(
                "assistant.turn_end",
                579,
                serde_json::json!({"turnId": "0"}),
            ),
        ]),
        Sc::Subagent => unreachable!("not applicable to Copilot"),
        // Mid-tool; for `Waiting` the shell command waits for permission.
        _ => {
            lines.extend([
                copilot_event(
                    "assistant.message",
                    70,
                    serde_json::json!({"messageId": "m1", "content": "",
                        "toolRequests": [{"toolCallId": "c1", "name": "bash"}]}),
                ),
                copilot_event(
                    "tool.execution_start",
                    69,
                    serde_json::json!({"toolCallId": "c1", "toolName": "bash"}),
                ),
            ]);
            if scenario == Sc::Waiting {
                lines.push(copilot_event(
                    "permission.requested",
                    68,
                    serde_json::json!({"requestId": "r1",
                        "permissionRequest": {"kind": "shell", "toolCallId": "c1"}}),
                ));
            }
        }
    }
    let home = tmp.join("home");
    let log = super::adapters::copilot::sessions_root(&home)
        .join(COPILOT_ID)
        .join("events.jsonl");
    write_lines(&log, &lines);
    // The log was last written a minute ago. Its in-use lock names this
    // test's own process, written just now (it runs), except: Killed, a
    // pid no system hands out; PidReuse, written a day ago, before this
    // process started.
    set_age(&log, Duration::from_secs(60));
    let dir = log.parent().unwrap();
    let (pid, lock_age) = match scenario {
        Sc::Killed => (COPILOT_DEAD_PID, 60),
        Sc::PidReuse => (std::process::id(), 24 * 60 * 60),
        _ => (std::process::id(), 0),
    };
    let lock = dir.join(format!("inuse.{pid}.lock"));
    write_lines(&lock, &[pid.to_string()]);
    set_age(&lock, Duration::from_secs(lock_age));
    let detected = super::adapters::copilot::detect_under(&home).unwrap();
    Fixture {
        detected,
        subject_id: COPILOT_ID.into(),
        root_id: None,
    }
}

// ── Grok Build ──────────────────────────────────────────────────────

const GROK_ID: &str = "06b0c000-0000-7000-8000-0000000000c1";
const GROK_PID: u32 = 4_300_043;

/// The process table of a Grok Build cell: `GROK_PID`, an agent host or
/// not, started an hour ago; or, for `PidReuse`, a process that started
/// after the session opened, and another agent host.
fn grok_processes(
    scenario: Scenario,
    now_ms: i64,
    agent_host: bool,
) -> super::adapters::grok_build::Processes {
    use super::adapters::grok_build::test_support::processes;
    let hour_ago = (now_ms / 1000 - 3600) as u64;
    match scenario {
        Sc::Killed if agent_host => processes(&[]),
        Sc::Killed => processes(&[(GROK_PID + 1, hour_ago, true)]),
        Sc::PidReuse => processes(&[
            (GROK_PID, (now_ms / 1000) as u64, false),
            (GROK_PID + 1, hour_ago, true),
        ]),
        _ => processes(&[(GROK_PID, hour_ago, agent_host)]),
    }
}

/// Grok Build 1.x: a TUI session in `active_sessions.json` and its
/// `events.jsonl`, in the shapes of the open-source CLI (made up here).
fn grok_v1(tmp: &Path, scenario: Scenario) -> Fixture {
    grok_v1_with(tmp, scenario, 50_000)
}

/// [`grok_v1`] with the waiting scenario's `permission_requested` written
/// `permission_age_ms` ago.
fn grok_v1_with(tmp: &Path, scenario: Scenario, permission_age_ms: i64) -> Fixture {
    use super::adapters::grok_build::test_support::{event, write_v1_session};
    use serde_json::json;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut events = vec![event(
        "turn_started",
        now_ms,
        60_000,
        json!({"session_id": GROK_ID, "turn_number": 1, "model_id": "m", "yolo_mode": false,
            "conversation_message_count": 1, "session_relationship": "primary",
            "schema_version": "1.0"}),
    )];
    match scenario {
        Sc::Idle => events.push(event(
            "turn_ended",
            now_ms,
            50_000,
            json!({"outcome": "completed"}),
        )),
        // Open for longer than the 35 s grace (unless a hook row asks for
        // a fresh one).
        Sc::Waiting => events.push(event(
            "permission_requested",
            now_ms,
            permission_age_ms,
            json!({"tool_name": "run_terminal_cmd"}),
        )),
        Sc::Subagent => unreachable!("a gap: not run"),
        _ => events.push(event(
            "tool_started",
            now_ms,
            30_000,
            json!({"tool_name": "run_terminal_cmd"}),
        )),
    }
    let home = tmp.join("home");
    write_v1_session(&home, GROK_ID, GROK_PID, now_ms, 120_000, &events);
    let table = grok_processes(scenario, now_ms, false);
    Fixture {
        detected: super::adapters::grok_build::detect_with(&home, now_ms, &table),
        subject_id: GROK_ID.into(),
        root_id: None,
    }
}

/// Grok Build 2.x: a session store whose last turn record is running
/// (served by the agent host `GROK_PID`) or completed, in the shapes of the
/// 2.0.9 bundle (made up here).
fn grok_v2(tmp: &Path, scenario: Scenario) -> Fixture {
    use super::adapters::grok_build::test_support::write_v2_session;
    let now_ms = chrono::Utc::now().timestamp_millis();
    let status = match scenario {
        Sc::Idle => 2,
        Sc::Subagent => unreachable!("a gap: not run"),
        // Waiting: what the store holds while a prompt is open.
        _ => 1,
    };
    let home = tmp.join("home");
    write_v2_session(&home, GROK_ID, now_ms, 30_000, Some(status), Some(GROK_PID));
    let table = grok_processes(scenario, now_ms, true);
    Fixture {
        detected: super::adapters::grok_build::detect_with(&home, now_ms, &table),
        subject_id: GROK_ID.into(),
        root_id: None,
    }
}

// ── Antigravity CLI ─────────────────────────────────────────────────

const AGY_ID: &str = "a530a1a5-74a5-490b-9d63-000000000a01";

/// Antigravity CLI: a conversation store whose last step is the
/// scenario's (as 1.6.1 wrote them), and whether an `agy` holds its
/// presence file open. Killed: the running step stays, nobody holds the
/// file. Pid reuse: another process has agy's old pid, but liveness is
/// the open presence file, which that process does not hold.
fn antigravity(tmp: &Path, scenario: Scenario) -> Fixture {
    use super::adapters::antigravity::{detect_with, test_support::write_store, Liveness};
    let prompt = (14, 3, None, Some("Run this exact shell command: sleep 30"));
    let response = (15, 3, None, None);
    let last = match scenario {
        Sc::Waiting => (132, 9, Some("run_command"), None),
        Sc::Idle => response,
        Sc::Subagent => unreachable!("a gap: not run"),
        _ => (132, 2, Some("run_command"), None),
    };
    let home = tmp.join("home");
    let t0 = chrono::Utc::now().timestamp_millis() - 10_000;
    write_store(
        &home,
        AGY_ID,
        "/tmp/agy-probe",
        t0,
        &[prompt, response, last],
    );
    let liveness = Liveness::Known(match scenario {
        Sc::Killed | Sc::PidReuse => Default::default(),
        _ => [(AGY_ID.to_string(), 4_321)].into_iter().collect(),
    });
    Fixture {
        detected: detect_with(&home, SystemTime::now(), &liveness),
        subject_id: AGY_ID.into(),
        root_id: None,
    }
}

// ── Table rendering ─────────────────────────────────────────────────

fn render_cell(cell: &Cell) -> String {
    let expect = match &cell.expect {
        Listed(status) => format!("{status:?}"),
        Hidden => "hidden".to_string(),
        Expect::NotApplicable(_) => return "➖ n/a".to_string(),
    };
    match (cell.gap, cell.heuristic, cell.note) {
        (Some(_), _, _) => format!("❌ gap (want {expect})"),
        (None, Some(_), _) => format!("⚠️ {expect} (heuristic)"),
        (None, None, Some(_)) => format!("✅ {expect} (note)"),
        (None, None, None) => format!("✅ {expect}"),
    }
}

fn render_table() -> String {
    let mut out = String::from("| Source |");
    for scenario in SCENARIOS {
        out += &format!(" {} |", scenario.label());
    }
    out += "\n|---|";
    out += &"---|".repeat(SCENARIOS.len());
    out += "\n";
    for source in SOURCES {
        out += &format!("| {} |", source.label());
        for scenario in SCENARIOS {
            out += &format!(" {} |", render_cell(lookup(source, scenario)));
        }
        out += "\n";
    }
    let section = |out: &mut String, title: &str, why: fn(&Cell) -> Option<&'static str>| {
        let cells: Vec<&Cell> = MATRIX.iter().filter(|c| why(c).is_some()).collect();
        if cells.is_empty() {
            return;
        }
        *out += &format!("\n{title}\n\n");
        for cell in cells {
            *out += &format!(
                "- {} × {}: {}\n",
                cell.source.label(),
                cell.scenario.label(),
                why(cell).unwrap()
            );
        }
    };
    section(
        &mut out,
        "Gaps (each is an `#[ignore = \"route1-B: …\"]` test):",
        |c| c.gap,
    );
    section(
        &mut out,
        "Heuristic cells (the test passes; known errors):",
        |c| c.heuristic,
    );
    section(&mut out, "Notes (the test passes; a limit to know):", |c| {
        c.note
    });
    section(&mut out, "Not applicable (no test):", |c| match c.expect {
        Expect::NotApplicable(why) => Some(why),
        _ => None,
    });
    out
}

const DOC_START: &str = "<!-- accuracy-matrix:start -->\n";
const DOC_END: &str = "<!-- accuracy-matrix:end -->";

#[test]
fn matrix_has_one_cell_per_source_and_scenario() {
    assert_eq!(MATRIX.len(), SOURCES.len() * SCENARIOS.len());
    for source in SOURCES {
        for scenario in SCENARIOS {
            let count = MATRIX
                .iter()
                .filter(|c| c.source == source && c.scenario == scenario)
                .count();
            assert_eq!(count, 1, "{source:?} × {scenario:?}");
        }
    }
}

/// The OpenCode Working note names the stale-claim limit; keep it true.
#[test]
fn opencode_long_turn_note_matches_the_stale_claim_limit() {
    assert_eq!(super::opencode_db::STALE_CLAIM_MS, 10 * 60 * 1000);
    assert!(OPENCODE_LONG_TURN_NOTE.contains("10 minutes"));
    assert!(OPENCODE_LONG_TURN_NOTE.contains("uncertain"));
}

/// The Grok Build notes name the limits the readers use; keep them true.
#[test]
fn grok_notes_match_the_readers_limits() {
    use super::adapters::grok_build::{STALE_RUN_MS, V1_GRACE_MS};
    assert_eq!(STALE_RUN_MS, 10 * 60 * 1000);
    assert!(GROK_V2_LONG_TURN_NOTE.contains("10 minutes"));
    assert_eq!(V1_GRACE_MS, 35_000);
    assert!(GROK_V1_APPROVAL_HEURISTIC.contains("35 s"));
}

/// The Copilot notes name the grace period and the stale limit; keep them
/// true.
#[test]
fn copilot_notes_match_the_reader() {
    use super::adapters::copilot::{PERMISSION_GRACE_MS, STALE_SECS};
    assert_eq!(PERMISSION_GRACE_MS, 35_000);
    assert!(COPILOT_PERMISSION_NOTE.contains("35 s"));
    assert_eq!(STALE_SECS, 10 * 60);
    assert!(COPILOT_LONG_TURN_NOTE.contains("10 minutes"));
    assert!(COPILOT_PERMISSION_NOTE.contains("10 minutes"));
}

#[test]
fn docs_table_matches_matrix() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/accuracy-matrix.md");
    let doc = std::fs::read_to_string(&path).unwrap();
    let start = doc.find(DOC_START).expect("start marker") + DOC_START.len();
    let end = doc.find(DOC_END).expect("end marker");
    let expected = render_table();
    assert!(
        doc[start..end] == expected,
        "docs/accuracy-matrix.md is out of date; replace the text between the markers with:\n\n{expected}"
    );
}

// ── Cells ───────────────────────────────────────────────────────────

macro_rules! scenario_tests {
    ($source:ident; $($(#[$attr:meta])* $name:ident => $scenario:ident),+ $(,)?) => {
        $(
            #[test]
            $(#[$attr])*
            fn $name() {
                check(So::$source, Sc::$scenario);
            }
        )+
    };
}

scenario_tests! { ClaudeCli;
    claude_cli_working => Working,
    claude_cli_waiting => Waiting,
    claude_cli_idle => Idle,
    claude_cli_killed => Killed,
    claude_cli_pid_reuse => PidReuse,
    claude_cli_subagent => Subagent,
}

scenario_tests! { ClaudeLegacy;
    claude_legacy_working => Working,
    claude_legacy_waiting => Waiting,
    claude_legacy_idle => Idle,
    claude_legacy_killed => Killed,
    claude_legacy_pid_reuse => PidReuse,
    claude_legacy_subagent => Subagent,
}

scenario_tests! { Codex;
    codex_working => Working,
    codex_waiting => Waiting,
    codex_idle => Idle,
    codex_killed => Killed,
    codex_pid_reuse => PidReuse,
    codex_subagent => Subagent,
}

scenario_tests! { GrokV1Hook;
    grok_v1_hook_working => Working,
    grok_v1_hook_waiting => Waiting,
    grok_v1_hook_idle => Idle,
    grok_v1_hook_killed => Killed,
    grok_v1_hook_pid_reuse => PidReuse,
}

scenario_tests! { CodexHook;
    codex_hook_working => Working,
    codex_hook_waiting => Waiting,
    codex_hook_idle => Idle,
    codex_hook_killed => Killed,
    codex_hook_pid_reuse => PidReuse,
    codex_hook_subagent => Subagent,
}

scenario_tests! { CursorHook;
    cursor_hook_working => Working,
    #[ignore = "route1-B: no documented Cursor hook event marks a wait for approval \
(cursor.com/docs/hooks, read 2026-12-04). `beforeShellExecution` and `beforeMCPExecution` run \
before every command, approved or not, and are permission hooks that `report` must not be"]
    cursor_hook_waiting => Waiting,
    cursor_hook_idle => Idle,
    cursor_hook_killed => Killed,
    cursor_hook_pid_reuse => PidReuse,
    cursor_hook_subagent => Subagent,
}

scenario_tests! { Cursor;
    cursor_working => Working,
    #[ignore = "route1-B: no approval signal is known in the Cursor transcript (records are role messages and \
`turn_ended`); not yet checked whether a pending `tool_use` is written before the prompt"]
    cursor_waiting => Waiting,
    cursor_idle => Idle,
    cursor_killed => Killed,
    cursor_pid_reuse => PidReuse,
    cursor_subagent => Subagent,
}

scenario_tests! { Pi;
    pi_working => Working,
    pi_idle => Idle,
    pi_killed => Killed,
    pi_pid_reuse => PidReuse,
}

scenario_tests! { Opencode;
    opencode_working => Working,
    opencode_waiting => Waiting,
    opencode_idle => Idle,
    opencode_killed => Killed,
    opencode_pid_reuse => PidReuse,
    opencode_subagent => Subagent,
}

scenario_tests! { Copilot;
    copilot_working => Working,
    copilot_waiting => Waiting,
    copilot_idle => Idle,
    copilot_killed => Killed,
    copilot_pid_reuse => PidReuse,
}

scenario_tests! { GrokV1;
    grok_v1_working => Working,
    grok_v1_waiting => Waiting,
    grok_v1_idle => Idle,
    grok_v1_killed => Killed,
    grok_v1_pid_reuse => PidReuse,
    #[ignore = "route1-B: a Grok Build subagent runs as its own session that names its \
parent (1.x: `summary.json` `parent_session_id`; 2.x: a child session of the agent host), and \
c9watch neither lists nor links it yet"]
    grok_v1_subagent => Subagent,
}

scenario_tests! { GrokV2;
    grok_v2_working => Working,
    #[ignore = "route1-B: Grok Build 2.x keeps no wait for approval on disk: the 2.0.9 agent host's stores hold the \
turn record (`running`) and nothing that says a prompt is open, so the session shows Working"]
    grok_v2_waiting => Waiting,
    grok_v2_idle => Idle,
    grok_v2_killed => Killed,
    grok_v2_pid_reuse => PidReuse,
    #[ignore = "route1-B: a Grok Build subagent runs as its own session that names its \
parent (1.x: `summary.json` `parent_session_id`; 2.x: a child session of the agent host), and \
c9watch neither lists nor links it yet"]
    grok_v2_subagent => Subagent,
}

scenario_tests! { Antigravity;
    antigravity_working => Working,
    antigravity_waiting => Waiting,
    antigravity_idle => Idle,
    antigravity_killed => Killed,
    antigravity_pid_reuse => PidReuse,
    #[ignore = "route1-B: no Antigravity CLI subagent (`invoke_subagent`) has been \
recorded yet, so where its steps are kept is not known and c9watch does not list it"]
    antigravity_subagent => Subagent,
}

// ── Hook rows: what the hook adds ───────────────────────────────────

fn codex_status_with(
    scenario: Scenario,
    call_age_secs: i64,
    events: &[serde_json::Value],
) -> Expect {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let reports_dir = tmp.path().join("c9watch-reports");
    hook_events(&reports_dir, Harness::Codex, events);
    let fixture = codex(tmp.path(), scenario, call_age_secs);
    let reports = ReportSnapshot::load(&reports_dir, chrono::Utc::now().timestamp_millis());
    let (sessions, _) = enrich_detected_sessions_with_reports(
        fixture.detected,
        DetectionDiagnostics::default(),
        &reports,
    )
    .unwrap();
    match sessions.iter().find(|s| s.id == fixture.subject_id) {
        Some(s) => Listed(s.status.clone()),
        None => Hidden,
    }
}

/// Without the hook, the `Grok Build 1.x (hook) × waiting` fixture shows
/// Working: the cell is the hook's doing, not the 35 s guess.
#[test]
fn grok_hook_waiting_is_the_hooks_doing() {
    let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let fixture = grok_v1_with(tmp.path(), Sc::Waiting, 1_000);
    let reports = ReportSnapshot::load(
        &tmp.path().join("c9watch-reports"),
        chrono::Utc::now().timestamp_millis(),
    );
    let (sessions, _) = enrich_detected_sessions_with_reports(
        fixture.detected,
        DetectionDiagnostics::default(),
        &reports,
    )
    .unwrap();
    let session = sessions
        .iter()
        .find(|s| s.id == fixture.subject_id)
        .unwrap();
    assert_eq!(session.status, Working);
}

/// Without the hook, the `Codex (hook) × waiting` fixture shows Working:
/// the cell is the hook's doing, not the 35 s guess.
#[test]
fn codex_hook_waiting_is_the_hooks_doing() {
    assert_eq!(codex_status_with(Sc::Waiting, 1, &[]), Listed(Working));
}

/// With the hook reporting, the escalation guess yields once the hook saw
/// the session move on after the call; with no hook event after the call
/// the guess stands (an approval path that runs no hook still shows).
#[test]
fn codex_escalation_guess_yields_to_hook_progress() {
    let mut events = codex_hook_events(Sc::Working);
    // The hook saw the tool result (stamped now) after the call written
    // 60 s ago.
    assert_eq!(codex_status_with(Sc::Waiting, 60, &events), Listed(Working));
    // Only `SessionStart`: the hook is installed but saw no progress.
    events.truncate(1);
    assert_eq!(
        codex_status_with(Sc::Waiting, 60, &events),
        Listed(NeedsAttention)
    );
}
