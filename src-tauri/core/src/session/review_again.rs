//! What else can have run the tests of the work, for [`super::review_work`].
//!
//! That tests were not run again after a failure or an edit is a flag only
//! when it is sure. What is no known run, and can have been one all the same
//! ([`super::super::review_unseen`]), is kept here, with when it ran and how
//! it ended. So is a known run when the record does not show on which of the
//! changes it ran, and a subagent whose own record is not there.

use super::super::activity::{ActivityDetail, ActivityEvent, ActivityStatus};
use super::super::review::is_same;
use super::super::review_launchers::launched;
use super::super::review_runners::tool_name;
use super::super::review_runs::Went;
use super::super::review_unseen::{can, starts_a_script, starts_others, tool_can, Can};
use super::super::shell::Segment;
use super::super::shell_edits::{on_one_line, shown_words, Act};
use super::undone::{has_run, has_worked, is_in_background, is_skipped, works};
use super::updates::CanHave;
use super::{result, At, Change, Command, Moves, Place, Ran, Reader, RunResult, Unit, When, Work};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Something that can have run tests or a check, and that the card does not
/// know as such a run.
pub(super) struct UnseenRun {
    when: When,
    can: Can,
    /// Its name in a sentence: "`./verify.sh`".
    shown: String,
    /// The program with its arguments, by which the same one is known again.
    words: String,
    /// `None`: that is not known.
    has_worked: Option<bool>,
    /// The command ended with an error, and no known run in it failed.
    can_have_failed: bool,
    /// What came of it, of a test run that the card knows, when the record does
    /// not show on which of the changes it ran.
    result: Option<RunResult>,
    /// It ran in a copy of the work that can have other code.
    only_in: Option<InCopy>,
}

/// What a run in a copy of the work can say something about.
pub(super) struct InCopy {
    /// What ran in this checkout, that of the copy.
    pub checkout: Option<PathBuf>,
    /// What git can have brought there.
    pub can_have: Option<CanHave>,
    pub copied: Option<Copies>,
}

/// The files and folders of the work that were copied to another checkout, and
/// when.
pub(super) struct Copies {
    pub of: Rc<HashMap<PathBuf, Vec<At>>>,
    /// The checkouts that they came from.
    pub from: Vec<PathBuf>,
    /// The last time before the run.
    pub last: At,
    /// When the last of the changes that came with them was made, or can have
    /// been.
    pub changed: Option<At>,
}

impl Copies {
    /// Whether what was done to the file at `path` at `when` came with them.
    fn has(&self, when: When, path: &Path) -> bool {
        path.ancestors().any(|own| {
            let mut copied = self.of.get(own).into_iter().flatten();
            copied.any(|at| when.order() < *at && *at <= self.last)
        })
    }
}

/// The last thing that can have run the tests of the work.
pub(in super::super) struct Unseen<'a> {
    /// Its name in a sentence.
    pub shown: &'a str,
    /// It did run tests, and with this result. The record does not show on
    /// which of the changes.
    pub result: Option<RunResult>,
}

/// A file that was edited after a run.
pub(in super::super) struct EditedFile {
    /// Its index on the card.
    pub file: usize,
    /// Something can have tested it since.
    pub can_be_tested: bool,
}

/// The agent of what a subagent without a record did.
const UNREAD: Option<usize> = Some(usize::MAX);

/// The program of a part of a command with its arguments, by which the same one
/// is known again.
fn same_words(segment: &Segment) -> String {
    let program = launched(&segment.words).and_then(|words| words.split_first());
    let same = program.map(|(program, args)| [&[tool_name(program)], args].concat());
    same.unwrap_or_default().join(" ")
}

impl Reader<'_> {
    /// Notes which of the parts `segments` of a command, which do `acts`, are
    /// no known test run and can have been one.
    pub(super) fn look_for_unseen(
        &mut self,
        command: &Command,
        segments: &[Segment],
        acts: &[Act],
    ) {
        let ActivityDetail::Command { status, .. } = &command.event.detail else {
            return;
        };
        let facts = command.event.call_id.as_ref();
        let facts = facts.and_then(|id| self.record.facts.commands.get(id));
        if facts.is_some_and(|facts| facts.refused) {
            return;
        }
        let in_background = facts.is_some_and(|facts| facts.background);
        let of_command = self.when(command.event);
        let when = |at: usize| When {
            part: acts.partition_point(|act| act.at < at),
            end: if in_background {
                i64::MAX
            } else {
                of_command.end
            },
            ..of_command
        };
        if command.text.is_none() {
            self.unseen.push(UnseenRun {
                when: when(0),
                can: Can::Test,
                shown: "a command that the record does not show".to_string(),
                words: String::new(),
                has_worked: None,
                can_have_failed: false,
                result: None,
                only_in: None,
            });
        }
        let runs = command.outcome.as_ref().map(|outcome| &outcome.runs);
        let runs = runs.map_or(&[][..], Vec::as_slice);
        let parts = (0..segments.len()).filter(|at| !is_skipped(segments, runs, *at));
        let parts: Vec<usize> = parts.collect();
        let known = parts.iter();
        let mut found: BTreeMap<usize, Can> = known
            .filter_map(|at| Some((*at, can(&segments[*at])?)))
            .collect();
        // Its output shows the result of tests. Of the parts that can have
        // printed that, it is the last one.
        let shown = facts.and_then(|facts| facts.shows_tests);
        let is_test = |(_, can): &(&usize, &Can)| **can == Can::Test;
        let shown = shown.and_then(|result| {
            let named = found.iter().rfind(is_test).map(|(at, _)| *at);
            let at = named.or_else(|| segments.iter().rposition(starts_others))?;
            Some((at, result))
        });
        found.extend(shown.map(|(at, _)| (at, Can::Test)));

        // The last of its own tests, when its words at the end say so. A
        // script can have some too that is called something else, and then has
        // them each time.
        let says_failed = facts.is_some_and(|facts| facts.says_failed);
        let named = found.iter().rfind(is_test).map(|(at, _)| *at);
        let script = || parts.iter().rfind(|at| starts_a_script(&segments[**at]));
        let says_failed = says_failed.then(|| named.or_else(|| script().copied()));
        let says_failed = says_failed.flatten();
        if let Some(at) = says_failed {
            self.with_tests.insert(same_words(&segments[at]));
        }
        let has_tests = |at: &&usize| {
            !self.with_tests.is_empty() && self.with_tests.contains(&same_words(&segments[**at]))
        };
        let with_tests = parts.iter().filter(has_tests);
        found.extend(with_tests.map(|at| (*at, Can::Test)));

        let is_ok = match status {
            Some(ActivityStatus::Ok) => Some(true),
            Some(ActivityStatus::Error) => Some(false),
            _ => None,
        };
        let is_ok = is_ok.filter(|_| !in_background);
        let failed = |run: &Went| matches!(run, Went::Failed(_) | Went::NotRun { failed: true });
        let is_explained = runs.iter().any(|run| failed(&run.went));
        for (at, can) in found {
            // The shell found no such program.
            if at + 1 == segments.len() && matches!(command.exit_code, Some(126 | 127)) {
                continue;
            }
            let run = runs.iter().find(|run| run.at == at);
            let result = match shown {
                Some((of, result)) if of == at => Some(result),
                _ => run.and_then(result),
            };
            let after = &segments[at + 1..];
            // `./verify.sh && echo done`
            let is_last = segments[at..segments.len() - 1]
                .iter()
                .all(|part| part.op == "&&")
                && after.iter().all(works);
            let is_error = is_ok == Some(false) && !is_explained && !is_in_background(segments, at);
            let has_worked = match result {
                Some(RunResult::Passed) => Some(true),
                Some(RunResult::Failed) => Some(false),
                Some(RunResult::Unknown) => None,
                // Its own words, also when it ends with 0 all the same.
                None if says_failed == Some(at) || (is_error && is_last) => Some(false),
                None => has_worked(segments, runs, at, is_ok).filter(|worked| *worked),
            };
            let can_have_failed = run.is_none() && (is_error || has_worked == Some(false));
            // It is said that this ran, or that it failed.
            let is_known = has_run(segments, runs, at, is_ok)
                && (!can_have_failed || has_worked == Some(false));
            let shown = match is_known {
                true => shown_words(&segments[at].words),
                false => on_one_line(command.text.unwrap_or_default()),
            };
            self.unseen.push(UnseenRun {
                when: when(at),
                can,
                shown: format!("`{shown}`"),
                words: same_words(&segments[at]),
                has_worked,
                can_have_failed,
                result: None,
                only_in: None,
            });
        }
    }

    /// A tool of a server: `mcp__XcodeBuildMCP__test_sim`.
    pub(super) fn look_at_tool(
        &mut self,
        event: &ActivityEvent,
        tool: &str,
        status: Option<ActivityStatus>,
    ) {
        let Some(can) = tool_can(tool) else {
            return;
        };
        let has_failed = status == Some(ActivityStatus::Error);
        self.unseen.push(UnseenRun {
            when: self.when(event),
            can,
            shown: format!("`{tool}`"),
            words: tool.to_string(),
            // That it answered says nothing about the tests.
            has_worked: has_failed.then_some(false),
            can_have_failed: has_failed,
            result: None,
            only_in: None,
        });
    }

    /// The subagents whose own record is not there.
    pub(super) fn look_at_unread(&mut self) {
        for end in &self.record.unread {
            let at = end.unwrap_or(i64::MAX);
            self.unseen.push(UnseenRun {
                when: When {
                    agent: UNREAD,
                    seq: u32::MAX,
                    part: 0,
                    start: at,
                    end: at,
                },
                can: Can::Test,
                shown: "a subagent whose record is not there".to_string(),
                words: String::new(),
                has_worked: None,
                can_have_failed: false,
                result: None,
                only_in: None,
            });
        }
    }
}

impl UnseenRun {
    /// `run`, which the card knows, when it is not known on which of the
    /// changes it ran.
    fn of(run: &Ran) -> Self {
        Self {
            when: run.when,
            // A check says no more about the tests than a build does.
            can: if run.is_test() { Can::Test } else { Can::Build },
            shown: format!("`{}`", run.shown),
            words: String::new(),
            has_worked: match run.result {
                Some(RunResult::Passed) => Some(true),
                Some(RunResult::Failed) => Some(false),
                _ => None,
            },
            can_have_failed: false,
            result: run.result,
            only_in: None,
        }
    }

    /// `run`, in a copy of the work that can have other code.
    pub(super) fn on_a_copy(run: &Ran, there: InCopy) -> Self {
        Self {
            only_in: Some(there),
            ..Self::of(run)
        }
    }

    /// Whether it can have done what `run` did, or, for a check, some of it.
    fn can_be(&self, is_test: bool) -> bool {
        !is_test || self.can == Can::Test
    }

    /// Whether it says something about what ran at `place`. `None`: about the
    /// work.
    fn is_about(&self, place: Option<&Place>) -> bool {
        self.only_in.as_ref().is_none_or(|copy| {
            let both = copy.checkout.as_ref().zip(place);
            both.is_some_and(|(checkout, place)| is_same(&place.checkout, checkout))
        })
    }

    /// Whether what it ran on can have what `change` was about, as it was done
    /// or undone at `when`.
    fn can_have(&self, change: &Change, when: When) -> bool {
        self.only_in.as_ref().is_none_or(|copy| {
            let brought = copy.can_have.as_ref().zip(change.place.as_ref());
            let copied = copy.copied.as_ref().zip(change.path.as_ref());
            brought.is_some_and(|(brought, place)| brought.has(when, place))
                || copied.is_some_and(|(copied, path)| copied.has(when, path))
        })
    }
}

impl Work {
    /// Adds the runs of which the record does not show on which of the changes
    /// they ran.
    pub(super) fn with_doubtful_runs(mut self) -> Self {
        let is_doubtful = |run: &&Ran| run.result.is_some() && run.is_on_part && !run.is_on_undone;
        let doubtful = self.runs.iter().filter(is_doubtful);
        self.unseen.extend(doubtful.map(UnseenRun::of));
        self.unseen.sort_by_key(|unseen| unseen.when.order());
        self
    }

    /// The last thing after `run`, in another command, that can have run the
    /// same again, and is not known to have failed.
    pub(super) fn again(&self, run: &Ran) -> Option<&UnseenRun> {
        let mut latest_first = self.unseen.iter().rev();
        latest_first.find(|unseen| {
            unseen.can_be(run.is_test())
                && (unseen.is_about(run.place.as_ref()) || self.can_be_mended(run, unseen))
                && unseen.has_worked != Some(false)
                && unseen.when.order().0 != run.when.order().0
                && unseen.when.follows(run.when) != Some(false)
        })
    }

    /// Whether something was done to the work after `run` that `unseen`, in a
    /// copy of it, can have had.
    fn can_be_mended(&self, run: &Ran, unseen: &UnseenRun) -> bool {
        let Some(copy) = &unseen.only_in else {
            return false;
        };
        let since = run.when.order();
        let by_git = copy.can_have.as_ref().is_some_and(|brought| {
            let (of, until) = (brought.of(), Some(brought.until()));
            run.code_of().any(|own| is_same(own, of))
                && Moves::has(&self.moves.changed, of, since, until)
        });
        by_git
            || copy.copied.as_ref().is_some_and(|copied| {
                copied.changed.is_some_and(|changed| since < changed)
                    && run.code_of().any(|own| copied.from.contains(own))
            })
    }

    /// [`Self::again`], of the last run of a command, which failed: to be read
    /// after "The last test run failed, but".
    pub fn can_have_run_again(&self, unit: &Unit) -> Option<String> {
        let run = &self.runs[unit.last];
        let again = self.again(run)?;
        let shown = &again.shown;
        let other = self.other(again.when, again.can == Can::Test, unit);
        Some(match again.result {
            Some(RunResult::Passed) => {
                format!("{other} passed ({shown}), and the record does not show on which changes")
            }
            Some(_) => format!("the result of {other} is not known ({shown})"),
            None => {
                let tests = if unit.for_tests { "the tests" } else { "it" };
                let when = match again.when.follows(run.when) {
                    Some(true) => "after it",
                    _ => "at the same time",
                };
                format!("{shown} ran {when} and may have run {tests} again")
            }
        })
    }

    /// The last thing that can have tested, or checked, `change`, which was done
    /// or undone at `when`, as a sentence names it.
    pub(super) fn can_have_tested(
        &self,
        change: &Change,
        when: When,
        is_test: bool,
    ) -> Option<String> {
        let latest_first = self.unseen.iter().rev();
        let mut tested = latest_first
            .filter(|unseen| unseen.can_be(is_test) && unseen.can_have(change, when))
            .filter(|unseen| unseen.when.follows(when) != Some(false));
        tested.next().map(|unseen| match unseen.only_in {
            Some(_) => format!("a run in another folder ({})", unseen.shown),
            None => unseen.shown.clone(),
        })
    }

    /// The last thing that can have run tests, for a session without a run
    /// that is known to be of the work.
    pub fn unseen(&self) -> Option<Unseen<'_>> {
        let mut latest_first = self.unseen.iter().rev();
        let is_one = |unseen: &&UnseenRun| unseen.can >= Can::Check && unseen.is_about(None);
        let unseen = latest_first.find(is_one)?;
        Some(Unseen {
            shown: &unseen.shown,
            result: unseen.result,
        })
    }

    /// The last command that can have run tests, failed, and did not work
    /// after that.
    pub fn unseen_failure(&self) -> Option<&str> {
        let tests = self.unseen.iter().enumerate();
        let tests = tests.filter(|(_, unseen)| unseen.can == Can::Test);
        let last: HashMap<&str, usize> = tests
            .map(|(at, unseen)| (unseen.words.as_str(), at))
            .collect();
        let failed = last.into_values();
        let failed = failed.filter(|at| self.unseen[*at].can_have_failed).max()?;
        Some(&self.unseen[failed].shown)
    }

    /// Whether one of the changes `undoing`, a `git stash` or something of
    /// [`Self::undoing`] can have undone what was done to the file of `change`
    /// at `when`.
    fn can_be_undone(&self, change: &Change, when: When, undoing: &[&Change]) -> bool {
        let is_there = |place: &Option<Place>| place.as_ref().is_none_or(|at| change.is_in(at));
        let is_later = |other: When| other.order() > when.order();
        let mut later = undoing.iter().filter(|other| is_later(other.when));
        let is_undone = later.any(|other| {
            let restored = other.restored.as_ref().filter(|_| is_there(&other.place));
            let path = change.path.as_ref();
            other
                .undoes
                .is_some_and(|undone| undone.order() == when.order())
                || path.is_some_and(|path| restored.is_some_and(|all| path.starts_with(all)))
        });
        let mut others = self.undoing.iter();
        let mut away = self.put_away.iter();
        is_undone
            || others.any(|other| is_later(other.when) && other.is_about(change))
            || away.any(|away| {
                let is_since = away.since.is_none_or(|since| !is_later(since));
                is_there(&away.place) && is_later(away.when) && is_since
            })
    }

    /// What can have undone other changes: `git checkout -- a.ts` when it is not
    /// known what git has of the file.
    fn git_undoing(&self) -> Vec<&Change> {
        let changes = self.changes.iter();
        changes
            .filter(|change| change.undoes.is_some() || change.restored.is_some())
            .collect()
    }

    /// Whether `change` is there no more, as far as the record tells.
    pub(super) fn can_be_gone(&self, change: &Change) -> bool {
        self.can_be_undone(change, change.when, &self.git_undoing())
    }

    /// [`Self::can_be_gone`], of the edit `seq` of the file with this index on
    /// the card.
    pub fn can_be_undone_since(&self, file: usize, seq: u32) -> bool {
        let is_it = |change: &&Change| change.file == Some(file) && change.when.seq == seq;
        match self.changes.iter().find(is_it) {
            Some(change) => self.can_be_gone(change),
            None => self.turned.iter().any(|change| is_it(&change)),
        }
    }

    /// The files on the card that were edited after the runs of the command
    /// with this index, or while they ran.
    pub fn edited_after(&self, command: usize) -> Vec<EditedFile> {
        let Some(run) = self.runs.iter().rfind(|run| run.command == command) else {
            return Vec::new();
        };
        let undoing = self.git_undoing();
        let after = self.changes.iter();
        let after = after.filter(|change| {
            // It can have undone something that was done since then.
            let is_undoing = change
                .undoes
                .is_some_and(|undone| undone.is_after(run.when));
            let is_after = change.when.is_after(run.when);
            is_after && !is_undoing && !self.can_be_undone(change, change.when, &undoing)
        });
        let after = after.map(|change| (change, change.when));
        // An edit after it took one back that was there then.
        let back = self.turned.iter().filter(|change| {
            change.is_turned_by_edit
                && change.differs_from_the_end(run.when) == Some(true)
                && !self.can_be_undone(change, change.turned(), &undoing)
        });
        let back = back.map(|change| (change, change.turned()));
        let mut last: BTreeMap<usize, (When, &Change)> = BTreeMap::new();
        for (change, when) in after.chain(back) {
            let Some(file) = change.file else {
                continue;
            };
            let one = (when, change);
            let of_file = last.entry(file).or_insert(one);
            if when.order() > of_file.0.order() {
                *of_file = one;
            }
        }
        let is_test = run.is_test();
        last.into_iter()
            .map(|(file, (when, change))| EditedFile {
                file,
                can_be_tested: self.can_have_tested(change, when, is_test).is_some(),
            })
            .collect()
    }
}
