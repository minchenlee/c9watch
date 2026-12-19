//! The provider lists of the docs, rendered from the harness registry and
//! the adapters' capabilities (roadmap M9). A doc holds a rendering between
//! markers; `doc_lists_match_the_registry` fails when one drifts and prints
//! the text to paste. A new provider changes these renderings, never the
//! words around them.
//!
//! Markers:
//! - `<!-- harness:agents -->…<!-- /harness:agents -->` (inline): the
//!   agents in registry order, "Claude Code, …, and OpenCode (preview)"
//!   form, as in `c9watch --help`.
//! - `<!-- harness:keys -->…<!-- /harness:keys -->` (inline): the
//!   `provider` keys, "`claudeCode`, `codex`, …".
//! - `<!-- harness:coverage:start -->` … `<!-- harness:coverage:end -->`:
//!   which CLI commands read which provider.
//! - `<!-- harness:alerts:start -->` … `<!-- harness:alerts:end -->`: which
//!   alert rule supports which provider (`AlertRule::supports`).
//! - `<!-- harness:needs-attention -->…<!-- /harness:needs-attention -->`
//!   (inline): which providers can show `NeedsAttention` and which never do
//!   (the `waiting_signal` capability).
//! - `<!-- harness:list-goldens -->…<!-- /harness:list-goldens -->`
//!   (inline): the `list` goldens replayed from real records.

use super::{agent_list, and_list, registry};
use crate::session::adapters::{self, Capabilities};
use crate::session::alerts::AlertRule;
use std::path::Path;

/// The rows of the coverage table: commands, and the capability that says
/// whether they read a provider.
const COVERAGE_ROWS: &[(&str, fn(&Capabilities) -> bool)] = &[
    ("`list`, `status`, `watch`, `wait`", |c| c.detection),
    ("`view`", |c| c.conversation),
    ("`history`, `search`", |c| c.history),
    ("`cost`", |c| c.cost),
    ("`activity`", |c| c.activity),
    ("`tasks`, `stop`, `self`", |c| c.tasks),
    ("`view --subagent`", |c| c.subagent_calls),
    ("`open`", |c| c.open),
    ("`rename`", |c| c.rename),
];

fn header(names: &[String]) -> String {
    format!(
        "| {} |\n|---|{}\n",
        names.join(" | "),
        "---|".repeat(names.len() - 1)
    )
}

fn yes_no(on: bool, no: &str) -> &str {
    if on {
        "yes"
    } else {
        no
    }
}

/// Command × provider: "yes" when the provider's adapter declares what the
/// command reads.
pub(super) fn coverage_table() -> String {
    let entries = &registry().providers;
    let mut names = vec!["Command".to_string()];
    names.extend(entries.iter().map(super::help_name));
    let mut out = header(&names);
    for (i, (command, reads)) in COVERAGE_ROWS.iter().enumerate() {
        let cells: Vec<&str> = entries
            .iter()
            .map(|e| yes_no(reads(&adapters::capabilities(e.provider)), "no"))
            .collect();
        out += &format!("| {command} | {} |\n", cells.join(" | "));
        if i == 0 {
            out += &tree_row();
        }
    }
    out
}

/// `tree` and `wait --children` read what detection reads; the cell says
/// what they link (`treeLinks` of the registry).
fn tree_row() -> String {
    let cells: Vec<String> = registry()
        .providers
        .iter()
        .map(|e| {
            if adapters::capabilities(e.provider).detection {
                format!("yes ({})", e.tree_links.as_deref().unwrap_or("no links"))
            } else {
                "no".to_string()
            }
        })
        .collect();
    format!("| `tree`, `wait --children` | {} |\n", cells.join(" | "))
}

/// The name of a harness without "(preview)": `helpLabel` or label.
fn plain_name(e: &super::HarnessEntry) -> String {
    e.help_label.clone().unwrap_or_else(|| e.label.clone())
}

/// "Claude Code and Codex sessions can show it; Cursor Agent, Pi and
/// OpenCode sessions never do", from the `waiting_signal` capability.
pub(super) fn needs_attention_text() -> String {
    needs_attention_of(&registry().providers)
}

fn needs_attention_of(entries: &[super::HarnessEntry]) -> String {
    let (with, without): (Vec<_>, Vec<_>) = entries
        .iter()
        .partition(|e| adapters::capabilities(e.provider).waiting_signal);
    let names = |list: Vec<&super::HarnessEntry>| -> String {
        and_list(&list.into_iter().map(plain_name).collect::<Vec<_>>())
    };
    match (with.is_empty(), without.is_empty()) {
        (_, true) => "every provider's sessions can show it".to_string(),
        (true, false) => "no provider's sessions show it".to_string(),
        (false, false) => format!(
            "{} sessions can show it; {} sessions never do",
            names(with),
            names(without)
        ),
    }
}

/// The `list` goldens replayed from real records (a harness with a
/// `corpusDir`), "`list-claude-code.json`, … and `list-opencode.json`", in
/// registry order. A golden from a synthetic fixture is not among them.
pub(super) fn list_golden_text() -> String {
    list_goldens_of(&registry().providers)
}

fn list_goldens_of(entries: &[super::HarnessEntry]) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cli-golden");
    let names: Vec<String> = entries
        .iter()
        .filter(|e| e.corpus_dir.is_some())
        .map(|e| format!("{}.json", super::list_golden_name(e)))
        .filter(|name| dir.join(name).is_file())
        .map(|name| format!("`{name}`"))
        .collect();
    and_list(&names)
}

/// Alert rule × provider, from `AlertRule::supports`.
pub(super) fn alert_support_table() -> String {
    let entries = &registry().providers;
    let mut names = vec!["Rule".to_string()];
    names.extend(entries.iter().map(|e| e.label.clone()));
    let mut out = header(&names);
    for rule in AlertRule::ALL {
        let cells: Vec<&str> = entries
            .iter()
            .map(|e| yes_no(rule.supports(e.provider), "not applicable"))
            .collect();
        out += &format!("| `{}` | {} |\n", rule.as_str(), cells.join(" | "));
    }
    out
}

pub(super) fn key_list() -> String {
    registry()
        .providers
        .iter()
        .map(|e| format!("`{}`", e.provider.as_key()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One rendering and where it goes.
struct Kind {
    start: &'static str,
    end: &'static str,
    render: fn() -> String,
}

const AGENTS: Kind = Kind {
    start: "<!-- harness:agents -->",
    end: "<!-- /harness:agents -->",
    render: || agent_list(&registry().providers),
};
const KEYS: Kind = Kind {
    start: "<!-- harness:keys -->",
    end: "<!-- /harness:keys -->",
    render: key_list,
};
const COVERAGE: Kind = Kind {
    start: "<!-- harness:coverage:start -->\n",
    end: "<!-- harness:coverage:end -->",
    render: coverage_table,
};
const NEEDS_ATTENTION: Kind = Kind {
    start: "<!-- harness:needs-attention -->",
    end: "<!-- /harness:needs-attention -->",
    render: needs_attention_text,
};
const LIST_GOLDENS: Kind = Kind {
    start: "<!-- harness:list-goldens -->",
    end: "<!-- /harness:list-goldens -->",
    render: list_golden_text,
};
const ALERTS: Kind = Kind {
    start: "<!-- harness:alerts:start -->\n",
    end: "<!-- harness:alerts:end -->",
    render: alert_support_table,
};

/// The docs with renderings, from the repository root, and what each holds.
const DOCS: &[(&str, &[Kind])] = &[
    ("docs/cli.md", &[AGENTS, KEYS, COVERAGE, NEEDS_ATTENTION]),
    ("docs/alerts.md", &[ALERTS]),
    ("docs/cli-contract.md", &[LIST_GOLDENS]),
    (
        "skills/c9watch-cli/SKILL.md",
        &[AGENTS, KEYS, COVERAGE, NEEDS_ATTENTION],
    ),
    (
        "website/src/content/docs/compatibility.md",
        &[AGENTS, KEYS, COVERAGE],
    ),
    ("website/src/content/docs/how-it-works.md", &[AGENTS]),
];

/// Every rendering of `kind` in `doc`, as (byte offset, text). Fails when
/// the doc has none or a marker is not closed.
fn regions<'a>(file: &str, doc: &'a str, kind: &Kind) -> Vec<(usize, &'a str)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = doc[at..].find(kind.start) {
        let from = at + start + kind.start.len();
        let len = doc[from..]
            .find(kind.end)
            .unwrap_or_else(|| panic!("{file}: {} is not closed", kind.start.trim()));
        found.push((from, &doc[from..from + len]));
        at = from + len + kind.end.len();
    }
    assert!(!found.is_empty(), "{file}: no {} marker", kind.start.trim());
    found
}

/// `UPDATE_DOCS=1` rewrites the renderings in place instead of failing.
#[test]
fn doc_lists_match_the_registry() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let update = std::env::var_os("UPDATE_DOCS").is_some();
    let mut problems = Vec::new();
    for (file, kinds) in DOCS {
        let mut doc = std::fs::read_to_string(root.join(file)).unwrap();
        for kind in *kinds {
            let expected = (kind.render)();
            // Last first, so the offsets of the earlier ones stay valid.
            let found: Vec<(usize, usize)> = regions(file, &doc, kind)
                .into_iter()
                .map(|(offset, text)| (offset, text.len()))
                .collect();
            for &(offset, len) in found.iter().rev() {
                let text = &doc[offset..offset + len];
                if text != expected && update {
                    doc.replace_range(offset..offset + len, &expected);
                } else if text != expected {
                    let line = doc[..offset].lines().count();
                    problems.push(format!(
                        "{file}:{line}: replace the text after {} with:\n\n{expected}\n",
                        kind.start.trim()
                    ));
                }
            }
        }
        if update {
            std::fs::write(root.join(file), &doc).unwrap();
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The coverage table's last row stands for three commands: they agree.
#[test]
fn tasks_stop_and_self_go_together() {
    for e in &registry().providers {
        let c = adapters::capabilities(e.provider);
        assert_eq!(c.tasks, c.stop, "{:?}", e.provider);
        assert_eq!(c.tasks, c.primary, "{:?}", e.provider);
    }
}

/// The renderings of the five providers M9 started from, as the docs had
/// them by hand.
#[test]
fn renderings_of_the_first_five_providers() {
    assert_eq!(
        agent_list(&registry().providers[..5]),
        "Claude Code, Codex, Cursor Agent, Pi and OpenCode"
    );
    assert!(key_list().starts_with("`claudeCode`, `codex`, `cursor`, `pi`, `opencode`"));
    let coverage = coverage_table();
    assert!(
        coverage.starts_with("| Command | Claude Code | Codex | Cursor Agent | Pi | OpenCode |")
    );
    assert!(
        coverage.contains("| `list`, `status`, `watch`, `wait` | yes | yes | yes | yes | yes |")
    );
    // M8's hand-written row, byte for byte.
    assert!(coverage.contains(
        "| `tree`, `wait --children` | yes (subagents, teammates) | yes (threads) | yes (subagent chats) | yes (no links) | yes (child sessions) |"
    ));
    assert!(coverage.contains("| `cost` | yes | yes | no | yes | no |"));
    assert!(coverage.contains("| `activity` | yes | yes | no | no | no |"));
    assert!(alert_support_table()
        .contains("| `error` | yes | not applicable | not applicable | yes | not applicable |"));
    // M8's sentence named the three providers that never show it.
    let five = &registry().providers[..5];
    assert_eq!(
        needs_attention_of(five),
        "Claude Code and Codex sessions can show it; Cursor Agent, Pi and OpenCode sessions never do"
    );
    assert_eq!(
        list_goldens_of(five),
        "`list-claude-code.json`, `list-codex.json`, `list-cursor.json`, `list-pi.json` and `list-opencode.json`"
    );
}

/// Every harness says what `tree` links, and "no links" is exactly the
/// harnesses without the `subagents` capability.
#[test]
fn tree_links_follow_the_subagents_capability() {
    for e in &registry().providers {
        let links = e
            .tree_links
            .as_deref()
            .unwrap_or_else(|| panic!("{:?} has no treeLinks", e.provider));
        assert_eq!(
            links == "no links",
            !adapters::capabilities(e.provider).subagents,
            "{:?}: {links}",
            e.provider
        );
    }
}
