//! Where a tool looks for tests when its command does not say which, for
//! [`super::Scope`].
//!
//! `pytest checks/test_a.py` fails, and then `pytest` passes. That does not
//! show that the first one passes now: with `testpaths = tests` in the
//! settings of the project, the second one did not run it. The settings of
//! other tools are not read: many of them are programs.

use super::super::review_names::holds;
use super::super::review_runners::is_test_file;
use super::super::test_output::Runner;
use super::Scope;
use std::path::Path;

/// The tests that run when no names are given.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in super::super) struct Usual {
    /// The files and folders that the tool looks in. None: all.
    places: Vec<String>,
    /// What it leaves out there, also of a folder that it is given.
    left_out: Vec<String>,
    /// It takes files by the names that they most often have.
    is_by_name: bool,
}

impl Usual {
    /// By the settings of pytest in `folder`. It takes them from the first of
    /// its files that has some.
    pub fn of_pytest(folder: &Path) -> Self {
        const FILES: &[(&str, &str)] = &[
            ("pytest.toml", "pytest"),
            (".pytest.toml", "pytest"),
            ("pytest.ini", "pytest"),
            (".pytest.ini", "pytest"),
            ("pyproject.toml", "tool.pytest"),
            ("pyproject.toml", "tool.pytest.ini_options"),
            ("tox.ini", "pytest"),
            ("setup.cfg", "tool:pytest"),
        ];
        let settings = FILES.iter().find_map(|(name, table)| {
            let text = std::fs::read_to_string(folder.join(name)).ok()?;
            let mut lines = text.lines();
            lines.find(|line| line.trim() == format!("[{table}]"))?;
            let own = lines.take_while(|line| !line.starts_with('['));
            Some(own.map(str::to_string).collect::<Vec<_>>())
        });
        let settings = settings.unwrap_or_default();
        let options = setting(&settings, "addopts").unwrap_or_default();
        let mut left_out = Vec::new();
        for (at, option) in options.iter().enumerate() {
            let (name, value) = option.split_once('=').unwrap_or((option, ""));
            if matches!(name, "--ignore" | "--ignore-glob" | "--deselect") {
                let next = options.get(at + 1).filter(|_| value.is_empty());
                left_out.push(plain(next.map_or(value, String::as_str)));
            }
        }
        let places = setting(&settings, "testpaths").unwrap_or_default();
        Self {
            places: places.iter().map(|place| plain(place)).collect(),
            left_out,
            is_by_name: setting(&settings, "python_files").is_none(),
        }
    }

    fn of(places: &[&str], left_out: &[&str]) -> Self {
        let owned = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
        Self {
            places: owned(places),
            left_out: owned(left_out),
            is_by_name: false,
        }
    }
}

/// The words of the value of `name`, which can go on in the next lines:
///
/// ```ini
/// testpaths =
///     tests
///     checks
/// ```
fn setting(lines: &[String], name: &str) -> Option<Vec<String>> {
    let value = |line: &String| {
        let (own, value) = line.split_once('=')?;
        (own.trim() == name).then(|| value.to_string())
    };
    let (at, first) = lines
        .iter()
        .enumerate()
        .find_map(|(at, line)| Some((at, value(line)?)))?;
    let goes_on = |line: &&String| line.starts_with([' ', '\t', ']', '"', '\'']);
    let rest = lines[at + 1..].iter().take_while(goes_on);
    let text = [first].into_iter().chain(rest.cloned()).map(|line| {
        let end = line.find('#').unwrap_or(line.len());
        line[..end].to_string()
    });
    let text = text.collect::<Vec<_>>().join(" ");
    let words = text.split([' ', '\t', ',', '[', ']', '"', '\'']);
    let words = words.filter(|word| !word.is_empty());
    Some(words.map(str::to_string).collect())
}

fn plain(name: &str) -> String {
    let name = name.trim_start_matches("./").trim_end_matches('/');
    if name == "." { "" } else { name }.to_string()
}

impl Scope {
    /// With what its tool does when it is not told which tests to run.
    /// `of_pytest`: see [`Usual::of_pytest`].
    pub fn with_usual(mut self, of_pytest: impl Fn(&Path) -> Usual) -> Self {
        use Runner as R;
        let mut usual = match (self.runner, self.tool[0].as_str()) {
            (R::Pytest, _) => self.folder.as_deref().map(of_pytest).unwrap_or_default(),
            (R::Tap, "node") => Usual {
                is_by_name: true,
                ..Usual::default()
            },
            (R::Rspec, _) => Usual::of(&["spec"], &[]),
            (_, "rails") => Usual::of(&["test"], &["test/system"]),
            // `flutter test integration_test` needs a device.
            (R::Dart, _) => Usual::of(&["test"], &[]),
            (R::Prove, _) => Usual::of(&["t"], &[]),
            _ => Usual::default(),
        };
        if self.is_for_all_here {
            usual.places.clear();
        }
        self.usual = usual;
        self
    }

    /// The names that it was given, or else the places that its tool looks in.
    /// None for all.
    pub(super) fn told(&self) -> &[String] {
        match self.names.is_empty() {
            true => &self.usual.places,
            false => &self.names,
        }
    }

    /// Whether it runs the tests that `name` stands for, which is among what
    /// it was given, or it was given nothing.
    pub(super) fn finds(&self, name: &str) -> bool {
        let folder = self.folder.as_deref().unwrap_or(Path::new(""));
        let inner = Path::new(name).strip_prefix(folder).ok();
        let name = inner.and_then(Path::to_str).unwrap_or(name);
        let file = name.split(':').next().unwrap_or(name);
        let is_left_out = |out: &String| {
            let mut names = self.names.iter();
            holds(out, name) && !names.any(|own| holds(out, own))
        };
        let places = &self.usual.places;
        !self.usual.left_out.iter().any(is_left_out)
            && (!self.names.is_empty()
                || ((places.is_empty() || places.iter().any(|place| holds(place, name)))
                    && (!self.usual.is_by_name || self.has_usual_name(file))))
    }

    /// Whether its tool takes the file at `path` for one of tests. It can be a
    /// folder too.
    fn has_usual_name(&self, path: &str) -> bool {
        let name = path.rsplit('/').next().unwrap_or(path);
        let Some((stem, _)) = name.rsplit_once('.').filter(|_| !name.contains('*')) else {
            return true;
        };
        let is_in_tests = || path.split('/').rev().skip(1).any(|folder| folder == "test");
        match self.runner {
            Runner::Tap => {
                let is_test = |end: &str| stem.ends_with(end);
                stem == "test"
                    || stem.starts_with("test-")
                    || [".test", "-test", "_test"].into_iter().any(is_test)
                    || is_in_tests()
            }
            _ => is_test_file(name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::review_places::Manifest;
    use super::super::super::shell_edits::{acts, Does};
    use super::super::Relation;
    use super::*;

    fn usual(places: &[&str], left_out: &[&str], is_by_name: bool) -> Usual {
        Usual {
            is_by_name,
            ..Usual::of(places, left_out)
        }
    }

    /// Of the run in `command`, in `/app`, whose settings of pytest are
    /// `usual`.
    fn of(command: &str, usual: &Usual) -> Scope {
        let mut acts = acts(command, Some(Path::new("/app")), None).into_iter();
        let run = acts.find(|act| act.does == Does::Run).expect(command);
        let segment = &run.run.expect(command);
        let scope = Scope::of(segment, &run.around, run.folder, |_| Manifest::Unknown);
        scope.expect(command).with_usual(|_| usual.clone())
    }

    #[test]
    fn the_settings_of_pytest() {
        let dir = tempfile::tempdir().unwrap();
        for (at, (files, expected)) in [
            (vec![], usual(&[], &[], true)),
            (
                vec![(
                    "pyproject.toml",
                    "[project]\nname = \"x\"\n\n[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n",
                )],
                usual(&["tests"], &[], true),
            ),
            (
                vec![(
                    "pyproject.toml",
                    "[tool.pytest.ini_options]\ntestpaths = [\n    \"tests\", # the usual ones\n    \"./packages/a/tests/\",\n]\npythonpath = [\".\"]\n\n[tool.x]\nname = \"y\"\n",
                )],
                usual(&["tests", "packages/a/tests"], &[], true),
            ),
            (
                vec![(
                    "pytest.ini",
                    "[pytest]\naddopts = -ra --ignore=tests/slow --ignore tests/old\ntestpaths =\n    tests\n    checks\nmarkers =\n    slow: takes long\n",
                )],
                usual(&["tests", "checks"], &["tests/slow", "tests/old"], true),
            ),
            (
                vec![(
                    "setup.cfg",
                    "[metadata]\nname = x\n\n[tool:pytest]\ntestpaths = tests unit\npython_files = *.py\n",
                )],
                usual(&["tests", "unit"], &[], false),
            ),
            // The first file that has some.
            (
                vec![
                    ("tox.ini", "[tox]\nenvlist = py312\n\n[pytest]\ntestpaths = b\n"),
                    ("pyproject.toml", "[project]\nname = \"x\"\n"),
                    ("setup.cfg", "[tool:pytest]\ntestpaths = c\n"),
                ],
                usual(&["b"], &[], true),
            ),
            (
                vec![
                    ("pytest.ini", "[pytest]\n"),
                    ("setup.cfg", "[tool:pytest]\ntestpaths = c\n"),
                ],
                usual(&[], &[], true),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let folder = dir.path().join(at.to_string());
            std::fs::create_dir_all(&folder).unwrap();
            for (name, text) in &files {
                std::fs::write(folder.join(name), text).unwrap();
            }
            assert_eq!(Usual::of_pytest(&folder), expected, "{files:?}");
        }
    }

    #[test]
    fn a_run_without_names_after_one_with_them() {
        use Relation::{Covers, Maybe};
        let none = usual(&[], &[], true);
        let tests = usual(&["tests"], &["tests/slow"], true);
        for (settings, first, second, expected) in [
            (&none, "pytest checks", "pytest", Covers),
            (&none, "pytest checks/test_a.py::test_x", "pytest", Covers),
            (&none, "pytest checks/login.py", "pytest", Maybe),
            (&none, "pytest .", "pytest", Covers),
            (&tests, "pytest tests", "pytest", Covers),
            (&tests, "pytest tests/test_a.py", "pytest", Covers),
            (&tests, "pytest /app/tests/a_test.py", "pytest", Covers),
            (&tests, "pytest checks", "pytest", Maybe),
            (&tests, "pytest /app/checks/test_a.py", "pytest", Maybe),
            (&tests, "pytest tests checks", "pytest", Maybe),
            (&tests, "pytest", "pytest tests", Covers),
            (&tests, "pytest", "pytest .", Covers),
            (&tests, "pytest .", "pytest", Maybe),
            // Left out by the settings, but not when it is named.
            (&tests, "pytest tests/slow", "pytest", Maybe),
            (&tests, "pytest tests/slow/test_a.py", "pytest tests", Maybe),
            (
                &tests,
                "pytest tests/slow/test_a.py",
                "pytest tests/slow",
                Covers,
            ),
            // Other tools.
            (&none, "node --test scripts/check.mjs", "node --test", Maybe),
            (
                &none,
                "node --test scripts/a.test.mjs",
                "node --test",
                Covers,
            ),
            (
                &none,
                "node --test scripts/test-a.mjs",
                "node --test",
                Covers,
            ),
            (&none, "node --test test/check.mjs", "node --test", Covers),
            (&none, "rspec spec/a_spec.rb:12", "rspec", Covers),
            (&none, "rspec integration/a_spec.rb", "rspec", Maybe),
            (
                &none,
                "bin/rails test test/models",
                "bin/rails test",
                Covers,
            ),
            (&none, "bin/rails test test/system", "bin/rails test", Maybe),
            (
                &none,
                "flutter test test/a_test.dart",
                "flutter test",
                Covers,
            ),
            (
                &none,
                "flutter test integration_test",
                "flutter test",
                Maybe,
            ),
            (&none, "prove t/a.t", "prove", Covers),
            (&none, "prove xt/a.t", "prove", Maybe),
            // These choose from the files that they find by themselves.
            (&none, "npx vitest run e2e/a.ts", "npx vitest run", Covers),
        ] {
            let found = of(second, settings).rerun_of(&of(first, settings));
            assert_eq!(found, expected, "{first} > {second}");
        }
    }

    #[test]
    fn a_file_with_tests_where_its_tool_does_not_look() {
        let tests = usual(&["tests"], &["tests/slow"], true);
        for (command, path, is_run) in [
            ("pytest", "tests/test_a.py", true),
            ("pytest", "tests/conftest.py", true),
            ("pytest", "app/a.py", true),
            ("pytest", "checks/test_a.py", false),
            ("pytest", "tests/slow/test_a.py", false),
            ("pytest tests/slow", "tests/slow/test_a.py", true),
            ("bin/rails test", "test/models/a_test.rb", true),
            ("bin/rails test", "test/system/a_test.rb", false),
            ("flutter test", "integration_test/a_test.dart", false),
            ("npx vitest run", "e2e/a.test.ts", true),
        ] {
            let path_in_app = Path::new("/app").join(path);
            let part = of(command, &tests).part_for(Some(&path_in_app), None);
            assert_eq!(part.is_none(), is_run, "{command} {path}");
        }
    }
}
