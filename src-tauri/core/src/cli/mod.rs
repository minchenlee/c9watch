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
pub mod contract;
mod cost;
mod groups;
mod index;
pub mod live;
mod report;
mod review;
mod session_actions;
pub(crate) mod session_json;
mod session_ref;
mod tree;
mod usage;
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
    "review",
    "usage",
    "open",
    "rename",
    "tree",
    "cost",
    "schema",
    "index",
    "doctor",
    "usage-bridge",
    "hooks",
    "report",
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

/// Whether `first` (the first argument) is a known CLI command or flag.
pub fn is_cli_invocation(first: &str) -> bool {
    CLI_COMMANDS.contains(&first)
        || RESERVED_ENGINE_COMMANDS.contains(&first)
        || matches!(first, "--help" | "-h" | "--version" | "-V" | "--pretty")
}

/// Whether a GUI build opens the desktop app for these arguments: only with
/// no argument, or when the first argument starts with `-` and is not a CLI
/// flag (macOS has passed `-psn_…` process serial numbers to apps).
///
/// Any other first argument is a command. An unknown one is a usage error
/// with a non-zero exit code (contract v1), so a script with a typo does not
/// get the app.
pub fn launches_gui(first: Option<&std::ffi::OsStr>) -> bool {
    match first {
        None => true,
        Some(first) => {
            let first = first.to_string_lossy();
            first.starts_with('-') && !is_cli_invocation(&first)
        }
    }
}

/// What the `c9watch` binary does with its arguments.
pub enum Entry {
    /// Open the desktop app. Only returned when a GUI is available.
    Gui,
    /// Run this CLI command.
    Run(Cli),
    /// Print this and exit with its code: help and `--version` (exit 0), or
    /// a usage error such as an unknown subcommand (exit 2).
    Exit(clap::Error),
}

impl Entry {
    /// Whether `main` should make `claude` reachable through `PATH` first
    /// ([`crate::claude_path::ensure_claude_on_path`], which may run
    /// `claude --version`). Everything does except `report`: it runs as a
    /// harness hook on every event, spawns no program and reads no `PATH`
    /// (its `--install` writes the running executable's own path).
    pub fn needs_claude_path(&self) -> bool {
        !matches!(
            self,
            Entry::Run(Cli {
                command: Commands::Report(_),
                ..
            })
        )
    }

    /// Whether this run may keep what it works out for the next one, in
    /// the app's data folder: the `claude --version` it checked, and for
    /// the session list what it read from the transcripts
    /// ([`crate::session::scan_store`]). The app does, and so do the
    /// commands people and scripts run over and over. The others stay as
    /// they were: `doctor` and `activity` write nothing at all.
    pub fn keeps_state(&self) -> bool {
        match self {
            Entry::Gui => true,
            Entry::Run(cli) => cli.command.keeps_state(),
            Entry::Exit(_) => false,
        }
    }
}

impl Commands {
    fn keeps_state(&self) -> bool {
        matches!(
            self,
            Commands::List { .. }
                | Commands::Status { .. }
                | Commands::Tree { .. }
                | Commands::History { .. }
                | Commands::Cost { .. }
                | Commands::Search { .. }
                | Commands::Review { .. }
        )
    }
}

/// Decides between the app and the CLI and parses the CLI arguments.
/// `args` includes the program name, as `std::env::args_os()` gives it.
/// `main` calls this; it starts nothing itself.
pub fn entry<I, T>(args: I, gui_available: bool) -> Entry
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString>,
{
    let args: Vec<std::ffi::OsString> = args.into_iter().map(Into::into).collect();
    if gui_available && launches_gui(args.get(1).map(|a| a.as_os_str())) {
        return Entry::Gui;
    }
    match Cli::try_parse_from(&args) {
        Ok(cli) => {
            live::remember_args(&args);
            Entry::Run(cli)
        }
        Err(error) => Entry::Exit(error),
    }
}

#[derive(Parser)]
#[command(
    name = "c9watch",
    about = crate::harness::cli_about(),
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
    // The help lists every key of the harness registry.
    #[arg(
        help = crate::harness::provider_flag_help(),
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
    /// Report a session's status from a harness hook you add yourself (opt-in)
    ///
    /// `--from codex|cursor|grok` reads one hook event on stdin. The flag form
    /// (`--source --session --state`) is for harnesses c9watch has no
    /// adapter for; `list` shows those sessions. Prints nothing; never
    /// answers a permission. `--install codex` / `--uninstall codex` add or
    /// remove the Codex hook lines, only when you run them. See docs/report.md.
    Report(report::ReportArgs),
    /// List all active sessions of every provider
    List {
        /// Filter by project path (substring match)
        #[arg(long)]
        project: Option<String>,

        /// Filter by session status: Working, NeedsAttention, WaitingForInput or
        /// Connecting (case-insensitive)
        #[arg(long, value_parser = parse_status_filter)]
        status: Option<String>,

        /// Compact output: identity, status and provider fields, without the
        /// conversation text (see docs/cli.md)
        #[arg(long)]
        compact: bool,

        /// Also print `groups`: the sessions by git repository (`project`,
        /// worktrees roll up into their repository) or by tree of related
        /// sessions (`tree`)
        #[arg(long, value_enum)]
        group: Option<groups::GroupBy>,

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
        #[arg(short = 'n', long, conflicts_with = "subagent")]
        last: Option<usize>,

        /// Print one subagent of the session instead: its prompt, result
        /// and totals (Claude Code; the id is the `id` of its node in
        /// `c9watch tree`, the Agent call's tool_use id)
        #[arg(long, value_name = "ID")]
        subagent: Option<String>,
    },

    // The help names the providers with History (their adapters say).
    #[command(about = crate::harness::help_with_providers(
        "List past sessions from history",
        |c| c.history
    ))]
    History {
        /// Maximum number of entries to show
        #[arg(short = 'n', long)]
        limit: Option<usize>,

        /// Print `{"schema": 1, "items": [...]}` instead of the bare array
        #[arg(long)]
        envelope: bool,
    },

    #[command(about = crate::harness::help_with_providers(
        "Search past sessions by query string",
        |c| c.history
    ))]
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

    /// Stop a Claude Code session by PID or session key (other providers cannot be stopped)
    Stop {
        /// The session's PID, or its key `claudeCode:<session-id>`, as `list` reports them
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
        alerts: watch::AlertArgs,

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

        /// Wait for the session and every session and subagent under it
        /// (see `c9watch tree`); with `--until done` or `--until ended` only
        #[arg(long)]
        children: bool,

        #[command(flatten)]
        detect: DetectArgs,
    },

    /// Show which sessions and subagents started which, as one JSON tree
    ///
    /// Prints one JSON object with `schema: 1` and `roots`: Claude Code
    /// subagents and agent-team teammates under their lead, Codex threads
    /// under their parent thread (see docs/cli.md).
    Tree {
        /// Compact session objects, without subagent descriptions
        #[arg(long)]
        compact: bool,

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

        /// Keep only the events at or after this time and add `window`,
        /// their totals ("what happened while you were away"). An RFC 3339
        /// time, Unix milliseconds, or an age such as `30m`, `2h`, `1d`
        #[arg(long, value_name = "TIME", value_parser = activity::parse_since)]
        since: Option<activity::Since>,
    },

    /// Show the subscription limits (5-hour and weekly windows) of Claude
    /// Code, Codex and Cursor, as the app's usage bar does
    ///
    /// Prints one JSON object with `schema: 1` and `providers`. Claude Code
    /// needs `c9watch usage-bridge --install`; Codex is asked through
    /// `codex app-server`; Cursor's limits come from Cursor's dashboard
    /// endpoint with the sign-in Cursor keeps on this machine.
    Usage,

    /// Focus the terminal, pane or editor a live session runs in (the
    /// app's Open)
    Open {
        /// The session's PID, key (`provider:id`), id or unique id prefix
        session_id: String,
    },

    /// Give a Claude Code session a title (the app's rename); works on
    /// past sessions too
    Rename {
        /// Session key (`claudeCode:id`), session ID, or unique prefix
        session_id: String,
        /// The new title (one line)
        name: String,
    },

    /// Review what a session did before you trust it (Claude Code and Codex)
    ///
    /// With a session: its review card, one JSON object with `schema: 1`:
    /// a verdict, rule-based flags (claimed success after a failing run,
    /// a file changed outside the project, a command that rewrites git
    /// history), the files changed, the commands run and a facts row.
    /// Without one: the sessions to review and the ones reviewed.
    Review {
        /// Session key (`provider:id`), session ID, or unique prefix
        session_id: Option<String>,

        /// Mark the session reviewed (writes reviewed.json in the data folder)
        #[arg(long, requires = "session_id", conflicts_with = "unmark")]
        mark: bool,

        /// Take the reviewed mark off the session
        #[arg(long, requires = "session_id")]
        unmark: bool,

        /// Queue: sessions whose last record is this many hours old or newer
        #[arg(long, default_value_t = review::DEFAULT_SINCE_HOURS)]
        since_hours: u32,

        /// Print what the session changed in its git repository instead of
        /// the card: the diff of each file against the commit before the
        /// session (`schema: 1`, docs/schema/review.schema.json)
        #[arg(long, requires = "session_id", conflicts_with_all = ["mark", "unmark"])]
        changes: bool,

        /// With --changes: compare with this commit id instead
        #[arg(long, requires = "changes")]
        base: Option<String>,

        /// Print the cards of every session in the session's tree (the
        /// sessions it launched, messaged or spawned, and the one that
        /// started it), root first, with a summary
        #[arg(long, requires = "session_id", conflicts_with_all = ["mark", "unmark", "changes"])]
        tree: bool,
    },

    #[command(
        name = "cost",
        about = crate::harness::help_with_providers("Query session cost data", |c| c.cost)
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
        /// With --daily or --weekly: print `{"schema": 1, "items": [...]}` instead of the bare array
        #[arg(long)]
        envelope: bool,
    },

    /// Print the JSON Schema of a command's output (contract v1, docs/cli-contract.md)
    Schema {
        /// A command name, or `error` for the error object on stderr
        #[arg(value_parser = clap::builder::PossibleValuesParser::new(contract::schema_names()))]
        command: String,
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
    // The running app answers the session-list commands from its warm
    // detector; without one the command detects on its own below.
    if let Some(answered) = live::ask_app(&cli.command) {
        println!("{answered}");
        return;
    }
    if cli.command.keeps_state() {
        if let Some(path) = crate::session::scan_store::default_path() {
            crate::session::scan_store::enable(path);
        }
    }

    let result = match cli.command {
        Commands::UsageBridge {
            install,
            passthrough,
        } => crate::claude_usage::run(install, passthrough),
        Commands::Hooks { install, uninstall } => crate::claude_hooks::run(install, uninstall),
        Commands::Report(args) => report::cmd_report(args),
        Commands::List {
            project,
            status,
            compact,
            group,
            detect,
        } => cmd_list(
            project.as_deref(),
            status.as_deref(),
            compact,
            group,
            cli.pretty,
            &detect,
        ),
        Commands::Status { project, detect } => cmd_status(project.as_deref(), cli.pretty, &detect),
        Commands::View {
            session_id,
            last,
            subagent,
        } => match subagent {
            Some(subagent) => cmd_view_subagent(&session_id, &subagent, cli.pretty),
            None => cmd_view(&session_id, last, cli.pretty),
        },
        Commands::History { limit, envelope } => cmd_history(limit, envelope, cli.pretty),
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
            alerts,
            detect,
        } => alerts.rules().and_then(|rules| {
            cmd_watch(
                interval,
                project.as_deref(),
                compact,
                changes_only,
                &rules,
                &detect,
            )
        }),
        Commands::Wait {
            session_id,
            until,
            timeout,
            interval,
            children,
            detect,
        } => match if children {
            tree::cmd_wait_children(&session_id, until, timeout, interval, &detect)
        } else {
            cmd_wait(&session_id, until, timeout, interval, &detect)
        } {
            Ok(0) => Ok(()),
            Ok(code) => process::exit(code),
            Err(e) => Err(e),
        },
        Commands::Tree { compact, detect } => tree::cmd_tree(compact, cli.pretty, &detect),
        Commands::Tasks { session_id } => cmd_tasks(&session_id, cli.pretty),
        Commands::Activity {
            session_id,
            compact,
            since,
        } => cmd_activity(&session_id, compact, since, cli.pretty),
        Commands::Usage => usage::cmd_usage(cli.pretty),
        Commands::Open { session_id } => session_actions::cmd_open(&session_id, cli.pretty),
        Commands::Rename { session_id, name } => {
            session_actions::cmd_rename(&session_id, &name, cli.pretty)
        }
        Commands::Review {
            session_id,
            mark,
            unmark,
            since_hours,
            changes,
            base,
            tree,
        } => {
            if tree {
                review::cmd_review_tree(session_id.as_deref().unwrap_or_default(), cli.pretty)
            } else if changes {
                review::cmd_review_changes(
                    session_id.as_deref().unwrap_or_default(),
                    base.as_deref(),
                    cli.pretty,
                )
            } else {
                review::cmd_review(session_id.as_deref(), mark, unmark, since_hours, cli.pretty)
            }
        }
        Commands::Cost {
            daily,
            weekly,
            project,
            since,
            sort,
            sort_dir,
            session,
            session_prefix,
            envelope,
        } => cmd_cost(
            daily,
            weekly,
            project.as_deref(),
            since.as_deref(),
            sort,
            sort_dir,
            session.as_deref(),
            session_prefix.as_deref(),
            envelope,
            cli.pretty,
        ),
        Commands::Schema { command } => contract::cmd_schema(&command),
        Commands::Index { command } => cmd_index(command, cli.pretty),
        Commands::Doctor => crate::harness::doctor::doctor()
            .and_then(|r| print_json(&contract::versioned(&r), cli.pretty)),
    };
    crate::session::scan_store::save();

    if let Err(e) = result {
        let err = serde_json::json!({ "error": e });
        eprintln!("{}", serde_json::to_string(&err).unwrap_or(e));
        process::exit(1);
    }
}

pub fn print_json(value: &impl serde::Serialize, pretty: bool) -> Result<(), String> {
    println!("{}", json_text(value, pretty)?);
    Ok(())
}

/// What [`print_json`] prints, without the line end.
pub(crate) fn json_text(value: &impl serde::Serialize, pretty: bool) -> Result<String, String> {
    if pretty {
        serde_json::to_string_pretty(value)
    } else {
        serde_json::to_string(value)
    }
    .map_err(|e| format!("Failed to serialize output: {}", e))
}

// ── Commands ────────────────────────────────────────────────────────

fn cmd_list(
    project_filter: Option<&str>,
    status_filter: Option<&str>,
    compact: bool,
    group: Option<groups::GroupBy>,
    pretty: bool,
    detect: &DetectArgs,
) -> Result<(), String> {
    let (sessions, diagnostics) =
        session::enrichment::detect_and_enrich_sessions_for(detect.filter())?;
    let output = list_value(
        sessions,
        diagnostics,
        project_filter,
        status_filter,
        compact,
        group,
    );
    print_json(&output, pretty)
}

/// What `list` prints for these sessions.
pub(crate) fn list_value(
    sessions: Vec<session::enrichment::Session>,
    diagnostics: session::DetectionDiagnostics,
    project_filter: Option<&str>,
    status_filter: Option<&str>,
    compact: bool,
    group: Option<groups::GroupBy>,
) -> serde_json::Value {
    let index_path = session::local_index::default_index_path();
    list_output_grouped(
        sessions,
        diagnostics,
        project_filter,
        status_filter,
        compact,
        group,
        index_path.as_deref(),
    )
}

/// `list_output`, with `groupBy` and `groups` when `group` is given.
pub(crate) fn list_output_grouped(
    sessions: Vec<session::enrichment::Session>,
    diagnostics: session::DetectionDiagnostics,
    project_filter: Option<&str>,
    status_filter: Option<&str>,
    compact: bool,
    group: Option<groups::GroupBy>,
    index_path: Option<&std::path::Path>,
) -> serde_json::Value {
    let Some(by) = group else {
        return list_output(
            sessions,
            diagnostics,
            project_filter,
            status_filter,
            compact,
        );
    };
    let kept: Vec<&session::enrichment::Session> = sessions
        .iter()
        .filter(|s| keep_listed(s, project_filter, status_filter))
        .collect();
    let grouped = groups::groups(&kept, by, index_path);
    let mut output = list_output(
        sessions.clone(),
        diagnostics,
        project_filter,
        status_filter,
        compact,
    );
    output["groupBy"] = serde_json::json!(by.as_str());
    output["groups"] = serde_json::json!(grouped);
    output
}

/// `list --project` matches the session's folder or its repository.
fn keep_listed(
    s: &session::enrichment::Session,
    project_filter: Option<&str>,
    status_filter: Option<&str>,
) -> bool {
    let project_ok = match project_filter {
        Some(filter) => {
            s.project_path.contains(filter)
                || s.repo_root.as_deref().is_some_and(|r| r.contains(filter))
        }
        None => true,
    };
    let status_ok = match status_filter {
        Some(filter) => {
            let status_str = serde_json::to_string(&s.status).unwrap_or_default();
            status_str.trim_matches('"').eq_ignore_ascii_case(filter)
        }
        None => true,
    };
    project_ok && status_ok
}

/// What `c9watch list` prints for `sessions` (the result of detection).
pub(crate) fn list_output(
    sessions: Vec<session::enrichment::Session>,
    diagnostics: session::DetectionDiagnostics,
    project_filter: Option<&str>,
    status_filter: Option<&str>,
    compact: bool,
) -> serde_json::Value {
    let sessions: Vec<serde_json::Value> = sessions
        .into_iter()
        .filter(|s| keep_listed(s, project_filter, status_filter))
        .map(|s| {
            if compact {
                compact_session(&s)
            } else {
                full_session(s)
            }
        })
        .collect();

    serde_json::json!({
        "schema": contract::OUTPUT_SCHEMA,
        "sessions": sessions,
        "diagnostics": diagnostics,
    })
}

fn cmd_status(
    project_filter: Option<&str>,
    pretty: bool,
    detect: &DetectArgs,
) -> Result<(), String> {
    let (sessions, _) = session::enrichment::detect_and_enrich_sessions_for(detect.filter())?;
    print_json(&status_value(&sessions, project_filter), pretty)
}

/// What `status` prints for these sessions.
pub(crate) fn status_value(
    sessions: &[session::Session],
    project_filter: Option<&str>,
) -> serde_json::Value {
    let filtered: Vec<_> = sessions
        .iter()
        .filter(|s| match project_filter {
            Some(filter) => s.project_path.contains(filter),
            None => true,
        })
        .collect();
    status_json(&filtered)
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
        "schema": contract::OUTPUT_SCHEMA,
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
    if report::is_reported_reference(session_id) {
        return Err(report::NO_CONVERSATION.into());
    }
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

    print_json(&contract::versioned(&conversation), pretty)
}

/// `view <session> --subagent <id>`: one subagent of a Claude Code session
/// (`session::get_subagent_transcript`, what the app's subagent panel
/// shows): its prompt, its result once it finished, and its totals.
fn cmd_view_subagent(session_id: &str, subagent_id: &str, pretty: bool) -> Result<(), String> {
    if report::is_reported_reference(session_id) {
        return Err(report::NO_CONVERSATION.into());
    }
    let (resolved_id, provider) = resolve_session_reference_lightweight(session_id)?;
    let output = subagent_output(&resolved_id, provider, subagent_id, |parent, id| {
        session::get_subagent_transcript(parent, id)
    })?;
    print_json(&output, pretty)
}

fn subagent_output(
    parent_id: &str,
    provider: Option<session::SessionProvider>,
    subagent_id: &str,
    read: impl FnOnce(&str, &str) -> Option<session::subagents::SubagentTranscript>,
) -> Result<serde_json::Value, String> {
    let provider = provider.unwrap_or(session::SessionProvider::ClaudeCode);
    if !session::adapters::capabilities(provider).subagent_calls {
        return Err(format!(
            "only Claude Code keeps subagent transcripts; this is a {} session",
            provider.label()
        ));
    }
    let mut transcript = read(parent_id, subagent_id).ok_or_else(|| {
        format!("Session {parent_id} has no subagent {subagent_id} (see `c9watch tree` for ids)")
    })?;
    transcript.prompt = strip_system_tags(&transcript.prompt);
    transcript.result = transcript.result.as_deref().map(strip_system_tags);
    Ok(serde_json::json!({
        "schema": contract::OUTPUT_SCHEMA,
        "sessionKey": session::SessionIdentity::new(provider, parent_id).key(),
        "subagent": transcript,
    }))
}

fn cmd_history(limit: Option<usize>, envelope: bool, pretty: bool) -> Result<(), String> {
    let entries = session::get_history()?;

    let enriched: Vec<serde_json::Value> = entries
        .into_iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(enrich_history_entry)
        .collect();

    contract::print_array(enriched, envelope, pretty)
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
        "schema": contract::OUTPUT_SCHEMA,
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
    print_json(&contract::versioned(&output), pretty)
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
    let output = stop_output(
        target,
        || {
            session::create_session_source()
                .detect()
                .map(|(detected, _)| detected)
                .map_err(|e| format!("Failed to detect sessions: {e}"))
        },
        crate::actions::process_start_secs,
        crate::actions::send_sigterm,
    )?;
    print_json(&output, pretty)
}

/// What `c9watch stop` was given.
#[derive(Debug, PartialEq)]
enum StopTarget {
    /// A PID, as `list` reports it (the form from before contract v1).
    Pid(u32),
    /// A Claude Code session key, `claudeCode:<session-id>`.
    Key(String),
}

const STOP_TARGET_HELP: &str = "a PID or a session key such as claudeCode:<session-id>";

/// Reads the target of `stop`. A key of another provider is refused here,
/// before any process is read: only a Claude Code session can be stopped.
/// The four status values `list --status` takes (contract v1).
const STATUS_VALUES: [&str; 4] = ["Working", "NeedsAttention", "WaitingForInput", "Connecting"];

/// `list --status`: one of the four status values, in any letter case.
/// Another value is a usage error (exit 2) instead of an empty list.
fn parse_status_filter(value: &str) -> Result<String, String> {
    STATUS_VALUES
        .iter()
        .find(|status| status.eq_ignore_ascii_case(value))
        .map(|status| status.to_string())
        .ok_or_else(|| {
            format!(
                "expected one of {} (any letter case)",
                STATUS_VALUES.join(", ")
            )
        })
}

fn parse_stop_target(target: &str) -> Result<StopTarget, String> {
    let target = target.trim();
    if target.is_empty() {
        return Err(format!("stop target required: {STOP_TARGET_HELP}"));
    }
    if let Ok(pid) = target.parse::<u32>() {
        return Ok(StopTarget::Pid(pid));
    }
    let Some((provider, id)) = target.split_once(':') else {
        return Err(format!(
            "invalid stop target '{target}': expected {STOP_TARGET_HELP}"
        ));
    };
    let provider = session::SessionProvider::parse_key(provider)?;
    // The wording names the one provider with stop today.
    if !session::adapters::capabilities(provider).stop {
        return Err(format!(
            "only a Claude Code session can be stopped; '{target}' is a {} session",
            provider.label()
        ));
    }
    if id.is_empty() {
        return Err(format!(
            "no session id after '{}:'; expected {STOP_TARGET_HELP}",
            provider.as_key()
        ));
    }
    Ok(StopTarget::Key(
        session::SessionIdentity::new(provider, id).key(),
    ))
}

/// Stops `target` and returns what `stop` prints. Only a session that
/// detection (`resolve`) reports as a stoppable Claude Code session is
/// signalled, and only while its process start time (`start_time_of`) is
/// the one detection saw.
fn stop_output(
    target: &str,
    resolve: impl FnOnce() -> Result<Vec<session::DetectedSession>, String>,
    start_time_of: impl Fn(u32) -> Option<u64>,
    signal: impl FnOnce(u32) -> Result<(), String>,
) -> Result<serde_json::Value, String> {
    match parse_stop_target(target)? {
        StopTarget::Pid(pid) => {
            crate::actions::stop_session_by_pid_with(pid, resolve, start_time_of, signal)?;
            Ok(serde_json::json!({
                "schema": contract::OUTPUT_SCHEMA,
                "stopped": true,
                "pid": pid,
            }))
        }
        StopTarget::Key(key) => {
            let pid = crate::actions::stop_session_by_key_with(
                &key,
                None,
                resolve,
                start_time_of,
                signal,
            )?;
            Ok(serde_json::json!({
                "schema": contract::OUTPUT_SCHEMA,
                "stopped": true,
                "pid": pid,
                "sessionKey": key,
            }))
        }
    }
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
    alert_rules: &session::alerts::AlertRules,
    detect: &DetectArgs,
) -> Result<(), String> {
    let providers = detect.filter();
    let interval = std::time::Duration::from_secs(interval_secs);
    let mut prev = std::collections::HashMap::new();
    // Alert rules come from the flags only; with none, nothing below runs
    // and the output is what it always was.
    let mut alert_state = session::alerts::AlertState::default();
    let costs = alert_rules
        .cost
        .then(watch::alert_cost_reader)
        .transpose()?;

    loop {
        if let Some((snapshots, sessions)) = poll_sessions(project_filter, providers) {
            for change in watch::diff_sessions(&mut prev, snapshots, !changes_only) {
                print_line(&change_line(&change, &sessions, compact));
            }
            if alert_rules.any() {
                let now = chrono::Utc::now();
                session::alerts::run_alert_poll(
                    &mut alert_state,
                    alert_rules,
                    &sessions,
                    costs.as_ref().and_then(|c| c.latest()).as_ref(),
                    now.timestamp_millis(),
                    |_, alert| print_line(&alert.event_json(&now.to_rfc3339())),
                );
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
        // The wording names the one provider with tasks today.
        if !session::adapters::capabilities(provider).tasks {
            return Err(format!(
                "tasks are only available for Claude Code; '{}' belongs to {:?}",
                resolved_id, provider
            ));
        }
    }
    // A reference no provider lists is the primary provider's (legacy ids).
    let adapter = provider.map_or_else(
        || session::adapters::registry().primary(),
        session::adapters::adapter,
    );
    let tasks = adapter.tasks(&resolved_id)?;

    let output = serde_json::json!({
        "schema": contract::OUTPUT_SCHEMA,
        "sessionId": resolved_id,
        "provider": adapter.provider(),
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

    /// A harness hook runs `report` on every event: it must not wait for
    /// `claude --version` (hundreds of ms, seconds with a hung shim). Every
    /// other entry keeps the `PATH` fix.
    #[test]
    fn only_report_skips_the_claude_path_fix() {
        for args in [
            &["c9watch", "report", "--from", "grok"][..],
            &["c9watch", "report", "--from", "codex"],
            &["c9watch", "--pretty", "report", "--from", "cursor"],
            &["c9watch", "report", "--install", "codex", "--dry-run"],
            &[
                "c9watch",
                "report",
                "--source",
                "x",
                "--session",
                "y",
                "--state",
                "idle",
            ],
        ] {
            assert!(
                !entry(args.iter().copied(), true).needs_claude_path(),
                "{args:?}"
            );
        }
        for args in [
            &["c9watch"][..],
            &["c9watch", "-psn_0_1"],
            &["c9watch", "list"],
            &["c9watch", "status"],
            &["c9watch", "watch", "--json"],
            &["c9watch", "--help"],
            &["c9watch", "report", "--help"],
            &["c9watch", "no-such-command"],
        ] {
            assert!(
                entry(args.iter().copied(), true).needs_claude_path(),
                "{args:?}"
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
            since,
        } = cli.command
        else {
            panic!("not an activity command");
        };
        assert_eq!(session_id, "codex:abc");
        assert!(!compact);
        assert!(since.is_none());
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
        assert!(Cli::try_parse_from(["c9watch", "activity", "abc", "--since", "2h"]).is_ok());
        assert!(Cli::try_parse_from(["c9watch", "activity", "abc", "--since", "soon"]).is_err());
    }

    #[test]
    fn view_subagent_prints_the_transcript_of_a_claude_code_subagent() {
        use session::subagents::{SubagentStatus, SubagentTranscript};
        let transcript = || SubagentTranscript {
            id: "toolu_1".into(),
            agent_type: "Explore".into(),
            description: "find the callers".into(),
            parent_session_id: "abc".into(),
            started_at: "2026-01-01T00:00:00.000Z".into(),
            completed_at: Some("2026-01-01T00:01:00.000Z".into()),
            status: SubagentStatus::Completed,
            prompt: "<system-reminder>x</system-reminder>look".into(),
            result: Some("found 3".into()),
            agent_id: Some("a1".into()),
            total_tokens: Some(1200),
            tool_uses: Some(4),
            duration_ms: Some(60000),
        };
        let out = subagent_output("abc", None, "toolu_1", |parent, id| {
            assert_eq!((parent, id), ("abc", "toolu_1"));
            Some(transcript())
        })
        .unwrap();
        assert_eq!(out["sessionKey"], "claudeCode:abc");
        assert_eq!(out["subagent"]["prompt"], "look");
        assert_eq!(out["subagent"]["status"], "completed");
        contract::tests::assert_valid("view", &out, "subagent_output");

        let missing = subagent_output("abc", None, "nope", |_, _| None).unwrap_err();
        assert!(missing.contains("no subagent nope"), "{missing}");
        let codex = subagent_output("abc", Some(session::SessionProvider::Codex), "t", |_, _| {
            panic!("must not read")
        })
        .unwrap_err();
        assert!(
            codex.contains("only Claude Code keeps subagent transcripts"),
            "{codex}"
        );
    }

    #[test]
    fn usage_open_and_rename_parse_their_arguments() {
        for name in ["usage", "open", "rename"] {
            assert!(is_cli_invocation(name), "{name}");
        }
        assert!(matches!(
            Cli::try_parse_from(["c9watch", "usage"]).unwrap().command,
            Commands::Usage
        ));
        let Commands::Open { session_id } = Cli::try_parse_from(["c9watch", "open", "1234"])
            .unwrap()
            .command
        else {
            panic!("not open");
        };
        assert_eq!(session_id, "1234");
        assert!(Cli::try_parse_from(["c9watch", "open"]).is_err());
        let Commands::Rename { session_id, name } =
            Cli::try_parse_from(["c9watch", "rename", "claudeCode:abc", "Fix login"])
                .unwrap()
                .command
        else {
            panic!("not rename");
        };
        assert_eq!(
            (session_id.as_str(), name.as_str()),
            ("claudeCode:abc", "Fix login")
        );
        assert!(Cli::try_parse_from(["c9watch", "rename", "abc"]).is_err());
        // `view --subagent` takes an id and does not mix with --last.
        assert!(Cli::try_parse_from(["c9watch", "view", "abc", "--subagent", "toolu_1"]).is_ok());
        assert!(
            Cli::try_parse_from(["c9watch", "view", "abc", "--subagent", "t", "-n", "2"]).is_err()
        );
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

    // ── Entry: app or CLI (contract v1) ─────────────────────────────

    fn route(args: &[&str], gui: bool) -> Entry {
        entry(std::iter::once("c9watch").chain(args.iter().copied()), gui)
    }

    /// An unknown first argument is a usage error with a non-zero exit code
    /// in the GUI build too: it no longer opens the app. Checked through the
    /// entry function `main` calls; nothing is started.
    #[test]
    fn unknown_subcommand_exits_nonzero() {
        for args in [
            &["frobnicate"][..],
            &["lsit", "--compact"],
            &["List"],
            &[""],
            &["mail"],
        ] {
            for gui in [true, false] {
                match route(args, gui) {
                    Entry::Exit(error) => {
                        assert_ne!(error.exit_code(), 0, "{args:?} gui={gui}");
                        assert_eq!(
                            error.kind(),
                            clap::error::ErrorKind::InvalidSubcommand,
                            "{args:?} gui={gui}"
                        );
                    }
                    Entry::Gui => panic!("{args:?} opens the app (gui={gui})"),
                    Entry::Run(_) => panic!("{args:?} parsed as a command (gui={gui})"),
                }
            }
        }
    }

    #[test]
    fn the_app_opens_only_without_a_command() {
        assert!(matches!(route(&[], true), Entry::Gui));
        // macOS process serial number and other non-CLI flags.
        assert!(matches!(route(&["-psn_0_12345"], true), Entry::Gui));
        assert!(matches!(route(&["--some-tauri-flag"], true), Entry::Gui));
        // Without a GUI, no argument is a usage error (the old behaviour).
        match route(&[], false) {
            Entry::Exit(error) => assert_ne!(error.exit_code(), 0),
            _ => panic!("a CLI-only build with no argument must print the usage"),
        }
        for gui in [true, false] {
            assert!(matches!(route(&["list"], gui), Entry::Run(_)));
            assert!(matches!(route(&["--pretty", "status"], gui), Entry::Run(_)));
            assert!(matches!(route(&["schema", "list"], gui), Entry::Run(_)));
            for flag in ["--help", "--version", "help"] {
                match route(&[flag], gui) {
                    Entry::Exit(error) => assert_eq!(error.exit_code(), 0, "{flag}"),
                    _ => panic!("{flag} must print and exit"),
                }
            }
            // `--pretty` alone is a CLI flag without a command: a usage
            // error in the desktop build too (it used to open the app).
            match route(&["--pretty"], gui) {
                Entry::Exit(error) => assert_eq!(error.exit_code(), 2, "gui={gui}"),
                _ => panic!("--pretty alone must be a usage error (gui={gui})"),
            }
        }
    }

    // ── stop: PID or provider:id ───────────────────────────────────

    const STOP_ID: &str = "11111111-2222-3333-4444-555555555555";

    /// A Claude Code session detection reports as stoppable, started at 1000.
    fn claude_session(pid: u32) -> session::DetectedSession {
        session::DetectedSession {
            process_start_secs: Some(1_000),
            ..session::DetectedSession::with_legacy_defaults(
                pid,
                "/tmp".into(),
                "/tmp/proj".into(),
                Some(STOP_ID.to_string()),
                "proj".to_string(),
            )
        }
    }

    /// Runs `stop <target>` against `detected` with a recording signal. The
    /// process table reports `start` as every pid's start time.
    fn stop_with(
        target: &str,
        detected: Vec<session::DetectedSession>,
        start: u64,
    ) -> (Result<serde_json::Value, String>, Vec<u32>, bool) {
        let mut signalled = Vec::new();
        let mut resolved = false;
        let result = stop_output(
            target,
            || {
                resolved = true;
                Ok(detected)
            },
            |_| Some(start),
            |pid| {
                signalled.push(pid);
                Ok(())
            },
        );
        (result, signalled, resolved)
    }

    #[test]
    fn stop_by_pid_works_as_before() {
        let (result, signalled, _) = stop_with("4242", vec![claude_session(4242)], 1_000);
        assert_eq!(
            result,
            Ok(serde_json::json!({"schema": 1, "stopped": true, "pid": 4242}))
        );
        assert_eq!(signalled, [4242]);
    }

    #[test]
    fn stop_by_session_key_signals_the_detected_pid() {
        let key = format!("claudeCode:{STOP_ID}");
        let (result, signalled, _) = stop_with(&key, vec![claude_session(4242)], 1_000);
        assert_eq!(
            result,
            Ok(serde_json::json!({
                "schema": 1, "stopped": true, "pid": 4242, "sessionKey": key,
            }))
        );
        assert_eq!(signalled, [4242]);
        // Surrounding blanks are ignored, as for a PID.
        let (result, _, _) = stop_with(&format!(" {key} "), vec![claude_session(4242)], 1_000);
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn stop_refuses_another_provider_by_key_or_pid() {
        // By key: refused before any process is read.
        for provider in ["codex", "cursor", "pi", "opencode"] {
            let (result, signalled, resolved) = stop_with(
                &format!("{provider}:{STOP_ID}"),
                vec![claude_session(4242)],
                1_000,
            );
            let error = result.unwrap_err();
            assert!(
                error.starts_with("only a Claude Code session can be stopped"),
                "{error}"
            );
            assert!(signalled.is_empty() && !resolved, "{provider}");
        }
        // By PID or by a Claude Code key that detection reports for Codex.
        let mut codex = claude_session(5555);
        codex.provider = session::SessionProvider::Codex;
        for target in ["5555".to_string(), format!("claudeCode:{STOP_ID}")] {
            let (result, signalled, _) = stop_with(&target, vec![codex.clone()], 1_000);
            assert!(result.is_err(), "{target}");
            assert!(signalled.is_empty(), "{target}");
        }
    }

    /// Two live processes report the same session id (a resumed session
    /// still open twice). `list` shows one row for the key, so the key form
    /// signals neither and names both PIDs, whichever detection lists first.
    #[test]
    fn stop_by_key_refuses_a_key_two_processes_report() {
        let key = format!("claudeCode:{STOP_ID}");
        for detected in [
            vec![claude_session(4242), claude_session(5353)],
            vec![claude_session(5353), claude_session(4242)],
        ] {
            let first = detected[0].pid;
            let second = detected[1].pid;
            let (result, signalled, _) = stop_with(&key, detected, 1_000);
            assert_eq!(
                result,
                Err(format!(
                    "{key} matches 2 processes (PIDs {first}, {second}); \
                     not stopping any: stop one by PID"
                ))
            );
            assert!(signalled.is_empty());
        }
        // Each one can still be stopped by its PID.
        let (result, signalled, _) = stop_with(
            "5353",
            vec![claude_session(4242), claude_session(5353)],
            1_000,
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(signalled, [5353]);
    }

    /// The process detection saw has ended and its PID now belongs to
    /// another process (another start time): nothing is signalled.
    #[test]
    fn stop_refuses_a_reused_pid() {
        let key = format!("claudeCode:{STOP_ID}");
        for target in ["4242", key.as_str()] {
            let (result, signalled, _) = stop_with(target, vec![claude_session(4242)], 1_500);
            assert_eq!(
                result,
                Err("The process has changed since it was detected; not stopping it".to_string()),
                "{target}"
            );
            assert!(signalled.is_empty(), "{target}");
        }
    }

    #[test]
    fn stop_refuses_unknown_and_malformed_targets() {
        let other_key = "claudeCode:99999999-0000-0000-0000-000000000000";
        let not_stoppable = {
            let mut s = claude_session(4242);
            s.can_stop = false;
            s
        };
        // A prefix of the live session's key: `stop` takes no prefix.
        let prefix_key = format!("claudeCode:{}", &STOP_ID[..8]);
        let cases: [(&str, Vec<session::DetectedSession>); 8] = [
            (prefix_key.as_str(), vec![claude_session(4242)]),
            ("", vec![claude_session(4242)]),
            ("abc", vec![claude_session(4242)]),
            ("gemini:abc", vec![claude_session(4242)]),
            ("claudeCode:", vec![claude_session(4242)]),
            ("9999", vec![claude_session(4242)]),
            (other_key, vec![claude_session(4242)]),
            ("4242", vec![not_stoppable]),
        ];
        for (target, detected) in cases {
            let (result, signalled, _) = stop_with(target, detected, 1_000);
            assert!(result.is_err(), "{target:?}: {result:?}");
            assert!(signalled.is_empty(), "{target:?}");
        }
    }

    /// `list --status` takes the four status values in any letter case and
    /// refuses anything else as a usage error (exit 2) naming the four.
    #[test]
    fn list_status_takes_only_the_four_values() {
        let status_of =
            |value: &str| match Cli::try_parse_from(["c9watch", "list", "--status", value]) {
                Ok(Cli {
                    command: Commands::List { status, .. },
                    ..
                }) => Ok(status.unwrap()),
                Ok(_) => panic!("not list"),
                Err(error) => Err(error),
            };
        for status in [
            session::SessionStatus::Working,
            session::SessionStatus::NeedsAttention,
            session::SessionStatus::WaitingForInput,
            session::SessionStatus::Connecting,
        ] {
            let value = serde_json::to_value(&status).unwrap();
            let value = value.as_str().unwrap();
            let mixed: String = value
                .chars()
                .enumerate()
                .map(|(i, c)| {
                    if i % 2 == 0 {
                        c.to_ascii_lowercase()
                    } else {
                        c.to_ascii_uppercase()
                    }
                })
                .collect();
            for given in [
                value.to_string(),
                value.to_lowercase(),
                value.to_uppercase(),
                mixed,
            ] {
                assert_eq!(status_of(&given).unwrap(), value, "{given}");
            }
        }
        for bad in [
            "NeedsPermission",
            "idle",
            "",
            "Working ",
            "working,connecting",
        ] {
            let error = status_of(bad).unwrap_err();
            assert_eq!(error.exit_code(), 2, "{bad:?}");
            let text = error.to_string();
            for allowed in STATUS_VALUES {
                assert!(text.contains(allowed), "{bad:?}: {text}");
            }
        }
    }

    #[test]
    fn schema_takes_only_known_names() {
        for name in contract::schema_names() {
            let cli = Cli::try_parse_from(["c9watch", "schema", name]).unwrap();
            assert!(matches!(cli.command, Commands::Schema { .. }), "{name}");
        }
        assert!(Cli::try_parse_from(["c9watch", "schema", "nope"]).is_err());
        assert!(Cli::try_parse_from(["c9watch", "schema"]).is_err());
    }
}
