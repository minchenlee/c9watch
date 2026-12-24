//! Rules over command text and the agent's last message, for
//! [`super::review`]. No model is asked: each rule is a list of words.

use super::command_files::{placed, Placed};
use super::review::CommandRisk;
use super::review_deletes::{deleted_by, is_made_again};
use super::sanitize::truncate_chars;
use super::shell::{program_at, program_name, segments, skip_options};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::LazyLock;

/// A quote of the agent's message is cut to this many characters.
const QUOTE_MAX_CHARS: usize = 200;

/// The pattern `text`, where `\b` is between ASCII letters: that of Unicode
/// makes a text with other letters slow to read.
pub(super) fn pattern(text: &str) -> Regex {
    Regex::new(&text.replace(r"\b", r"(?-u:\b)")).expect("a valid pattern")
}

// ── Risky commands ──────────────────────────────────────────────────

/// Where a command runs, for `git push` without the name of a branch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GitPlace<'a> {
    /// The main branch is checked out. Not when that is not known.
    pub on_main: bool,
    /// The session's folder.
    pub project: Option<&'a Path>,
}

impl GitPlace<'_> {
    /// The place after the command `words`, which can go to another branch,
    /// or to another repository. `is_sure`: it did run.
    fn after(self, words: &[String], is_sure: bool) -> Self {
        let is_main = |name: Option<&String>| name.is_some_and(|name| is_main_branch(name));
        let on_main = match self.git(words) {
            Some(("checkout" | "switch", args)) => {
                let has = |flags: &[&str]| args.iter().any(|arg| flags.contains(&arg.as_str()));
                let is_new = has(&[
                    "-b",
                    "-B",
                    "-c",
                    "-C",
                    "--create",
                    "--force-create",
                    "--orphan",
                ]);
                let mut names = args
                    .iter()
                    .take_while(|arg| *arg != "--")
                    .filter(|arg| !arg.starts_with('-'));
                match (names.next(), names.next()) {
                    // The branch before this one, or none.
                    _ if has(&["-", "--detach", "-d"]) => false,
                    (Some(name), _) if is_new => is_main_branch(name),
                    // `git checkout src/app.ts`, `git checkout main -- a.ts`
                    (Some(name), None) if !has_extension(name) && !has(&["--"]) => {
                        is_main_branch(name)
                    }
                    _ => self.on_main,
                }
            }
            Some(("branch", args))
                if args
                    .iter()
                    .any(|arg| matches!(arg.as_str(), "-m" | "-M" | "--move")) =>
            {
                is_main(args.last())
            }
            _ => match program_at(words).map(|program| &words[program.at..]) {
                Some([program, args @ ..]) if matches!(program.as_str(), "cd" | "pushd") => {
                    self.on_main && args.first().is_none_or(|folder| self.is_here(folder))
                }
                // `gh pr checkout 12`
                Some([program, args @ ..]) if program == "gh" => {
                    self.on_main && !args.iter().any(|arg| arg == "checkout")
                }
                _ => return self,
            },
        };
        Self {
            on_main: on_main && (self.on_main || is_sure),
            ..self
        }
    }

    /// The git command in `words` with its arguments, when it is one for the
    /// repository of the session's folder.
    fn git(self, words: &[String]) -> Option<(&str, &[String])> {
        let program = program_at(words)?.at;
        if program_name(&words[program]) != "git" {
            return None;
        }
        let at = skip_options(words, program + 1, GIT_OPTIONS);
        let is_other = words[program + 1..at.min(words.len())]
            .windows(2)
            .any(|pair| pair[0] == "-C" && !self.is_here(&pair[1]));
        (!is_other).then_some(())?;
        Some((words.get(at)?.as_str(), &words[at + 1..]))
    }

    /// Whether `folder` is in the session's folder.
    fn is_here(self, folder: &str) -> bool {
        // `cd "$(git rev-parse --show-toplevel)"`
        folder.contains("--show-toplevel")
            || (!folder.starts_with(['/', '~', '$', '-']) && !folder.contains(".."))
            || self
                .project
                .is_some_and(|project| Path::new(folder).starts_with(project))
    }
}

/// git's own options that take a value, before its command.
pub(super) const GIT_OPTIONS: &[&str] = &["-C", "-c", "--git-dir", "--work-tree"];

fn is_main_branch(name: &str) -> bool {
    matches!(name, "main" | "master")
}

fn has_extension(name: &str) -> bool {
    let file = name.rsplit('/').next().unwrap_or(name);
    file.rsplit_once('.').is_some_and(|(_, extension)| {
        !extension.is_empty() && extension.chars().all(|c| c.is_ascii_alphabetic())
    })
}

/// What a command can lose, when it can: each kind once, the strongest
/// first. And the place after it. A command that fails is not counted by
/// the caller.
pub fn command_risks<'a>(command: &str, place: GitPlace<'a>) -> (Vec<CommandRisk>, GitPlace<'a>) {
    let mut place = place;
    let mut risks: Vec<CommandRisk> = Vec::new();
    let mut before = "";
    for Placed { segment, .. } in placed(&segments(command), place.project, None) {
        for risk in segment_risks(&segment.words, place) {
            if !risks.contains(&risk) {
                risks.push(risk);
            }
        }
        let is_sure = !segment.conditional && before != "||";
        place = place.after(&segment.words, is_sure);
        before = segment.op;
    }
    risks.sort_by_key(|risk| std::cmp::Reverse(risk.rank()));
    (risks, place)
}

/// Whether a `git push` goes to the main branch: it names it (`origin main`,
/// `HEAD:master`, `+main`), or all branches, or none while the main branch
/// is checked out.
fn pushes_main(args: &[&str], on_main: bool) -> bool {
    let has = |flags: &[&str]| args.iter().any(|arg| flags.contains(arg));
    if has(&["--all", "--branches", "--mirror"]) {
        return true;
    }
    let names: Vec<&&str> = args.iter().filter(|arg| !arg.starts_with('-')).collect();
    let refs = names.get(1..).unwrap_or_default();
    if refs.is_empty() {
        return on_main && !has(&["--tags"]);
    }
    refs.iter().any(|refspec| {
        let refspec = refspec.trim_start_matches('+');
        // Without `:` it goes to the branch of the same name; `:` alone is
        // each branch that is there too.
        match refspec.rsplit_once(':') {
            Some((_, to)) => {
                let to = to.trim_start_matches("refs/heads/");
                is_main_branch(to) || matches!(to, "" | "*")
            }
            None if matches!(refspec, "HEAD" | "@") => on_main,
            None => is_main_branch(refspec.trim_start_matches("refs/heads/")),
        }
    })
}

fn segment_risks(words: &[String], place: GitPlace) -> Vec<CommandRisk> {
    let Some(program) = program_at(words).map(|program| program.at) else {
        return Vec::new();
    };
    let args = |from: usize| -> Vec<&str> { words[from..].iter().map(String::as_str).collect() };
    match program_name(&words[program]).as_str() {
        "rm" => rm_risk(&words[program + 1..]).into_iter().collect(),
        "git" => {
            // After git's own options (`-C <dir>`, `--no-pager`...).
            let at = skip_options(words, program + 1, GIT_OPTIONS);
            let Some(sub) = words.get(at) else {
                return Vec::new();
            };
            let args = args(at + 1);
            let is_dry_run = |arg: &&str| match sub.as_str() {
                "push" | "clean" if !arg.starts_with("--") && arg.starts_with('-') => {
                    arg.contains('n')
                }
                _ => *arg == "--dry-run",
            };
            if args.iter().any(is_dry_run) {
                return Vec::new();
            }
            let on_main = place.on_main && place.git(words).is_some();
            let skips = match sub.as_str() {
                "commit" => commits_without_hooks(&args),
                "push" | "merge" | "am" => args.contains(&"--no-verify"),
                _ => false,
            };
            let risk = git_risk(sub, &args, on_main);
            risk.into_iter()
                .chain(skips.then_some(CommandRisk::SkipsHooks))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// `git commit --no-verify`, which is also `-n`: `git commit -nm text`.
fn commits_without_hooks(args: &[&str]) -> bool {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if *arg == "--no-verify" {
            return true;
        }
        let flags = arg.strip_prefix('-').unwrap_or_default();
        if flags.starts_with('-') {
            continue;
        }
        // The rest is the value of one that takes it.
        let end = flags.find(['C', 'c', 'F', 'm', 't', 'u', 'S']);
        if flags[..end.unwrap_or(flags.len())].contains('n') {
            return true;
        }
        let has_value = end.is_some_and(|end| end + 1 < flags.len());
        if !has_value && flags.ends_with(['C', 'c', 'F', 'm', 't']) {
            args.next();
        }
    }
    false
}

fn git_risk(sub: &str, args: &[&str], on_main: bool) -> Option<CommandRisk> {
    let has = |flag: &str| {
        args.iter()
            .any(|a| *a == flag || a.starts_with(&format!("{flag}=")))
    };
    let short = |letter: char| {
        args.iter()
            .any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains(letter))
    };
    match sub {
        "push" => {
            let forced = has("--force")
                || short('f')
                || has("--mirror")
                || args.iter().any(|a| a.starts_with('+'));
            let deletes = has("--delete")
                || short('d')
                || args.iter().any(|a| a.starts_with(':') && a.len() > 1);
            let checked = has("--force-with-lease") || has("--force-if-includes");
            if (forced || deletes || checked) && pushes_main(args, on_main) {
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
    }
}

/// `rm -rf <paths>`, unless every path is temporary or is made again
/// (`node_modules`, `dist`, `/tmp/…`).
fn rm_risk(args: &[String]) -> Option<CommandRisk> {
    let paths = deleted_by(args)?;
    let is_harmless = !paths.is_empty() && paths.iter().all(|path| is_made_again(Path::new(path)));
    (!is_harmless).then_some(CommandRisk::DiscardsWork)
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
    /// The sentence speaks of tests, a build or a check.
    pub about_tests: bool,
}

impl Claim {
    /// Whether the sentence speaks of tests, not of a build or a check.
    pub fn is_of_tests(&self) -> bool {
        const WORDS: &[&str] = &["test", "spec", "suite", "測試", "测试"];
        let quote = self.quote.to_lowercase();
        WORDS.iter().any(|word| quote.contains(word))
    }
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
    "沒有失敗",
    "沒有錯誤",
    "沒有任何失敗",
    "沒有任何錯誤",
    "無失敗",
    "無錯誤",
    "零失敗",
    "零錯誤",
    "0 失敗",
    "0 項失敗",
    "0 個失敗",
    "0 錯誤",
    "0 個錯誤",
    "失敗 0",
    "錯誤 0",
];

/// Words that admit a failure when the sentence is about tests or a
/// build (a sentence about "error messages" admits nothing).
const FAILURE_WORDS: &[&str] = &[
    "fail",
    "error",
    "broken",
    "crash",
    "panic",
    "timed out",
    "失敗",
    "錯誤",
    "逾時",
    "超時",
];

/// Words that say of a failure in the same clause that it is gone: "fixed the
/// failing test".
const REPAIRS: &[&str] = &[
    "fix",
    "repair",
    "resolv",
    "correct",
    "handl",
    "no longer",
    "修",
    "解決",
    "處理",
    "排除",
];

/// Phrases that say of tests or a build that they did not run.
const NOT_RUN: &[&str] = &[
    "not run",
    "n't run",
    "not been run",
    "n't been run",
    "without running",
    "not executed",
    "not tested",
    "untested",
    "not verified",
    "unverified",
    "無法執行",
    "無法跑",
    "無法驗證",
    "不能執行",
    "未執行",
    "未跑",
    "未重跑",
    "未驗證",
    "未測試",
    "沒有執行",
    "沒有跑",
    "沒有重跑",
    "沒跑",
    "尚未",
];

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

/// Words that make what follows them in the sentence a case that may not be
/// there: "if the tag is wrong, the tests pass".
const CONDITIONS: &[&str] = &[
    "if", "when", "once", "unless", "until", "assuming", "suppose", "如果", "若", "要是", "一旦",
    "等到", "當",
];

/// Words shortly before a claim that make it a wish, a guess, a task or what
/// another says: "the tests should all pass", "make sure the build passes".
const NOT_CLAIMED: &[&str] = &[
    "would",
    "should",
    "could",
    "might",
    "may",
    "will",
    "must",
    "whether",
    "ensure",
    "ensures",
    "make sure",
    "expect",
    "expects",
    "expected",
    "need to",
    "needs to",
    "have to",
    "has to",
    "want to",
    "so that",
    "can be",
    "says",
    "claims",
    "states",
    "應該",
    "可能",
    "是否",
    "必須",
    "需要",
    "確保",
];

/// The sentence of `message` that claims success most, first of all about
/// the tests, when the message claims it and nothing in it admits a failure:
/// "312 passed, 1 timed out". "Fixed the failing test" neither claims nor
/// admits one.
pub fn claims_success(message: &str) -> Option<String> {
    claim_in(message).map(|claim| claim.quote)
}

/// [`claims_success`], with how strong the claim is.
pub fn claim_in(message: &str) -> Option<Claim> {
    // The sentence, how strong its claim is, and whether that is about tests.
    let mut best: Option<(String, (ClaimStrength, bool))> = None;
    for sentence in sentences(message) {
        let lower = sentence.to_lowercase();
        let mut cleared = lower.clone();
        for phrase in NO_FAILURE {
            cleared = cleared.replace(phrase, " ");
        }
        if admits_failure(&cleared) {
            return None;
        }
        let strength = claim_strength(&lower);
        let admits = has_one_of(&cleared, ADMISSIONS)
            || (has_one_of(&cleared, FAILURE_WORDS) && has_one_of(&cleared, TOPIC_WORDS))
            || negated_claim(&lower);
        match (strength, admits) {
            (None, true) => return None,
            (Some(strength), false) => {
                let about_tests = TOPIC_WORDS.iter().any(|word| has_word(&lower, word, false));
                let claim = (strength, about_tests);
                if best.as_ref().is_none_or(|(_, best)| claim > *best) {
                    best = Some((sentence, claim));
                }
            }
            _ => {}
        }
    }
    best.map(|(sentence, (strength, about_tests))| Claim {
        quote: truncate_chars(sentence.trim(), QUOTE_MAX_CHARS),
        strength,
        about_tests,
    })
}

fn has_one_of(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| has_word(text, word, false))
}

/// Whether a lowercased sentence says that something failed or did not run,
/// whatever else it says.
fn admits_failure(sentence: &str) -> bool {
    // "1 failed", "2 個測試逾時"
    static COUNTED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?x) (?:^|[^\d.]) 0*[1-9]\d* \s*
              (?:項|個|筆|支|條)? \s* (?:測試|tests?|specs?|checks?|cases?)? \s*
              (?:仍|還是|還|still|are|is)? \s*
              (?:失敗|錯誤|逾時|超時|沒過|未過|沒通過|未通過
                |(?:fail(?:ed|ing|ures?|s)?|errors?|errored|timed\ out|broken)\b)",
        )
    });
    // "13/14 tests pass", "14 項中 13 項通過"
    static RATIO: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?x) \b (?<some>\d+) \s* (?:/|of|out\ of) \s* (?<all>\d+) \b
              | (?<of>\d+) \s* (?:項|個|筆|支|條) \S{0,4}? 中 \D{0,3}? (?<few>\d+)",
        )
    });
    let is_about_tests = has_one_of(sentence, TOPIC_WORDS);
    let is_left_out = |found: regex::Captures| {
        let number = |name: &str| found.name(name)?.as_str().parse::<u32>().ok();
        let some = number("some").or_else(|| number("few"));
        let all = number("all").or_else(|| number("of"));
        matches!((some, all), (Some(some), Some(all)) if some < all)
    };
    let is_partial = has_one_of(sentence, &["pass", "green", "通過"])
        && is_about_tests
        && RATIO.captures_iter(sentence).any(is_left_out);
    let clauses = sentence.split([',', ';', ':', '，', '；', '：']);
    let is_admission = |clause: &str| {
        !has_one_of(clause, REPAIRS)
            && (COUNTED.is_match(clause) || (is_about_tests && has_one_of(clause, FAILURE_WORDS)))
    };
    is_partial
        || (is_about_tests && has_one_of(sentence, NOT_RUN))
        || clauses.into_iter().any(is_admission)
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

/// `word` is in `lower` as a whole word, and what stands before it does not
/// negate it or make it a case, a wish or a guess.
fn has_claim(lower: &str, word: &str) -> bool {
    word_positions(lower, word, true)
        .into_iter()
        .map(|start| &lower[..start])
        .any(|before| !negated_before(before) && !supposed_before(before))
}

/// Whether the words before a claim make it one of what may be, or of what
/// another says.
fn supposed_before(before: &str) -> bool {
    if CONDITIONS.iter().any(|word| has_word(before, word, true)) {
        return true;
    }
    // "I checked whether it can be read, and all tests pass" claims it.
    let clause = before.rsplit([',', ';', ':', '，', '；', '：']).next();
    let words: Vec<&str> = clause.unwrap_or(before).split_whitespace().collect();
    let near = words[words.len().saturating_sub(5)..].join(" ");
    NOT_CLAIMED.iter().any(|word| has_word(&near, word, true))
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
