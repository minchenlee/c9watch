//! Whether each test suite that the session ran passed again after a change,
//! for [`super::Work`].
//!
//! `npx playwright test` passed, `src/a.ts` was edited, and then only `npx
//! vitest run` passed: what the first one tests can be broken. The session
//! itself has shown that the project has both, so the card does not say that
//! the tests passed. Which suite a run is of is told by its tool and by its
//! words ([`TestSet`]).

use super::super::review_runners::name_parts;
use super::super::review_scope::{Scope, TestSet};
use super::super::test_output::Runner;
use super::{extension, Change, Gap, Index, Manifest, Part, Ran, Since, When, Work};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::Path;

/// The runs of one test suite in a checkout.
pub(super) struct Suite<'a> {
    checkout: &'a Path,
    /// What runs it. `None`: a script, and its output does not show it.
    tool: Option<Runner>,
    set: TestSet,
    /// Of the runs that ask for the same tests, the first: `pytest`, `pytest
    /// -k login`.
    runs: Vec<&'a Ran>,
    /// For each of these, the one like it that ran the most tests.
    largest: Vec<&'a Ran>,
    /// The runs that passed and that it was a part of, the latest first.
    passes: Vec<&'a Ran>,
}

/// Those of all checkouts. `passes`: the runs that passed on the work, by
/// their checkout.
pub(super) fn suites<'a>(
    work: &'a Work,
    passes: &HashMap<&'a Path, Vec<&'a Ran>>,
) -> Vec<Suite<'a>> {
    let folders = folders(&work.changes);
    let set = |run: &Ran, checkout: &Path| {
        let changed = folders.get(checkout);
        TestSet::of(&run.scope, |name| {
            changed.is_some_and(|names| names.contains(name))
                || work.places.has_folder(checkout, name)
        })
    };
    let mut suites: Vec<Suite> = Vec::new();
    let has_run = |run: &&Ran| run.result.is_some() && !run.is_apart;
    for run in work.runs.iter().filter(has_run) {
        let Some(place) = &run.place else {
            continue;
        };
        let checkout = place.checkout.as_path();
        let is_gone = |file: &Path| file.ancestors().any(|part| work.removed.contains(part));
        let shown = tools(run);
        let has_tests = run.is_test() || !shown.is_empty();
        if !has_tests || run.scope.is_for_a_while(checkout, is_gone) {
            continue;
        }
        let set = set(run, checkout);
        let unknown = shown.is_empty().then_some(None);
        for tool in shown.into_iter().map(Some).chain(unknown) {
            let known = suites.iter_mut().find(|suite| {
                suite.checkout == checkout
                    && suite.tool == tool
                    && suite.set == set
                    && (tool.is_some() || suite.runs[0].scope.is_same_script(&run.scope))
            });
            let Some(suite) = known else {
                suites.push(Suite {
                    checkout,
                    tool,
                    set: set.clone(),
                    runs: vec![run],
                    largest: vec![run],
                    passes: Vec::new(),
                });
                continue;
            };
            match suite.runs.iter().position(|own| own.scope == run.scope) {
                Some(at) if suite.largest[at].has_fewer_than(run) => suite.largest[at] = run,
                Some(_) => {}
                None => {
                    suite.runs.push(run);
                    suite.largest.push(run);
                }
            }
        }
    }
    // With one suite, the runs that passed had it.
    for (checkout, passes) in passes {
        for pass in passes {
            let tools = tools(pass);
            let has_tests = pass.is_test() || !tools.is_empty();
            let set = set(pass, checkout);
            let there = suites.iter_mut().filter(|suite| {
                // `npm run verify` can print the tests only when they fail.
                let can_have = has_tests || suite.has_script_of(&pass.scope);
                suite.checkout == *checkout && can_have
            });
            for suite in there.filter(|suite| suite.is_in(pass, &tools, &set)) {
                suite.passes.push(pass);
            }
        }
    }
    suites
}

/// The tools that ran the tests of `run`. None: a script, whose output does
/// not show it.
fn tools(run: &Ran) -> Vec<Runner> {
    let shown = run.run.summaries.tools.iter().copied();
    match run.scope.known_tool() {
        Some(tool) => vec![tool],
        None => shown.filter(|tool| tool.has_own_tests()).collect(),
    }
}

/// The names of the folders in each checkout that a changed file is in.
fn folders(changes: &[Change]) -> HashMap<&Path, HashSet<String>> {
    let mut found: HashMap<&Path, HashSet<String>> = HashMap::new();
    for change in changes {
        let (Some(place), Some(path)) = (&change.place, &change.path) else {
            continue;
        };
        let inner = path.strip_prefix(&place.checkout).ok();
        let folder = inner.and_then(Path::parent).and_then(Path::to_str);
        let names = found.entry(&place.checkout).or_default();
        names.extend(name_parts(folder.unwrap_or_default()));
    }
    found
}

/// Whether `tool` can run the tests that `other` runs.
fn runs_all_of(tool: Runner, other: Runner) -> bool {
    use Runner as R;
    tool == other
        || matches!(
            (tool, other),
            // Not the other way round: Nextest runs no doc tests, and unittest
            // no functions.
            (R::CargoTest, R::Nextest) | (R::Pytest, R::Unittest) | (R::Tox, R::Pytest)
        )
}

impl Suite<'_> {
    fn is_for_browsers(&self) -> bool {
        matches!(self.tool, Some(Runner::Playwright | Runner::Cypress))
    }

    /// Whether `own` runs what `tool`, its own, finds too. Another tool looks
    /// for tests in the usual folders, and what a script told the first one
    /// is not known.
    fn is_run_by(&self, own: Runner, tool: Runner) -> bool {
        let is_usual = |run: &&Ran| {
            run.scope.known_tool().is_some() && run.scope.is_of_usual_tests(self.checkout)
        };
        own == tool || (runs_all_of(own, tool) && self.runs.iter().all(is_usual))
    }

    /// Whether one of its runs starts the script that `scope` does.
    fn has_script_of(&self, scope: &Scope) -> bool {
        let mut runs = self.runs.iter();
        runs.any(|own| scope.is_same_script(&own.scope))
    }

    /// Whether `run`, of a command for the tests `set`, has it as a part.
    /// `tools`: see [`tools`].
    fn is_in(&self, run: &Ran, tools: &[Runner], set: &TestSet) -> bool {
        let scope = &run.scope;
        let is_same_script = || self.has_script_of(scope);
        let is_for_all = || scope.is_script_for_all() && set.holds(&self.set);
        match self.tool {
            // `npm run test:e2e`, and then `npx playwright test`.
            Some(tool) if self.is_for_browsers() && scope.known_tool() == Some(tool) => {
                set.has_options_of(&self.set)
            }
            Some(tool) if !tools.is_empty() => {
                tools.iter().any(|own| self.is_run_by(*own, tool)) && set.holds(&self.set)
            }
            Some(_) => {
                (is_same_script() && set.has_options_of(&self.set))
                    || (!self.is_for_browsers() && is_for_all())
            }
            None => {
                // `npm test`, whose output does not show a tool, and `npx
                // vitest run`: most often that is the same.
                let is_its_tool =
                    || self.runs[0].scope.is_script_for_all() && scope.known_tool().is_some();
                (is_same_script() || is_its_tool()) && set.has_options_of(&self.set) || is_for_all()
            }
        }
    }

    /// Whether the file at `path` can matter to it.
    fn is_about(&self, path: &Path) -> bool {
        const OF_PAGES: &[&str] = &["css", "htm", "html", "less", "sass", "scss", "styl", "svg"];
        let scope = &self.runs[0].scope;
        let tools = self.tool.as_slice();
        let is_of_pages = extension(path).is_some_and(|own| OF_PAGES.contains(&own));
        let is_for_pages = scope
            .language
            .is_none_or(|language| language == "JavaScript");
        let mut runs = self.runs.iter();
        let inner = path.strip_prefix(self.checkout).unwrap_or(path);
        scope.knows(path, tools)
            && (!is_of_pages || is_for_pages)
            && (self.set.is_about(inner, self.is_for_browsers())
                || runs.any(|run| run.scope.names_all_of(path)))
    }
}

impl Work {
    /// A run of a suite that is about `change`, which was made or undone
    /// `when`, and that did not pass again since.
    pub(super) fn not_run_again<'a>(
        &self,
        change: &Change,
        when: When,
        index: &Index<'a>,
    ) -> Option<&'a Ran> {
        let own = change.place.as_ref()?;
        if change.came_after(when) {
            return None;
        }
        // What was undone is as it was for the runs before it.
        let is_undone = when.order() != change.when.order();
        let is_after_all = index.after_all(change, when);
        let is_now = |run: &&Ran| {
            is_after_all(run) || (is_undone && change.differs_from_the_end(run.when) == Some(false))
        };
        let suites = index.suites.iter().filter(|suite| {
            let path = change.path.as_deref();
            suite.checkout == own.checkout && path.is_none_or(|path| suite.is_about(path))
        });
        let mut runs = suites.filter_map(|suite| {
            let passes = || suite.passes.iter().copied().filter(is_now);
            let is_of_all = |pass: &Ran| self.gap(pass, change, when).is_none();
            let has = |pass: &Ran, scope: &Scope| {
                let path = change.path.as_deref();
                pass.scope.has_all_of(scope)
                    || (is_of_all(pass) && !pass.scope.misses_tests_of(scope, path, suite.checkout))
            };
            // The settings of a project can leave out some of what the words
            // say.
            let is_less = |pass: &Ran, (run, largest): (&Ran, &Ran)| {
                pass.scope != run.scope
                    && pass.has_fewer_than(largest)
                    && (pass.scope.has_all_of(&run.scope)
                        || pass.scope.is_for_all_around(&run.scope))
            };
            let is_again =
                |pass: &Ran, both: (&Ran, &Ran)| has(pass, &both.0.scope) && !is_less(pass, both);
            // `pytest tests checks`, and then each of the two.
            let is_again_in_parts = |both: (&Ran, &Ran)| {
                let parts = both.0.scope.parts();
                let is_there =
                    |part: &Scope| passes().any(|pass| has(pass, part) && !is_less(pass, both));
                parts.len() > 1 && parts.iter().all(is_there)
            };
            // Most often this one is enough.
            let last = passes().find(|pass| is_of_all(pass));
            let runs = suite.runs.iter().copied();
            let mut runs = runs.zip(suite.largest.iter().copied());
            let open = runs.find(|both| {
                let (run, _) = *both;
                (when.is_after(run.when) || !run.is_on_work())
                    && !last.is_some_and(|last| is_again(last, *both))
                    && self.can_feel(run, change, when)
                    && !passes().any(|pass| is_again(pass, *both))
                    && !is_again_in_parts(*both)
            });
            open.map(|(run, _)| run)
        });
        runs.next()
    }

    /// Why the runs that passed after `since` are not all that `change` asks
    /// for. `run`: see [`Self::not_run_again`].
    pub(super) fn why_not_enough(
        &self,
        run: &Ran,
        (change, since): (&Change, Since),
        index: &Index,
    ) -> String {
        let when = since.when;
        let since = match when.is_after(run.when) {
            true => Some(since),
            false => self.changed_since(change, run),
        };
        let Some(since) = since else {
            return format!("`{}` did not run on the code as it is now", run.shown);
        };
        let own = tools(run);
        let is_after_all = index.after_all(change, when);
        let is_alike = |pass: &Ran| {
            let mut tools = tools(pass).into_iter();
            is_after_all(pass)
                && (tools.any(|tool| own.contains(&tool)) || pass.scope.is_same_script(&run.scope))
        };
        let is_other_way = index.passes_for(change).any(is_alike);
        let way = if is_other_way { " in the same way" } else { "" };
        let on = self.on_the_work(since.when, run.is_test());
        let what = since.text(&self.places);
        format!("`{}` did not run again{way}{on} after {what}", run.shown)
    }

    /// Whether the tests of `run`, whose suite is about `change`, can depend
    /// on it. That it ran only some of them says nothing about that.
    fn can_feel(&self, run: &Ran, change: &Change, when: When) -> bool {
        let path = change.path.as_deref();
        match self.gap(run, change, when) {
            None | Some(Gap::Old(_)) => true,
            Some(Gap::Part { part, .. }) => match part {
                Part::Script(_) => true,
                Part::Chosen => {
                    let folder = path.and_then(Path::parent);
                    let package = folder.map(|folder| self.places.manifest(folder));
                    let package = match &package {
                        Some(Manifest::Package(name)) => Some(name.as_str()),
                        _ => None,
                    };
                    !run.scope.is_for_other_packages(path, package)
                }
                Part::Package(_) | Part::Packages => false,
            },
            // `cd apps/web-e2e && npx playwright test`
            Some(Gap::Folder) => {
                let folder = run
                    .place
                    .as_ref()
                    .and_then(|place| place.folder.file_name());
                let name = folder.and_then(OsStr::to_str).unwrap_or_default();
                TestSet::is_name_of_a_kind(name)
            }
            // Its suite is in that language; `make checks` is no test by name.
            Some(Gap::Language) => !run.is_test(),
        }
    }
}
