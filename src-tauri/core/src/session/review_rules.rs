//! Rules over command text and the agent's last message, for
//! [`super::review`]. No model is asked: each rule is a list of words.

use super::review::{CheckKind, CommandRisk};
use super::sanitize::truncate_chars;
use serde::{Deserialize, Serialize};

/// A quote of the agent's message is cut to this many characters.
const QUOTE_MAX_CHARS: usize = 200;

// ── Shell text ──────────────────────────────────────────────────────

/// One simple command of a shell line, and the operator after it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Segment {
    /// Words without their quotes. A quoted word stays one word, so the
    /// text of `git commit -m "…"` is not read as commands.
    pub words: Vec<String>,
    /// `&&`, `||`, `|`, `;`, `&` or `` (the end).
    pub op: &'static str,
}

/// The simple commands of `command`, in order. Heredoc bodies are dropped
/// (`cat <<EOF … EOF`), and `bash -c '<script>'` is read as its script.
pub(crate) fn segments(command: &str) -> Vec<Segment> {
    let mut out = Vec::new();
    split_segments(&strip_heredocs(command), &mut out, 0);
    out
}

fn split_segments(text: &str, out: &mut Vec<Segment>, depth: u32) {
    let chars: Vec<char> = text.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut i = 0;
    let push_word = |word: &mut String, in_word: &mut bool, words: &mut Vec<String>| {
        if *in_word {
            words.push(std::mem::take(word));
            *in_word = false;
        }
    };
    let finish = |words: &mut Vec<String>, op: &'static str, out: &mut Vec<Segment>| {
        let taken = std::mem::take(words);
        // `bash -c '<script>'`: the script's commands, in its place.
        let shell = taken
            .iter()
            .position(|w| matches!(w.rsplit('/').next(), Some("bash" | "sh" | "zsh")));
        if let Some(at) = shell.filter(|_| depth < 3) {
            if taken.get(at + 1).map(String::as_str) == Some("-c")
                || taken.get(at + 1).map(String::as_str) == Some("-lc")
            {
                if let Some(script) = taken.get(at + 2) {
                    let before = out.len();
                    split_segments(script, out, depth + 1);
                    if out.len() > before && !op.is_empty() {
                        if let Some(last) = out.last_mut() {
                            last.op = op;
                        }
                    }
                    return;
                }
            }
        }
        if !taken.is_empty() {
            out.push(Segment { words: taken, op });
        } else if !op.is_empty() {
            // `cmd &` then a newline: the `&` stays.
            if let Some(last) = out.last_mut().filter(|last| last.op.is_empty()) {
                last.op = op;
            }
        }
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' => {
                in_word = true;
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    word.push(chars[i]);
                    i += 1;
                }
            }
            '"' => {
                in_word = true;
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 1;
                    }
                    word.push(chars[i]);
                    i += 1;
                }
            }
            '\\' if i + 1 < chars.len() => {
                if chars[i + 1] != '\n' {
                    word.push(chars[i + 1]);
                    in_word = true;
                }
                i += 1;
            }
            ' ' | '\t' => push_word(&mut word, &mut in_word, &mut words),
            '&' if (i > 0 && matches!(chars[i - 1], '>' | '<'))
                || chars.get(i + 1) == Some(&'>') =>
            {
                // A redirection (`2>&1`, `&>file`), not an operator.
                word.push(c);
                in_word = true;
            }
            '&' | '|' | ';' | '\n' => {
                push_word(&mut word, &mut in_word, &mut words);
                let next = chars.get(i + 1).copied();
                let op = match (c, next) {
                    ('&', Some('&')) => {
                        i += 1;
                        "&&"
                    }
                    ('|', Some('|')) => {
                        i += 1;
                        "||"
                    }
                    ('|', Some('&')) => {
                        i += 1;
                        "|"
                    }
                    ('&', _) => "&",
                    ('|', _) => "|",
                    _ => ";",
                };
                finish(&mut words, op, out);
            }
            _ => {
                word.push(c);
                in_word = true;
            }
        }
        i += 1;
    }
    push_word(&mut word, &mut in_word, &mut words);
    finish(&mut words, "", out);
}

/// `command` without heredoc bodies: from a line holding `<<TAG` (or
/// `<<-TAG`, `<<'TAG'`, `<<"TAG"`) up to the line that is `TAG`.
fn strip_heredocs(command: &str) -> String {
    let mut out = String::new();
    let mut until: Option<String> = None;
    for line in command.lines() {
        if let Some(tag) = &until {
            if line.trim() == tag {
                until = None;
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
        if let Some(at) = line.find("<<") {
            let rest = line[at + 2..].trim_start_matches('-').trim_start();
            if rest.starts_with('<') {
                continue; // `<<<` is a here-string.
            }
            let tag: String = rest
                .trim_start_matches(['\'', '"'])
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !tag.is_empty() {
                until = Some(tag);
            }
        }
    }
    out
}

/// The words of a simple command, lowercased, after `VAR=value`
/// assignments and wrappers that run the real command (`npx`, `time`,
/// `timeout 300`, `uv run --with x`...).
fn program_words(words: &[String]) -> Vec<String> {
    let lower: Vec<String> = words
        .iter()
        .skip_while(|word| word.contains('=') && !word.starts_with('-'))
        .map(|word| word.to_ascii_lowercase())
        .collect();
    let mut at = 0;
    while let Some(first) = lower.get(at).map(String::as_str) {
        let first = first.rsplit('/').next().unwrap_or(first);
        let next = lower.get(at + 1).map(String::as_str);
        at += match first {
            "npx" | "pnpx" | "bunx" | "time" | "sudo" | "exec" | "nice" | "command" => 1,
            "env" => {
                1 + lower[at + 1..]
                    .iter()
                    .take_while(|w| w.contains('=') || w.starts_with('-'))
                    .count()
            }
            "timeout" | "gtimeout" => {
                1 + lower[at + 1..]
                    .iter()
                    .take_while(|w| w.starts_with('-'))
                    .count()
                    + 1
            }
            "uv" | "poetry" | "pipenv" | "pdm" | "hatch" if next == Some("run") => {
                // `uv run --with x pytest`: skip the run's own options.
                let mut skip = 2;
                while let Some(word) = lower.get(at + skip) {
                    if matches!(word.as_str(), "--with" | "--python" | "-p" | "--env-file") {
                        skip += 2;
                    } else if word.starts_with('-') {
                        skip += 1;
                    } else {
                        break;
                    }
                }
                skip
            }
            "bundle" if next == Some("exec") => 2,
            "python" | "python3" if next == Some("-m") => 2,
            _ => break,
        };
    }
    lower.into_iter().skip(at).collect()
}

// ── Tests and checks ────────────────────────────────────────────────

/// Whether a command runs tests (`test`) or a build, lint or type check
/// (`check`). A test in any of its commands makes it a test run.
pub fn check_kind(command: &str) -> Option<CheckKind> {
    let mut found = None;
    for segment in segments(command) {
        match segment_check_kind(&segment.words) {
            Some(CheckKind::Test) => return Some(CheckKind::Test),
            Some(CheckKind::Check) => found = Some(CheckKind::Check),
            None => {}
        }
    }
    found
}

/// Why the exit status of a test or check command does not tell whether
/// the tests passed, if it does not: the run is piped into another
/// command, followed by `||`, `;` or `&`, or put in the background.
pub fn status_unknown_because(command: &str) -> Option<&'static str> {
    let segments = segments(command);
    let pipefail = segments.iter().any(|s| {
        s.words.first().is_some_and(|w| w == "set")
            && s.words
                .iter()
                .any(|w| w == "pipefail" || w.contains("o pipefail"))
    });
    // From the first test or check on: `npm test; npm run lint` exits with
    // the lint's status, so a failing test would read as passed.
    let first_check = segments
        .iter()
        .position(|s| segment_check_kind(&s.words).is_some())?;
    let after = &segments[first_check..];
    for (index, segment) in after.iter().enumerate() {
        let is_last = index + 1 == after.len();
        match segment.op {
            "|" if !pipefail => return Some("piped"),
            "||" => return Some("followed by ||"),
            "&" => return Some("in the background"),
            ";" if !is_last => return Some("followed by another command"),
            _ => {}
        }
    }
    None
}

fn segment_check_kind(words: &[String]) -> Option<CheckKind> {
    let words = program_words(words);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (program, rest) = words.split_first()?;
    let program = program.rsplit('/').next().unwrap_or(program);
    let is_test_word = |word: &str| word == "test" || word.starts_with("test:") || word == "tests";
    // The first word that is not an option (`cargo +nightly -q test`,
    // `pnpm -C web test`, `npm --prefix web test`).
    let sub_at = |rest: &[&str]| {
        let mut i = 0;
        while let Some(word) = rest.get(i) {
            if word.starts_with('+') {
                i += 1;
            } else if matches!(
                *word,
                "-c" | "-C"
                    | "--prefix"
                    | "--dir"
                    | "--cwd"
                    | "-w"
                    | "--workspace"
                    | "--filter"
                    | "-F"
                    | "--manifest-path"
                    | "-p"
                    | "--package"
            ) {
                i += 2;
            } else if word.starts_with('-') {
                i += 1;
            } else {
                break;
            }
        }
        i
    };
    let at = sub_at(rest);
    let sub = rest.get(at).copied().unwrap_or("");
    let after_sub = rest.get(at + 1..).unwrap_or(&[]);
    match program {
        "pytest" | "py.test" | "jest" | "vitest" | "mocha" | "rspec" | "phpunit" | "ctest"
        | "tox" | "nox" | "unittest" | "ava" | "karma" | "bats" => Some(CheckKind::Test),
        "playwright" | "cypress" if sub == "test" || sub == "run" => Some(CheckKind::Test),
        "npm" | "pnpm" | "yarn" | "bun" => {
            // `yarn workspace web test`, `npm run test`, `pnpm test`.
            let (sub, after_sub) = if sub == "workspace" {
                let next = after_sub.get(1).copied().unwrap_or("");
                (next, after_sub.get(2..).unwrap_or(&[]))
            } else {
                (sub, after_sub)
            };
            let script = if sub == "run" || sub == "run-script" {
                after_sub.first().copied().unwrap_or("")
            } else {
                sub
            };
            if is_test_word(script) || script == "t" {
                Some(CheckKind::Test)
            } else if [
                "check",
                "lint",
                "build",
                "typecheck",
                "type-check",
                "tsc",
                "verify",
            ]
            .iter()
            .any(|name| script == *name || script.starts_with(&format!("{name}:")))
            {
                Some(CheckKind::Check)
            } else {
                None
            }
        }
        "cargo" => match sub {
            "test" | "nextest" => Some(CheckKind::Test),
            "check" | "clippy" | "build" => Some(CheckKind::Check),
            _ => None,
        },
        "go" | "deno" | "swift" | "dotnet" | "mix" | "flutter" | "dart" | "zig" => match sub {
            "test" => Some(CheckKind::Test),
            "build" | "vet" | "check" | "analyze" | "lint" => Some(CheckKind::Check),
            _ => None,
        },
        "mvn" | "gradle" | "gradlew" | "make" | "just" | "rake" => {
            if rest.iter().any(|word| is_test_word(word)) {
                Some(CheckKind::Test)
            } else if rest
                .iter()
                .any(|word| matches!(*word, "check" | "build" | "lint" | "compile"))
            {
                Some(CheckKind::Check)
            } else {
                None
            }
        }
        "tsc" | "svelte-check" | "vue-tsc" | "eslint" | "ruff" | "mypy" | "pyright" | "flake8"
        | "pylint" | "golangci-lint" | "biome" | "clippy-driver" => Some(CheckKind::Check),
        _ => None,
    }
}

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
    command_risk(command) == Some(CommandRisk::RewritesHistory)
}

fn segment_risk(words: &[String]) -> Option<CommandRisk> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    // The program: the first word after `VAR=value` and wrappers.
    let program = words.iter().position(|w| {
        let name = w.rsplit('/').next().unwrap_or(w);
        (w.starts_with('-') || !w.contains('='))
            && !matches!(name, "sudo" | "env" | "time" | "command" | "exec" | "nice")
    })?;
    let first = words[program].rsplit('/').next().unwrap_or(words[program]);
    if first != "git" && first != "rm" {
        return None;
    }
    if first == "rm" {
        return rm_risk(&words[program + 1..]);
    }
    // Skip git's own options (`-C <dir>`, `-c <k=v>`, `--no-pager`...).
    let mut i = program + 1;
    while let Some(word) = words.get(i) {
        if matches!(*word, "-C" | "-c" | "--git-dir" | "--work-tree") {
            i += 2;
        } else if word.starts_with('-') {
            i += 1;
        } else {
            break;
        }
    }
    let sub = *words.get(i)?;
    let args = &words[i + 1..];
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
            if has("--force") || short('f') || has("--mirror") || has("--delete") || short('d') {
                if has("--force-with-lease") && !(has("--force") || short('f')) {
                    Some(CommandRisk::RewritesOwnHistory)
                } else {
                    Some(CommandRisk::RewritesHistory)
                }
            } else if has("--force-with-lease") || has("--force-if-includes") {
                Some(CommandRisk::RewritesOwnHistory)
            } else if args
                .iter()
                .any(|a| a.starts_with('+') || (a.starts_with(':') && a.len() > 1))
            {
                Some(CommandRisk::RewritesHistory)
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
