//! `c9watch usage`: the subscription limits the app shows in its usage bar
//! (`session::subscription_usage`, the same reader).
//!
//! Claude Code: the quota fields `usage-bridge` saved from the status line
//! (nothing is requested). Codex: `codex app-server`, asked for its rate
//! limits. Cursor: Cursor's own dashboard endpoint, with the token Cursor
//! keeps on this machine. A harness that cannot be read is listed with
//! `message` and no `windows`.

use super::contract;
use crate::session::subscription_usage::{get_subscription_usage_within, SubscriptionUsage};
use std::time::Duration;

/// `{schema, providers}` for the snapshots `usage` read.
pub(super) fn usage_output(providers: &[SubscriptionUsage]) -> serde_json::Value {
    serde_json::json!({
        "schema": contract::OUTPUT_SCHEMA,
        "providers": providers,
    })
}

pub(super) fn cmd_usage(pretty: bool) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Failed to start the usage reader: {e}"))?;
    // A one-shot command has no earlier snapshot to reuse.
    let providers = runtime.block_on(get_subscription_usage_within(Duration::ZERO));
    super::print_json(&usage_output(&providers), pretty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::subscription_usage::unavailable;

    #[test]
    fn lists_every_provider_with_its_message() {
        let out = usage_output(&[unavailable("codex", "Codex", "Not signed in.")]);
        assert_eq!(out["schema"], 1);
        let codex = &out["providers"][0];
        assert_eq!(codex["provider"], "codex");
        assert_eq!(codex["name"], "Codex");
        assert_eq!(codex["windows"], serde_json::json!([]));
        assert_eq!(codex["message"], "Not signed in.");
        crate::cli::contract::tests::assert_valid("usage", &out, "usage_output");
    }
}
