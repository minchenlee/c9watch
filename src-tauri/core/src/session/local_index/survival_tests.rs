//! End to end: what survives when a harness deletes its transcripts (M14).
//!
//! The Claude Code and Codex corpus homes are staged into one temp home, the
//! real import fills a temp index, then the harness cleanup is simulated
//! (transcripts, rollouts and the caches built from them are deleted) and
//! History, Cost and Activity are read again through the same public
//! functions the app and the CLI call. Temp directories only; the corpus
//! itself is never written.

use super::import::{run_import, ImportOptions, ImportReport};
use super::{index_path_in, LocalIndex};
use crate::session::activity::test_support::corpus_session_id;
use crate::session::activity::{session_activity_with_index, SessionActivity};
use crate::session::corpus_support;
use crate::session::cost::{get_cost_data_with_index, CostData, SessionCostRecord};
use crate::session::history::{get_history_with_index, HistoryEntry};
use crate::session::source::{SessionIdentity, SessionProvider};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Planted in the temp copies only: as the `display` of `history.jsonl`, as
/// prompt and assistant text, as command text and as subagent descriptions.
const SECRET: &str = "SECRET-SURVIVAL-MARKER-9f3e";
/// Planted as a `custom-title` record, which `/fork` fills with prompt text.
const TITLE_SECRET: &str = "TITLE-SURVIVAL-MARKER-c81a";

/// 2026-01-02T00:00:00Z: the mtime of every staged file, so no source is in
/// the quiet window. The corpus records are from 2026-01-01.
const OLD_MTIME_MS: i64 = 1_767_312_000_000;
/// 2026-06-01T00:00:00Z: the fixed clock of the first import, well inside
/// the default retention of the corpus records.
const NOW: i64 = 1_780_272_000_000;
const DAY: i64 = 24 * 60 * 60 * 1000;
/// 2026-01-01T00:07:23.914Z, the last prompt of the Claude Code sample.
const CLAUDE_HISTORY_MS: u64 = 1_767_226_043_914;
const PROJECT: &str = "/Users/dev/project";

/// Costs compare to within this: the Claude Code cost cache reads costs
/// back a few ULPs off (see `store::same_days`).
const COST_TOLERANCE: f64 = 1e-9;

struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    index_path: PathBuf,
    cost_cache: PathBuf,
}

impl Fixture {
    /// Both corpus homes staged into one temp home, the secret planted in
    /// the copies, a `history.jsonl` written for the Claude Code sample, and
    /// every file dated [`OLD_MTIME_MS`].
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let corpus_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
        let mut home = PathBuf::new();
        for provider in ["claude-code", "codex"] {
            home = corpus_support::stage_home(&corpus_root, provider, tmp.path());
        }
        let fx = Self {
            index_path: index_path_in(&tmp.path().join("data")),
            cost_cache: tmp.path().join("cost-cache.json"),
            home,
            _tmp: tmp,
        };
        for source in [fx.claude_transcript(), fx.codex_rollout()] {
            let text = fs::read_to_string(&source).unwrap();
            let planted = text
                .replace("redacted text", &format!("{SECRET} text"))
                .replace("redacted-command", &format!("{SECRET}-command"))
                .replace(
                    "\"description\":\"redacted\"",
                    &format!("\"description\":\"{SECRET} description\""),
                );
            assert_ne!(planted, text, "nothing planted in {}", source.display());
            fs::write(&source, planted).unwrap();
        }
        let mut transcript = fs::read_to_string(fx.claude_transcript()).unwrap();
        transcript.push_str(&format!(
            "{{\"type\":\"custom-title\",\"customTitle\":\"{TITLE_SECRET} (Fork)\",\
             \"sessionId\":\"{}\"}}\n",
            claude_id()
        ));
        fs::write(fx.claude_transcript(), transcript).unwrap();
        // The corpus has no History file: two prompts of the sample, typed
        // text in `display`.
        let history = [
            (1_767_225_612_032_u64, "first"),
            (CLAUDE_HISTORY_MS, "last"),
        ]
        .iter()
        .map(|(ms, which)| {
            format!(
                "{{\"display\":\"{SECRET} {which} prompt\",\"pastedContents\":{{}},\
                 \"timestamp\":{ms},\"project\":\"{PROJECT}\",\"sessionId\":\"{}\"}}\n",
                claude_id()
            )
        })
        .collect::<String>();
        fs::write(fx.home.join(".claude/history.jsonl"), history).unwrap();
        for file in files_under(&fx.home) {
            set_mtime(&file, OLD_MTIME_MS);
        }
        fx
    }

    fn claude_transcript(&self) -> PathBuf {
        self.home
            .join(".claude/projects/-Users-dev-project")
            .join(format!("{}.jsonl", claude_id()))
    }

    fn codex_rollout(&self) -> PathBuf {
        self.home.join(format!(
            ".codex/sessions/2026/01/01/rollout-2026-01-01T00-00-00-{}.jsonl",
            codex_id()
        ))
    }

    fn codex_archive_cache(&self) -> PathBuf {
        crate::session::codex_archive::default_cache_path(&self.home)
    }

    /// One import pass (both passes, no budget) with its own handle.
    fn import(&self, now: i64) -> ImportReport {
        let mut index = LocalIndex::open(&self.index_path).unwrap();
        run_import(
            &self.home,
            &self.cost_cache,
            &mut index,
            now,
            &ImportOptions::default(),
        )
        .unwrap()
    }

    /// Passes from the trusted clock up to `to`, until the trusted clock is
    /// `to`, as a machine running the app would make: at most 30 days
    /// apart (a single jump of months is not a plausible clock), each
    /// moving pruning at most 2 days (see `clock`). The report of the last
    /// pass, with `pruned` summed over all of them.
    fn import_stepping(&self, to: i64) -> ImportReport {
        let mut pruned = 0;
        loop {
            let anchor = LocalIndex::open_read_only(&self.index_path)
                .unwrap()
                .clock_anchor_ms()
                .unwrap()
                .unwrap();
            let at = to.min(anchor + super::clock::CLOCK_STEP_MS);
            let mut report = self.import(at);
            pruned += report.pruned;
            let anchor = LocalIndex::open_read_only(&self.index_path)
                .unwrap()
                .clock_anchor_ms()
                .unwrap();
            if anchor == Some(to) {
                report.pruned = pruned;
                return report;
            }
        }
    }

    /// What History, Cost and Activity show now, through the public read
    /// functions (each opens the index itself, read only).
    fn read(&self) -> Surfaces {
        let index = Some(self.index_path.as_path());
        let history = get_history_with_index(&self.home, index).unwrap();
        let cost = get_cost_data_with_index(&self.home, &self.cost_cache, index).unwrap();
        let activity = sessions()
            .into_iter()
            .map(|identity| {
                let result = session_activity_with_index(
                    &self.home,
                    &identity.session_id,
                    identity.provider,
                    index,
                );
                (identity.key(), result)
            })
            .collect();
        Surfaces {
            history,
            cost,
            activity,
        }
    }

    /// The harness cleanup: the transcript and the rollout, and every file
    /// c9watch built from them (the Claude Code cost cache, the Codex
    /// archive cache).
    fn delete_sources_and_caches(&self) {
        fs::remove_file(self.claude_transcript()).unwrap();
        fs::remove_file(self.codex_rollout()).unwrap();
        fs::remove_file(&self.cost_cache).unwrap();
        let archive = self.codex_archive_cache();
        if archive.exists() {
            fs::remove_file(archive).unwrap();
        }
    }

    /// The database, `-wal` and `-shm` files, concatenated (missing ones
    /// are empty), with how many of them exist.
    fn index_bytes(&self) -> (Vec<u8>, usize) {
        let mut bytes = Vec::new();
        let mut present = 0;
        for suffix in ["", "-wal", "-shm"] {
            let mut name = self.index_path.as_os_str().to_owned();
            name.push(suffix);
            if let Ok(file) = fs::read(PathBuf::from(name)) {
                present += 1;
                bytes.extend(file);
            }
        }
        (bytes, present)
    }
}

struct Surfaces {
    history: Vec<HistoryEntry>,
    cost: CostData,
    activity: BTreeMap<String, Result<SessionActivity, String>>,
}

impl Surfaces {
    fn history_of(&self, identity: &SessionIdentity) -> Vec<&HistoryEntry> {
        self.history
            .iter()
            .filter(|e| {
                e.provider == identity.provider.as_key() && e.session_id == identity.session_id
            })
            .collect()
    }

    /// Every flat cost record, as `aggregate` put them in `dailyCosts`.
    fn records(&self) -> Vec<&SessionCostRecord> {
        self.cost
            .daily_costs
            .iter()
            .flat_map(|d| &d.sessions)
            .collect()
    }

    fn records_of(&self, identity: &SessionIdentity) -> Vec<&SessionCostRecord> {
        self.records()
            .into_iter()
            .filter(|r| {
                r.provider == identity.provider.as_key() && r.session_id == identity.session_id
            })
            .collect()
    }

    fn activity_of(&self, identity: &SessionIdentity) -> &Result<SessionActivity, String> {
        &self.activity[&identity.key()]
    }
}

fn claude_id() -> String {
    corpus_session_id(SessionProvider::ClaudeCode)
}

fn codex_id() -> String {
    corpus_session_id(SessionProvider::Codex)
}

fn sessions() -> Vec<SessionIdentity> {
    vec![
        SessionIdentity::new(SessionProvider::ClaudeCode, claude_id()),
        SessionIdentity::new(SessionProvider::Codex, codex_id()),
    ]
}

fn set_mtime(path: &Path, ms: i64) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    let time = UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap());
    file.set_modified(time).unwrap();
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= COST_TOLERANCE * a.abs().max(b.abs()).max(1.0)
}

/// Conversation text of the staged sources: every string value, at least
/// six characters long, under a key that holds a prompt, a message, a
/// title, a command, tool input or output, a file's content or a
/// description. Read from the temp copies before they are deleted.
fn conversation_strings(sources: &[PathBuf]) -> BTreeSet<String> {
    const KEYS: &[&str] = &[
        "display",
        "text",
        "content",
        "message",
        "thinking",
        "aiTitle",
        "command",
        "cmd",
        "input",
        "arguments",
        "output",
        "stdout",
        "stderr",
        "description",
        "prompt",
        "args",
        "skill",
        "old_string",
        "new_string",
    ];
    fn walk(value: &serde_json::Value, key: Option<&str>, out: &mut BTreeSet<String>) {
        match value {
            serde_json::Value::String(text) => {
                if key.is_some_and(|k| KEYS.contains(&k)) && text.chars().count() >= 6 {
                    out.insert(text.clone());
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    walk(item, key, out);
                }
            }
            serde_json::Value::Object(map) => {
                for (k, v) in map {
                    walk(v, Some(k), out);
                }
            }
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    for source in sources {
        for line in fs::read_to_string(source).unwrap().lines() {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(line) {
                walk(&value, None, &mut out);
            }
        }
    }
    out
}

/// Per session: (cost, tokens). Per day: cost.
fn cost_totals(cost: &CostData) -> (BTreeMap<String, (f64, u64)>, BTreeMap<String, f64>) {
    let mut by_session: BTreeMap<String, (f64, u64)> = BTreeMap::new();
    for day in &cost.daily_costs {
        for record in &day.sessions {
            let slot = by_session
                .entry(format!("{}:{}", record.provider, record.session_id))
                .or_default();
            slot.0 += record.cost;
            slot.1 += record.total_tokens;
        }
    }
    let by_day = cost
        .daily_costs
        .iter()
        .map(|day| (day.date.clone(), day.cost))
        .collect();
    (by_session, by_day)
}

/// Each (provider, session, date, model) at most once.
fn assert_no_duplicate_records(surfaces: &Surfaces) {
    let mut seen = BTreeSet::new();
    for record in surfaces.records() {
        let key = (
            record.provider.clone(),
            record.session_id.clone(),
            record.date.clone(),
            record.model.clone(),
        );
        assert!(seen.insert(key.clone()), "cost record twice: {key:?}");
    }
}

#[test]
fn history_survives_transcript_cleanup() {
    let fx = Fixture::new();
    let sources = [fx.claude_transcript(), fx.codex_rollout()];
    let staged_text = conversation_strings(&sources);
    // The scan below is only as good as this list: it must hold the planted
    // secret and conversation text that is not the secret.
    assert!(staged_text.iter().any(|s| s.contains(SECRET)));
    for unplanted in ["redacted title", "redacted output", "redacted thinking"] {
        assert!(staged_text.contains(unplanted), "{unplanted} not collected");
    }
    assert!(staged_text.len() >= 20, "{staged_text:?}");

    // ── Import, then the before-state through the read paths ──
    let first = fx.import(NOW);
    assert_eq!(first.sessions_seen, 2, "{first:?}");
    assert_eq!(first.activity_extracted, 2, "{first:?}");
    assert_eq!(first.activity_deferred + first.activity_failed, 0);
    assert!(fx.cost_cache.is_file());
    let before = fx.read();

    for identity in sessions() {
        let rows = before.history_of(&identity);
        assert_eq!(rows.len(), 1, "{identity:?} in live History: {rows:?}");
        assert!(!rows[0].source_gone);
        assert!(
            !before.records_of(&identity).is_empty(),
            "{identity:?} has no live cost"
        );
        let activity = before.activity_of(&identity).as_ref().unwrap();
        assert!(!activity.source_gone);
        assert!(!activity.events.is_empty());
    }
    // The live data does hold the secret: the History prompt and the
    // commands of the activity events.
    let claude = &sessions()[0];
    assert!(before.history_of(claude)[0].display.contains(SECRET));
    assert!(
        serde_json::to_string(&before.activity_of(claude).as_ref().unwrap().events)
            .unwrap()
            .contains(SECRET)
    );
    assert_no_duplicate_records(&before);

    // ── The harness cleanup, then the next import marks them gone ──
    fx.delete_sources_and_caches();
    let mut gone_pass = LocalIndex::open(&fx.index_path).unwrap();
    let second = run_import(
        &fx.home,
        &fx.cost_cache,
        &mut gone_pass,
        NOW + DAY,
        &ImportOptions::default(),
    )
    .unwrap();
    assert_eq!(second.marked_gone, 2, "{second:?}");
    assert_eq!(second.sessions_seen, 0, "{second:?}");
    assert_eq!(second.pruned, 0);

    // Scan while the writer is still open, with its WAL.
    let (open_bytes, open_files) = fx.index_bytes();
    assert!(open_files >= 2, "no WAL next to the open database");
    drop(gone_pass);

    // ── Drop everything and read again ──
    let after = fx.read();
    let reopened = LocalIndex::open_read_only(&fx.index_path).unwrap();
    for identity in sessions() {
        let row = reopened.get_session(&identity).unwrap().unwrap();
        assert_eq!(row.source_gone_ms, Some(NOW + DAY), "{identity:?}");
        assert!(row.title.is_none(), "the title policy stores no title");
    }
    drop(reopened);

    // History: the same rows, once each, marked gone, with nothing typed.
    assert_eq!(after.history.len(), before.history.len());
    for identity in sessions() {
        let was = before.history_of(&identity)[0];
        let now = after.history_of(&identity);
        assert_eq!(now.len(), 1, "{identity:?} in History after: {now:?}");
        let now = now[0];
        assert!(now.source_gone, "{identity:?}");
        assert_eq!(
            (
                &now.provider,
                &now.session_id,
                &now.project,
                &now.project_name
            ),
            (
                &was.provider,
                &was.session_id,
                &was.project,
                &was.project_name
            ),
        );
        assert_eq!(now.project, PROJECT);
        assert_eq!(now.timestamp, was.timestamp, "{identity:?}");
        assert_eq!(
            (&now.surface, &now.agent_kind),
            (&was.surface, &was.agent_kind)
        );
        assert_eq!(now.display, "");
        assert_eq!(now.ai_title, None);
        assert_eq!(now.codex_title, None);
    }
    assert_eq!(before.history_of(claude)[0].timestamp, CLAUDE_HISTORY_MS);

    // Cost: the same totals per session, per day and overall.
    let (before_sessions, before_days) = cost_totals(&before.cost);
    let (after_sessions, after_days) = cost_totals(&after.cost);
    assert_eq!(
        before_sessions.keys().collect::<Vec<_>>(),
        after_sessions.keys().collect::<Vec<_>>()
    );
    for (key, (cost, tokens)) in &before_sessions {
        let (after_cost, after_tokens) = after_sessions[key];
        assert!(close(*cost, after_cost), "{key}: {cost} then {after_cost}");
        assert_eq!(*tokens, after_tokens, "{key}");
        assert!(*tokens > 0, "{key} has no tokens: the comparison is empty");
    }
    assert_eq!(
        before_days.keys().collect::<Vec<_>>(),
        after_days.keys().collect::<Vec<_>>()
    );
    for (date, cost) in &before_days {
        assert!(
            close(*cost, after_days[date]),
            "{date}: {cost} then {}",
            after_days[date]
        );
    }
    assert!(close(before.cost.total_cost, after.cost.total_cost));
    assert!(before.cost.total_cost > 0.0);
    assert_eq!(before.cost.total_tokens, after.cost.total_tokens);
    assert_eq!(before.cost.unpriced_tokens, after.cost.unpriced_tokens);
    assert_eq!(before.records().len(), after.records().len());
    for record in after.records() {
        assert!(record.source_gone, "{record:?}");
        assert!(!record.session_name.contains(SECRET), "{record:?}");
    }
    assert_no_duplicate_records(&after);

    // Activity: the stored summary, with no events and no open wait.
    for identity in sessions() {
        let was = before.activity_of(&identity).as_ref().unwrap();
        let now = after
            .activity_of(&identity)
            .as_ref()
            .unwrap_or_else(|e| panic!("{identity:?} activity after cleanup: {e}"));
        let mut want = was.summary.clone();
        want.waiting_since = None;
        assert_eq!(now.summary, want, "{identity:?}");
        assert!(now.events.is_empty());
        assert!(now.source_gone);
        assert_eq!(
            (&now.session_key, &now.session_id, now.provider, now.schema),
            (&was.session_key, &was.session_id, was.provider, was.schema)
        );
        assert_eq!(now.project_path.as_deref(), Some(PROJECT));
        assert!(
            now.summary.turns > 0 && now.summary.commands > 0,
            "{identity:?}"
        );
    }

    // ── The index files hold no conversation content ──
    let (closed_bytes, _) = fx.index_bytes();
    for (when, bytes) in [("open", &open_bytes), ("closed", &closed_bytes)] {
        // Positive control: what is stored is found by the same scan.
        assert!(contains(bytes, PROJECT), "{when}: project path not found");
        assert!(
            contains(bytes, &claude_id()),
            "{when}: session id not found"
        );
        assert!(
            contains(bytes, "fileEdits"),
            "{when}: activity summary not found"
        );
        assert!(
            !contains(bytes, SECRET),
            "{when}: the index holds the secret"
        );
        assert!(
            !contains(bytes, TITLE_SECRET),
            "{when}: the index holds the custom title"
        );
        for text in &staged_text {
            assert!(!contains(bytes, text), "{when}: the index holds {text:?}");
        }
    }
}

/// Retention end to end: a gone session stays on every surface until its
/// last activity is older than the retention, then the import's prune
/// removes it from all three. Fixed clocks only.
#[test]
fn a_gone_session_is_pruned_only_after_the_retention() {
    let fx = Fixture::new();
    fx.import(NOW);
    fx.delete_sources_and_caches();
    assert_eq!(fx.import(NOW + DAY).marked_gone, 2);

    let index = LocalIndex::open_read_only(&fx.index_path).unwrap();
    assert_eq!(index.retention_days().unwrap(), Some(365), "the default");
    let last: Vec<i64> = sessions()
        .iter()
        .map(|identity| {
            let row = index.get_session(identity).unwrap().unwrap();
            row.last_activity_ms.unwrap()
        })
        .collect();
    drop(index);
    let oldest = *last.iter().min().unwrap();
    let newest = *last.iter().max().unwrap();

    let shown = |fx: &Fixture| {
        let surfaces = fx.read();
        sessions()
            .iter()
            .map(|identity| {
                (
                    surfaces.history_of(identity).len(),
                    !surfaces.records_of(identity).is_empty(),
                    surfaces.activity_of(identity).is_ok(),
                )
            })
            .collect::<Vec<_>>()
    };
    let everywhere = vec![(1, true, true); 2];
    let nowhere = vec![(0, false, false); 2];

    // Exactly at the retention: kept.
    let at_limit = fx.import_stepping(oldest + 365 * DAY);
    assert_eq!(at_limit.pruned, 0, "{at_limit:?}");
    assert_eq!(shown(&fx), everywhere);

    // Past it, but kept forever: still there.
    LocalIndex::open(&fx.index_path)
        .unwrap()
        .set_retention_days(None)
        .unwrap();
    assert_eq!(fx.import_stepping(newest + 365 * DAY + 1).pruned, 0);
    assert_eq!(shown(&fx), everywhere);

    // Back to 365 days, one millisecond past both: pruned everywhere.
    LocalIndex::open(&fx.index_path)
        .unwrap()
        .set_retention_days(Some(365))
        .unwrap();
    let past = fx.import(newest + 365 * DAY + 1);
    assert_eq!(past.pruned, 2, "{past:?}");
    assert_eq!(shown(&fx), nowhere);
    let index = LocalIndex::open_read_only(&fx.index_path).unwrap();
    assert!(index.list_sessions().unwrap().is_empty());
    assert!(index.cost_days_for(&sessions()).unwrap().is_empty());
}

/// Clear end to end: after `clear` (what `index clear --yes` and the
/// Settings button call) a gone session is on no surface, and the
/// harness-folder caches are untouched.
#[test]
fn clear_removes_a_gone_session_from_every_surface() {
    let fx = Fixture::new();
    fx.import(NOW);
    fx.delete_sources_and_caches();
    assert_eq!(fx.import(NOW + DAY).marked_gone, 2);
    let surfaces = fx.read();
    for identity in sessions() {
        assert_eq!(surfaces.history_of(&identity).len(), 1);
        assert!(!surfaces.records_of(&identity).is_empty());
        assert!(surfaces.activity_of(&identity).is_ok());
    }

    let cache_files = |fx: &Fixture| -> Vec<Option<(Vec<u8>, SystemTime)>> {
        [fx.cost_cache.clone(), fx.codex_archive_cache()]
            .iter()
            .map(|path| {
                let bytes = fs::read(path).ok()?;
                Some((bytes, fs::metadata(path).ok()?.modified().ok()?))
            })
            .collect()
    };
    let caches_before = cache_files(&fx);
    // The import rewrote the Codex archive cache (now empty); the cost cache
    // is only written when a transcript changed, so it is still missing.
    assert!(
        caches_before[1].is_some(),
        "no Codex archive cache to compare"
    );

    let removed = LocalIndex::open(&fx.index_path).unwrap().clear().unwrap();
    assert_eq!(removed, 2);
    assert_eq!(cache_files(&fx), caches_before, "clear touched a cache");

    let surfaces = fx.read();
    assert!(surfaces.history.is_empty(), "{:?}", surfaces.history);
    assert!(surfaces.records().is_empty());
    assert_eq!(surfaces.cost.total_tokens, 0);
    for identity in sessions() {
        assert!(surfaces.activity_of(&identity).is_err(), "{identity:?}");
    }
    let (bytes, _) = fx.index_bytes();
    assert!(!contains(&bytes, &claude_id()), "clear left the session id");
    assert!(!contains(&bytes, PROJECT), "clear left the project path");
}
