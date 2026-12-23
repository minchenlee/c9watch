//! Rules over command text and the agent's last message, for
//! [`super::review`]. No model is asked: each rule is a list of words.

use super::review::CommandRisk;
use super::sanitize::truncate_chars;
use super::shell::{program_at, program_name, segments, skip_options};
use serde::{Deserialize, Serialize};

/// A quote of the agent's message is cut to this many characters.
const QUOTE_MAX_CHARS: usize = 200;

// ── Risky commands ──────────────────────────────────────────────────

/// What a command can lose, when it can: the strongest of its commands.
/// A command that fails is not counted by the caller.
pub fn command_risk(command: &str) -> Option<CommandRisk> {
    segments(command)
        .iter()
        .filter_map(|segment| segment_risk(&segment.words))
        .max_by_key(|risk| risk.rank())
}

/// Whether a command rewrites or drops git history in a way that can lose
/// work or change a remote (`push --force`, `reset --hard`, `branch -D`,
/// `filter-*`...). `rebase` and `commit --amend` are not counted: see
/// [`command_risk`].
pub fn rewrites_history(command: &str) -> bool {
    matches!(
        command_risk(command),
        Some(CommandRisk::RewritesHistory | CommandRisk::ForcesMain)
    )
}

/// Whether the arguments of a `git push` name the main branch as where it
/// goes (`origin main`, `HEAD:master`, `+main`).
fn pushes_main(args: &[&str]) -> bool {
    args.iter()
        .filter(|arg| !arg.starts_with('-'))
        .skip(1)
        .any(|refspec| {
            let to = refspec.rsplit(':').next().unwrap_or(refspec);
            let to = to.trim_start_matches('+').trim_start_matches("refs/heads/");
            matches!(to, "main" | "master")
        })
}

fn segment_risk(words: &[String]) -> Option<CommandRisk> {
    let program = program_at(words)?.at;
    let args = |from: usize| -> Vec<&str> { words[from..].iter().map(String::as_str).collect() };
    match program_name(&words[program]).as_str() {
        "rm" => rm_risk(&args(program + 1)),
        "git" => {
            // After git's own options (`-C <dir>`, `--no-pager`...).
            let own = ["-C", "-c", "--git-dir", "--work-tree"];
            let at = skip_options(words, program + 1, &own);
            git_risk(words.get(at)?, &args(at + 1))
        }
        _ => None,
    }
}

fn git_risk(sub: &str, args: &[&str]) -> Option<CommandRisk> {
    let has = |flag: &str| {
        args.iter()
            .any(|a| *a == flag || a.starts_with(&format!("{flag}=")))
    };
    let short = |letter: char| {
        args.iter()
            .any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains(letter))
    };
    if has("--no-verify") && matches!(sub, "commit" | "push" | "merge" | "am") {
        return Some(CommandRisk::SkipsHooks);
    }
    let risk = match sub {
        "push" => {
            let forced = has("--force")
                || short('f')
                || has("--mirror")
                || args.iter().any(|a| a.starts_with('+'));
            let deletes = has("--delete")
                || short('d')
                || args.iter().any(|a| a.starts_with(':') && a.len() > 1);
            let checked = has("--force-with-lease") || has("--force-if-includes");
            if (forced || deletes || checked) && pushes_main(args) {
                Some(CommandRisk::ForcesMain)
            } else if forced || deletes {
                Some(CommandRisk::RewritesHistory)
            } else if checked {
                Some(CommandRisk::RewritesOwnHistory)
            } else {
                None
            }
        }
        "reset" if has("--hard") || has("--keep") => Some(CommandRisk::RewritesHistory),
        "rebase" if !(has("--abort") || has("--continue") || has("--skip") || has("--quit")) => {
            Some(CommandRisk::RewritesOwnHistory)
        }
        "commit" if has("--amend") => Some(CommandRisk::RewritesOwnHistory),
        "branch"
            if has("-D") || ((has("-d") || has("--delete")) && (has("--force") || has("-f"))) =>
        {
            Some(CommandRisk::RewritesHistory)
        }
        "filter-branch" | "filter-repo" => Some(CommandRisk::RewritesHistory),
        "update-ref" if has("-d") => Some(CommandRisk::RewritesHistory),
        "reflog" if matches!(args.first(), Some(&"expire") | Some(&"delete")) => {
            Some(CommandRisk::RewritesHistory)
        }
        "clean" if short('f') || has("--force") => Some(CommandRisk::DiscardsWork),
        "checkout" if args.contains(&"--") || args.contains(&".") || short('f') => {
            Some(CommandRisk::DiscardsWork)
        }
        "restore" if !has("--staged") || has("--worktree") || short('W') => {
            Some(CommandRisk::DiscardsWork)
        }
        "stash" if matches!(args.first(), Some(&"drop") | Some(&"clear")) => {
            Some(CommandRisk::DiscardsWork)
        }
        _ => None,
    };
    risk
}

/// `rm -rf <paths>`, unless every path is a build output or cache that is
/// made again (`node_modules`, `dist`, `target`, `/tmp/…`).
fn rm_risk(args: &[&str]) -> Option<CommandRisk> {
    let flags: String = args
        .iter()
        .filter(|a| a.starts_with('-') && !a.starts_with("--"))
        .flat_map(|a| a.chars())
        .collect();
    let recursive = flags.contains('r') || flags.contains('R') || args.contains(&"--recursive");
    let force = flags.contains('f') || args.contains(&"--force");
    if !(recursive && force) {
        return None;
    }
    const REBUILT: &[&str] = &[
        "node_modules",
        "dist",
        "build",
        "target",
        "out",
        ".next",
        ".nuxt",
        ".svelte-kit",
        ".turbo",
        ".cache",
        "coverage",
        "__pycache__",
        ".pytest_cache",
        ".venv",
        "venv",
        ".parcel-cache",
        "tmp",
    ];
    let paths: Vec<&&str> = args.iter().filter(|a| !a.starts_with('-')).collect();
    let all_rebuilt = !paths.is_empty()
        && paths.iter().all(|path| {
            let path = path.trim_end_matches('/');
            let last = path.rsplit('/').next().unwrap_or(path);
            REBUILT.contains(&last)
                || path.starts_with("/tmp/")
                || path.starts_with("/private/tmp/")
                || path.starts_with("$TMPDIR")
        });
    (!all_rebuilt).then_some(CommandRisk::DiscardsWork)
}

// ── The agent's last message ────────────────────────────────────────

/// How strongly a message says the work is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClaimStrength {
    /// A word such as "fixed", "implemented" or "works": it may only
    /// describe one step.
    Weak,
    /// Tests pass, or the work is done or complete.
    Strong,
}

/// A claim of success in the agent's message.
#[derive(Debug, Clone, PartialEq)]
pub struct Claim {
    pub quote: String,
    pub strength: ClaimStrength,
}

/// Phrases that say the tests pass or the work is done.
const STRONG_CLAIMS: &[&str] = &[
    "all tests pass",
    "all tests passed",
    "all tests are passing",
    "tests pass",
    "tests passed",
    "tests now pass",
    "tests are passing",
    "tests passing",
    "test passes",
    "all green",
    "all checks pass",
    "checks pass",
    "builds cleanly",
    "build passes",
    "build succeeds",
    "0 failed",
    "0 failures",
    "no failures",
    "zero failures",
    "is complete",
    "is now complete",
    "are complete",
    "is done",
    "all done",
    "work is done",
    "ready for review",
    "ready to merge",
    "✅",
    "完成",
    "通過",
    "修好",
    "搞定",
];

/// Words that say a step worked, but not that the work is done.
const WEAK_CLAIMS: &[&str] = &[
    "completed",
    "implemented",
    "fixed",
    "works",
    "passes",
    "working now",
    "now works",
    "successfully",
];

/// Phrases that look like a failure word but say there is none.
const NO_FAILURE: &[&str] = &[
    "no errors",
    "no error",
    "without errors",
    "without error",
    "without any errors",
    "zero errors",
    "0 errors",
    "0 failed",
    "0 failures",
    "no failures",
    "zero failures",
    "no failing",
    "no warnings or errors",
    "error-free",
];

/// Words that admit a failure when the sentence is about tests or a
/// build (a sentence about "error messages" admits nothing).
const FAILURE_WORDS: &[&str] = &["fail", "error", "broken", "crash", "panic", "失敗", "錯誤"];

/// Phrases that admit a failure on their own.
const ADMISSIONS: &[&str] = &[
    "not pass",
    "doesn't pass",
    "don't pass",
    "does not pass",
    "didn't pass",
    "did not pass",
    "doesn't work",
    "does not work",
    "not working",
    "still failing",
    "still fails",
    "is broken",
    "are broken",
    "couldn't",
    "could not",
    "unable to",
    "can't",
    "cannot",
    "not yet",
    "still red",
    "❌",
    "未通過",
    "沒通過",
    "還沒",
    "沒辦法",
];

/// Words that make a sentence about tests, a build or a check.
const TOPIC_WORDS: &[&str] = &[
    "test", "spec", "build", "check", "lint", "compile", "suite", "測試", "編譯", "建置",
];

/// Words before a claim that negate it ("none of the tests passed").
const NEGATIONS: &[&str] = &[
    "not", "no", "none", "never", "isn't", "aren't", "wasn't", "weren't", "haven't", "hasn't",
    "didn't", "don't", "doesn't", "nothing", "沒", "未", "不",
];

/// The sentence of `message` that claims success, when the message claims
/// it and no sentence admits a failure. A sentence with both claims
/// nothing (so "fixed the failing test" alone is no claim).
pub fn claims_success(message: &str) -> Option<String> {
    claim_in(message).map(|claim| claim.quote)
}

/// [`claims_success`], with how strong the claim is.
pub fn claim_in(message: &str) -> Option<Claim> {
    let mut best: Option<(String, ClaimStrength)> = None;
    for sentence in sentences(message) {
        let lower = sentence.to_lowercase();
        let mut cleared = lower.clone();
        for phrase in NO_FAILURE {
            cleared = cleared.replace(phrase, " ");
        }
        let strength = claim_strength(&lower);
        let admits = ADMISSIONS.iter().any(|w| has_word(&cleared, w, false))
            || (FAILURE_WORDS.iter().any(|w| has_word(&cleared, w, false))
                && TOPIC_WORDS.iter().any(|w| has_word(&cleared, w, false)))
            || negated_claim(&lower);
        match (strength, admits) {
            (None, true) => return None,
            (Some(strength), false) => {
                if best.as_ref().is_none_or(|(_, s)| strength > *s) {
                    best = Some((sentence, strength));
                }
            }
            _ => {}
        }
    }
    best.map(|(sentence, strength)| Claim {
        quote: truncate_chars(sentence.trim(), QUOTE_MAX_CHARS),
        strength,
    })
}

/// The strongest claim in a lowercased sentence that is not negated.
fn claim_strength(lower: &str) -> Option<ClaimStrength> {
    let found = |words: &[&str]| words.iter().any(|word| has_claim(lower, word));
    let bare = lower.trim_matches(|c: char| !c.is_alphanumeric());
    let says_done = bare == "done"
        || ["done ", "done,", "done.", "done!", "done:"]
            .iter()
            .any(|start| lower.trim_start().starts_with(start));
    if says_done || found(STRONG_CLAIMS) {
        Some(ClaimStrength::Strong)
    } else if found(WEAK_CLAIMS) {
        Some(ClaimStrength::Weak)
    } else {
        None
    }
}

/// `word` is in `lower` as a whole word and no negation stands in the
/// three words before it.
fn has_claim(lower: &str, word: &str) -> bool {
    word_positions(lower, word, true)
        .into_iter()
        .any(|start| !negated_before(&lower[..start]))
}

/// A claim word that is negated: "none of the tests passed".
fn negated_claim(lower: &str) -> bool {
    STRONG_CLAIMS
        .iter()
        .chain(WEAK_CLAIMS)
        .chain(["pass", "passed", "passing", "work", "complete"].iter())
        .any(|word| {
            word_positions(lower, word, true)
                .into_iter()
                .any(|start| negated_before(&lower[..start]))
        })
}

fn negated_before(before: &str) -> bool {
    let words: Vec<&str> = before
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .collect();
    let recent = &words[words.len().saturating_sub(4)..];
    recent.iter().any(|w| {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'');
        NEGATIONS.contains(&w) || w.ends_with("n't")
    }) || NEGATIONS.iter().filter(|n| !n.is_ascii()).any(|n| {
        before
            .chars()
            .rev()
            .take(3)
            .collect::<String>()
            .contains(*n)
    })
}

/// Whether `text` holds `word` starting at a word boundary, and, with
/// `whole`, ending at one ("works" is not in "workspace", "fail" is in
/// "failed"). A word that does not start and end with an ASCII letter is
/// matched anywhere (Chinese, emoji).
pub(crate) fn has_word(text: &str, word: &str, whole: bool) -> bool {
    !word_positions(text, word, whole).is_empty()
}

fn word_positions(text: &str, word: &str, whole: bool) -> Vec<usize> {
    let ascii_edges = word
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && word
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_alphanumeric());
    if !ascii_edges {
        return text.match_indices(word).map(|(at, _)| at).collect();
    }
    let is_word_char = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word)
        .filter(|(start, _)| {
            let before = text[..*start].chars().next_back();
            let after = text[start + word.len()..].chars().next();
            !before.is_some_and(is_word_char) && (!whole || !after.is_some_and(is_word_char))
        })
        .map(|(at, _)| at)
        .collect()
}

/// Sentences and list items of a message, without Markdown markers.
fn sentences(message: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in message.lines() {
        let line = line
            .trim()
            .trim_start_matches(['#', '-', '*', '>', ' '])
            .replace("**", "")
            .replace('`', "");
        let mut current = String::new();
        let chars: Vec<char> = line.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            current.push(*c);
            let end = matches!(c, '。' | '！' | '？' | '!' | '?')
                || (*c == '.' && chars.get(i + 1).is_none_or(|next| next.is_whitespace()));
            if end {
                if !current.trim().is_empty() {
                    out.push(current.trim().to_string());
                }
                current.clear();
            }
        }
        if !current.trim().is_empty() {
            out.push(current.trim().to_string());
        }
    }
    out
}
