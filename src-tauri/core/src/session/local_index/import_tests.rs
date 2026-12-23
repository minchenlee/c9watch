//! Tests of the import passes. Temp directories only: every home is a copy
//! of the corpus in a temp dir, and the index and cost cache live there too.

use super::*;
use crate::session::activity::test_support::corpus_session_id;
use crate::session::corpus_support;
use crate::session::cost::SessionCostRecord;
use crate::session::local_index::{index_path_in, read, IndexedActivity};
use std::collections::BTreeSet;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

/// 2026-01-02T00:00:00Z: the mtime every staged file gets. The corpus
/// records are from 2026-01-01.
const OLD_MTIME_MS: i64 = 1_767_312_000_000;
/// 2026-06-01T00:00:00Z: the fixed clock of the passes.
const NOW: i64 = 1_780_272_000_000;
const DAY: i64 = 24 * 60 * 60 * 1000;

const CURSOR_ID: &str = "00000000-0000-4000-8000-000000030001";
const PI_ID: &str = "00000000-0000-7000-8000-000000020001";

/// A temp dir with every provider's corpus staged into one `home`, files
/// dated [`OLD_MTIME_MS`], plus the paths of the index and cost cache.
struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    index_path: PathBuf,
    cost_cache: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        Self::with(&["claude-code", "codex", "cursor", "pi"])
    }

    /// Only the corpora of `providers` (corpus folder names).
    fn with(providers: &[&str]) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let corpus_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
        let mut home = PathBuf::new();
        for provider in providers {
            home = corpus_support::stage_home(&corpus_root, provider, tmp.path());
        }
        set_mtimes(&home, OLD_MTIME_MS);
        Self {
            index_path: index_path_in(&tmp.path().join("data")),
            cost_cache: tmp.path().join("cost-cache.json"),
            home,
            _tmp: tmp,
        }
    }

    fn open(&self) -> LocalIndex {
        LocalIndex::open(&self.index_path).unwrap()
    }

    fn import(&self, index: &mut LocalIndex, now: i64) -> ImportReport {
        run_import(
            &self.home,
            &self.cost_cache,
            index,
            now,
            &ImportOptions::default(),
        )
        .unwrap()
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
}

fn claude_id() -> String {
    corpus_session_id(SessionProvider::ClaudeCode)
}

fn codex_id() -> String {
    corpus_session_id(SessionProvider::Codex)
}

fn claude() -> SessionIdentity {
    SessionIdentity::new(SessionProvider::ClaudeCode, claude_id())
}

fn codex() -> SessionIdentity {
    SessionIdentity::new(SessionProvider::Codex, codex_id())
}

fn cursor() -> SessionIdentity {
    SessionIdentity::new(SessionProvider::Cursor, CURSOR_ID)
}

fn pi() -> SessionIdentity {
    SessionIdentity::new(SessionProvider::Pi, PI_ID)
}

fn time(ms: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap())
}

fn set_mtime(path: &Path, ms: i64) {
    let file = if path.is_dir() {
        fs::File::open(path).unwrap()
    } else {
        fs::OpenOptions::new().write(true).open(path).unwrap()
    };
    file.set_modified(time(ms)).unwrap();
}

/// Every regular file under `dir`.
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

fn set_mtimes(dir: &Path, ms: i64) {
    for file in files_under(dir) {
        set_mtime(&file, ms);
    }
}

/// Equal, costs to within a billionth: the Claude Code cost cache reads
/// costs back a few ULPs off (see `store::same_days`).
fn assert_same_days(got: &[CostDayInput], want: &[CostDayInput]) {
    assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
    for (got, want) in got.iter().zip(want) {
        assert!((got.cost - want.cost).abs() <= 1e-9, "{got:?} vs {want:?}");
        let got = CostDayInput {
            cost: want.cost,
            ..got.clone()
        };
        assert_eq!(&got, want);
    }
}

fn session(index: &LocalIndex, identity: &SessionIdentity) -> IndexedSession {
    index
        .get_session(identity)
        .unwrap()
        .unwrap_or_else(|| panic!("{identity:?} is not indexed"))
}

#[test]
fn corpus_import_fills_sessions_cost_days_and_activity() {
    let fx = Fixture::new();
    let mut index = fx.open();
    let report = fx.import(&mut index, NOW);

    assert_eq!(report.sessions_seen, 4, "{report:?}");
    assert_eq!(report.sessions_changed, 4, "{report:?}");
    assert_eq!(report.activity_extracted, 2, "{report:?}");
    assert_eq!(report.marked_gone, 0);
    assert_eq!(report.pruned, 0);
    assert!(!report.activity_pending);
    assert_eq!(index.last_import_ms().unwrap(), Some(NOW));

    for (identity, source) in [
        (claude(), fx.claude_transcript()),
        (codex(), fx.codex_rollout()),
    ] {
        let row = session(&index, &identity);
        assert_eq!(row.project.as_deref(), Some("/Users/dev/project"));
        assert_eq!(row.project_name.as_deref(), Some("project"));
        let stored = row.source.clone().expect("a source");
        assert_eq!(Path::new(&stored.path), source);
        assert_eq!(Some(stored.clone()), SourceRef::stat(&source));
        assert!(!row.source_gone());
        assert!(row.started_ms.is_some() && row.last_activity_ms.is_some());

        // The stored summary is the extractor's, with `waitingSince`
        // cleared, under the fingerprint of the current source.
        let live = session_activity_in(&fx.home, &identity.session_id, identity.provider)
            .unwrap()
            .summary;
        assert_eq!(row.activity, Some(IndexedActivity::from_summary(&live)));
        assert_eq!(
            row.activity_fingerprint.as_deref(),
            Some(activity_fingerprint(&stored).as_str())
        );
        assert!(row.activity.unwrap().summary.waiting_since.is_none());
    }

    let codex_row = session(&index, &codex());
    assert_eq!(codex_row.surface.as_deref(), Some("cli"));

    // Cursor and Pi: metadata and source, no activity extractor.
    let cursor_row = session(&index, &cursor());
    assert!(cursor_row
        .source
        .as_ref()
        .is_some_and(|s| s.path.ends_with(&format!("{CURSOR_ID}/{CURSOR_ID}.jsonl"))));
    assert_eq!(cursor_row.last_activity_ms, Some(OLD_MTIME_MS));
    assert!(cursor_row.activity.is_none());
    let pi_row = session(&index, &pi());
    assert!(pi_row
        .source
        .as_ref()
        .is_some_and(|s| s.path.ends_with(&format!("_{PI_ID}.jsonl"))));
    assert_eq!(pi_row.started_ms, Some(1_767_225_600_000));
    assert!(pi_row.activity.is_none());

    // Cost rows mirror the live records, without `session_name`.
    let live = crate::session::cost::session_records_in(&fx.home, &fx.cost_cache).unwrap();
    for identity in [claude(), codex(), pi()] {
        let mut want: Vec<CostDayInput> = live
            .iter()
            .filter(|r| {
                r.session_id == identity.session_id && r.provider == identity.provider.as_key()
            })
            .map(CostDayInput::from_record)
            .collect();
        want.sort_by(|a, b| (&a.date, &a.model).cmp(&(&b.date, &b.model)));
        assert!(!want.is_empty(), "{identity:?} has no live cost records");
        let got: Vec<CostDayInput> = index
            .cost_days_for(std::slice::from_ref(&identity))
            .unwrap()
            .into_iter()
            .map(|day| day.day)
            .collect();
        assert_same_days(&got, &want);
    }
    assert!(index.cost_days_for(&[cursor()]).unwrap().is_empty());
}

#[test]
fn a_second_pass_over_unchanged_sources_changes_nothing() {
    let fx = Fixture::new();
    let mut index = fx.open();
    let first = fx.import(&mut index, NOW);
    assert!(first.changed_anything());
    let before = index.dump();

    let second = fx.import(&mut index, NOW);
    assert!(!second.changed_anything(), "{second:?}");
    assert_eq!(second.sessions_seen, 4);
    assert!(!second.activity_pending);
    assert_eq!(second.activity_failed + second.activity_deferred, 0);
    assert_eq!(index.dump(), before);

    // A later clock alone changes no session row either.
    let third = fx.import(&mut index, NOW + DAY);
    assert!(!third.changed_anything(), "{third:?}");
}

#[test]
fn a_deleted_source_is_marked_gone_and_its_rows_are_kept() {
    let fx = Fixture::new();
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    let claude_before = session(&index, &claude());
    let codex_before = session(&index, &codex());
    let cost_before = index.cost_days_for(&[claude(), codex()]).unwrap();

    fs::remove_file(fx.claude_transcript()).unwrap();
    fs::remove_file(fx.codex_rollout()).unwrap();
    let report = fx.import(&mut index, NOW + DAY);
    assert_eq!(report.marked_gone, 2, "{report:?}");
    assert_eq!(report.activity_extracted, 0);

    for (identity, before) in [(claude(), claude_before), (codex(), codex_before)] {
        let after = session(&index, &identity);
        assert_eq!(after.source_gone_ms, Some(NOW + DAY));
        assert_eq!(after.source, before.source);
        assert_eq!(after.activity, before.activity);
        assert_eq!(after.project, before.project);
    }
    let cost_after = index.cost_days_for(&[claude(), codex()]).unwrap();
    assert_same_days(
        &cost_after.into_iter().map(|d| d.day).collect::<Vec<_>>(),
        &cost_before.into_iter().map(|d| d.day).collect::<Vec<_>>(),
    );
    assert!(!session(&index, &pi()).source_gone());

    // Gone stays gone, with its first time, and changes nothing more.
    let again = fx.import(&mut index, NOW + 2 * DAY);
    assert!(!again.changed_anything(), "{again:?}");
    assert_eq!(session(&index, &claude()).source_gone_ms, Some(NOW + DAY));
}

#[test]
fn a_source_that_is_back_is_marked_present() {
    let fx = Fixture::new();
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    let saved = fs::read(fx.claude_transcript()).unwrap();
    fs::remove_file(fx.claude_transcript()).unwrap();
    assert_eq!(fx.import(&mut index, NOW + DAY).marked_gone, 1);

    fs::write(fx.claude_transcript(), saved).unwrap();
    set_mtime(&fx.claude_transcript(), OLD_MTIME_MS);
    let report = fx.import(&mut index, NOW + 2 * DAY);
    assert_eq!(report.marked_present, 1, "{report:?}");
    assert_eq!(report.marked_gone, 0);
    assert!(!session(&index, &claude()).source_gone());
}

/// Codex compresses a rollout it has not written for a week and turns it
/// back when the thread is resumed: the session is never gone.
#[test]
fn a_compressed_codex_source_is_not_gone() {
    use crate::session::rollout_file;
    let fx = Fixture::new();
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    let before = session(&index, &codex());
    let days = index.cost_days_for(&[codex()]).unwrap();
    assert!(!days.is_empty());

    let compressed = rollout_file::test_support::compress_for_test(&fx.codex_rollout());
    // Before the next import: the row still names the plain file.
    assert!(!read::source_is_missing(&before));
    let report = fx.import(&mut index, NOW + DAY);
    assert_eq!((report.marked_gone, report.activity_failed), (0, 0));
    let after = session(&index, &codex());
    let source = after.source.as_ref().unwrap();
    assert_eq!(source.path, compressed.to_string_lossy());
    assert_eq!(after.activity, before.activity);
    assert_eq!(index.cost_days_for(&[codex()]).unwrap(), days);
    assert!(!fx.import(&mut index, NOW + 2 * DAY).changed_anything());

    // Turned back.
    let bytes = {
        use std::io::Read;
        let mut bytes = Vec::new();
        let mut reader = rollout_file::open(&compressed).unwrap();
        reader.read_to_end(&mut bytes).unwrap();
        bytes
    };
    fs::write(fx.codex_rollout(), bytes).unwrap();
    fs::remove_file(&compressed).unwrap();
    assert!(!read::source_is_missing(&after));
    fs::remove_file(fx.codex_rollout()).unwrap();
    assert!(read::source_is_missing(&after));
}

#[test]
fn an_unreadable_provider_root_marks_nothing_gone() {
    let fx = Fixture::new();
    let mut index = fx.open();
    fx.import(&mut index, NOW);

    // Tests run as root, so a mode change would not make a folder
    // unreadable: a regular file where each provider folder was does.
    for root in [
        fx.home.join(".claude/projects"),
        fx.home.join(".codex/sessions"),
        fx.home.join(".cursor/projects"),
        fx.home.join(".pi/agent/sessions"),
    ] {
        let aside = root.with_file_name("moved-aside");
        fs::rename(&root, &aside).unwrap();
        fs::write(&root, b"not a folder").unwrap();
        assert!(!provider_root_listable(&fx.home, provider_of(&root)));
    }
    let report = fx.import(&mut index, NOW + DAY);
    assert_eq!(report.marked_gone, 0, "{report:?}");
    assert!(index.list_gone_sessions().unwrap().is_empty());
    assert_eq!(index.list_sessions().unwrap().len(), 4);
}

fn provider_of(root: &Path) -> SessionProvider {
    let text = root.to_string_lossy();
    if text.contains(".claude") {
        SessionProvider::ClaudeCode
    } else if text.contains(".codex") {
        SessionProvider::Codex
    } else if text.contains(".cursor") {
        SessionProvider::Cursor
    } else {
        SessionProvider::Pi
    }
}

#[test]
fn sources_older_than_the_retention_are_skipped() {
    let fx = Fixture::new();
    let mut index = fx.open();
    index.set_retention_days(Some(30)).unwrap();
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.sessions_seen, 4);
    assert_eq!(report.skipped_retention, 4, "{report:?}");
    assert_eq!(report.sessions_changed + report.cost_sessions_changed, 0);
    assert!(index.list_sessions().unwrap().is_empty());

    // Forever keeps them all.
    index.set_retention_days(None).unwrap();
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.skipped_retention, 0);
    assert_eq!(index.list_sessions().unwrap().len(), 4);
}

#[test]
fn the_activity_budget_stops_the_pass_and_sets_pending() {
    let fx = Fixture::new();
    let mut index = fx.open();
    import_metadata(&fx.home, &fx.cost_cache, &mut index, NOW).unwrap();
    let options = ImportOptions {
        activity_budget: Some(Duration::ZERO),
        ..ImportOptions::default()
    };
    let first = import_activity(&fx.home, &mut index, NOW, &options).unwrap();
    assert_eq!(first.activity_extracted, 1, "one source per pass at least");
    assert!(first.activity_pending);

    let second = import_activity(&fx.home, &mut index, NOW, &options).unwrap();
    assert_eq!(second.activity_extracted, 1);
    assert!(!second.activity_pending);
    let third = import_activity(&fx.home, &mut index, NOW, &options).unwrap();
    assert_eq!(third, ImportReport::default());
    assert!(session(&index, &claude()).activity.is_some());
    assert!(session(&index, &codex()).activity.is_some());
}

#[test]
fn the_activity_pass_reads_the_oldest_source_first() {
    let fx = Fixture::new();
    let mut index = fx.open();
    set_mtime(&fx.codex_rollout(), OLD_MTIME_MS - DAY);
    import_metadata(&fx.home, &fx.cost_cache, &mut index, NOW).unwrap();
    let options = ImportOptions {
        activity_budget: Some(Duration::ZERO),
        ..ImportOptions::default()
    };
    import_activity(&fx.home, &mut index, NOW, &options).unwrap();
    assert!(session(&index, &codex()).activity.is_some());
    assert!(session(&index, &claude()).activity.is_none());
}

#[test]
fn a_source_modified_within_the_quiet_window_waits() {
    let fx = Fixture::new();
    let mut index = fx.open();
    set_mtime(&fx.claude_transcript(), NOW - 60_000);
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.activity_deferred, 1, "{report:?}");
    assert_eq!(report.activity_extracted, 1);
    assert!(session(&index, &claude()).activity.is_none());
    assert!(session(&index, &codex()).activity.is_some());

    // Once quiet, the next pass reads it.
    let later = fx.import(&mut index, NOW + DEFAULT_QUIET_WINDOW_MS);
    assert_eq!(later.activity_extracted, 1, "{later:?}");
    assert_eq!(later.activity_deferred, 0);
    assert!(session(&index, &claude()).activity.is_some());
}

#[test]
fn a_source_the_extractor_cannot_read_is_counted_and_skipped() {
    let fx = Fixture::new();
    let mut index = fx.open();
    import_metadata(&fx.home, &fx.cost_cache, &mut index, NOW).unwrap();
    // The source path still exists, but as a folder: the extractor fails.
    fs::remove_file(fx.claude_transcript()).unwrap();
    fs::create_dir(fx.claude_transcript()).unwrap();
    set_mtime(&fx.claude_transcript(), OLD_MTIME_MS);

    let report = import_activity(&fx.home, &mut index, NOW, &ImportOptions::default()).unwrap();
    assert_eq!(report.activity_failed, 1, "{report:?}");
    assert_eq!(report.activity_extracted, 1);
    assert!(session(&index, &claude()).activity.is_none());
    assert!(session(&index, &codex()).activity.is_some());
}

#[test]
fn the_index_holds_no_prompt_display_or_command_text() {
    const MARKER: &str = "SECRET-INDEX-MARKER-41c7";
    const TITLE_MARKER: &str = "TITLE-INDEX-MARKER-9b3e";
    let fx = Fixture::new();
    // Every prompt, assistant text and command of the corpus copies is
    // `redacted...`: put the marker there, in the temp copies only.
    for file in files_under(&fx.home) {
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, text.replace("redacted", MARKER)).unwrap();
    }
    // A History row whose `display` is the marker.
    let history = format!(
        "{{\"display\":\"{MARKER} display\",\"timestamp\":1767225700000,\
         \"project\":\"/Users/dev/project\",\"sessionId\":\"{}\"}}\n",
        claude_id()
    );
    fs::write(fx.home.join(".claude/history.jsonl"), history).unwrap();
    // A `custom-title` record, which `/fork` fills with prompt text.
    let mut transcript = fs::read_to_string(fx.claude_transcript()).unwrap();
    transcript.push_str(&format!(
        "{{\"type\":\"custom-title\",\"customTitle\":\"{TITLE_MARKER} (Fork)\",\
         \"sessionId\":\"{}\"}}\n",
        claude_id()
    ));
    fs::write(fx.claude_transcript(), transcript).unwrap();
    set_mtimes(&fx.home, OLD_MTIME_MS);
    assert!(fs::read_to_string(fx.claude_transcript())
        .unwrap()
        .contains(MARKER));

    let mut index = fx.open();
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.sessions_seen, 4);
    assert_eq!(report.activity_extracted, 2, "{report:?}");
    // The extractor saw the marker in the commands; the summary did not.
    let live = session_activity_in(&fx.home, &claude_id(), SessionProvider::ClaudeCode).unwrap();
    assert!(serde_json::to_string(&live.events)
        .unwrap()
        .contains(MARKER));

    // The database, `-wal` and `-shm` files.
    let files: Vec<PathBuf> = ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| {
            let mut name = fx.index_path.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        })
        .collect();
    let on_disk = |needle: &str| {
        files.iter().any(|path| {
            fs::read(path).is_ok_and(|bytes| {
                bytes
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes())
            })
        })
    };
    let check = |when: &str| {
        assert!(
            !on_disk(MARKER),
            "{when}: the index holds the content marker"
        );
        assert!(
            !on_disk(TITLE_MARKER),
            "{when}: the index holds the title marker"
        );
        assert!(on_disk("/Users/dev/project"), "{when}: positive control");
    };
    check("open");
    assert!(index
        .dump()
        .iter()
        .all(|row| !row.contains(MARKER) && !row.contains(TITLE_MARKER)));
    drop(index);
    check("closed");
}

#[test]
fn an_import_writes_only_the_existing_caches() {
    let fx = Fixture::new();
    let snapshot = |home: &Path| -> BTreeMap<PathBuf, Vec<u8>> {
        files_under(home)
            .into_iter()
            .map(|path| {
                let bytes = fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect()
    };
    let before = snapshot(&fx.home);
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    let mut after = snapshot(&fx.home);

    // The Codex archive cache, written by the loader History and Cost use.
    let codex_cache = crate::session::codex_archive::default_cache_path(&fx.home);
    assert!(after.remove(&codex_cache).is_some());
    // And its listing file, written with it.
    let codex_listing = crate::session::codex_archive::default_listing_path(&fx.home);
    assert!(after.remove(&codex_listing).is_some());
    assert_eq!(after, before, "an import changed a file under home");
    // The Claude Code cost cache, at the path the caller chose.
    assert!(fx.cost_cache.is_file());
}

// ── Review fixes (M14) ──────────────────────────────────────────────

/// Live records of one session, as `cost` sees them now.
fn live_records_of(fx: &Fixture, identity: &SessionIdentity) -> Vec<SessionCostRecord> {
    crate::session::cost::session_records_in(&fx.home, &fx.cost_cache)
        .unwrap()
        .into_iter()
        .filter(|r| r.session_id == identity.session_id && r.provider == identity.provider.as_key())
        .collect()
}

/// Review item 5: pins the date bucketing the cost read merge relies on
/// (see the known limit in `read::merge_cost_records`). If this fails, a
/// loader now dates records differently from the stored rows, and a fully
/// live session can be counted twice: fix that merge before this test.
#[test]
fn every_loader_dates_records_by_the_utc_prefix_of_the_timestamp() {
    let fx = Fixture::new();
    let records = crate::session::cost::session_records_in(&fx.home, &fx.cost_cache).unwrap();
    let providers: BTreeSet<&str> = records.iter().map(|r| r.provider.as_str()).collect();
    assert_eq!(
        providers,
        BTreeSet::from(["claudeCode", "codex", "pi"]),
        "every provider with cost data is covered"
    );
    for record in &records {
        assert!(
            record.timestamp.ends_with('Z') || record.timestamp.ends_with("+00:00"),
            "not a UTC timestamp: {record:?}"
        );
        assert_eq!(
            record.timestamp.get(..10),
            Some(record.date.as_str()),
            "{record:?}"
        );
    }
    // The import stores the same dates.
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    for identity in [claude(), codex(), pi()] {
        let live: BTreeSet<String> = live_records_of(&fx, &identity)
            .into_iter()
            .map(|r| r.date)
            .collect();
        let stored: BTreeSet<String> = stored_days(&index, &identity)
            .into_iter()
            .map(|d| d.date)
            .collect();
        assert_eq!(live, stored, "{identity:?}");
    }
}

fn dates(days: &[CostDayInput]) -> Vec<&str> {
    days.iter().map(|day| day.date.as_str()).collect()
}

fn stored_days(index: &LocalIndex, identity: &SessionIdentity) -> Vec<CostDayInput> {
    index
        .cost_days_for(std::slice::from_ref(identity))
        .unwrap()
        .into_iter()
        .map(|day| day.day)
        .collect()
}

/// Review item 1: a Codex thread written to two rollout files keeps the
/// cost days of the file that was deleted, and Cost shows them once.
#[test]
fn a_deleted_rollout_of_a_live_thread_keeps_its_cost_days() {
    let fx = Fixture::with(&["codex"]);
    let first = fx.codex_rollout();
    let second_dir = fx.home.join(".codex/sessions/2026/01/05");
    fs::create_dir_all(&second_dir).unwrap();
    let second = second_dir.join(format!("rollout-2026-01-05T00-00-00-{}.jsonl", codex_id()));
    let text = fs::read_to_string(&first).unwrap();
    fs::write(&second, text.replace("\"2026-01-01T", "\"2026-01-05T")).unwrap();
    set_mtimes(&fx.home, OLD_MTIME_MS);

    let mut index = fx.open();
    fx.import(&mut index, NOW);
    let before = stored_days(&index, &codex());
    assert_eq!(dates(&before), ["2026-01-01", "2026-01-05"]);
    let total_before =
        crate::session::cost::aggregate(&live_records_of(&fx, &codex())).total_tokens;

    // Delete the rollout the index does not record as the source.
    let recorded = session(&index, &codex()).source.unwrap().path;
    let other = if Path::new(&recorded) == first {
        &second
    } else {
        &first
    };
    fs::remove_file(other).unwrap();
    let live = live_records_of(&fx, &codex());
    assert_eq!(live.len(), 1, "the live set shrank to one day");

    let report = fx.import(&mut index, NOW);
    assert_eq!(report.cost_sessions_changed, 0, "{report:?}");
    assert_eq!(stored_days(&index, &codex()), before);
    assert!(!session(&index, &codex()).source_gone());

    // Cost: the live day once, the stored day of the deleted file added.
    let merged = read::merge_cost_records(live.clone(), Some(&fx.index_path));
    assert_eq!(merged.len(), 2);
    let added: Vec<_> = merged.iter().filter(|r| r.source_gone).collect();
    assert_eq!(added.len(), 1);
    assert_ne!(added[0].date, live[0].date);
    assert_eq!(added[0].project, "/Users/dev/project");
    assert_eq!(
        crate::session::cost::aggregate(&merged).total_tokens,
        total_before
    );
}

/// A date present live and stored is counted once, from one side taken
/// whole: here the stored day has an extra model row (more tokens), so it
/// replaces the live day, which is not added beside it.
#[test]
fn a_larger_stored_day_replaces_the_live_day_whole() {
    let fx = Fixture::with(&["codex"]);
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    let mut other_model = stored_days(&index, &codex()).remove(0);
    other_model.model = "another-model".into();
    // A second stored row on the live date (as an older primary model).
    let mut raw = rusqlite::Connection::open(&fx.index_path).unwrap();
    let tx = raw.transaction().unwrap();
    tx.execute(
        "INSERT INTO cost_days VALUES ('codex', ?1, ?2, ?3, ?4, 9.0, 1, 1, 1, 1, 0, 2, 1)",
        rusqlite::params![
            codex_id(),
            other_model.date,
            other_model.model,
            other_model.timestamp
        ],
    )
    .unwrap();
    tx.commit().unwrap();
    drop(raw);

    let stored = stored_days(&index, &codex());
    let stored_tokens: u64 = stored.iter().map(|d| d.total_tokens).sum();
    let live = live_records_of(&fx, &codex());
    let live_tokens: u64 = live.iter().map(|r| r.total_tokens).sum();
    assert_eq!(stored_tokens, live_tokens + 2);

    let merged = read::merge_cost_records(live.clone(), Some(&fx.index_path));
    assert_eq!(
        merged.len(),
        stored.len(),
        "both sides of one day were kept"
    );
    assert!(merged.iter().all(|r| r.source_gone));
    assert_eq!(
        crate::session::cost::aggregate(&merged).total_tokens,
        stored_tokens
    );

    // The import keeps the larger stored day as it is.
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.cost_sessions_changed, 0, "{report:?}");
    assert_eq!(stored_days(&index, &codex()), stored);
}

/// Review follow-up B: a Codex thread with two rollout files on the SAME
/// date keeps the full day when one file is deleted.
#[test]
fn a_deleted_rollout_sharing_a_date_keeps_the_full_day() {
    let fx = Fixture::with(&["codex"]);
    let first = fx.codex_rollout();
    let second = first.with_file_name(format!("rollout-2026-01-01T05-00-00-{}.jsonl", codex_id()));
    let text = fs::read_to_string(&first).unwrap();
    fs::write(
        &second,
        text.replace("\"2026-01-01T00:", "\"2026-01-01T05:"),
    )
    .unwrap();
    set_mtimes(&fx.home, OLD_MTIME_MS);

    let mut index = fx.open();
    fx.import(&mut index, NOW);
    let full = stored_days(&index, &codex());
    assert_eq!(dates(&full), ["2026-01-01"]);
    let full_tokens: u64 = full.iter().map(|d| d.total_tokens).sum();
    let one_file: u64 =
        crate::session::cost::aggregate(&live_records_of(&fx, &codex())).total_tokens;
    assert_eq!(full_tokens, one_file, "the stored day is the live day");

    // Delete the rollout the index does not record as the source.
    let recorded = session(&index, &codex()).source.unwrap().path;
    let other = if Path::new(&recorded) == first {
        &second
    } else {
        &first
    };
    fs::remove_file(other).unwrap();
    let live = live_records_of(&fx, &codex());
    let live_tokens: u64 = live.iter().map(|r| r.total_tokens).sum();
    assert!(live_tokens < full_tokens, "the live day shrank");

    let report = fx.import(&mut index, NOW);
    assert_eq!(report.cost_sessions_changed, 0, "{report:?}");
    assert_eq!(stored_days(&index, &codex()), full);
    let merged = read::merge_cost_records(live, Some(&fx.index_path));
    assert_eq!(
        crate::session::cost::aggregate(&merged).total_tokens,
        full_tokens
    );
    assert!(merged.iter().all(|r| r.source_gone));
}

const HOUR: i64 = 60 * 60 * 1000;

/// Imports `fx` at `NOW`, then deletes the Claude Code and Codex sources
/// and imports again: four rows, two of them gone (the only copy left).
fn imported_then_deleted(fx: &Fixture) -> LocalIndex {
    let mut index = fx.open();
    let first = fx.import(&mut index, NOW);
    assert!(!first.prune_skipped, "the first pass sets the anchor");
    assert_eq!(index.clock_anchor_ms().unwrap(), Some(NOW));
    fs::remove_dir_all(fx.home.join(".claude/projects")).unwrap();
    fs::remove_dir_all(fx.home.join(".codex/sessions")).unwrap();
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.marked_gone, 2, "{report:?}");
    index
}

fn counts(index: &LocalIndex) -> (usize, usize) {
    (
        index.list_sessions().unwrap().len(),
        index.list_gone_sessions().unwrap().len(),
    )
}

/// Verifier probe `probe_clock_two_wrong_passes`: the clock jumps two years
/// ahead for two passes 3 h apart, then comes back. Before the redesign
/// the second wrong pass pruned every row (the first had moved
/// `last_import_ms`); now no wrong pass prunes or moves the anchor.
#[test]
fn two_wrong_clock_passes_in_a_row_prune_nothing() {
    let fx = Fixture::new();
    let mut index = imported_then_deleted(&fx);
    let future = NOW + 2 * 365 * DAY;
    for at in [future, future + 3 * HOUR] {
        let report = fx.import(&mut index, at);
        assert!(report.prune_skipped, "{report:?}");
        assert_eq!(report.pruned, 0);
        assert_eq!(counts(&index), (4, 2));
        assert_eq!(index.clock_anchor_ms().unwrap(), Some(NOW));
        // `last_import_ms` is shown, not trusted.
        assert_eq!(index.last_import_ms().unwrap(), Some(at));
    }
    for at in [NOW + 6 * HOUR, NOW + 9 * HOUR] {
        let report = fx.import(&mut index, at);
        assert!(!report.prune_skipped, "{report:?}");
        assert_eq!(report.pruned, 0, "nothing is past the retention");
        assert_eq!(counts(&index), (4, 2));
        assert_eq!(index.clock_anchor_ms().unwrap(), Some(at));
    }
}

#[test]
fn ten_wrong_clock_passes_in_a_row_prune_nothing() {
    let fx = Fixture::new();
    let mut index = imported_then_deleted(&fx);
    let future = NOW + 5 * 365 * DAY;
    for i in 0..10 {
        let report = fx.import(&mut index, future + i * 3 * HOUR);
        assert!(report.prune_skipped, "pass {i}: {report:?}");
        assert_eq!(counts(&index), (4, 2), "pass {i}");
    }
}

/// Verifier probe `probe_clock_past_reset`: one pass with the clock reset
/// to 1970 used to clamp the record times down, and a later normal pass
/// then pruned the gone session. Now the wrong pass clamps nothing and
/// writes no time below the trusted clock.
#[test]
fn a_pass_with_the_clock_reset_to_the_past_dates_nothing_back() {
    let fx = Fixture::with(&["codex"]);
    let codex_dir = fx.home.join(".codex");
    let aside = fx.home.join("codex-aside");
    fs::rename(&codex_dir, &aside).unwrap();
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    assert_eq!(index.clock_anchor_ms().unwrap(), Some(NOW));
    fs::rename(&aside, &codex_dir).unwrap();

    let past = DAY; // 1970-01-02, a reset RTC
    let report = fx.import(&mut index, past);
    assert!(report.prune_skipped, "{report:?}");
    let row = session(&index, &codex());
    let last = row.last_activity_ms.unwrap();
    assert!(last > NOW - 365 * DAY, "dated back to {last}");
    assert!(row.started_ms.unwrap() > NOW - 365 * DAY);
    assert!(row.first_indexed_ms >= NOW, "{}", row.first_indexed_ms);
    assert_eq!(index.clock_anchor_ms().unwrap(), Some(NOW));

    fs::remove_dir_all(fx.home.join(".codex/sessions")).unwrap();
    for at in [NOW, NOW + 3 * HOUR] {
        let report = fx.import(&mut index, at);
        assert!(!report.prune_skipped, "{report:?}");
        assert_eq!(report.pruned, 0, "{report:?}");
        let row = session(&index, &codex());
        assert!(row.source_gone());
        assert_eq!(row.last_activity_ms, Some(last));
    }
}

/// A clock that moved for good (a machine off for 90 days) is adopted
/// after seven days of consistent passes; only the pass after that prunes.
#[test]
fn a_clock_that_moved_for_good_prunes_only_after_seven_consistent_days() {
    let fx = Fixture::new();
    let mut index = fx.open();
    index.set_retention_days(Some(200)).unwrap();
    fx.import(&mut index, NOW);
    fs::remove_dir_all(fx.home.join(".claude/projects")).unwrap();
    let later = NOW + 90 * DAY; // past 200 days from the 2026-01 records
    let mut at = later;
    while at - later < 7 * DAY {
        let report = fx.import(&mut index, at);
        assert!(report.prune_skipped, "{report:?}");
        assert_eq!(counts(&index).0, 4);
        at += 12 * HOUR;
    }
    // The adopting pass: the anchor moves, still no pruning.
    let report = fx.import(&mut index, at);
    assert!(report.prune_skipped, "{report:?}");
    assert_eq!(index.clock_anchor_ms().unwrap(), Some(at));
    assert_eq!(counts(&index).0, 4);
    let report = fx.import(&mut index, at + 3 * HOUR);
    assert!(!report.prune_skipped);
    assert_eq!(report.pruned, 4, "{report:?}");
}

/// Review sequence (`p3_clock_chained_jumps`): the clock jumps 29 days
/// ahead per pass, minutes apart. Before, every jump was plausible and the
/// gone rows went at the second pass. Now each plausible pass prunes at
/// most 2 days past the trusted clock, and the jumps are adopted only on
/// the fifth consistent pass: nothing is removed before that.
#[test]
fn chained_29_day_jumps_prune_nothing_before_adoption() {
    let fx = Fixture::new();
    let mut index = imported_then_deleted(&fx);
    // The 2026-01 records are about 150 days old at NOW.
    index.set_retention_days(Some(200)).unwrap();
    let mut at = NOW;
    for pass in 1..=5 {
        at += 29 * DAY + 5 * 60 * 1000;
        let report = fx.import(&mut index, at);
        assert_eq!(report.pruned, 0, "pass {pass}: {report:?}");
        assert_eq!(counts(&index), (4, 2), "pass {pass}");
        let prune = index.last_prune_ms().unwrap().unwrap();
        assert!(prune <= NOW + 2 * DAY, "pass {pass}: pruned at {prune}");
    }
    assert_eq!(index.clock_anchor_ms().unwrap(), Some(at), "adopted");
}

/// Review sequence (`p3_clock_three_pass_adoption`): +1 year, +1 year and
/// 7 days, 10 minutes later. Before, the third pass pruned every row.
#[test]
fn a_three_pass_jump_is_not_adopted() {
    let fx = Fixture::new();
    let mut index = imported_then_deleted(&fx);
    let jump = NOW + 365 * DAY;
    for at in [jump, jump + 7 * DAY, jump + 7 * DAY + 10 * 60 * 1000] {
        let report = fx.import(&mut index, at);
        assert!(report.prune_skipped, "{report:?}");
        assert_eq!(report.pruned, 0);
        assert_eq!(counts(&index), (4, 2));
        assert_eq!(index.clock_anchor_ms().unwrap(), Some(NOW));
    }
}

/// A clock drifting 3 days per pass: every pass prunes at most 2 days past
/// the trusted clock it starts from. The trusted clock catches up with the
/// drift only by adoption, at most every fifth pass.
#[test]
fn pruning_moves_at_most_two_days_past_the_trusted_clock() {
    let fx = Fixture::new();
    let mut index = imported_then_deleted(&fx);
    let mut at = NOW;
    let mut since_adoption = 0;
    for pass in 1..=20 {
        at += 3 * DAY;
        let anchor = index.clock_anchor_ms().unwrap().unwrap();
        fx.import(&mut index, at);
        let prune = index.last_prune_ms().unwrap().unwrap();
        assert!(
            prune <= anchor + 2 * DAY,
            "pass {pass}: {anchor} -> {prune}"
        );
        since_adoption += 1;
        if index.clock_anchor_ms().unwrap() == Some(at) {
            assert!(
                since_adoption >= 5,
                "pass {pass}: adopted after {since_adoption}"
            );
            since_adoption = 0;
        }
    }
}

#[test]
fn a_clock_going_back_and_forth_never_prunes() {
    let fx = Fixture::new();
    let mut index = imported_then_deleted(&fx);
    let mut real = NOW;
    for _ in 0..30 {
        real += 3 * HOUR;
        let report = fx.import(&mut index, real + 3 * 365 * DAY);
        assert!(report.prune_skipped, "{report:?}");
        real += 3 * HOUR;
        let report = fx.import(&mut index, real);
        assert!(!report.prune_skipped, "{report:?}");
        assert_eq!(counts(&index), (4, 2));
    }
    assert_eq!(index.clock_anchor_ms().unwrap(), Some(real));
}

/// An anchor that cannot be read, or an index with rows but no anchor (a
/// database from an earlier build), is not trusted: no pruning until a
/// candidate clock has held for seven days and five passes; an upgraded
/// index with daily passes prunes on day 8.
#[test]
fn an_unreadable_or_missing_anchor_is_not_trusted() {
    // Review finding 1: an anchor of i64::MIN overflowed (a panic in debug
    // builds); one past the year 9999 was trusted.
    for value in [
        Some("not a time"),
        None,
        Some("-9223372036854775808"),
        Some("-5"),
        Some("9223372036854775807"),
    ] {
        let fx = Fixture::new();
        let mut index = fx.open();
        fx.import(&mut index, NOW);
        assert_eq!(counts(&index).0, 4);
        index.set_retention_days(Some(100)).unwrap();
        {
            let raw = rusqlite::Connection::open(&fx.index_path).unwrap();
            match value {
                Some(value) => raw
                    .execute(
                        "UPDATE meta SET value = ?1 WHERE key = 'clock_anchor_ms'",
                        [value],
                    )
                    .unwrap(),
                None => raw
                    .execute("DELETE FROM meta WHERE key = 'clock_anchor_ms'", [])
                    .unwrap(),
            };
        }
        // Past the 100-day retention of the 2026-01 records already. Daily
        // passes: the candidate needs 7 days and 5 passes.
        for day in 1..8 {
            let report = fx.import(&mut index, NOW + day * DAY);
            assert!(report.prune_skipped, "{value:?} day {day}: {report:?}");
            assert_eq!(counts(&index).0, 4, "{value:?}");
        }
        let report = fx.import(&mut index, NOW + 8 * DAY);
        assert!(report.prune_skipped, "{value:?}: adopting pass");
        assert_eq!(index.clock_anchor_ms().unwrap(), Some(NOW + 8 * DAY));
        let report = fx.import(&mut index, NOW + 8 * DAY + HOUR);
        assert!(!report.prune_skipped, "{value:?}");
        assert_eq!(report.pruned, 4, "{value:?}: {report:?}");
    }
}

/// Review item 2: one record with a timestamp far in the future cannot
/// pin a row: record times are clamped to the import's clock.
#[test]
fn record_times_are_clamped_to_the_import_clock() {
    let fx = Fixture::with(&["claude-code"]);
    let history = format!(
        "{{\"display\":\"x\",\"timestamp\":{},\"project\":\"/Users/dev/project\",\
         \"sessionId\":\"{}\"}}\n",
        NOW + 3650 * DAY,
        claude_id()
    );
    fs::write(fx.home.join(".claude/history.jsonl"), history).unwrap();
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    let row = session(&index, &claude());
    assert_eq!(row.last_activity_ms, Some(NOW));
    assert!(row.started_ms.unwrap() <= NOW);
}

/// Review item 3 (`cli_probe2.sh`): `cost` ran before, Claude Code then
/// deleted the transcript, and only then the first `index update` ran. The
/// session is indexed with the path its transcript had, marked gone, and
/// History and Cost still show it after the cost cache is rebuilt.
#[test]
fn a_session_known_only_from_the_cost_cache_is_kept_and_shown() {
    let fx = Fixture::with(&["claude-code"]);
    let cost_before = crate::session::cost::get_cost_data_in(&fx.home, &fx.cost_cache).unwrap();
    assert!(cost_before.total_cost > 0.0);
    fs::remove_file(fx.claude_transcript()).unwrap();

    let mut index = fx.open();
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.marked_gone, 1, "{report:?}");
    let row = session(&index, &claude());
    assert_eq!(
        row.source.as_ref().map(|s| PathBuf::from(&s.path)),
        Some(fx.claude_transcript())
    );
    assert!(row.source_gone());
    assert!(!stored_days(&index, &claude()).is_empty());

    // The cost cache is rebuilt (deleted, or a version bump).
    fs::remove_file(&fx.cost_cache).unwrap();
    let cost = crate::session::cost::get_cost_data_with_index(
        &fx.home,
        &fx.cost_cache,
        Some(&fx.index_path),
    )
    .unwrap();
    assert!((cost.total_cost - cost_before.total_cost).abs() < 1e-6);
    let history =
        crate::session::history::get_history_with_index(&fx.home, Some(&fx.index_path)).unwrap();
    assert_eq!(history.len(), 1);
    assert!(history[0].source_gone);
    assert_eq!(history[0].session_id, claude_id());

    // Idempotent, and the expected path never replaces a found source.
    assert!(!fx.import(&mut index, NOW).changed_anything());
}

/// Review item 5: a transcript that is a symlink whose target was deleted
/// is gone for the importer and shown by the read path.
#[cfg(unix)]
#[test]
fn a_dangling_symlinked_transcript_is_gone_and_shown() {
    let fx = Fixture::with(&["claude-code"]);
    let history = format!(
        "{{\"display\":\"x\",\"timestamp\":1767225700000,\"project\":\"/Users/dev/project\",\
         \"sessionId\":\"{}\"}}\n",
        claude_id()
    );
    fs::write(fx.home.join(".claude/history.jsonl"), history).unwrap();
    let real = fx._tmp.path().join("elsewhere.jsonl");
    fs::rename(fx.claude_transcript(), &real).unwrap();
    std::os::unix::fs::symlink(&real, fx.claude_transcript()).unwrap();
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    assert!(!session(&index, &claude()).source_gone());

    fs::remove_file(&real).unwrap();
    fs::remove_file(&fx.cost_cache).unwrap();
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.marked_gone, 1, "{report:?}");
    let history =
        crate::session::history::get_history_with_index(&fx.home, Some(&fx.index_path)).unwrap();
    assert_eq!(history.len(), 1);
    assert!(history[0].source_gone);
    let cost = crate::session::cost::get_cost_data_with_index(
        &fx.home,
        &fx.cost_cache,
        Some(&fx.index_path),
    )
    .unwrap();
    assert!(cost.total_cost > 0.0);
}

/// No title is read or stored (the title policy stores none): a
/// `custom-title` record, unchanged or new, never reaches the index.
#[test]
fn a_custom_title_is_never_read_into_the_index() {
    let fx = Fixture::with(&["claude-code"]);
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    assert!(session(&index, &claude()).title.is_none());

    // Same size and mtime, a title inside: not read.
    let size = fs::metadata(fx.claude_transcript()).unwrap().len() as usize;
    let mut text = format!(
        "{{\"type\":\"custom-title\",\"customTitle\":\"Typed\",\"sessionId\":\"{}\"}}\n",
        claude_id()
    );
    text.push_str(&" ".repeat(size - text.len() - 1));
    text.push('\n');
    fs::write(fx.claude_transcript(), &text).unwrap();
    set_mtime(&fx.claude_transcript(), OLD_MTIME_MS);
    fx.import(&mut index, NOW);
    assert!(session(&index, &claude()).title.is_none());

    // A new mtime: still not read.
    set_mtime(&fx.claude_transcript(), OLD_MTIME_MS + 1000);
    fx.import(&mut index, NOW);
    assert_eq!(session(&index, &claude()).title, None);
    drop(index);
    let mut bytes = Vec::new();
    for suffix in ["", "-wal", "-shm"] {
        let mut side = fx.index_path.as_os_str().to_owned();
        side.push(suffix);
        bytes.extend(fs::read(PathBuf::from(side)).unwrap_or_default());
    }
    let has = |needle: &str| bytes.windows(needle.len()).any(|w| w == needle.as_bytes());
    assert!(!has("Typed"));
    assert!(has("/Users/dev/project"), "positive control");
}

/// Review item 8: the provider-root guard, through the injected listing
/// (tests run as root, so no real folder is unreadable).
#[test]
fn the_root_guard_blocks_gone_marks_of_its_provider_only() {
    let fx = Fixture::new();
    let mut index = fx.open();
    fx.import(&mut index, NOW);
    fs::remove_file(fx.claude_transcript()).unwrap();
    fs::remove_file(fx.codex_rollout()).unwrap();

    let mut report = ImportReport::default();
    sweep_sources(&fx.home, &mut index, NOW, &mut report, &|provider| {
        provider != SessionProvider::ClaudeCode
    })
    .unwrap();
    assert_eq!(report.marked_gone, 1);
    assert!(!session(&index, &claude()).source_gone());
    assert!(session(&index, &codex()).source_gone());

    let mut report = ImportReport::default();
    sweep_sources(&fx.home, &mut index, NOW, &mut report, &|_| true).unwrap();
    assert_eq!(report.marked_gone, 1);
    assert!(session(&index, &claude()).source_gone());
}

/// Review finding 6: summaries stored with version 1 (before the M13 review
/// fixes reached the index) are read again from their transcripts at the
/// next pass: the stored version is part of the fingerprint.
#[test]
fn summaries_of_an_older_stored_version_are_read_again() {
    let fx = Fixture::new();
    let mut index = fx.open();
    assert_eq!(fx.import(&mut index, NOW).activity_extracted, 2);
    assert_eq!(fx.import(&mut index, NOW).activity_extracted, 0);
    {
        let raw = rusqlite::Connection::open(&fx.index_path).unwrap();
        let changed = raw
            .execute(
                "UPDATE sessions SET activity_schema = 1, \
                 activity_fingerprint = 'a1' || substr(activity_fingerprint, 3) \
                 WHERE activity_json IS NOT NULL",
                [],
            )
            .unwrap();
        assert_eq!(changed, 2);
    }
    let report = fx.import(&mut index, NOW);
    assert_eq!(report.activity_extracted, 2, "{report:?}");
    for identity in [claude(), codex()] {
        let row = session(&index, &identity);
        let stored = row.source.clone().unwrap();
        assert_eq!(
            row.activity_fingerprint.as_deref(),
            Some(activity_fingerprint(&stored).as_str())
        );
        let version = format!("a{STORED_SUMMARY_VERSION}:");
        assert!(activity_fingerprint(&stored).starts_with(&version));
    }
    let raw = rusqlite::Connection::open(&fx.index_path).unwrap();
    let versions: i64 = raw
        .query_row(
            &format!(
                "SELECT COUNT(*) FROM sessions WHERE activity_schema = {STORED_SUMMARY_VERSION}"
            ),
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(versions, 2);
}

/// M7's open item, resolved in M8: a session whose source is a row of one
/// database file (OpenCode) is gone when its row is gone, not when the file
/// is, and nothing is decided while the database cannot be read (a writer
/// holds it locked). The adapter answers (`ProviderAdapter::source_state`),
/// for the sweep and for the read path alike.
#[test]
fn a_database_source_is_gone_when_its_row_is_gone() {
    use crate::session::local_index::SourceRef;
    let fx = Fixture::new();
    let db = fx.home.join(".local/share/opencode/opencode.db");
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let sql = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/opencode/opencode.sql"),
    )
    .unwrap();
    let writer = rusqlite::Connection::open(&db).unwrap();
    writer.execute_batch(&sql).unwrap();
    let opencode = SessionIdentity::new(SessionProvider::Opencode, "ses_00040002");
    let mut index = fx.open();
    let mut meta = SessionMetaInput::new(opencode.clone());
    meta.source = Some(SourceRef {
        path: db.display().to_string(),
        size: None,
        mtime_ns: None,
    });
    index.upsert_session(&meta, NOW).unwrap();

    // With no OpenCode running the database is not read: nothing is
    // decided (review of M8, finding 1).
    {
        use crate::session::opencode_db::{test_support::set_processes, OpencodeProcesses};
        let _none = set_processes(OpencodeProcesses::Live(Vec::new()));
        writer
            .execute_batch("DELETE FROM session_v2 WHERE id = 'no-such-row';")
            .unwrap();
        assert_eq!(fx.import(&mut index, NOW).marked_gone, 0);
        assert!(!read::source_is_missing(&session(&index, &opencode)));
    }
    use crate::session::opencode_db::{test_support::set_processes, OpencodeProcesses};
    let _running = set_processes(OpencodeProcesses::Live(vec![Some(0)]));

    // The row is there: present.
    assert_eq!(fx.import(&mut index, NOW).marked_gone, 0);
    assert!(!session(&index, &opencode).source_gone());
    assert!(!read::source_is_missing(&session(&index, &opencode)));

    // The row is deleted but not committed, and the writer keeps the
    // database locked: nothing is decided.
    writer
        .execute_batch(
            "PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; \
             DELETE FROM session_message WHERE session_id = 'ses_00040002'; \
             DELETE FROM session_v2 WHERE id = 'ses_00040002';",
        )
        .unwrap();
    assert_eq!(fx.import(&mut index, NOW + DAY).marked_gone, 0);
    assert!(!session(&index, &opencode).source_gone());
    assert!(!read::source_is_missing(&session(&index, &opencode)));

    // Committed and unlocked: the database file is still there, the
    // session's row is not, so the session is gone.
    writer.execute_batch("COMMIT;").unwrap();
    drop(writer);
    let report = fx.import(&mut index, NOW + 2 * DAY);
    assert_eq!(report.marked_gone, 1, "{report:?}");
    assert!(session(&index, &opencode).source_gone());
    assert!(read::source_is_missing(&session(&index, &opencode)));
}
