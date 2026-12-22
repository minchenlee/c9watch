//! What one Claude Code assistant message was billed for.
//!
//! `cost.rs` (cost records) and `adapters/claude_code/activity.rs` (activity
//! timeline) both read usage through [`billed_usage`], so their numbers
//! agree for the same message.
//!
//! Claude Code writes one line per content block of a message; the lines
//! share `message.id` and repeat its `usage`. Callers count a message once,
//! not once per line.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Token counts of one model run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TokenCounts {
    /// Input tokens that were neither written to nor read from the cache.
    pub(crate) input: u64,
    pub(crate) output: u64,
    /// Tokens written to the prompt cache for 5 minutes.
    pub(crate) cache_write_5m: u64,
    /// Tokens written to the prompt cache for 1 hour, at a higher price.
    pub(crate) cache_write_1h: u64,
    pub(crate) cache_read: u64,
}

impl TokenCounts {
    pub(crate) fn cache_write(&self) -> u64 {
        self.cache_write_5m.saturating_add(self.cache_write_1h)
    }

    /// The whole prompt: what a price that depends on prompt length looks at.
    pub(crate) fn prompt(&self) -> u64 {
        self.input
            .saturating_add(self.cache_write())
            .saturating_add(self.cache_read)
    }

    fn read(usage: &Value) -> Self {
        let tokens = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
        let cache_write = tokens("cache_creation_input_tokens");
        // Older records have no split: those writes were for 5 minutes.
        let cache_write_1h = usage
            .pointer("/cache_creation/ephemeral_1h_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(cache_write);
        Self {
            input: tokens("input_tokens"),
            output: tokens("output_tokens"),
            cache_write_5m: cache_write - cache_write_1h,
            cache_write_1h,
            cache_read: tokens("cache_read_input_tokens"),
        }
    }
}

/// One model run billed at the price of `model`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BilledUsage {
    pub(crate) model: String,
    /// `standard` or `fast`.
    pub(crate) speed: String,
    pub(crate) tokens: TokenCounts,
    /// A run of the advisor tool: billed, but not the model that answered.
    pub(crate) advisor: bool,
}

/// The model runs billed for `message` (an assistant line's `message`).
/// `None` when it has no usage or is a `<synthetic>` message, which no model
/// wrote.
///
/// Usually one run, described by `usage` itself. When `usage.iterations`
/// lists several, each is a run of its own and the top level leaves some
/// out: the runs of the advisor tool (`advisor_message`), which name their
/// own `model`, are only in `iterations`. An iteration without a `model` ran
/// on the message's. The message's `speed` is not the advisor's.
pub(crate) fn billed_usage(message: &Value) -> Option<Vec<BilledUsage>> {
    let usage = message.get("usage").filter(|usage| usage.is_object())?;
    let text =
        |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    let model = text(message, "model").unwrap_or_else(|| "unknown".to_string());
    if model == "<synthetic>" {
        return None;
    }
    let speed = text(usage, "speed").unwrap_or_else(|| "standard".to_string());
    let run = |usage: &Value| BilledUsage {
        model: text(usage, "model").unwrap_or_else(|| model.clone()),
        speed: speed.clone(),
        tokens: TokenCounts::read(usage),
        advisor: false,
    };
    let iteration = |usage: &Value| {
        let mut run = run(usage);
        run.advisor = usage.get("type").and_then(Value::as_str) == Some("advisor_message");
        if run.advisor {
            run.speed = text(usage, "speed").unwrap_or_else(|| "standard".to_string());
        }
        run
    };
    let iterations = usage
        .get("iterations")
        .and_then(Value::as_array)
        .filter(|iterations| iterations.len() > 1 && iterations.iter().all(Value::is_object));
    Some(match iterations {
        Some(iterations) => iterations.iter().map(iteration).collect(),
        None => vec![run(usage)],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn counts(input: u64, output: u64, w5m: u64, w1h: u64, read: u64) -> TokenCounts {
        TokenCounts {
            input,
            output,
            cache_write_5m: w5m,
            cache_write_1h: w1h,
            cache_read: read,
        }
    }

    #[test]
    fn cache_writes_are_split_by_lifetime() {
        let message = json!({ "model": "claude-opus-5-6", "usage": {
            "input_tokens": 1, "output_tokens": 2, "cache_read_input_tokens": 3,
            "cache_creation_input_tokens": 100,
            "cache_creation": { "ephemeral_5m_input_tokens": 40, "ephemeral_1h_input_tokens": 60 },
        } });
        let billed = billed_usage(&message).unwrap();
        assert_eq!(billed.len(), 1);
        assert_eq!(billed[0].speed, "standard");
        assert_eq!(billed[0].tokens, counts(1, 2, 40, 60, 3));
        assert_eq!(billed[0].tokens.prompt(), 104);
    }

    #[test]
    fn cache_writes_without_a_split_are_five_minute_writes() {
        let message = json!({ "model": "m", "usage": { "cache_creation_input_tokens": 100 } });
        assert_eq!(
            billed_usage(&message).unwrap()[0].tokens,
            counts(0, 0, 100, 0, 0)
        );
    }

    #[test]
    fn an_advisor_run_is_billed_at_its_own_model() {
        // The top level is the sum of the `message` runs only.
        let message = json!({ "model": "claude-opus-5-5", "usage": {
            "input_tokens": 3, "output_tokens": 30, "speed": "fast",
            "iterations": [
                { "type": "message", "input_tokens": 1, "output_tokens": 10 },
                { "type": "advisor_message", "model": "claude-fable-5-2",
                  "input_tokens": 5_000, "output_tokens": 400 },
                { "type": "message", "input_tokens": 2, "output_tokens": 20 },
            ],
        } });
        let billed: Vec<_> = billed_usage(&message)
            .unwrap()
            .into_iter()
            .map(|run| (run.model, run.speed, run.advisor, run.tokens.input))
            .collect();
        let row = |model: &str, speed: &str, advisor, input| {
            (model.to_string(), speed.to_string(), advisor, input)
        };
        assert_eq!(
            billed,
            [
                row("claude-opus-5-5", "fast", false, 1),
                row("claude-fable-5-2", "standard", true, 5_000),
                row("claude-opus-5-5", "fast", false, 2),
            ]
        );
    }

    #[test]
    fn one_iteration_repeats_the_top_level() {
        let message = json!({ "model": "m", "usage": { "input_tokens": 7,
            "iterations": [{ "type": "message", "input_tokens": 7 }] } });
        let billed = billed_usage(&message).unwrap();
        assert_eq!(billed.len(), 1);
        assert_eq!(billed[0].tokens.input, 7);
    }

    #[test]
    fn synthetic_messages_and_messages_without_usage_are_not_billed() {
        assert_eq!(
            billed_usage(&json!({ "model": "<synthetic>", "usage": {} })),
            None
        );
        assert_eq!(billed_usage(&json!({ "model": "m" })), None);
    }
}
