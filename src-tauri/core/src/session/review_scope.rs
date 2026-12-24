//! Which tests a run asks for, and whether a later run asked for them too,
//! for the review card ([`super::review_work`]).
//!
//! `npm test` fails and `npm test -- src/login.test.ts` passes: that is less
//! than what failed. `cd web && npm test` fails and `cd api && npm test`
//! passes: those are other tests. The names in the commands are all there is
//! to go by, so the answer can also be that they do not tell.

use super::review::CheckKind;
use super::review_runners::{
    is_interpreter, known_tool, launched, manager_command, name_kind, name_parts, run_in,
    tool_name, MANAGER_OPTIONS,
};
use super::shell::{skip_options, SHELL_PROGRAMS};
use super::test_output::Runner;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// What one run asks for.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Scope {
    pub kind: CheckKind,
    runner: Runner,
    /// `cargo test`; for a script of a package, `script test:unit`.
    tool: Vec<String>,
    /// Files, folders and names of tests; none for all of them.
    names: Vec<String>,
    /// Options that choose among the packages and tests, with their values
    /// (`-k login`).
    filters: Vec<(String, String)>,
    /// The language of the code that it is about. `None`: any.
    pub language: Option<&'static str>,
    /// Where it runs. `None`: not known.
    folder: Option<PathBuf>,
}

/// What a run says about one before it, from the least to the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Relation {
    /// It runs other tests.
    Other,
    /// It runs some of the same.
    Narrower,
    /// It is not known whether it runs the same.
    Maybe,
    /// It runs all of them.
    Covers,
}

/// The first word of [`Scope::tool`] for a script of a package.
const SCRIPT: &str = "script";

impl Scope {
    /// Of the run that `words` are, in `folder`.
    pub fn of(words: &[String], folder: Option<PathBuf>) -> Option<Self> {
        let found = run_in(words)?;
        let program = launched(words)?;
        let (tool, args) = tool_of(program)?;
        let mut scope = Self {
            kind: found.kind,
            runner: found.runner,
            language: language(found.runner, &tool[0]),
            tool,
            names: Vec::new(),
            filters: Vec::new(),
            folder,
        };
        let mut rest = args.iter();
        while let Some(word) = rest.next() {
            let (option, value) = match word.split_once(['=', ':']) {
                Some((option, value)) => (option, Some(value)),
                None => (word.as_str(), None),
            };
            if CHOOSING_OPTIONS.contains(&option) {
                let value = value.or_else(|| rest.next().map(String::as_str));
                let value = value.unwrap_or_default().to_string();
                scope.filters.push((long_name(option).to_string(), value));
            } else if VALUE_OPTIONS.contains(&word.as_str()) {
                rest.next();
            } else if !word.starts_with('-') && word != "run" {
                let name = word.trim_end_matches("...").trim_end_matches('/');
                let name = name.trim_start_matches("./");
                if !matches!(name, "" | ".") {
                    scope.names.push(name.to_string());
                }
            }
        }
        Some(scope)
    }

    /// What this run, which came later, says about `failed`.
    pub fn rerun_of(&self, failed: &Self) -> Relation {
        if self.language.is_some() && failed.language.is_some() && self.language != failed.language
        {
            return Relation::Other;
        }
        let is_same_tool = self.tool == failed.tool;
        let is_same_folder = self.folder.is_some() && self.folder == failed.folder;
        if self.kind != failed.kind {
            return self.rerun_of_check(failed);
        }
        if is_same_folder {
            return if is_same_tool {
                self.compared_to(failed)
            } else {
                self.other_tool_than(failed)
            };
        }
        if is_same_tool && self.covers_paths_of(failed) {
            return Relation::Covers;
        }
        match (&self.folder, &failed.folder) {
            // `cd api && npm test` does not run what is in `web`.
            (Some(own), Some(other))
                if self.language.is_some()
                    && !own.starts_with(other)
                    && !other.starts_with(own) =>
            {
                Relation::Other
            }
            _ => Relation::Maybe,
        }
    }

    /// Tests that pass, after a check that failed: `cargo test` builds what
    /// `cargo build` does.
    fn rerun_of_check(&self, failed: &Self) -> Relation {
        let is_build = matches!(
            failed.runner,
            Runner::CargoBuild | Runner::GoBuild | Runner::DotnetBuild | Runner::XcodeBuild
        ) || (failed.runner == Runner::Build && failed.tool[0] == "swift");
        let is_lint = failed
            .tool
            .iter()
            .any(|word| matches!(word.as_str(), "clippy" | "vet" | "staticcheck"));
        if self.kind == CheckKind::Test
            && is_build
            && !is_lint
            && self.tool[0] == failed.tool[0]
            && self.folder == failed.folder
            && self.names.is_empty()
            && self.filters.is_empty()
        {
            Relation::Covers
        } else {
            Relation::Other
        }
    }

    /// With the same tool in the same folder.
    fn compared_to(&self, failed: &Self) -> Relation {
        if self.covers(failed) {
            Relation::Covers
        } else if failed.covers(self) {
            Relation::Narrower
        } else if self.is_apart_from(failed) {
            Relation::Other
        } else {
            Relation::Maybe
        }
    }

    /// Whether all that `other`, of the same tool in the same folder, runs is
    /// in this run too.
    fn covers(&self, other: &Self) -> bool {
        self.filters
            .iter()
            .all(|filter| other.filters.contains(filter))
            && (self.names.is_empty()
                || !other.names.is_empty()
                    && other
                        .names
                        .iter()
                        .all(|inner| self.names.iter().any(|name| self.holds(name, inner))))
    }

    /// Whether the name of a file, folder or test, given to this run, holds
    /// another.
    fn holds(&self, name: &str, inner: &str) -> bool {
        use Runner as R;
        // These run all whose name has it somewhere.
        let is_part = matches!(
            self.runner,
            R::CargoTest | R::Nextest | R::Vitest | R::Jest | R::Bun | R::Playwright
        );
        let after = inner.strip_prefix(name);
        after.is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', ':']))
            || (is_part && inner.contains(name))
    }

    /// Whether the two choose their tests in the same way, and choose
    /// others. `pytest -k login` can run what is in `tests/login.py`.
    fn is_apart_from(&self, other: &Self) -> bool {
        let options = |scope: &Self| {
            let filters = scope.filters.iter();
            filters
                .map(|(option, _)| option.clone())
                .collect::<HashSet<String>>()
        };
        let are_alike = |a: &str, b: &str| a != b && (a.contains(b) || b.contains(a));
        let is_path = self.runner == Runner::Pytest;
        let names = |scope: &Self| scope.names.clone();
        options(self) == options(other)
            && self.names.is_empty() == other.names.is_empty()
            && !self.filters.iter().any(|(option, value)| {
                let mut others = other.filters.iter();
                others.any(|(of, other)| option == of && are_alike(value, other))
            })
            && (is_path
                || !names(self)
                    .iter()
                    .any(|name| names(other).iter().any(|other| are_alike(name, other))))
    }

    /// `pytest web/tests` runs what `cd web && pytest tests` does.
    fn covers_paths_of(&self, other: &Self) -> bool {
        let paths = |scope: &Self| {
            let folder = scope.folder.as_ref()?;
            let names = scope.names.iter();
            let paths = names.map(|name| {
                let path = folder.join(name).to_string_lossy().into_owned();
                let is_path = scope.runner == Runner::Pytest || name.contains(['/', '.']);
                is_path.then_some(path)
            });
            paths.collect::<Option<Vec<String>>>()
        };
        match (paths(self), paths(other)) {
            (Some(own), Some(names)) if !own.is_empty() && !names.is_empty() => {
                let own = Self {
                    names: own,
                    ..self.clone()
                };
                own.covers(&Self {
                    names,
                    ..other.clone()
                })
            }
            _ => false,
        }
    }

    /// With another tool in the same folder.
    fn other_tool_than(&self, failed: &Self) -> Relation {
        let is_all = self.names.is_empty() && self.filters.is_empty();
        match (self.suite(), failed.suite()) {
            // `npm test` runs what `npx vitest run src/a.test.ts` does.
            (Some(Suite::All), _) if is_all && failed.is_of_units() => Relation::Covers,
            (None, Some(Suite::All)) if !is_all && self.is_of_units() => Relation::Narrower,
            // `test:e2e` and `test:unit`
            (Some(Suite::Named(own)), Some(Suite::Named(other))) if own != other => Relation::Other,
            (None, None) if !self.is_kin_of(failed) => Relation::Other,
            (None, None) if failed.runner == Runner::Nextest => self.compared_to(failed),
            _ => Relation::Maybe,
        }
    }

    /// Whether two known tools can run the same tests.
    fn is_kin_of(&self, other: &Self) -> bool {
        use Runner as R;
        let families: [&[R]; 4] = [
            &[R::Pytest, R::Unittest, R::Tox],
            &[R::CargoTest, R::Nextest],
            &[R::Swift, R::Xcode],
            &[R::Gradle, R::Maven, R::Turbo, R::Nx],
        ];
        self.runner == other.runner
            || families
                .iter()
                .any(|kin| kin.contains(&self.runner) && kin.contains(&other.runner))
    }

    /// What a script or target runs, by its name; `None` for a tool.
    fn suite(&self) -> Option<Suite> {
        if !matches!(self.runner, Runner::Script | Runner::Yarn | Runner::Build) {
            return None;
        }
        let name = self.tool.last()?;
        let name = name.rsplit('/').next().unwrap_or(name);
        let mut parts = name_parts(name.split('.').next().unwrap_or(name));
        parts.retain(|part| {
            !matches!(
                part.as_str(),
                "test" | "tests" | "run" | "all" | "js" | "ts" | "coverage"
            )
        });
        Some(if parts.is_empty() {
            Suite::All
        } else {
            Suite::Named(parts)
        })
    }

    /// Whether it runs tests that `npm test` is there to run.
    fn is_of_units(&self) -> bool {
        match self.suite() {
            Some(Suite::All) => false,
            Some(Suite::Named(parts)) => self.kind == CheckKind::Test && parts == ["unit"],
            None => {
                self.kind == CheckKind::Test
                    && !matches!(self.runner, Runner::Playwright | Runner::Cypress)
            }
        }
    }

    /// The same run in the checkout `to` in place of `from`.
    pub fn moved(&self, from: &Path, to: &Path) -> Self {
        let folder = self.folder.as_deref().map(|folder| {
            let inner = folder.strip_prefix(from).ok();
            inner.map_or_else(|| folder.to_path_buf(), |inner| to.join(inner))
        });
        Self {
            folder,
            ..self.clone()
        }
    }

    /// The run once for each of its names.
    pub fn parts(&self) -> Vec<Self> {
        if self.names.len() < 2 {
            return vec![self.clone()];
        }
        let names = self.names.iter();
        names
            .map(|name| Self {
                names: vec![name.clone()],
                ..self.clone()
            })
            .collect()
    }

    /// Whether it can test code in the language of the file at `path`.
    pub fn knows(&self, path: &Path) -> bool {
        match (self.language, language_of(path)) {
            (Some(own), Some(other)) => own == other,
            _ => true,
        }
    }

    /// Whether the file at `path` is in the folder that it tests.
    pub fn is_around(&self, path: &Path) -> bool {
        /// Folders of tests and of what is built: the code is beside them.
        const BESIDE: &[&str] = &[
            "test",
            "tests",
            "__tests__",
            "spec",
            "e2e",
            "integration",
            "build",
            "_build",
            ".build",
            "out",
            "target",
        ];
        let Some(mut folder) = self.folder.as_deref() else {
            return false;
        };
        while let (Some(name), Some(parent)) = (folder.file_name(), folder.parent()) {
            if !BESIDE.iter().any(|beside| name == *beside) {
                break;
            }
            folder = parent;
        }
        path.starts_with(folder)
    }
}

/// The tests that a script runs, by its name.
#[derive(Debug, PartialEq)]
enum Suite {
    /// `test`, `test:run`, `run-tests.sh`
    All,
    /// `test:e2e`, `lint`: the other parts of its name.
    Named(Vec<String>),
}

/// The program of a run with its command, and its other arguments.
fn tool_of(words: &[String]) -> Option<(Vec<String>, Vec<String>)> {
    let name = tool_name(&words[0]);
    let args = &words[1..];
    if matches!(name.as_str(), "npm" | "pnpm" | "yarn" | "bun") {
        let at = manager_command(&name, args);
        let command = args.get(at)?;
        let is_run = matches!(command.as_str(), "run" | "run-script");
        let script = if is_run {
            skip_options(args, at + 1, MANAGER_OPTIONS)
        } else {
            at
        };
        let script_name = args.get(script)?.as_str();
        // `pnpm --filter web test`, `yarn workspace web test`
        let before = args[..at].iter().map(|word| match word.as_str() {
            "-F" | "-w" | "workspace" => "--workspace".to_string(),
            _ => word.clone(),
        });
        let rest = before.chain(args[script + 1..].iter().cloned()).collect();
        let is_tool = name_kind(script_name) != Some(CheckKind::Test)
            && matches!(
                known_tool(&tool_name(script_name), &args[script + 1..]),
                Some(Some(_))
            );
        let tool = match script_name {
            "test" if name == "bun" && !is_run => vec![name, "test".to_string()],
            "t" | "tst" => vec![SCRIPT.to_string(), "test".to_string()],
            _ if is_tool => vec![tool_name(script_name)],
            _ => vec![SCRIPT.to_string(), script_name.to_string()],
        };
        return Some((tool, rest));
    }
    let end = (1..=words.len()).find(|end| run_in(&words[..*end]).is_some())?;
    let mut tool = match name.as_str() {
        "py.test" => vec!["pytest".to_string()],
        "gotestsum" => vec!["go".to_string(), "test".to_string()],
        _ if known_tool(&name, args).is_some() => vec![name],
        // `./scripts/test.sh`, `bash scripts/test.sh`
        _ if is_interpreter(&name) || SHELL_PROGRAMS.contains(&name.as_str()) => Vec::new(),
        _ => vec![words[0].trim_start_matches("./").to_string()],
    };
    let mut rest = words[1..end].iter();
    while let Some(word) = rest.next() {
        if VALUE_OPTIONS.contains(&word.as_str()) || CHOOSING_OPTIONS.contains(&word.as_str()) {
            rest.next();
        } else if !word.starts_with(['-', '+']) {
            tool.push(match word.as_str() {
                "t" => "test".to_string(),
                _ => word.trim_start_matches("./").to_string(),
            });
        }
    }
    if tool.is_empty() {
        // `node --test`
        tool.push(tool_name(&words[0]));
    }
    Some((tool, words[end..].to_vec()))
}

/// The language of the code that a run is about; `None` when that can be
/// any: `make test`, `./ci.sh`.
fn language(runner: Runner, tool: &str) -> Option<&'static str> {
    use Runner as R;
    Some(match runner {
        R::CargoTest | R::Nextest | R::CargoBuild => "Rust",
        R::Vitest | R::Jest | R::Mocha | R::Tap | R::Ava | R::Playwright | R::Cypress => {
            "JavaScript"
        }
        R::Bun | R::Deno | R::Yarn | R::Tsc | R::Eslint | R::SvelteCheck | R::Biome => "JavaScript",
        R::Pytest | R::Unittest | R::Ruff | R::Mypy | R::Pyright | R::Flake8 => "Python",
        R::Go | R::GoBuild | R::Golangci => "Go",
        R::Swift | R::Xcode | R::XcodeBuild => "Swift",
        R::Rspec | R::Minitest => "Ruby",
        R::Phpunit => "PHP",
        R::Dotnet | R::DotnetBuild => ".NET",
        R::Dart => "Dart",
        R::Zig => "Zig",
        R::Script | R::Build if tool == SCRIPT => "JavaScript",
        R::Script if matches!(tool, "pylint" | "ty" | "pyrefly") => "Python",
        R::Build if tool == "swift" => "Swift",
        R::Build => "JavaScript",
        _ => return None,
    })
}

/// The language of the file at `path`, as [`language`] names it; `None`
/// when tests in any language can depend on it.
pub(super) fn language_of(path: &Path) -> Option<&'static str> {
    Some(match path.extension()?.to_str()? {
        "rs" => "Rust",
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "svelte" | "vue" => {
            "JavaScript"
        }
        "py" | "pyi" => "Python",
        "go" => "Go",
        "swift" => "Swift",
        "rb" => "Ruby",
        "php" => "PHP",
        "cs" => ".NET",
        "dart" => "Dart",
        "zig" => "Zig",
        _ => return None,
    })
}

/// Options that choose which tests run, with their value.
const CHOOSING_OPTIONS: &[&str] = &[
    "-k",
    "-m",
    "-t",
    "-g",
    "-p",
    "-run",
    "--run",
    "--grep",
    "--filter",
    "--test",
    "--tests",
    "--testNamePattern",
    "--testPathPattern",
    "--testPathPatterns",
    "--package",
    "--workspace",
    "--spec",
    "--project",
    "--testsuite",
    "-only-testing",
    "-Dtest",
    "-scheme",
    "--example",
    "--bin",
];

/// The option that a short one stands for, where both are common.
fn long_name(option: &str) -> &str {
    match option {
        "-p" => "--package",
        "-t" => "--testNamePattern",
        "-g" => "--grep",
        "-run" => "--run",
        _ => option,
    }
}

/// Options whose value is no test. That of a folder is in
/// [`Scope::folder`].
const VALUE_OPTIONS: &[&str] = &[
    "-j",
    "-n",
    "-c",
    "-o",
    "-C",
    "--prefix",
    "--dir",
    "--cwd",
    "--directory",
    "--manifest-path",
    "--package-path",
    "--root",
    "--rootDir",
    "--test-dir",
    "--jobs",
    "--reporter",
    "--reporters",
    "--format",
    "--color",
    "--workers",
    "--maxWorkers",
    "--threads",
    "--test-threads",
    "--timeout",
    "--testTimeout",
    "--retries",
    "--seed",
    "--tb",
    "--config",
    "--output",
    "--outputFile",
    "--log-level",
    "--features",
    "--profile",
    "--target",
    "--count",
    "-count",
    "-destination",
    "-derivedDataPath",
    "-workspace",
    "-project",
    "-configuration",
    "-sdk",
];

#[cfg(test)]
mod tests {
    use super::super::review_runners::commands_in;
    use super::*;

    /// Of the run in `command`, which starts in `/app`: `web: npm test` for
    /// one in `/app/web`.
    fn of(command: &str) -> Scope {
        let (folder, command) = command.split_once(": ").unwrap_or(("", command));
        let folder = Path::new("/app").join(folder);
        let words = &commands_in(command)[0].words;
        Scope::of(words, Some(folder)).unwrap_or_else(|| panic!("{command}"))
    }

    #[test]
    fn what_a_later_run_says_about_one_that_failed() {
        use Relation::*;
        for (failed, later, expected) in [
            ("npm test", "npm test", Covers),
            ("npm test", "npm run test", Covers),
            ("npm test", "CI=1 npm test -- --reporter=dot", Covers),
            ("npm test -- --reporter dot | tail -3", "npm test", Covers),
            ("npm test", "npm run test -- -t login", Narrower),
            ("npm run test:unit", "npm test", Covers),
            ("npm test -- a.test.ts", "npm test", Covers),
            ("npm test", "npm test -- a.test.ts", Narrower),
            ("npm test -- a.test.ts", "npm test -- b.test.ts", Other),
            ("npm run test:e2e", "npm run test:unit", Other),
            ("npm run test:e2e", "npm test", Maybe),
            ("npm test", "npm run test:unit", Maybe),
            ("npx vitest run src/a.test.ts", "npx vitest run", Covers),
            ("npx vitest run src/a.test.ts", "npm test", Covers),
            ("npm test", "npx vitest run src/a.test.ts", Narrower),
            ("npm test", "npx vitest run", Maybe),
            ("npx playwright test", "npm test", Maybe),
            ("npx playwright test", "npx vitest run", Other),
            ("npx vitest run", "yarn vitest run", Covers),
            ("pnpm --filter web test", "pnpm --filter api test", Other),
            ("pnpm --filter web test", "pnpm -r test", Covers),
            ("cargo test", "cargo test -p core", Narrower),
            ("cargo test -p core", "cargo test", Covers),
            ("cargo test -p core", "cargo test -p app", Other),
            ("cargo test login", "cargo +nightly t", Covers),
            ("cargo test -- --nocapture", "cargo test", Covers),
            ("cargo test login", "cargo test logout", Other),
            ("cargo test login_works", "cargo test login", Covers),
            ("cargo test login", "cargo test login_works", Narrower),
            (
                "npx vitest run src/login.test.ts",
                "npx vitest run login",
                Covers,
            ),
            ("npm test -- src/login.test.ts", "npm test -- login", Maybe),
            (
                "npm test -- -t login",
                "npm test -- src/login.test.ts",
                Maybe,
            ),
            ("cargo test --package=core", "cargo test -p core", Covers),
            ("cargo nextest run", "cargo test", Covers),
            ("cargo test", "cargo nextest run", Maybe),
            ("cargo test", "make test", Covers),
            ("cargo test", "npm test", Other),
            ("make test", "npm test", Maybe),
            ("pytest tests/a.py::test_x", "pytest tests/a.py", Covers),
            ("pytest tests/a.py", "python3 -m pytest -q", Covers),
            ("pytest tests/", "pytest ./tests -n 4", Covers),
            ("pytest", "pytest -q .", Covers),
            ("pytest tests/a", "pytest tests/ab", Other),
            ("pytest", "pytest -k login", Narrower),
            ("pytest -k login", "pytest tests/test_login.py", Maybe),
            ("pytest -k 'login and not slow'", "pytest -k login", Maybe),
            ("pytest -k login", "pytest -k logout", Other),
            ("pytest", "python -m unittest", Maybe),
            ("bash scripts/test.sh", "./scripts/test.sh", Covers),
            ("go test ./pkg/...", "go test ./...", Covers),
            // In other folders.
            ("web: npm test", "api: npm test", Other),
            ("web: npm test", "npm test", Maybe),
            ("npm test", "web: npm test", Maybe),
            ("web: pytest tests", "pytest web/tests", Covers),
            ("web: npm test", "api: make test", Maybe),
            // Checks.
            ("npm run lint", "npm run lint", Covers),
            ("npm run lint", "npm run typecheck", Other),
            ("npx tsc --noEmit", "npm run check", Maybe),
            ("npx tsc --noEmit", "npx eslint .", Other),
            ("cargo build", "cargo test", Covers),
            ("cargo clippy", "cargo test", Other),
            ("cargo build", "cargo test login", Other),
            ("npm run build", "npm test", Other),
        ] {
            assert_eq!(
                of(later).rerun_of(&of(failed)),
                expected,
                "{failed} > {later}"
            );
        }
        // The folder is not known.
        let unknown = Scope {
            folder: None,
            ..of("npm test")
        };
        assert_eq!(unknown.rerun_of(&of("npm test")), Maybe);
        assert_eq!(of("npm test").rerun_of(&unknown), Maybe);
    }

    #[test]
    fn the_files_that_a_run_is_about() {
        let is_about = |command: &str, path: &str| {
            let (scope, path) = (of(command), Path::new(path));
            scope.knows(path) && scope.is_around(path)
        };
        for (command, path) in [
            ("npm test", "/app/src/a.ts"),
            ("npm test", "/app/web/a.svelte"),
            ("npm test", "/app/package.json"),
            ("web: npm test", "/app/web/a.ts"),
            ("web/tests: pytest", "/app/web/a.py"),
            ("make test", "/app/src/a.rs"),
            ("cargo test -p core", "/app/core/src/lib.rs"),
        ] {
            assert!(is_about(command, path), "{command}: {path}");
        }
        for (command, path) in [
            ("web: npm test", "/app/api/a.ts"),
            ("web: npm test", "/app/package.json"),
            ("npm test", "/app/src/a.rs"),
            ("cargo test", "/app/src/a.ts"),
        ] {
            assert!(!is_about(command, path), "{command}: {path}");
        }
    }

    #[test]
    fn the_language_of_a_run() {
        for (command, expected) in [
            ("cargo test -p a", Some("Rust")),
            ("cargo clippy", Some("Rust")),
            ("npm test", Some("JavaScript")),
            ("yarn test", Some("JavaScript")),
            ("npx vitest run src/a.test.ts | tail -5", Some("JavaScript")),
            (
                "docker compose exec web npm run test:unit",
                Some("JavaScript"),
            ),
            ("npx vite build", Some("JavaScript")),
            ("uv run pytest -k login", Some("Python")),
            ("python3 -m unittest", Some("Python")),
            ("go test ./...", Some("Go")),
            ("swift build", Some("Swift")),
            // Can be any.
            ("make test", None),
            ("./scripts/test.sh", None),
        ] {
            assert_eq!(of(command).language, expected, "{command}");
        }
    }
}
