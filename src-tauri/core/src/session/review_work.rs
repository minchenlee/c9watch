//! What the record shows about the tests of the work, for the review card
//! ([`super::review`]).
//!
//! The card says that the tests passed only when the record shows it. A last
//! run that passed is not enough:
//!
//! - It ran on the work. A run in another checkout (`cd ../base && npm
//!   test`), or while the changes were put away (`git stash`), tells how the
//!   tests do without them, and is left out. The work can come to another
//!   checkout ([`Arrival`]).
//! - No run before it failed, unless a later one ran the same tests and
//!   passed ([`Scope::rerun_of`]).
//! - After each file that was edited, a run passed that is about it: in its
//!   folder or above, in its language, and of all tests there
//!   ([`Scope::part_for`]).
//! - No command after it changed files, or can have
//!   ([`super::shell_edits`]).
//! - The tests that failed are still there: no command took them away
//!   ([`Work::removed_tests`]).
//!
//! Code that was broken on purpose and put back is as it was before, and the
//! runs between say nothing about the work ([`undone`]).
//!
//! When the record leaves one of these open, the card says which
//! ([`Tested::Not`]). That is no flag: a flag is for what the record shows.

use super::activity::{ActivityDetail, ActivityEvent, ActivityStatus};
use super::git_output::GitSaid;
use super::review::{absolute_path, is_test_path, needs_no_test, CheckKind, RunResult, Tested};
use super::review_places::{Manifest, Place, Places};
use super::review_runners::{commands_in, name_parts};
use super::review_runs::{EachRun, RunOutcome, Went};
use super::review_scope::{language_of, Part, Relation, Scope};
use super::review_shown::{is_from_code, ShownChanges};
use super::review_subagents::Record;
use super::shell_edits::{acts, Act, Does};
use super::skipped_tests::EditedLines;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use undone::{has_worked, is_skipped, is_sure, Doubt, Versions};

#[path = "review_undone.rs"]
mod undone;

/// A command on the card.
pub(super) struct Command<'a> {
    pub event: &'a ActivityEvent,
    /// As recorded.
    pub text: Option<&'a str>,
    /// When it is a test run or a check, and it ended.
    pub outcome: Option<RunOutcome>,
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
}

/// What ran on the work, and what changed it.
pub(super) struct Work {
    /// In the order they started.
    runs: Vec<Ran>,
    /// How each of them stands at the end, when it did not pass.
    standings: Vec<Option<Stands>>,
    changes: Vec<Change>,
    /// The changes were put away and not brought back.
    is_put_away: bool,
    /// Tests ran on something else: see the head of this module.
    pub tests_elsewhere: bool,
    pub shown: ShownChanges,
    /// The commands of which a run is left out for that.
    in_part: HashSet<usize>,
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
    run: EachRun,
    /// `None`: it ran no test.
    result: Option<RunResult>,
    scope: Scope,
    /// `None`: not known.
    place: Option<Place>,
    /// It is not known whether it ran on all the changes: some were put away,
    /// or the work can have come to this checkout and not all of it.
    is_on_part: bool,
    /// It ran in a checkout that the work came to, or can have.
    is_after_arrival: bool,
    /// Something was there that was put back since, or was not there that was
    /// done again: see [`undone`].
    is_on_undone: bool,
}

impl Ran {
    /// Whether it is known that it ran on the work, with all the changes.
    fn is_on_work(&self) -> bool {
        self.place.is_some() && !self.is_on_part
    }

    fn is_test(&self) -> bool {
        self.scope.kind == CheckKind::Test
    }

    /// Whether every run after both says the same of the two.
    fn is_like(&self, other: &Self) -> bool {
        self.scope == other.scope
            && self.when.agent == other.when.agent
            && self.is_after_arrival == other.is_after_arrival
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

struct Change {
    when: When,
    /// `None`: not known.
    place: Option<Place>,
    /// The file; `None`: files that the record does not name.
    path: Option<PathBuf>,
    /// The index of the file on the card, for an edit tool.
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
    /// The two texts of an edit tool ([`Edit::sides`]).
    sides: Option<(u64, u64)>,
    /// The texts that a command put in the place of others, and those.
    replaced: Option<(u64, u64)>,
    /// From when it was undone, and until when, if it was done again.
    gone: Vec<(When, Option<When>)>,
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
            seen: HashSet::new(),
            made: HashSet::new(),
            away: HashMap::new(),
            put_away: Vec::new(),
            versions: Versions::default(),
            doubts: Vec::new(),
            in_part: HashSet::new(),
            tests_elsewhere: false,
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
                } if *status != Some(ActivityStatus::Error) => {
                    reader.tool_call(event, tool, target.as_deref());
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
        self.changes.iter().any(is_own)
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

    /// The files on the card that were edited after the runs of the command
    /// with this index, or while they ran.
    pub fn edited_after(&self, command: usize) -> Vec<usize> {
        let Some(run) = self.runs.iter().rfind(|run| run.command == command) else {
            return Vec::new();
        };
        let changes = self.changes.iter();
        let mut files: Vec<usize> = changes
            .filter(|change| change.when.is_after(run.when))
            .filter_map(|change| change.file)
            .collect();
        files.sort_unstable();
        files.dedup();
        files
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
        self.is_put_away.then(|| why.to_string())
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
            // Some of the changes were put away.
            return Some(if at > last.last {
                format!("one after it failed (`{failed}`), and the record does not show on which changes")
            } else {
                format!(
                    "an earlier one failed (`{failed}`), and no later run shows that it passes now"
                )
            });
        }
        if let Some((_, run)) = open(true, RunResult::Unknown) {
            let unknown = shown(run.command);
            return Some(format!(
                "the result of another one is not known (`{unknown}`)"
            ));
        }
        let (_, run) = open(false, RunResult::Failed)?;
        let failed = shown(run.command);
        Some(format!(
            "a check failed (`{failed}`), and no later run shows that it passes now"
        ))
    }

    /// Whether tests were failing at this place in the record: a run before it
    /// failed, and none between them can have run the same tests since.
    pub fn is_failing_at(&self, place: (u32, usize)) -> bool {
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
                && !run.is_on_part
                && !(at + 1..before).any(can_pass)
        })
    }

    /// What was taken away while tests were failing, and not brought back,
    /// with whether that is known to be tests of the project.
    fn taken(&self) -> impl Iterator<Item = (&Change, bool)> {
        let changes = self.changes.iter().enumerate();
        changes.filter_map(|(at, change)| {
            let is_sure = match change.removed? {
                Removed::NoTest => return None,
                Removed::MaybeTests => false,
                Removed::Tests | Removed::Emptied => true,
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
                    None => other.path.as_ref() == Some(path) && other.removed.is_none(),
                };
                later().any(is_it) || self.are_elsewhere(path, true)
            });
            let can_be_back = later().any(|other| other.kind == Kind::FromGit && is_there(other))
                || change
                    .path
                    .as_ref()
                    .is_some_and(|path| self.are_elsewhere(path, false));
            let is_taken = !is_back && self.is_failing_at(change.when.order());
            is_taken.then_some((change, is_sure && !can_be_back))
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
        Some(format!(
            "`{shown}` ran after a failed one and may have removed tests"
        ))
    }

    /// The runs that passed on the work, the latest first.
    fn passes(&self) -> impl Iterator<Item = &Ran> {
        let latest_first = self.runs.iter().rev();
        latest_first.filter(|run| run.is_on_work() && run.result == Some(RunResult::Passed))
    }

    /// Something that changed files, or can have, and no run that passed after
    /// it is about them. `last`: the last run.
    fn why_open(&self, last: &Ran) -> Option<String> {
        let mut seen = HashSet::new();
        // Of the changes of one file, the last one.
        let open = self.changes.iter().rev().filter(|change| {
            let path = change.path.as_ref();
            path.is_none_or(|path| seen.insert(path)) && !self.is_tested(change)
        });
        // First what came after the last run, and first what is sure.
        let change = open.min_by_key(|change| (!change.when.is_after(last.when), change.kind))?;
        let shown = &change.shown;
        let is_command = change.file.is_none();
        if is_command && change.when.is_after(last.when) {
            return Some(if change.kind == Kind::Possible {
                format!("`{shown}` ran after it and may have changed files")
            } else {
                format!("`{shown}` changed files after it")
            });
        }
        let what = if is_command {
            format!("`{shown}` ran")
        } else {
            format!("`{shown}` was edited")
        };
        let passes = self.passes().filter(|run| self.is_after_all(run, change));
        let gap = passes.filter_map(|run| self.gap(run, change)).max();
        let language = change.path.as_deref().and_then(language_of);
        Some(match (gap, language) {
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
            (Some(Gap::Language), Some(language)) => {
                format!("the record shows no {language} tests after {what}")
            }
            _ => format!("not in the folder where {what}"),
        })
    }

    /// Whether a run passed after `change` that is about it.
    fn is_tested(&self, change: &Change) -> bool {
        let mut passes = self.passes();
        passes.any(|run| self.is_after_all(run, change) && self.gap(run, change).is_none())
    }

    /// Whether `run` came after `change`, and after all else that can have
    /// changed the same file.
    fn is_after_all(&self, run: &Ran, change: &Change) -> bool {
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
        let is_after = |change: &Change| change.when.is_after(run.when);
        let mut others = self.changes.iter();
        !is_after(change) && !others.any(|other| is_after(other) && touches(other))
    }

    /// Why `run` does not show that the work is right with `change`; `None`
    /// when it does. A check is enough only for what no test is about.
    fn gap(&self, run: &Ran, change: &Change) -> Option<Gap> {
        let is_there = |run: &Ran| run.place.as_ref().is_some_and(|place| change.is_in(place));
        let path = change.path.as_deref();
        if path.is_some_and(|path| !run.scope.knows(path)) {
            return Some(Gap::Language);
        }
        if !is_there(run) {
            return Some(Gap::Folder);
        }
        let is_test_of_it = |other: &Ran| {
            let knows = path.map_or_else(|| is_there(other), |path| other.scope.knows(path));
            other.is_test() && other.result.is_some() && knows
        };
        if !run.is_test() && self.runs.iter().any(is_test_of_it) {
            return Some(Gap::Language);
        }
        // Tests of one folder can depend on a setting in another.
        let code = path.filter(|path| language_of(path).is_some());
        if change.place.is_some() && code.is_some_and(|path| !run.scope.is_around(path)) {
            return Some(Gap::Folder);
        }
        let folder = path.and_then(Path::parent);
        let package = match folder.map(|folder| self.places.manifest(folder)) {
            Some(Manifest::Package(name)) => Some(name),
            _ => None,
        };
        let part = run.scope.part_for(path, package.as_deref())?;
        let is_test = run.is_test();
        Some(Gap::Part { part, is_test })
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
        let mut best = Stands::NotRunAgain;
        for (next, other) in self.runs.iter().enumerate().skip(at + 1) {
            let Some(result) = other.result else {
                continue;
            };
            let relation = self.relation(at, scope, next);
            let relation = match other.when.follows(self.runs[at].when) {
                Some(false) => continue,
                Some(true) => relation,
                None => relation.min(Relation::Maybe),
            };
            let stands = match (result, relation) {
                (_, Relation::Other) => continue,
                (RunResult::Failed, Relation::Covers) => match self.standings[next] {
                    Some(Stands::Fixed(by)) => Stands::Fixed(by),
                    _ => Stands::Repeated,
                },
                (RunResult::Failed, _) => continue,
                (RunResult::Passed, Relation::Covers) if other.is_on_work() => Stands::Fixed(next),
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
            let after = self.standings[next].filter(|_| other.is_like(&self.runs[at]));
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
        match (&run.place, &other.place) {
            // The same tests in another checkout, on the work too.
            (Some(own), Some(place))
                if own.checkout != place.checkout
                    && (run.is_after_arrival || other.is_after_arrival) =>
            {
                let moved = other.scope.moved(&place.checkout, &own.checkout);
                let relation = moved.rerun_of(scope);
                // The branch that was merged can be another one.
                match other.is_after_arrival {
                    true => relation.min(Relation::Maybe),
                    false => relation,
                }
            }
            _ => other.scope.rerun_of(scope),
        }
    }
}

impl Change {
    /// Whether it changed files in the checkout of `place`, as far as is
    /// known.
    fn is_in(&self, place: &Place) -> bool {
        let own = self.place.as_ref();
        own.is_none_or(|own| own.checkout == place.checkout)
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
    /// The files that changed so far, and those among them that the session
    /// made.
    seen: HashSet<PathBuf>,
    made: HashSet<PathBuf>,
    /// By checkout, the last one last.
    away: HashMap<Option<PathBuf>, Vec<Away>>,
    /// Where changes were put away and not brought back.
    put_away: Vec<Option<Place>>,
    versions: Versions,
    doubts: Vec<Doubt>,
    in_part: HashSet<usize>,
    tests_elsewhere: bool,
    restored: i64,
    shown: ShownChanges,
    /// When the last call was made that was not one of its code: see
    /// [`is_from_code`].
    code_from: i64,
}

/// Changes that `git stash` put away.
struct Away {
    when: When,
    place: Option<Place>,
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

        let of_command = self.when(command.event);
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
            let is_ok_there = is_ok.filter(|_| !in_background);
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
                    self.runs.extend(run.zip(scope).map(|(run, scope)| Ran {
                        when: ended,
                        command: at,
                        result: result(run, runs),
                        run: run.clone(),
                        scope,
                        place,
                        is_on_part: false,
                        is_after_arrival: false,
                        is_on_undone: false,
                    }));
                }
                Does::Edit(paths) if paths.is_empty() => {
                    self.change(ended, place, Kind::Own, shown);
                }
                Does::Edit(paths) => {
                    let replaced = sides_of(&act.replaced);
                    for path in paths {
                        let skips = skips(&path, &act.replaced);
                        if let Some(replaced) = replaced {
                            self.may_turn_around(when, &path, replaced);
                        }
                        self.change_file(ended, path, None, skips, shown.clone());
                        if let Some(change) = self.changes.last_mut() {
                            change.replaced = replaced;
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
                    for path in paths.into_iter().filter(|path| !is_missing(path)) {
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
                    self.away.entry(checkout).or_default().push(Away {
                        when,
                        place,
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
            }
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
            if is_there == Some(true) && is_known && run.when.agent == away.when.agent {
                self.tests_elsewhere |= run.has_tested();
                self.in_part.insert(run.command);
                continue;
            }
            // It ran without some of the changes, and they are back.
            let is_known = is_back && away.is_known_part && run.when.agent == away.when.agent;
            match is_there {
                Some(true) if is_known => run.is_on_undone = true,
                Some(false) => {}
                _ => run.is_on_part = true,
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
            self.put_away.push(away.place);
        } else {
            self.change(away.when, away.place, Kind::FromGit, away.shown);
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
        let is_edit = has(
            "write edit replace insert create delete remove rename move apply patch \
                           modify update append",
        ) && has("file files symbol line lines code text content body patch regex");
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
                self.change(when, Some(here), Kind::Possible, tool.to_string());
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
        if needs_no_test(edit.path, Some(&place.checkout), self.home) {
            return;
        }
        self.versions.forget_copy(edit.path);
        if edit
            .sides
            .is_some_and(|sides| self.turns_around(when, edit.path, sides))
        {
            return;
        }
        if self.seen.insert(edit.path.to_path_buf()) && edit.is_new {
            self.made.insert(edit.path.to_path_buf());
        }
        self.uncommitted.insert(place.checkout.clone());
        self.changes.push(Change {
            when,
            place: Some(place),
            path: Some(edit.path.to_path_buf()),
            file: (!edit.no_test_needed).then_some(edit.file),
            kind: Kind::Own,
            removed,
            restored: None,
            is_new: self.made.contains(edit.path),
            skips: 0,
            shown: edit.shown.to_string(),
            sides: edit.sides,
            replaced: None,
            gone: Vec::new(),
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
        self.change_file(when, path, None, 0, shown);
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

    /// A change of the file at `path` by a command.
    fn change_file(
        &mut self,
        when: When,
        path: PathBuf,
        removed: Option<Removed>,
        skips: i32,
        shown: String,
    ) {
        self.seen.insert(path.clone());
        self.versions.forget_copy(&path);
        let place = self.place_of(&path);
        let checkout = place.checkout.as_path();
        if is_made_by_a_build(&path, checkout) || needs_no_test(&path, Some(checkout), self.home) {
            return;
        }
        self.uncommitted.insert(place.checkout.clone());
        self.changes.push(Change {
            when,
            place: Some(place),
            is_new: self.made.contains(&path),
            path: Some(path),
            file: None,
            kind: Kind::Own,
            removed,
            restored: None,
            skips,
            shown,
            sides: None,
            replaced: None,
            gone: Vec::new(),
        });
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
            file: None,
            kind,
            removed: None,
            restored: None,
            is_new: false,
            skips: 0,
            shown,
            sides: None,
            replaced: None,
            gone: Vec::new(),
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
        self.changes.retain_mut(|change| {
            let arrival = arrival(&change.place);
            if arrival.is_some_and(|arrival| is_since(change.when, arrival.sure)) {
                // What the tests ran on is there as it was.
                return change.kind != Kind::Merged { as_is: true };
            }
            is_kept(&mut change.place)
        });
        self.put_away.retain_mut(|place| is_kept(place));
        let mut tests_elsewhere = self.tests_elsewhere;
        self.runs.retain_mut(|run| {
            let arrival = arrival(&run.place);
            let is_sure = arrival.is_some_and(|arrival| is_since(run.when, arrival.sure));
            run.is_after_arrival =
                is_sure || arrival.is_some_and(|arrival| is_since(run.when, arrival.possible));
            run.is_on_part |= run.is_after_arrival && !is_sure;
            let is_kept = run.is_after_arrival || is_kept(&mut run.place);
            tests_elsewhere |= run.has_tested() && (!is_kept || run.is_on_part);
            is_kept
        });
        let is_undone = |run: &Ran| run.is_on_undone && !run.is_on_part;
        let (undone, runs) = self.runs.into_iter().partition(is_undone);
        let work = Work {
            shown: std::mem::take(&mut self.shown).sorted(),
            runs,
            standings: Vec::new(),
            changes: self.changes,
            is_put_away: !self.put_away.is_empty(),
            tests_elsewhere,
            in_part: self.in_part,
            restored: self.restored,
            places: self.places,
        };
        work.compare().with_undone(undone)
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
        let is_code = |change: &Change, checkout: &Path| {
            let path = change.path.as_deref();
            path.is_some_and(|path| language_of(path).is_some())
                && checkout.join(".git").exists()
                && !self.places.is_for_trying(checkout)
        };
        let mut found = written(&|change, checkout| {
            change.file.is_some() || checkout == here || is_code(change, checkout)
        });
        if found.is_empty() {
            let is_tried = |checkout: &Path| self.places.is_for_trying(checkout);
            found = written(&|_, checkout| ran.contains(checkout) && !is_tried(checkout));
        }
        if found.is_empty() {
            found = written(&|_, checkout| ran.contains(checkout));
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

/// What came of `run`, one of the `runs` of a command.
fn result(run: &EachRun, runs: &[EachRun]) -> Option<RunResult> {
    match run.went {
        Went::Passed(_) => Some(RunResult::Passed),
        Went::Failed(_) => Some(RunResult::Failed),
        Went::Unknown(..) => Some(RunResult::Unknown),
        Went::NoTests(..) | Went::NotRun { failed: false } => None,
        // The build before it failed, and has a result of its own. If there
        // is none: `cd web && npm test`, without that folder.
        Went::NotRun { failed: true } => {
            let has_failed = |run: &EachRun| matches!(run.went, Went::Failed(_));
            (!runs.iter().any(has_failed)).then_some(RunResult::Failed)
        }
    }
}

/// How many tests the texts `replaced` turn off in the file at `path`.
fn skips(path: &Path, replaced: &[(String, String)]) -> i32 {
    let mut lines = EditedLines::of(&path.to_string_lossy());
    for (old, new) in replaced {
        lines.replace(old, new);
    }
    lines.skips()
}

/// The texts `replaced`, and those in their place, each as one number.
fn sides_of(replaced: &[(String, String)]) -> Option<(u64, u64)> {
    let (mut old, mut new) = (DefaultHasher::new(), DefaultHasher::new());
    for (from, to) in replaced {
        from.hash(&mut old);
        to.hash(&mut new);
    }
    (!replaced.is_empty()).then(|| (old.finish(), new.finish()))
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
