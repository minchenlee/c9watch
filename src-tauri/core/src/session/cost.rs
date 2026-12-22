// src-tauri/core/src/session/cost.rs

use super::cache::{
    advance_incremental_entry, build_incremental_entry_parallel, open_regular, FileVersion,
    IncrementalEntry, StoredEntry,
};
use super::claude_usage::{billed_usage, BilledUsage, TokenCounts};
use super::project_name_from_path;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Per-model pricing in USD per million tokens.
pub(crate) struct ModelPricing {
    input: f64,
    /// A cache write kept for 5 minutes: 1.25x input.
    cache_write_5m: f64,
    /// A cache write kept for 1 hour: 2x input.
    cache_write_1h: f64,
    cache_read: f64,
    output: f64,
}

/// OpenAI Standard short-context API pricing in USD per million tokens.
/// Source: https://developers.openai.com/api/docs/pricing (checked 2026-07-13).
pub(crate) struct CodexModelPricing {
    input: f64,
    cached_input: f64,
    output: f64,
}

pub(crate) fn get_codex_pricing(model: &str) -> Option<CodexModelPricing> {
    let (input, cached_input, output) = match model {
        "gpt-5.6-sol" | "gpt-5.5" => (5.0, 0.50, 30.0),
        "gpt-5.6-terra" | "gpt-5.4" => (2.50, 0.25, 15.0),
        "gpt-5.6-luna" => (1.0, 0.10, 6.0),
        "gpt-5.4-mini" => (0.75, 0.075, 4.50),
        "gpt-5.4-nano" => (0.20, 0.02, 1.25),
        "gpt-5.3-codex" => (1.75, 0.175, 14.0),
        _ => return None,
    };
    Some(CodexModelPricing {
        input,
        cached_input,
        output,
    })
}

/// Estimate a Codex session's API-equivalent cost. `input_tokens` includes
/// cached input, while `output_tokens` already includes reasoning output.
pub(crate) fn estimate_codex_cost(
    model: &str,
    input_tokens: u64,
    cached_input_tokens: u64,
    output_tokens: u64,
) -> Option<f64> {
    let pricing = get_codex_pricing(model)?;
    let uncached_input_tokens = input_tokens.saturating_sub(cached_input_tokens);
    Some(
        (uncached_input_tokens as f64 * pricing.input
            + cached_input_tokens as f64 * pricing.cached_input
            + output_tokens as f64 * pricing.output)
            / 1_000_000.0,
    )
}

/// Map model ID strings to their pricing. Handles both dated and undated variants.
///
/// Prices in USD per million tokens: Claude Code v2.1.76 binary (2026-03-15)
/// for 4.5/4.6 and older; https://platform.claude.com/docs/en/about-claude/pricing
/// (checked 2026-12-22) for Opus 4.7 and later, Sonnet 5.x, Haiku 5.5 and
/// Fable/Mythos 5.x. Not modelled: the 1.1x of US-only inference and
/// per-use charges such as web search.
/// Prefixes are tested longest first: `claude-opus-5-5` before `claude-opus-5`.
pub(crate) fn get_pricing(model: &str, speed: &str) -> Option<ModelPricing> {
    get_pricing_for_prompt(model, speed, 0)
}

/// Prompt size (input + cache write + cache read tokens) above which Claude
/// Haiku 5.5 bills its higher rate card.
const HAIKU_5_5_TIER_TOKENS: u64 = 100_000;

/// Like [`get_pricing`], for one message whose prompt was `prompt_tokens`
/// long. Only Claude Haiku 5.5 prices by prompt length.
fn get_pricing_for_prompt(model: &str, speed: &str, prompt_tokens: u64) -> Option<ModelPricing> {
    let fast = speed == "fast";
    let is = |prefixes: &[&str]| prefixes.iter().any(|prefix| model.starts_with(prefix));
    // (input, output, cache read) per MTok; cache writes are a multiple of
    // input on every model. `fast_x` multiplies every rate in fast mode.
    let (input, output, cache_read, fast_x) = if is(&["claude-sonnet-5-6", "claude-sonnet-5-5"]) {
        (2.0, 10.0, 0.10, 1.0)
    } else if model.starts_with("claude-sonnet-5") {
        (2.0, 10.0, 0.20, 1.0)
    } else if model.starts_with("claude-sonnet") {
        (3.0, 15.0, 0.30, 1.0)
    } else if is(&["claude-opus-5-6", "claude-opus-5-5"]) {
        (4.0, 20.0, 0.20, 2.0)
    } else if model.starts_with("claude-opus-5") {
        (5.0, 25.0, 0.50, 2.0)
    } else if model.starts_with("claude-opus-4-5") || model.starts_with("claude-opus-4-6") {
        (5.0, 25.0, 0.50, 6.0)
    } else if model.starts_with("claude-opus-4-7") || model.starts_with("claude-opus-4-8") {
        (5.0, 25.0, 0.50, 1.0)
    } else if model.starts_with("claude-opus") {
        (15.0, 75.0, 1.50, 1.0)
    } else if model.starts_with("claude-fable-5-2") || model.starts_with("claude-mythos-5-2") {
        (8.0, 40.0, 0.20, 2.0)
    } else if model.starts_with("claude-fable-5-1") || model.starts_with("claude-mythos-5-1") {
        (10.0, 50.0, 0.25, 1.0)
    } else if model.starts_with("claude-fable-5") || model.starts_with("claude-mythos-5") {
        (10.0, 50.0, 1.0, 1.0)
    } else if model.starts_with("claude-haiku-5-5") {
        if prompt_tokens > HAIKU_5_5_TIER_TOKENS {
            (0.50, 2.50, 0.05, 1.0)
        } else {
            (0.10, 0.50, 0.01, 1.0)
        }
    } else if model.starts_with("claude-haiku-4-5") {
        (1.0, 5.0, 0.10, 1.0)
    } else if model.starts_with("claude-haiku") {
        (0.80, 4.0, 0.08, 1.0)
    } else {
        return None;
    };
    let x = if fast { fast_x } else { 1.0 };
    Some(ModelPricing {
        input: input * x,
        cache_write_5m: input * 1.25 * x,
        cache_write_1h: input * 2.0 * x,
        cache_read: cache_read * x,
        output: output * x,
    })
}

/// USD cost of one model run. 0 for a model without a price.
pub(crate) fn token_cost(model: &str, speed: &str, tokens: &TokenCounts) -> f64 {
    let Some(pricing) = get_pricing_for_prompt(model, speed, tokens.prompt()) else {
        return 0.0;
    };
    (tokens.input as f64 * pricing.input
        + tokens.output as f64 * pricing.output
        + tokens.cache_write_5m as f64 * pricing.cache_write_5m
        + tokens.cache_write_1h as f64 * pricing.cache_write_1h
        + tokens.cache_read as f64 * pricing.cache_read)
        / 1_000_000.0
}

/// [`token_cost`] of one run whose cache writes were all for 5 minutes.
#[cfg(test)]
pub(crate) fn calculate_cost(
    model: &str,
    speed: &str,
    input: u64,
    output: u64,
    cache_write_5m: u64,
    cache_read: u64,
) -> f64 {
    let tokens = TokenCounts {
        input,
        output,
        cache_write_5m,
        cache_write_1h: 0,
        cache_read,
    };
    token_cost(model, speed, &tokens)
}

/// Token usage extracted from a single assistant message line.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct UsageEntry {
    /// `message.id`: the lines of one message share it.
    message_id: Option<String>,
    runs: Vec<BilledUsage>,
    timestamp: String,
    session_id: String,
    cwd: String,
}

/// Result of parsing a single JSONL line — dispatched by entry type.
enum ParsedLine {
    Usage(UsageEntry),
    Name(SessionNameInfo),
}

/// Session name extracted from a JSONL line.
enum SessionNameInfo {
    CustomTitle { session_id: String, title: String },
    FirstUserMessage { session_id: String, content: String },
}

/// Parse a JSONL line once and extract either usage data or session name info.
fn parse_line(line: &str) -> Option<ParsedLine> {
    use serde_json::Value;
    let obj: Value = serde_json::from_str(line).ok()?;
    let entry_type = obj.get("type").and_then(|v| v.as_str())?;

    match entry_type {
        "assistant" => {
            let msg = obj.get("message")?;
            let text = |value: &Value, key: &str| {
                value
                    .get(key)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            };
            Some(ParsedLine::Usage(UsageEntry {
                message_id: Some(text(msg, "id")).filter(|id| !id.is_empty()),
                runs: billed_usage(msg)?,
                timestamp: text(&obj, "timestamp"),
                session_id: text(&obj, "sessionId"),
                cwd: text(&obj, "cwd"),
            }))
        }
        "custom-title" => {
            let title = obj.get("customTitle").and_then(|v| v.as_str())?.to_string();
            let session_id = obj.get("sessionId").and_then(|v| v.as_str())?.to_string();
            if title.is_empty() {
                return None;
            }
            Some(ParsedLine::Name(SessionNameInfo::CustomTitle {
                session_id,
                title,
            }))
        }
        "user" => {
            let session_id = obj.get("sessionId").and_then(|v| v.as_str())?.to_string();
            let msg = obj.get("message")?;
            if msg.get("role").and_then(|v| v.as_str()) != Some("user") {
                return None;
            }
            let content = match msg.get("content") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|block| {
                        if block.get("type").and_then(|v| v.as_str()) == Some("text") {
                            block
                                .get("text")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string())
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => return None,
            };
            if super::parser::is_system_content(&content) {
                return None;
            }
            let cleaned = super::sanitize::strip_system_tags(&content);
            if cleaned.is_empty() {
                return None;
            }
            Some(ParsedLine::Name(SessionNameInfo::FirstUserMessage {
                session_id,
                content: cleaned,
            }))
        }
        _ => None,
    }
}

/// What one session used of one model on one day (stored in cache).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCostRecord {
    pub session_id: String,
    /// The git repository `project` is in (`session::repo`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_root: Option<String>,
    /// The linked worktree's folder name, when `project` was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    pub project: String,
    pub project_name: String,
    pub model: String,
    #[serde(default = "default_provider")]
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_kind: Option<String>,
    pub cost: f64,
    #[serde(default)]
    pub cost_available: bool,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub cached_input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub reasoning_output_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64, // input_tokens + output_tokens
    pub timestamp: String, // ISO 8601 — earliest assistant message
    pub date: String,      // "2026-02-28" derived from timestamp
    #[serde(default)]
    pub session_name: String, // custom title or first user message
    /// Set on a record from the local index whose session's source records
    /// are gone (M14). Left out of the JSON (and the cost cache) when false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub source_gone: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn default_provider() -> String {
    "claudeCode".to_string()
}

/// Aggregated cost data returned to the frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CostData {
    pub total_cost: f64,
    pub total_tokens: u64,
    /// Tokens whose provider/model has no local USD pricing table.
    pub unpriced_tokens: u64,
    pub daily_costs: Vec<DailyCost>,
    pub project_costs: Vec<ProjectCost>,
    pub model_costs: Vec<ModelCost>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyCost {
    pub date: String,
    pub cost: f64,
    pub sessions: Vec<SessionCostRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCost {
    pub project: String,
    pub project_name: String,
    pub total_cost: f64,
    pub sessions: Vec<SessionCostRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCost {
    pub model: String,
    pub display_name: String,
    #[serde(default = "default_provider")]
    pub provider: String,
    pub cost: f64,
    pub percentage: f64,
    pub total_tokens: u64,
    pub cost_available: bool,
}

/// Bump this when pricing or token counting logic changes to force cache rebuild.
const CACHE_VERSION: u32 = 8;

/// Threads that scan changed transcripts. Each streams its file but keeps
/// that file's usage entries until it ends, so this caps how many files'
/// entries are held at once.
const COST_SCAN_WORKERS: usize = 4;

/// Cache structure stored at ~/.claude/cost-cache.json
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CostCache {
    /// Cache format version — mismatches trigger full rebuild
    #[serde(default)]
    version: u32,
    /// What each transcript held when it was last read, by path. A deleted
    /// transcript keeps its entry.
    files: HashMap<String, CachedFile>,
}

impl CostCache {
    /// The cache at `path`, empty when missing, unreadable or of another
    /// version.
    fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|json| serde_json::from_str(&json).ok())
            .filter(|cache: &CostCache| cache.version == CACHE_VERSION)
            .unwrap_or(CostCache {
                version: CACHE_VERSION,
                files: HashMap::new(),
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedFile {
    len: u64,
    modified_nanos: u64,
    records: Vec<SessionCostRecord>,
}

/// Map a model ID to a short display name: "claude-opus-5-5" -> "Opus 5.5",
/// "claude-sonnet-4-5-20250929" -> "Sonnet 4.5", "claude-opus-4-6[1m]" -> "Opus 4.6".
fn model_display_name(model: &str) -> String {
    const FAMILIES: [(&str, &str); 5] = [
        ("claude-sonnet-", "Sonnet"),
        ("claude-opus-", "Opus"),
        ("claude-haiku-", "Haiku"),
        ("claude-fable-", "Fable"),
        ("claude-mythos-", "Mythos"),
    ];
    for (prefix, family) in FAMILIES {
        let Some(rest) = model.strip_prefix(prefix) else {
            continue;
        };
        let rest = rest.split(['[', '@']).next().unwrap_or("");
        // Version parts are 1-2 digits; a date suffix (8 digits) ends them.
        let version: Vec<&str> = rest
            .split('-')
            .take_while(|p| !p.is_empty() && p.len() <= 2 && p.bytes().all(|b| b.is_ascii_digit()))
            .collect();
        return if version.is_empty() {
            family.to_string()
        } else {
            format!("{} {}", family, version.join("."))
        };
    }
    model.to_string()
}

/// Extract the date portion "YYYY-MM-DD" from an ISO 8601 timestamp.
fn date_from_timestamp(ts: &str) -> String {
    ts.get(..10).unwrap_or("unknown").to_string()
}

/// The cost records of one transcript while its lines are read: one per
/// (session, date, model).
///
/// A message counts once, at the time of its first line and with the usage
/// of its last one: Claude Code repeats a message's usage on the line of
/// every content block.
#[derive(Debug, Clone, Default)]
struct CostScan {
    /// Messages not yet added to `records`, in file order.
    open: Vec<UsageEntry>,
    /// `message.id` → index in `open`.
    open_at: HashMap<String, usize>,
    /// The messages before them ([`Self::settle`]), added up. Their project
    /// and names are filled in by [`Self::finish`].
    records: Records,
    /// [`id_hash`] of every message id in `records`.
    settled: HashSet<u64>,
    /// A settled message had another line, so its usage may have changed:
    /// `records` cannot be used and the file has to be read again.
    reopened: bool,
    cwd_by_session: HashMap<String, String>,
    custom_titles: HashMap<String, String>,
    /// The start of the first user message, one character longer than a
    /// session name shows.
    first_user_msg: HashMap<String, String>,
}

/// Characters of the first user message that name a session without a title.
const NAME_CHARS: usize = 40;

/// Messages [`CostScan::settle`] leaves open. The lines of one message
/// follow each other closely; this leaves room for a few in between.
const OPEN_MESSAGES: usize = 64;

/// The first 8 bytes of the id's SHA-256: two ids that share them only cost
/// a full read. Stable between builds, as it is stored.
fn id_hash(id: &str) -> u64 {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(id.as_bytes());
    u64::from_be_bytes(digest[..8].try_into().unwrap_or_default())
}

impl CostScan {
    fn ingest(&mut self, line: Option<ParsedLine>) {
        match line {
            Some(ParsedLine::Usage(entry)) => {
                if entry.session_id.is_empty() {
                    return;
                }
                if !entry.cwd.is_empty() && !self.cwd_by_session.contains_key(&entry.session_id) {
                    self.cwd_by_session
                        .insert(entry.session_id.clone(), entry.cwd.clone());
                }
                let Some(id) = &entry.message_id else {
                    self.open.push(entry);
                    return;
                };
                if let Some(&at) = self.open_at.get(id) {
                    self.open[at].runs = entry.runs;
                } else if !self.settled.is_empty() && self.settled.contains(&id_hash(id)) {
                    self.reopened = true;
                } else {
                    self.open_at.insert(id.clone(), self.open.len());
                    self.open.push(entry);
                }
            }
            Some(ParsedLine::Name(SessionNameInfo::CustomTitle { session_id, title })) => {
                self.custom_titles.insert(session_id, title);
            }
            Some(ParsedLine::Name(SessionNameInfo::FirstUserMessage {
                session_id,
                content,
            })) => {
                self.first_user_msg
                    .entry(session_id)
                    .or_insert_with(|| content.chars().take(NAME_CHARS + 1).collect());
            }
            None => {}
        }
    }

    /// Adds all but the last `keep` open messages to the records.
    fn settle(&mut self, keep: usize) {
        let count = self.open.len().saturating_sub(keep);
        if count == 0 {
            return;
        }
        for message in self.open.drain(..count) {
            if let Some(id) = &message.message_id {
                self.settled.insert(id_hash(id));
            }
            self.records.add_message(&message);
        }
        self.open_at = self
            .open
            .iter()
            .enumerate()
            .filter_map(|(at, message)| Some((message.message_id.clone()?, at)))
            .collect();
    }

    /// The records of every message read, sorted.
    fn finish(mut self) -> Vec<SessionCostRecord> {
        for message in &self.open {
            self.records.add_message(message);
        }
        // Resolve session name: custom title > first user message (truncated) > empty
        let session_name = |session_id: &str| -> String {
            if let Some(title) = self.custom_titles.get(session_id) {
                return title.clone();
            }
            let Some(message) = self.first_user_msg.get(session_id) else {
                return String::new();
            };
            let truncated: String = message.chars().take(NAME_CHARS).collect();
            if truncated.len() < message.len() {
                format!("{}…", truncated)
            } else {
                truncated
            }
        };
        let mut records = self.records.into_vec();
        for record in &mut records {
            record.project = self
                .cwd_by_session
                .get(&record.session_id)
                .cloned()
                .unwrap_or_default();
            record.project_name = project_name_from_path(&record.project);
            record.session_name = session_name(&record.session_id);
        }
        records
    }
}

/// A [`CostScan`] as [`ResumeStore`] keeps it, after [`CostScan::settle`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredScan {
    open: Vec<UsageEntry>,
    records: Vec<SessionCostRecord>,
    /// The bits of each record's `cost`: a number read back from JSON can
    /// differ in its last digit, and these are added to.
    cost_bits: Vec<u64>,
    settled: Vec<u64>,
    cwd_by_session: HashMap<String, String>,
    custom_titles: HashMap<String, String>,
    first_user_msg: HashMap<String, String>,
    /// When the whole part of the file counted here was last read or
    /// checked, in milliseconds since 1970.
    checked_at: u64,
}

impl StoredScan {
    fn from_scan(scan: &CostScan, checked_at: u64) -> Self {
        Self {
            checked_at,
            open: scan.open.clone(),
            records: scan.records.0.values().cloned().collect(),
            cost_bits: scan.records.0.values().map(|r| r.cost.to_bits()).collect(),
            settled: scan.settled.iter().copied().collect(),
            cwd_by_session: scan.cwd_by_session.clone(),
            custom_titles: scan.custom_titles.clone(),
            first_user_msg: scan.first_user_msg.clone(),
        }
    }

    fn into_scan(self) -> CostScan {
        let mut scan = CostScan {
            open: self.open,
            open_at: HashMap::new(),
            records: Records::default(),
            settled: self.settled.into_iter().collect(),
            reopened: false,
            cwd_by_session: self.cwd_by_session,
            custom_titles: self.custom_titles,
            first_user_msg: self.first_user_msg,
        };
        for (mut record, cost) in self.records.into_iter().zip(self.cost_bits) {
            record.cost = f64::from_bits(cost);
            scan.records.add(record);
        }
        scan.open_at = scan
            .open
            .iter()
            .enumerate()
            .filter_map(|(at, message)| Some((message.message_id.clone()?, at)))
            .collect();
        scan
    }
}

/// Transcripts from this size on are read on from where the last read ended
/// when they grew.
const RESUME_MIN_BYTES: u64 = 1024 * 1024;

/// A transcript that has not changed for this long is not kept in the
/// [`ResumeStore`]: most never grow again, and one that does is read whole
/// once.
const RESUME_MAX_AGE_NANOS: u64 = 3 * 24 * 60 * 60 * 1_000_000_000;

/// Transcripts from this size on may be read on several threads. That costs
/// more than reading files side by side, one thread each, so it is only for
/// one that would still be read when all others are done.
const PARALLEL_MIN_BYTES: u64 = 128 * 1024 * 1024;

/// How long a kept read end is trusted after the start and end of its part of
/// the transcript were checked, before that whole part is checked again.
const RESUME_FULL_CHECK_MILLIS: u64 = 10 * 60 * 1000;

/// Layout of [`ResumeStore`]. Bump [`CACHE_VERSION`] for a change to pricing
/// or counting: it drops this file's entries too.
const RESUME_VERSION: u32 = 1;

/// Where the read of each large, recent transcript ended, and what was
/// counted up to there. It stands beside the cost cache in a file of its
/// own, read only when a large transcript changed, and can be deleted at
/// any time.
#[derive(Debug, Serialize, Deserialize)]
struct ResumeStore {
    version: u32,
    cache_version: u32,
    /// By transcript path.
    files: HashMap<String, StoredEntry<StoredScan>>,
}

impl ResumeStore {
    fn path(cache_path: &Path) -> PathBuf {
        cache_path.with_extension("resume.json")
    }

    /// The store at `path`, empty when missing, unreadable or of another
    /// version.
    fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok())
            .filter(|store: &ResumeStore| {
                store.version == RESUME_VERSION && store.cache_version == CACHE_VERSION
            })
            .unwrap_or(ResumeStore {
                version: RESUME_VERSION,
                cache_version: CACHE_VERSION,
                files: HashMap::new(),
            })
    }
}

/// The cost records of the transcript at `path`. `None` when it cannot be
/// opened.
fn scan_file(path: &Path) -> Option<Vec<SessionCostRecord>> {
    // Stream line by line: a live transcript can be hundreds of MB.
    let file = std::fs::File::open(path).ok()?;
    let lines = std::io::BufRead::lines(std::io::BufReader::new(file)).map_while(Result::ok);
    let mut scan = CostScan::default();
    for line in lines {
        scan.ingest(parse_line(&line));
    }
    Some(scan.finish())
}

/// [`scan_file`] for a large transcript: only what it gained since `previous`
/// was stored, or all of it on up to `threads` threads. Also returns where
/// this read ended. `None` when it cannot be read this way.
fn scan_large_file(
    path: &Path,
    previous: Option<StoredEntry<StoredScan>>,
    threads: usize,
) -> Option<(Vec<SessionCostRecord>, Option<StoredEntry<StoredScan>>)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = open_regular(path).ok()?;
    let stamp = FileVersion::from_metadata(&file.metadata().ok()?).ok()?;
    let now = std::time::Instant::now();
    let wall_now = unix_millis();
    let mut checked_at = wall_now;

    let resumed = previous.and_then(|previous| {
        let last_check = previous.value.checked_at;
        let mut previous = IncrementalEntry::from_stored(previous, StoredScan::into_scan, now);
        if wall_now.abs_diff(last_check) >= RESUME_FULL_CHECK_MILLIS {
            previous.next_full_verify_offset = 0;
        } else {
            checked_at = last_check;
        }
        advance_incremental_entry(previous, &file, stamp, now, |mut scan, lines| {
            for line in lines {
                scan.ingest(parse_line(line));
            }
            scan
        })
        .filter(|entry| !entry.value.reopened)
    });
    let mut entry = match resumed {
        Some(entry) => entry,
        None => {
            checked_at = wall_now;
            // `scan_file` stops at a line that is not UTF-8; leave such a
            // file to it.
            let mut readable = true;
            let entry = build_incremental_entry_parallel(
                &file,
                stamp,
                now,
                threads,
                CostScan::default(),
                |line| std::str::from_utf8(line).map(parse_line),
                |scan, line| match line {
                    Ok(line) => scan.ingest(line),
                    Err(_) => readable = false,
                },
            )
            .ok()?;
            if !readable {
                return None;
            }
            entry
        }
    };

    let mut scan = entry.value.clone();
    if entry.offset < stamp.len {
        // The last line while it has no newline yet.
        let mut rest = Vec::new();
        file.seek(SeekFrom::Start(entry.offset)).ok()?;
        (&file)
            .take(stamp.len - entry.offset)
            .read_to_end(&mut rest)
            .ok()?;
        for line in std::str::from_utf8(&rest).unwrap_or_default().lines() {
            scan.ingest(parse_line(line));
        }
        if scan.reopened {
            return None;
        }
    }
    entry.value.settle(OPEN_MESSAGES);
    Some((
        scan.finish(),
        entry.to_stored(|scan| StoredScan::from_scan(scan, checked_at)),
    ))
}

/// Claude Code cost records, one per (session, date, model).
#[derive(Debug, Clone, Default)]
struct Records(BTreeMap<(String, String, String), SessionCostRecord>);

impl Records {
    /// Add what `message` was billed. The session fields are left empty.
    fn add_message(&mut self, message: &UsageEntry) {
        for run in &message.runs {
            let tokens = &run.tokens;
            self.add(SessionCostRecord {
                session_id: message.session_id.clone(),
                repo_root: None,
                worktree: None,
                project: String::new(),
                project_name: String::new(),
                model: run.model.clone(),
                provider: default_provider(),
                surface: None,
                agent_kind: None,
                cost: token_cost(&run.model, &run.speed, tokens),
                cost_available: get_pricing(&run.model, &run.speed).is_some(),
                input_tokens: tokens.input,
                cached_input_tokens: tokens.cache_read,
                output_tokens: tokens.output,
                reasoning_output_tokens: 0,
                total_tokens: tokens.input + tokens.output,
                timestamp: message.timestamp.clone(),
                date: date_from_timestamp(&message.timestamp),
                session_name: String::new(),
                source_gone: false,
            });
        }
    }

    /// Add `record` to the one of the same session, date and model. The
    /// first one added gives the session fields.
    fn add(&mut self, record: SessionCostRecord) {
        let key = (
            record.session_id.clone(),
            record.date.clone(),
            record.model.clone(),
        );
        match self.0.entry(key) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(record);
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                let into = slot.get_mut();
                into.cost += record.cost;
                into.cost_available |= record.cost_available;
                into.input_tokens += record.input_tokens;
                into.cached_input_tokens += record.cached_input_tokens;
                into.output_tokens += record.output_tokens;
                into.total_tokens += record.total_tokens;
                if record.timestamp < into.timestamp {
                    into.timestamp = record.timestamp;
                }
            }
        }
    }

    fn into_vec(self) -> Vec<SessionCostRecord> {
        self.0.into_values().collect()
    }
}

pub(crate) fn codex_cost_records(home_dir: &std::path::Path) -> Vec<SessionCostRecord> {
    super::codex_archive::load_default_listing(home_dir)
        .into_iter()
        .filter(|snapshot| !snapshot.is_internal())
        .flat_map(|snapshot| {
            let project_name = project_name_from_path(&snapshot.cwd);
            // Prefer Codex's UI thread name, then retain the transcript display
            // fallback for sessions that predate or lack the local index entry.
            let session_name = super::codex::get_cached_codex_thread_title(&snapshot.thread_id)
                .unwrap_or_else(|| {
                    let truncated: String = snapshot.display.chars().take(40).collect();
                    if snapshot.display.chars().count() > 40 {
                        format!("{truncated}…")
                    } else {
                        truncated
                    }
                });
            snapshot.token_days.into_iter().map(move |day| {
                let estimated_cost = estimate_codex_cost(
                    &day.model,
                    day.usage.input_tokens,
                    day.usage.cached_input_tokens,
                    day.usage.output_tokens,
                );
                SessionCostRecord {
                    session_id: snapshot.thread_id.clone(),
                    repo_root: None,
                    worktree: None,
                    project: snapshot.cwd.clone(),
                    project_name: project_name.clone(),
                    model: day.model,
                    provider: "codex".to_string(),
                    surface: Some(snapshot.surface.as_str().to_string()),
                    agent_kind: Some(snapshot.agent_kind.as_str().to_string()),
                    cost: estimated_cost.unwrap_or_default(),
                    cost_available: estimated_cost.is_some(),
                    input_tokens: day.usage.input_tokens,
                    cached_input_tokens: day.usage.cached_input_tokens,
                    output_tokens: day.usage.output_tokens,
                    reasoning_output_tokens: day.usage.reasoning_output_tokens,
                    total_tokens: day.usage.total_tokens,
                    timestamp: day.timestamp,
                    date: day.date,
                    session_name: session_name.clone(),
                    source_gone: false,
                }
            })
        })
        .collect()
}

/// Load cache from disk, scan new/modified files, update cache, return aggregated CostData.
/// Sessions whose records are gone come from the local index at its default
/// path (read only, never created here).
pub fn get_cost_data() -> Result<CostData, String> {
    let home_dir = dirs::home_dir().ok_or("Failed to get home directory")?;
    let cache_path = home_dir.join(".claude").join("cost-cache.json");
    let index_path = super::local_index::default_index_path();
    get_cost_data_with_index(&home_dir, &cache_path, index_path.as_deref())
}

/// [`get_cost_data_in`] with the cost rows of the local index's gone
/// sessions (marked `source_gone`) added before aggregation, so the totals
/// include them. A session with any live record takes nothing from the
/// index. `None`, a missing index or an unreadable one: the live data as
/// it is.
pub fn get_cost_data_with_index(
    home_dir: &std::path::Path,
    cache_path: &std::path::Path,
    index_path: Option<&std::path::Path>,
) -> Result<CostData, String> {
    let records = session_records_in(home_dir, cache_path)?;
    let mut records = super::local_index::read::merge_cost_records(records, index_path);
    super::local_index::read::annotate_cost_records(&mut records, index_path);
    Ok(aggregate(&records))
}

/// `get_cost_data` for the user home `home_dir`, with its cache at
/// `cache_path`. The engine keeps its own cache file, so it never races the
/// GUI's writes to `~/.claude/cost-cache.json`.
pub fn get_cost_data_in(
    home_dir: &std::path::Path,
    cache_path: &std::path::Path,
) -> Result<CostData, String> {
    let sessions = session_records_in(home_dir, cache_path)?;
    Ok(aggregate(&sessions))
}

/// The flat cost records that [`get_cost_data_in`] aggregates: one per
/// (session, day) for Pi, one per (session, day, model) for Claude Code and
/// Codex. Updates the Claude Code cache at `cache_path` as
/// [`get_cost_data_in`] does.
pub fn session_records_in(
    home_dir: &std::path::Path,
    cache_path: &std::path::Path,
) -> Result<Vec<SessionCostRecord>, String> {
    session_records_with(super::adapters::registry(), home_dir, cache_path)
}

/// [`session_records_in`] from the providers of `registry` with the `cost`
/// capability, in display order. A provider's error is the whole call's.
pub(crate) fn session_records_with(
    registry: &super::adapters::Registry,
    home_dir: &std::path::Path,
    cache_path: &std::path::Path,
) -> Result<Vec<SessionCostRecord>, String> {
    let mut sessions = Vec::new();
    for adapter in registry.adapters().filter(|a| a.capabilities().cost) {
        sessions.extend(adapter.cost_records(home_dir, cache_path)?);
    }
    Ok(sessions)
}

/// A transcript below `~/.claude/projects/<project>/`.
struct Transcript {
    path: PathBuf,
    /// The path below the project folder: the same transcript when Claude
    /// Code moves it to another project folder.
    name: PathBuf,
}

/// The session transcripts `<project>/<id>.jsonl` and the subagent
/// transcripts anywhere below `<project>/<id>/subagents/`. Subagent links
/// are skipped: they point at a transcript that is listed by itself.
fn claude_transcripts(projects_dir: &Path) -> Vec<Transcript> {
    fn entries(dir: &Path) -> impl Iterator<Item = std::fs::DirEntry> {
        std::fs::read_dir(dir).into_iter().flatten().flatten()
    }
    fn is_dir(entry: &std::fs::DirEntry) -> bool {
        entry.file_type().is_ok_and(|kind| kind.is_dir())
    }
    fn is_jsonl(path: &Path) -> bool {
        path.extension().and_then(|e| e.to_str()) == Some("jsonl")
    }
    fn is_agent(path: &Path) -> bool {
        path.file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|stem| stem.starts_with("agent-"))
    }

    let mut paths = Vec::new();
    for project in entries(projects_dir).map(|entry| entry.path()) {
        let mut found = Vec::new();
        let mut folders = Vec::new();
        for entry in entries(&project) {
            let path = entry.path();
            if is_dir(&entry) {
                folders.push(path.join("subagents"));
            } else if is_jsonl(&path)
                && !is_agent(&path)
                && path
                    .file_stem()
                    .is_some_and(|stem| stem.to_string_lossy().contains('-'))
            {
                found.push(path);
            }
        }
        while let Some(folder) = folders.pop() {
            for entry in entries(&folder) {
                let path = entry.path();
                if is_dir(&entry) {
                    folders.push(path);
                } else if is_jsonl(&path)
                    && is_agent(&path)
                    && entry.file_type().is_ok_and(|kind| kind.is_file())
                {
                    found.push(path);
                }
            }
        }
        paths.extend(found.into_iter().map(|path| Transcript {
            name: path.strip_prefix(&project).unwrap_or(&path).to_path_buf(),
            path,
        }));
    }
    paths
}

/// The session whose subagent wrote the transcript at `path`:
/// `<project>/<id>/subagents/…`. `None` for a session's own transcript.
fn parent_session(path: &Path, projects_dir: &Path) -> Option<String> {
    let mut parts = path.strip_prefix(projects_dir).ok()?.components().skip(1);
    let session = parts.next()?;
    parts.next()?;
    Some(session.as_os_str().to_string_lossy().into_owned())
}

/// Claude Code's cost records: every transcript under `~/.claude/projects/`,
/// through the cache at `cache_path`, which is updated. One record per
/// session, day and model; a session's subagents count towards it.
///
/// Known limit: a message is counted once per file. A forked session that
/// copies its parent's messages counts them again.
pub(crate) fn claude_cost_records(
    home_dir: &Path,
    cache_path: &Path,
) -> Result<Vec<SessionCostRecord>, String> {
    let projects_dir = home_dir.join(".claude").join("projects");
    let mut cache = CostCache::load(cache_path);
    let transcripts = claude_transcripts(&projects_dir);

    // Files that are new or changed since they were cached.
    let to_scan: Vec<(String, &Path, u64, u64)> = transcripts
        .iter()
        .filter_map(|transcript| {
            let version = FileVersion::read(&transcript.path).ok()?;
            let modified = u64::try_from(version.modified_nanos).unwrap_or(u64::MAX);
            let key = transcript.path.to_string_lossy().into_owned();
            let unchanged = cache.files.get(&key).is_some_and(|cached| {
                cached.len == version.len && cached.modified_nanos == modified
            });
            (!unchanged).then_some((key, transcript.path.as_path(), version.len, modified))
        })
        .collect();

    let scanned = scan_changed_files(cache_path, &transcripts, to_scan);

    // A cached file that is gone but now sits in another project folder was
    // moved: its old entry would count it twice.
    let present: HashSet<&Path> = transcripts.iter().map(|t| t.path.as_path()).collect();
    let names: HashSet<&Path> = transcripts.iter().map(|t| t.name.as_path()).collect();
    let before = cache.files.len();
    cache.files.retain(|key, _| {
        let path = Path::new(key);
        let name: PathBuf = path
            .strip_prefix(&projects_dir)
            .unwrap_or(path)
            .components()
            .skip(1)
            .collect();
        present.contains(path) || !names.contains(name.as_path())
    });
    let changed = !scanned.is_empty() || cache.files.len() != before;
    cache.files.extend(scanned);

    if changed {
        if let Ok(json) = serde_json::to_string(&cache) {
            let _ = replace_file(cache_path, json.as_bytes());
        }
    }
    Ok(session_records(cache.files, &projects_dir))
}

fn unix_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |now| u64::try_from(now.as_millis()).unwrap_or(u64::MAX))
}

/// Scans the changed transcripts `files` (path, length and change time as in
/// [`claude_cost_records`]), and updates the [`ResumeStore`] beside
/// `cache_path` when one of them is large.
fn scan_changed_files(
    cache_path: &Path,
    transcripts: &[Transcript],
    mut files: Vec<(String, &Path, u64, u64)>,
) -> Vec<(String, CachedFile)> {
    // The largest first, so that no worker is left alone with one at the end.
    files.sort_by_key(|(_, _, len, _)| std::cmp::Reverse(*len));
    let store_path = ResumeStore::path(cache_path);
    let any_large = files
        .first()
        .is_some_and(|(_, _, len, _)| *len >= RESUME_MIN_BYTES);
    let store = any_large.then(|| Mutex::new(ResumeStore::load(&store_path)));
    let oldest = unix_millis()
        .saturating_mul(1_000_000)
        .saturating_sub(RESUME_MAX_AGE_NANOS);
    let cores = super::parallel_lines::all_threads();

    let scan = |(key, path, len, modified_nanos): &(String, &Path, u64, u64), threads: usize| {
        let lock = |store| Mutex::lock(store).unwrap_or_else(|e| e.into_inner());
        let previous = store.as_ref().and_then(|s| lock(s).files.remove(key));
        // Where the read of a small or old transcript ended is not kept, and
        // finding it out means reading the file twice.
        let recent = *len >= RESUME_MIN_BYTES && *modified_nanos >= oldest;
        let large = if recent || previous.is_some() || threads > 1 {
            scan_large_file(path, previous, threads)
        } else {
            None
        };
        let records = match large {
            Some((records, end)) => {
                if let (Some(end), Some(store)) = (end.filter(|_| recent), &store) {
                    lock(store).files.insert(key.clone(), end);
                }
                records
            }
            None => scan_file(path)?,
        };
        let file = CachedFile {
            len: *len,
            modified_nanos: *modified_nanos,
            records,
        };
        Some((key.clone(), file))
    };

    let workers = cores.min(COST_SCAN_WORKERS);
    let mut rest = files.as_slice();
    let mut left: u64 = files.iter().map(|(_, _, len, _)| len).sum();
    let mut scanned = Vec::new();
    while let Some((file, others)) = rest.split_first() {
        if file.2 < PARALLEL_MIN_BYTES || file.2 <= left / workers as u64 {
            break;
        }
        scanned.extend(scan(file, cores));
        left -= file.2;
        rest = others;
    }

    // A few workers share the file list, so only a few transcripts are in
    // memory at once, whatever the number of changed files.
    let next = AtomicUsize::new(0);
    let workers = workers.min(rest.len());
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut scanned = Vec::new();
                    while let Some(file) = rest.get(next.fetch_add(1, Ordering::Relaxed)) {
                        scanned.extend(scan(file, 1));
                    }
                    scanned
                })
            })
            .collect();
        for worker in workers {
            match worker.join() {
                Ok(files) => scanned.extend(files),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
    });

    if let Some(store) = store {
        let mut store = store.into_inner().unwrap_or_else(|e| e.into_inner());
        let present: HashSet<&Path> = transcripts.iter().map(|t| t.path.as_path()).collect();
        store.files.retain(|key, entry| {
            present.contains(Path::new(key)) && entry.modified_nanos() >= oldest
        });
        if let Ok(json) = serde_json::to_vec(&store) {
            let _ = replace_file(&store_path, &json);
        }
    }
    scanned
}

/// The records of all `files`, with each subagent's usage added to the
/// session that started it. Subagents of a session whose own transcript was
/// deleted before it was cached are left out: a part of a session must not
/// stand in for the whole one that the local index may still hold.
fn session_records(
    files: HashMap<String, CachedFile>,
    projects_dir: &Path,
) -> Vec<SessionCostRecord> {
    let mut files: Vec<(String, CachedFile)> = files.into_iter().collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let own: HashSet<String> = files
        .iter()
        .filter_map(|(key, _)| {
            let path = Path::new(key);
            match parent_session(path, projects_dir) {
                Some(_) => None,
                None => path.file_stem().map(|id| id.to_string_lossy().into_owned()),
            }
        })
        .collect();
    let (subagents, sessions): (Vec<_>, Vec<_>) = files
        .into_iter()
        .map(|(key, file)| (parent_session(Path::new(&key), projects_dir), file.records))
        .partition(|(parent, _)| parent.is_some());

    let mut records = Records::default();
    // Project, its name and the session name, by session.
    let mut fields: HashMap<String, (String, String, String)> = HashMap::new();
    for record in sessions.into_iter().flat_map(|(_, records)| records) {
        fields.entry(record.session_id.clone()).or_insert_with(|| {
            (
                record.project.clone(),
                record.project_name.clone(),
                record.session_name.clone(),
            )
        });
        records.add(record);
    }
    for (parent, subagent_records) in subagents {
        let Some(parent) = parent.filter(|id| own.contains(id)) else {
            continue;
        };
        for mut record in subagent_records {
            record.session_id = parent.clone();
            // A subagent may work in a folder of its own, and its first
            // message is not the session's.
            record.session_name = String::new();
            if let Some((project, project_name, session_name)) = fields.get(&record.session_id) {
                record.project = project.clone();
                record.project_name = project_name.clone();
                record.session_name = session_name.clone();
            }
            records.add(record);
        }
    }
    records.into_vec()
}

/// Temp files of [`replace_file`] older than this are left from a crash and
/// removed by the next write.
const STALE_TEMP_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Write `bytes` to a uniquely named file next to `path`, then rename it
/// over `path`: a reader (the app, `c9watch index update`, another pass)
/// sees the old file or the new one, never a half-written one. Two writers
/// each rename a whole file; the last one wins.
///
/// - A symbolic link at `path` is followed: its target is replaced and the
///   link stays.
/// - On Unix the temp file is created with mode 0600, then given the
///   replaced file's mode when there is one, so the result is never more
///   permissive than before (the cache holds prompt prefixes). A new file
///   stays 0600.
/// - Temp files of this name older than [`STALE_TEMP_AGE`] (left by a
///   crash between write and rename) are removed first.
fn replace_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let path = resolve_links(path)?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    remove_stale_temps(&path, &name);
    let existing = std::fs::metadata(&path).ok().map(|meta| meta.permissions());
    let temp = path.with_file_name(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = options
        .open(&temp)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| match existing {
            Some(permissions) => std::fs::set_permissions(&temp, permissions),
            None => Ok(()),
        })
        .and_then(|()| std::fs::rename(&temp, &path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// `path` with symbolic links followed (at most 40, as the kernel does),
/// the last one resolved even when its target does not exist yet.
fn resolve_links(path: &std::path::Path) -> std::io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = std::fs::read_link(&current)?;
                current = match current.parent() {
                    Some(parent) if target.is_relative() => parent.join(target),
                    _ => target,
                };
            }
            _ => return Ok(current),
        }
    }
    Err(std::io::Error::other(format!(
        "too many symbolic links at {}",
        path.display()
    )))
}

/// Remove `.{name}.*.tmp` regular files next to `path` older than
/// [`STALE_TEMP_AGE`]. Best effort.
fn remove_stale_temps(path: &std::path::Path, name: &str) {
    let Some(dir) = path.parent() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let prefix = format!(".{name}.");
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if !file_name.starts_with(&prefix) || !file_name.ends_with(".tmp") {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let stale = meta
            .modified()
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age >= STALE_TEMP_AGE);
        if meta.is_file() && stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Newest first; records of one time by session and model, so two runs print
/// the same order.
fn newest_first(records: &mut [SessionCostRecord]) {
    records.sort_by(|a, b| {
        b.timestamp
            .cmp(&a.timestamp)
            .then_with(|| a.session_id.cmp(&b.session_id))
            .then_with(|| a.model.cmp(&b.model))
    });
}

/// Aggregate flat session records into the CostData structure.
pub(crate) fn aggregate(sessions: &[SessionCostRecord]) -> CostData {
    let total_cost: f64 = sessions.iter().map(|s| s.cost).sum();
    let total_tokens: u64 = sessions.iter().map(|s| s.total_tokens).sum();
    let unpriced_tokens: u64 = sessions
        .iter()
        .filter(|session| !session.cost_available)
        .map(|session| session.total_tokens)
        .sum();

    // --- Daily costs (sorted newest first) ---
    let mut by_date: HashMap<String, Vec<SessionCostRecord>> = HashMap::new();
    for s in sessions {
        by_date.entry(s.date.clone()).or_default().push(s.clone());
    }
    let mut daily_costs: Vec<DailyCost> = by_date
        .into_iter()
        .map(|(date, mut sess)| {
            newest_first(&mut sess);
            let cost = sess.iter().map(|s| s.cost).sum();
            DailyCost {
                date,
                cost,
                sessions: sess,
            }
        })
        .collect();
    daily_costs.sort_by(|a, b| b.date.cmp(&a.date));

    // --- Project costs (sorted by total cost desc) ---
    // A project is the git repository when the record knows it, so the
    // worktrees of one repository add up together; else the folder.
    let mut by_project: HashMap<String, Vec<SessionCostRecord>> = HashMap::new();
    for s in sessions {
        by_project
            .entry(s.repo_root.clone().unwrap_or_else(|| s.project.clone()))
            .or_default()
            .push(s.clone());
    }
    let mut project_costs: Vec<ProjectCost> = by_project
        .into_iter()
        .map(|(project, mut sess)| {
            newest_first(&mut sess);
            let total = sess.iter().map(|s| s.cost).sum();
            let project_name = match sess.first() {
                Some(first) if first.repo_root.is_some() => super::repo::RepoIdentity {
                    root: project.clone(),
                    worktree: None,
                }
                .name(),
                Some(first) => first.project_name.clone(),
                None => String::new(),
            };
            ProjectCost {
                project,
                project_name,
                total_cost: total,
                sessions: sess,
            }
        })
        .collect();
    // Projects of one cost by path, so two runs print the same order.
    project_costs.sort_by(|a, b| {
        b.total_cost
            .partial_cmp(&a.total_cost)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.project.cmp(&b.project))
    });

    // --- Model costs (sorted by cost desc) ---
    let mut by_model: HashMap<(String, String), (f64, u64, bool)> = HashMap::new();
    for s in sessions {
        let entry = by_model
            .entry((s.provider.clone(), s.model.clone()))
            .or_insert((0.0, 0, false));
        entry.0 += s.cost;
        entry.1 += s.total_tokens;
        entry.2 |= s.cost_available;
    }
    let mut model_costs: Vec<ModelCost> = by_model
        .into_iter()
        .map(
            |((provider, model), (cost, model_tokens, cost_available))| {
                let pct = if total_cost > 0.0 {
                    cost / total_cost * 100.0
                } else {
                    0.0
                };
                ModelCost {
                    display_name: model_display_name(&model),
                    model,
                    provider,
                    cost,
                    percentage: pct,
                    total_tokens: model_tokens,
                    cost_available,
                }
            },
        )
        .collect();
    // Models of one cost by provider and name, for the same reason.
    model_costs.sort_by(|a, b| {
        b.cost
            .partial_cmp(&a.cost)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.provider.cmp(&b.provider))
            .then_with(|| a.model.cmp(&b.model))
    });

    CostData {
        total_cost,
        total_tokens,
        unpriced_tokens,
        daily_costs,
        project_costs,
        model_costs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_rates(model: &str, speed: &str, want: (f64, f64, f64, f64)) {
        let p = get_pricing(model, speed).unwrap_or_else(|| panic!("{model} has no price"));
        let got = (p.input, p.cache_write_5m, p.cache_read, p.output);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(
            close(got.0, want.0)
                && close(got.1, want.1)
                && close(got.2, want.2)
                && close(got.3, want.3),
            "{model} {speed}: got {got:?}, want {want:?} (input, cache write, cache read, output)"
        );
    }

    #[test]
    fn current_models_use_the_api_price_table() {
        // (input, 5-minute cache write, cache read, output) USD per MTok.
        assert_rates("claude-opus-5-5", "standard", (4.0, 5.0, 0.20, 20.0));
        assert_rates("claude-opus-5", "standard", (5.0, 6.25, 0.50, 25.0));
        assert_rates("claude-opus-4-8", "standard", (5.0, 6.25, 0.50, 25.0));
        assert_rates("claude-opus-4-7", "standard", (5.0, 6.25, 0.50, 25.0));
        assert_rates("claude-sonnet-5-5", "standard", (2.0, 2.50, 0.10, 10.0));
        assert_rates("claude-sonnet-5", "standard", (2.0, 2.50, 0.20, 10.0));
        assert_rates("claude-sonnet-4-6", "standard", (3.0, 3.75, 0.30, 15.0));
        assert_rates("claude-haiku-5-5", "standard", (0.10, 0.125, 0.01, 0.50));
        assert_rates("claude-fable-5-2", "standard", (8.0, 10.0, 0.20, 40.0));
        assert_rates("claude-mythos-5-2", "standard", (8.0, 10.0, 0.20, 40.0));
        assert_rates("claude-fable-5-1", "standard", (10.0, 12.50, 0.25, 50.0));
        assert_rates("claude-fable-5", "standard", (10.0, 12.50, 1.0, 50.0));
    }

    #[test]
    fn fast_mode_prices_current_models() {
        assert_rates("claude-opus-5-5", "fast", (8.0, 10.0, 0.40, 40.0));
        assert_rates("claude-opus-5", "fast", (10.0, 12.50, 1.0, 50.0));
        assert_rates("claude-fable-5-2", "fast", (16.0, 20.0, 0.40, 80.0));
        // Opus 4.8 has no fast mode: a "fast" line is priced as standard.
        assert_rates("claude-opus-4-8", "fast", (5.0, 6.25, 0.50, 25.0));
    }

    #[test]
    fn haiku_5_5_bills_the_higher_rate_above_100k_prompt_tokens() {
        // 100K prompt tokens or fewer: $0.10 in, $0.50 out.
        let low = calculate_cost("claude-haiku-5-5", "standard", 100_000, 1_000_000, 0, 0);
        assert!((low - (0.01 + 0.50)).abs() < 1e-9, "got {low}");
        // Cache tokens count toward the prompt: $0.50 in, $2.50 out.
        let high = calculate_cost("claude-haiku-5-5", "standard", 1_000, 1_000_000, 0, 100_000);
        let want = (1_000.0 * 0.50 + 100_000.0 * 0.05) / 1e6 + 2.50;
        assert!((high - want).abs() < 1e-9, "got {high}, want {want}");
    }

    #[test]
    fn model_display_name_keeps_the_version() {
        assert_eq!(model_display_name("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(model_display_name("claude-opus-5"), "Opus 5");
        assert_eq!(
            model_display_name("claude-sonnet-4-5-20250929"),
            "Sonnet 4.5"
        );
        assert_eq!(model_display_name("claude-opus-4-6[1m]"), "Opus 4.6");
        assert_eq!(model_display_name("claude-haiku-5-5"), "Haiku 5.5");
        assert_eq!(model_display_name("claude-fable-5-2"), "Fable 5.2");
        assert_eq!(model_display_name("claude-opus-4-20250514"), "Opus 4");
        assert_eq!(model_display_name("gpt-5"), "gpt-5");
    }

    #[test]
    fn test_get_pricing_sonnet_variants() {
        assert!(get_pricing("claude-sonnet-4-6", "standard").is_some());
        assert!(get_pricing("claude-sonnet-4-5-20250929", "standard").is_some());
    }

    #[test]
    fn test_get_pricing_opus() {
        assert!(get_pricing("claude-opus-4-6", "standard").is_some());
        assert!(get_pricing("claude-opus-4-1", "standard").is_some());
    }

    #[test]
    fn test_get_pricing_opus_new_vs_legacy() {
        let new = get_pricing("claude-opus-4-6", "standard").unwrap();
        let legacy = get_pricing("claude-opus-4-1", "standard").unwrap();
        assert!(
            (new.input - 5.0).abs() < 1e-10,
            "Opus 4.6 input should be $5/MTok"
        );
        assert!(
            (legacy.input - 15.0).abs() < 1e-10,
            "Opus 4.1 input should be $15/MTok"
        );
    }

    #[test]
    fn test_get_pricing_opus_fast_mode() {
        let fast = get_pricing("claude-opus-4-6", "fast").unwrap();
        let standard = get_pricing("claude-opus-4-6", "standard").unwrap();
        assert!(
            (fast.input - 30.0).abs() < 1e-10,
            "Opus 4.6 fast input should be $30/MTok"
        );
        assert!(
            (standard.input - 5.0).abs() < 1e-10,
            "Opus 4.6 standard input should be $5/MTok"
        );
    }

    #[test]
    fn test_get_pricing_haiku() {
        assert!(get_pricing("claude-haiku-4-5-20251001", "standard").is_some());
    }

    #[test]
    fn test_get_pricing_haiku_new_vs_legacy() {
        let new = get_pricing("claude-haiku-4-5-20251001", "standard").unwrap();
        assert!(
            (new.input - 1.0).abs() < 1e-10,
            "Haiku 4.5 input should be $1/MTok"
        );
        assert!(
            (new.output - 5.0).abs() < 1e-10,
            "Haiku 4.5 output should be $5/MTok"
        );
    }

    #[test]
    fn test_get_pricing_unknown_returns_none() {
        assert!(get_pricing("unknown", "standard").is_none());
        assert!(get_pricing("<synthetic>", "standard").is_none());
        assert!(get_pricing("", "standard").is_none());
    }

    #[test]
    fn test_estimate_codex_cost_sol() {
        let cost = estimate_codex_cost("gpt-5.6-sol", 1_000, 200, 100).unwrap();
        assert!((cost - 0.0071).abs() < 1e-10);
    }

    #[test]
    fn test_estimate_codex_cost_luna() {
        let cost = estimate_codex_cost("gpt-5.6-luna", 1_000, 0, 100).unwrap();
        assert!((cost - 0.0016).abs() < 1e-10);
    }

    #[test]
    fn test_estimate_codex_cost_charges_cached_input_separately() {
        let cost = estimate_codex_cost("gpt-5.4", 1_000, 400, 0).unwrap();
        // 600 uncached at $2.50/MTok + 400 cached at $0.25/MTok.
        assert!((cost - 0.0016).abs() < 1e-10);
    }

    #[test]
    fn test_estimate_codex_cost_unknown_model_is_unpriced() {
        assert!(estimate_codex_cost("gpt-future-codex", 1_000, 400, 100).is_none());
    }

    #[test]
    fn test_codex_standard_pricing_table() {
        let expected = [
            ("gpt-5.6-sol", 5.0, 0.50, 30.0),
            ("gpt-5.6-terra", 2.50, 0.25, 15.0),
            ("gpt-5.6-luna", 1.0, 0.10, 6.0),
            ("gpt-5.5", 5.0, 0.50, 30.0),
            ("gpt-5.4", 2.50, 0.25, 15.0),
            ("gpt-5.4-mini", 0.75, 0.075, 4.50),
            ("gpt-5.4-nano", 0.20, 0.02, 1.25),
            ("gpt-5.3-codex", 1.75, 0.175, 14.0),
        ];

        for (model, input, cached_input, output) in expected {
            let pricing = get_codex_pricing(model).unwrap();
            assert!((pricing.input - input).abs() < 1e-10, "{model} input");
            assert!(
                (pricing.cached_input - cached_input).abs() < 1e-10,
                "{model} cached input"
            );
            assert!((pricing.output - output).abs() < 1e-10, "{model} output");
        }
    }

    #[test]
    fn test_calculate_cost_sonnet() {
        // 1000 input tokens at $3/M = $0.003
        // 500 output tokens at $15/M = $0.0075
        // 2000 cache write at $3.75/M = $0.0075
        // 10000 cache read at $0.30/M = $0.003
        let cost = calculate_cost("claude-sonnet-4-6", "standard", 1000, 500, 2000, 10000);
        let expected = 0.003 + 0.0075 + 0.0075 + 0.003;
        assert!((cost - expected).abs() < 1e-10);
    }

    #[test]
    fn test_calculate_cost_opus_new() {
        // 1000 input at $5/M = $0.005
        // 500 output at $25/M = $0.0125
        let cost = calculate_cost("claude-opus-4-6", "standard", 1000, 500, 0, 0);
        let expected = 0.005 + 0.0125;
        assert!((cost - expected).abs() < 1e-10);
    }

    #[test]
    fn test_calculate_cost_unknown_model_returns_zero() {
        let cost = calculate_cost("unknown", "standard", 1000, 500, 2000, 10000);
        assert_eq!(cost, 0.0);
    }

    #[test]
    fn test_parse_line_assistant() {
        let line = r#"{"type":"assistant","sessionId":"abc-123","timestamp":"2026-02-28T10:00:00Z","cwd":"/Users/you/proj","message":{"model":"claude-sonnet-4-6","role":"assistant","id":"m1","content":[],"usage":{"input_tokens":100,"output_tokens":200,"cache_creation_input_tokens":300,"cache_read_input_tokens":400}}}"#;
        let parsed = parse_line(line).unwrap();
        if let ParsedLine::Usage(entry) = parsed {
            assert_eq!(entry.runs[0].model, "claude-sonnet-4-6");
            assert_eq!(entry.runs[0].tokens.input, 100);
            assert_eq!(entry.runs[0].tokens.output, 200);
            assert_eq!(entry.runs[0].tokens.cache_write_5m, 300);
            assert_eq!(entry.runs[0].tokens.cache_read, 400);
            assert_eq!(entry.session_id, "abc-123");
        } else {
            panic!("Expected ParsedLine::Usage");
        }
    }

    #[test]
    fn test_parse_line_user_returns_name() {
        let line = r#"{"type":"user","sessionId":"abc-123","timestamp":"2026-02-28T10:00:00Z","message":{"role":"user","content":"hello world"}}"#;
        let parsed = parse_line(line).unwrap();
        assert!(matches!(
            parsed,
            ParsedLine::Name(SessionNameInfo::FirstUserMessage { .. })
        ));
    }

    #[test]
    fn test_parse_line_no_usage_returns_none() {
        let line = r#"{"type":"assistant","message":{"model":"claude-sonnet-4-6","role":"assistant","id":"m1","content":[]}}"#;
        assert!(parse_line(line).is_none());
    }

    #[test]
    fn test_parse_line_synthetic_returns_none() {
        let line = r#"{"type":"assistant","sessionId":"abc","timestamp":"2026-02-28T10:00:00Z","message":{"model":"<synthetic>","role":"assistant","content":[],"usage":{"input_tokens":0,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#;
        assert!(parse_line(line).is_none());
    }

    #[test]
    fn test_parse_line_system_content_skipped() {
        let line = r#"{"type":"user","sessionId":"abc","timestamp":"2026-02-28T10:00:00Z","message":{"role":"user","content":"<local-command-caveat>Caveat: system text</local-command-caveat>"}}"#;
        assert!(parse_line(line).is_none());
    }

    #[test]
    fn test_aggregate_includes_total_tokens() {
        let sessions = vec![
            SessionCostRecord {
                session_id: "s1".into(),
                repo_root: None,
                worktree: None,
                project: "/tmp/a".into(),
                project_name: "a".into(),
                model: "claude-sonnet-4-6".into(),
                provider: default_provider(),
                surface: None,
                agent_kind: None,
                cost: 1.0,
                cost_available: true,
                input_tokens: 5000,
                cached_input_tokens: 0,
                output_tokens: 0,
                reasoning_output_tokens: 0,
                total_tokens: 5000,
                timestamp: "2026-03-14T10:00:00Z".into(),
                date: "2026-03-14".into(),
                session_name: String::new(),
                source_gone: false,
            },
            SessionCostRecord {
                session_id: "s2".into(),
                repo_root: None,
                worktree: None,
                project: "/tmp/a".into(),
                project_name: "a".into(),
                model: "claude-sonnet-4-6".into(),
                provider: default_provider(),
                surface: None,
                agent_kind: None,
                cost: 2.0,
                cost_available: true,
                input_tokens: 8000,
                cached_input_tokens: 0,
                output_tokens: 0,
                reasoning_output_tokens: 0,
                total_tokens: 8000,
                timestamp: "2026-03-14T11:00:00Z".into(),
                date: "2026-03-14".into(),
                session_name: String::new(),
                source_gone: false,
            },
        ];
        let data = aggregate(&sessions);
        assert_eq!(data.total_tokens, 13000);
    }

    #[cfg(unix)]
    fn mode(path: &std::path::Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// Review item 4: the replaced file keeps its mode (never wider); a new
    /// file is 0600.
    #[cfg(unix)]
    #[test]
    fn replace_file_keeps_the_mode_and_creates_new_files_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let fresh = dir.path().join("fresh.json");
        replace_file(&fresh, b"new").unwrap();
        assert_eq!(mode(&fresh), 0o600);
        for kept in [0o600, 0o640, 0o644] {
            let path = dir.path().join(format!("cache-{kept:o}.json"));
            std::fs::write(&path, "old").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(kept)).unwrap();
            replace_file(&path, b"new").unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
            assert_eq!(mode(&path), kept);
        }
    }

    /// Review item 4: a symlinked cache is written through: the link stays
    /// a link and its target gets the new content and keeps its mode.
    #[cfg(unix)]
    #[test]
    fn replace_file_writes_through_a_symlink() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let real_dir = dir.path().join("real");
        std::fs::create_dir_all(&real_dir).unwrap();
        let target = real_dir.join("cost-cache.json");
        std::fs::write(&target, "old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        let link = dir.path().join("cost-cache.json");
        std::os::unix::fs::symlink("real/cost-cache.json", &link).unwrap();

        replace_file(&link, b"new").unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(mode(&target), 0o600);

        // A dangling link: its target is created.
        std::fs::remove_file(&target).unwrap();
        replace_file(&link, b"again").unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "again");
    }

    /// Review item 4: temp files a crash left behind are removed once they
    /// are an hour old; fresh ones (another writer's) and other files stay.
    #[test]
    fn replace_file_removes_stale_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cost-cache.json");
        let stale = dir.path().join(".cost-cache.json.dead-beef.tmp");
        let fresh = dir.path().join(".cost-cache.json.in-flight.tmp");
        let other = dir.path().join(".other.json.dead-beef.tmp");
        for file in [&stale, &fresh, &other] {
            std::fs::write(file, "partial").unwrap();
        }
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 60 * 60);
        for file in [&stale, &other] {
            std::fs::OpenOptions::new()
                .write(true)
                .open(file)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        replace_file(&path, b"new").unwrap();
        assert!(!stale.exists());
        assert!(fresh.exists());
        assert!(other.exists());
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".cost-cache.json."))
            .collect();
        assert_eq!(left, [".cost-cache.json.in-flight.tmp"]);
    }

    #[test]
    fn cache_write_replaces_the_file_instead_of_rewriting_it() {
        let home = tempfile::tempdir().unwrap();
        let project = home
            .path()
            .join(".claude")
            .join("projects")
            .join("-tmp-proj");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(
            project.join("sess-atomic.jsonl"),
            r#"{"type":"assistant","sessionId":"sess-atomic","timestamp":"2026-03-20T10:00:00Z","cwd":"/tmp/proj","message":{"model":"claude-sonnet-4-6","role":"assistant","id":"m1","content":[],"usage":{"input_tokens":100,"output_tokens":50,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#,
        )
        .unwrap();
        let cache_dir = home.path().join("cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        let cache = cache_dir.join("cost-cache.json");
        std::fs::write(&cache, "old").unwrap();
        // A second name for the old file: an in-place rewrite would change it.
        let other = cache_dir.join("other-name.json");
        std::fs::hard_link(&cache, &other).unwrap();

        let records = session_records_in(home.path(), &cache).unwrap();
        assert_eq!(records.len(), 1);

        assert_eq!(std::fs::read_to_string(&other).unwrap(), "old");
        let written: CostCache =
            serde_json::from_str(&std::fs::read_to_string(&cache).unwrap()).unwrap();
        assert_eq!(written.version, CACHE_VERSION);
        assert_eq!(written.files.len(), 1);
        let mut names: Vec<_> = std::fs::read_dir(&cache_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["cost-cache.json", "other-name.json"],
            "no temp file left"
        );
    }

    #[test]
    fn test_scan_file_splits_by_date() {
        let dir = std::env::temp_dir().join("c9watch_test_split");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("test-split.jsonl");

        let content = [
            r#"{"type":"assistant","sessionId":"sess-1","timestamp":"2026-03-20T10:00:00Z","cwd":"/tmp/proj","message":{"model":"claude-sonnet-4-6","role":"assistant","id":"m1","content":[],"usage":{"input_tokens":100,"output_tokens":50,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#,
            r#"{"type":"assistant","sessionId":"sess-1","timestamp":"2026-03-20T14:00:00Z","cwd":"/tmp/proj","message":{"model":"claude-sonnet-4-6","role":"assistant","id":"m2","content":[],"usage":{"input_tokens":200,"output_tokens":100,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#,
            r#"{"type":"assistant","sessionId":"sess-1","timestamp":"2026-03-21T09:00:00Z","cwd":"/tmp/proj","message":{"model":"claude-opus-4-6","role":"assistant","id":"m3","content":[],"usage":{"input_tokens":400,"output_tokens":200,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#,
        ].join("\n");
        std::fs::write(&file, &content).unwrap();

        let records = scan_file(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(records.len(), 2, "Should produce 2 records for 2 days");

        let mut records = records;
        records.sort_by(|a, b| a.date.cmp(&b.date));

        // Day 1: Sonnet — 300 input + 150 output = 450 tokens
        // Cost: (300 * 3.0 + 150 * 15.0) / 1_000_000 = 0.003150
        assert_eq!(records[0].date, "2026-03-20");
        assert_eq!(records[0].session_id, "sess-1");
        assert_eq!(records[0].total_tokens, 450);
        assert!((records[0].cost - 0.003150).abs() < 1e-10);
        assert_eq!(records[0].model, "claude-sonnet-4-6");
        assert_eq!(records[0].timestamp, "2026-03-20T10:00:00Z");
        assert_eq!(records[0].project, "/tmp/proj");

        // Day 2: Opus — 400 input + 200 output = 600 tokens
        // Cost: (400 * 5.0 + 200 * 25.0) / 1_000_000 = 0.007000
        assert_eq!(records[1].date, "2026-03-21");
        assert_eq!(records[1].session_id, "sess-1");
        assert_eq!(records[1].total_tokens, 600);
        assert!((records[1].cost - 0.007000).abs() < 1e-10);
        assert_eq!(records[1].model, "claude-opus-4-6");
        assert_eq!(records[1].timestamp, "2026-03-21T09:00:00Z");
        assert_eq!(records[1].project, "/tmp/proj");
    }

    #[test]
    fn test_scan_file_single_day_unchanged() {
        let dir = std::env::temp_dir().join("c9watch_test_single");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("test-single.jsonl");

        let content = [
            r#"{"type":"assistant","sessionId":"sess-2","timestamp":"2026-03-20T10:00:00Z","cwd":"/tmp/proj","message":{"model":"claude-sonnet-4-6","role":"assistant","id":"m1","content":[],"usage":{"input_tokens":100,"output_tokens":50,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#,
            r#"{"type":"assistant","sessionId":"sess-2","timestamp":"2026-03-20T14:00:00Z","cwd":"/tmp/proj","message":{"model":"claude-sonnet-4-6","role":"assistant","id":"m2","content":[],"usage":{"input_tokens":200,"output_tokens":100,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#,
        ].join("\n");
        std::fs::write(&file, &content).unwrap();

        let records = scan_file(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(
            records.len(),
            1,
            "Single-day session should produce 1 record"
        );
        assert_eq!(records[0].date, "2026-03-20");
        assert_eq!(records[0].total_tokens, 450);
        assert!((records[0].cost - 0.003150).abs() < 1e-10);
    }

    #[test]
    fn codex_cost_records_include_token_breakdown_and_usd_estimate() {
        let home = tempfile::tempdir().unwrap();
        let sessions = home.path().join(".codex/sessions/2026/07/13");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(
            sessions.join("app.jsonl"),
            [
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"codex-app-cost","cwd":"/tmp/app","source":"vscode","originator":"Codex Desktop"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"event_msg","payload":{"type":"user_message","message":"measure this session"}}"#,
                r#"{"timestamp":"2026-07-13T01:02:00Z","type":"turn_context","payload":{"model":"gpt-5.4"}}"#,
                r#"{"timestamp":"2026-07-13T01:03:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":120,"cached_input_tokens":40,"output_tokens":30,"reasoning_output_tokens":12,"total_tokens":150}}}}"#,
                r#"{"timestamp":"2026-07-13T01:04:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":300,"cached_input_tokens":100,"output_tokens":80,"reasoning_output_tokens":32,"total_tokens":380}}}}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        std::fs::write(
            sessions.join("cli.jsonl"),
            [
                r#"{"timestamp":"2026-07-13T01:30:00Z","type":"session_meta","payload":{"id":"codex-cli-cost","cwd":"/tmp/cli","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:31:00Z","type":"turn_context","payload":{"model":"gpt-5.4-mini"}}"#,
                r#"{"timestamp":"2026-07-13T01:32:00Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":20,"cached_input_tokens":5,"output_tokens":10,"reasoning_output_tokens":2,"total_tokens":30}}}}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        std::fs::write(
            sessions.join("guardian.jsonl"),
            [
                r#"{"timestamp":"2026-07-13T02:00:00Z","type":"session_meta","payload":{"id":"codex-guardian-cost","cwd":"/tmp/app","originator":"Codex Desktop","source":{"subagent":{"other":"guardian"}}}}"#,
                r#"{"timestamp":"2026-07-13T02:01:00Z","type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":999,"output_tokens":999,"total_tokens":1998}}}}"#,
            ]
            .join("\n"),
        )
        .unwrap();

        let records = codex_cost_records(home.path());
        assert_eq!(records.len(), 2);
        let record = records
            .iter()
            .find(|record| record.session_id == "codex-app-cost")
            .unwrap();
        assert_eq!(record.provider, "codex");
        assert_eq!(record.surface.as_deref(), Some("app"));
        assert_eq!(record.model, "gpt-5.4");
        assert_eq!(record.input_tokens, 300);
        assert_eq!(record.cached_input_tokens, 100);
        assert_eq!(record.output_tokens, 80);
        assert_eq!(record.reasoning_output_tokens, 32);
        assert_eq!(record.total_tokens, 380);
        // output_tokens already includes reasoning tokens, so reasoning is not added again.
        assert!((record.cost - 0.001725).abs() < 1e-10);
        assert!(record.cost_available);
        let cli = records
            .iter()
            .find(|record| record.session_id == "codex-cli-cost")
            .unwrap();
        assert_eq!(cli.surface.as_deref(), Some("cli"));
        assert_eq!(cli.total_tokens, 30);
        assert!((cli.cost - 0.000056625).abs() < 1e-10);
        assert!(cli.cost_available);

        let data = aggregate(&records);
        assert_eq!(data.total_tokens, 410);
        assert_eq!(data.unpriced_tokens, 0);
        assert!((data.total_cost - 0.001781625).abs() < 1e-10);
        assert_eq!(data.model_costs.len(), 2);
        assert!(data
            .model_costs
            .iter()
            .all(|model| model.provider == "codex" && model.cost_available));
    }

    #[test]
    fn codex_cost_records_price_same_day_models_independently() {
        let home = tempfile::tempdir().unwrap();
        let sessions = home.path().join(".codex/sessions/2026/07/13");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(
            sessions.join("model-switch.jsonl"),
            [
                r#"{"timestamp":"2026-07-13T01:00:00Z","type":"session_meta","payload":{"id":"codex-model-switch","cwd":"/tmp/models","source":"cli","originator":"codex-tui"}}"#,
                r#"{"timestamp":"2026-07-13T01:01:00Z","type":"turn_context","payload":{"model":"gpt-5.6-sol"}}"#,
                r#"{"timestamp":"2026-07-13T01:02:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"output_tokens":100,"total_tokens":1100}}}}"#,
                r#"{"timestamp":"2026-07-13T01:03:00Z","type":"turn_context","payload":{"model":"gpt-5.6-luna"}}"#,
                r#"{"timestamp":"2026-07-13T01:04:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1500,"output_tokens":150,"total_tokens":1650}}}}"#,
                r#"{"timestamp":"2026-07-13T01:05:00Z","type":"turn_context","payload":{"model":"gpt-future-codex"}}"#,
                r#"{"timestamp":"2026-07-13T01:06:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1700,"output_tokens":170,"total_tokens":1870}}}}"#,
            ]
            .join("\n"),
        )
        .unwrap();

        let records = codex_cost_records(home.path());
        assert_eq!(records.len(), 3);

        let sol = records
            .iter()
            .find(|record| record.model == "gpt-5.6-sol")
            .unwrap();
        assert_eq!(sol.total_tokens, 1_100);
        assert!((sol.cost - 0.008).abs() < 1e-10);
        assert!(sol.cost_available);

        let luna = records
            .iter()
            .find(|record| record.model == "gpt-5.6-luna")
            .unwrap();
        assert_eq!(luna.input_tokens, 500);
        assert_eq!(luna.output_tokens, 50);
        assert_eq!(luna.total_tokens, 550);
        assert!((luna.cost - 0.0008).abs() < 1e-10);
        assert!(luna.cost_available);

        let unknown = records
            .iter()
            .find(|record| record.model == "gpt-future-codex")
            .unwrap();
        assert_eq!(unknown.total_tokens, 220);
        assert_eq!(unknown.cost, 0.0);
        assert!(!unknown.cost_available);

        let data = aggregate(&records);
        assert_eq!(data.total_tokens, 1_870);
        assert_eq!(data.unpriced_tokens, 220);
        assert!((data.total_cost - 0.0088).abs() < 1e-10);
    }

    #[test]
    fn test_cwd_shared_across_date_splits() {
        let dir = std::env::temp_dir().join("c9watch_test_cwd");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("test-cwd.jsonl");

        let content = [
            r#"{"type":"assistant","sessionId":"sess-3","timestamp":"2026-03-20T10:00:00Z","cwd":"/tmp/myproject","message":{"model":"claude-sonnet-4-6","role":"assistant","id":"m1","content":[],"usage":{"input_tokens":100,"output_tokens":50,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#,
            r#"{"type":"assistant","sessionId":"sess-3","timestamp":"2026-03-21T09:00:00Z","cwd":"","message":{"model":"claude-sonnet-4-6","role":"assistant","id":"m2","content":[],"usage":{"input_tokens":200,"output_tokens":100,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}"#,
        ].join("\n");
        std::fs::write(&file, &content).unwrap();

        let records = scan_file(&file).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(records.len(), 2);
        let mut records = records;
        records.sort_by(|a, b| a.date.cmp(&b.date));

        assert_eq!(records[0].project, "/tmp/myproject");
        assert_eq!(records[1].project, "/tmp/myproject");
        assert_eq!(records[0].project_name, "myproject");
        assert_eq!(records[1].project_name, "myproject");
    }

    #[test]
    fn test_aggregate_date_split() {
        let sessions = vec![
            SessionCostRecord {
                session_id: "s1".into(),
                repo_root: None,
                worktree: None,
                project: "/tmp/a".into(),
                project_name: "a".into(),
                model: "claude-sonnet-4-6".into(),
                provider: default_provider(),
                surface: None,
                agent_kind: None,
                cost: 1.0,
                cost_available: true,
                input_tokens: 5000,
                cached_input_tokens: 0,
                output_tokens: 0,
                reasoning_output_tokens: 0,
                total_tokens: 5000,
                timestamp: "2026-03-20T10:00:00Z".into(),
                date: "2026-03-20".into(),
                session_name: String::new(),
                source_gone: false,
            },
            SessionCostRecord {
                session_id: "s1".into(),
                repo_root: None,
                worktree: None,
                project: "/tmp/a".into(),
                project_name: "a".into(),
                model: "claude-sonnet-4-6".into(),
                provider: default_provider(),
                surface: None,
                agent_kind: None,
                cost: 2.0,
                cost_available: true,
                input_tokens: 8000,
                cached_input_tokens: 0,
                output_tokens: 0,
                reasoning_output_tokens: 0,
                total_tokens: 8000,
                timestamp: "2026-03-21T09:00:00Z".into(),
                date: "2026-03-21".into(),
                session_name: String::new(),
                source_gone: false,
            },
        ];
        let data = aggregate(&sessions);

        assert_eq!(data.daily_costs.len(), 2, "Should have 2 daily buckets");
        assert_eq!(data.total_cost, 3.0);
        assert_eq!(data.total_tokens, 13000);

        let day20 = data
            .daily_costs
            .iter()
            .find(|d| d.date == "2026-03-20")
            .unwrap();
        let day21 = data
            .daily_costs
            .iter()
            .find(|d| d.date == "2026-03-21")
            .unwrap();
        assert!((day20.cost - 1.0).abs() < 1e-10);
        assert!((day21.cost - 2.0).abs() < 1e-10);
    }

    /// One assistant line: `id` is the message, `usage` its token counts.
    fn assistant_line(session: &str, at: &str, id: &str, model: &str, usage: &str) -> String {
        format!(
            r#"{{"type":"assistant","sessionId":"{session}","timestamp":"{at}","cwd":"/tmp/proj","message":{{"id":"{id}","model":"{model}","content":[],"usage":{usage}}}}}"#
        )
    }

    /// A home with the transcripts `files` (path below the project folder,
    /// lines) in `.claude/projects/-p/`.
    fn claude_home(files: &[(&str, &[String])]) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        for (name, lines) in files {
            write_transcript(home.path(), name, lines);
        }
        home
    }

    fn write_transcript(home: &Path, name: &str, lines: &[String]) {
        let path = home.join(".claude/projects/-p").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, lines.join("\n")).unwrap();
    }

    fn records_of(home: &Path) -> Vec<SessionCostRecord> {
        claude_cost_records(home, &home.join("cost-cache.json")).unwrap()
    }

    /// (session, date, model, total tokens) of each record.
    fn rows(records: &[SessionCostRecord]) -> Vec<(&str, &str, &str, u64)> {
        records
            .iter()
            .map(|r| {
                (
                    r.session_id.as_str(),
                    r.date.as_str(),
                    r.model.as_str(),
                    r.total_tokens,
                )
            })
            .collect()
    }

    const MILLION_IN: &str = r#"{"input_tokens":1000000,"output_tokens":0}"#;

    #[test]
    fn opus_and_sonnet_5_6_have_their_own_prices() {
        assert_rates("claude-opus-5-6", "standard", (4.0, 5.0, 0.20, 20.0));
        assert_rates("claude-opus-5-6[1m]", "standard", (4.0, 5.0, 0.20, 20.0));
        assert_rates("claude-opus-5-6", "fast", (8.0, 10.0, 0.40, 40.0));
        assert_rates("claude-sonnet-5-6", "standard", (2.0, 2.5, 0.10, 10.0));
    }

    #[test]
    fn a_one_hour_cache_write_costs_twice_the_input() {
        let tokens = TokenCounts {
            cache_write_5m: 1_000_000,
            cache_write_1h: 1_000_000,
            ..TokenCounts::default()
        };
        let cost = token_cost("claude-opus-5-6", "standard", &tokens);
        assert!((cost - 13.0).abs() < 1e-9, "{cost}");
    }

    #[test]
    fn a_message_of_several_lines_counts_once_with_its_last_usage() {
        let line =
            |at: &str, usage: &str| assistant_line("s-1", at, "m1", "claude-opus-5-6", usage);
        let home = claude_home(&[(
            "s-1.jsonl",
            &[
                line(
                    "2026-12-01T23:59:58Z",
                    r#"{"input_tokens":10,"output_tokens":1}"#,
                ),
                line(
                    "2026-12-01T23:59:59Z",
                    r#"{"input_tokens":10,"output_tokens":7}"#,
                ),
                // Past midnight: still the day the message began.
                line(
                    "2026-12-02T00:00:01Z",
                    r#"{"input_tokens":10,"output_tokens":7}"#,
                ),
            ],
        )]);
        let records = records_of(home.path());
        assert_eq!(
            rows(&records),
            [("s-1", "2026-12-01", "claude-opus-5-6", 17)]
        );
        assert_eq!(records[0].timestamp, "2026-12-01T23:59:58Z");
    }

    #[test]
    fn each_model_of_a_day_has_its_own_record() {
        let at = "2026-12-01T10:00:00Z";
        let home = claude_home(&[(
            "s-1.jsonl",
            &[
                assistant_line("s-1", at, "m1", "claude-opus-5-6", MILLION_IN),
                assistant_line("s-1", at, "m2", "claude-haiku-4-5", MILLION_IN),
                assistant_line("s-1", at, "m3", "claude-future-1", MILLION_IN),
            ],
        )]);
        let data = aggregate(&records_of(home.path()));
        let models: Vec<_> = data
            .model_costs
            .iter()
            .map(|m| (m.model.as_str(), m.cost, m.cost_available))
            .collect();
        assert_eq!(
            models,
            [
                ("claude-opus-5-6", 4.0, true),
                ("claude-haiku-4-5", 1.0, true),
                ("claude-future-1", 0.0, false),
            ]
        );
        assert_eq!(data.unpriced_tokens, 1_000_000);
    }

    #[test]
    fn subagents_count_towards_the_session_that_started_them() {
        let at = "2026-12-01T10:00:00Z";
        let title = r#"{"type":"custom-title","sessionId":"s-1","customTitle":"Mine"}"#;
        let in_other_folder = |id: &str| {
            assistant_line("s-1", at, id, "claude-opus-5-6", MILLION_IN)
                .replace("/tmp/proj", "/tmp/worktree")
        };
        let home = claude_home(&[
            (
                "s-1.jsonl",
                &[
                    title.to_string(),
                    assistant_line("s-1", at, "m1", "claude-opus-5-6", MILLION_IN),
                ],
            ),
            ("s-1/subagents/agent-a.jsonl", &[in_other_folder("m2")]),
            (
                "s-1/subagents/workflows/w/agent-b.jsonl",
                &[in_other_folder("m3")],
            ),
            // Not a transcript of a subagent.
            (
                "s-1/subagents/workflows/w/journal.jsonl",
                &[in_other_folder("m4")],
            ),
        ]);
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            home.path()
                .join(".claude/projects/-p/s-1/subagents/agent-a.jsonl"),
            home.path()
                .join(".claude/projects/-p/s-1/subagents/agent-link.jsonl"),
        )
        .unwrap();
        let records = records_of(home.path());
        assert_eq!(
            rows(&records),
            [("s-1", "2026-12-01", "claude-opus-5-6", 3_000_000)]
        );
        assert_eq!(records[0].project, "/tmp/proj");
        assert_eq!(records[0].project_name, "proj");
        assert_eq!(records[0].session_name, "Mine");
    }

    #[test]
    fn subagents_alone_are_not_the_session() {
        let line = assistant_line(
            "s-1",
            "2026-12-01T10:00:00Z",
            "m1",
            "claude-opus-5-6",
            MILLION_IN,
        );
        let home = claude_home(&[("s-1/subagents/agent-a.jsonl", &[line])]);
        assert!(records_of(home.path()).is_empty());
    }

    #[test]
    fn the_cache_follows_changed_deleted_and_moved_transcripts() {
        let at = "2026-12-01T10:00:00Z";
        let line = |id: &str| assistant_line("s-1", at, id, "claude-opus-5-6", MILLION_IN);
        let total = |home: &Path| -> u64 { records_of(home).iter().map(|r| r.total_tokens).sum() };
        let home = claude_home(&[
            ("s-1.jsonl", &[line("m1")]),
            ("s-1/subagents/agent-a.jsonl", &[line("m2")]),
        ]);
        let project = home.path().join(".claude/projects/-p");
        assert_eq!(total(home.path()), 2_000_000);
        assert_eq!(total(home.path()), 2_000_000, "read from the cache");

        // Rewritten within the same second: seen by its size and time.
        write_transcript(home.path(), "s-1.jsonl", &[line("m1"), line("m3")]);
        assert_eq!(total(home.path()), 3_000_000);

        // Deleted by Claude Code: what was read stays counted.
        std::fs::remove_file(project.join("s-1/subagents/agent-a.jsonl")).unwrap();
        assert_eq!(total(home.path()), 3_000_000);

        // Moved to another project folder: not counted twice.
        let other = home.path().join(".claude/projects/-q");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::rename(project.join("s-1.jsonl"), other.join("s-1.jsonl")).unwrap();
        assert_eq!(total(home.path()), 3_000_000);
    }

    /// `cost` and `activity` read the same transcript to the same numbers.
    #[test]
    fn cost_and_activity_agree() {
        let at = "2026-12-01T10:00:00Z";
        let usage = r#"{"input_tokens":5,"output_tokens":50,"cache_creation_input_tokens":900,"cache_read_input_tokens":4000,"cache_creation":{"ephemeral_1h_input_tokens":800,"ephemeral_5m_input_tokens":100}}"#;
        let advised = r#"{"input_tokens":2,"output_tokens":20,"iterations":[{"type":"message","input_tokens":1,"output_tokens":10},{"type":"advisor_message","model":"claude-fable-5-2","input_tokens":3000,"output_tokens":300},{"type":"message","input_tokens":1,"output_tokens":10}]}"#;
        let home = claude_home(&[(
            "s-1.jsonl",
            &[
                assistant_line("s-1", at, "m1", "claude-opus-5-6", usage),
                assistant_line("s-1", at, "m1", "claude-opus-5-6", usage),
                assistant_line("s-1", at, "m2", "claude-opus-5-6", advised),
            ],
        )]);
        let data = aggregate(&records_of(home.path()));
        assert_eq!(data.model_costs.len(), 2);
        let lines =
            std::fs::read_to_string(home.path().join(".claude/projects/-p/s-1.jsonl")).unwrap();
        let raw =
            crate::session::adapters::claude_code::activity::extract_from_lines(lines.lines());
        let activity = crate::session::activity::assemble(
            crate::session::source::SessionProvider::ClaudeCode,
            "s-1",
            raw,
        )
        .summary
        .cost
        .unwrap();
        assert!((activity.cost.unwrap() - data.total_cost).abs() < 1e-12);
        assert_eq!(activity.total_tokens, data.total_tokens);
        assert_eq!(activity.model.as_deref(), Some("claude-opus-5-6"));
    }

    /// Reads `path` on from `end` as the app does, and checks the result
    /// against a plain read of the whole file, to the last bit of each cost.
    fn read_on(
        path: &Path,
        end: Option<StoredEntry<StoredScan>>,
    ) -> Option<StoredEntry<StoredScan>> {
        // The stored form, as a file keeps it between two commands.
        let end =
            end.map(|end| serde_json::from_str(&serde_json::to_string(&end).unwrap()).unwrap());
        let (records, end) = scan_large_file(path, end, 2).unwrap();
        let bits = |records: &[SessionCostRecord]| -> Vec<u64> {
            records.iter().map(|r| r.cost.to_bits()).collect()
        };
        let whole = scan_file(path).unwrap();
        assert_eq!(bits(&records), bits(&whole));
        assert_eq!(
            serde_json::to_string(&records).unwrap(),
            serde_json::to_string(&whole).unwrap()
        );
        end
    }

    /// Lines of `count` messages over several days and models, two lines a
    /// message, the usage of the second one larger.
    fn many_messages(count: usize) -> String {
        let mut text = String::from(
            "{\"type\":\"user\",\"sessionId\":\"s-1\",\"message\":{\"role\":\"user\",\"content\":\"A first message that is longer than the forty characters shown\"}}\n",
        );
        for i in 0..count {
            let at = format!("2026-12-{:02}T10:00:00.000Z", 1 + i / 150);
            let model = ["claude-opus-5-6", "claude-sonnet-5-6"][i % 7 / 6];
            for output in [1 + i, 10 + 3 * i] {
                let usage = format!(r#"{{"input_tokens":{},"output_tokens":{output}}}"#, i % 13);
                text += &assistant_line("s-1", &at, &format!("m{i}"), model, &usage);
                text.push('\n');
            }
        }
        text
    }

    #[test]
    fn reading_on_from_the_last_read_gives_the_records_of_a_whole_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s-1.jsonl");
        let text = many_messages(400);
        let mut end = None;
        // Steps that cut lines, and messages between their two lines.
        let mut len = 0;
        for step in [0, 1, 500, 40_000, 77, 3, 20_001, 13, usize::MAX] {
            len = text.len().min(len + step.min(text.len()));
            let old = std::fs::metadata(&path).map_or(0, |m| m.len() as usize);
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .unwrap();
            std::io::Write::write_all(&mut file, &text.as_bytes()[old..len]).unwrap();
            end = read_on(&path, end);
            assert!(end.is_some());
        }
        assert_eq!(len, text.len());
        let settled = end.unwrap();
        let settled = serde_json::to_value(&settled).unwrap()["value"]["settled"].clone();
        assert_eq!(settled.as_array().unwrap().len(), 400 - OPEN_MESSAGES);
    }

    #[test]
    fn a_later_line_of_a_settled_message_is_counted_like_in_a_whole_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s-1.jsonl");
        let mut text = many_messages(200);
        std::fs::write(&path, &text).unwrap();
        let end = read_on(&path, None);
        text += &assistant_line(
            "s-1",
            "2026-12-20T10:00:00.000Z",
            "m3",
            "claude-opus-5-6",
            r#"{"input_tokens":5,"output_tokens":900000}"#,
        );
        text.push('\n');
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        let old = std::fs::metadata(&path).unwrap().len() as usize;
        std::io::Write::write_all(&mut file, &text.as_bytes()[old..]).unwrap();
        let end = read_on(&path, end);
        // Rewritten in place, longer than before: read from the start.
        let other = many_messages(300).replace("m1", "n1");
        std::fs::write(&path, other).unwrap();
        read_on(&path, end);
    }

    /// A large transcript goes through the same cache as a small one, and a
    /// second read keeps where the first ended beside it.
    #[test]
    fn a_large_transcript_that_grows_is_read_on_from_the_kept_place() {
        let mut lines: Vec<String> = many_messages(400).lines().map(str::to_string).collect();
        lines.push(format!(
            r#"{{"type":"noise","pad":"{}"}}"#,
            "x".repeat(RESUME_MIN_BYTES as usize)
        ));
        // A newline at the end of the file.
        lines.push(String::new());
        let home = claude_home(&[("s-1.jsonl", &lines)]);
        let path = home.path().join(".claude/projects/-p/s-1.jsonl");
        let json = |records: &[SessionCostRecord]| serde_json::to_string(records).unwrap();
        assert_eq!(
            json(&records_of(home.path())),
            json(&scan_file(&path).unwrap())
        );
        let store = ResumeStore::load(&ResumeStore::path(&home.path().join("cost-cache.json")));
        assert_eq!(store.files.len(), 1);

        let more = assistant_line(
            "s-1",
            "2026-12-20T10:00:00.000Z",
            "new",
            "claude-opus-5-6",
            r#"{"input_tokens":5,"output_tokens":7}"#,
        );
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(&mut file, format!("{more}\n").as_bytes()).unwrap();
        assert_eq!(
            json(&records_of(home.path())),
            json(&scan_file(&path).unwrap())
        );
    }

    /// The end of the last read is kept only for a recent transcript, and an
    /// edit in the middle that both ends of it do not show is found once the
    /// kept end is due for a whole check.
    #[test]
    fn a_kept_read_end_is_for_recent_files_and_is_checked_whole_in_time() {
        let pad = format!("{{\"pad\":\"{}\"}}\n", "x".repeat(3 * 1024 * 1024));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s-1.jsonl");
        let line = |output: u32| {
            let usage = format!(r#"{{"input_tokens":5,"output_tokens":{output}}}"#);
            let at = "2026-12-20T10:00:00.000Z";
            assistant_line("s-1", at, "mid", "claude-opus-5-6", &usage) + "\n"
        };
        std::fs::write(&path, format!("{pad}{}{pad}", line(100))).unwrap();
        let mut end = read_on(&path, None).unwrap();
        std::fs::write(&path, format!("{pad}{}{pad}{{}}\n", line(999))).unwrap();
        end.value.checked_at -= RESUME_FULL_CHECK_MILLIS;
        read_on(&path, Some(end));

        let lines = |session: &str| {
            let line = line(7).replace("s-1", session);
            vec![pad.trim_end().to_string(), line]
        };
        let home = claude_home(&[
            ("s-old.jsonl", &lines("s-old")),
            ("s-new.jsonl", &lines("s-new")),
        ]);
        let old = home.path().join(".claude/projects/-p/s-old.jsonl");
        let week = std::time::Duration::from_secs(7 * 24 * 60 * 60);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - week)
            .unwrap();
        let output: u64 = records_of(home.path())
            .iter()
            .map(|r| r.output_tokens)
            .sum();
        assert_eq!(output, 14);
        let store = ResumeStore::load(&ResumeStore::path(&home.path().join("cost-cache.json")));
        assert_eq!(store.files.len(), 1);
        assert!(store.files.keys().all(|key| key.ends_with("s-new.jsonl")));
    }
}
