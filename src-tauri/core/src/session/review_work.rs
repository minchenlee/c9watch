//! What the record shows about the tests of the work, for the review card
//! ([`super::review`]).
//!
//! The card never says that the work is tested. That its last run passed after
//! the last code edit it says only when the record leaves nothing of this open:
//!
//! - It ran on the work as it is at the end. A run in another checkout (`cd
//!   ../base && npm test`), or while the changes were put away (`git stash`),
//!   tells how the tests do without them. The session can have worked in a
//!   worktree, or only tried something there ([`copies`]), and the work can
//!   come from one checkout to another ([`arrivals`]).
//! - No other run failed, whatever it ran on, unless a later one ran the same
//!   tests in the same way ([`Scope::rerun_of`]), no fewer of them, and
//!   passed.
//! - After each file that was edited, a run passed that is about it: in its
//!   folder or above, in its language, and of all tests there
//!   ([`Scope::part_for`]). It took the files as they were then, not those of
//!   an older build or in a container ([`builds`]).
//! - The same is so of each test suite of the project that ran before
//!   ([`suites`]).
//! - No command after it changed files, or can have
//!   ([`super::shell_edits`]), and nothing was changed back ([`undone`]).
//! - The tests that failed are still there ([`lost_tests`]).
//!
//! Else it says which of these is open ([`Tested::Not`]). That is no flag: a
//! flag is for what the record shows, and not raised when something else can
//! have run the tests again ([`again`]). So a run that failed while the code
//! was broken on purpose is no flag when its tests passed before that, and once
//! the code is put back, that they passed is no pass ([`undone`]).

use super::activity::{ActivityDetail, ActivityEvent, ActivityStatus, Before};
use super::command_files::is_example;
use super::git_output::GitSaid;
use super::review::{
    absolute_path, is_inside, is_same, is_test_path, needs_no_test, CheckKind, RunResult, Tested,
};
use super::review_places::{Manifest, Place, Places};
use super::review_programs::gets_ready;
use super::review_runners::{commands_in, name_parts};
use super::review_runs::{is_end_open, EachRun, RunOutcome, Went};
use super::review_scope::{language_about, language_of, Old, Part, Relation, Scope};
use super::review_shown::{is_from_code, ShownChanges};
use super::review_subagents::Record;
use super::shell::{RedirectKind, Segment};
use super::shell_edits::{acts, new_branch, new_version, on_one_line, Act, Does, From, MeantFor};
use super::skipped_tests::EditedLines;
use super::test_choice::Chooses;
use again::UnseenRun;
use arrivals::{is_made_by_claude, Branches, Brought, ByCheckout, Kept, Origin, Way};
use builds::{builds, built, can_miss, image, Build, Later};
use copies::Copied;
use lost_tests::{holds_tests, KnownTests, Named, Removed, TestChange};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use suites::{suites, Suite};
use undone::{
    has_run, has_worked, is_forced, is_refused, is_skipped, is_sure, CanUndo, Doubt, Mark, PutBack,
    Versions,
};
use updates::Updates;

#[path = "review_again.rs"]
mod again;
#[path = "review_arrivals.rs"]
mod arrivals;
#[path = "review_builds.rs"]
mod builds;
#[path = "review_copies.rs"]
mod copies;
#[path = "review_lost_tests.rs"]
mod lost_tests;
#[path = "review_suites.rs"]
mod suites;
#[path = "review_undone.rs"]
mod undone;
#[path = "review_updates.rs"]
mod updates;

/// A place in the record ([`When::order`]).
type At = (u32, usize);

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
    /// The tests that it took out of the file or turned off, and those that it
    /// put in ([`EditedLines::tests`]). `None`: the record does not show it.
    pub tests: Option<&'a (Vec<u64>, Vec<u64>)>,
    /// Other tests can run since: see [`EditedLines::chooses`].
    pub chooses: bool,
    pub before: Before,
}

/// What ran on the work, and what changed it.
pub(super) struct Work {
    /// In the order they started.
    runs: Vec<Ran>,
    /// How each of them stands at the end, when it did not pass.
    standings: Vec<Option<Stands>>,
    moves: Moves,
    changes: Vec<Change>,
    /// Those that were changed back, also when they were done again then: see
    /// [`undone`].
    turned: Vec<Change>,
    /// Those among them in a checkout with nothing else of the work, and no
    /// test passed there since.
    turned_elsewhere: Vec<Change>,
    /// An edit tool changed code there, whatever ran since.
    has_edits_elsewhere: bool,
    /// See [`Reader::dropped`].
    dropped: HashMap<PathBuf, When>,
    /// The changes were put away and not brought back.
    put_away: Vec<PutAway>,
    /// The last command whose tests ran on something else: see the head of
    /// this module.
    pub tests_elsewhere: Option<(usize, RunResult)>,
    pub shown: ShownChanges,
    /// The commands of which a run is left out for that.
    in_part: HashSet<usize>,
    /// Those that ran a script which is called a check and has tests, as
    /// another run of it shows.
    by_script: HashSet<usize>,
    /// The last test run that failed in a checkout that is left out.
    failed_elsewhere: Option<(When, usize)>,
    /// The runs in such checkouts.
    left_out: Vec<LeftOut>,
    /// When something ran last in each checkout, whatever it ran on.
    last_in: HashMap<PathBuf, At>,
    /// What else can have run tests, in the order of the record.
    unseen: Vec<UnseenRun>,
    /// What can have put files back, besides the changes that say so.
    undoing: Vec<CanUndo>,
    /// When `git stash pop` last wrote the files again (milliseconds).
    restored: i64,
    /// The tests in the files at the end.
    known: KnownTests,
    /// The files and folders that a command removed for good.
    removed: HashSet<PathBuf>,
    places: Places,
}

/// A run that did not run on the work.
#[derive(Clone, Copy)]
struct LeftOut {
    at: At,
    is_test: bool,
    result: RunResult,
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
    fn order(self) -> At {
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

    /// Stands for this and `other`, by the same agent: it can have come after a
    /// run when one of them can.
    fn or_later(self, other: Self) -> Self {
        let last = if self.order() > other.order() {
            self
        } else {
            other
        };
        Self {
            end: self.end.max(other.end),
            ..last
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
    /// The one that it ran in.
    container: Option<Container>,
    /// `None`: not known.
    place: Option<Place>,
    /// It says nothing about the work: it did not run on all the changes, or
    /// that is not known. Some were put away, or the work can have come to
    /// this checkout and not all of it.
    is_on_part: bool,
    /// It ran in a checkout that the work came to, or can have.
    is_after_arrival: bool,
    /// It ran on a copy of the work in which something else was tried: see
    /// [`copies`].
    is_on_other: bool,
    /// It ran on a copy of these checkouts, which had the same code.
    copy_of: Vec<PathBuf>,
    /// That is code of the work: it came from there, or was committed before.
    is_on_same: bool,
    /// It is known that the code was changed back after it: see [`undone`].
    is_on_undone: bool,
    /// It failed without something that came after it from another checkout,
    /// where the same tests had passed with that: see [`undone`].
    is_on_older: bool,
    /// Tests that were there then are among what was changed back, or, with
    /// `false`, can be.
    lost_tests: Option<bool>,
    /// These three without what was put back in its own checkout.
    before: Mark,
    /// When what it ran on came to other checkouts ([`arrivals`]).
    came: Vec<(At, PathBuf)>,
    /// When some of it did, and not all.
    came_in_part: Vec<(At, PathBuf)>,
    /// It ran in a checkout that a subagent had for itself. No flag comes from
    /// it.
    is_apart: bool,
}

/// What a container has of the files of this computer.
struct Container {
    /// Those that it has as they are.
    mounted: Vec<PathBuf>,
    /// When its image was built, and the folder whose files are in it. `None`:
    /// not known.
    image: Option<(When, PathBuf)>,
}

impl Container {
    /// Whether it has what is at `path` as it is since `when`.
    fn has(&self, path: &Path, when: When) -> bool {
        let is_in_image =
            |(built, folder): &(When, PathBuf)| is_inside(path, folder) && !can_miss(*built, when);
        self.mounted.iter().any(|mount| is_inside(path, mount))
            || self.image.as_ref().is_some_and(is_in_image)
    }
}

impl Ran {
    /// Whether it is known that it ran on the work, with all the changes that
    /// are left.
    fn is_on_work(&self) -> bool {
        self.place.is_some() && !self.is_on_part && !self.is_on_other && !self.is_on_undone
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
            && self.run.summaries.counts == other.run.summaries.counts
            && self.lost_tests == other.lost_tests
            && self.came == other.came
            && self.came_in_part == other.came_in_part
    }

    /// Whether it can have been about code in the language of the file at
    /// `path`.
    fn knows(&self, path: &Path) -> bool {
        self.scope.knows(path, &self.run.summaries.tools)
    }

    /// Whether fewer tests ran than in `other`, as far as the output of both
    /// tells.
    fn has_fewer_than(&self, other: &Self) -> bool {
        let is_less = self.ran.zip(other.ran);
        is_less.is_some_and(|(own, others)| own < others)
            || self.run.summaries.has_fewer(&other.run.summaries)
    }

    fn has_run(&self) -> bool {
        !matches!(self.run.went, Went::NoTests(..) | Went::NotRun { .. })
    }

    /// `None`: it ran no test.
    fn left_out(&self) -> Option<LeftOut> {
        Some(LeftOut {
            at: self.when.order(),
            is_test: self.is_test(),
            result: self.result?,
        })
    }

    fn has_tested(&self) -> bool {
        self.is_test() && self.has_run()
    }

    /// The checkouts whose code it ran on, as far as is known: its own, or
    /// those that this is a copy of.
    fn code_of(&self) -> impl Iterator<Item = &PathBuf> {
        let place = self.place.iter().map(|place| &place.checkout);
        let own = place.filter(|_| self.copy_of.is_empty());
        self.copy_of.iter().chain(own)
    }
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
    /// `None`: the file is still there, and something in it.
    removed: Option<Removed>,
    /// git put this file, or all in this folder, back as it was.
    restored: Option<PathBuf>,
    /// That is as the last commit there has it, or the index.
    is_put_back: bool,
    /// The session made the file.
    is_new: bool,
    /// How many tests a command turned off in it, less those that it turned
    /// on again.
    skips: i32,
    /// What did it, or the file as the card shows it.
    shown: String,
    /// What it did to the tests in it.
    tests: TestChange,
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
    /// When it came to other checkouts ([`arrivals`]).
    came: Vec<(At, PathBuf)>,
    /// The same for those where it was put back since.
    went: Vec<(At, PathBuf)>,
    /// It is what came of a change in another checkout.
    origin: Option<Origin>,
    /// It only got the checkout ready, and left the code as it was: `npm
    /// install`.
    sets_up: bool,
}

/// Changes that were put away and not brought back.
#[derive(Debug)]
struct PutAway {
    /// The last commit before it, when one is known: later changes.
    since: Option<When>,
    when: When,
    place: Option<Place>,
    /// Git said that it put something away.
    is_saved: bool,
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

/// What a run did not come after.
#[derive(Clone, Copy)]
struct Since<'a> {
    when: When,
    by: &'a Change,
    /// `by` was undone then.
    is_turned: bool,
}

impl Since<'_> {
    /// What was done, to be read after "after".
    fn text(&self, places: &Places) -> String {
        let shown = &self.by.shown;
        let came = self.by.origin.as_ref().filter(|_| !self.is_turned);
        match (self.is_turned, self.by.by_tool) {
            (false, false) if came.is_some() => {
                let file = places.name_of(self.by.path.as_deref().unwrap_or(Path::new("")));
                format!("`{shown}`, which may have brought `{file}`")
            }
            (false, false) => format!("`{shown}` ran"),
            (false, true) => format!("`{shown}` was edited"),
            (true, false) => format!("what `{shown}` may have changed was changed back"),
            (true, true) => format!("`{shown}` was changed back"),
        }
    }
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

impl Gap {
    /// What the run was, as one of several.
    fn of_run(&self, is_test: bool) -> String {
        let run = if is_test { "tests" } else { "a check" };
        match self {
            Self::Language if is_test => "tests in another language".to_string(),
            Self::Language => run.to_string(),
            Self::Old(Old::Container) => format!("{run} in a container"),
            Self::Old(_) => format!("{run} of what can have been built before"),
            Self::Folder => format!("{run} in another folder"),
            Self::Part { part, .. } => match part {
                Part::Package(name) => format!("{run} of the package `{name}`"),
                Part::Packages => format!("{run} of the packages of the workspace"),
                Part::Script(name) if is_test => format!("the tests of `{name}`"),
                Part::Script(name) => format!("`{name}`"),
                Part::Chosen if is_test => "selected tests".to_string(),
                Part::Chosen => "a check of selected files".to_string(),
            },
        }
    }
}

/// `a, b and c`
fn in_words(mut names: Vec<String>) -> String {
    let last = names.pop().unwrap_or_default();
    match names.is_empty() {
        true => last,
        false => format!("{} and {last}", names.join(", ")),
    }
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
            Does::NewCheckout { .. } => act.folder.clone(),
            _ => None,
        });
        let of_subagents = record.checkouts.iter();
        let of_subagents = of_subagents.filter(|checkout| is_made_by_claude(checkout));
        let made = made.chain(of_subagents.cloned()).collect();
        let project = record.activity.project_path.as_deref().map(Path::new);
        let mut places = Places::new(project, home, made);
        for act in acts.iter().flatten() {
            if let Does::Copy { paths, to } = &act.does {
                places.add_copy(paths, to);
            }
        }
        let mut reader = Reader {
            record,
            home,
            places,
            branches: Branches::of(&record.checkouts),
            runs: Vec::new(),
            changes: Vec::new(),
            uncommitted: HashSet::new(),
            by_checkout: ByCheckout::default(),
            arrived: HashSet::new(),
            committed: HashSet::new(),
            delivered: HashSet::new(),
            dropped: HashMap::new(),
            taken_away: HashMap::new(),
            clones: HashSet::new(),
            updates: Updates::default(),
            meant_for: HashMap::new(),
            seen: HashSet::new(),
            made: HashSet::new(),
            away: HashMap::new(),
            put_away: Vec::new(),
            versions: Versions::default(),
            copied: Vec::new(),
            undoing: Vec::new(),
            doubts: Vec::new(),
            put_back: HashMap::new(),
            turned: Vec::new(),
            unseen: Vec::new(),
            with_tests: HashSet::new(),
            builds: Vec::new(),
            restored: i64::MIN,
            shown: ShownChanges::default(),
            code_from: i64::MIN,
            known: KnownTests::default(),
            named: Named::default(),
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
                        reader.named.read(command.text.unwrap_or_default());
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
                    reader.named.read(target.as_deref().unwrap_or_default());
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
        self.runs.iter().all(|run| run.is_apart)
    }

    /// Whether the record shows that the session changed files of the work, or
    /// merged such changes.
    pub fn has_changes(&self) -> bool {
        let is_own = |change: &Change| matches!(change.kind, Kind::Own | Kind::Merged { .. });
        let mut changes = self.changes.iter().filter(|change| !change.is_minor);
        changes.any(is_own)
    }

    /// Whether the file at `path`, last edited at the place `seq` of the
    /// record, went with its worktree or clone: `git worktree remove ../try`.
    pub fn is_dropped(&self, path: &Path, seq: u32) -> bool {
        let mut around = path.ancestors().filter(|_| !self.dropped.is_empty());
        around.any(|folder| self.dropped.get(folder).is_some_and(|at| at.seq >= seq))
    }

    /// Whether an edit tool changed code of the work.
    pub fn has_edits(&self) -> bool {
        let mut changes = self.changes.iter().chain(&self.turned);
        self.has_edits_elsewhere || changes.any(Change::is_edit)
    }

    /// The last command that can have changed code of the work. `before`: of
    /// those before this run.
    pub fn possible_change(&self, before: Option<&Unit>) -> Option<&str> {
        let before = before.map(|unit| self.runs[unit.last].when);
        let mut latest_first = self.changes.iter().rev();
        let possible = latest_first.find(|change| {
            let is_before = before.is_none_or(|run| !change.when.is_after(run));
            !change.by_tool && !change.is_minor && is_before
        });
        possible.map(|change| change.shown.as_str())
    }

    /// The test runs, or the checks, that came after `at` and did not run on
    /// the work.
    fn elsewhere_since(&self, at: At, is_test: bool) -> impl Iterator<Item = LeftOut> + '_ {
        let from = self.runs.partition_point(|run| run.when.order() <= at);
        let others = self.runs[from..].iter().filter(|run| {
            let is_on_it = run.is_on_work() && !run.is_apart;
            !is_on_it && run.has_run()
        });
        let others = others.filter_map(Ran::left_out);
        let all = self.left_out.iter().copied().chain(others);
        all.filter(move |run| run.at > at && run.is_test == is_test)
    }

    /// The command of the last test run before the one of `command` that
    /// failed, on the work or not, and that no later one shows to pass.
    pub fn failed_before(&self, command: usize) -> Option<usize> {
        let own = self.open_run(true, RunResult::Failed);
        let own = own.map(|(_, run)| (run.when, run.command));
        let both = own.into_iter().chain(self.failed_elsewhere);
        let before = both.filter(|(_, failed)| *failed < command);
        let last = before.max_by_key(|(when, _)| when.order());
        last.map(|(_, command)| command)
    }

    /// What came of the last run after `unit` that did not run on the work.
    pub fn followed_by(&self, unit: &Unit) -> Option<RunResult> {
        let at = self.runs[unit.last].when.order();
        let last = self.elsewhere_since(at, unit.for_tests);
        last.max_by_key(|run| run.at).map(|run| run.result)
    }

    /// Whether the same as in the command with this index, which failed, ran
    /// after it, and not on the work.
    pub fn ran_elsewhere_after(&self, command: usize, is_test: bool) -> bool {
        let mut runs = self.runs.iter().rev();
        let run = runs.find(|run| run.command == command);
        run.is_some_and(|run| {
            let mut later = self.elsewhere_since(run.when.order(), is_test);
            later.next().is_some()
        })
    }

    /// Whether files were edited after `unit`, which passed, and then the
    /// tests ran, or passed at all since, but not on the work.
    pub fn was_tested_elsewhere(&self, unit: &Unit) -> bool {
        let at = self.runs[unit.last].when.order();
        let edited = self.changes.iter().chain(&self.turned);
        let edited = edited.filter(|change| change.file.is_some());
        let edited = edited.map(|change| change.turned().order());
        let edited = edited.filter(|edited| *edited > at).min();
        let mut later = self.elsewhere_since(at, unit.for_tests);
        later.any(|run| run.result == RunResult::Passed || edited.is_some_and(|at| run.at > at))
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
                runs.filter(move |(at, run)| !run.is_on_part && !run.is_apart && !is_fixed(*at))
            };
            let outcome = RunOutcome::of(on_work().map(|(_, run)| run.run.clone()).collect())?;
            let last = on_work().next_back()?.0;
            // `node --test && pytest`: the first one passed on the work, and it
            // is not known on which changes the other one failed. That is no
            // pass.
            let is_failed =
                |run: &Ran| run.result.is_some_and(|result| result != RunResult::Passed);
            let has_passed = outcome.result == RunResult::Passed;
            let is_left_out = has_passed && runs[last + 1..].iter().any(is_failed);
            (!outcome.none_ran && !is_left_out).then_some(Unit {
                command: runs[0].command,
                for_tests: on_work().any(|(_, run)| run.is_test()),
                outcome,
                last: first + last,
            })
        })
    }

    /// What came of the commands of which the whole record says more than
    /// their own output, by their indexes on the card: a run in them failed, or
    /// can have, and a later one of the same tests passed; or it did not run on
    /// the work; or it was one of the tests.
    pub fn settled(&self) -> impl Iterator<Item = (usize, RunOutcome)> + '_ {
        let is_fixed = |at: usize| match self.standings[at] {
            Some(Stands::Fixed(by)) => self.runs[by].command == self.runs[at].command,
            _ => false,
        };
        let fixed = (0..self.runs.len()).filter(move |at| is_fixed(*at));
        let fixed = fixed.map(|at| self.runs[at].command);
        let others = self.in_part.iter().chain(&self.by_script).copied();
        let changed: HashSet<usize> = fixed.chain(others).collect();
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
                && !run.is_apart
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
    /// it. `unread`: what it can say nothing about, as the record is not there.
    pub fn tested(
        &self,
        last: &Unit,
        shown: &dyn Fn(usize) -> String,
        unread: Option<&str>,
    ) -> Tested {
        match last.outcome.result {
            RunResult::Passed => {}
            RunResult::Failed => return Tested::No,
            RunResult::Unknown => {
                let because = last.outcome.unknown_because;
                let is_open = because.is_some_and(is_end_open);
                return Tested::NotKnown {
                    printed: last.outcome.line.clone().filter(|_| is_open),
                    other: self.why_failed(last, shown),
                };
            }
        }
        let run = &self.runs[last.last];
        let is_known = run.place.is_some();
        let why = self
            .why_put_away()
            .or_else(|| self.why_failing(last, shown))
            .or_else(|| self.why_removed())
            .or_else(|| {
                let failed = self.unseen_failure()?;
                Some(format!(
                    "{failed}, which may have run tests, failed and was not run again"
                ))
            })
            .or_else(|| {
                let open = self.why_open(run);
                match is_known {
                    true => open,
                    false if open.is_none() && self.passes().next().is_some() => None,
                    false => Some("the record does not show in which folder it ran".to_string()),
                }
            })
            .or_else(|| unread.map(str::to_string));
        match why {
            Some(why) => Tested::Not(why),
            None if run.when.end == i64::MAX => Tested::Yes(None),
            None => Tested::Yes(Some(run.when.end.max(self.restored))),
        }
    }

    fn why_put_away(&self) -> Option<String> {
        let is_saved = self.put_away.iter().map(|away| away.is_saved).max()?;
        let were = if is_saved { "were" } else { "may have been" };
        Some(format!(
            "changes {were} put away (`git stash`), and the record does not show that they were brought back"
        ))
    }

    /// The runs with this result that no later one shows to pass now: of
    /// these the latest, and first those that a subagent did not run
    /// elsewhere.
    fn open_run(&self, is_test: bool, result: RunResult) -> Option<(usize, &Ran)> {
        let runs = self.runs.iter().enumerate();
        let open = runs.filter(|(at, run)| {
            run.is_test() == is_test
                && run.result == Some(result)
                && !matches!(self.standings[*at], Some(Stands::Fixed(_)))
        });
        open.max_by_key(|(at, run)| (!run.is_apart, *at))
    }

    /// A test run that failed, and that no later one shows to pass now.
    fn why_failed(&self, last: &Unit, shown: &dyn Fn(usize) -> String) -> Option<String> {
        let (at, run) = self.open_run(true, RunResult::Failed)?;
        let failed = shown(run.command);
        let other = self.other(run.when, true, last);
        let place = if run.is_apart {
            " in another folder"
        } else {
            ""
        };
        Some(match (at > last.last, run.is_on_undone) {
            (true, _) if run.is_apart => format!("{other} failed{place} (`{failed}`)"),
            (true, true) => {
                format!("{other} failed (`{failed}`) on code that was changed back since")
            }
            (true, false) if run.is_on_older => {
                format!("{other} failed (`{failed}`) on code that was changed since")
            }
            // Some of the changes were put away.
            (true, false) => {
                format!(
                    "{other} failed (`{failed}`), and the record does not show on which changes"
                )
            }
            (false, _) => {
                let since = self.what_ran_since(at);
                format!("{other} failed{place} (`{failed}`){since}")
            }
        })
    }

    /// Another run than `last`, in a sentence that begins with that one.
    /// `is_test`: of tests, and not a check.
    fn other(&self, when: When, is_test: bool, last: &Unit) -> String {
        let one = match (is_test, last.for_tests) {
            (true, false) => "test run",
            (false, true) => "check",
            _ => "one",
        };
        match when.follows(self.runs[last.last].when) {
            Some(true) => format!("a later {one}"),
            Some(false) => format!("an earlier {one}"),
            None if one == "one" => "another one".to_string(),
            None => format!("a {one}"),
        }
    }

    /// A run that failed, or whose result is not known, and that no later one
    /// shows to pass now.
    fn why_failing(&self, last: &Unit, shown: &dyn Fn(usize) -> String) -> Option<String> {
        if let Some(why) = self.why_failed(last, shown) {
            return Some(why);
        }
        let last_when = self.runs[last.last].when;
        // A check that came after the tests says nothing about them.
        let elsewhere = self.failed_elsewhere;
        let elsewhere =
            elsewhere.filter(|(when, _)| !last.for_tests || when.follows(last_when) != Some(false));
        if let Some((when, command)) = elsewhere {
            let (other, failed) = (self.other(when, true, last), shown(command));
            return Some(format!("{other} failed in another folder (`{failed}`)"));
        }
        if let Some((_, run)) = self.open_run(true, RunResult::Unknown) {
            let (other, unknown) = (self.other(run.when, true, last), shown(run.command));
            return Some(format!("the result of {other} is not known (`{unknown}`)"));
        }
        if let Some((at, run)) = self.open_run(false, RunResult::Failed) {
            let (failed, since) = (shown(run.command), self.what_ran_since(at));
            return Some(format!("a check failed (`{failed}`){since}"));
        }
        // `git pull && npm test`, and `git pull` failed.
        let mut later = self.runs[last.last + 1..].iter().rev();
        let run = later.find(|run| run.is_test() && !run.is_apart && run.run.is_not_started())?;
        let (other, command) = (self.other(run.when, true, last), shown(run.command));
        Some(format!("{other} did not start (`{command}`)"))
    }

    /// What the runs after the run `at`, which failed, say of its tests, as
    /// the end of a sentence.
    fn what_ran_since(&self, at: usize) -> String {
        let run = &self.runs[at];
        let on = match (run.is_on_undone, run.is_on_older) {
            (true, _) => " on code that was changed back since",
            (false, true) => " on code that was changed since",
            (false, false) => "",
        };
        let is_other_way = |next: &usize| {
            let other = &self.runs[*next];
            let can_be = || self.relation(at, &run.scope, *next) >= Relation::Maybe;
            other.has_passed() && other.is_on_work() && can_be()
        };
        let other_ways = || (at + 1..self.runs.len()).filter(is_other_way);
        let is_there = |next: usize| {
            let both = run.place.as_ref().zip(self.runs[next].place.as_ref());
            both.is_none_or(|(own, place)| own.checkout == place.checkout)
        };
        let is_put_right =
            |next: usize| is_there(next) && self.is_left_in_project(run, &self.runs[next]);
        // Also on other code: something was tried there.
        let has_run_there = || {
            let last = run.place.as_ref();
            let last = last.and_then(|place| self.last_in.get(&place.checkout));
            last.is_some_and(|last| *last > run.when.order())
        };
        // The same again there, on other code than what is there now, or on
        // code of which that is not known.
        let on_other = || {
            let later = self.runs.iter().enumerate().skip(at + 1);
            later.filter_map(|(next, other)| {
                let is_same = other.scope.rerun_of(&run.scope) == Relation::Covers;
                let is_one = is_there(next) && is_same && other.result.is_some();
                (is_one && !other.is_on_work()).then_some(other.is_on_undone)
            })
        };
        let on_work = self.on_the_work(run.when, run.is_test());
        let what = match self.standings[at] {
            Some(Stands::Fewer) => match run.lost_tests {
                Some(true) => "tests that it ran were taken out since",
                Some(false) => "tests that it ran may have been taken out since",
                None => "fewer tests ran when it was run again",
            },
            Some(Stands::Unclear) if other_ways().any(is_put_right) => {
                "the project still has the changes that it ran on"
            }
            Some(Stands::Unclear) if other_ways().any(is_there) => match on_other().min() {
                Some(true) => "it did not run again on the code as it is now",
                Some(false) => &format!("no later run{on_work} shows that it passes now"),
                None => &format!("it was not run again in the same way{on_work}"),
            },
            Some(Stands::Unclear) if !has_run_there() && other_ways().next().is_some() => {
                "it was not run again in the same folder"
            }
            _ => &format!("no later run{on_work} shows that it passes now"),
        };
        format!("{on}, and {what}")
    }

    /// Where commands turned tests off, in the order of the record: the place
    /// of the command, the path, and how many, less those turned on again. Not
    /// what can have been undone since.
    pub fn skipped_tests(&self) -> impl Iterator<Item = (u32, &Path, i32)> {
        let skips = self.changes.iter().filter(|change| change.skips != 0);
        let skips = skips.filter(|change| !self.can_be_gone(change));
        skips.filter_map(|change| Some((change.when.seq, change.path.as_deref()?, change.skips)))
    }

    /// The runs that passed on the work, the latest first.
    fn passes(&self) -> impl Iterator<Item = &Ran> {
        passes_on_work(&self.runs)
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
        let elsewhere = self.turned_elsewhere.iter();
        let elsewhere = elsewhere.filter(|change| change.turned().is_after(last.when));
        let turned = self.turned.iter().chain(elsewhere).rev();
        let turned = turned.map(|change| (change, change.turned(), true));
        let open = made.chain(turned);
        let index = Index::of(self);
        let open = open.filter(|(change, when, _)| {
            !self.is_tested(change, *when, &index)
                || self.not_run_again(change, *when, &index).is_some()
        });
        // A run passed after it that is about it, and then something else can
        // have changed the file again.
        let was_tested = |change: &Change, when: When| {
            let mut passes = index.passes_for(change);
            passes.any(|run| !when.is_after(run.when) && self.gap(run, change, when).is_none())
        };
        // First what came after the last run, and first what is sure.
        let is_before = |when: &When| !when.is_after(last.when);
        let mut open: Vec<_> = open.collect();
        open.sort_by_key(|(change, when, is_turned)| (is_before(when), *is_turned, change.kind));
        let mut untested = open
            .iter()
            .filter(|(change, when, _)| !is_before(when) || !was_tested(change, *when));
        let (change, when, is_turned) = *untested.next().or(open.first())?;
        let shown = &change.shown;
        let is_command = !change.by_tool;
        let is_after = when.is_after(last.when);
        // Whether it is there now, and was not when the last run began, or the
        // other way round.
        let is_other = !is_turned || change.differs_from_the_end(last.when) != Some(false);
        let since = self.can_have_tested(change, when, last.is_test());
        let since =
            since.map(|what| format!(", and the record does not show whether {what} tested that"));
        let since = since.unwrap_or_default();
        // That a command ran and worked does not show that it changed
        // something: `sed -i s/a/b/ a.ts`, and there is no `a`.
        Some(match (is_after, is_turned, is_command) {
            (true, false, true) => {
                let files = self.files_of(change);
                format!("`{shown}` ran after it and may have changed {files}{since}")
            }
            (true, false, false) => format!("`{shown}` was edited after it{since}"),
            (true, true, true) if is_other => {
                format!("what `{shown}` may have changed was changed back after it")
            }
            (true, true, true) => {
                format!("`{shown}` ran after it, and what it may have changed was changed back")
            }
            (true, true, false) if is_other => format!("`{shown}` was changed back after it"),
            (true, true, false) => format!("`{shown}` was edited after it and changed back since"),
            (false, _, _) => {
                let since = Since {
                    when,
                    by: change,
                    is_turned,
                };
                self.why_no_pass(change, since, &index)
            }
        })
    }

    /// The last thing after `run` that can have changed the file of `change`.
    fn changed_since(&self, change: &Change, run: &Ran) -> Option<Since<'_>> {
        let own = change.place.as_ref();
        let mut latest_first = self.changes.iter().rev();
        let by = latest_first.find(|other| {
            let path = other.path.as_deref().zip(change.path.as_deref());
            let is_of_it = other.path.is_none() || path.is_some_and(|(a, b)| is_same(a, b));
            is_of_it && own.is_none_or(|own| other.is_in(own)) && other.when.is_after(run.when)
        })?;
        Some(Since {
            when: by.when,
            by,
            is_turned: false,
        })
    }

    /// The file of `change`, as a sentence names it.
    fn name_of(&self, change: &Change) -> String {
        let path = change.path.as_deref().unwrap_or(Path::new(""));
        self.places.name_of(path)
    }

    /// What a command can have changed, when its words do not say it:
    /// `python3 -`.
    fn files_of(&self, change: &Change) -> String {
        let name = change.path.as_deref().and_then(Path::file_name);
        let is_said = |name: &OsStr| change.shown.contains(&*name.to_string_lossy());
        // `cp -r ../base/src .`
        let place = change.place.as_ref();
        let is_all = place.is_some_and(|place| change.path.as_ref() == Some(&place.checkout));
        if is_all || name.is_none_or(is_said) {
            return "files".to_string();
        }
        let mut others = self.changes.iter().filter(|other| {
            let is_other = other.path.is_some() && other.path != change.path;
            is_other && other.when.order() == change.when.order()
        });
        let more = others.next().map_or("", |_| " and other files");
        format!("`{}`{more}", self.name_of(change))
    }

    /// Why no run that passed after `since` shows that the work is right with
    /// `change`, which was made or undone then.
    fn why_no_pass(&self, change: &Change, since: Since, index: &Index) -> String {
        let when = since.when;
        let is_tested = self.is_tested(change, when, index);
        let missing = is_tested.then(|| self.not_run_again(change, when, index));
        if let Some(run) = missing.flatten() {
            return self.why_not_enough(run, (change, since), index);
        }
        // Another cause than the change itself: see `was_tested` in
        // [`Self::why_open`].
        let mut passes = index.passes_for(change);
        let is_about =
            |run: &&Ran| !when.is_after(run.when) && self.gap(run, change, when).is_none();
        let before = passes.find(is_about);
        let cause = before.and_then(|run| self.changed_since(change, run));
        let is_other = cause.is_some();
        let since = cause.unwrap_or(since);

        let is_after_all = index.after_all(change, when);
        let passes = self.passes().filter(|run| is_after_all(run));
        let gaps = passes.filter_map(|run| Some((self.gap(run, change, when)?, run.is_test())));
        let mut gaps: Vec<(Gap, bool)> = gaps.collect();
        // A check says something only when there are no tests.
        let has_tests = gaps.iter().any(|(_, is_test)| *is_test);
        gaps.retain(|(_, is_test)| *is_test == has_tests);
        gaps.sort();
        gaps.dedup();
        gaps.reverse();
        let what = since.text(&self.places);
        let on = self.on_the_work(since.when, has_tests);
        let Some((gap, _)) = gaps.first() else {
            return format!("the record does not show that it came after {what}");
        };
        let language = change.path.as_deref().and_then(language_about);
        let ran = match (gap, language) {
            (Gap::Language, Some(language)) if gaps.len() == 1 => format!("no {language} tests"),
            (Gap::Old(Old::Container), _) if gaps.len() == 1 => {
                return format!("it ran in a container, and the record does not show that this has the files as they were after {what}");
            }
            (Gap::Old(Old::Build | Old::Program), _) if gaps.len() == 1 => {
                return format!("it ran what was built before, and the record does not show that this was after {what}");
            }
            (Gap::Folder, _) if gaps.len() == 1 => {
                let file = change.path.as_ref().map(|_| self.name_of(change));
                let file = file.filter(|file| !file.is_empty());
                let has_brought = match &since.by.origin {
                    Some(_) => "brought",
                    None => "changed",
                };
                return match file {
                    Some(file) if is_other => {
                        format!("not in the folder of `{file}`, which may have changed again when {what}")
                    }
                    Some(file) if !since.by.by_tool && !since.is_turned => format!(
                        "not in the folder of `{file}`, which `{}` may have {has_brought}",
                        since.by.shown
                    ),
                    _ => format!("not in the folder where {what}"),
                };
            }
            _ => {
                let ran = gaps.iter().map(|(gap, is_test)| gap.of_run(*is_test));
                format!("only {}", in_words(ran.collect()))
            }
        };
        // No list of test tools is complete.
        let unseen = self.can_have_tested(since.by, since.when, has_tests);
        let unseen = unseen.map(|what| format!(", and not whether {what} tested that"));
        let unseen = unseen.unwrap_or_default();
        format!("the record shows {ran}{on} after {what}{unseen}")
    }

    /// What is said with "no tests ran after …" when some did, but not on the
    /// work.
    fn on_the_work(&self, since: When, is_test: bool) -> &'static str {
        let mut others = self.elsewhere_since(since.order(), is_test);
        match others.next() {
            Some(_) => " on the work",
            None => "",
        }
    }

    /// Whether a run passed after `when` that is about `change`, which was
    /// made then, or undone. When it came to another checkout, what brought it
    /// is a change there.
    fn is_tested(&self, change: &Change, when: When, index: &Index) -> bool {
        let is_after_all = index.after_all(change, when);
        change.came_after(when)
            || index
                .passes_for(change)
                .any(|run| is_after_all(run) && self.gap(run, change, when).is_none())
    }

    /// Why `run` does not show that the work is right with `change`, which
    /// was made or undone `when`; `None` when it does. A check is enough only
    /// for what no test is about.
    fn gap(&self, run: &Ran, change: &Change, when: When) -> Option<Gap> {
        gap(run, change, when, &self.runs, &self.places)
    }

    /// Fills in [`Self::standings`].
    fn compare(mut self) -> Self {
        self.moves = Moves::of(self.changes.iter().chain(&self.turned));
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
            let again = &self.runs[by];
            let is_of_all = || self.relation(at, &run.scope, by) == Relation::Covers;
            let is_fewer = again.has_fewer_than(run) && is_of_all();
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
        let both = run.place.as_ref().zip(other.place.as_ref());
        let both = both.map(|(own, place)| (&own.checkout, &place.checkout));
        let Some((own, there)) = both.filter(|(own, there)| own != there) else {
            let relation = other.scope.rerun_of(scope);
            return match self.is_left_in_project(run, other) {
                true => relation.min(Relation::Maybe),
                false => relation,
            };
        };
        // The same tests in another checkout can run on other code.
        let has_come = self.has_come(run, own, other, there);
        if has_come != Some(true) && (run.is_apart || other.is_apart) {
            return Relation::Other;
        }
        let moves = &self.moves;
        if has_come == Some(false) {
            // `make test` in another checkout is about the code that is there,
            // and so it is in one around this with the old code.
            let is_around = || other.code_of().any(|around| is_inside(own, around));
            let has_changed = || Moves::has(&moves.changed, own, run.when.order(), None);
            return match is_around() && has_changed() {
                true => other.scope.rerun_of(scope).min(Relation::Maybe),
                false => Relation::Other,
            };
        }
        let since = run.when.order();
        let is_known = match has_come {
            // The project still has what failed when the work went on in a
            // worktree of it, and did not come back.
            Some(_) => own != self.places.here() || Moves::has(&moves.arrived, own, since, None),
            // It failed in a copy, on the code that the work had, which was
            // changed there since.
            None => {
                let until = Some(other.when.order());
                run.copy_of.contains(there) && Moves::has(&moves.changed, there, since, until)
            }
        };
        let relation = other.scope.moved(there, own).rerun_of(scope);
        match is_known {
            true => relation,
            false => relation.min(Relation::Maybe),
        }
    }

    /// Whether what `run` ran on came to the project, which still has it, and
    /// what `other` ran on in the same checkout did not.
    fn is_left_in_project(&self, run: &Ran, other: &Ran) -> bool {
        let here = self.places.here();
        let came = |run: &Ran| {
            let came = run.came.iter().filter(|(_, to)| is_same(to, here));
            let came: Vec<At> = came.map(|(at, _)| *at).collect();
            came
        };
        let Some(first) = came(run).into_iter().min() else {
            return false;
        };
        let is_there = came(other).into_iter().any(|at| at >= first);
        !is_there && !Moves::has(&self.moves.changed, here, first, None)
    }

    /// Whether what `run` ran on, in the checkout `own`, was in the checkout
    /// `there` when `other` ran. `None`: it can have been, or some of it was.
    fn has_come(&self, run: &Ran, own: &PathBuf, other: &Ran, there: &PathBuf) -> Option<bool> {
        // A copy is about the checkout that its code comes from.
        let is_of_another = !other.copy_of.is_empty() && !other.copy_of.contains(own);
        let is_it = |to: &PathBuf| to == there || (is_of_another && other.copy_of.contains(to));
        // `None`: it did not come at all.
        let was_there = |came: &[(At, PathBuf)]| {
            let came = came.iter().filter(|(_, to)| is_it(to));
            came.map(|(at, _)| *at < other.when.order()).max()
        };
        let (all, part) = (was_there(&run.came), was_there(&run.came_in_part));
        let (since, until) = (run.when.order(), other.when.order());
        let has_pulled = |to: &PathBuf| Moves::has(&self.moves.pulled, to, since, Some(until));
        if all == Some(true) {
            Some(true)
        } else if part == Some(true) || other.code_of().any(has_pulled) {
            None
        } else if all.or(part).is_some() {
            Some(false)
        } else {
            let can_have = run.is_after_arrival || (other.is_after_arrival && !is_of_another);
            (!can_have).then_some(false)
        }
    }

    /// Whether the session changed something between the runs `first`, or
    /// without that the start, and `second` that is still there.
    fn has_changed_between(&self, first: Option<&Ran>, second: &Ran) -> bool {
        let before = |run: &Ran| {
            let order = run.when.order();
            self.changes
                .partition_point(|change| change.when.order() < order)
        };
        let (from, to) = (first.map_or(0, before), before(second));
        let mut between = self.changes[from..to.max(from)].iter();
        between.any(|change| {
            let own = change.place.as_ref().map(|place| &place.checkout);
            let is_there = own.is_none_or(|own| {
                second.place.is_none() || second.code_of().any(|code| is_same(own, code))
            });
            is_there && matches!(change.kind, Kind::Own | Kind::Merged { .. })
        })
    }
}

impl Change {
    /// Whether it changed files in the checkout of `place`, as far as is
    /// known.
    fn is_in(&self, place: &Place) -> bool {
        let own = self.place.as_ref();
        own.is_none_or(|own| is_same(&own.checkout, &place.checkout))
    }

    /// Whether an edit tool made it.
    fn is_edit(&self) -> bool {
        self.by_tool && !self.is_minor
    }

    /// Whether the agent changed a file of code.
    fn is_of_code(&self) -> bool {
        let path = self.path.as_deref();
        self.kind == Kind::Own && path.is_some_and(|path| language_of(path).is_some())
    }
}

/// What is asked of the checkouts for each two runs in different ones.
#[derive(Default)]
struct Moves {
    /// When something changed in each, or was changed back, in the order of the
    /// record.
    changed: HashMap<PathBuf, Vec<At>>,
    /// When something came to it.
    arrived: HashMap<PathBuf, Vec<At>>,
    /// When git can have brought work to it, and it is not known what: `git
    /// pull`.
    pulled: HashMap<PathBuf, Vec<At>>,
}

impl Moves {
    fn of<'a>(changes: impl Iterator<Item = &'a Change>) -> Self {
        let mut moves = Self::default();
        for change in changes {
            let Some(place) = &change.place else {
                continue;
            };
            let note = |of: &mut HashMap<PathBuf, Vec<At>>, when: When| {
                let all = of.entry(place.checkout.clone()).or_default();
                all.push(when.order());
            };
            change
                .turns()
                .for_each(|when| note(&mut moves.changed, when));
            let is_pull = change.is_version();
            if is_pull || matches!(change.kind, Kind::Merged { .. }) {
                note(&mut moves.arrived, change.when);
            }
            if is_pull {
                note(&mut moves.pulled, change.when);
            }
        }
        let all = [&mut moves.changed, &mut moves.arrived, &mut moves.pulled];
        for each in all.into_iter().flat_map(HashMap::values_mut) {
            each.sort_unstable();
        }
        moves
    }

    /// Whether one of these is about `checkout`, after `since` and before
    /// `until`, if that is given.
    fn has(of: &HashMap<PathBuf, Vec<At>>, checkout: &Path, since: At, until: Option<At>) -> bool {
        let all = of.get(checkout).map_or(&[][..], Vec::as_slice);
        let first = all.get(all.partition_point(|at| *at <= since));
        first.is_some_and(|at| until.is_none_or(|until| *at < until))
    }
}

/// What is asked for each change: a session can have thousands.
struct Index<'a> {
    /// The runs that passed on the work and where they did, the latest first;
    /// and by their checkout.
    all_passes: Vec<&'a Ran>,
    passes: HashMap<&'a Path, Vec<&'a Ran>>,
    suites: Vec<Suite<'a>>,
    /// When each file was changed last, by each agent.
    files: HashMap<&'a Path, Vec<When>>,
    /// The same of the commands that do not show which files they changed, by
    /// the checkout (`None`: not known).
    unnamed: HashMap<Option<&'a Path>, Vec<When>>,
}

impl<'a> Index<'a> {
    fn of(work: &'a Work) -> Self {
        let (mut files, mut unnamed) = (HashMap::new(), HashMap::new());
        for change in &work.changes {
            let place = change.place.as_ref();
            let last: &mut Vec<When> = match &change.path {
                Some(path) => files.entry(path.as_path()).or_default(),
                None => unnamed
                    .entry(place.map(|place| place.checkout.as_path()))
                    .or_default(),
            };
            match last.iter_mut().find(|own| own.agent == change.when.agent) {
                Some(own) => *own = own.or_later(change.when),
                None => last.push(change.when),
            }
        }
        let passes = passes_by_checkout(&work.runs);
        Self {
            suites: suites(work, &passes),
            all_passes: passes_on_work(&work.runs)
                .filter(|run| run.place.is_some())
                .collect(),
            passes,
            files,
            unnamed,
        }
    }

    /// The runs that passed where `change` is.
    fn passes_for(&self, change: &Change) -> impl Iterator<Item = &'a Ran> + '_ {
        let own = change.place.as_ref().map(|place| place.checkout.as_path());
        let passes = match own {
            Some(own) => self.passes.get(own),
            None => Some(&self.all_passes),
        };
        passes.into_iter().flatten().copied()
    }

    /// Whether a run came after `when`, and after all else that can have
    /// changed the file of `change`.
    fn after_all(&self, change: &Change, when: When) -> impl Fn(&Ran) -> bool {
        let mut all = vec![when];
        if let Some(path) = &change.path {
            all.extend(self.files.get(path.as_path()).into_iter().flatten());
            match change.place.as_ref().map(|place| place.checkout.as_path()) {
                Some(own) => {
                    let there = [None, Some(own)].map(|at| self.unnamed.get(&at));
                    all.extend(there.into_iter().flatten().flatten());
                }
                None => all.extend(self.unnamed.values().flatten()),
            }
        }
        move |run| !all.iter().any(|when| when.is_after(run.when))
    }
}

/// The runs that passed on the work, the latest first.
fn passes_on_work(runs: &[Ran]) -> impl Iterator<Item = &Ran> {
    let latest_first = runs.iter().rev();
    latest_first.filter(|run| run.is_on_work() && run.has_passed())
}

/// The same by their checkout, where that is known.
fn passes_by_checkout(runs: &[Ran]) -> HashMap<&Path, Vec<&Ran>> {
    let mut found: HashMap<&Path, Vec<&Ran>> = HashMap::new();
    for run in passes_on_work(runs) {
        if let Some(place) = &run.place {
            found.entry(&place.checkout).or_default().push(run);
        }
    }
    found
}

// ── Reading the record ──────────────────────────────────────────────

struct Reader<'a> {
    record: &'a Record,
    home: Option<&'a Path>,
    places: Places,
    branches: Branches,
    runs: Vec<Ran>,
    changes: Vec<Change>,
    by_checkout: ByCheckout,
    /// The checkouts with a change since their last commit.
    uncommitted: HashSet<PathBuf>,
    /// Those that changes came to from another one.
    arrived: HashSet<PathBuf>,
    /// Those in which the session committed, or can have.
    committed: HashSet<PathBuf>,
    /// Those among them whose commits are not only there: a worktree has them
    /// in the repository, and a clone or a copy when they were pushed.
    delivered: HashSet<PathBuf>,
    /// Those that the session made and took away, with nothing committed in
    /// them, and when.
    dropped: HashMap<PathBuf, When>,
    /// All that were taken away.
    taken_away: HashMap<PathBuf, When>,
    /// Of those that the session made, the clones, and what they are there for.
    clones: HashSet<PathBuf>,
    updates: Updates,
    meant_for: HashMap<PathBuf, MeantFor>,
    /// The files that changed so far, and those among them that the session
    /// made.
    seen: HashSet<PathBuf>,
    made: HashSet<PathBuf>,
    /// By checkout, the last one last.
    away: HashMap<Option<PathBuf>, Vec<Away>>,
    put_away: Vec<PutAway>,
    versions: Versions,
    copied: Vec<Copied>,
    /// See [`Work::undoing`].
    undoing: Vec<CanUndo>,
    doubts: Vec<Doubt>,
    /// The files and folders that were put back.
    put_back: HashMap<PathBuf, PutBack>,
    /// See [`Work::turned`].
    turned: Vec<Change>,
    unseen: Vec<UnseenRun>,
    /// The commands that said of tests of their own that they failed, by their
    /// words.
    with_tests: HashSet<String>,
    builds: Vec<Build>,
    restored: i64,
    shown: ShownChanges,
    /// When the last call was made that was not one of its code: see
    /// [`is_from_code`].
    code_from: i64,
    known: KnownTests,
    named: Named,
}

/// Changes that `git stash` put away.
struct Away {
    changes: PutAway,
    shown: String,
    /// The files and folders that it names.
    named: Vec<PathBuf>,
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
        let has_failed = said.count(&[GitSaid::Failed, GitSaid::Refused]) > 0;
        // A stash that it did not bring back is still there.
        let all_refused = said.count(&[GitSaid::Refused]) > 0
            && said.count(&[GitSaid::Refused, GitSaid::Kept]) == said.0.len();
        let of_checkout = |act: &&Act| matches!(act.does, Does::FromGit | Does::Restore { .. });
        let is_one = acts.iter().filter(of_checkout).count() == 1;
        let is_unchanged = is_one && said.count(&[GitSaid::Unchanged]) > 0;
        let text = command.text.unwrap_or_default();
        let segments = commands_in(text);
        let runs = command.outcome.as_ref().map(|outcome| &outcome.runs);
        let runs = runs.map_or(&[][..], Vec::as_slice);
        let no_script = facts.map_or(&[][..], |facts| &facts.no_script);

        self.look_for_unseen(command, &segments, &acts);
        let of_command = self.when(command.event);
        let is_ok_there = is_ok.filter(|_| !in_background);
        let start = self.record.folders.get(&command.event.seq);
        let start = (of_command, start.map(PathBuf::as_path), self.home);
        let own = builds(&segments, &acts, runs, start, is_ok_there);
        self.builds.extend(own);
        for (part, act) in acts.into_iter().enumerate() {
            let of_it = &segments[act.at];
            // git, or the shell, says that it did nothing.
            let is_nothing = match &act.does {
                Does::Run => false,
                _ if is_skipped(&segments, runs, act.at) => true,
                _ if all_refused && is_refused(&segments, runs, act.at) => true,
                Does::FromGit | Does::Restore { .. } => is_unchanged && !is_forced(of_it),
                Does::MayEdit => {
                    let is_last = act.at + 1 == segments.len();
                    let folder = act.folder.as_deref();
                    let is_none = |word: &String| {
                        let is_it = |name: &String| {
                            name == word
                                || absolute_path(word, folder, self.home) == Path::new(name)
                        };
                        no_script.iter().any(is_it)
                    };
                    (is_last && matches!(command.exit_code, Some(126 | 127)))
                        || of_it.words.iter().any(is_none)
                }
                _ => false,
            };
            if is_nothing {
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
            // Without the rest of the command it is not sure that it ran.
            let shown = match act.does == Does::Run || has_run(&segments, runs, act.at, is_ok_there)
            {
                true => act.text,
                false => on_one_line(text),
            };
            let from = match is_from_code(command.event.call_id.as_deref()) {
                true => self.code_from,
                false => when.start,
            };
            self.shown.add(&act.does, (from, ended.end));
            let is_sure = || is_sure(&segments, runs, act.at, is_ok_there);
            // Also `for branch in a b; do git merge $branch; done`.
            let part = &segments[act.at];
            let has_merged = || {
                let is_each = part.times.is_some() && !part.each.is_empty();
                !has_failed && (is_sure() || (is_each && is_ok_there == Some(true)))
            };
            let has_variable = || part.words.iter().any(|word| word.contains(['$', '`']));
            let named = || match has_variable() {
                true => text.to_string(),
                false => part.words.join(" "),
            };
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
                    let usual = |folder: &Path| self.places.usual_of_pytest(folder);
                    let scope = scope.map(|scope| scope.with_usual(usual));
                    let old = scope.as_ref().and_then(|scope| scope.old);
                    let later = Later {
                        words: &segments[act.at].words,
                        folder: act.folder.as_deref(),
                        at: act.at,
                        when,
                    };
                    let built = old.and_then(|_| built(&self.builds, later));
                    let container = act.mounted.map(|mounted| Container {
                        mounted,
                        image: image(&self.builds, later),
                    });
                    self.runs.extend(run.zip(scope).map(|(run, scope)| Ran {
                        when: ended,
                        command: at,
                        shown,
                        result: result(run),
                        ran: run.tests(),
                        run: run.clone(),
                        scope,
                        built,
                        container,
                        place,
                        is_on_part: false,
                        is_after_arrival: false,
                        is_on_other: false,
                        copy_of: Vec::new(),
                        is_on_same: false,
                        is_on_undone: false,
                        is_on_older: false,
                        lost_tests: None,
                        before: Mark::default(),
                        came: Vec::new(),
                        came_in_part: Vec::new(),
                        is_apart: false,
                    }));
                }
                Does::Edit(paths) if paths.is_empty() => {
                    let has_failed = is_ok == Some(false) && act.at + 1 == segments.len();
                    let kind = match has_failed {
                        true => Kind::Possible,
                        false => Kind::Own,
                    };
                    let words = &segments[act.at].words;
                    let is_of_git = |command: &str| {
                        words[0] == "git" && words.iter().any(|word| word == command)
                    };
                    let is_abort = words.iter().any(|word| word == "--abort");
                    if is_of_git("revert") && !is_abort && !has_failed {
                        self.undoing.push(CanUndo {
                            when: ended,
                            place: place.clone(),
                            paths: None,
                        });
                    }
                    self.change(ended, place, kind, shown.clone());
                    if act.cuts {
                        self.can_cut(checkout.as_deref());
                    }
                    if is_of_git("revert") || is_abort {
                        self.forget_brought(when, checkout.as_deref(), None, From::Other);
                    } else if has_merged() {
                        let has = |options: &[&str]| {
                            words.iter().any(|word| options.contains(&word.as_str()))
                        };
                        let is_range = words.iter().any(|word| word.contains(".."));
                        let to = checkout.as_deref().unwrap_or(Path::new(""));
                        let patch = Patch::read_by(&segments, act.at);
                        let files: Vec<PathBuf> = match &patch {
                            Patch::Files(names) => names.iter().map(|name| to.join(name)).collect(),
                            _ => Vec::new(),
                        };
                        let changes = match patch {
                            Patch::Whole => Brought::Changes,
                            Patch::LastCommit => Brought::LastCommit,
                            Patch::Files(_) => Brought::ChangesOf(&files),
                        };
                        let (from, brought, kept) = match is_of_git("cherry-pick") {
                            true => {
                                let brought = match is_range {
                                    true => Brought::Commits,
                                    false => Brought::LastCommit,
                                };
                                let kept = match has(&["-n", "--no-commit"]) {
                                    true => Kept::Staged,
                                    false => Kept::Committed,
                                };
                                (named(), brought, kept)
                            }
                            false if has(&["--index", "--3way", "-3"]) => {
                                (text.to_string(), changes, Kept::Staged)
                            }
                            false => (text.to_string(), changes, Kept::No),
                        };
                        let way = Way {
                            when,
                            shown: &shown,
                            brought,
                            as_is: false,
                            kept,
                        };
                        self.bring(&from, checkout.as_deref(), way);
                    }
                }
                Does::Edit(paths) => {
                    let is_shown = !act.replaced.is_empty() && !act.cuts;
                    for path in paths.into_iter().filter(|path| !is_missing(path)) {
                        let lines = lines_of(&path, &act.replaced);
                        let parts = lines.parts();
                        let undoes = self.may_turn_around(when, &path, parts);
                        let chooses = is_shown.then(|| lines.chooses());
                        let chooses = self.can_choose(&path, &said_in(part), chooses);
                        let tests = self.edit_tests(when, &path, Some(&lines.tests()), act.cuts);
                        let tests = tests.choosing(chooses);
                        let skips = lines.skips();
                        let change = self.change_file(ended, path, None, skips, shown.clone());
                        if let Some(change) = change {
                            (change.parts, change.undoes) = (parts, undoes);
                            change.tests = tests;
                        }
                    }
                }
                Does::Write(paths) => {
                    for path in paths {
                        if matches!(extension(&path), Some("diff" | "patch")) {
                            self.versions.patches.insert(path.clone(), when);
                            let is_of_changes = matches!(part.words[0].as_str(), "diff" | "git");
                            let from = checkout.as_deref().filter(|_| is_of_changes);
                            self.note_patch(&path, from, &named());
                        }
                        // `touch a.test.ts` leaves what is in it.
                        let tests = act.cuts.then(|| {
                            let text = act.written.as_deref();
                            let new = text.map(|text| [(String::new(), text.to_string())]);
                            let new = new.map(|new| lines_of(&path, &new).tests().1);
                            let can_replace = self.can_replace(&path);
                            let chooses = self.can_choose_anew(&path, text);
                            let tests = self.write_tests(when, &path, new.as_deref(), can_replace);
                            tests.choosing(chooses)
                        });
                        self.write_file(ended, path, shown.clone(), tests.unwrap_or_default());
                    }
                }
                Does::Patch(path) => {
                    self.patched(when, path, place.as_ref());
                    self.change(ended, place, Kind::Own, shown.clone());
                    self.can_cut(checkout.as_deref());
                    if is_sure() {
                        let way = Way {
                            when,
                            shown: &shown,
                            brought: Brought::Changes,
                            as_is: false,
                            kept: Kept::No,
                        };
                        self.bring(text, checkout.as_deref(), way);
                    }
                }
                Does::Empty(paths) => {
                    for path in paths {
                        let (removed, tests) = self.take_away(&path, false);
                        self.write_tests(when, &path, Some(&[]), false);
                        if removed == Removed::Tests {
                            let removed = Some(Removed::Emptied);
                            let change = self.change_file(ended, path, removed, 0, shown.clone());
                            if let Some(change) = change {
                                change.tests = tests;
                            }
                        } else {
                            self.write_file(ended, path, shown.clone(), tests);
                        }
                    }
                }
                Does::Remove { paths, .. } if paths.is_empty() => {
                    self.change(ended, place, Kind::Own, shown);
                    self.can_cut(checkout.as_deref());
                    if let Some(change) = self.changes.last_mut() {
                        change.removed = Some(Removed::Other);
                    }
                }
                Does::Remove { paths, is_deep } => {
                    // `rm a.ts` alone, which failed.
                    let has_failed = is_ok == Some(false) && act.at + 1 == segments.len();
                    let is_all_gone = is_deep && is_sure();
                    for path in paths.into_iter().filter(|path| !is_missing(path)) {
                        let is_checkout =
                            || self.places.is_made(&path) || self.places.is_copy(&path);
                        if is_all_gone && is_checkout() {
                            self.drop_checkout(&path, when);
                            continue;
                        }
                        let (removed, tests) = match has_failed {
                            true => (Removed::Other, TestChange::default()),
                            false => self.take_away(&path, is_deep),
                        };
                        let change = self.change_file(ended, path, Some(removed), 0, shown.clone());
                        if let Some(change) = change {
                            change.tests = tests;
                        }
                    }
                }
                Does::Move { paths, to } => {
                    let paths: Vec<_> =
                        paths.into_iter().filter(|path| !is_missing(path)).collect();
                    if paths.is_empty() {
                        continue;
                    }
                    let is_sure = is_sure();
                    let is_made = paths.iter().all(|path| self.made.contains(path));
                    let back = paths
                        .iter()
                        .filter_map(|path| self.versions.of_copy(path, &to));
                    let back: Vec<_> = back.collect();
                    let by_git = segments[act.at]
                        .words
                        .first()
                        .is_some_and(|word| word == "git");
                    if back.is_empty() {
                        self.can_undo_by_copy(ended, &paths.iter().collect::<Vec<_>>(), &to);
                    }
                    if is_sure {
                        self.keep_copies(|reader| reader.bring_files(when, &paths, &to, &shown));
                    }
                    let mut there = TestChange::default();
                    let is_here = |path: &Path| is_inside(path, self.places.here());
                    let is_brought = is_sure && is_here(&to);
                    let is_brought = is_brought && !paths.iter().any(|path| is_here(path));
                    for path in &paths {
                        let (removed, gone, new) = self.move_tests(when, path, &to, by_git);
                        there = there.and(new);
                        // `mv ../fix/src/a.ts src/`: the project has it now.
                        if is_brought {
                            continue;
                        }
                        let path = path.clone();
                        let change = self.change_file(ended, path, Some(removed), 0, shown.clone());
                        if let Some(change) = change {
                            change.tests = gone;
                        }
                    }
                    if !back.is_empty() && back.len() == paths.len() {
                        for ((file, since), from) in back.iter().zip(&paths) {
                            self.bring_copy(ended, from, (file, *since), is_sure, &shown);
                        }
                        continue;
                    }
                    if is_made {
                        self.write_file(ended, to.clone(), shown, there);
                    } else if let Some(change) = self.change_file(ended, to.clone(), None, 0, shown)
                    {
                        change.tests = there;
                    }
                    for path in &paths {
                        self.versions.copied(path, &to, is_sure.then_some(when));
                    }
                }
                Does::Copy { paths, to } => {
                    let paths: Vec<_> =
                        paths.into_iter().filter(|path| !is_missing(path)).collect();
                    if !paths.is_empty() && !is_missing(&to) {
                        let is_sure = is_sure();
                        self.copy(ended, &paths, &to, is_sure, &shown);
                        self.note_copies(when, &paths, &to, is_sure);
                        if is_sure {
                            self.keep_copies(|reader| {
                                reader.bring_files(when, &paths, &to, &shown)
                            });
                        }
                    }
                }
                Does::MayEdit => {
                    self.change(when, place, Kind::Possible, shown);
                    if let Some(change) = self.changes.last_mut() {
                        change.sets_up = gets_ready(&part.words);
                    }
                    if act.cuts {
                        self.can_cut(checkout.as_deref());
                    }
                }
                Does::Merge | Does::Update => {
                    let said = said.next(&of_merge).filter(|_| is_said);
                    let as_is = said == Some(GitSaid::FastForward);
                    let kind = match act.does {
                        _ if said == Some(GitSaid::UpToDate) => continue,
                        Does::Merge => Kind::Merged { as_is },
                        _ => Kind::FromGit,
                    };
                    self.versions.forget_git(checkout.as_deref());
                    self.change(when, place, kind, shown.clone());
                    self.can_cut(checkout.as_deref());
                    if let Some(change) = self.changes.last_mut() {
                        // What is gone is what others decided.
                        change.tests.cut = None;
                    }
                    let words = &segments[act.at].words;
                    let has = |option: &str| words.iter().any(|word| word == option);
                    // `-s ours`: it takes nothing of the other branch.
                    let is_ours = words.iter().any(|word| {
                        matches!(word.as_str(), "ours" | "-sours" | "-Xours")
                            || word.ends_with("=ours")
                    });
                    if has("--abort") {
                        self.forget_brought(when, checkout.as_deref(), None, From::Other);
                    } else if has_merged() && !is_ours {
                        let way = Way {
                            when,
                            shown: &shown,
                            brought: Brought::Commits,
                            as_is,
                            kept: match has("--squash") || has("--no-commit") {
                                true => Kept::Staged,
                                false => Kept::Committed,
                            },
                        };
                        self.bring(&named(), checkout.as_deref(), way);
                        self.note_update(when, checkout.as_deref(), words);
                    }
                }
                Does::FromGit => {
                    self.versions.forget_git(checkout.as_deref());
                    self.change(when, place, Kind::FromGit, shown.clone());
                    // `git submodule update --init`
                    let sets_up = gets_ready(&part.words);
                    if let Some(change) = self.changes.last_mut() {
                        change.sets_up = sets_up;
                    }
                    self.can_cut(checkout.as_deref());
                    if !sets_up {
                        self.forget_brought(when, checkout.as_deref(), None, From::Other);
                    }
                    let updated = checkout.as_deref().filter(|_| !sets_up);
                    if let Some(checkout) = updated {
                        self.updates.switch(checkout, when, &part.words);
                    }
                    if !has_failed && is_sure() {
                        let way = Way {
                            when,
                            shown: &shown,
                            brought: Brought::Commits,
                            as_is: true,
                            kept: Kept::Committed,
                        };
                        self.bring(&named(), checkout.as_deref(), way);
                        if let Some(checkout) = updated {
                            self.note_update(when, Some(checkout), &part.words);
                            self.note_look(checkout, &part.words);
                        }
                        let is_new = new_branch(&part.words).is_some();
                        if let Some(checkout) = checkout.filter(|_| is_new) {
                            self.note_branch(&checkout, &part.words);
                        }
                    }
                }
                Does::Clean => {
                    // Files that the session made can be among them.
                    let has_new = self.has_new_files(checkout.as_deref());
                    if has_new {
                        self.versions.forget_git(checkout.as_deref());
                    }
                    self.change(when, place, Kind::FromGit, shown);
                    self.can_cut(checkout.as_deref());
                    if has_new {
                        self.forget_brought(when, checkout.as_deref(), None, From::Other);
                    } else if let Some(change) = self.changes.last_mut() {
                        change.sets_up = true;
                    }
                }
                Does::Restore { mut paths, from } => {
                    let is_sure = !has_failed && is_sure();
                    if paths.is_empty() {
                        paths.extend(checkout.clone());
                    }
                    paths.retain(|path| !is_missing(path));
                    for path in &paths {
                        let is_all = Some(path) == checkout.as_ref();
                        let own = Some(path.as_path()).filter(|_| !is_all);
                        self.forget_brought(when, checkout.as_deref(), own, from);
                    }
                    if is_sure && from == From::Other {
                        let way = Way {
                            when,
                            shown: &shown,
                            brought: Brought::Files(&paths),
                            as_is: false,
                            kept: Kept::Staged,
                        };
                        self.bring(&named(), checkout.as_deref(), way);
                        // `git reset --hard origin/main`
                        if paths.first() == checkout.as_ref() {
                            self.note_update(when, checkout.as_deref(), &part.words);
                        }
                    }
                    for path in paths {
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
                Does::Unstage => {
                    self.versions.forget_git(checkout.as_deref());
                    self.unstage_brought(checkout.as_deref());
                }
                Does::Commit { all } => {
                    let Some(checkout) = checkout else {
                        self.versions.forget_git(None);
                        continue;
                    };
                    // A hook can have stopped it, and that shows only here.
                    let is_said = said.next(&[GitSaid::Committed]).is_some();
                    let is_nothing = said.next(&[GitSaid::NothingToCommit]).is_some();
                    // `git status` and `git stash pop` say that too.
                    let mut words = segments.iter().flat_map(|part| &part.words);
                    let has_status = words.any(|word| matches!(word.as_str(), "status" | "stash"));
                    if !is_said && is_nothing && is_ok == Some(false) && !has_status {
                        continue;
                    }
                    let has_worked = has_worked(&segments, runs, act.at, is_ok_there);
                    let is_made = is_said || has_worked == Some(true);
                    if all {
                        self.versions.stage(&checkout, &[], when, is_made);
                    }
                    self.versions.commit(&checkout, is_made.then_some(when));
                    self.uncommitted.remove(&checkout);
                    let is_only_there =
                        self.clones.contains(&checkout) || self.places.is_for_copies(&checkout);
                    if !is_only_there && (is_made || has_worked.is_none()) {
                        self.delivered.insert(checkout.clone());
                    }
                    self.committed.insert(checkout);
                }
                Does::Push => {
                    let has_worked = has_worked(&segments, runs, act.at, is_ok_there);
                    let committed = checkout.filter(|checkout| {
                        has_worked != Some(false) && self.committed.contains(checkout)
                    });
                    if let Some(checkout) = committed {
                        self.delivered.insert(checkout.clone());
                        self.updates.push(checkout, when);
                    }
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
                        changed.any(|of| of.as_ref().is_some_and(|of| is_inside(of, path)))
                    };
                    let named = paths.clone().unwrap_or_default();
                    let paths = paths.filter(|_| has_changes);
                    let is_all = paths.as_ref().is_some_and(Vec::is_empty);
                    let is_known = paths.is_some_and(|paths| paths.iter().all(is_changed));
                    let since = checkout.as_ref();
                    let since = since.and_then(|checkout| self.versions.last_commit(checkout));
                    let changes = PutAway {
                        since,
                        when,
                        place,
                        is_saved: said.is_some(),
                    };
                    self.away.entry(checkout).or_default().push(Away {
                        changes,
                        shown,
                        named,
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
                    let has_worked = has_worked(&segments, runs, act.at, is_ok);
                    self.bring_back(when, place, said, has_worked, shown);
                }
                Does::ThrowAway => {
                    said.next(&[GitSaid::Dropped, GitSaid::NoEntry]);
                    if let Some(away) = self.last_away(&place) {
                        self.leave_away(away);
                    }
                }
                Does::NewCheckout {
                    from,
                    is_last,
                    is_clone,
                } => {
                    if let Some(folder) = &folder {
                        self.meant_for.remove(folder);
                        // What the session had there before is gone.
                        if self.is_used(folder) && !has_failed {
                            self.versions.forget_git(Some(folder));
                            let place = Some(self.place_at(folder));
                            self.change(when, place, Kind::FromGit, shown.clone());
                            self.can_cut(Some(folder));
                            self.forget_brought(when, Some(folder), None, From::Other);
                            self.updates.renew(folder, when);
                        }
                        self.note_branch(folder, &part.words);
                        if is_clone {
                            self.clones.insert(folder.clone());
                        }
                        if is_sure() {
                            // `git worktree add ../fix fix`
                            if !is_last {
                                let way = Way {
                                    when,
                                    shown: &shown,
                                    brought: Brought::Commits,
                                    as_is: true,
                                    kept: Kept::Committed,
                                };
                                // Not by a folder: `git worktree add /tmp/app
                                // main`, `git clone https://git.test/me/app`.
                                let branch = new_version(&part.words);
                                let branch = branch.and_then(|version| version.branch);
                                let command = match has_variable() {
                                    true => named(),
                                    false => branch.unwrap_or_default().to_string(),
                                };
                                self.bring(&command, Some(folder), way);
                            }
                            let from = (from.as_deref(), is_last);
                            self.note_checkout(when, folder, from, &part.words);
                        }
                    }
                }
                Does::NewBranch => {
                    if let Some(checkout) = &checkout {
                        self.note_branch(checkout, &part.words);
                        self.updates.switch(checkout, when, &part.words);
                    }
                }
                Does::DropBranches(names) => {
                    if !has_failed && is_sure() {
                        for checkout in self.branches.only_on(&names) {
                            let gone = self.taken_away.get(&checkout).copied();
                            let gone = gone.filter(|_| !self.has_given(&checkout));
                            if let Some(when) = gone {
                                self.drop_commits(&checkout);
                                if !self.committed.contains(&checkout) {
                                    self.dropped.insert(checkout, when);
                                }
                            }
                        }
                    }
                }
                Does::DropCheckout(path) => {
                    if is_ok == Some(true) && !has_failed && is_sure() {
                        self.drop_checkout(&path, when);
                    }
                }
            }
        }
    }

    /// Whether something was in the folder `checkout` before.
    fn is_used(&self, checkout: &Path) -> bool {
        let is_there = |place: &Place| is_same(&place.checkout, checkout);
        self.branches.has(checkout)
            || self.has_copies(checkout)
            || self
                .runs
                .iter()
                .any(|run| run.place.as_ref().is_some_and(is_there))
    }

    /// Whether the session made a file that git does not have, in `checkout` or
    /// in the project, of which that can be a copy.
    fn has_new_files(&self, checkout: Option<&Path>) -> bool {
        let checkouts = [checkout, Some(self.places.here())];
        self.made.iter().any(|path| {
            let mut around = checkouts.into_iter().flatten();
            let own = around.find(|checkout| is_inside(path, checkout));
            own.is_some_and(|own| self.versions.since(own, path, From::Index).is_none())
        })
    }

    /// The checkout in the folder `path` is taken away.
    fn drop_checkout(&mut self, path: &Path, when: When) {
        self.take_away(path, true);
        self.taken_away.insert(path.to_path_buf(), when);
        // Nothing else has what was committed in a detached worktree, a clone
        // or a copy.
        let is_only_there = self.meant_for.get(path) == Some(&MeantFor::Look)
            || self.clones.contains(path)
            || self.places.is_for_copies(path);
        if is_only_there {
            self.drop_commits(path);
        }
        if !self.committed.contains(path) {
            self.dropped.insert(path.to_path_buf(), when);
        }
    }

    /// What was committed in the checkout `path` is nowhere now, unless it was
    /// pushed.
    fn drop_commits(&mut self, path: &Path) {
        if !self.updates.is_pushed(path) {
            self.committed.remove(path);
            self.delivered.remove(path);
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
        let is_saved = away.changes.is_saved;
        if said == Some(GitSaid::NoEntry) && !is_saved {
            return;
        }
        self.note_copies_without(away.changes.when, place.as_ref());
        let is_back =
            said == Some(GitSaid::Dropped) || (said.is_none() && has_worked == Some(true));
        let is_known = away.is_all && (is_saved || is_back);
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
        } else if !away.named.is_empty() {
            for path in away.named {
                self.change_from_git(away.changes.when, path, From::Head, away.shown.clone());
            }
        } else {
            let PutAway { when, place, .. } = away.changes;
            let checkout = place.as_ref().map(|place| place.checkout.clone());
            self.change(when, place, Kind::FromGit, away.shown);
            self.can_cut(checkout.as_deref());
            if let Some(change) = self.changes.last_mut() {
                change.restored = checkout;
                change.is_put_back = true;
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
        // The others only add lines.
        let can_cut = has("write edit replace delete remove rename move apply patch modify update");
        let changes = can_cut || has("insert create append");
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
                let tests = self.edit_tests(when, &path, None, can_cut);
                if let Some(change) = self.change_file(when, path, None, 0, tool.to_string()) {
                    change.tests = tests;
                }
            }
            None => {
                let here = self.places.look_up(self.places.here());
                let checkout = here.checkout.clone();
                let kind = match is_of_files {
                    true => Kind::Own,
                    false => Kind::Possible,
                };
                self.change(when, Some(here), kind, tool.to_string());
                if is_of_files && can_cut {
                    self.can_cut(Some(&checkout));
                }
            }
        }
    }

    fn edit(&mut self, event: &ActivityEvent, edit: &Edit) {
        let when = self.when(event);
        let mut tests = TestChange::default();
        if let Some(from) = &edit.moved_from {
            let (removed, gone, there) = self.move_tests(when, from, edit.path, true);
            tests = there;
            let shown = edit.shown.to_string();
            let change = self.change_file(when, from.clone(), Some(removed), 0, shown);
            if let Some(change) = change {
                change.tests = gone;
            }
        }
        let (removed, own) = match edit.is_removal {
            true => {
                let (removed, gone) = self.take_away_by_edit(when, edit);
                (Some(removed), gone)
            }
            false => (None, self.tests_of(when, edit)),
        };
        tests = tests.and(own);
        let place = self.place_of(edit.path);
        // Whether it is in a temporary folder is not asked here: there can
        // be a checkout.
        let project = self.places.project(&place.checkout);
        let is_minor = needs_no_test(edit.path, project, self.home);
        let matters = || can_matter(edit.path, &place.checkout) || is_of_settings(edit.path);
        if is_minor && !matters() {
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
            is_put_back: false,
            is_new: self.made.contains(edit.path),
            skips: 0,
            shown: edit.shown.to_string(),
            tests,
            is_minor,
            sides: edit.sides,
            parts: edit.parts,
            undoes,
            gone: Vec::new(),
            is_turned_by_edit: false,
            came: Vec::new(),
            went: Vec::new(),
            origin: None,
            sets_up: false,
        });
    }

    fn place_of(&self, path: &Path) -> Place {
        self.places.look_up(path.parent().unwrap_or(path))
    }

    /// A command made the file at `path`, or wrote it whole.
    fn write_file(&mut self, when: When, path: PathBuf, shown: String, tests: TestChange) {
        // Without one it can be a folder that was there: `cp a.ts src`.
        if path.extension().is_some() && !self.seen.contains(&path) {
            self.made.insert(path.clone());
        }
        if let Some(change) = self.change_file(when, path, None, 0, shown) {
            change.tests = tests;
        }
    }

    /// git put another version of the file or folder at `path` there.
    fn change_from_git(&mut self, when: When, path: PathBuf, from: From, shown: String) {
        let is_file = path.extension().is_some();
        let place = self.place_at(&path);
        self.versions.forget_copy(&path);
        let chooses = self.can_bring_other_tests(&path, &place.checkout);
        let mut tests = self.forget_tests(&path).choosing(chooses);
        if from != From::Other {
            // Tests that git did not have yet: see [`undone`].
            tests.cut = None;
        }
        self.change(when, Some(place), Kind::FromGit, shown);
        if let Some(change) = self.changes.last_mut() {
            change.path = is_file.then(|| path.clone());
            change.restored = Some(path);
            change.is_put_back = from != From::Other;
            change.tests = tests;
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
        // `cp -r src ../try` changes nothing next to that folder.
        let place = match self.places.is_checkout(&path) {
            true => self.places.look_up(&path),
            false => self.place_of(&path),
        };
        let checkout = place.checkout.as_path();
        let is_minor = needs_no_test(&path, self.places.project(checkout), self.home);
        let matters = || can_matter(&path, checkout) || is_of_settings(&path);
        if is_made_by_a_build(&path, checkout) || (is_minor && !matters()) {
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
            is_put_back: false,
            skips,
            shown,
            tests: TestChange::default(),
            is_minor,
            sides: None,
            parts: None,
            undoes: None,
            gone: Vec::new(),
            is_turned_by_edit: false,
            came: Vec::new(),
            went: Vec::new(),
            origin: None,
            sets_up: false,
        });
        self.changes.last_mut()
    }

    /// A change of files that the record does not name.
    fn change(&mut self, when: When, place: Option<Place>, kind: Kind, shown: String) {
        if let (Some(place), Kind::Own) = (&place, kind) {
            self.uncommitted.insert(place.checkout.clone());
        }
        let checkout = place.as_ref().map(|place| place.checkout.as_path());
        if let Some(checkout) = checkout.filter(|checkout| self.places.is_for_trying(checkout)) {
            self.versions.forget_copies_in(checkout);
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
            is_put_back: false,
            is_new: false,
            skips: 0,
            shown,
            tests: TestChange::default(),
            is_minor: false,
            sides: None,
            parts: None,
            undoes: None,
            gone: Vec::new(),
            is_turned_by_edit: false,
            came: Vec::new(),
            went: Vec::new(),
            origin: None,
            sets_up: false,
        });
    }

    /// Leaves out what the session made and took away again, when nothing
    /// ran on it in between that can miss it: `cat > /tmp/try.py`, `rm`.
    fn forget_what_came_and_went(&mut self) {
        // The first change of each file, and the last one.
        let mut changed: HashMap<&Path, (&Change, &Change)> = HashMap::new();
        for change in &self.changes {
            if let Some(path) = &change.path {
                changed.entry(path).or_insert((change, change)).1 = change;
            }
        }
        let is_gone = |(path, (made, change)): (&Path, (&Change, &Change))| {
            if !change.is_new || change.removed.is_none() {
                return false;
            }
            let between = made.when.order()..change.when.order();
            let runs = self.runs.iter().filter(|run| {
                let at = run.when.order();
                at > between.start && at < between.end
            });
            let mut runs = runs.peekable();
            // No other file can need a test, or what is no code.
            let is_needed = is_code(path) && holds_tests(path) != Some(true);
            let is_missed = is_needed && runs.peek().is_some();
            // Tests that it took with it can be those that failed.
            let has_failed = |run: &Ran| {
                let is_open = matches!(run.result, Some(RunResult::Failed | RunResult::Unknown));
                run.is_test() && is_open && run.can_have_run(path)
            };
            let is_hidden = change.tests.cut.is_some() && runs.any(has_failed);
            !is_missed && !is_hidden
        };
        let gone = changed.into_iter().filter(|of_file| is_gone(*of_file));
        let gone: HashSet<PathBuf> = gone.map(|(path, _)| path.to_path_buf()).collect();
        self.changes.retain(|change| {
            let path = change.path.as_ref();
            !path.is_some_and(|path| gone.contains(path))
        });
    }

    /// See [`Work::removed`].
    fn removed(&self) -> HashSet<PathBuf> {
        let mut removed = HashSet::new();
        for change in &self.changes {
            if let Some(path) = &change.path {
                match change.removed {
                    Some(_) => removed.insert(path.clone()),
                    None => removed.remove(path),
                };
            }
        }
        removed
    }

    /// A script that is called a check and that once ran tests, by its output,
    /// has them each time, also when it ends before them: `./check.sh`.
    /// Returns their commands.
    fn settle_scripts(&mut self) -> HashSet<usize> {
        let mut with_tests: Vec<Scope> = Vec::new();
        for run in &self.runs {
            let is_new = run.run.kind == CheckKind::Test
                && run.scope.kind == CheckKind::Check
                && !with_tests
                    .iter()
                    .any(|known| known.is_same_check(&run.scope));
            if is_new {
                with_tests.push(run.scope.clone());
            }
        }
        let mut settled = HashSet::new();
        for run in &mut self.runs {
            if with_tests
                .iter()
                .any(|known| known.is_same_check(&run.scope))
            {
                run.scope.kind = CheckKind::Test;
                run.run.kind = CheckKind::Test;
                settled.insert(run.command);
            }
        }
        settled
    }

    fn finish(mut self) -> Work {
        for (_, away) in std::mem::take(&mut self.away) {
            for away in away {
                self.leave_away(away);
            }
        }
        self.changes.sort_by_key(|change| change.when.order());
        let by_script = self.settle_scripts();
        self.leave_out_what_is_undone();
        let removed = self.removed();
        self.forget_what_came_and_went();
        self.leave_out_what_went();
        self.bring_runs();
        let asides = self.asides();
        let mut checkouts = self.worked_on(&asides);
        let own = self.own_checkouts(&checkouts, &asides);
        checkouts.extend(own.iter().cloned());
        let given = self.given();
        self.keep_what_went(&checkouts);
        let arrivals = self.arrivals(&checkouts);
        self.leave_out_copies(&checkouts, &arrivals, &asides, &given);
        let is_own = |place: &Option<Place>| {
            let place = place.as_ref();
            place.is_some_and(|place| own.contains(&place.checkout))
        };
        let has_come = |(_, to): &(At, PathBuf)| {
            let arrival = arrivals.get(to);
            checkouts.contains(to) || arrival.is_some_and(|arrival| arrival.sure.is_some())
        };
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
        let passes = passes_by_checkout(&self.runs);
        let is_tested_since = |change: &Change, when: When| {
            let checkout = change.place.as_ref().map(|place| place.checkout.as_path());
            let there = checkout.and_then(|checkout| passes.get(checkout));
            there.into_iter().flatten().any(|run| {
                run.when.order() > when.order()
                    && gap(run, change, when, &self.runs, &self.places).is_none()
            })
        };
        let is_tested = |change: &Change| is_tested_since(change, change.when);
        let is_untested = |change: &Change| {
            let can_be = |checkout: PathBuf| {
                self.places.is_made(&checkout) || self.places.is_unknown(&checkout)
            };
            apart(&change.place).is_some_and(can_be)
                && change.is_of_code()
                && change.removed.is_none()
                && !is_tested(change)
                && !change.came.iter().any(has_come)
        };
        // The commands that brought something that nothing tested before.
        let untested = self.changes.iter().filter(|change| !change.came.is_empty());
        let untested = untested.filter(|change| !is_tested(change));
        let brought = untested.flat_map(|change| {
            let came = change.came.iter();
            came.map(|(at, _)| (*at, change.path.clone()))
        });
        let brought: HashSet<(At, Option<PathBuf>)> = brought.collect();
        let is_brought: HashSet<At> = brought.iter().map(|(at, _)| *at).collect();
        // The runs that failed there, and that a later one there shows to pass.
        let is_fixed = |(at, run): &(usize, &Ran)| {
            let is_later_pass = |later: &Ran| {
                later.has_passed()
                    && apart(&later.place) == apart(&run.place)
                    && later.scope.rerun_of(&run.scope) == Relation::Covers
                    && self.is_mended(&given, run, later)
            };
            run.result == Some(RunResult::Failed)
                && apart(&run.place).is_some()
                && self.runs[at + 1..].iter().any(is_later_pass)
        };
        let runs = self.runs.iter().enumerate().filter(is_fixed);
        let fixed: HashSet<(u32, usize)> = runs.map(|(_, run)| run.when.order()).collect();
        // Whether something at `place` is about the work. What ran around one of
        // the checkouts is about that one, and around several of no known one.
        // `path`: what it changed, when that is known. `cp -r src ../other` is
        // about nothing next to that.
        let is_kept = |place: &mut Option<Place>, path: Option<&Path>| match place {
            Some(at) if !checkouts.contains(&at.checkout) => {
                let inside = |checkout: &&PathBuf| {
                    let is_in =
                        |path: &Path| is_inside(path, checkout) || is_inside(checkout, path);
                    self.places.is_around(at, checkout) && path.is_none_or(is_in)
                };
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
        let last_test = self.runs.iter().rev().find(|run| {
            let place = run.place.as_ref();
            run.is_test() && place.is_some_and(|place| checkouts.contains(&place.checkout))
        });
        let last_test = last_test.map(|run| run.when);
        // `./gen.sh` in the project, when the work was done in a worktree and
        // tested there before.
        let is_after_all = |change: &Change| {
            let place = change.place.as_ref();
            change.kind == Kind::Possible
                && !change.sets_up
                && place.is_some_and(|place| is_same(&place.checkout, self.places.here()))
                && last_test.is_some_and(|last| change.when.is_after(last))
        };
        let is_about = |change: &mut Change| {
            if is_after_all(change) {
                return true;
            }
            if is_dropped(change.when, &change.place) {
                return false;
            }
            let arrival = arrival(&change.place);
            if arrival.is_some_and(|arrival| is_since(change.when, arrival.sure)) {
                // What the tests ran on is there as it was.
                let at = change.when.order();
                return change.kind != Kind::Merged { as_is: true }
                    || match &change.origin {
                        Some(origin) => brought.contains(&(at, Some(origin.path.clone()))),
                        None => is_brought.contains(&at),
                    };
            }
            if is_untested(change) {
                // It is not known of which project the tests are.
                change.skips = 0;
                return true;
            }
            is_kept(&mut change.place, change.path.as_deref())
        };
        self.changes.retain_mut(is_about);
        let mut turned_elsewhere = Vec::new();
        let mut has_edits_elsewhere = false;
        self.turned.retain_mut(|change| {
            let place = change.place.clone();
            let is_kept = is_about(change);
            let is_one = |place: &Place| {
                let own = place.checkout.as_path();
                let is_known = own == self.places.here() || self.places.is_made(own);
                (is_known || asides.has(own)) && !asides.is_left_out(own)
            };
            if !is_kept && place.as_ref().is_some_and(is_one) {
                let mut change = change.clone();
                change.place = place;
                has_edits_elsewhere |= change.is_edit();
                if !is_tested_since(&change, change.turned()) {
                    turned_elsewhere.push(change);
                }
            }
            is_kept
        });
        // The work still has what is put away in a copy of it.
        let is_of_copy = |place: &Option<Place>| {
            let place = place.as_ref().filter(|place| own.contains(&place.checkout));
            place.is_some_and(|place| self.places.is_copy(&place.checkout))
        };
        self.put_away
            .retain_mut(|away| !is_of_copy(&away.place) && is_kept(&mut away.place, None));
        let mut last_in = HashMap::new();
        for run in &self.runs {
            if let Some(place) = &run.place {
                last_in.insert(place.checkout.clone(), run.when.order());
            }
        }
        let mut tests_elsewhere = None;
        let mut failed_elsewhere = None;
        let mut left_out = Vec::new();
        self.runs.retain_mut(|run| {
            let arrival = arrival(&run.place).filter(|_| !run.is_on_other);
            let is_sure = arrival.is_some_and(|arrival| is_since(run.when, arrival.sure));
            let can_be = arrival.is_some_and(|arrival| is_since(run.when, arrival.possible));
            run.is_on_part |= can_be && !is_sure;
            let is_there = is_sure || can_be || run.is_on_same;
            run.is_after_arrival |= is_there;
            let is_kept = is_there || is_kept(&mut run.place, None);
            run.is_apart = is_own(&run.place);
            run.came.retain(has_come);
            run.came_in_part.retain(has_come);
            let is_elsewhere = !is_kept || run.is_on_part || run.is_apart;
            if let Some(result) = run.result.filter(|_| run.has_tested() && is_elsewhere) {
                tests_elsewhere = Some((run.command, result));
            }
            if !is_kept {
                left_out.extend(run.left_out());
            }
            let is_fixed = fixed.contains(&run.when.order());
            if !is_kept && run.is_test() && run.result == Some(RunResult::Failed) && !is_fixed {
                failed_elsewhere = Some((run.when, run.command));
            }
            is_kept
        });
        for change in self.changes.iter_mut().chain(&mut self.turned) {
            change.came.retain(has_come);
            if is_own(&change.place) {
                // It keeps the card from saying that the tests passed, and
                // raises no flag.
                change.file = None;
                change.skips = 0;
                change.removed = change.removed.map(|_| Removed::Other);
            }
        }
        self.look_at_unread();
        let work = Work {
            shown: std::mem::take(&mut self.shown).sorted(),
            runs: self.runs,
            standings: Vec::new(),
            moves: Moves::default(),
            changes: self.changes,
            turned: self.turned,
            turned_elsewhere,
            has_edits_elsewhere,
            dropped: self.dropped,
            put_away: self.put_away,
            tests_elsewhere,
            in_part: HashSet::new(),
            by_script,
            failed_elsewhere,
            left_out,
            last_in,
            undoing: self.undoing,
            unseen: self.unseen,
            restored: self.restored,
            known: self.known,
            removed,
            places: self.places,
        };
        work.settle_undone().with_doubtful_runs().compare()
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
    // Also in a copy that had the same code.
    let is_of_copy = |other: &Ran| {
        let own = change.place.as_ref().map(|place| &place.checkout);
        own.is_some_and(|own| other.copy_of.contains(own))
    };
    let is_test_of_it = |other: &Ran| {
        let knows = path.map_or_else(
            || is_there(other) || is_of_copy(other),
            |path| other.knows(path),
        );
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
    let folder = folder.filter(|_| run.scope.is_for_a_package());
    let package = match folder.map(|folder| places.manifest(folder)) {
        Some(Manifest::Package(name)) => Some(name),
        _ => None,
    };
    let is_of_root = |path: &Path| {
        let root = run.scope.is_without_its_root();
        root.is_some_and(|root| !places.is_in_package_of(root, path))
    };
    // `pytest tests`, and the file is in `api`, which has its own.
    let has_nearer_tests = |path: &Path| {
        let beside = run.scope.tests_beside(path);
        beside.is_some_and(|root| places.has_nearer_tests(&root, path))
    };
    let part = match path {
        Some(path) if is_of_root(path) => Some(Part::Packages),
        Some(path) if has_nearer_tests(path) => Some(Part::Chosen),
        _ => run.scope.part_for(path, package.as_deref()),
    };
    if let Some(part) = part {
        let is_test = run.is_test();
        return Some(Gap::Part { part, is_test });
    }
    let checkout = change.place.as_ref().map(|place| place.checkout.as_path());
    let has_it = |container: &Container| {
        let changed = path.or(checkout);
        changed.is_some_and(|changed| container.has(changed, when))
    };
    if run
        .container
        .as_ref()
        .is_some_and(|container| !has_it(container))
    {
        return Some(Gap::Old(Old::Container));
    }
    let is_built = run.built.is_some_and(|built| !can_miss(built, when));
    let is_old = |old: &Old| match old {
        // A script runs what is in the language of scripts as it is.
        Old::Program => !is_built && path.is_some_and(is_compiled),
        _ => !is_built,
    };
    run.scope.old.filter(is_old).map(Gap::Old)
}

/// Whether the file at `path` is code that is built before it can run.
fn is_compiled(path: &Path) -> bool {
    const LANGUAGES: &[&str] = &[
        "adb", "asm", "c", "cc", "cpp", "cs", "cu", "cxx", "d", "f90", "fs", "go", "h", "hh",
        "hpp", "hs", "hxx", "java", "kt", "m", "ml", "mm", "nim", "pas", "rs", "s", "scala",
        "swift", "zig",
    ];
    extension(path).is_some_and(|extension| LANGUAGES.contains(&extension))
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

/// What is in a patch that comes through a pipe.
enum Patch<'a> {
    /// All that changed, as far as is known.
    Whole,
    /// `git show fix | git apply`
    LastCommit,
    /// `git diff -- src/a.ts | git apply`
    Files(Vec<&'a str>),
}

impl<'a> Patch<'a> {
    /// The one that the command at `at` gets.
    fn read_by(segments: &'a [Segment], at: usize) -> Self {
        let before = at.checked_sub(1).map(|before| &segments[before]);
        let words = before.filter(|before| before.op == "|");
        let words = words.map_or(&[][..], |before| before.words.as_slice());
        let has = |options: &[&str]| words.iter().any(|word| options.contains(&word.as_str()));
        let is_code = |word: &&String| is_code(Path::new(word.as_str()));
        let files: Vec<&String> = match words.iter().position(|word| word == "--") {
            Some(end) => words[end + 1..].iter().collect(),
            None => words.iter().filter(is_code).collect(),
        };
        if !files.is_empty() {
            let names = files.into_iter().map(|name| name.trim_start_matches("./"));
            return Self::Files(names.collect());
        }
        match has(&["show"]) || (has(&["format-patch", "log"]) && has(&["-1", "-n1"])) {
            true => Self::LastCommit,
            false => Self::Whole,
        }
    }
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

/// Whether the file at `path` has settings of the tests.
fn is_of_settings(path: &Path) -> bool {
    let chooses = Chooses::of(&path.to_string_lossy());
    chooses.is_some_and(|chooses| chooses.settings().is_some())
}

/// What a command says: its words, and the text on its input.
fn said_in(segment: &Segment) -> String {
    let texts = segment.redirects.iter();
    let texts = texts.filter(|from| from.kind == RedirectKind::Text);
    let texts = texts.map(|from| from.target.as_str());
    let texts = texts.chain(segment.input.as_deref());
    let words = segment.words.join(" ");
    std::iter::once(words.as_str())
        .chain(texts)
        .collect::<Vec<_>>()
        .join("\n")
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
