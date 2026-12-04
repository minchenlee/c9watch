use crate::session;
use crate::session::sanitize::strip_system_tags;
use clap::{Parser, Subcommand, ValueEnum};
use std::process;

/// Sort field for the cost subcommand.
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum CostSortField {
    Date,
    Cost,
}

/// Sort direction for the cost subcommand.
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum CostSortDir {
    Asc,
    Desc,
}

mod activity;
mod cost;
mod index;
pub(crate) mod session_json;
mod session_ref;
use activity::cmd_activity;
use cost::cmd_cost;
use index::cmd_index;
pub use index::IndexCommand;
use session_json::{
    compact_session, enrich_history_entry, enrich_search_hit, full_session,
    search_hit_matches_project,
};
use session_ref::resolve_session_reference_lightweight;

pub mod watch;

/// First arguments that make the app binary run the CLI instead of the GUI.
///
/// Every subcommand must be listed, or the desktop binary launches the GUI
/// for it (v0.8.1 shipped that bug for `cost`).
pub const CLI_COMMANDS: &[&str] = &[
    "list",
    "status",
    "self",
    "view",
    "history",
    "search",
    "stop",
    "watch",
    "wait",
    "tasks",
    "activity",
    "cost",
    "index",
    "doctor",
    "usage-bridge",
    "hooks",
    "help",
];

/// Names of the removed engine and PM orchestration commands. They stay out
/// of `CLI_COMMANDS`, but `is_cli_invocation` still routes them to Clap, so
/// the user gets an unknown-command error instead of the GUI.
pub const RESERVED_ENGINE_COMMANDS: &[&str] = &[
    "api",
    "spawn",
    "send",
    "mail",
    "task",
    "engine",
    "export",
    "integration",
    "auth",
    "annotate",
    "workers",
    "inbox",
    "adopt",
    "daemon",
];

/// Whether `first` (the first argument) selects the CLI.
pub fn is_cli_invocation(first: &str) -> bool {
    CLI_COMMANDS.contains(&first)
        || RESERVED_ENGINE_COMMANDS.contains(&first)
        || matches!(first, "--help" | "-h" | "--version" | "-V")
}

#[derive(Parser)]
#[command(
    name = "c9watch",
    about = "Monitor coding-agent sessions: Claude Code, Codex, Cursor Agent, Pi and OpenCode (preview)",
    version
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,

    /// Pretty-print JSON output
    #[arg(long, global = true)]
    pub pretty: bool,
}

/// How a detection command (`list`, `status`, `self`, `watch`, `wait`)
/// finds sessions.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct DetectArgs {
    /// Read only these providers: claudeCode, codex, cursor, pi, opencode.
    /// Repeat the flag or separate names with commas. Default: every provider
    #[arg(
        long = "provider",
        value_name = "PROVIDER",
        value_delimiter = ',',
        value_parser = session::SessionProvider::parse_key
    )]
    pub providers: Vec<session::SessionProvider>,
}

impl DetectArgs {
    /// The providers to detect. A provider left out is never read.
    pub fn filter(&self) -> session::ProviderFilter {
        session::ProviderFilter::only(self.providers.iter().copied())
    }
}

#[derive(Subcommand)]
pub enum Commands {
    /// Capture Claude Code status-line quotas locally (no API requests)
    UsageBridge {
        /// Back up settings and connect the bridge, preserving the existing status line
        #[arg(long, conflicts_with = "passthrough")]
        install: bool,
        /// Forward the original JSON to an existing status line command
        #[arg(long)]
        passthrough: bool,
    },
    /// Report Claude Code permission prompts to c9watch through hooks
    ///
    /// With no flags, reads one hook event from stdin (Claude Code runs this).
    Hooks {
        /// Back up settings and register the c9watch hooks
        #[arg(long, conflicts_with = "uninstall")]
        install: bool,
        /// Back up settings and remove the c9watch hooks
        #[arg(long)]
        uninstall: bool,
    },
    /// List all active sessions of every provider
    List {
        /// Filter by project path (substring match)
        #[arg(long)]
        project: Option<String>,

        /// Filter by session status: Working, NeedsAttention, WaitingForInput or
        /// Connecting (case-insensitive)
        #[arg(long)]
        status: Option<String>,

        /// Compact output: identity, status and provider fields, without the
        /// conversation text (see docs/cli.md)
        #[arg(long)]
        compact: bool,

        #[command(flatten)]
        detect: DetectArgs,
    },

    /// Aggregate status summary of all active sessions
    Status {
        /// Filter by project path (substring match)
        #[arg(long)]
        project: Option<String>,

        #[command(flatten)]
        detect: DetectArgs,
    },

    /// View conversation for a session
    View {
        /// Session key (`provider:id`), session ID, or unique prefix
        session_id: String,

        /// Show only the last N messages
        #[arg(short = 'n', long)]
        last: Option<usize>,
    },

    /// List past sessions from history (Claude Code, Codex, Cursor Agent, Pi)
    History {
        /// Maximum number of entries to show
        #[arg(short = 'n', long)]
        limit: Option<usize>,
    },

    /// Search past sessions by query string (Claude Code, Codex, Cursor Agent, Pi)
    Search {
        /// Search query
        query: String,

        /// Filter by project path (substring match)
        #[arg(long)]
        project: Option<String>,

        /// Maximum number of results to return
        #[arg(short = 'n', long, default_value = "20")]
        limit: usize,

        /// Match case exactly (default: case-insensitive)
        #[arg(long)]
        case_sensitive: bool,

        /// Require the query to match at word boundaries
        #[arg(long)]
        whole_word: bool,
    },

    /// Identify this session by PID ancestry (the caller must be a Claude Code session)
    #[command(name = "self")]
    SelfId {
        #[command(flatten)]
        detect: DetectArgs,
    },

    /// Stop a Claude Code session by PID (other providers cannot be stopped)
    Stop {
        /// Numeric PID of the Claude Code session's process, as `list` reports it
        target: String,
    },

    /// Watch sessions for status changes (streams NDJSON)
    Watch {
        /// Poll interval in seconds
        #[arg(short, long, default_value = "2")]
        interval: u64,

        /// Filter by project path (substring match)
        #[arg(long)]
        project: Option<String>,

        /// Compact output: identity, status and provider fields per event, without
        /// the conversation text (see docs/cli.md)
        #[arg(long)]
        compact: bool,

        /// Skip initial "started" burst, only emit changes and stops
        #[arg(long)]
        changes_only: bool,

        /// Accepted for scripts; output is always NDJSON (see docs/cli-events.md)
        #[arg(long)]
        json: bool,

        #[command(flatten)]
        detect: DetectArgs,
    },

    /// Wait until a live session meets a condition, then print that event
    ///
    /// Exit codes: 0 condition met, 2 no (or more than one) live session
    /// matches, 3 the session stopped before `needs-input`, 124 timeout.
    /// `done` is met at once when the session is not Working at the start.
    Wait {
        /// Session key (`provider:id`), session ID, or unique prefix of a live session
        session_id: String,

        /// Condition to wait for
        #[arg(long, value_enum)]
        until: watch::Until,

        /// Give up after this many seconds (exit 124). Default: wait forever
        #[arg(long)]
        timeout: Option<u64>,

        /// Poll interval in seconds
        #[arg(short, long, default_value = "2")]
        interval: u64,

        #[command(flatten)]
        detect: DetectArgs,
    },

    /// Show tasks/todos for a session (Claude Code only)
    Tasks {
        /// Session key (`provider:id`), session ID, or unique prefix
        session_id: String,
    },

    /// Show what a session did, in time order (Claude Code and Codex)
    ///
    /// Prints one JSON object with `schema: 1`: a `summary` (files changed,
    /// commands, subagents, time waiting for the user, cost) and `events`
    /// (`prompt`, `fileEdit`, `command`, `subagent`, `wait`, `turnEnd`).
    /// Read from the session's records on this machine.
    Activity {
        /// Session key (`provider:id`), session ID, or unique prefix
        session_id: String,

        /// Leave out command text and subagent descriptions
        #[arg(long)]
        compact: bool,
    },

    /// Query session cost data (Claude Code, Codex, Pi)
    #[command(
        name = "cost",
        about = "Query session cost data (Claude Code, Codex, Pi)"
    )]
    Cost {
        /// Aggregate by day
        #[arg(long)]
        daily: bool,
        /// Aggregate by ISO week (Monday start)
        #[arg(long)]
        weekly: bool,
        /// Filter to a single project (matches the `project` field)
        #[arg(long)]
        project: Option<String>,
        /// Lower bound on date (YYYY-MM-DD, inclusive)
        #[arg(long)]
        since: Option<String>,
        /// Sort field: date or cost
        #[arg(long, value_enum, default_value_t = CostSortField::Date, help = "Sort rows by this field (date or cost)")]
        sort: CostSortField,
        /// Sort direction: asc or desc
        #[arg(long, value_enum, default_value_t = CostSortDir::Desc, help = "Sort direction (asc = oldest/cheapest first, desc = newest/most expensive first)")]
        sort_dir: CostSortDir,
        /// Show cost breakdown for a single session by provider-scoped key, full id, or an 8+ char prefix. Use --session-prefix for shorter prefixes. Incompatible with --daily/--weekly/--project.
        #[arg(long, conflicts_with_all = ["daily", "weekly", "project", "session_prefix"])]
        session: Option<String>,
        /// Show cost breakdown for a single session by id prefix (any length, must be unique). Incompatible with --daily/--weekly/--project.
        #[arg(long, conflicts_with_all = ["daily", "weekly", "project", "session"])]
        session_prefix: Option<String>,
    },

    /// Keep history and cost after transcripts are deleted (local index)
    ///
    /// c9watch can keep session metadata, per-day cost and the activity
    /// summary (never prompts or messages) in a local database, so History,
    /// `cost` and `activity` still show a session after its harness deleted
    /// the records. `history`, `cost` and `activity` read it, marking such
    /// rows `sourceGone: true`; they never write it.
    Index {
        #[command(subcommand)]
        command: IndexCommand,
    },

    /// Check each harness: installed version, last verified version, and
    /// whether c9watch can read its records
    ///
    /// Prints one JSON object with `schema: 1` and one entry per provider:
    /// `state` is `verified`, `unverified`, `unreadable` or `notInstalled`.
    /// Runs `<harness> --version` (no other argument) when the harness is on
    /// PATH. Nothing is sent over the network or written.
    Doctor,
}

/// Run the CLI and return the exit code.
pub fn run(cli: Cli) {
    // Suppress debug log stderr noise — agents shouldn't see warnings
    crate::debug_log::set_quiet(true);

    let result = match cli.command {
        Commands::UsageBridge {
            install,
            passthrough,
        } => crate::claude_usage::run(install, passthrough),
        Commands::Hooks { install, uninstall } => crate::claude_hooks::run(install, uninstall),
        Commands::List {
            project,
            status,
            compact,
            detect,
        } => cmd_list(
            project.as_deref(),
            status.as_deref(),
            compact,
            cli.pretty,
            &detect,
        ),
        Commands::Status { project, detect } => cmd_status(project.as_deref(), cli.pretty, &detect),
        Commands::View { session_id, last } => cmd_view(&session_id, last, cli.pretty),
        Commands::History { limit } => cmd_history(limit, cli.pretty),
        Commands::Search {
            query,
            project,
            limit,
            case_sensitive,
            whole_word,
        } => cmd_search(
            &query,
            project.as_deref(),
            limit,
            case_sensitive,
            whole_word,
            cli.pretty,
        ),
        Commands::SelfId { detect } => cmd_self(cli.pretty, &detect),
        Commands::Stop { target } => cmd_stop(&target, cli.pretty),
        Commands::Watch {
            interval,
            project,
            compact,
            changes_only,
            json: _,
            detect,
        } => cmd_watch(interval, project.as_deref(), compact, changes_only, &detect),
        Commands::Wait {
            session_id,
            until,
            timeout,
            interval,
            detect,
        } => match cmd_wait(&session_id, until, timeout, interval, &detect) {
            Ok(0) => Ok(()),
            Ok(code) => process::exit(code),
            Err(e) => Err(e),
        },
        Commands::Tasks { session_id } => cmd_tasks(&session_id, cli.pretty),
        Commands::Activity {
            session_id,
            compact,
        } => cmd_activity(&session_id, compact, cli.pretty),
        Commands::Cost {
            daily,
            weekly,
            project,
            since,
            sort,
            sort_dir,
            session,
            session_prefix,
        } => cmd_cost(
            daily,
            weekly,
            project.as_deref(),
            since.as_deref(),
            sort,
            sort_dir,
            session.as_deref(),
            session_prefix.as_deref(),
            cli.pretty,
        ),
        Commands::Index { command } => cmd_index(command, cli.pretty),
        Commands::Doctor => {
            crate::harness::doctor::doctor().and_then(|r| print_json(&r, cli.pretty))
        }
    };

    if let Err(e) = result {
        let err = serde_json::json!({ "error": e });
        eprintln!("{}", serde_json::to_string(&err).unwrap_or(e));
        process::exit(1);
    }
}

pub fn print_json(value: &impl serde::Serialize, pretty: bool) -> Result<(), String> {
    let output = if pretty {
        serde_json::to_string_pretty(value)
    } else {
        serde_json::to_string(value)
    }
    .map_err(|e| format!("Failed to serialize output: {}", e))?;
    println!("{}", output);
    Ok(())
}

// ── Commands ────────────────────────────────────────────────────────

fn cmd_list(
    project_filter: Option<&str>,
    status_filter: Option<&str>,
    compact: bool,
    pretty: bool,
    detect: &DetectArgs,
) -> Result<(), String> {
    let (sessions, diagnostics) =
        session::enrichment::detect_and_enrich_sessions_for(detect.filter())?;

    let sessions: Vec<serde_json::Value> = sessions
        .into_iter()
        .filter(|s| match project_filter {
            Some(filter) => s.project_path.contains(filter),
            None => true,
        })
        .filter(|s| match status_filter {
            Some(filter) => {
                let status_str = serde_json::to_string(&s.status).unwrap_or_default();
                let status_str = status_str.trim_matches('"');
                status_str.eq_ignore_ascii_case(filter)
            }
            None => true,
        })
        .map(|s| {
            if compact {
                compact_session(&s)
            } else {
                full_session(s)
            }
        })
        .collect();

    let output = serde_json::json!({
        "sessions": sessions,
        "diagnostics": diagnostics,
    });
    print_json(&output, pretty)
}

fn cmd_status(
    project_filter: Option<&str>,
    pretty: bool,
    detect: &DetectArgs,
) -> Result<(), String> {
    let (sessions, _) = session::enrichment::detect_and_enrich_sessions_for(detect.filter())?;

    let filtered: Vec<_> = sessions
        .iter()
        .filter(|s| match project_filter {
            Some(filter) => s.project_path.contains(filter),
            None => true,
        })
        .collect();

    print_json(&status_json(&filtered), pretty)
}

/// The `status` object for these sessions.
fn status_json(filtered: &[&session::Session]) -> serde_json::Value {
    let total = filtered.len();
    let mut by_status = std::collections::HashMap::new();
    let mut by_project = std::collections::HashMap::new();

    for s in filtered {
        let status_str = serde_json::to_string(&s.status)
            .unwrap_or_default()
            .trim_matches('"')
            .to_string();
        *by_status.entry(status_str).or_insert(0u32) += 1;
        *by_project.entry(s.session_name.clone()).or_insert(0u32) += 1;
    }

    // Find sessions needing attention
    let needs_permission: Vec<serde_json::Value> = filtered
        .iter()
        .filter(|s| s.status == session::SessionStatus::NeedsAttention)
        .map(|s| {
            serde_json::json!({
                "id": s.id,
                "sessionKey": s.session_key,
                "provider": s.provider,
                "sessionName": s.session_name,
                "pendingToolName": s.pending_tool_name,
            })
        })
        .collect();

    let mut output = serde_json::json!({
        "total": total,
        "byStatus": by_status,
        "byProject": by_project,
        "needsPermission": needs_permission,
    });
    // Roadmap M2: sessions whose status c9watch cannot tell. They stay in
    // `byStatus` under their status value (`Connecting`); omitted when 0.
    let uncertain = filtered.iter().filter(|s| s.is_uncertain()).count();
    if uncertain > 0 {
        output["uncertain"] = uncertain.into();
    }
    output
}

fn cmd_view(session_id: &str, last: Option<usize>, pretty: bool) -> Result<(), String> {
    let (resolved_id, provider) = resolve_session_reference_lightweight(session_id)?;
    let mut conversation =
        session::conversation::get_conversation_data_for_provider(&resolved_id, provider)?;

    if let Some(n) = last {
        let len = conversation.messages.len();
        if n < len {
            conversation.messages = conversation.messages.split_off(len - n);
        }
    }

    for msg in &mut conversation.messages {
        msg.content = strip_system_tags(&msg.content);
    }

    print_json(&conversation, pretty)
}

fn cmd_history(limit: Option<usize>, pretty: bool) -> Result<(), String> {
    let entries = session::get_history()?;

    let enriched: Vec<serde_json::Value> = entries
        .into_iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(enrich_history_entry)
        .collect();

    print_json(&enriched, pretty)
}

fn cmd_search(
    query: &str,
    project_filter: Option<&str>,
    limit: usize,
    case_sensitive: bool,
    whole_word: bool,
    pretty: bool,
) -> Result<(), String> {
    if query.trim().is_empty() {
        return Err("Search query cannot be empty".to_string());
    }
    let home_dir = dirs::home_dir().ok_or("Failed to get home directory")?;
    let output = cmd_search_output(
        &home_dir,
        query,
        project_filter,
        limit,
        case_sensitive,
        whole_word,
    )?;
    print_json(&output, pretty)
}

fn cmd_search_output(
    home_dir: &std::path::Path,
    query: &str,
    project_filter: Option<&str>,
    limit: usize,
    case_sensitive: bool,
    whole_word: bool,
) -> Result<serde_json::Value, String> {
    if query.trim().is_empty() {
        return Err("Search query cannot be empty".to_string());
    }
    let hits = session::history::deep_search_under(home_dir, query, case_sensitive, whole_word)?;

    let enriched: Vec<serde_json::Value> = hits
        .into_iter()
        .map(enrich_search_hit)
        .filter(|hit| search_hit_matches_project(hit, project_filter))
        .take(limit)
        .collect();

    let output = serde_json::json!({
        "query": query,
        "hits": enriched,
        "truncated": enriched.len() == limit,
    });
    Ok(output)
}

const SELF_NEEDS_CLAUDE: &str =
    "self finds the calling Claude Code session: include claudeCode in --provider";

/// Identify the calling agent's own session by walking up the PID tree
/// to find a parent claude process, then matching it to an active session.
fn cmd_self(pretty: bool, detect: &DetectArgs) -> Result<(), String> {
    // `self` finds the calling Claude Code session; without Claude Code in
    // the filter it would scan Claude processes for nothing.
    let filter = detect.filter();
    if !filter.includes(session::SessionProvider::ClaudeCode) {
        return Err(SELF_NEEDS_CLAUDE.to_string());
    }
    let my_pid = std::process::id();

    // Walk up the process tree to find a claude ancestor
    let claude_pid = find_claude_ancestor(my_pid)
        .ok_or("No claude parent process found — this command must be called from within a Claude Code session")?;

    // Find the matching session
    let (sessions, _) = session::enrichment::detect_and_enrich_sessions_for(filter)?;
    let session = sessions
        .into_iter()
        .find(|s| s.pid == claude_pid)
        .ok_or(format!(
            "Found claude process (PID {}) but no matching session",
            claude_pid
        ))?;

    let output = full_session(session);
    print_json(&output, pretty)
}

/// Walk up the process tree from `pid` to find the nearest ancestor that is a claude process.
fn find_claude_ancestor(start_pid: u32) -> Option<u32> {
    use sysinfo::System;

    let mut sys = System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);

    let mut current_pid = sysinfo::Pid::from_u32(start_pid);

    // Walk up at most 20 levels to avoid infinite loops
    for _ in 0..20 {
        let process = sys.process(current_pid)?;
        let parent_pid = process.parent()?;
        let parent = sys.process(parent_pid)?;

        let exe_name = parent
            .exe()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("");

        // Check if parent is a claude process
        if exe_name == "claude" || exe_name.starts_with("claude-") {
            return Some(parent_pid.as_u32());
        }

        // Also check command line for "claude" (handles node-based claude)
        let cmd = parent.cmd();
        if cmd.iter().any(|arg| {
            let s = arg.to_string_lossy();
            s.ends_with("/claude") || s.ends_with("\\claude") || s == "claude"
        }) {
            return Some(parent_pid.as_u32());
        }

        current_pid = parent_pid;
    }

    None
}

fn cmd_stop(target: &str, pretty: bool) -> Result<(), String> {
    if target.is_empty() {
        return Err("stop target required (PID or worker session id/prefix)".to_string());
    }

    // If target parses as u32, treat as PID (regular Claude session stop).
    // Only a pid detection reports for a stoppable Claude Code session is
    // signalled, and only while it is still the process detection saw.
    if let Ok(pid) = target.parse::<u32>() {
        crate::actions::stop_session_by_pid(
            pid,
            || {
                session::create_session_source()
                    .detect()
                    .map(|(detected, _)| detected)
                    .map_err(|e| format!("Failed to detect sessions: {e}"))
            },
            crate::actions::process_start_secs,
        )?;
        let output = serde_json::json!({
            "stopped": true,
            "pid": pid,
        });
        return print_json(&output, pretty);
    }

    Err(format!(
        "invalid stop target '{}': expected a numeric PID",
        target
    ))
}

/// One poll of live sessions as `watch`/`wait` snapshots, keyed by the
/// provider-scoped key so a Codex/Cursor session never overwrites a Claude
/// session with the same opaque id.
fn poll_sessions(
    project_filter: Option<&str>,
    providers: session::ProviderFilter,
) -> Option<(Vec<watch::Snapshot>, Vec<session::enrichment::Session>)> {
    let (sessions, _) = session::enrichment::detect_and_enrich_sessions_for(providers).ok()?;
    let sessions: Vec<_> = sessions
        .into_iter()
        .filter(|s| project_filter.is_none_or(|f| s.project_path.contains(f)))
        .collect();
    let snapshots = sessions
        .iter()
        .map(|s| watch::Snapshot {
            key: s.session_key.clone(),
            id: s.id.clone(),
            status: s.status.clone(),
            pending_tool: s.pending_tool_name.clone(),
            uncertain: s.is_uncertain(),
            last_certain: None,
        })
        .collect();
    Some((snapshots, sessions))
}

/// The event line for `change`, with the live session payload when it exists.
fn change_line(
    change: &watch::Change,
    sessions: &[session::enrichment::Session],
    compact: bool,
) -> serde_json::Value {
    let live = sessions.iter().find(|s| s.session_key == change.key);
    watch::event_json(
        change,
        live.map(|s| serde_json::json!(s.provider)),
        live.map(|s| {
            if compact {
                compact_session(s)
            } else {
                full_session(s.clone())
            }
        }),
        &chrono::Utc::now().to_rfc3339(),
    )
}

fn print_line(line: &serde_json::Value) {
    use std::io::Write;
    println!("{}", serde_json::to_string(line).unwrap_or_default());
    let _ = std::io::stdout().flush();
}

fn cmd_watch(
    interval_secs: u64,
    project_filter: Option<&str>,
    compact: bool,
    changes_only: bool,
    detect: &DetectArgs,
) -> Result<(), String> {
    let providers = detect.filter();
    let interval = std::time::Duration::from_secs(interval_secs);
    let mut prev = std::collections::HashMap::new();

    loop {
        if let Some((snapshots, sessions)) = poll_sessions(project_filter, providers) {
            for change in watch::diff_sessions(&mut prev, snapshots, !changes_only) {
                print_line(&change_line(&change, &sessions, compact));
            }
        }
        std::thread::sleep(interval);
    }
}

/// One read of the live sessions for `wait`:
/// the snapshots and the payloads their event lines take.
pub(crate) enum Poll<L> {
    Live(Vec<watch::Snapshot>, L),
    /// This read failed; a later one may work.
    Missed,
}

/// `c9watch wait`: returns the process exit code (see `watch::EXIT_*`).
///
/// Polls run on a background thread: one poll can take many seconds with
/// many sessions, and `--timeout` must still end the wait on time.
fn cmd_wait(
    reference: &str,
    until: watch::Until,
    timeout_secs: Option<u64>,
    interval_secs: u64,
    detect: &DetectArgs,
) -> Result<i32, String> {
    use std::sync::mpsc;
    use std::time::Duration;

    let interval = Duration::from_secs(interval_secs.max(1));
    let providers = detect.filter();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || loop {
        let poll = match poll_sessions(None, providers) {
            Some((snapshots, sessions)) => Poll::Live(snapshots, sessions),
            None => Poll::Missed,
        };
        if tx.send(poll).is_err() {
            return;
        }
        std::thread::sleep(interval);
    });
    wait_loop(reference, until, timeout_secs, rx, |change, sessions| {
        change_line(change, sessions, true)
    })
}

/// The `wait` loop over `polls`.
/// `line` makes the event line printed when the condition is met.
fn wait_loop<L>(
    reference: &str,
    until: watch::Until,
    timeout_secs: Option<u64>,
    polls: std::sync::mpsc::Receiver<Poll<L>>,
    line: impl Fn(&watch::Change, &L) -> serde_json::Value,
) -> Result<i32, String> {
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};

    let deadline = timeout_secs.map(|t| Instant::now() + Duration::from_secs(t));
    let mut key: Option<String> = None;
    let mut prev = std::collections::HashMap::new();
    loop {
        let poll = match deadline {
            Some(deadline) => {
                match polls.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(poll) => poll,
                    Err(RecvTimeoutError::Timeout) => return Ok(watch::EXIT_TIMEOUT),
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err("The session poller stopped".to_string())
                    }
                }
            }
            None => polls
                .recv()
                .map_err(|_| "The session poller stopped".to_string())?,
        };
        let (snapshots, payload) = match poll {
            Poll::Live(snapshots, payload) => (snapshots, payload),
            Poll::Missed if key.is_none() => {
                return Err("Failed to read the live sessions".to_string())
            }
            Poll::Missed => continue,
        };
        let target = match &key {
            Some(target) => target.clone(),
            None => match watch::resolve_live_session(reference, &snapshots) {
                Ok(target) => key.insert(target).clone(),
                Err(e) => {
                    eprintln!("{}", serde_json::json!({ "error": e }));
                    return Ok(watch::EXIT_NOT_FOUND);
                }
            },
        };
        let mine = snapshots.into_iter().filter(|s| s.key == target).collect();
        for change in watch::diff_sessions(&mut prev, mine, true) {
            if let Some(outcome) = watch::wait_outcome(until, &change) {
                print_line(&line(&change, &payload));
                return Ok(match outcome {
                    watch::WaitOutcome::Met => 0,
                    watch::WaitOutcome::EndedFirst => watch::EXIT_ENDED_FIRST,
                });
            }
        }
    }
}

fn cmd_tasks(session_id: &str, pretty: bool) -> Result<(), String> {
    let (resolved_id, provider) = resolve_session_reference_lightweight(session_id)?;
    if let Some(provider) = provider {
        if provider != session::SessionProvider::ClaudeCode {
            return Err(format!(
                "tasks are only available for Claude Code; '{}' belongs to {:?}",
                resolved_id, provider
            ));
        }
    }
    let tasks = read_session_tasks(&resolved_id)?;

    let output = serde_json::json!({
        "sessionId": resolved_id,
        "provider": provider.unwrap_or(session::SessionProvider::ClaudeCode),
        "tasks": tasks,
        "total": tasks.len(),
        "completed": tasks.iter().filter(|t| t.get("status").and_then(|s| s.as_str()) == Some("completed")).count(),
        "inProgress": tasks.iter().filter(|t| t.get("status").and_then(|s| s.as_str()) == Some("in_progress")).count(),
        "pending": tasks.iter().filter(|t| {
            let status = t.get("status").and_then(|s| s.as_str()).unwrap_or("");
            status != "completed" && status != "in_progress"
        }).count(),
    });
    print_json(&output, pretty)
}

pub(crate) use crate::session::tasks::read_session_tasks;

#[cfg(test)]
mod dispatch_tests {
    use super::*;
    /// Roadmap M2: `uncertain` counts sessions whose status c9watch cannot
    /// tell; omitted when 0, and they stay under `Connecting` in `byStatus`.
    #[test]
    fn status_counts_uncertain_sessions_only_when_there_are_some() {
        use crate::session::{Session, SessionStatus};
        let working = Session::fixture("a", SessionStatus::Working);
        let mut unsure = Session::fixture("b", SessionStatus::Working);
        crate::session::enrichment::mark_uncertain(&mut unsure, "test".into());
        let certain = super::status_json(&[&working]);
        assert!(certain.get("uncertain").is_none());
        let mixed = super::status_json(&[&working, &unsure]);
        assert_eq!(mixed["uncertain"], 1);
        assert_eq!(mixed["byStatus"]["Working"], 1);
        assert_eq!(mixed["byStatus"]["Connecting"], 1);
        assert_eq!(mixed["total"], 2);
    }

    use clap::CommandFactory;

    /// The app binary routes only allowlisted first arguments to the CLI.
    /// A subcommand missing from the list would launch the GUI instead.
    #[test]
    fn every_subcommand_routes_to_the_cli() {
        for sub in Cli::command().get_subcommands() {
            let name = sub.get_name();
            assert!(
                is_cli_invocation(name),
                "`c9watch {name}` would launch the GUI: add it to CLI_COMMANDS"
            );
        }
    }

    #[test]
    fn wait_routes_to_the_cli_and_the_gui_still_launches_without_args() {
        assert!(is_cli_invocation("wait"));
        assert!(is_cli_invocation("--version"));
        assert!(!is_cli_invocation("--some-tauri-flag"));
        assert!(!is_cli_invocation(""));
    }

    #[test]
    fn removed_pm_commands_get_a_cli_error_not_the_gui() {
        for name in ["workers", "inbox", "adopt", "daemon"] {
            assert!(is_cli_invocation(name), "{}", name);
            assert!(Cli::try_parse_from(["c9watch", name]).is_err(), "{}", name);
        }
    }

    #[test]
    fn wait_parses_its_arguments() {
        let cli = Cli::try_parse_from([
            "c9watch",
            "wait",
            "abc",
            "--until",
            "needs-input",
            "--timeout",
            "5",
        ])
        .unwrap();
        let Commands::Wait {
            session_id,
            until,
            timeout,
            interval,
            ..
        } = cli.command
        else {
            panic!("not a wait command");
        };
        assert_eq!(session_id, "abc");
        assert_eq!(until, watch::Until::NeedsInput);
        assert_eq!(timeout, Some(5));
        assert_eq!(interval, 2);
        assert!(Cli::try_parse_from(["c9watch", "wait", "abc"]).is_err());
        assert!(Cli::try_parse_from(["c9watch", "watch", "--json"]).is_ok());
    }

    #[test]
    fn activity_parses_its_arguments() {
        let cli = Cli::try_parse_from(["c9watch", "activity", "codex:abc"]).unwrap();
        let Commands::Activity {
            session_id,
            compact,
        } = cli.command
        else {
            panic!("not an activity command");
        };
        assert_eq!(session_id, "codex:abc");
        assert!(!compact);
        assert!(!cli.pretty);

        let cli =
            Cli::try_parse_from(["c9watch", "activity", "abc", "--compact", "--pretty"]).unwrap();
        assert!(cli.pretty);
        assert!(matches!(
            cli.command,
            Commands::Activity { compact: true, .. }
        ));

        assert!(is_cli_invocation("activity"));
        // The session is required, and there is no detection filter.
        assert!(Cli::try_parse_from(["c9watch", "activity"]).is_err());
        let with_provider = ["c9watch", "activity", "abc", "--provider", "codex"];
        assert!(Cli::try_parse_from(with_provider).is_err());
    }

    fn detect_of(args: &[&str]) -> DetectArgs {
        match Cli::try_parse_from(args).unwrap().command {
            Commands::List { detect, .. }
            | Commands::Status { detect, .. }
            | Commands::SelfId { detect }
            | Commands::Watch { detect, .. }
            | Commands::Wait { detect, .. } => detect,
            _ => panic!("{args:?} is not a detection command"),
        }
    }

    #[test]
    fn provider_is_on_every_detection_command() {
        use session::SessionProvider::Codex;
        let commands: [&[&str]; 5] = [
            &["c9watch", "list", "--provider", "codex"],
            &["c9watch", "status", "--provider", "codex"],
            &["c9watch", "self", "--provider", "codex"],
            &["c9watch", "watch", "--provider", "codex"],
            &[
                "c9watch",
                "wait",
                "abc",
                "--until",
                "done",
                "--provider",
                "codex",
            ],
        ];
        for args in commands {
            assert_eq!(detect_of(args).providers, [Codex], "{args:?}");
        }
        let view = ["c9watch", "view", "abc", "--provider", "codex"];
        assert!(Cli::try_parse_from(view).is_err());
    }

    #[test]
    fn provider_repeats_and_takes_commas() {
        use session::SessionProvider::{ClaudeCode, Codex, Cursor, Opencode, Pi};
        let repeated = detect_of(&[
            "c9watch",
            "list",
            "--provider",
            "claudeCode",
            "--provider",
            "codex",
        ]);
        assert_eq!(repeated.providers, [ClaudeCode, Codex]);
        let commas = detect_of(&["c9watch", "watch", "--provider", "cursor,pi,opencode"]);
        assert_eq!(commas.providers, [Cursor, Pi, Opencode]);
        let filter = commas.filter();
        assert!(filter.includes(Pi) && !filter.includes(ClaudeCode) && !filter.includes(Codex));
    }

    /// `self --provider` without claudeCode fails before it reads any
    /// process, instead of scanning Claude Code for a session it drops.
    #[test]
    fn self_without_claude_code_is_an_error() {
        let detect = detect_of(&["c9watch", "self", "--provider", "codex"]);
        assert_eq!(cmd_self(false, &detect), Err(SELF_NEEDS_CLAUDE.to_string()));
    }

    #[test]
    fn no_provider_flag_detects_every_provider() {
        let detect = detect_of(&["c9watch", "list"]);
        assert!(detect.providers.is_empty());
        assert_eq!(detect.filter(), session::ProviderFilter::ALL);
    }

    #[test]
    fn unknown_provider_is_an_error_that_lists_the_valid_ones() {
        for args in [
            ["c9watch", "list", "--provider", "claude"],
            ["c9watch", "list", "--provider", "codex,gemini"],
        ] {
            let err = Cli::try_parse_from(args)
                .err()
                .expect("unknown provider parsed");
            let text = err.to_string();
            assert!(
                text.contains("claudeCode, codex, cursor, pi, opencode"),
                "{text}"
            );
        }
    }

    /// A release CLI (`--features cli`) has no engine commands (v3.1 M-a).
    #[test]
    fn cli_build_has_no_engine_commands() {
        for name in ["engine", "export", "task", "integration", "api", "spawn"] {
            assert!(
                !CLI_COMMANDS.contains(&name),
                "{name} in a non-engine build"
            );
            assert!(Cli::try_parse_from(["c9watch", name]).is_err());
            // Clap reports the unknown command; the GUI does not launch.
            assert!(is_cli_invocation(name), "{name} would launch the GUI");
        }
    }

    /// Every help page: the top level and each subcommand.
    fn help_pages() -> Vec<(String, String)> {
        let mut root = Cli::command();
        let mut pages = vec![("c9watch".to_string(), root.render_long_help().to_string())];
        for sub in root.get_subcommands_mut() {
            let name = sub.get_name().to_string();
            pages.push((name, sub.render_long_help().to_string()));
        }
        pages
    }

    /// `--help` names every provider and no stale wording (roadmap M1).
    #[test]
    fn help_names_every_provider_and_current_statuses() {
        let pages = help_pages();
        let top = &pages[0].1;
        for provider in session::SessionProvider::ALL {
            let label = provider.label();
            assert!(top.contains(label), "top-level help lacks {label}:\n{top}");
        }
        // Split so this file itself never holds the phrase: the roadmap's
        // M1 check greps the whole file for it.
        let claude_only = concat!("Claude Code", " sessions");
        for (name, text) in &pages {
            for stale in [claude_only, "NeedsPermission"] {
                assert!(!text.contains(stale), "{name} help says {stale:?}");
            }
        }
        // `list --status` names exactly the serialized status values.
        let list = &pages.iter().find(|(n, _)| n == "list").expect("list").1;
        for status in [
            session::SessionStatus::Working,
            session::SessionStatus::NeedsAttention,
            session::SessionStatus::WaitingForInput,
            session::SessionStatus::Connecting,
        ] {
            let value = serde_json::to_string(&status).expect("status");
            let value = value.trim_matches('"');
            assert!(list.contains(value), "list help lacks {value}:\n{list}");
        }
    }
}
