//! What the record shows about the tests of the work, for the review card
//! ([`super::review`]).
//!
//! The card says that the tests passed only when the record shows it. A last
//! run that passed is not enough:
//!
//! - It ran on the work as it is at the end. A run in another checkout (`cd
//!   ../base && npm test`), or while the changes were put away (`git stash`),
//!   tells how the tests do without them. The work can come to another
//!   checkout ([`Arrival`]).
//! - No other run failed, whatever it ran on, unless a later one ran the same
//!   tests in the same way ([`Scope::rerun_of`]), no fewer of them, and
//!   passed.
//! - After each file that was edited, a run passed that is about it: in its
//!   folder or above, in its language, and of all tests there
//!   ([`Scope::part_for`]). It took the files as they were then, not those of
//!   an older build or in a container ([`builds`]).
//! - No command after it changed files, or can have
//!   ([`super::shell_edits`]), and nothing was changed back ([`undone`]).
//! - The tests that failed are still there: no command took them away
//!   ([`Work::removed_tests`]).
//!
//! When the record leaves one of these open, the card says which
//! ([`Tested::Not`]). That is no flag: a flag is for what the record shows, and
//! not raised when something else can have run the tests again ([`again`]).
//! So a run that failed while the code was broken on purpose is no flag when
//! its tests passed before that, and once the code is put back, that they
//! passed is no pass ([`undone`]).

use super::activity::{ActivityDetail, ActivityEvent, ActivityStatus};
use super::command_files::is_example;
use super::git_output::GitSaid;
use super::review::{absolute_path, is_test_path, needs_no_test, CheckKind, RunResult, Tested};
use super::review_places::{Manifest, Place, Places};
use super::review_runners::{commands_in, name_parts};
use super::review_runs::{EachRun, RunOutcome, Went};
use super::review_scope::{language_of, Old, Part, Relation, Scope};
use super::review_shown::{is_from_code, ShownChanges};
use super::review_subagents::Record;
use super::shell_edits::{acts, Act, Does};
use super::skipped_tests::EditedLines;
use again::UnseenRun;
use builds::{builds, built, can_miss, Build};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use undone::{has_worked, is_skipped, is_sure, Doubt, Versions};

#[path = "review_again.rs"]
mod again;
#[path = "review_builds.rs"]
mod builds;
#[path = "review_undone.rs"]
mod undone;

/// A command on the card.
pub(super) struct Command<'a> {
    pub event: &'a ActivityEvent,
    /// As recorded.
    pub text: Option<&'a str>,
    /// When it is a test run or a check, and it ended.
    pub outcome: Option<RunOutcome>,
    pub exit_code: Option<i64>,
}

/// An edit on the card, by an edit tool.
pub(super) struct Edit<'a> {
    pub seq: u32,
    /// The index of the file on the card.
    pub file: usize,
    pub path: &'a Path,
    /// The path as the card shows it.
    pub shown: &'a str,
    pub no_test_needed: bool,
    /// It made the file.
    pub is_new: bool,
    /// It took the file away.
    pub is_removal: bool,
    /// Where the file was before it, when the edit moved it.
    pub moved_from: Option<PathBuf>,
    /// The text that it changed and what it made of it: see
    /// [`EditedLines::sides`].
    pub sides: Option<(u64, u64)>,
    /// See [`EditedLines::parts`].
    pub parts: Option<(u64, u64)>,
    /// There are tests in what it made of it that were not there before.
    pub adds_tests: bool,
    /// It took tests out of the file, and they are nowhere else.
    pub cuts_tests: bool,
}

/// What ran on the work, and what changed it.
pub(super) struct Work {
    /// In the order they started.
    runs: Vec<Ran>,
    /// How each of them stands at the end, when it did not pass.
    standings: Vec<Option<Stands>>,
    changes: Vec<Change>,
    /// Those that were changed back, also when they were done again then: see
    /// [`undone`].
    turned: Vec<Change>,
    /// The changes were put away and not brought back.
    put_away: Vec<PutAway>,
    /// Tests ran on something else: see the head of this module.
    pub tests_elsewhere: bool,
    pub shown: ShownChanges,
    /// The commands of which a run is left out for that.
    in_part: HashSet<usize>,
    /// The last test run that failed in a checkout that is left out.
    failed_elsewhere: Option<(When, usize)>,
    /// What else can have run tests, in the order of the record.
    unseen: Vec<UnseenRun>,
    /// When `git stash pop` last wrote the files again (milliseconds).
    restored: i64,
    places: Places,
}

/// When something was done, and by which agent.
#[derive(Debug, Clone, Copy)]
struct When {
    agent: Option<usize>,
    seq: u32,
    /// Its place among what the command does.
    part: usize,
    /// Milliseconds.
    start: i64,
    /// `i64::MAX`: not known.
    end: i64,
}

impl When {
    /// Its place in the record.
    fn order(self) -> (u32, usize) {
        (self.seq, self.part)
    }

    /// Whether a change of files can have come after `run` read them.
    fn is_after(self, run: Self) -> bool {
        if self.agent == run.agent {
            // An edit that waited for a permission is done after the run
            // that was asked for after it.
            self.order() > run.order() || self.end > run.end
        } else {
            self.end > run.start
        }
    }

    /// Whether this run came after `other`. `None`: two agents ran them at
    /// the same time.
    fn follows(self, other: Self) -> Option<bool> {
        if self.agent == other.agent {
            Some(self.order() > other.order())
        } else if self.start >= other.end {
            Some(true)
        } else {
            (self.end <= other.start).then_some(false)
        }
    }
}

/// One run of tests or a check.
struct Ran {
    when: When,
    /// The index of its command on the card.
    command: usize,
    /// Its part of that, as a sentence shows it.
    shown: String,
    run: EachRun,
    /// `None`: it ran no test.
    result: Option<RunResult>,
    /// How many tests it ran, when the line with its result says so.
    ran: Option<u32>,
    scope: Scope,
    /// When what it ran was built last, if it does not take the files as they
    /// are ([`Old`]). `None`: not known.
    built: Option<When>,
    /// `None`: not known.
    place: Option<Place>,
    /// It says nothing about the work: it did not run on all the changes, or
    /// that is not known. Some were put away, or the work can have come to
    /// this checkout and not all of it.
    is_on_part: bool,
    /// It ran in a checkout that the work came to, or can have.
    is_after_arrival: bool,
    /// It is known that the code was changed back after it: see [`undone`].
    is_on_undone: bool,
    /// Tests that were there then are among what was changed back, or, with
    /// `false`, can be.
    lost_tests: Option<bool>,
}

impl Ran {
    /// Whether it is known that it ran on the work, with all the changes that
    /// are left.
    fn is_on_work(&self) -> bool {
        self.place.is_some() && !self.is_on_part && !self.is_on_undone
    }

    fn has_passed(&self) -> bool {
        self.result == Some(RunResult::Passed)
    }

    fn is_test(&self) -> bool {
        self.scope.kind == CheckKind::Test
    }

    /// Whether every run after both says the same of the two.
    fn is_like(&self, other: &Self) -> bool {
        self.scope == other.scope
            && self.when.agent == other.when.agent
            && self.is_after_arrival == other.is_after_arrival
            && self.ran == other.ran
            && self.lost_tests == other.lost_tests
    }

    /// Whether it can have been about code in the language of the file at
    /// `path`.
    fn knows(&self, path: &Path) -> bool {
        self.scope.knows(path, &self.run.tools)
    }

    fn has_tested(&self) -> bool {
        self.is_test() && !matches!(self.run.went, Went::NoTests(..) | Went::NotRun { .. })
    }
}

/// When the work came to a checkout that it was not done in, as places in the
/// record. After `git merge fix` in the repository, what a worktree has is
/// there too.
#[derive(Default)]
struct Arrival {
    /// `git pull`, `git checkout fix`: it can have.
    possible: Option<(u32, usize)>,
    /// `git merge fix`
    sure: Option<(u32, usize)>,
}

#[derive(Clone)]
struct Change {
    when: When,
    /// `None`: not known.
    place: Option<Place>,
    /// The file; `None`: files that the record does not name.
    path: Option<PathBuf>,
    /// An edit tool did it.
    by_tool: bool,
    /// The index of the file on the card, for an edit tool. `None` also when
    /// it needs no test run.
    file: Option<usize>,
    kind: Kind,
    /// `None`: the file is still there.
    removed: Option<Removed>,
    /// git put this file, or all in this folder, back as it was.
    restored: Option<PathBuf>,
    /// The session made the file.
    is_new: bool,
    /// How many tests a command turned off in it, less those that it turned
    /// on again.
    skips: i32,
    /// What did it, or the file as the card shows it.
    shown: String,
    /// It can have added tests to the file.
    adds_tests: bool,
    /// It took tests out of it, or can have.
    cuts_tests: bool,
    /// Of a file that can matter to the tests, though it needs no run of them:
    /// see [`can_matter`].
    is_minor: bool,
    /// The two texts of an edit tool ([`Edit::sides`]).
    sides: Option<(u64, u64)>,
    /// What it put in the place of something else, and that
    /// ([`EditedLines::parts`]).
    parts: Option<(u64, u64)>,
    /// When something was done that it can have undone.
    undoes: Option<When>,
    /// From when it was undone, and until when, if it was done again.
    gone: Vec<(When, Option<When>)>,
    /// An edit tool did the last of these.
    is_turned_by_edit: bool,
}

/// Changes that were put away and not brought back.
#[derive(Debug)]
struct PutAway {
    /// The last commit before it, when one is known: later changes.
    since: Option<When>,
    when: When,
    place: Option<Place>,
}

/// What was in a file or folder that a command took away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Removed {
    /// No test of the project, or one that the session made.
    NoTest,
    /// It is not known whether it held tests.
    MaybeTests,
    Tests,
    /// The file with the tests is there, and nothing in it.
    Emptied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// The agent wrote it.
    Own,
    /// `git merge fix`. `as_is`: the files are now just as they are there.
    Merged { as_is: bool },
    /// git brought another version of the files.
    FromGit,
    /// Something ran that can have changed files.
    Possible,
}

/// Why a run that passed after a change does not show that the work is right
/// with it, from the least to the most that it says.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Gap {
    /// It is about code in another language, or it is only a check.
    Language,
    /// The change can be missing in what it ran.
    Old(Old),
    /// It ran in a folder that does not hold the file.
    Folder,
    /// It ran only a part of the tests.
    Part { part: Part, is_test: bool },
}

/// A command that ran tests or a check on the work.
#[derive(Debug)]
pub(super) struct Unit {
    /// Its index on the card.
    pub command: usize,
    /// It is there to run tests, also when it ended before them.
    pub for_tests: bool,
    /// Of its runs on the work.
    pub outcome: RunOutcome,
    /// The index of the last of them.
    last: usize,
}

/// How a run that did not pass stands at the end, from the least to the
/// most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stands {
    /// No later run ran the same tests.
    NotRunAgain,
    /// The run with this index ran some of them, and passed.
    Narrower(usize),
    /// A later one can have.
    Unclear,
    /// A later one of the same scope passed, and ran fewer.
    Fewer,
    /// A later one that ran them all did not pass either.
    Repeated,
    /// The run with this index ran them all, and passed.
    Fixed(usize),
}

/// The latest runs that failed and that no later one shows to pass now, by
/// the indexes of their commands on the card.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Failures {
    pub not_run_again: Option<usize>,
    /// With the narrower run that passed.
    pub narrower: Option<(usize, usize)>,
}

impl Work {
    /// Reads what `commands` and `edits`, both in the order of the record,
    /// did.
    pub fn read(
        record: &Record,
        commands: &[Command],
        edits: &[Edit],
        home: Option<&Path>,
    ) -> Self {
        let acts: Vec<Vec<Act>> = commands
            .iter()
            .map(|command| {
                let start = record.folders.get(&command.event.seq);
                let start = start.map(PathBuf::as_path);
                let text = command.text;
                let mut acts = text.map_or(Vec::new(), |text| acts(text, start, home));
                let facts = command.event.call_id.as_ref();
                let facts = facts.and_then(|id| record.facts.commands.get(id));
                if facts.is_some_and(|facts| facts.refused) {
                    acts.retain(|act| act.does == Does::Run);
                }
                acts
            })
            .collect();
        let made = acts.iter().flatten().filter_map(|act| match act.does {
            Does::NewCheckout => act.folder.clone(),
            _ => None,
        });
        let project = record.activity.project_path.as_deref().map(Path::new);
        let mut reader = Reader {
            record,
            home,
            places: Places::new(project, home, made.collect()),
            runs: Vec::new(),
            changes: Vec::new(),
            uncommitted: HashSet::new(),
            committed: HashSet::new(),
            dropped: HashMap::new(),
            seen: HashSet::new(),
            made: HashSet::new(),
            away: HashMap::new(),
            put_away: Vec::new(),
            versions: Versions::default(),
            doubts: Vec::new(),
            turned: Vec::new(),
            unseen: Vec::new(),
            builds: Vec::new(),
            restored: i64::MIN,
            shown: ShownChanges::default(),
            code_from: i64::MIN,
        };
        let mut commands = commands.iter().zip(acts).enumerate();
        let mut edits = edits.iter().peekable();
        for event in &record.activity.events {
            if !is_from_code(event.call_id.as_deref()) {
                reader.code_from = record.span(event).0;
            }
            match &event.detail {
                ActivityDetail::Command { .. } => {
                    if let Some((at, (command, acts))) = commands.next() {
                        reader.command(at, command, acts);
                    }
                }
                ActivityDetail::ToolCall {
                    tool,
                    target,
                    status,
                    ..
                } => {
                    reader.look_at_tool(event, tool, *status);
                    if *status != Some(ActivityStatus::Error) {
                        reader.tool_call(event, tool, target.as_deref());
                    }
                }
                _ => {}
            }
            while let Some(edit) = edits.next_if(|edit| edit.seq <= event.seq) {
                reader.edit(event, edit);
            }
        }
        reader.finish()
    }

    /// Whether nothing ran: no command is a test run or a check of the work.
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// Whether the record shows that the session changed files of the work, or
    /// merged such changes.
    pub fn has_changes(&self) -> bool {
        let is_own = |change: &Change| matches!(change.kind, Kind::Own | Kind::Merged { .. });
        let mut changes = self.changes.iter().filter(|change| !change.is_minor);
        changes.any(is_own)
    }

    /// The last of what can have changed files of the work, for a session
    /// that does not show a change.
    pub fn possible_change(&self) -> Option<&str> {
        let mut latest_first = self.changes.iter().rev();
        let possible = latest_first.find(|change| change.kind == Kind::Possible);
        possible.map(|change| change.shown.as_str())
    }

    /// The commands that ran tests or a check on the work, the latest first.
    /// One that ran no test says nothing about those before it.
    fn units(&self) -> impl Iterator<Item = Unit> + '_ {
        let commands = self.runs.chunk_by(|a, b| a.command == b.command);
        let mut after = self.runs.len();
        commands.rev().filter_map(move |runs| {
            let first = after - runs.len();
            after = first;
            // `npm test; ./fix.sh; npm test` is as good as its last run.
            let is_fixed = move |at: usize| match self.standings.get(first + at) {
                Some(Some(Stands::Fixed(by))) => (first..first + runs.len()).contains(by),
                _ => false,
            };
            let on_work = || {
                let runs = runs.iter().enumerate();
                runs.filter(move |(at, run)| !run.is_on_part && !is_fixed(*at))
            };
            let outcome = RunOutcome::of(on_work().map(|(_, run)| run.run.clone()).collect())?;
            (!outcome.none_ran).then_some(Unit {
                command: runs[0].command,
                for_tests: on_work().any(|(_, run)| run.is_test()),
                outcome,
                last: first + on_work().next_back()?.0,
            })
        })
    }

    /// What came of the commands in which a run failed, or can have, and a
    /// later one of the same tests passed, or did not run on the work, by
    /// their indexes on the card.
    pub fn settled(&self) -> impl Iterator<Item = (usize, RunOutcome)> + '_ {
        let is_fixed = |at: usize| match self.standings[at] {
            Some(Stands::Fixed(by)) => self.runs[by].command == self.runs[at].command,
            _ => false,
        };
        let fixed = (0..self.runs.len()).filter(move |at| is_fixed(*at));
        let fixed = fixed.map(|at| self.runs[at].command);
        let changed: HashSet<usize> = fixed.chain(self.in_part.iter().copied()).collect();
        let units = self
            .units()
            .filter(move |unit| changed.contains(&unit.command));
        units.map(|unit| (unit.command, unit.outcome))
    }

    /// The last test run on the work, or the last check.
    pub fn last(&self, for_tests: bool) -> Option<Unit> {
        self.units().find(|unit| unit.for_tests == for_tests)
    }

    /// The failures of the kind of `last`, which did not fail.
    pub fn failures(&self, last: &Unit) -> Failures {
        let mut failures = Failures::default();
        for (at, run) in self.runs.iter().enumerate().rev() {
            let is_flagged = at < last.last
                && run.is_test() == last.for_tests
                && run.is_on_work()
                && run.result == Some(RunResult::Failed);
            match self.standings[at].filter(|_| is_flagged) {
                Some(Stands::NotRunAgain) => {
                    failures.not_run_again.get_or_insert(run.command);
                }
                Some(Stands::Narrower(by)) => {
                    let narrower = (run.command, self.runs[by].command);
                    failures.narrower.get_or_insert(narrower);
                }
                _ => {}
            }
        }
        failures
    }

    /// Whether the record shows that the tests pass on the work as it is at
    /// the end. `last`: the last run. `shown`: a command as the card shows
    /// it. `is_unread`: a subagent whose record is not there worked after it.
    pub fn tested(&self, last: &Unit, shown: &dyn Fn(usize) -> String, is_unread: bool) -> Tested {
        if last.outcome.result != RunResult::Passed {
            return Tested::No;
        }
        let run = &self.runs[last.last];
        let is_known = run.place.is_some();
        let unread = "a subagent whose record is not there worked after it";
        let why = self
            .why_put_away()
            .or_else(|| self.why_failing(last, shown))
            .or_else(|| self.why_removed())
            .or_else(|| {
                let open = self.why_open(run);
                match is_known {
                    true => open,
                    false if open.is_none() && self.passes().next().is_some() => None,
                    false => Some("the record does not show in which folder it ran".to_string()),
                }
            })
            .or_else(|| is_unread.then(|| unread.to_string()));
        match why {
            Some(why) => Tested::Not(why),
            None if run.when.end == i64::MAX => Tested::Yes(None),
            None => Tested::Yes(Some(run.when.end.max(self.restored))),
        }
    }

    fn why_put_away(&self) -> Option<String> {
        let why = "the changes were put away (`git stash`) and not brought back";
        (!self.put_away.is_empty()).then(|| why.to_string())
    }

    /// A run that failed, or whose result is not known, and that no later one
    /// shows to pass now.
    fn why_failing(&self, last: &Unit, shown: &dyn Fn(usize) -> String) -> Option<String> {
        let open = |is_test: bool, result: RunResult| {
            let mut latest_first = self.runs.iter().enumerate().rev();
            latest_first.find(|(at, run)| {
                run.is_test() == is_test
                    && run.result == Some(result)
                    && !matches!(self.standings[*at], Some(Stands::Fixed(_)))
            })
        };
        if let Some((at, run)) = open(true, RunResult::Failed) {
            let failed = shown(run.command);
            return Some(match (at > last.last, run.is_on_undone) {
                (true, true) => format!("a later one failed (`{failed}`) on code that was changed back since"),
                // Some of the changes were put away.
                (true, false) => format!("one after it failed (`{failed}`), and the record does not show on which changes"),
                (false, _) => {
                    let since = self.what_ran_since(at);
                    format!("an earlier one failed (`{failed}`){since}")
                }
            });
        }
        let last_when = self.runs[last.last].when;
        let elsewhere = self.failed_elsewhere;
        let elsewhere = elsewhere.filter(|(when, _)| when.follows(last_when) != Some(false));
        if let Some((_, command)) = elsewhere {
            let failed = shown(command);
            return Some(format!("a later one failed in another folder (`{failed}`)"));
        }
        if let Some((_, run)) = open(true, RunResult::Unknown) {
            let unknown = shown(run.command);
            return Some(format!(
                "the result of another one is not known (`{unknown}`)"
            ));
        }
        if let Some((at, run)) = open(false, RunResult::Failed) {
            let (failed, since) = (shown(run.command), self.what_ran_since(at));
            return Some(format!("a check failed (`{failed}`){since}"));
        }
        // `git pull && npm test`, and `git pull` failed.
        let mut later = self.runs[last.last + 1..].iter().rev();
        let run = later.find(|run| run.is_test() && run.run.is_not_started())?;
        Some(format!(
            "a later one did not start (`{}`)",
            shown(run.command)
        ))
    }

    /// What the runs after the run `at`, which failed, say of its tests, as
    /// the end of a sentence.
    fn what_ran_since(&self, at: usize) -> String {
        let run = &self.runs[at];
        let on = match run.is_on_undone {
            true => " on code that was changed back since",
            false => "",
        };
        let is_other_way = |next: usize| {
            let other = &self.runs[next];
            let can_be = || self.relation(at, &run.scope, next) >= Relation::Maybe;
            other.has_passed() && other.is_on_work() && can_be()
        };
        let what = match self.standings[at] {
            Some(Stands::Fewer) => match run.lost_tests {
                Some(true) => "tests that it ran were taken out since",
                Some(false) => "tests that it ran may have been taken out since",
                None => "fewer tests ran when it was run again",
            },
            Some(Stands::Unclear) if (at + 1..self.runs.len()).any(is_other_way) => {
                "it was not run again in the same way"
            }
            _ => "no later run shows that it passes now",
        };
        format!("{on}, and {what}")
    }

    /// Whether tests were failing at this place in the record: a run before it
    /// failed, and none between them can have run the same tests since.
    pub fn is_failing_at(&self, place: (u32, usize)) -> bool {
        self.fails_before(place, |at| !self.runs[at].is_on_part)
    }

    /// [`Self::is_failing_at`], also when it is not known on which code they
    /// failed.
    fn can_be_failing_at(&self, place: (u32, usize)) -> bool {
        let is_settled = |at: usize| self.runs[at].is_on_undone && self.has_passed_on_work(at);
        self.fails_before(place, |at| !is_settled(at))
    }

    /// `counts`: whether the run at that index, which failed, does.
    fn fails_before(&self, place: (u32, usize), counts: impl Fn(usize) -> bool) -> bool {
        let before = self.runs.partition_point(|run| run.when.order() < place);
        (0..before).any(|at| {
            let run = &self.runs[at];
            let can_pass = |next: usize| {
                let result = self.runs[next].result;
                result.is_some_and(|result| result != RunResult::Failed)
                    && self.relation(at, &run.scope, next) >= Relation::Maybe
            };
            run.is_test()
                && run.result == Some(RunResult::Failed)
                && counts(at)
                && !(at + 1..before).any(can_pass)
        })
    }

    /// What was taken away while tests were failing, or can have been, and not
    /// brought back, with whether all of that is known, and that it is tests
    /// of the project.
    fn taken(&self) -> impl Iterator<Item = (&Change, bool)> {
        let changes = self.changes.iter().enumerate();
        changes.filter_map(|(at, change)| {
            // An edit tool shows what it did.
            let is_cut = || change.by_tool || !self.are_counted_again(change.when);
            let is_sure = match change.removed {
                Some(Removed::Tests | Removed::Emptied) => true,
                Some(Removed::MaybeTests) => false,
                None if change.cuts_tests && is_cut() => false,
                None | Some(Removed::NoTest) => return None,
            };
            let later = || self.changes[at + 1..].iter();
            let is_there = |other: &Change| {
                let place = other.place.as_ref();
                place.is_none_or(|place| change.is_in(place))
            };
            let is_back = change.path.as_ref().is_some_and(|path| {
                let is_it = |other: &Change| match &other.restored {
                    // `git checkout -- tests`
                    Some(restored) => is_there(other) && path.starts_with(restored),
                    // Only some of the tests were taken out of a file that is there.
                    None if change.removed.is_none() => false,
                    None => other.path.as_ref() == Some(path) && other.removed.is_none(),
                };
                later().any(is_it) || self.are_elsewhere(path, true)
            });
            let can_be_back = later().any(|other| other.kind == Kind::FromGit && is_there(other))
                || change
                    .path
                    .as_ref()
                    .is_some_and(|path| self.are_elsewhere(path, false));
            let place = change.when.order();
            let is_failing = self.is_failing_at(place);
            let is_taken = !is_back && (is_failing || self.can_be_failing_at(place));
            is_taken.then_some((change, is_sure && is_failing && !can_be_back))
        })
    }

    /// Whether the numbers of tests show that no test is missing since `when`,
    /// of those runs that failed before it and were run again after it.
    fn are_counted_again(&self, when: When) -> bool {
        let before = self
            .runs
            .partition_point(|run| run.when.order() < when.order());
        (0..before).all(|at| {
            let run = &self.runs[at];
            match self.standings[at] {
                Some(Stands::Fixed(by)) if by >= before => {
                    let again = &self.runs[by];
                    again.scope == run.scope && run.ran.is_some() && again.ran >= run.ran
                }
                Some(Stands::Fixed(_)) | None => true,
                _ => false,
            }
        })
    }

    /// Whether the session wrote the tests of the file at `path` in another
    /// one: `c.test.ts` for `c.test.js`. `is_new`: it made that file. If not,
    /// some of them can have been there before.
    fn are_elsewhere(&self, path: &Path, is_new: bool) -> bool {
        let stem = |path: &Path| {
            let name = path.file_name()?.to_str()?;
            Some(name.rsplit_once('.')?.0.to_string())
        };
        let mut others = self.changes.iter();
        others.any(|other| {
            let is_written = other.kind == Kind::Own && other.removed.is_none();
            if !is_written || (is_new && !other.is_new) {
                return false;
            }
            let other = other.path.as_deref().filter(|other| *other != path);
            other.is_some_and(|other| {
                stem(other).is_some_and(|name| Some(name) == stem(path))
                    && holds_tests(other) == Some(true)
            })
        })
    }

    /// Where commands turned tests off, in the order of the record: the place
    /// of the command, the path, and how many, less those turned on again.
    pub fn skipped_tests(&self) -> impl Iterator<Item = (u32, &Path, i32)> {
        let skips = self.changes.iter().filter(|change| change.skips != 0);
        skips.filter_map(|change| Some((change.when.seq, change.path.as_deref()?, change.skips)))
    }

    /// The test files that were taken away while tests were failing: the
    /// place in the record, the path, and whether the file is still there,
    /// with nothing in it.
    pub fn removed_tests(&self) -> Vec<(u32, &Path, bool)> {
        let sure = self.taken().filter(|(_, is_sure)| *is_sure);
        sure.filter_map(|(change, _)| {
            let is_there = change.removed == Some(Removed::Emptied);
            Some((change.when.seq, change.path.as_deref()?, is_there))
        })
        .collect()
    }

    fn why_removed(&self) -> Option<String> {
        let (change, _) = self.taken().last()?;
        let shown = &change.shown;
        Some(match change.by_tool {
            true => format!("tests were taken out of `{shown}` after a failed one"),
            false => format!("`{shown}` ran after a failed one and may have removed tests"),
        })
    }

    /// The runs that passed on the work, the latest first.
    fn passes(&self) -> impl Iterator<Item = &Ran> {
        let latest_first = self.runs.iter().rev();
        latest_first.filter(|run| run.is_on_work() && run.has_passed())
    }

    /// Something that changed files, or can have, or was changed back, and no
    /// run that passed after that is about them. `last`: the last run.
    fn why_open(&self, last: &Ran) -> Option<String> {
        let mut seen = HashSet::new();
        // Of the changes of one file, the last one.
        let made = self.changes.iter().rev().filter(|change| {
            let path = change.path.as_ref();
            path.is_none_or(|path| seen.insert(path))
        });
        let made = made.map(|change| (change, change.when, false));
        let turned = self.turned.iter().rev();
        let turned = turned.map(|change| (change, change.turned(), true));
        let open = made.chain(turned);
        let open = open.filter(|(change, when, _)| !self.is_tested(change, *when));
        // First what came after the last run, and first what is sure.
        let (change, when, is_turned) = open.min_by_key(|(change, when, is_turned)| {
            let is_before = !when.is_after(last.when);
            (is_before, *is_turned, change.kind)
        })?;
        let shown = &change.shown;
        let is_command = !change.by_tool;
        let is_after = when.is_after(last.when);
        // Whether it is there now, and was not when the last run began, or the
        // other way round.
        let is_other = !is_turned || change.differs_from_the_end(last.when) != Some(false);
        let since = self.can_have_tested(when, last.is_test());
        let since =
            since.map(|what| format!(", and the record does not show whether {what} tested that"));
        let since = since.unwrap_or_default();
        Some(match (is_after, is_turned, is_command) {
            (true, false, true) if change.kind == Kind::Possible => {
                format!("`{shown}` ran after it and may have changed files")
            }
            (true, false, true) => format!("`{shown}` changed files after it{since}"),
            (true, false, false) => format!("`{shown}` was edited after it{since}"),
            (true, true, true) if is_other => {
                format!("what `{shown}` changed was changed back after it")
            }
            (true, true, true) => {
                format!("`{shown}` changed files after it, which were changed back since")
            }
            (true, true, false) if is_other => format!("`{shown}` was changed back after it"),
            (true, true, false) => format!("`{shown}` was edited after it and changed back since"),
            (false, _, _) => {
                let what = match (is_turned, is_command) {
                    (false, true) => format!("`{shown}` ran"),
                    (false, false) => format!("`{shown}` was edited"),
                    (true, true) => format!("what `{shown}` changed was changed back"),
                    (true, false) => format!("`{shown}` was changed back"),
                };
                self.why_no_pass(change, when, &what)
            }
        })
    }

    /// Why no run that passed after `when`, when `what` was done, shows that
    /// the work is right with `change`.
    fn why_no_pass(&self, change: &Change, when: When, what: &str) -> String {
        let passes = self
            .passes()
            .filter(|run| self.is_after_all(run, change, when));
        let gap = passes.filter_map(|run| self.gap(run, change, when)).max();
        let language = change.path.as_deref().and_then(language_of);
        match (gap, language) {
            (Some(Gap::Part { part, is_test }), _) => match (part, is_test) {
                (Part::Package(name), true) => {
                    format!("only the package `{name}` was tested after {what}")
                }
                (Part::Package(name), false) => {
                    format!("only the package `{name}` was checked after {what}")
                }
                (Part::Chosen, true) => format!("only selected tests ran after {what}"),
                (Part::Chosen, false) => format!("only selected files were checked after {what}"),
            },
            (Some(Gap::Old(Old::Container)), _) => format!(
                "it ran in a container, and the record does not show that this has the files as they were after {what}"
            ),
            (Some(Gap::Old(Old::Build)), _) => {
                format!("it ran what was built before, and the record does not show that this was after {what}")
            }
            (Some(Gap::Language), Some(language)) => {
                format!("the record shows no {language} tests after {what}")
            }
            _ => format!("not in the folder where {what}"),
        }
    }

    /// Whether a run passed after `when` that is about `change`, which was
    /// made then, or undone.
    fn is_tested(&self, change: &Change, when: When) -> bool {
        let mut passes = self.passes();
        passes.any(|run| {
            self.is_after_all(run, change, when) && self.gap(run, change, when).is_none()
        })
    }

    /// Whether `run` came after `when`, and after all else that can have
    /// changed the file of `change`.
    fn is_after_all(&self, run: &Ran, change: &Change, when: When) -> bool {
        let touches = |other: &Change| {
            let is_there = || {
                let place = other.place.as_ref();
                place.is_none_or(|place| change.is_in(place))
            };
            match (&change.path, &other.path) {
                (Some(path), Some(other)) => path == other,
                (Some(_), None) => is_there(),
                (None, _) => false,
            }
        };
        let mut others = self.changes.iter();
        !when.is_after(run.when)
            && !others.any(|other| other.when.is_after(run.when) && touches(other))
    }

    /// Why `run` does not show that the work is right with `change`, which
    /// was made or undone `when`; `None` when it does. A check is enough only
    /// for what no test is about.
    fn gap(&self, run: &Ran, change: &Change, when: When) -> Option<Gap> {
        gap(run, change, when, &self.runs, &self.places)
    }

    /// Fills in [`Self::standings`].
    fn compare(mut self) -> Self {
        self.standings = vec![None; self.runs.len()];
        for at in (0..self.runs.len()).rev() {
            let run = &self.runs[at];
            if !matches!(run.result, Some(RunResult::Failed | RunResult::Unknown)) {
                continue;
            }
            let parts = run.scope.parts().into_iter();
            let parts: Vec<Stands> = parts.map(|part| self.stands(at, &part)).collect();
            let worst = parts.iter().min().copied();
            self.standings[at] = match (worst, parts.iter().max()) {
                // `npm test a b`, and then only `npm test a`.
                (Some(Stands::NotRunAgain), Some(Stands::Fixed(by) | Stands::Narrower(by))) => {
                    Some(Stands::Narrower(*by))
                }
                _ => worst,
            };
        }
        self
    }

    /// How the tests `scope`, of the run `at`, stand at the end, from the
    /// standings of the runs after it.
    fn stands(&self, at: usize, scope: &Scope) -> Stands {
        let run = &self.runs[at];
        // By a run of the same tests, if there were no fewer of them.
        let fixed_by = |by: usize| {
            let is_fewer = match (self.runs[by].ran, run.ran) {
                (Some(now), Some(then)) => *scope == run.scope && now < then,
                _ => false,
            };
            match is_fewer || run.lost_tests.is_some() {
                true => Stands::Fewer,
                false => Stands::Fixed(by),
            }
        };
        let mut best = match self.again(run) {
            Some(_) => Stands::Unclear,
            None => Stands::NotRunAgain,
        };
        for (next, other) in self.runs.iter().enumerate().skip(at + 1) {
            let Some(result) = other.result else {
                continue;
            };
            let relation = self.relation(at, scope, next);
            let relation = match other.when.follows(run.when) {
                Some(false) => continue,
                Some(true) => relation,
                None => relation.min(Relation::Maybe),
            };
            let stands = match (result, relation) {
                (_, Relation::Other) => continue,
                (RunResult::Failed, Relation::Covers) => match self.standings[next] {
                    Some(Stands::Fixed(by)) => fixed_by(by),
                    _ => Stands::Repeated,
                },
                (RunResult::Failed, _) => continue,
                (RunResult::Passed, Relation::Covers) if other.is_on_work() => fixed_by(next),
                (RunResult::Passed, Relation::Narrower) if other.is_on_work() => {
                    Stands::Narrower(next)
                }
                _ => Stands::Unclear,
            };
            best = best.max(stands);
            if matches!(best, Stands::Fixed(_)) {
                break;
            }
            // What ran after it says the same of both.
            let after = self.standings[next].filter(|_| other.is_like(run));
            if let Some(after) = after {
                return best.max(after);
            }
        }
        best
    }
}

impl Work {
    /// What the run `next` says about the tests `scope` of the run `at`.
    fn relation(&self, at: usize, scope: &Scope, next: usize) -> Relation {
        let (run, other) = (&self.runs[at], &self.runs[next]);
        let has_come = run.is_after_arrival || other.is_after_arrival;
        match (&run.place, &other.place) {
            // The same tests in another checkout can run on other code.
            (Some(own), Some(place)) if own.checkout != place.checkout => {
                let relation = match has_come {
                    true => other
                        .scope
                        .moved(&place.checkout, &own.checkout)
                        .rerun_of(scope),
                    false => other.scope.rerun_of(scope),
                };
                relation.min(Relation::Maybe)
            }
            _ => other.scope.rerun_of(scope),
        }
    }

    /// Whether the session changed something between the runs `first` and
    /// `second` that is still there.
    fn has_changed_between(&self, first: &Ran, second: &Ran) -> bool {
        let before = |run: &Ran| {
            let order = run.when.order();
            self.changes
                .partition_point(|change| change.when.order() < order)
        };
        let (from, to) = (before(first), before(second));
        let mut between = self.changes[from..to.max(from)].iter();
        between.any(|change| {
            let is_there = second
                .place
                .as_ref()
                .is_none_or(|place| change.is_in(place));
            is_there && matches!(change.kind, Kind::Own | Kind::Merged { .. })
        })
    }
}

impl Change {
    /// Whether it changed files in the checkout of `place`, as far as is
    /// known.
    fn is_in(&self, place: &Place) -> bool {
        let own = self.place.as_ref();
        own.is_none_or(|own| own.checkout == place.checkout)
    }

    /// Whether the agent changed a file of code.
    fn is_of_code(&self) -> bool {
        let path = self.path.as_deref();
        self.kind == Kind::Own && path.is_some_and(|path| language_of(path).is_some())
    }
}

// ── Reading the record ──────────────────────────────────────────────

struct Reader<'a> {
    record: &'a Record,
    home: Option<&'a Path>,
    places: Places,
    runs: Vec<Ran>,
    changes: Vec<Change>,
    /// The checkouts with a change since their last commit.
    uncommitted: HashSet<PathBuf>,
    /// Those in which the session committed, or can have.
    committed: HashSet<PathBuf>,
    /// Those that the session made and took away, with nothing committed in
    /// them, and when.
    dropped: HashMap<PathBuf, When>,
    /// The files that changed so far, and those among them that the session
    /// made.
    seen: HashSet<PathBuf>,
    made: HashSet<PathBuf>,
    /// By checkout, the last one last.
    away: HashMap<Option<PathBuf>, Vec<Away>>,
    put_away: Vec<PutAway>,
    versions: Versions,
    doubts: Vec<Doubt>,
    /// See [`Work::turned`].
    turned: Vec<Change>,
    unseen: Vec<UnseenRun>,
    builds: Vec<Build>,
    restored: i64,
    shown: ShownChanges,
    /// When the last call was made that was not one of its code: see
    /// [`is_from_code`].
    code_from: i64,
}

/// Changes that `git stash` put away.
struct Away {
    changes: PutAway,
    shown: String,
    /// Git said that it put something away.
    is_saved: bool,
    /// Every change that the record has since the last commit.
    is_all: bool,
    /// Those of some files, which all have one in the record.
    is_known_part: bool,
    /// The number of runs before it.
    runs_before: usize,
}

impl Reader<'_> {
    fn when(&self, event: &ActivityEvent) -> When {
        let (start, end) = self.record.span(event);
        When {
            agent: self.record.agent_of(event.seq),
            seq: event.seq,
            part: 0,
            start,
            end,
        }
    }

    /// The command with the index `at` on the card, which does `acts`.
    fn command(&mut self, at: usize, command: &Command, acts: Vec<Act>) {
        let ActivityDetail::Command { status, .. } = &command.event.detail else {
            return;
        };
        let is_ok = match status {
            Some(ActivityStatus::Ok) => Some(true),
            Some(ActivityStatus::Error) => Some(false),
            _ => None,
        };
        let facts = command.event.call_id.as_ref();
        let facts = facts.and_then(|id| self.record.facts.commands.get(id));
        let in_background = facts.is_some_and(|facts| facts.background);
        let mut said = Said(facts.map_or(Vec::new(), |facts| facts.git.clone()));
        let not_there = facts.map_or(&[][..], |facts| &facts.not_there);
        let merges = |act: &&Act| matches!(act.does, Does::Merge | Does::Update);
        let of_merge = [GitSaid::UpToDate, GitSaid::FastForward];
        // One of them can say nothing, and then it is not known which.
        let is_said = said.count(&of_merge) >= acts.iter().filter(merges).count();
        let has_failed = said.count(&[GitSaid::Failed]) > 0;
        let segments = commands_in(command.text.unwrap_or_default());
        let runs = command.outcome.as_ref().map(|outcome| &outcome.runs);
        let runs = runs.map_or(&[][..], Vec::as_slice);

        self.look_for_unseen(command, &segments, &acts);
        let of_command = self.when(command.event);
        let is_ok_there = is_ok.filter(|_| !in_background);
        let own = builds(&segments, &acts, runs, of_command, is_ok_there);
        self.builds.extend(own);
        for (part, act) in acts.into_iter().enumerate() {
            if act.does != Does::Run && is_skipped(&segments, runs, act.at) {
                continue;
            }
            let folder = act.folder.clone();
            let place = folder.as_deref().map(|folder| self.places.look_up(folder));
            let when = When { part, ..of_command };
            // It is not known when one in the background ended.
            let ended = When {
                end: if in_background { i64::MAX } else { when.end },
                ..when
            };
            let shown = act.text;
            let from = match is_from_code(command.event.call_id.as_deref()) {
                true => self.code_from,
                false => when.start,
            };
            self.shown.add(&act.does, (from, ended.end));
            let is_sure = || is_sure(&segments, runs, act.at, is_ok_there);
            let checkout = place.as_ref().map(|place| place.checkout.clone());
            let home = self.home;
            let is_missing = |path: &PathBuf| {
                let mut missing = not_there.iter();
                missing.any(|name| absolute_path(name, folder.as_deref(), home) == *path)
            };
            match act.does {
                Does::Run => {
                    let run = runs.iter().find(|run| run.at == act.at);
                    let folder = place.as_ref().map(|place| place.folder.clone());
                    let manifest = |folder: &Path| self.places.manifest(folder);
                    let segment = act.run.as_ref().unwrap_or(&segments[act.at]);
                    let scope = Scope::of(segment, &act.around, folder, manifest);
                    let old = scope.as_ref().and_then(|scope| scope.old);
                    let words = &segments[act.at].words;
                    let from = act.folder.as_deref();
                    let built =
                        old.and_then(|old| built(&self.builds, old, words, from, act.at, when));
                    self.runs.extend(run.zip(scope).map(|(run, scope)| Ran {
                        when: ended,
                        command: at,
                        shown,
                        result: result(run),
                        ran: run.tests(),
                        run: run.clone(),
                        scope,
                        built,
                        place,
                        is_on_part: false,
                        is_after_arrival: false,
                        is_on_undone: false,
                        lost_tests: None,
                    }));
                }
                Does::Edit(paths) if paths.is_empty() => {
                    let has_failed = is_ok == Some(false) && act.at + 1 == segments.len();
                    let kind = match has_failed {
                        true => Kind::Possible,
                        false => Kind::Own,
                    };
                    self.change(ended, place, kind, shown);
                }
                Does::Edit(paths) => {
                    for path in paths {
                        let skips = skips(&path, &act.replaced);
                        let parts = lines_of(&path, &act.replaced).parts();
                        let undoes = self.may_turn_around(when, &path, parts);
                        let adds_tests = adds_tests(&path, &act.replaced);
                        let cuts_tests = cuts_tests(&path, &act.replaced, act.cuts);
                        let change = self.change_file(ended, path, None, skips, shown.clone());
                        if let Some(change) = change {
                            (change.parts, change.undoes) = (parts, undoes);
                            change.adds_tests = adds_tests;
                            change.cuts_tests = cuts_tests;
                        }
                    }
                }
                Does::Write(paths) => {
                    for path in paths {
                        if matches!(extension(&path), Some("diff" | "patch")) {
                            self.versions.patches.insert(path.clone(), when);
                        }
                        self.write_file(ended, path, shown.clone());
                    }
                }
                Does::Patch(path) => {
                    self.patched(when, path, place.as_ref());
                    self.change(ended, place, Kind::Own, shown);
                }
                Does::Empty(paths) => {
                    for path in paths {
                        if self.removed(&path, false) == Removed::Tests {
                            let removed = Some(Removed::Emptied);
                            self.change_file(ended, path, removed, 0, shown.clone());
                        } else {
                            self.write_file(ended, path, shown.clone());
                        }
                    }
                }
                Does::Remove { paths, .. } if paths.is_empty() => {
                    self.change(ended, place, Kind::Own, shown);
                    if let Some(change) = self.changes.last_mut() {
                        change.removed = Some(Removed::MaybeTests);
                    }
                }
                Does::Remove { paths, is_deep } => {
                    // `rm a.ts` alone, which failed.
                    let has_failed = is_ok == Some(false) && act.at + 1 == segments.len();
                    let is_all_gone = is_deep && is_sure();
                    for path in paths.into_iter().filter(|path| !is_missing(path)) {
                        if is_all_gone && self.places.is_made(&path) {
                            self.drop_checkout(&path, when);
                            continue;
                        }
                        let removed = match has_failed {
                            true => Removed::NoTest,
                            false => self.removed(&path, is_deep),
                        };
                        self.change_file(ended, path, Some(removed), 0, shown.clone());
                    }
                }
                Does::Move { paths, to } => {
                    let paths: Vec<_> =
                        paths.into_iter().filter(|path| !is_missing(path)).collect();
                    let is_sure = is_sure();
                    let is_made = paths.iter().all(|path| self.made.contains(path));
                    let back = paths
                        .iter()
                        .filter_map(|path| self.versions.of_copy(path, &to));
                    let back: Vec<_> = back.collect();
                    for path in &paths {
                        let removed = match self.are_tests_still(path, &to) {
                            true => Removed::NoTest,
                            false => self.removed(path, true),
                        };
                        self.change_file(ended, path.clone(), Some(removed), 0, shown.clone());
                    }
                    if !back.is_empty() && back.len() == paths.len() {
                        for (file, since) in back {
                            self.bring_copy(ended, &file, since, is_sure, &shown);
                        }
                        continue;
                    }
                    if is_made {
                        self.write_file(ended, to.clone(), shown);
                    } else {
                        self.change_file(ended, to.clone(), None, 0, shown);
                    }
                    for path in &paths {
                        self.versions.copied(path, &to, is_sure.then_some(when));
                    }
                }
                Does::Copy { paths, to } => {
                    let paths: Vec<_> =
                        paths.into_iter().filter(|path| !is_missing(path)).collect();
                    if !is_missing(&to) {
                        self.copy(ended, &paths, &to, is_sure(), &shown);
                    }
                }
                Does::MayEdit => self.change(when, place, Kind::Possible, shown),
                Does::Merge | Does::Update => {
                    let said = said.next(&of_merge).filter(|_| is_said);
                    let as_is = said == Some(GitSaid::FastForward);
                    let kind = match act.does {
                        _ if said == Some(GitSaid::UpToDate) => continue,
                        Does::Merge => Kind::Merged { as_is },
                        _ => Kind::FromGit,
                    };
                    self.versions.forget_git(checkout.as_deref());
                    self.change(when, place, kind, shown);
                }
                Does::FromGit => {
                    self.versions.forget_git(checkout.as_deref());
                    self.change(when, place, Kind::FromGit, shown);
                }
                Does::Restore { mut paths, from } => {
                    let is_sure = !has_failed && is_sure();
                    if paths.is_empty() {
                        paths.extend(checkout);
                    }
                    for path in paths.into_iter().filter(|path| !is_missing(path)) {
                        self.restore(when, path, from, is_sure, &shown);
                    }
                }
                Does::Stage(paths) => {
                    let checkout = match paths.first() {
                        Some(path) => Some(self.place_at(path).checkout),
                        None => checkout,
                    };
                    match checkout {
                        Some(checkout) => {
                            let is_known = !has_failed && is_sure();
                            self.versions.stage(&checkout, &paths, when, is_known);
                        }
                        None => self.versions.forget_git(None),
                    }
                }
                Does::Unstage => self.versions.forget_git(checkout.as_deref()),
                Does::Commit { all } => {
                    let Some(checkout) = checkout else {
                        self.versions.forget_git(None);
                        continue;
                    };
                    // A hook can have stopped it, and that shows only here.
                    let is_made = said.next(&[GitSaid::Committed]).is_some()
                        || has_worked(&segments, act.at, is_ok_there) == Some(true);
                    if all {
                        self.versions.stage(&checkout, &[], when, is_made);
                    }
                    self.versions.commit(&checkout, is_made.then_some(when));
                    self.uncommitted.remove(&checkout);
                    self.committed.insert(checkout);
                }
                Does::PutAway(paths) => {
                    let said = said.next(&[GitSaid::Saved, GitSaid::NothingToSave]);
                    if said == Some(GitSaid::NothingToSave) {
                        continue;
                    }
                    if let Some(checkout) = &checkout {
                        self.versions.stage(checkout, &[], when, false);
                    }
                    let has_changes = checkout
                        .as_ref()
                        .is_some_and(|checkout| self.uncommitted.contains(checkout));
                    let is_changed = |path: &PathBuf| {
                        let mut changed = self.changes.iter().map(|change| &change.path);
                        changed.any(|of| of.as_ref().is_some_and(|of| of.starts_with(path)))
                    };
                    let paths = paths.filter(|_| has_changes);
                    let is_all = paths.as_ref().is_some_and(Vec::is_empty);
                    let is_known = paths.is_some_and(|paths| paths.iter().all(is_changed));
                    let since = checkout.as_ref();
                    let since = since.and_then(|checkout| self.versions.last_commit(checkout));
                    let changes = PutAway { since, when, place };
                    self.away.entry(checkout).or_default().push(Away {
                        changes,
                        shown,
                        is_saved: said.is_some(),
                        is_all,
                        is_known_part: is_known && !is_all,
                        runs_before: self.runs.len(),
                    });
                }
                Does::BringBack => {
                    if let Some(checkout) = &checkout {
                        self.versions.stage(checkout, &[], when, false);
                    }
                    let said = said.next(&[GitSaid::Dropped, GitSaid::Kept, GitSaid::NoEntry]);
                    let has_worked = has_worked(&segments, act.at, is_ok);
                    self.bring_back(when, place, said, has_worked, shown);
                }
                Does::ThrowAway => {
                    said.next(&[GitSaid::Dropped, GitSaid::NoEntry]);
                    if let Some(away) = self.last_away(&place) {
                        self.leave_away(away);
                    }
                }
                Does::NewCheckout => {}
                Does::DropCheckout(path) => {
                    if is_ok == Some(true) && !has_failed && is_sure() {
                        self.drop_checkout(&path, when);
                    }
                }
            }
        }
    }

    /// The checkout in the folder `path` is taken away.
    fn drop_checkout(&mut self, path: &Path, when: When) {
        if !self.committed.contains(path) {
            self.dropped.insert(path.to_path_buf(), when);
        }
    }

    fn last_away(&mut self, place: &Option<Place>) -> Option<Away> {
        let checkout = place.as_ref().map(|place| place.checkout.clone());
        self.away.get_mut(&checkout).and_then(Vec::pop)
    }

    /// `git stash pop`. `has_worked`: how it ended, when that is known.
    fn bring_back(
        &mut self,
        when: When,
        place: Option<Place>,
        said: Option<GitSaid>,
        has_worked: Option<bool>,
        shown: String,
    ) {
        self.restored = self.restored.max(when.end);
        let Some(away) = self.last_away(&place) else {
            if said != Some(GitSaid::NoEntry) {
                self.change(when, place, Kind::FromGit, shown);
            }
            return;
        };
        // There was nothing to put away: what ran since then ran on the
        // work.
        if said == Some(GitSaid::NoEntry) && !away.is_saved {
            return;
        }
        let is_back =
            said == Some(GitSaid::Dropped) || (said.is_none() && has_worked == Some(true));
        let is_known = away.is_all && (away.is_saved || is_back);
        let runs = self.runs.split_off(away.runs_before);
        for mut run in runs {
            let is_there = match (&run.place, &place) {
                (Some(run), Some(place)) => Some(run.checkout == place.checkout),
                _ => None,
            };
            // It ran without the changes, or without some of them, and they are
            // back.
            let is_known_part = is_back && away.is_known_part;
            let is_same = run.when.agent == away.changes.when.agent;
            let is_known = (is_known || is_known_part) && is_same;
            match is_there {
                Some(true) => {
                    run.is_on_undone |= is_known;
                    run.is_on_part |= !(is_known && is_known_part);
                }
                Some(false) => {}
                None => run.is_on_part = true,
            }
            self.runs.push(run);
        }
        // It stopped at a conflict.
        if !is_back && (said.is_some() || has_worked == Some(false)) {
            self.change(when, place, Kind::FromGit, shown);
        }
    }

    /// Changes that stay away. When it is not known which, that is a change
    /// like any other.
    fn leave_away(&mut self, away: Away) {
        if away.is_all {
            self.put_away.push(away.changes);
        } else {
            let PutAway { when, place, .. } = away.changes;
            let checkout = place.as_ref().map(|place| place.checkout.clone());
            self.change(when, place, Kind::FromGit, away.shown);
            if let Some(change) = self.changes.last_mut() {
                change.restored = checkout;
            }
        }
    }

    /// A tool of another server: `mcp__serena__replace_symbol_body`.
    fn tool_call(&mut self, event: &ActivityEvent, tool: &str, target: Option<&str>) {
        let name = tool.strip_prefix("mcp__");
        let Some((server, name)) = name.and_then(|name| name.split_once("__")) else {
            return;
        };
        let (server, parts) = (server.to_ascii_lowercase(), name_parts(name));
        let has = |words: &str| {
            let mut words = words.split(' ');
            words.any(|word| parts.iter().any(|part| part == word))
        };
        let changes = has(
            "write edit replace insert create delete remove rename move apply patch \
                           modify update append",
        );
        let is_of_files = has("file files symbol line lines code patch regex");
        let is_edit = changes && (is_of_files || has("text content body"));
        // It keeps files of its own.
        let mut services = "git drive docs notion slack mail artifact gist confluence".split(' ');
        let is_service = services.any(|service| server.contains(service));
        // In a worktree of its own.
        let is_apart = self.record.elsewhere.contains(&event.seq);
        if !is_edit || is_service || is_apart {
            return;
        }
        let when = self.when(event);
        let project = self.record.activity.project_path.as_deref().map(Path::new);
        match target.filter(|target| target.contains(['/', '.']) && !target.contains(' ')) {
            Some(path) => {
                let path = absolute_path(path, project, self.home);
                self.change_file(when, path, None, 0, tool.to_string());
            }
            None => {
                let here = self.places.look_up(self.places.here());
                let kind = match is_of_files {
                    true => Kind::Own,
                    false => Kind::Possible,
                };
                self.change(when, Some(here), kind, tool.to_string());
            }
        }
    }

    fn edit(&mut self, event: &ActivityEvent, edit: &Edit) {
        let when = self.when(event);
        if let Some(from) = &edit.moved_from {
            let removed = match self.are_tests_still(from, edit.path) {
                true => Removed::NoTest,
                false => self.removed(from, false),
            };
            self.change_file(when, from.clone(), Some(removed), 0, edit.shown.to_string());
        }
        let removed = edit.is_removal.then(|| self.removed(edit.path, false));
        let place = self.place_of(edit.path);
        // Whether it is in a temporary folder is not asked here: there can
        // be a checkout.
        let is_minor = needs_no_test(edit.path, Some(&place.checkout), self.home);
        if is_minor && !can_matter(edit.path, &place.checkout) {
            return;
        }
        self.versions.forget_copy(edit.path);
        if edit
            .sides
            .is_some_and(|sides| self.turns_around(when, edit.path, sides))
        {
            return;
        }
        let undoes = self.may_turn_around(when, edit.path, edit.parts);
        if self.seen.insert(edit.path.to_path_buf()) && edit.is_new {
            self.made.insert(edit.path.to_path_buf());
        }
        self.uncommitted.insert(place.checkout.clone());
        self.changes.push(Change {
            when,
            place: Some(place),
            path: Some(edit.path.to_path_buf()),
            by_tool: true,
            file: (!edit.no_test_needed).then_some(edit.file),
            kind: Kind::Own,
            removed,
            restored: None,
            is_new: self.made.contains(edit.path),
            skips: 0,
            shown: edit.shown.to_string(),
            adds_tests: edit.adds_tests,
            cuts_tests: edit.cuts_tests,
            is_minor,
            sides: edit.sides,
            parts: edit.parts,
            undoes,
            gone: Vec::new(),
            is_turned_by_edit: false,
        });
    }

    fn place_of(&self, path: &Path) -> Place {
        self.places.look_up(path.parent().unwrap_or(path))
    }

    /// What was at `path`, which is gone. `is_deep`: it can be a folder.
    fn removed(&self, path: &Path, is_deep: bool) -> Removed {
        let checkout = self.place_of(path).checkout;
        let is_made = |made: &PathBuf| made.starts_with(path);
        match holds_tests(path.strip_prefix(&checkout).unwrap_or(path)) {
            _ if self.made.contains(path) => Removed::NoTest,
            Some(true) => Removed::Tests,
            _ if self.made.iter().any(is_made) => Removed::NoTest,
            // `rm -r src/login`
            Some(false) if !is_deep || path.extension().is_some() => Removed::NoTest,
            _ => Removed::MaybeTests,
        }
    }

    /// Whether tests at `path` still run after `mv` put them at `to`.
    fn are_tests_still(&self, path: &Path, to: &Path) -> bool {
        let name = path.file_name().filter(|_| to.extension().is_none());
        let to = name.map_or_else(|| to.to_path_buf(), |name| to.join(name));
        let checkout = self.place_of(path).checkout;
        let tests = |path: &Path| holds_tests(path.strip_prefix(&checkout).unwrap_or(path));
        self.place_of(&to).checkout == checkout
            && match tests(path) {
                Some(true) => tests(&to) == Some(true),
                Some(false) => true,
                None => tests(&to) != Some(false),
            }
    }

    /// A command made the file at `path`, or wrote it whole.
    fn write_file(&mut self, when: When, path: PathBuf, shown: String) {
        // Without one it can be a folder that was there: `cp a.ts src`.
        if path.extension().is_some() && !self.seen.contains(&path) {
            self.made.insert(path.clone());
        }
        let adds_tests = holds_tests(&path) == Some(true);
        if let Some(change) = self.change_file(when, path, None, 0, shown) {
            change.adds_tests = adds_tests;
        }
    }

    /// git put another version of the file or folder at `path` there.
    fn change_from_git(&mut self, when: When, path: PathBuf, shown: String) {
        let is_file = path.extension().is_some();
        let place = self.place_at(&path);
        self.versions.forget_copy(&path);
        self.change(when, Some(place), Kind::FromGit, shown);
        if let Some(change) = self.changes.last_mut() {
            change.path = is_file.then(|| path.clone());
            change.restored = Some(path);
        }
    }

    /// A change of the file at `path` by a command. `None`: it is none that
    /// can matter to the tests.
    fn change_file(
        &mut self,
        when: When,
        path: PathBuf,
        removed: Option<Removed>,
        skips: i32,
        shown: String,
    ) -> Option<&mut Change> {
        self.seen.insert(path.clone());
        self.versions.forget_copy(&path);
        let place = self.place_of(&path);
        let checkout = place.checkout.as_path();
        let is_minor = needs_no_test(&path, Some(checkout), self.home);
        if is_made_by_a_build(&path, checkout) || (is_minor && !can_matter(&path, checkout)) {
            return None;
        }
        self.uncommitted.insert(place.checkout.clone());
        self.changes.push(Change {
            when,
            place: Some(place),
            is_new: self.made.contains(&path),
            path: Some(path),
            by_tool: false,
            file: None,
            kind: Kind::Own,
            removed,
            restored: None,
            skips,
            shown,
            adds_tests: false,
            cuts_tests: false,
            is_minor,
            sides: None,
            parts: None,
            undoes: None,
            gone: Vec::new(),
            is_turned_by_edit: false,
        });
        self.changes.last_mut()
    }

    /// A change of files that the record does not name.
    fn change(&mut self, when: When, place: Option<Place>, kind: Kind, shown: String) {
        if let (Some(place), Kind::Own) = (&place, kind) {
            self.uncommitted.insert(place.checkout.clone());
        }
        self.changes.push(Change {
            when,
            place,
            path: None,
            by_tool: false,
            file: None,
            kind,
            removed: None,
            restored: None,
            is_new: false,
            skips: 0,
            shown,
            adds_tests: false,
            cuts_tests: false,
            is_minor: false,
            sides: None,
            parts: None,
            undoes: None,
            gone: Vec::new(),
            is_turned_by_edit: false,
        });
    }

    /// Leaves out what the session made and took away again, when nothing
    /// ran on it in between that can miss it: `cat > /tmp/try.py`, `rm`.
    fn forget_what_came_and_went(&mut self) {
        let mut last: HashMap<&Path, &Change> = HashMap::new();
        for change in &self.changes {
            if let Some(path) = &change.path {
                last.insert(path, change);
            }
        }
        let is_gone = |change: &&Change| {
            let path = change.path.as_deref().unwrap_or(Path::new(""));
            let of_it = |other: &&Change| other.path.as_deref() == Some(path);
            let made = self.changes.iter().find(of_it).map(|first| first.when);
            let mut runs = self.runs.iter();
            let was_there = runs.any(|run| {
                let is_between = |made: When| run.when.order() > made.order();
                made.is_some_and(is_between) && run.when.order() < change.when.order()
            });
            // No other file can need a test, or what is no code.
            let is_needed = is_code(path) && holds_tests(path) != Some(true);
            change.is_new && change.removed.is_some() && !(was_there && is_needed)
        };
        let gone = last.values().copied().filter(is_gone);
        let gone: HashSet<PathBuf> = gone.filter_map(|change| change.path.clone()).collect();
        self.changes.retain(|change| {
            let path = change.path.as_ref();
            !path.is_some_and(|path| gone.contains(path))
        });
    }

    fn finish(mut self) -> Work {
        for (_, away) in std::mem::take(&mut self.away) {
            for away in away {
                self.leave_away(away);
            }
        }
        self.changes.sort_by_key(|change| change.when.order());
        self.leave_out_what_is_undone();
        self.forget_what_came_and_went();
        let checkouts = self.worked_on();
        let arrivals = self.arrivals(&checkouts);
        let arrival = |place: &Option<Place>| arrivals.get(&place.as_ref()?.checkout);
        let is_since =
            |when: When, at: Option<(u32, usize)>| at.is_some_and(|at| when.order() >= at);
        // The checkout of `place`, when it is none of `checkouts`.
        let apart = |place: &Option<Place>| {
            let checkout = place.as_ref().map(|place| place.checkout.clone());
            checkout.filter(|checkout| !checkouts.contains(checkout))
        };
        let is_dropped = |when: When, place: &Option<Place>| {
            let dropped = apart(place).and_then(|checkout| self.dropped.get(&checkout));
            dropped.is_some_and(|at| at.order() > when.order())
        };
        // Whether `change`, in none of `checkouts`, can be a part of the work
        // that no test was about: code in a worktree of the session, or in a
        // folder that is gone and can have been a checkout.
        let is_tested = |change: &Change| {
            let mut latest_first = self.runs.iter().rev();
            latest_first.any(|run| {
                run.has_passed()
                    && run.when.order() > change.when.order()
                    && gap(run, change, change.when, &self.runs, &self.places).is_none()
            })
        };
        let is_untested = |change: &Change| {
            let can_be = |checkout: PathBuf| {
                self.places.is_made(&checkout) || self.places.is_unknown(&checkout)
            };
            apart(&change.place).is_some_and(can_be)
                && change.is_of_code()
                && change.removed.is_none()
                && !is_tested(change)
        };
        // The runs that failed there, and that a later one there shows to pass.
        let is_fixed = |(at, run): &(usize, &Ran)| {
            let is_later_pass = |later: &Ran| {
                later.has_passed()
                    && apart(&later.place) == apart(&run.place)
                    && later.scope.rerun_of(&run.scope) == Relation::Covers
            };
            run.result == Some(RunResult::Failed)
                && apart(&run.place).is_some()
                && self.runs[at + 1..].iter().any(is_later_pass)
        };
        let runs = self.runs.iter().enumerate().filter(is_fixed);
        let fixed: HashSet<(u32, usize)> = runs.map(|(_, run)| run.when.order()).collect();
        // Whether something at `place` is about the work. What ran around one of
        // the checkouts is about that one, and around several of no known one.
        let is_kept = |place: &mut Option<Place>| match place {
            Some(at) if !checkouts.contains(&at.checkout) => {
                let inside = |checkout: &&PathBuf| self.places.is_around(at, checkout);
                let inside: Vec<_> = checkouts.iter().filter(inside).cloned().collect();
                let is_about = !inside.is_empty();
                let only = <[PathBuf; 1]>::try_from(inside).ok();
                *place = only.map(|[checkout]| Place {
                    folder: at.folder.clone(),
                    checkout,
                });
                is_about
            }
            _ => true,
        };
        let is_about = |change: &mut Change| {
            if is_dropped(change.when, &change.place) {
                return false;
            }
            let arrival = arrival(&change.place);
            if arrival.is_some_and(|arrival| is_since(change.when, arrival.sure)) {
                // What the tests ran on is there as it was.
                return change.kind != Kind::Merged { as_is: true };
            }
            if is_untested(change) {
                // It is not known of which project the tests are.
                change.skips = 0;
                return true;
            }
            is_kept(&mut change.place)
        };
        self.changes.retain_mut(is_about);
        self.turned.retain_mut(is_about);
        self.put_away.retain_mut(|away| is_kept(&mut away.place));
        let mut tests_elsewhere = false;
        let mut failed_elsewhere = None;
        self.runs.retain_mut(|run| {
            let arrival = arrival(&run.place);
            let is_sure = arrival.is_some_and(|arrival| is_since(run.when, arrival.sure));
            run.is_after_arrival =
                is_sure || arrival.is_some_and(|arrival| is_since(run.when, arrival.possible));
            run.is_on_part |= run.is_after_arrival && !is_sure;
            let is_kept = run.is_after_arrival || is_kept(&mut run.place);
            tests_elsewhere |= run.has_tested() && (!is_kept || run.is_on_part);
            let is_fixed = fixed.contains(&run.when.order());
            if !is_kept && run.is_test() && run.result == Some(RunResult::Failed) && !is_fixed {
                failed_elsewhere = Some((run.when, run.command));
            }
            is_kept
        });
        self.look_at_unread();
        let work = Work {
            shown: std::mem::take(&mut self.shown).sorted(),
            runs: self.runs,
            standings: Vec::new(),
            changes: self.changes,
            turned: self.turned,
            put_away: self.put_away,
            tests_elsewhere,
            in_part: HashSet::new(),
            failed_elsewhere,
            unseen: self.unseen,
            restored: self.restored,
            places: self.places,
        };
        work.settle_undone().with_doubtful_runs().compare()
    }

    /// When the work, which was done in `checkouts`, came to others.
    fn arrivals(&self, checkouts: &HashSet<PathBuf>) -> HashMap<PathBuf, Arrival> {
        let mut arrivals: HashMap<PathBuf, Arrival> = HashMap::new();
        let mut has_work = false;
        for change in &self.changes {
            let Some(Place { checkout, .. }) = &change.place else {
                continue;
            };
            if checkouts.contains(checkout) {
                has_work |= change.kind == Kind::Own;
                continue;
            }
            let is_sure = match change.kind {
                Kind::Merged { .. } if has_work => true,
                // An older version is checked out to see how the tests did.
                Kind::FromGit if has_work && !self.places.is_for_trying(checkout) => false,
                _ => continue,
            };
            let arrival = arrivals.entry(checkout.clone()).or_default();
            let at = match is_sure {
                true => &mut arrival.sure,
                false => &mut arrival.possible,
            };
            at.get_or_insert(change.when.order());
        }
        arrivals
    }

    /// The checkouts that the session worked on: where it wrote files, and
    /// if nothing ran there, also where something did. A subagent's own
    /// worktree is not among them.
    fn worked_on(&self) -> HashSet<PathBuf> {
        let here = self.places.here();
        // What a subagent did in a worktree of its own.
        let is_apart = |seq: u32, checkout: &Path| {
            let folder = self.record.folders.get(&seq);
            let own = folder.map(|folder| self.places.look_up(folder).checkout);
            self.record.elsewhere.contains(&seq) && own.is_none_or(|own| own == checkout)
        };
        let of = |when: &When, place: &Option<Place>| {
            let checkout = place.as_ref().map(|place| place.checkout.clone());
            checkout.filter(|checkout| !is_apart(when.seq, checkout))
        };
        let runs = self.runs.iter();
        let ran: HashSet<PathBuf> = runs.filter_map(|run| of(&run.when, &run.place)).collect();
        let written = |is_one: &dyn Fn(&Change, &Path) -> bool| -> HashSet<PathBuf> {
            let changes = self.changes.iter();
            changes
                .filter(|change| change.kind == Kind::Own)
                .filter_map(|change| Some((change, of(&change.when, &change.place)?)))
                .filter(|(change, checkout)| is_one(change, checkout))
                .map(|(_, checkout)| checkout)
                .collect()
        };
        // Code that a command wrote in another repository.
        let is_work = |change: &Change, checkout: &Path| {
            let is_tried = self.places.is_for_trying(checkout);
            change.is_of_code() && self.places.is_repository(checkout) && !is_tried
        };
        let mut found = written(&|change, checkout| {
            change.file.is_some() || checkout == here || is_work(change, checkout)
        });
        if found.is_empty() {
            let is_tried = |checkout: &Path| self.places.is_for_trying(checkout);
            found = written(&|_, checkout| ran.contains(checkout) && !is_tried(checkout));
        }
        if found.is_empty() {
            found = written(&|_, checkout| ran.contains(checkout));
        }
        if found.is_empty() {
            let is_made = |checkout: &Path| self.places.is_made(checkout);
            found = written(&|change, checkout| change.is_of_code() && is_made(checkout));
        }
        let is_around = |run: &Ran| {
            let place = run.place.as_ref();
            place.is_some_and(|place| found.iter().any(|work| self.places.is_around(place, work)))
        };
        if found.is_disjoint(&ran) && !self.runs.iter().any(is_around) {
            if ran.is_empty() || ran.contains(here) {
                found.insert(here.to_path_buf());
            } else {
                found.extend(ran);
            }
        }
        found
    }
}

/// See [`Work::gap`]. `runs`: all of them.
fn gap(run: &Ran, change: &Change, when: When, runs: &[Ran], places: &Places) -> Option<Gap> {
    let is_there = |run: &Ran| run.place.as_ref().is_some_and(|place| change.is_in(place));
    let path = change.path.as_deref();
    if path.is_some_and(|path| !run.knows(path)) {
        return Some(Gap::Language);
    }
    if !is_there(run) {
        return Some(Gap::Folder);
    }
    let is_test_of_it = |other: &Ran| {
        let knows = path.map_or_else(|| is_there(other), |path| other.knows(path));
        other.is_test() && other.result.is_some() && knows
    };
    if !run.is_test() && runs.iter().any(is_test_of_it) {
        return Some(Gap::Language);
    }
    // Tests of one folder can depend on a setting in another.
    let code = path.filter(|path| language_of(path).is_some());
    if change.place.is_some() && code.is_some_and(|path| !run.scope.is_around(path)) {
        return Some(Gap::Folder);
    }
    let folder = path.and_then(Path::parent);
    let package = match folder.map(|folder| places.manifest(folder)) {
        Some(Manifest::Package(name)) => Some(name),
        _ => None,
    };
    if let Some(part) = run.scope.part_for(path, package.as_deref()) {
        let is_test = run.is_test();
        return Some(Gap::Part { part, is_test });
    }
    let is_built = run.built.is_some_and(|built| !can_miss(built, when));
    run.scope.old.filter(|_| !is_built).map(Gap::Old)
}

/// What came of `run`; `None` when nothing ran.
fn result(run: &EachRun) -> Option<RunResult> {
    match run.went {
        Went::Passed(_) => Some(RunResult::Passed),
        Went::Failed(_) => Some(RunResult::Failed),
        Went::Unknown(..) => Some(RunResult::Unknown),
        Went::NoTests(..) | Went::NotRun { .. } => None,
    }
}

/// How many tests the texts `replaced` turn off in the file at `path`.
fn skips(path: &Path, replaced: &[(String, String)]) -> i32 {
    lines_of(path, replaced).skips()
}

/// Whether the texts `replaced` had other tests put in their place, or more.
fn adds_tests(path: &Path, replaced: &[(String, String)]) -> bool {
    is_test_path(&path.to_string_lossy()) && !lines_of(path, replaced).moved().1.is_empty()
}

/// Whether a command took tests out of the file at `path`, or can have.
/// `cuts`: see [`Act::cuts`].
fn cuts_tests(path: &Path, replaced: &[(String, String)], cuts: bool) -> bool {
    let has_fewer = || {
        let (gone, new) = lines_of(path, replaced).moved();
        gone.len() > new.len()
    };
    is_test_path(&path.to_string_lossy()) && (cuts || has_fewer())
}

fn lines_of(path: &Path, replaced: &[(String, String)]) -> EditedLines {
    let mut lines = EditedLines::of(&path.to_string_lossy());
    for (old, new) in replaced {
        lines.replace(old, new);
    }
    lines
}

/// Whether the tests can depend on the file at `path`, though it needs no run
/// of them: `.env`, `src/prompts/system.md`. After a change of it, that they
/// passed before is not all there is to know, but it is no flag.
fn can_matter(path: &Path, checkout: &Path) -> bool {
    let is_prompt = |part: &str| matches!(part, "prompt" | "prompts");
    let is_apart = |part: &str| part.starts_with('.') || matches!(part, "doc" | "docs" | "notes");
    let inner = path.strip_prefix(checkout).unwrap_or(path);
    let mut parts: Vec<&str> = inner.iter().filter_map(OsStr::to_str).collect();
    let name = parts.pop().unwrap_or_default();
    let is_env = name == ".env" || name.starts_with(".env.");
    (is_env && !is_example(name))
        || (parts.iter().any(|part| is_prompt(part)) && !parts.iter().any(|part| is_apart(part)))
}

/// Whether the file at `path` is code, by its ending.
pub(super) fn is_code(path: &Path) -> bool {
    /// Besides those of [`language_of`].
    const CODE: &[&str] = &[
        "java", "kt", "kts", "scala", "groovy", "ex", "exs", "erl", "clj", "cljs", "hs", "ml",
        "lua", "pl", "t", "r", "jl", "c", "cc", "cpp", "cxx", "h", "hpp", "m", "mm", "sh", "bash",
        "bats", "feature",
    ];
    language_of(path).is_some() || extension(path).is_some_and(|end| CODE.contains(&end))
}

fn extension(path: &Path) -> Option<&str> {
    path.extension().and_then(OsStr::to_str)
}

/// Whether the file or folder at `path` holds tests. `None`: it is not known.
fn holds_tests(path: &Path) -> Option<bool> {
    const FOLDERS: &[&str] = &["test", "tests", "__tests__", "spec", "specs", "e2e"];
    /// Where the files are that tests read or use.
    const HELPERS: &[&str] = &[
        "__fixtures__",
        "__mocks__",
        "assets",
        "common",
        "data",
        "factories",
        "fakes",
        "fixture",
        "fixtures",
        "helper",
        "helpers",
        "mocks",
        "resources",
        "stubs",
        "support",
        "testdata",
        "util",
        "utils",
    ];
    /// Files that the tests of a folder share.
    const SHARED: &[&str] = &[
        "__init__",
        "conftest",
        "config",
        "constants",
        "factory",
        "fixtures",
        "helper",
        "helpers",
        "index",
        "main",
        "mocks",
        "mod",
        "package",
        "setup",
        "support",
        "teardown",
        "types",
        "util",
        "utils",
    ];
    /// Languages whose tests have a name that says so.
    const NAMED: &[&str] = &[
        "py", "go", "rb", "php", "ex", "exs", "java", "kt", "scala", "groovy", "cs", "dart",
    ];
    let name = path.file_name()?.to_str()?;
    if FOLDERS.contains(&name) {
        return Some(true);
    }
    if !is_test_path(&path.to_string_lossy()) {
        return Some(false);
    }
    if !is_code(path) {
        // A snapshot, or a folder with either.
        let is_data = path
            .extension()
            .is_some_and(|extension| extension != "snap");
        return is_data.then_some(false);
    }
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let folders = path.parent().into_iter().flat_map(Path::components);
    let mut folders = folders.filter_map(|folder| folder.as_os_str().to_str());
    if folders.any(|folder| HELPERS.contains(&folder)) {
        return Some(false);
    }
    if is_name_of_tests(stem) {
        return Some(true);
    }
    let parts = name_parts(stem);
    let is_shared = parts.iter().any(|part| SHARED.contains(&part.as_str()));
    Some(!is_shared && !NAMED.contains(&extension))
}

/// `a.test`, `test_a`, `a_spec`, `LoginTest`
fn is_name_of_tests(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    let ends = [
        ".test", ".spec", ".cy", "_test", "_tests", "_spec", "-test", "-spec",
    ];
    lower.starts_with("test_")
        || lower.starts_with("test-")
        || ends.iter().any(|end| lower.ends_with(end))
        || ["Test", "Tests", "TestCase", "Spec", "IT"]
            .iter()
            .any(|end| stem.ends_with(end))
        || stem
            .strip_prefix("Test")
            .is_some_and(|rest| rest.starts_with(char::is_uppercase))
}

/// What git said in the output of one command, in order.
struct Said(Vec<GitSaid>);

impl Said {
    fn count(&self, lines: &[GitSaid]) -> usize {
        self.0.iter().filter(|said| lines.contains(said)).count()
    }

    /// The next of `lines`, which is then read.
    fn next(&mut self, lines: &[GitSaid]) -> Option<GitSaid> {
        let at = self.0.iter().position(|said| lines.contains(said))?;
        Some(self.0.remove(at))
    }
}

/// Whether a build, an install or a test run makes the file or folder at
/// `path` of `checkout`: tests do not read it.
pub(super) fn is_made_by_a_build(path: &Path, checkout: &Path) -> bool {
    const NAMES: &[&str] = &[
        ".DS_Store",
        ".cache",
        ".coverage",
        ".gradle",
        ".hypothesis",
        ".mypy_cache",
        ".next",
        ".nyc_output",
        ".pytest_cache",
        ".ruff_cache",
        ".svelte-kit",
        ".turbo",
        ".venv",
        "__pycache__",
        "coverage",
        "dist",
        "htmlcov",
        "logs",
        "node_modules",
        "playwright-report",
        "screenshots",
        "target",
        "temp",
        "test-results",
        "tmp",
        "venv",
    ];
    /// `rm -rf build`. Of a file in it that is not known: some have code
    /// there.
    const FOLDERS: &[&str] = &[".build", "build", "out"];
    const ENDS: &[&str] = &[
        "bak",
        "egg-info",
        "log",
        "orig",
        "pid",
        "pyc",
        "swp",
        "tmp",
        "tsbuildinfo",
    ];
    const MEDIA: &[&str] = &[
        "db", "gif", "gz", "jpeg", "jpg", "mp4", "pdf", "png", "sqlite", "sqlite3", "tgz", "webm",
        "webp", "zip",
    ];
    let inner = path.strip_prefix(checkout).unwrap_or(path);
    let is_one = |names: &[&str], name: Option<&OsStr>| {
        name.is_some_and(|name| names.iter().any(|one| name == *one))
    };
    let mut parts = inner.components();
    parts.any(|part| is_one(NAMES, Some(part.as_os_str())))
        || is_one(FOLDERS, inner.file_name())
        || is_one(ENDS, inner.extension())
        // Tests can compare with a picture that is there for them.
        || (is_one(MEDIA, inner.extension()) && !is_test_path(&inner.to_string_lossy()))
}
