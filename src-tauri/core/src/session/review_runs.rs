//! What the records say about the result of a test run or a check, for the
//! review card ([`super::review`]).
//!
//! The exit status of `npm test` says whether the tests passed. That of
//! `npm test | tail -20` is `tail`'s. So a result comes from two places:
//!
//! - How the command ended. [`Flow`] tries every way in which its commands
//!   can have worked and failed, and drops those that do not give the
//!   recorded exit status. What the rest agree on is known: exit status 0
//!   of `cd web && npm test && ls | tail -3` shows that the tests passed.
//! - What it printed: the runner's own summary ([`super::test_output`]),
//!   and what the command itself says (`echo "exit $?"`, `|| echo FAILED`).
//!
//! What neither decides is unknown, with the reason. The output is read
//! once and not kept: only the line with the result is
//! ([`RunOutcome::line`]).

use super::review::{CheckKind, RunResult};
use super::review_runners::{commands_in, may_be_run, run_at, Found};
use super::review_unseen::can_speak_of_tests;
use super::shell::{
    is_assignment, program_at, program_name, steps, Group, Part, RedirectKind, Segment, Step, BOTH,
};
use super::test_output::{
    clean_lines, read_with_summaries, By, LineFilter, Run, Runner, Said, Summaries, View,
};
use regex::Regex;
use std::sync::LazyLock;

// ── The result ──────────────────────────────────────────────────────

/// How a command ended, as its record says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    /// With exit status 0.
    Ok,
    /// With another one, which may not be recorded.
    Failed(Option<i64>),
    /// It runs in the background, and how it ended is not recorded (yet).
    Background,
    /// Someone stopped it.
    Stopped,
    /// It was refused: nothing ran.
    Refused,
}

/// What a command printed, as its record holds it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Printed<'a> {
    pub text: &'a str,
    /// When the record leaves out some of it before `text`: what it has of
    /// the start.
    pub start: Option<&'a str>,
    /// The record leaves out the end.
    pub end_cut: bool,
}

/// The result of a command that is a test run or a check. When it runs
/// several, that of the strongest: one that failed, then one that is not
/// known.
#[derive(Debug, Clone, PartialEq)]
pub struct RunOutcome {
    /// What the result is about: `cargo build && cargo test` that ends at
    /// the build is a check that failed.
    pub kind: CheckKind,
    pub result: RunResult,
    /// Why the result is unknown.
    pub unknown_because: Option<&'static str>,
    /// The line of the output that gives the result; for an unknown one,
    /// a line that looks like a pass but may not be all there is.
    pub line: Option<String>,
    /// No test ran: none matched, or the runner did not start.
    pub none_ran: bool,
    /// Each run of the command, in the order of its text.
    pub(crate) runs: Vec<EachRun>,
}

/// One of the runs of a command.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EachRun {
    /// Its index in [`commands_in`] the command.
    pub at: usize,
    pub kind: CheckKind,
    pub went: Went,
    pub summaries: Summaries,
}

impl EachRun {
    /// Whether something kept it from running: what came before it failed, or
    /// the runner is not there.
    pub(crate) fn is_not_started(&self) -> bool {
        matches!(
            self.went,
            Went::NotRun { failed: true } | Went::NoTests(NOT_STARTED, _)
        )
    }

    /// How many tests it ran, when the output says so.
    pub(crate) fn tests(&self) -> Option<u32> {
        match &self.went {
            Went::Passed(_) | Went::Failed(_) => self.summaries.ran,
            _ => None,
        }
    }
}

/// What is known about one run.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Went {
    /// The command ended before it, because something failed or not.
    NotRun {
        failed: bool,
    },
    Passed(Option<String>),
    /// No test ran, and why.
    NoTests(&'static str, Option<String>),
    /// Why, and a line that looks like a pass.
    Unknown(&'static str, Option<String>),
    Failed(Option<String>),
}

impl Went {
    fn rank(&self) -> u8 {
        match self {
            Self::NotRun { .. } => 0,
            Self::Passed(None) => 1,
            Self::Passed(Some(_)) => 2,
            Self::NoTests(..) => 3,
            Self::Unknown(..) => 4,
            Self::Failed(None) => 5,
            Self::Failed(Some(_)) => 6,
        }
    }

    fn is_known(&self) -> bool {
        !matches!(self, Self::Unknown(..))
    }

    /// Whether something that it printed shows that it ran.
    pub(super) fn has_printed(&self) -> bool {
        matches!(
            self,
            Self::Passed(Some(_)) | Self::NoTests(_, Some(_)) | Self::Failed(Some(_))
        )
    }

    /// Fills in the line of `other` when both went the same way.
    fn or_line_of(self, other: Self) -> Self {
        match (self, other) {
            (Self::Passed(line), Self::Passed(more)) => Self::Passed(line.or(more)),
            (Self::Failed(line), Self::Failed(more)) => Self::Failed(line.or(more)),
            (Self::Unknown(because, line), Self::Unknown(_, more)) => {
                Self::Unknown(because, line.or(more))
            }
            (own, _) => own,
        }
    }

    /// This, from how the run ended, with what a look at its output says.
    fn with_output(self, shown: Self) -> Self {
        if matches!(shown, Self::NoTests(..)) || (!self.is_known() && shown.is_known()) {
            return shown;
        }
        self.or_line_of(shown)
    }

    /// This, after an earlier look at the same run: `later` can be from
    /// less of its output, or from its exit status alone.
    fn updated(self, later: Self) -> Self {
        let by_status = later == Self::Passed(None);
        if (self.is_known() && !later.is_known())
            || (matches!(self, Self::NoTests(..)) && by_status)
        {
            return self;
        }
        later.or_line_of(self)
    }

    /// This, from the end of the output, with what its start says: a pass
    /// has to show at the end, a failure can show there too.
    fn with_start(self, start: Self) -> Self {
        match (&self, &start) {
            (Self::Failed(Some(_)), _) => self,
            (_, Self::Failed(Some(_))) => start,
            _ => self,
        }
    }
}

impl RunOutcome {
    pub(crate) fn of(runs: Vec<EachRun>) -> Option<Self> {
        let of = |kind: CheckKind| {
            let own = runs.iter().filter(move |run| run.kind == kind);
            own.map(|run| &run.went)
        };
        let kind = if of(CheckKind::Test).next().is_some() {
            CheckKind::Test
        } else {
            CheckKind::Check
        };
        // The tests did not run because the build before them failed: the
        // result is the build's.
        let kind = if of(kind).all(|went| matches!(went, Went::NotRun { .. }))
            && of(CheckKind::Check).any(|went| matches!(went, Went::Failed(_)))
        {
            CheckKind::Check
        } else {
            kind
        };
        let mut strongest = of(kind).next()?;
        for went in of(kind) {
            if went.rank() > strongest.rank() {
                strongest = went;
            }
        }
        let (result, unknown_because, line, none_ran) = match strongest.clone() {
            Went::Failed(line) => (RunResult::Failed, None, line, false),
            Went::Passed(line) => (RunResult::Passed, None, line, false),
            Went::Unknown(because, line) => (RunResult::Unknown, Some(because), line, false),
            Went::NoTests(because, line) => (RunResult::Unknown, Some(because), line, true),
            Went::NotRun { .. } => (RunResult::Unknown, Some(NOT_STARTED), None, true),
        };
        Some(Self {
            kind,
            result,
            unknown_because,
            line,
            none_ran,
            runs,
        })
    }

    /// This and `other`, which are about the same command, run by run.
    fn joined(self, other: Self, join: fn(Went, Went) -> Went) -> Self {
        let runs = self.runs.iter().zip(&other.runs);
        let runs = runs.map(|(run, other)| EachRun {
            at: run.at,
            kind: match other.kind {
                CheckKind::Test => other.kind,
                CheckKind::Check => run.kind,
            },
            went: join(run.went.clone(), other.went.clone()),
            summaries: run.summaries.joined(&other.summaries),
        });
        Self::of(runs.collect()).unwrap_or(self)
    }

    /// This, of a command that hides a failure, as its harness says.
    pub(crate) fn doubted(mut self) -> Self {
        for run in &mut self.runs {
            if let Went::Passed(line) = &mut run.went {
                run.went = Went::Unknown(HIDDEN, line.take());
            }
        }
        let runs = std::mem::take(&mut self.runs);
        Self::of(runs).unwrap_or(self)
    }

    /// This, from how the runs ended, with what a look at their output says.
    pub(crate) fn with_output(self, shown: Self) -> Self {
        self.joined(shown, Went::with_output)
    }

    /// This, after an earlier look at the same runs.
    pub(crate) fn updated(self, later: Self) -> Self {
        self.joined(later, Went::updated)
    }
}

const PIPED: &str = "piped";
const OR_AFTER: &str = "followed by ||";
const BACKGROUND: &str = "in the background";
const MORE_AFTER: &str = "followed by another command";
const BRANCH: &str = "in a branch or loop";
const CAPTURED: &str = "its output was captured";
const ALWAYS_OK: &str = "ends with 0 whatever it finds";
const BY_ANOTHER: &str = "the exit status is that of another tool";
const HIDDEN: &str = "Claude Code says that it hides a failure";
const PART_FAILED: &str = "a part of it failed";
const NONE_RAN: &str = "no test ran";
const NOT_STARTED: &str = "did not start";
const STOPPED: &str = "stopped before its end";
const REFUSED: &str = "did not run";

/// Whether the record leaves open how a run ended whose result is unknown
/// for this reason. With each other one it says something of that: the run
/// was stopped, or a loop ran the tests more than once.
pub(super) fn is_end_open(because: &str) -> bool {
    [PIPED, OR_AFTER, MORE_AFTER, BACKGROUND].contains(&because)
}

/// Why the exit status of a test or check command does not tell whether
/// the tests passed, if it does not: the run is piped into another
/// command, followed by `||`, `;` or `&`, or put in the background.
pub fn status_unknown_because(command: &str) -> Option<&'static str> {
    outcome(command, Ended::Ok, None)?.unknown_because
}

/// The result of a command that is a test run or a check; `None` for any
/// other command.
pub(crate) fn outcome(command: &str, ended: Ended, printed: Option<Printed>) -> Option<RunOutcome> {
    let run = outcome_of(command, ended, printed)?;
    let start = printed.and_then(|printed| printed.start);
    let Some(start) = start.filter(|start| !start.is_empty()) else {
        return Some(run);
    };
    let start = Printed {
        text: start,
        start: None,
        end_cut: true,
    };
    let start = outcome_of(command, ended, Some(start))?;
    Some(run.joined(start, Went::with_start))
}

/// [`outcome`], with `text` as all that is known of the output.
fn outcome_of(command: &str, ended: Ended, printed: Option<Printed>) -> Option<RunOutcome> {
    if !may_be_run(command) {
        return None;
    }
    let segments = commands_in(command);
    let runs: Vec<(usize, Found)> = segments
        .iter()
        .enumerate()
        .filter_map(|(at, segment)| Some((at, run_at(segment)?)))
        .collect();
    // Which of several scripts ran the tests, the output does not say.
    let scripts = runs.iter().filter(|(_, run)| run.runner.is_script());
    let has_one_script = scripts.count() == 1;
    let each = |summaries: &[Summaries], went: &dyn Fn(usize) -> Went| {
        let runs = runs.iter().enumerate().map(|(index, (at, run))| {
            let summaries = summaries.get(index).cloned().unwrap_or_default();
            EachRun {
                at: *at,
                // `./check.sh` can run the tests too.
                kind: match has_one_script && summaries.have_tests() {
                    true => CheckKind::Test,
                    false => run.kind,
                },
                went: went(index),
                summaries,
            }
        });
        RunOutcome::of(runs.collect())
    };
    if ended == Ended::Refused {
        return each(&[], &|_| Went::NoTests(REFUSED, None));
    }
    let tree = steps(&segments, 0);
    let mut places = vec![None; segments.len()];
    place(&tree, &Place::default(), &mut places);

    let record = Record::new(&segments, &places, printed);
    let (said, summaries): (Vec<_>, Vec<_>) = record.said(&runs).into_iter().unzip();
    // `trap 'exit 0' EXIT` gives the shell another exit status.
    let is_trap = |segment: &Segment| {
        segment.words.first().is_some_and(|word| word == "trap")
            && segment.words.iter().any(|word| word.contains("exit"))
    };
    let status = if segments.iter().any(is_trap) {
        Ended::Background
    } else {
        ended
    };
    let plain = Flow::new(&segments, &places, &runs, &record, status).solve(&tree, |_| None);
    // What the output says of one run can settle the others.
    let known = |at: usize| {
        let index = runs.iter().position(|(run, _)| *run == at)?;
        match (plain[index].result(), &said[index]) {
            (None, Some(Said::Passed(_))) => Some(true),
            (None, Some(Said::Failed { .. })) => Some(false),
            _ => None,
        }
    };
    let settled = Flow::new(&segments, &places, &runs, &record, status).solve(&tree, known);

    each(&summaries, &|index| {
        let (at, run) = &runs[index];
        let place = places[*at].as_ref();
        let said = said[index].as_ref();
        // How the tool that started it ended, and that the output shows a
        // pass and no failure, say it together.
        let shows_pass = matches!(said, Some(Said::Passed(_) | Said::Unclear(_)));
        let is_proof = run.by_status && (!run.by_another || shows_pass);
        let by_status = |ways: Ways| ways.result().filter(|ok| is_proof || !ok);
        if settled[index].is_not_run() {
            return Went::NotRun {
                failed: ended != Ended::Ok,
            };
        }
        let ended_well = plain[index].result();
        match (by_status(plain[index]).or(by_status(settled[index])), said) {
            // Code or a script that runs tests that have to fail, on what was
            // there before, and then others.
            (
                _,
                Some(Said::Failed {
                    then_passed: true, ..
                }),
            ) if (!run.by_status && ended_well != Some(false))
                || (run.runner.can_ignore_tests() && ended_well == Some(true)) =>
            {
                Went::Unknown(PART_FAILED, None)
            }
            // A script can fail at something else after it.
            (Some(false), Some(Said::NoneRan { at_end: false, .. }))
                if run.runner.can_ignore_tests() =>
            {
                Went::Failed(None)
            }
            (_, Some(Said::NoneRan { line, .. })) => Went::NoTests(NONE_RAN, Some(line.clone())),
            // `|| true` in a script, `-` in a Makefile: the tests failed
            // all the same.
            (
                Some(true),
                Some(Said::Failed {
                    line,
                    by: By::Tests,
                    ..
                }),
            ) if run.kind == CheckKind::Test && run.runner.can_ignore_tests() => {
                Went::Failed(Some(line.clone()))
            }
            (
                Some(true),
                Some(
                    Said::PartFailed(_)
                    | Said::Failed {
                        by: By::Wrapper, ..
                    },
                ),
            ) if run.runner.can_ignore_tests() => Went::Unknown(PART_FAILED, None),
            (Some(false), Some(Said::PartFailed(line))) => Went::Failed(Some(line.clone())),
            (None, Some(Said::PartFailed(_))) => Went::Unknown(PART_FAILED, None),
            (Some(true), said) => Went::Passed(match said {
                Some(Said::Passed(line)) => line.clone(),
                Some(Said::Unclear(line)) if run.by_another => Some(line.clone()),
                _ => None,
            }),
            (Some(false) | None, Some(Said::NotStarted(line))) => {
                Went::NoTests(NOT_STARTED, Some(line.clone()))
            }
            (Some(false), said) => match (ended, said) {
                (_, Some(Said::Failed { line, .. })) => Went::Failed(Some(line.clone())),
                (Ended::Failed(Some(126 | 127)), _) => Went::NoTests(NOT_STARTED, None),
                // Killed, or out of time.
                (Ended::Failed(Some(124 | 130 | 137 | 141 | 143)), _) => {
                    Went::Unknown(STOPPED, None)
                }
                _ => Went::Failed(None),
            },
            (None, Some(Said::Passed(line))) => Went::Passed(line.clone()),
            (None, Some(Said::Failed { line, .. })) => Went::Failed(Some(line.clone())),
            (None, said) => {
                let because = match place {
                    _ if ended == Ended::Background => BACKGROUND,
                    _ if ended == Ended::Stopped => STOPPED,
                    None => CAPTURED,
                    Some(place) if place.background => BACKGROUND,
                    Some(place) if place.branch => BRANCH,
                    Some(place) if !place.readers.is_empty() && !segments[*at].pipefail => PIPED,
                    Some(place) if place.or_after => OR_AFTER,
                    Some(_) if !run.by_status => ALWAYS_OK,
                    Some(_) if run.by_another => BY_ANOTHER,
                    Some(_) => MORE_AFTER,
                };
                Went::Unknown(
                    because,
                    match said {
                        Some(Said::Unclear(line)) => Some(line.clone()),
                        _ => None,
                    },
                )
            }
        }
    })
}

// ── Where a command stands ──────────────────────────────────────────

/// Where a command stands in the text, with the groups around it.
#[derive(Debug, Clone, Default)]
struct Place<'a> {
    /// What reads its output, in order.
    readers: Vec<&'a Part>,
    /// How many of them, the last ones, read all of a loop it is in.
    outside: usize,
    /// It reads what another command prints.
    reads_pipe: bool,
    background: bool,
    /// In a branch, a loop or a function.
    branch: bool,
    /// `||` comes after it.
    or_after: bool,
}

fn place<'a>(steps: &'a [Step], outer: &Place<'a>, out: &mut [Option<Place<'a>>]) {
    let last = steps.len().saturating_sub(1);
    for (at, step) in steps.iter().enumerate() {
        let pipe = steps[at..].iter().take_while(|s| s.op == "|").count();
        let pipe_end = (at + pipe).min(last);
        let mut here = outer.clone();
        here.readers.splice(
            0..0,
            steps[at + 1..=pipe_end.max(at)].iter().map(|s| &s.part),
        );
        here.reads_pipe |= at > 0 && steps[at - 1].op == "|";
        for later in &steps[pipe_end..] {
            match later.op {
                "||" => here.or_after = true,
                "&&" | "|" => {}
                op => {
                    here.background |= op == "&";
                    break;
                }
            }
        }
        match &step.part {
            Part::Command(index) => out[*index] = Some(here),
            Part::Group(kind, inner) => {
                if *kind == Group::Branch {
                    here.branch = true;
                    here.outside = here.readers.len();
                }
                place(inner, &here, out);
            }
        }
    }
}

/// Where one of a command's two outputs goes.
#[derive(Debug, Clone, PartialEq)]
enum Stream {
    /// Into the pipe after it, or the record.
    Out,
    /// Past the pipe, into the record.
    Err,
    File(String),
    Nowhere,
}

/// Where standard output and standard error go.
fn streams(segment: &Segment) -> (Stream, Stream) {
    let (mut out, mut err) = (Stream::Out, Stream::Err);
    for redirect in &segment.redirects {
        let to = match (redirect.kind, redirect.target.as_str()) {
            (RedirectKind::Read | RedirectKind::Text, _) => continue,
            (RedirectKind::Dup, "1") | (_, "/dev/stdout") => out.clone(),
            (RedirectKind::Dup, "2") | (_, "/dev/stderr") => err.clone(),
            (RedirectKind::Dup, "-") | (_, "/dev/null") => Stream::Nowhere,
            (RedirectKind::Dup, _) => continue,
            (_, file) => Stream::File(file.to_string()),
        };
        match redirect.fd {
            1 => out = to,
            2 => err = to,
            BOTH => (out, err) = (to.clone(), to),
            _ => {}
        }
    }
    (out, err)
}

/// What a program leaves of the text it reads.
enum Filter {
    Whole,
    /// `tail`, with the number of lines
    End(Option<usize>),
    /// `head`, with the number of lines
    Start(Option<usize>),
    /// `grep`, with the number of lines after which it stops.
    Lines(LineFilter, Option<usize>),
    /// Anything else.
    Changed,
}

/// What `words` leaves of the text it reads.
fn filter(words: &[String]) -> Filter {
    let Some(program) = program_at(words) else {
        return Filter::Changed;
    };
    let name = program_name(&words[program.at]);
    let args = &words[program.at + 1..];
    match name.as_str() {
        "cat" | "tee" | "less" | "more" | "col" | "fold" | "iconv" => Filter::Whole,
        "tail" => Filter::End(line_count(args)),
        "head" => Filter::Start(line_count(args)),
        // Colors and carriage returns are dropped before the lines are
        // read, so a line that something else was done to does not match.
        "tr" => Filter::Whole,
        "sed"
            if args
                .iter()
                .all(|arg| matches!(arg.as_str(), "-E" | "-r" | "-e") || keeps_failures(arg)) =>
        {
            Filter::Whole
        }
        "cut"
            if args.iter().any(|arg| {
                ["-c1-", "-c-", "1-"]
                    .iter()
                    .any(|start| arg.starts_with(start))
            }) =>
        {
            Filter::Whole
        }
        "grep" | "egrep" | "fgrep" | "zgrep" | "rg" => grep(&name, args).unwrap_or(Filter::Changed),
        _ => Filter::Changed,
    }
}

/// Whether `sed` with this script leaves the words that tell of a failure
/// (`s/\x1b\[[0-9;]*m//g`).
fn keeps_failures(script: &str) -> bool {
    let pattern = script
        .strip_prefix("s/")
        .and_then(|rest| rest.split('/').next());
    pattern.is_some_and(|pattern| {
        let pattern = pattern.replace(r"\(", "(").replace(r"\)", ")");
        Regex::new(&pattern).is_ok_and(|pattern| {
            pattern.as_str().starts_with('^')
                || ![
                    "test result: FAILED.",
                    "1 failed, 4 passed",
                    "FAIL",
                    "error",
                ]
                .iter()
                .any(|line| pattern.is_match(line))
        })
    })
}

/// The number of lines of `tail -20`, `-n 20` or `--lines=20`; 10 without.
/// `None` for another form, such as `-n +5` or `-c 200`.
fn line_count(args: &[String]) -> Option<usize> {
    let mut args = args.iter().map(String::as_str).filter(|arg| *arg != "-q");
    let count = match args.next() {
        None => return Some(10),
        Some("-n" | "--lines") => args.next()?,
        Some(arg) => arg
            .strip_prefix("-n")
            .or_else(|| arg.strip_prefix("--lines="))
            .or_else(|| arg.strip_prefix('-'))?,
    };
    count.parse().ok().filter(|_| !count.starts_with('+'))
}

/// The lines `grep` lets through, if that can be told.
fn grep(name: &str, args: &[String]) -> Option<Filter> {
    // Basic, extended or fixed patterns.
    let mut syntax = match name {
        "egrep" | "rg" => 'E',
        "fgrep" => 'F',
        _ => 'G',
    };
    let (mut any_case, mut words, mut whole, mut invert) = (false, false, false, false);
    let mut patterns: Vec<&str> = Vec::new();
    let mut free: Vec<&str> = Vec::new();
    // `-m 1`; 0 when it is not a number.
    let mut most: Option<usize> = None;
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if let Some(long) = arg.strip_prefix("--") {
            let (option, value) = match long.split_once('=') {
                Some((option, value)) => (option, Some(value)),
                None => (long, None),
            };
            match option {
                "color" | "colour" | "line-buffered" | "text" | "no-filename" | "no-messages"
                | "context" | "after-context" | "before-context" => {}
                "max-count" => {
                    let value = value.or_else(|| args.next())?;
                    most = Some(value.parse().unwrap_or(0));
                }
                "ignore-case" => any_case = true,
                "invert-match" => invert = true,
                "extended-regexp" | "perl-regexp" => syntax = 'E',
                "fixed-strings" => syntax = 'F',
                "regexp" => patterns.push(long.split_once('=')?.1),
                "" => free.extend(args.by_ref()),
                _ => return None,
            }
            continue;
        }
        let Some(flags) = arg.strip_prefix('-').filter(|flags| !flags.is_empty()) else {
            free.push(arg);
            continue;
        };
        for (at, flag) in flags.char_indices() {
            match flag {
                'E' | 'P' => syntax = 'E',
                'F' => syntax = 'F',
                'G' => syntax = 'G',
                'i' | 'y' => any_case = true,
                'S' if name == "rg" => any_case = true,
                'w' => words = true,
                'x' => whole = true,
                'v' => invert = true,
                'a' | 'h' | 's' | 'I' | 'U' => {}
                '0'..='9' => {}
                'A' | 'B' | 'C' | 'm' | 'e' => {
                    let rest = &arg[1 + at + 1..];
                    let value = if rest.is_empty() { args.next()? } else { rest };
                    match flag {
                        'e' => patterns.push(value),
                        'm' => most = Some(value.parse().unwrap_or(0)),
                        _ => {}
                    }
                    break;
                }
                // Counts, names, parts of lines, or line numbers.
                _ => return None,
            }
        }
    }
    if patterns.is_empty() {
        patterns.push(free.first()?);
    }
    static EXPANDED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\$[A-Za-z_{(]|`").expect("a valid pattern"));
    let mut any_of = Vec::new();
    for pattern in patterns.iter().flat_map(|pattern| pattern.split('\n')) {
        if EXPANDED.is_match(pattern) {
            return None;
        }
        let mut regex = match syntax {
            'F' => regex::escape(pattern),
            'G' => extended(pattern),
            _ => pattern.to_string(),
        };
        if words {
            regex = format!(r"\b(?:{regex})\b");
        }
        if whole {
            regex = format!("^(?:{regex})$");
        }
        if any_case {
            regex = format!("(?i){regex}");
        }
        any_of.push(Regex::new(&regex).ok()?);
    }
    Some(Filter::Lines(LineFilter { any_of, invert }, most))
}

/// A basic regular expression as an extended one: `a\|b` is `a|b`, and
/// `a|b` is `a\|b`.
fn extended(pattern: &str) -> String {
    let mut out = String::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(next @ ('|' | '(' | ')' | '+' | '?' | '{' | '}')) => out.push(next),
                Some('<' | '>') => out.push_str(r"\b"),
                Some(next) => out.extend(['\\', next]),
                None => out.push_str(r"\\"),
            },
            '|' | '(' | ')' | '+' | '?' | '{' | '}' => out.extend(['\\', c]),
            _ => out.push(c),
        }
    }
    out
}

// ── What the command printed ────────────────────────────────────────

/// What a command printed, and which of its commands printed what.
struct Record<'a> {
    segments: &'a [Segment],
    places: &'a [Option<Place<'a>>],
    lines: Vec<String>,
    /// The record leaves out some before the lines, or after them.
    start_cut: bool,
    end_cut: bool,
    echoes: Vec<Echo>,
}

/// `echo "…"` in the command.
struct Echo {
    /// Index of the command.
    at: usize,
    pattern: Regex,
    /// What the numbers in the pattern are.
    codes: Vec<Source>,
    /// The line it printed, and the numbers in it.
    found: Option<(usize, Vec<Vec<i64>>)>,
    /// How many of the lines look like it.
    times: usize,
}

/// Where an exit status that the command prints or passes on comes from.
#[derive(Debug, Clone, PartialEq)]
enum Source {
    /// `$?`
    Last,
    /// `${PIPESTATUS[0]}`, zsh's `$pipestatus[1]`
    Part(usize),
    /// `${PIPESTATUS[@]}`
    Parts,
    /// `$rc`, after `rc=$?`
    Saved(String),
}

/// The exit statuses in `text`, and `text` as a pattern for the line that
/// `echo` prints. `saved` are the names that hold one.
fn statuses(text: &str, saved: &[String]) -> (String, Vec<Source>) {
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\$(\{)?(?:(PIPESTATUS|pipestatus)(?:\[([0-9@*]+)\])?|(\?)|([A-Za-z_][A-Za-z_0-9]*))[^}]*?(\})?",
        )
        .expect("a valid pattern")
    });
    let mut pattern = String::new();
    let mut sources = Vec::new();
    let mut from = 0;
    for groups in NAME.captures_iter(text) {
        let whole = groups.get(0).expect("the match");
        if whole.start() < from {
            continue;
        }
        pattern.push_str(&regex::escape(&text[from..whole.start()]));
        from = whole.end();
        let source = if let Some(array) = groups.get(2) {
            let is_zsh = array.as_str() == "pipestatus";
            match groups.get(3).map(|at| at.as_str()) {
                Some("@" | "*") => Some(Source::Parts),
                None if is_zsh => Some(Source::Parts),
                None => Some(Source::Part(0)),
                Some(at) => at
                    .parse::<usize>()
                    .ok()
                    .and_then(|at| at.checked_sub(usize::from(is_zsh)))
                    .map(Source::Part),
            }
        } else if groups.get(4).is_some() {
            Some(Source::Last)
        } else {
            groups
                .get(5)
                .filter(|name| saved.iter().any(|saved| saved == name.as_str()))
                .map(|name| Source::Saved(name.as_str().to_string()))
        };
        match source {
            Some(Source::Parts) => pattern.push_str("([0-9]+(?: [0-9]+)*)"),
            Some(_) => pattern.push_str("([0-9]+)"),
            None => pattern.push_str(".*"),
        }
        sources.extend(source);
    }
    pattern.push_str(&regex::escape(&text[from..]));
    (pattern, sources)
}

/// The text that `echo` or `printf` prints: its first line that says
/// something, one with an exit status if there is one.
fn echoed(words: &[String]) -> Option<String> {
    let at = program_at(words)?.at;
    let args = &words[at + 1..];
    let text = match program_name(&words[at]).as_str() {
        "echo" => {
            let options = args
                .iter()
                .take_while(|arg| matches!(arg.as_str(), "-n" | "-e" | "-E" | "-ne" | "-en"));
            args[options.count()..].join(" ")
        }
        "printf" => {
            let (format, values) = args.split_first()?;
            let mut values = values.iter();
            let mut text = String::new();
            let mut parts = format.split('%');
            text.push_str(parts.next()?);
            for part in parts {
                let rest = part.strip_prefix(['s', 'd', 'i'])?;
                text.push_str(values.next()?);
                text.push_str(rest);
            }
            text
        }
        _ => return None,
    };
    let text = text.replace("\\n", "\n");
    let lines = || text.lines().map(str::trim).filter(|line| !line.is_empty());
    let line = lines().find(|line| line.contains('$')).or(lines().next())?;
    // `$( … )` prints what is not in the text.
    (!line.contains("$(") && !line.contains('`')).then(|| line.to_string())
}

/// `rc=$?`: the name and the exit status.
fn saves(words: &[String]) -> Option<(String, Source)> {
    let [word] = words else {
        return None;
    };
    let (name, value) = word.split_once('=').filter(|_| is_assignment(word))?;
    let (pattern, mut sources) = statuses(value, &[]);
    (sources.len() == 1 && pattern == "([0-9]+)").then(|| (name.to_string(), sources.remove(0)))
}

impl<'a> Record<'a> {
    fn new(
        segments: &'a [Segment],
        places: &'a [Option<Place<'a>>],
        printed: Option<Printed>,
    ) -> Self {
        let lines = printed.map_or(Vec::new(), |printed| clean_lines(printed.text));
        let mut record = Self {
            segments,
            places,
            lines,
            start_cut: printed.is_some_and(|printed| printed.start.is_some()),
            end_cut: printed.is_some_and(|printed| printed.end_cut),
            echoes: Vec::new(),
        };
        if printed.is_none() {
            return record;
        }
        let saved: Vec<String> = segments
            .iter()
            .filter_map(|segment| Some(saves(&segment.words)?.0))
            .collect();
        for (at, segment) in segments.iter().enumerate() {
            let Some(place) = &places[at] else { continue };
            if place.branch || record.view(place, segment).is_none_or(|view| view.opaque) {
                continue;
            }
            let Some(text) = echoed(&segment.words) else {
                continue;
            };
            let (pattern, codes) = statuses(&text, &saved);
            if let Ok(pattern) = Regex::new(&format!("^{pattern}$")) {
                record.echoes.push(Echo {
                    at,
                    pattern,
                    codes,
                    found: None,
                    times: 0,
                });
            }
        }
        // From the end: what a tool prints can look like a separator, and
        // the last one is the command's.
        let mut end = record.lines.len();
        for echo in record.echoes.iter_mut().rev() {
            let lines = &record.lines;
            echo.times = lines
                .iter()
                .filter(|line| echo.pattern.is_match(line.trim()))
                .count();
            let line = (0..end)
                .rev()
                .find(|line| echo.pattern.is_match(lines[*line].trim()));
            if let Some(line) = line {
                let numbers = echo.pattern.captures(lines[line].trim()).map(|groups| {
                    groups
                        .iter()
                        .skip(1)
                        .flatten()
                        .map(|group| {
                            group
                                .as_str()
                                .split(' ')
                                .filter_map(|n| n.parse().ok())
                                .collect()
                        })
                        .collect()
                });
                echo.found = Some((line, numbers.unwrap_or_default()));
                end = line;
            }
        }
        record
    }

    /// What is left of a command's output in the record; `None` when it
    /// does not get there.
    fn view(&self, place: &Place, segment: &Segment) -> Option<View> {
        let mut view = View {
            start_cut: self.start_cut,
            end_cut: self.end_cut,
            ..View::default()
        };
        let (out, err) = streams(segment);
        view.no_errors = matches!(err, Stream::File(_) | Stream::Nowhere);
        if out != Stream::Out && err != Stream::Out {
            // Past the pipe, or not at all.
            view.only_errors = out != Stream::Err;
            return (out == Stream::Err || err == Stream::Err).then_some(view);
        }
        for reader in &place.readers {
            let Part::Command(index) = reader else {
                view.opaque = true;
                continue;
            };
            let reader = &self.segments[*index];
            view.pass(filter(&reader.words));
            if !matches!(streams(reader).0, Stream::Out | Stream::Err) {
                return None;
            }
        }
        Some(view)
    }

    /// Where the record shows the output of the command at `at`: the
    /// command that prints it there (itself, or `tail out.log`), and what
    /// is left of it.
    fn shown(&self, at: usize) -> Option<(usize, View)> {
        let segment = &self.segments[at];
        let place = self.places[at].as_ref()?;
        let mut best = self.view(place, segment).map(|view| (at, view));
        if best.as_ref().is_some_and(|(_, view)| view.loss() == 0) {
            return best;
        }
        // In a file, which a later command prints.
        let mut files: Vec<String> = Vec::new();
        let (out, err) = streams(segment);
        let no_errors = match &err {
            Stream::Nowhere => true,
            Stream::File(_) => err != out,
            Stream::Out | Stream::Err => false,
        };
        for stream in [out, err] {
            files.extend(match stream {
                Stream::File(file) => Some(file),
                _ => None,
            });
        }
        for reader in &place.readers {
            if let Part::Command(index) = reader {
                let words = &self.segments[*index].words;
                if words.first().is_some_and(|word| word == "tee") {
                    files.extend(words[1..].iter().filter(|w| !w.starts_with('-')).cloned());
                }
            }
        }
        for (later, segment) in self.segments.iter().enumerate().skip(at + 1) {
            let Some(place) = self.places[later]
                .as_ref()
                .filter(|place| !place.reads_pipe)
            else {
                continue;
            };
            let Some(file) = files.iter().find(|file| segment.words[1..].contains(file)) else {
                continue;
            };
            let words: Vec<String> = segment
                .words
                .iter()
                .filter(|word| *word != file)
                .cloned()
                .collect();
            let Some(mut view) = self.view(place, segment) else {
                continue;
            };
            view.no_errors = no_errors;
            view.pass(filter(&words));
            let is_better = best
                .as_ref()
                .is_none_or(|(_, best)| view.loss() < best.loss());
            if is_better {
                best = Some((later, view));
            }
        }
        best
    }

    /// Where the commands before the one at `at` go: `cd web`.
    fn folders(&self, at: usize) -> Vec<String> {
        let mut folders = Vec::new();
        for segment in &self.segments[..at] {
            if let [program, folder, ..] = segment.words.as_slice() {
                if matches!(program.as_str(), "cd" | "pushd") {
                    folders.push(folder.clone());
                }
            }
        }
        folders
    }

    /// The lines that the command at `at` can have printed: those between
    /// what `echo` printed before and after it.
    fn lines_of(&self, at: usize) -> (usize, usize) {
        let found = |echo: &Echo| echo.found.as_ref().map(|(line, _)| *line);
        let start = self
            .echoes
            .iter()
            .filter(|echo| echo.at < at)
            .filter_map(found)
            .max()
            .map_or(0, |line| line + 1);
        let end = self
            .echoes
            .iter()
            .filter(|echo| echo.at > at)
            .filter_map(found)
            .min()
            .unwrap_or(self.lines.len());
        (start, end.max(start))
    }

    /// Whether other commands, which are none of `runs`, can have printed
    /// lines about tests before those of the one at `at`, and after them.
    fn others(&self, at: usize, runs: &[(usize, Found)]) -> (bool, bool) {
        let lines = self.lines_of(at);
        let is_run = |other: usize| runs.iter().any(|(run, _)| *run == other);
        let is_one = |other: usize| {
            let segment = &self.segments[other];
            let place = self.places[other].as_ref();
            let place = place.filter(|place| !place.reads_pipe);
            !is_run(other)
                && can_speak_of_tests(segment)
                && place.is_some_and(|place| self.view(place, segment).is_some())
                && self.lines_of(other) == lines
        };
        let after = at + 1..self.segments.len();
        ((0..at).any(is_one), after.into_iter().any(is_one))
    }

    /// Whether what cut the start of the output of the run at `at` cut that
    /// of another run, or another round of its loop, with it.
    fn is_joint(&self, at: usize, shown_at: usize, runs: &[(usize, Found)]) -> bool {
        let is_tail = |reader: &&&Part| {
            matches!(reader, Part::Command(index)
                if matches!(filter(&self.segments[*index].words), Filter::End(_)))
        };
        let tails = |at: usize| {
            let place = self.places[at].as_ref();
            place.into_iter().flat_map(|place| &place.readers)
        };
        let is_loop = self.segments[at].times != Some(1);
        let outside = self.places[at].as_ref().map_or(0, |place| place.outside);
        let is_others = |other: usize| {
            self.shown(other)
                .is_some_and(|(shown, _)| shown == shown_at && shown != other)
                || tails(at)
                    .filter(is_tail)
                    .any(|tail| tails(other).any(|reader| std::ptr::eq(*reader, *tail)))
        };
        (is_loop
            && (self.start_cut
                || shown_at != at
                || tails(at).rev().take(outside).any(|tail| is_tail(&tail))))
            || runs
                .iter()
                .any(|(other, _)| *other != at && (self.start_cut || is_others(*other)))
    }

    /// What the output says about each run: see [`read_with_summaries`].
    fn said(&self, runs: &[(usize, Found)]) -> Vec<(Option<Said>, Summaries)> {
        let mut out = vec![(None, Summaries::default()); runs.len()];
        // Runs whose output is in the same lines are read together.
        let mut parts: Vec<((usize, usize), Vec<(usize, Run)>)> = Vec::new();
        for (index, (at, found)) in runs.iter().enumerate() {
            let Some((shown_at, mut view)) = self.shown(*at).filter(|_| !self.lines.is_empty())
            else {
                continue;
            };
            let lines = self.lines_of(shown_at);
            // Claude Code leaves out the empty lines at both ends of what a
            // command printed, so as many as four can be missing here.
            let own = &self.lines[lines.0..lines.1];
            let is_end = lines.0 == 0 || lines.1 == self.lines.len();
            let shows_empty = view.filters.iter().all(|filter| filter.lets(""));
            let count = match is_end && shows_empty {
                true if own.iter().all(String::is_empty) => 4,
                true => own.len() + 4,
                false => own.len(),
            };
            view.end_cut |= view
                .head
                .is_some_and(|most| count >= most || self.start_cut);
            view.start_cut |= view.tail.is_some_and(|most| count >= most);
            view.joint = view.start_cut && self.is_joint(*at, shown_at, runs);
            let words = &self.segments[*at].words;
            // After a test binary that fails it runs the next one, and says
            // so at the end, on standard error.
            let is_error_shown = !view.no_errors
                && view
                    .filters
                    .iter()
                    .all(|f| f.lets("error: 1 target failed:"));
            let goes_on = found.goes_on
                || (found.runner == Runner::CargoTest
                    && words.iter().any(|word| word == "--no-fail-fast")
                    && !is_error_shown);
            let run = Run {
                kind: found.kind,
                runner: found.runner,
                view,
                // How often it ran: a loop over words that are written out.
                times: self.segments[*at]
                    .times
                    .filter(|_| !found.repeated)
                    .unwrap_or(u32::MAX),
                coverage: words.iter().any(|word| {
                    word.contains("coverage")
                        || word.contains("--cov")
                        || word == "c8"
                        || word == "nyc"
                }),
                goes_on,
                strict: found.strict,
                words: words.clone(),
                folders: self.folders(*at),
                others: self.others(shown_at, runs),
            };
            match parts.iter_mut().find(|(part, _)| *part == lines) {
                Some((_, runs)) => runs.push((index, run)),
                None => parts.push((lines, vec![(index, run)])),
            }
        }
        for ((start, end), runs) in parts {
            let (indexes, runs): (Vec<usize>, Vec<Run>) = runs.into_iter().unzip();
            for (index, said) in indexes
                .into_iter()
                .zip(read_with_summaries(&self.lines[start..end], &runs))
            {
                out[index] = said;
            }
        }
        out
    }
}

impl View {
    /// Sends the text through one more program.
    fn pass(&mut self, filter: Filter) {
        match filter {
            Filter::Whole => return,
            Filter::Changed => self.opaque = true,
            _ => {}
        }
        // The lines that an earlier `head` or `tail` counted are no longer
        // all there.
        self.end_cut |= self.head.take().is_some();
        self.start_cut |= self.tail.take().is_some();
        match filter {
            Filter::End(Some(lines)) => self.tail = Some(lines),
            Filter::End(None) => self.start_cut = true,
            Filter::Start(Some(lines)) => self.head = Some(lines),
            Filter::Start(None) => self.end_cut = true,
            Filter::Lines(filter, most) => {
                self.filters.push(filter);
                self.head = most;
            }
            Filter::Whole | Filter::Changed => {}
        }
    }

    /// To compare two views of the same text.
    fn loss(&self) -> usize {
        usize::from(self.opaque) * 100
            + self.filters.len() * 10
            + usize::from(self.end_cut || self.head.is_some()) * 2
            + usize::from(self.start_cut || self.tail.is_some())
    }
}

// ── How the command ended ───────────────────────────────────────────

/// An exit status: 0, or another one that may not be known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Code {
    Ok,
    Fail(Option<i64>),
}

impl Code {
    fn new(code: i64) -> Self {
        if code == 0 {
            Self::Ok
        } else {
            Self::Fail(Some(code))
        }
    }

    fn can_be(self, code: i64) -> bool {
        match self {
            Self::Ok => code == 0,
            Self::Fail(None) => code != 0,
            Self::Fail(Some(known)) => code == known,
        }
    }
}

/// The ways in which one run can have gone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Ways {
    passed: bool,
    failed: bool,
    not_run: bool,
}

impl Ways {
    /// Whether the run passed, when every way gives the same. A command
    /// that failed at the run or before it counts as failed.
    fn result(self) -> Option<bool> {
        match (self.passed, self.failed) {
            (true, false) if !self.not_run => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }

    fn is_not_run(self) -> bool {
        self.not_run && !self.passed && !self.failed
    }
}

/// What a command does when it runs.
#[derive(Debug, Clone, PartialEq)]
enum Fate {
    Works,
    Fails,
    /// Either: the bit of [`Flow::choice`] that says which.
    Open(u32),
    Exit(Option<Source>, Code),
    Saves(String, Source),
    /// An `echo` whose line was found: its index in [`Record::echoes`].
    Says(usize),
}

/// The commands of the text, run in every way they can have gone.
struct Flow<'a> {
    segments: &'a [Segment],
    record: &'a Record<'a>,
    runs: &'a [(usize, Found)],
    ended: Ended,
    fates: Vec<Fate>,
    /// Bits in use.
    bits: u32,
    /// Commands that printed something, or would have.
    did_run: Vec<usize>,
    did_not_run: Vec<usize>,
    // One way:
    choice: u32,
    status: Code,
    parts: Vec<Code>,
    saved: Vec<(String, Code)>,
    ran: Vec<Option<bool>>,
    fits: bool,
    /// What ended the shell was a `return`, which ends only the function.
    returned: bool,
}

/// With more commands that can go either way than this, nothing is tried.
const MAX_BITS: u32 = 11;

impl<'a> Flow<'a> {
    fn new(
        segments: &'a [Segment],
        places: &[Option<Place>],
        runs: &'a [(usize, Found)],
        record: &'a Record<'a>,
        ended: Ended,
    ) -> Self {
        let mut did_run = Vec::new();
        let mut did_not_run = Vec::new();
        let fates = segments
            .iter()
            .enumerate()
            .map(|(at, segment)| {
                let reads_pipe = places[at].as_ref().is_some_and(|place| place.reads_pipe);
                fate(segment, reads_pipe)
            })
            .collect();
        for echo in &record.echoes {
            let same = record
                .echoes
                .iter()
                .filter(|other| other.pattern.as_str() == echo.pattern.as_str())
                .count();
            if echo.times == same {
                did_run.push(echo.at);
            } else if echo.times == 0 && !record.start_cut && !record.end_cut {
                // It may be the end of another line.
                let text = echo.pattern.as_str().trim_matches(['^', '$']);
                let glued = Regex::new(text)
                    .is_ok_and(|text| record.lines.iter().any(|line| text.is_match(line)));
                let is_plain = places[echo.at]
                    .as_ref()
                    .is_some_and(|place| place.readers.is_empty());
                if !glued && is_plain {
                    did_not_run.push(echo.at);
                }
            }
        }
        Self {
            segments,
            record,
            runs,
            ended,
            fates,
            bits: 0,
            did_run,
            did_not_run,
            choice: 0,
            status: Code::Ok,
            parts: Vec::new(),
            saved: Vec::new(),
            ran: vec![None; segments.len()],
            fits: true,
            returned: false,
        }
    }

    /// The ways of each run that fit what is recorded. `known` are results
    /// of runs that are known already.
    fn solve(mut self, tree: &[Step], known: impl Fn(usize) -> Option<bool>) -> Vec<Ways> {
        let nothing = vec![Ways::default(); self.runs.len()];
        // What comes before the first run decides nothing about it, unless
        // it can end the text.
        let is_run = |at: usize| self.runs.iter().any(|(run, _)| *run == at);
        let Some(first) = tree.iter().position(|step| step.part.any(&is_run)) else {
            return nothing;
        };
        let start = (0..first)
            .rev()
            .find(|at| !matches!(tree[*at].op, "&&" | "||" | "|"))
            .map_or(0, |at| at + 1);
        let can_end = tree[..start]
            .iter()
            .position(|step| self.can_exit(&step.part));
        let start = can_end.map_or(start, |end| {
            (0..end)
                .rev()
                .find(|at| !matches!(tree[*at].op, "&&" | "||" | "|"))
                .map_or(0, |at| at + 1)
        });
        let tree = &tree[start..];
        for (index, echo) in self.record.echoes.iter().enumerate() {
            if echo.found.is_some() && !echo.codes.is_empty() {
                self.fates[echo.at] = Fate::Says(index);
            }
        }
        for (at, _) in self.runs {
            self.fates[*at] = match known(*at) {
                Some(true) => Fate::Works,
                Some(false) => Fate::Fails,
                None => Fate::Open(0),
            };
        }
        self.number(tree);
        if self.bits > MAX_BITS {
            return nothing;
        }
        let first_command = tree.iter().map(|step| step.part.first()).min().unwrap_or(0);
        let mut ways = nothing;
        for choice in 0..1u32 << self.bits {
            self.choice = choice;
            self.status = Code::Ok;
            self.parts.clear();
            self.saved.clear();
            self.ran.fill(None);
            self.fits = true;
            self.list(tree);
            let ended = match self.ended {
                Ended::Ok => self.status == Code::Ok,
                Ended::Failed(None) => self.status != Code::Ok,
                Ended::Failed(Some(code)) => code != 0 && self.status.can_be(code),
                Ended::Background | Ended::Stopped | Ended::Refused => true,
            };
            let seen = self
                .did_run
                .iter()
                .all(|at| *at < first_command || self.ran[*at].is_some())
                && self.did_not_run.iter().all(|at| self.ran[*at].is_none());
            let known_ran = self
                .runs
                .iter()
                .all(|(at, _)| known(*at).is_none() || self.ran[*at].is_some());
            if !(ended && seen && known_ran && self.fits) {
                continue;
            }
            for (ways, (at, _)) in ways.iter_mut().zip(self.runs) {
                match self.ran[*at] {
                    Some(true) => ways.passed = true,
                    Some(false) => ways.failed = true,
                    None => ways.not_run = true,
                }
            }
        }
        // A run in a branch or in the background says nothing by its
        // status; neither does one in `$( … )`.
        for (ways, (at, _)) in ways.iter_mut().zip(self.runs) {
            let place = self.record.places[*at].as_ref();
            if place.is_none_or(|place| place.branch || place.background) {
                *ways = Ways::default();
            }
        }
        ways
    }

    /// Gives a bit to each command that can go either way.
    fn number(&mut self, steps: &[Step]) {
        for step in steps {
            match &step.part {
                Part::Command(at) => {
                    if let Fate::Open(bit) = &mut self.fates[*at] {
                        *bit = self.bits;
                        self.bits += 1;
                    }
                }
                // One for how it ends, one for whether it ends the shell.
                Part::Group(Group::Branch, _) => {
                    let at = step.part.first();
                    self.fates[at] = Fate::Open(self.bits);
                    self.bits += 1 + u32::from(self.can_exit(&step.part));
                }
                Part::Group(_, inner) => self.number(inner),
            }
        }
    }

    fn can_exit(&self, part: &Part) -> bool {
        part.any(&|at| {
            matches!(self.word(at), Some("exit" | "return"))
                || replaces_shell(&self.segments[at].words)
        })
    }

    /// The first word of the command at `at`.
    fn word(&self, at: usize) -> Option<&str> {
        self.segments[at].words.first().map(String::as_str)
    }

    fn bit(&self, bit: u32) -> bool {
        self.choice >> bit & 1 == 1
    }

    /// Runs a list; whether it ended the shell it runs in.
    fn list(&mut self, steps: &[Step]) -> bool {
        let mut at = 0;
        let mut before = ";";
        while at < steps.len() {
            let mut end = at;
            while steps[end].op == "|" && end + 1 < steps.len() {
                end += 1;
            }
            let pipeline = &steps[at..=end];
            let after = steps[end].op;
            let runs = match before {
                "&&" => self.status == Code::Ok,
                "||" => self.status != Code::Ok,
                _ => true,
            };
            let first = &self.segments[pipeline[0].part.first()];
            if runs {
                let in_background = steps[end..]
                    .iter()
                    .find(|step| !matches!(step.op, "&&" | "||" | "|"))
                    .is_some_and(|step| step.op == "&");
                let mut exited = false;
                if let [step] = pipeline {
                    exited = self.part(&step.part);
                    self.parts = vec![self.status];
                } else {
                    let mut parts = Vec::new();
                    for step in pipeline {
                        // Each runs in a shell of its own.
                        let saved = self.saved.clone();
                        self.part(&step.part);
                        self.saved = saved;
                        parts.push(self.status);
                    }
                    if first.pipefail {
                        let failed = parts.iter().rev().find(|code| **code != Code::Ok);
                        self.status = failed.copied().unwrap_or(Code::Ok);
                    }
                    self.parts = parts;
                }
                if in_background {
                    self.status = Code::Ok;
                } else if exited {
                    return true;
                } else if first.negated && matches!(pipeline[0].part, Part::Command(_)) {
                    self.status = match self.status {
                        Code::Ok => Code::Fail(Some(1)),
                        Code::Fail(_) => Code::Ok,
                    };
                } else if first.errexit && self.status != Code::Ok && !matches!(after, "&&" | "||")
                {
                    return true;
                }
            }
            before = after;
            at = end + 1;
        }
        false
    }

    /// Runs one command or group; whether it ended the shell.
    fn part(&mut self, part: &Part) -> bool {
        let at = match part {
            Part::Command(at) => *at,
            Part::Group(Group::Branch, _) => {
                let Fate::Open(bit) = self.fates[part.first()] else {
                    return false;
                };
                self.status = if self.bit(bit) {
                    Code::Ok
                } else {
                    Code::Fail(None)
                };
                self.returned = !part.any(&|at| self.word(at) == Some("exit"));
                return self.can_exit(part) && self.bit(bit + 1);
            }
            Part::Group(Group::Subshell | Group::Shell, inner) => {
                let saved = self.saved.clone();
                if matches!(part, Part::Group(Group::Shell, _)) {
                    self.status = Code::Ok;
                    self.parts.clear();
                    self.saved.clear();
                }
                self.list(inner);
                self.saved = saved;
                return false;
            }
            Part::Group(kind, inner) => {
                return match (self.list(inner), kind) {
                    (is_over, Group::Brace) => is_over,
                    (true, Group::Function) => !self.returned,
                    _ => false,
                }
            }
        };
        let mut exited = false;
        self.status = match self.fates[at].clone() {
            Fate::Works => Code::Ok,
            Fate::Fails => Code::Fail(None),
            Fate::Open(bit) if self.bit(bit) => Code::Ok,
            Fate::Open(_) => Code::Fail(None),
            Fate::Exit(source, code) => {
                exited = true;
                self.returned = self.word(at) == Some("return");
                source.map_or(code, |source| {
                    self.code_of(&source).first().copied().unwrap_or(code)
                })
            }
            Fate::Saves(name, source) => {
                let code = self.code_of(&source).first().copied();
                self.saved.retain(|(saved, _)| *saved != name);
                self.saved.extend(code.map(|code| (name, code)));
                Code::Ok
            }
            Fate::Says(index) => {
                let echo = &self.record.echoes[index];
                let numbers = echo.found.iter().flat_map(|(_, numbers)| numbers);
                for (source, numbers) in echo.codes.iter().zip(numbers) {
                    let codes = self.code_of(source);
                    if codes.len() == numbers.len() {
                        self.fits &= codes
                            .iter()
                            .zip(numbers)
                            .all(|(code, number)| code.can_be(*number));
                    }
                }
                Code::Ok
            }
        };
        self.ran[at] = Some(self.status == Code::Ok);
        exited || replaces_shell(&self.segments[at].words)
    }

    /// The exit statuses a source stands for, at this point.
    fn code_of(&self, source: &Source) -> Vec<Code> {
        match source {
            Source::Last => vec![self.status],
            Source::Part(at) => self.parts.get(*at).copied().into_iter().collect(),
            Source::Parts => self.parts.clone(),
            Source::Saved(name) => self
                .saved
                .iter()
                .filter(|(saved, _)| saved == name)
                .map(|(_, code)| *code)
                .collect(),
        }
    }
}

impl Part {
    /// The index of its first command.
    fn first(&self) -> usize {
        match self {
            Self::Command(at) => *at,
            Self::Group(_, inner) => inner.first().map_or(0, |step| step.part.first()),
        }
    }

    fn any(&self, is: &dyn Fn(usize) -> bool) -> bool {
        match self {
            Self::Command(at) => is(*at),
            Self::Group(_, inner) => inner.iter().any(|step| step.part.any(is)),
        }
    }
}

/// `exec npm test`: the program takes the place of the shell, and nothing of
/// the text runs after it. `exec > out.log` only sends the output there.
fn replaces_shell(words: &[String]) -> bool {
    let mut words = words.iter().skip_while(|word| is_assignment(word));
    words.next().is_some_and(|word| word == "exec") && words.next().is_some()
}

/// What a command that is no run does.
fn fate(segment: &Segment, reads_pipe: bool) -> Fate {
    let words = &segment.words;
    let Some(program) = program_at(words).filter(|program| !is_assignment(&words[program.at]))
    else {
        return match saves(words) {
            Some((name, source)) => Fate::Saves(name, source),
            // `out=$(…)` ends as what it runs.
            None if words.iter().any(|w| w.contains("$(") || w.contains('`')) => Fate::Open(0),
            None => Fate::Works,
        };
    };
    match program_name(&words[program.at]).as_str() {
        "true" | ":" | "echo" | "printf" | "export" | "set" | "setopt" | "shopt" | "sleep"
        | "date" | "pwd" | "unset" | "alias" | "trap" | "umask" | "declare" | "local"
        | "typeset" | "readonly" | "disown" => Fate::Works,
        "false" => Fate::Fails,
        "exit" | "return" => match words.get(program.at + 1) {
            None => Fate::Exit(Some(Source::Last), Code::Ok),
            Some(word) => match word.parse() {
                Ok(code) => Fate::Exit(None, Code::new(code)),
                Err(_) => {
                    let name = word.trim_matches(['$', '{', '}']).to_string();
                    let source = statuses(word, &[name]).1.pop();
                    Fate::Exit(source, Code::Fail(None))
                }
            },
        },
        "tail" | "head" | "cat" | "tee" | "sort" | "uniq" | "wc" | "sed" | "awk" | "tr" | "cut"
        | "less" | "more" | "nl" | "column" | "col" | "fold"
            if reads_pipe =>
        {
            Fate::Works
        }
        _ => Fate::Open(0),
    }
}

#[cfg(test)]
#[path = "review_runs_tests.rs"]
mod tests;
