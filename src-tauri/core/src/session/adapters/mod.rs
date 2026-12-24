//! Provider adapters (roadmap M7).
//!
//! One adapter per harness. An adapter is the only place that knows how one
//! provider's sessions are found, turned into cards, read as a
//! conversation or as an activity timeline. Everything else asks the
//! registry below: `registry().get(provider)` for one provider, or
//! `registry().adapters()` for all of them in display order.
//!
//! What an adapter can do is declared in [`Capabilities`]. Every capability
//! is optional: a provider that has no conversation, no activity, no cost,
//! cannot be stopped or renamed, has no subagents or hooks, or is not
//! detected at all (a provider whose sessions are only reported to
//! c9watch) leaves the capability off and the method at its default.
//!
//! Data that describes a harness rather than code (label, binaries,
//! version probe, data root, record file pattern, known record types,
//! verified version) lives in `harness/registry.json`, not here. An adapter
//! reads it through [`ProviderAdapter::harness`]; tests pin the two lists to
//! the same providers in the same order. A reports-only provider
//! ([`Capabilities::reports_only`]: `reported`, roadmap M10) is not a
//! harness and has no entry; it comes after them and generic code never
//! asks for its entry.
//!
//! Adding a provider: see `docs/adding-a-provider.md`.

use crate::harness::HarnessEntry;
use crate::session::activity::RawActivity;
use crate::session::conversation::Conversation;
use crate::session::cost::SessionCostRecord;
use crate::session::enrichment::{DetectResult, EnrichContext, Session};
use crate::session::history::{DeepSearchHit, HistoryEntry, SearchQuery};
use crate::session::local_index::import::IndexPass;
use crate::session::owners::ProviderSourceOwners;
use crate::session::record_health::RecordHealth;
use crate::session::review_subagents::SubagentActivity;
use crate::session::source::{
    DetectedSession, DetectionDiagnostics, ProviderPayload, SessionIdentity, SessionProvider,
};
use serde::Serialize;
use std::path::Path;

pub(crate) mod antigravity;
#[cfg(test)]
mod card_tests;
pub(crate) mod claude_code;
pub(crate) mod codex;
pub(crate) mod copilot;
mod cursor;
#[cfg(test)]
mod detection_tests;
#[cfg(test)]
mod fake_provider_tests;
pub(crate) mod grok_build;
mod opencode;
mod pi;
pub(crate) mod reported;
#[cfg(any(test, feature = "test-support"))]
mod test_support;

/// Where a provider's sessions come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DataSource {
    /// Record files on disk (`recordFiles` in the harness registry).
    Files,
    /// A local database.
    Database,
    /// A server the harness runs (OpenCode's preview reads its HTTP API).
    Server,
    /// Nothing c9watch reads: the harness reports its sessions to c9watch.
    Reports,
}

/// What a provider supports. Every flag is a claim about the provider as a
/// whole; a single session can still have less (`canOpen`, `canStop` and
/// `canRename` on the session say what that session allows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    /// Where the sessions come from: one kind per source, in the order the
    /// harness entry lists its data roots (a harness may read files and a
    /// database, or files in two places).
    pub data_sources: &'static [DataSource],
    /// c9watch finds live sessions itself (a detector).
    pub detection: bool,
    /// The conversation can be read (`view`, the expanded card).
    pub conversation: bool,
    /// An activity timeline can be extracted (`c9watch activity`, M13).
    pub activity: bool,
    /// A review card can be built (`c9watch review`, the Review tab). It is
    /// built from the timeline, so it needs `activity`.
    pub review: bool,
    /// Priced usage records (Cost tab, `cost` alert rule).
    pub cost: bool,
    /// Past sessions are listed in History.
    pub history: bool,
    /// c9watch can jump back to the session (Open).
    pub open: bool,
    /// c9watch can stop the session's process.
    pub stop: bool,
    /// c9watch can rename the session.
    pub rename: bool,
    /// The session's task list is read (`c9watch tasks`, `taskProgress`).
    pub tasks: bool,
    /// Child sessions or subagents are linked to their parent (M12 tree).
    pub subagents: bool,
    /// Subagents that live inside the parent's records (Claude Code's Agent
    /// tool calls) are listed and hang under the parent in `tree` and
    /// `wait --children` ([`ProviderAdapter::subagent_calls`]).
    pub subagent_calls: bool,
    /// The provider says when it waits for the user (`NeedsAttention`).
    pub waiting_signal: bool,
    /// c9watch's own hooks report the provider's prompts.
    pub hooks: bool,
    /// The last turn's error marker is read (the `error` alert rule).
    pub error_marker: bool,
    /// A session's `modified` is the time of its last record (the
    /// `stalled` and `waiting` alert rules count from it).
    pub record_times: bool,
    /// While a session waits, its alert clock is the start of the wait, as
    /// a report gave it (the `waiting` alert rule counts from it; nothing
    /// says when such a session last did anything, so `stalled` does not
    /// apply).
    pub wait_start: bool,
    /// A session with nothing written for a while cannot be told from one
    /// whose process is gone, so its status turns uncertain (Copilot CLI,
    /// M9 review): no `stalled` alert, which would need it to stay
    /// `Working`.
    pub silence_uncertain: bool,
    /// c9watch's own names and titles (rename, `~/.claude`) apply.
    pub c9watch_titles: bool,
    /// The provider whose detection is the poll's backend: its diagnostics
    /// are the list's, its failure is the poll's failure, and the app keeps
    /// its last cards while only it fails. Exactly one provider has it.
    pub primary: bool,
}

impl Capabilities {
    /// Nothing supported: the start for a provider's own declaration.
    pub const NONE: Self = Self {
        data_sources: &[DataSource::Reports],
        detection: false,
        conversation: false,
        activity: false,
        review: false,
        cost: false,
        history: false,
        open: false,
        stop: false,
        rename: false,
        tasks: false,
        subagents: false,
        subagent_calls: false,
        waiting_signal: false,
        hooks: false,
        error_marker: false,
        record_times: false,
        wait_start: false,
        silence_uncertain: false,
        c9watch_titles: false,
        primary: false,
    };

    /// Nothing c9watch reads: the provider's sessions are only reported to
    /// it. Such a provider has no harness entry
    /// ([`ProviderAdapter::harness`] is never asked for it), no detector
    /// and no data root.
    pub fn reports_only(&self) -> bool {
        self.data_sources == [DataSource::Reports]
    }
}

/// What one detection pass of a provider found.
#[derive(Debug, Default)]
pub struct Detection {
    pub sessions: Vec<DetectedSession>,
    /// The detector's diagnostics, when it reports any (OpenCode's does
    /// not). When the primary provider fails, the sessions of detectors
    /// without diagnostics come first and the diagnostics of the others are
    /// the list's (`state::merge_detections`).
    pub diagnostics: Option<DetectionDiagnostics>,
}

impl From<DetectResult> for Detection {
    fn from((sessions, diagnostics): DetectResult) -> Self {
        Self {
            sessions,
            diagnostics: Some(diagnostics),
        }
    }
}

impl Detection {
    /// Sessions from a detector that reports no diagnostics.
    pub fn sessions_only(sessions: Vec<DetectedSession>) -> Self {
        Self {
            sessions,
            diagnostics: None,
        }
    }
}

/// The contract between c9watch and one provider. Only `provider` and
/// `capabilities` are required; every other method has a default that
/// matches a capability left off.
pub trait ProviderAdapter: Sync {
    /// The provider this adapter reads.
    fn provider(&self) -> SessionProvider;

    /// What the provider supports.
    fn capabilities(&self) -> Capabilities;

    /// The provider's entry in `harness/registry.json`. A reports-only
    /// provider ([`Capabilities::reports_only`]) has none: generic code
    /// skips it, so this is never asked of it.
    fn harness(&self) -> &'static HarnessEntry {
        crate::harness::entry(self.provider())
    }

    /// The uppercase badge text: `PROVIDERS[].label` in
    /// `src/lib/provider.ts` and the macOS widget's provider line. The
    /// harness label in capitals ("CLAUDE CODE", "OPENCODE").
    fn badge_label(&self) -> String {
        self.harness().label.to_uppercase()
    }

    /// One detection pass for a command (CLI, web): the shared source in
    /// `owners`, or the provider's own reader. An `Err` is a source that
    /// could not be read, with the reason (roadmap M2 case (c)). Needs
    /// [`Capabilities::detection`]; the default finds nothing.
    fn detect_checked(&self, owners: &ProviderSourceOwners) -> Result<Detection, String> {
        let _ = owners;
        Ok(Detection::default())
    }

    /// One detection pass of the app's poll, through the shared source in
    /// `owners`. `None` is a provider that did not answer: a source that is
    /// missing, could not start or failed. The primary provider is not
    /// asked: its detection is the poll's swappable backend
    /// (`state::DetectorState`). The default finds nothing.
    fn detect_polled(&self, owners: &ProviderSourceOwners) -> Option<Detection> {
        let _ = owners;
        Some(Detection::default())
    }

    /// Sessions the provider supplies with no process and no detection
    /// pass: rows reported to c9watch ([`DataSource::Reports`]). Asked on
    /// every pass of the list, `watch` and the app's poll, whether or not
    /// the provider has [`Capabilities::detection`]; the rows are then
    /// enriched by [`ProviderAdapter::enrich`] like detected ones. Use
    /// [`DetectedSession::read_only`] (pid 0, no open, stop or rename). The
    /// default supplies none.
    fn supplied_sessions(&self) -> Vec<DetectedSession> {
        Vec::new()
    }

    /// Why the last [`ProviderAdapter::detect_polled`] could not read the
    /// source, for a provider that always answers. The default is none.
    fn polled_error(&self, owners: &ProviderSourceOwners) -> Option<String> {
        let _ = owners;
        None
    }

    /// The type name of one record, as `knownRecordTypes` in the harness
    /// registry lists it (roadmap M2). The default is the record's `type`.
    fn record_type_name(&self, value: &serde_json::Value) -> Option<String> {
        value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    }

    /// Update `health.uncertain` from one record (roadmap M2 case (b)): set
    /// it when the record the status reads is not understood, clear it when
    /// a later one is. The default reads nothing: an unknown record is then
    /// case (a) only.
    fn observe_status_record(&self, health: &mut RecordHealth, value: &serde_json::Value) {
        let _ = (health, value);
    }

    /// Whether a line that is not JSON makes the status uncertain until a
    /// record that is understood follows. Off for a provider where no
    /// record clears it (Codex), so one bad line would mark the session for
    /// good. The default is on.
    fn unreadable_record_is_uncertain(&self) -> bool {
        true
    }

    /// Past sessions for History, read under the user home `home`. Needs
    /// [`Capabilities::history`]; without it the provider is not asked.
    fn history(&self, home: &Path) -> Result<Vec<HistoryEntry>, String> {
        let _ = home;
        Ok(Vec::new())
    }

    /// Deep search hits (`search`, the History search) under `home`. Needs
    /// [`Capabilities::history`].
    fn search(&self, home: &Path, query: &SearchQuery<'_>) -> Result<Vec<DeepSearchHit>, String> {
        let _ = (home, query);
        Ok(Vec::new())
    }

    /// Priced usage records under `home` (Cost tab, `cost`, the `cost`
    /// alert rule). `cost_cache` is the cost cache file the caller keeps.
    /// Needs [`Capabilities::cost`]; without it the provider is not asked.
    fn cost_records(
        &self,
        home: &Path,
        cost_cache: &Path,
    ) -> Result<Vec<SessionCostRecord>, String> {
        let _ = (home, cost_cache);
        Ok(Vec::new())
    }

    /// Add this provider's History sessions to one local index pass (M14),
    /// with their sources. Needs [`Capabilities::history`].
    fn index_sessions(&self, home: &Path, pass: &mut IndexPass<'_>) {
        let _ = (home, pass);
    }

    /// The session id as the local index stores it. The default keeps it
    /// as it is.
    fn stored_id(&self, session_id: &str) -> String {
        session_id.to_string()
    }

    /// Whether a cost summary stored by a c9watch older than the stored
    /// summary version lacks cache-write counts (it is then marked
    /// `cacheWriteTokensUnknown`). The default is no: a 0 stands.
    fn old_stored_cost_lacks_cache_writes(&self) -> bool {
        false
    }

    /// The ids of this provider's sessions under `home` that start with
    /// `prefix`, for resolving a session reference without detection
    /// (`tasks`, `view`, `activity`). The default finds none.
    fn reference_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        let _ = (home, prefix);
        Vec::new()
    }

    /// [`ProviderAdapter::reference_ids`], or why the provider's source
    /// could not be read (c9watch's own wording, shown when no session
    /// matches). The default never fails.
    fn reference_ids_checked(&self, home: &Path, prefix: &str) -> Result<Vec<String>, String> {
        Ok(self.reference_ids(home, prefix))
    }

    /// Whether `id` is a whole session id of this provider even when no
    /// listing has it, so a provider-scoped reference resolves to it as is.
    /// The default is no.
    fn is_full_session_reference(&self, id: &str) -> bool {
        let _ = id;
        false
    }

    /// The task list of `session_id` (`c9watch tasks`). Needs
    /// [`Capabilities::tasks`]; the default is empty.
    fn tasks(&self, session_id: &str) -> Result<Vec<serde_json::Value>, String> {
        let _ = session_id;
        Ok(Vec::new())
    }

    /// The whole first prompt of `session_id`, read again for `--full`
    /// output (the card's is cut short). `None`: use the card's.
    fn full_first_prompt(&self, session_id: &str) -> Option<String> {
        let _ = session_id;
        None
    }

    /// Subagents that live inside their parent's records rather than as
    /// sessions of their own (Claude Code's Agent tool calls), for the live
    /// sessions `live_ids` of this provider, keyed by the parent's session
    /// key. Needs [`Capabilities::subagent_calls`]; the default is none
    /// (child sessions linked by `parentThreadId` need nothing here).
    fn subagent_calls(
        &self,
        live_ids: &std::collections::HashSet<String>,
    ) -> crate::session::tree::SubagentsByParent {
        let _ = live_ids;
        Default::default()
    }

    /// The reason shown for a detection error `error`, when the provider
    /// writes its own (it then holds no paths or OS wording). `None`: the
    /// generic "<label> could not be read.".
    fn detection_failure_reason(&self, error: &str) -> Option<String> {
        let _ = error;
        None
    }

    /// Why a data root that exists and opens still cannot be read, if it
    /// cannot (`list`'s `unreadableSources`). The default is none.
    fn readable_root_problem(&self, root: &Path, shown_root: &str) -> Option<String> {
        let _ = (root, shown_root);
        None
    }

    /// Whether the source a session was indexed from (`path`, with the
    /// session's id) still exists, for the local index's gone sweep and its
    /// read path (M14). The default is the file at `path`: present,
    /// missing (NotFound) or unknown. A provider whose sources are rows of
    /// one database file answers for the row (OpenCode, M8).
    fn source_state(
        &self,
        path: &Path,
        session_id: &str,
    ) -> crate::session::local_index::SourceState {
        let _ = session_id;
        crate::session::local_index::source_state(path)
    }

    /// This harness's own `doctor` checks, after the generic ones: reasons,
    /// whether they make it unreadable, an installed version found another
    /// way. The default adds nothing.
    fn doctor_checks(&self, check: &mut crate::harness::doctor::DoctorChecks<'_>) {
        let _ = check;
    }

    /// The card of one detected session: status, prompt, counts, previews,
    /// health and certainty, on top of the fields detection gave
    /// (`enrichment::base_session`). `None` leaves the session out of the
    /// list. The default is the detected fields only, status `Connecting`.
    fn enrich(
        &self,
        detected: DetectedSession,
        identity: SessionIdentity,
        ctx: &EnrichContext,
    ) -> Option<Session> {
        let _ = ctx;
        Some(crate::session::enrichment::base_session(detected, identity))
    }

    /// What this provider's [`ProviderAdapter::enrich`] shares across one
    /// pass, built once before it from every session the pass enriches (of
    /// any provider), and read back with [`EnrichContext::pass_state`]. For
    /// a card that depends on other sessions of the pass (Codex: a reported
    /// wait that an ancestor thread's prompt ends). The default shares
    /// nothing.
    fn enrich_pass(
        &self,
        detected: &[DetectedSession],
        ctx: &EnrichContext,
    ) -> Option<ProviderPayload> {
        let _ = (detected, ctx);
        None
    }

    /// The conversation of `session_id`, Claude Code transcripts read under
    /// the user home `home` (the other providers read their own stores).
    /// `on_progress` gets `(bytes read, bytes total)`. Needs
    /// [`Capabilities::conversation`].
    fn conversation(
        &self,
        home: &Path,
        session_id: &str,
        include_tools: bool,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Conversation, String> {
        let _ = (home, session_id, include_tools, on_progress);
        Err(format!(
            "{} sessions have no conversation c9watch can read",
            self.provider().label()
        ))
    }

    /// The activity facts of `session_id`, records read under the user home
    /// `home` (M13). `session::activity` assembles them into the timeline.
    /// Needs [`Capabilities::activity`].
    fn activity(&self, home: &Path, session_id: &str) -> Result<RawActivity, String> {
        let _ = (home, session_id);
        Err(crate::session::activity::not_supported(self.provider()))
    }

    /// What the subagents of `session_id` did, as their own records tell it,
    /// for the review card (`session::review_subagents`). `activity` is what
    /// [`Self::activity`] gave for the session. Needs
    /// [`Capabilities::review`].
    fn subagents(
        &self,
        home: &Path,
        session_id: &str,
        activity: &RawActivity,
    ) -> Vec<SubagentActivity> {
        let _ = (home, session_id, activity);
        Vec::new()
    }

    /// The ids of the sessions under `home` whose activity can be read and
    /// that start with `prefix`, sorted and distinct. Lists names only and
    /// writes nothing. Needs [`Capabilities::activity`].
    fn activity_session_ids(&self, home: &Path, prefix: &str) -> Vec<String> {
        let _ = (home, prefix);
        Vec::new()
    }
}

/// The adapters, in display order (the order of `SessionProvider::ALL` and
/// of the harness registry; tested).
pub struct Registry {
    adapters: Vec<&'static dyn ProviderAdapter>,
}

impl Registry {
    /// A registry of `adapters`, in the order given.
    pub fn new(adapters: Vec<&'static dyn ProviderAdapter>) -> Self {
        Self { adapters }
    }

    /// Every adapter, in display order.
    pub fn adapters(&self) -> impl Iterator<Item = &'static dyn ProviderAdapter> + '_ {
        self.adapters.iter().copied()
    }

    /// The adapter of `provider`, when it is registered.
    pub fn find(&self, provider: SessionProvider) -> Option<&'static dyn ProviderAdapter> {
        self.adapters().find(|a| a.provider() == provider)
    }

    /// The adapter of `provider`. Every provider of `SessionProvider::ALL`
    /// is registered in the live registry (tested).
    pub fn get(&self, provider: SessionProvider) -> &'static dyn ProviderAdapter {
        self.find(provider).expect("every provider has an adapter")
    }

    /// The providers with `capability`, in display order.
    pub fn providers_with(
        &self,
        capability: impl Fn(&Capabilities) -> bool,
    ) -> Vec<SessionProvider> {
        self.adapters()
            .filter(|a| capability(&a.capabilities()))
            .map(|a| a.provider())
            .collect()
    }

    /// The conversation of `session_id`: from `provider` when given, else
    /// from the one provider that has a session with that id (every
    /// provider with a conversation is asked, in display order).
    pub fn conversation(
        &self,
        home: &Path,
        session_id: &str,
        provider: Option<SessionProvider>,
        include_tools: bool,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Conversation, String> {
        if let Some(provider) = provider {
            return self
                .get(provider)
                .conversation(home, session_id, include_tools, on_progress);
        }
        let probed = self.providers_with(|c| c.conversation);
        probe_conversation_of(session_id, probed, |provider| {
            self.get(provider)
                .conversation(home, session_id, include_tools, on_progress)
        })
    }

    /// The one adapter with [`Capabilities::primary`].
    pub fn primary(&self) -> &'static dyn ProviderAdapter {
        self.adapters()
            .find(|a| a.capabilities().primary)
            .expect("one provider is primary")
    }
}

static REGISTRY: std::sync::LazyLock<Registry> = std::sync::LazyLock::new(|| {
    Registry::new(vec![
        &claude_code::ClaudeCodeAdapter,
        &codex::CodexAdapter,
        &cursor::CursorAdapter,
        &pi::PI,
        &opencode::OpencodeAdapter,
        &copilot::CopilotAdapter,
        &grok_build::GrokBuildAdapter,
        &pi::OMP,
        &antigravity::AntigravityAdapter,
        // Not a harness: after every harness, so its rows come last.
        &reported::ReportedAdapter,
    ])
});

/// [`probe_conversation_of`] over the live registry's providers.
#[cfg(test)]
fn probe_providerless_conversation(
    session_id: &str,
    load: impl FnMut(SessionProvider) -> Result<Conversation, String>,
) -> Result<Conversation, String> {
    let providers = registry().providers_with(|c| c.conversation);
    probe_conversation_of(session_id, providers, load)
}

/// Ask `load` for every provider of `providers`; the one that answers is
/// the conversation. None or several is an error.
fn probe_conversation_of(
    session_id: &str,
    providers: Vec<SessionProvider>,
    mut load: impl FnMut(SessionProvider) -> Result<Conversation, String>,
) -> Result<Conversation, String> {
    let mut matches = Vec::new();
    for provider in providers {
        if let Ok(conversation) = load(provider) {
            matches.push((provider, conversation));
        }
    }
    select_provider_conversation(session_id, matches)
}

fn select_provider_conversation(
    session_id: &str,
    mut matches: Vec<(SessionProvider, Conversation)>,
) -> Result<Conversation, String> {
    match matches.len() {
        0 => Err(format!("Session {} not found in any provider", session_id)),
        1 => Ok(matches.pop().unwrap().1),
        _ => Err(format!(
            "Session {} is ambiguous across providers; pass provider explicitly",
            session_id
        )),
    }
}

/// The live registry.
pub fn registry() -> &'static Registry {
    &REGISTRY
}

/// The adapter of `provider` in the live registry.
pub fn adapter(provider: SessionProvider) -> &'static dyn ProviderAdapter {
    registry().get(provider)
}

/// [`ProviderAdapter::badge_label`] of `provider` in the live registry, kept
/// for the life of the process.
pub fn badge_label(provider: SessionProvider) -> &'static str {
    static LABELS: std::sync::LazyLock<Vec<(SessionProvider, &'static str)>> =
        std::sync::LazyLock::new(|| {
            registry()
                .adapters()
                .map(|a| (a.provider(), &*Box::leak(a.badge_label().into_boxed_str())))
                .collect()
        });
    LABELS
        .iter()
        .find(|(p, _)| *p == provider)
        .map(|(_, label)| *label)
        .expect("every provider has an adapter")
}

/// The capabilities of `provider`.
pub fn capabilities(provider: SessionProvider) -> Capabilities {
    adapter(provider).capabilities()
}

/// The path of a `file://` URI.
fn path_of_uri(uri: &str) -> Option<String> {
    let path = uri.strip_prefix("file://")?.as_bytes();
    let mut bytes = Vec::with_capacity(path.len());
    let mut at = 0;
    while at < path.len() {
        if path[at] == b'%' {
            let hex = std::str::from_utf8(path.get(at + 1..at + 3)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            bytes.push(path[at]);
            at += 1;
        }
    }
    let path = String::from_utf8(bytes).ok()?;
    path.starts_with('/').then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The adapters of the providers c9watch reads and the harness
    /// registry list the same providers in the same order, which is
    /// `SessionProvider::ALL`. The reports-only providers, which are not
    /// harnesses, come after them: only `Reported`.
    #[test]
    fn adapters_follow_the_harness_registry() {
        let (harnesses, reports_only): (Vec<_>, Vec<_>) = registry()
            .adapters()
            .partition(|a| !a.capabilities().reports_only());
        let adapters: Vec<_> = harnesses.iter().map(|a| a.provider()).collect();
        let harness: Vec<_> = crate::harness::registry()
            .providers
            .iter()
            .map(|e| e.provider)
            .collect();
        assert_eq!(adapters, harness);
        assert_eq!(adapters, SessionProvider::ALL.to_vec());
        for a in &harnesses {
            assert_eq!(a.harness().provider, a.provider());
            assert_eq!(a.harness().label, a.provider().label());
        }
        let reports_only: Vec<_> = reports_only.iter().map(|a| a.provider()).collect();
        assert_eq!(reports_only, [SessionProvider::Reported]);
        let last = registry().adapters().last().map(|a| a.provider());
        assert_eq!(last, Some(SessionProvider::Reported));
    }

    /// Generic code that reads harness entries skips a reports-only
    /// provider: with `Reported` registered, the unreadable-source check
    /// runs (its default `harness` would panic) and never names it.
    #[test]
    fn no_harness_entry_is_asked_of_a_reports_only_provider() {
        let tmp = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let unreadable = crate::harness::unreadable_sources_with(
            registry(),
            crate::session::ProviderFilter::ALL,
            Some(tmp.path()),
            Vec::new(),
        );
        assert!(unreadable
            .iter()
            .all(|u| u.provider != SessionProvider::Reported));
        assert!(adapter(SessionProvider::Reported)
            .capabilities()
            .reports_only());
    }

    /// A provider with record files reads files, and only those; the
    /// harness registry's `recordFiles` and the adapter cannot disagree.
    #[test]
    fn data_sources_match_the_harness_registry() {
        for a in registry().adapters() {
            let caps = a.capabilities();
            assert_eq!(
                caps.detection,
                caps.data_sources != [DataSource::Reports],
                "{:?}: a provider c9watch reads is detected",
                a.provider()
            );
            if caps.reports_only() {
                continue;
            }
            assert_eq!(
                caps.data_sources.contains(&DataSource::Files),
                a.harness().record_files.is_some(),
                "{:?}",
                a.provider()
            );
        }
    }

    /// The names of the capabilities that are on. Destructured, so a new
    /// capability does not compile until it is listed here and pinned.
    fn on(caps: &Capabilities) -> (Vec<DataSource>, Vec<&'static str>) {
        let Capabilities {
            data_sources,
            detection,
            conversation,
            activity,
            review,
            cost,
            history,
            open,
            stop,
            rename,
            tasks,
            subagents,
            subagent_calls,
            waiting_signal,
            hooks,
            error_marker,
            record_times,
            wait_start,
            silence_uncertain,
            c9watch_titles,
            primary,
        } = *caps;
        let flags = [
            ("detection", detection),
            ("conversation", conversation),
            ("activity", activity),
            ("review", review),
            ("cost", cost),
            ("history", history),
            ("open", open),
            ("stop", stop),
            ("rename", rename),
            ("tasks", tasks),
            ("subagents", subagents),
            ("subagentCalls", subagent_calls),
            ("waitingSignal", waiting_signal),
            ("hooks", hooks),
            ("errorMarker", error_marker),
            ("recordTimes", record_times),
            ("waitStart", wait_start),
            ("silenceUncertain", silence_uncertain),
            ("c9watchTitles", c9watch_titles),
            ("primary", primary),
        ];
        (
            data_sources.to_vec(),
            flags.iter().filter(|(_, v)| *v).map(|(k, _)| *k).collect(),
        )
    }

    /// Every capability of every provider, written out (roadmap M7 review,
    /// L1): flipping any one of them fails here, whether or not code reads
    /// it yet. `docs/accuracy-matrix.md` and `docs/alerts.md` say why each
    /// is on or off; change both together.
    #[test]
    fn every_capability_is_pinned() {
        use DataSource::*;
        let expected: [(SessionProvider, &[DataSource], &[&str]); 10] = [
            (
                SessionProvider::ClaudeCode,
                &[Files],
                &[
                    "detection",
                    "conversation",
                    "activity",
                    "review",
                    "cost",
                    "history",
                    "open",
                    "stop",
                    "rename",
                    "tasks",
                    "subagents",
                    "subagentCalls",
                    "waitingSignal",
                    "hooks",
                    "errorMarker",
                    "recordTimes",
                    "c9watchTitles",
                    "primary",
                ],
            ),
            (
                SessionProvider::Codex,
                &[Files],
                &[
                    "detection",
                    "conversation",
                    "activity",
                    "review",
                    "cost",
                    "history",
                    "subagents",
                    "waitingSignal",
                    "recordTimes",
                ],
            ),
            (
                SessionProvider::Cursor,
                &[Files],
                &[
                    "detection",
                    "conversation",
                    "history",
                    "subagents",
                    "recordTimes",
                ],
            ),
            (
                SessionProvider::Pi,
                &[Files],
                &[
                    "detection",
                    "conversation",
                    "cost",
                    "history",
                    "errorMarker",
                    "recordTimes",
                ],
            ),
            (
                SessionProvider::Opencode,
                &[Database, Server],
                &["detection", "conversation", "subagents"],
            ),
            (
                SessionProvider::Copilot,
                &[Files],
                &[
                    "detection",
                    "conversation",
                    "waitingSignal",
                    "errorMarker",
                    "recordTimes",
                    "silenceUncertain",
                ],
            ),
            (
                SessionProvider::GrokBuild,
                &[Files, Database],
                &[
                    "detection",
                    "waitingSignal",
                    "errorMarker",
                    "recordTimes",
                    "silenceUncertain",
                ],
            ),
            (
                SessionProvider::Omp,
                &[Files],
                &[
                    "detection",
                    "conversation",
                    "cost",
                    "history",
                    "waitingSignal",
                    "errorMarker",
                    "recordTimes",
                ],
            ),
            (
                SessionProvider::Antigravity,
                &[Database],
                &["detection", "waitingSignal", "recordTimes"],
            ),
            // Rows from `c9watch report` only: no history, cost, index or
            // search; the report states the wait and its start.
            (
                SessionProvider::Reported,
                &[Reports],
                &["waitingSignal", "waitStart"],
            ),
        ];
        let got: Vec<_> = registry()
            .adapters()
            .map(|a| (a.provider(), on(&a.capabilities())))
            .collect();
        for ((provider, sources, flags), (got_provider, (got_sources, got_flags))) in
            expected.iter().zip(&got)
        {
            assert_eq!(provider, got_provider);
            assert_eq!(got_sources.as_slice(), *sources, "{provider:?}");
            assert_eq!(got_flags.as_slice(), *flags, "{provider:?}");
        }
        assert_eq!(got.len(), expected.len());
    }

    /// The capabilities that only describe (no code path reads them yet)
    /// agree with what the providers' records hold: a waiting signal is a
    /// record the status reads as `NeedsAttention`/`WaitingForInput`, and
    /// subagents are child sessions or Agent calls the tree links.
    /// Pinned with their reasons, so a flip has to change this text too.
    #[test]
    fn descriptive_capabilities_have_their_reasons() {
        // Claude Code: `CliActivity::Waiting` and the prompt hooks; Codex:
        // `request_user_input` and the escalation heuristic; Copilot (from
        // its schema, not yet a real record): `permission.requested` with no
        // `permission.completed`, and the `ask_user` tool; Grok Build 1.x
        // (from its source, not yet a real record): a `permission_requested`
        // left open past a grace time outside yolo mode, a heuristic, as 2.x
        // writes no wait to disk; oh-my-pi: its `tool_approval_requested`
        // record with no resolution, and an `ask` call with no result;
        // Antigravity CLI (from stores a real 1.6.1 wrote): a step in
        // status 9 (an approval, or `ask_question`); Reported: the report's `waiting` state. Pi,
        // Cursor and OpenCode write no record that says they wait for the
        // user.
        assert_eq!(
            registry().providers_with(|c| c.waiting_signal),
            [
                SessionProvider::ClaudeCode,
                SessionProvider::Codex,
                SessionProvider::Copilot,
                SessionProvider::GrokBuild,
                SessionProvider::Omp,
                SessionProvider::Antigravity,
                SessionProvider::Reported
            ]
        );
        // Only a report gives a wait's start without the records' times.
        // Copilot's wait counts from its last event's time, as the other
        // readers' do (`recordTimes`), so it has no `waitStart`.
        assert_eq!(
            registry().providers_with(|c| c.wait_start),
            [SessionProvider::Reported]
        );
        // Copilot: no process evidence, so a turn with no write for 10
        // minutes turns uncertain (`STALE_SECS`); Grok Build 2.x: a running
        // turn with no write for 10 minutes turns uncertain (`STALE_RUN_MS`).
        // Every other reader keeps a silent `Working` session `Working`.
        assert_eq!(
            registry().providers_with(|c| c.silence_uncertain),
            [SessionProvider::Copilot, SessionProvider::GrokBuild]
        );
        // Claude Code: Agent calls and teammates; Codex, Cursor and
        // OpenCode: child sessions that name their parent. Pi links none;
        // Copilot's subagents write into the parent's own log (`agentId`),
        // and c9watch does not show them yet; Grok Build's subagent sessions
        // are not linked yet (their `summary.json` names the parent).
        assert_eq!(
            registry().providers_with(|c| c.subagents),
            [
                SessionProvider::ClaudeCode,
                SessionProvider::Codex,
                SessionProvider::Cursor,
                SessionProvider::Opencode
            ]
        );
        // Subagents are the providers' own: a child or Agent call never
        // comes from a provider that declares none.
        assert_eq!(
            registry().providers_with(|c| c.subagent_calls),
            [SessionProvider::ClaudeCode]
        );
        for a in registry().adapters() {
            let caps = a.capabilities();
            assert!(!caps.subagent_calls || caps.subagents, "{:?}", a.provider());
            assert!(!caps.tasks || caps.detection, "{:?}", a.provider());
        }
    }

    #[test]
    fn exactly_one_provider_is_primary() {
        let primary = registry().providers_with(|c| c.primary);
        assert_eq!(primary.len(), 1);
        assert_eq!(registry().primary().provider(), primary[0]);
    }

    /// Stop and rename write through Claude Code's own process and records;
    /// both need the primary detection (`claude agents`, the legacy
    /// process scan). No other provider claims them.
    #[test]
    fn only_the_primary_provider_stops_and_renames() {
        let primary = vec![registry().primary().provider()];
        assert_eq!(registry().providers_with(|c| c.stop), primary);
        assert_eq!(registry().providers_with(|c| c.rename), primary);
        assert_eq!(registry().providers_with(|c| c.open), primary);
        assert_eq!(registry().providers_with(|c| c.hooks), primary);
        assert_eq!(registry().providers_with(|c| c.c9watch_titles), primary);
    }

    /// The badge text of the frontend and the macOS widget (and its
    /// `Theme.providerColor` keys).
    #[test]
    fn badge_labels_are_the_frontend_and_widget_labels() {
        let labels: Vec<&str> = registry()
            .adapters()
            .map(|a| badge_label(a.provider()))
            .collect();
        assert_eq!(
            labels,
            [
                "CLAUDE CODE",
                "CODEX",
                "CURSOR",
                "PI",
                "OPENCODE",
                "COPILOT",
                "GROK BUILD CLI",
                "OH-MY-PI",
                "ANTIGRAVITY",
                "REPORTED"
            ]
        );
    }

    /// The macOS widget paints each badge in the registry's `color.text`
    /// (`Theme.providerColor`, keyed by the badge label).
    #[test]
    fn widget_badge_colors_are_the_registry_colors() {
        let theme = include_str!("../../../../../macos-widget/Widget/Theme.swift");
        for a in registry().adapters() {
            let p = a.provider();
            if p == SessionProvider::Reported {
                continue;
            }
            let hex = a
                .harness()
                .color
                .text
                .trim_start_matches('#')
                .to_uppercase();
            let line = format!("case \"{}\": return Color(hex: 0x{hex})", badge_label(p));
            assert!(theme.contains(&line), "Theme.swift lacks `{line}`");
        }
    }

    /// The alert rules a provider supports follow its capabilities
    /// (`docs/alerts.md`).
    #[test]
    fn alert_rules_follow_the_capabilities() {
        use crate::session::alerts::AlertRule;
        for a in registry().adapters() {
            let (p, caps) = (a.provider(), a.capabilities());
            assert_eq!(AlertRule::Cost.supports(p), caps.cost, "{p:?}");
            assert_eq!(AlertRule::Error.supports(p), caps.error_marker, "{p:?}");
            assert_eq!(
                AlertRule::Stalled.supports(p),
                caps.record_times && !caps.silence_uncertain,
                "{p:?}"
            );
            assert_eq!(
                AlertRule::Waiting.supports(p),
                caps.record_times || caps.wait_start,
                "{p:?}"
            );
        }
    }
}

#[cfg(test)]
mod conversation_tests {
    use super::*;

    fn conversation(session_id: &str) -> Conversation {
        Conversation {
            session_id: session_id.to_string(),
            provider: SessionProvider::ClaudeCode,
            messages: Vec::new(),
        }
    }

    #[test]
    fn providerless_probe_finds_opencode_and_still_rejects_collisions() {
        let load = |provider| {
            if provider == SessionProvider::Opencode {
                Ok(Conversation {
                    provider,
                    ..conversation("remote-id")
                })
            } else {
                Err("not found".into())
            }
        };
        let result = probe_providerless_conversation("remote-id", load).unwrap();
        assert_eq!(result.provider, SessionProvider::Opencode);
        let error = probe_providerless_conversation("remote-id", |provider| {
            if provider == SessionProvider::Pi {
                Ok(Conversation {
                    provider,
                    ..conversation("remote-id")
                })
            } else {
                load(provider)
            }
        })
        .unwrap_err();
        assert!(error.contains("ambiguous across providers"));
    }

    #[test]
    fn providerless_conversation_lookup_rejects_cross_provider_collision() {
        let error = select_provider_conversation(
            "same-id",
            vec![
                (SessionProvider::ClaudeCode, conversation("same-id")),
                (SessionProvider::Codex, conversation("same-id")),
                (SessionProvider::Pi, conversation("same-id")),
            ],
        )
        .unwrap_err();

        assert!(error.contains("ambiguous across providers"));
        assert!(error.contains("pass provider explicitly"));
    }

    #[test]
    fn providerless_conversation_lookup_accepts_one_provider() {
        let result = select_provider_conversation(
            "only-id",
            vec![(SessionProvider::Cursor, conversation("only-id"))],
        )
        .unwrap();

        assert_eq!(result.session_id, "only-id");
    }
}
