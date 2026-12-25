//! Which of the test suites of a project a run is about, for
//! [`super::Scope`].
//!
//! A project can have more than one: `npx vitest run` and `npx vitest run
//! --config e2e.config.ts`, `npm test` and `npm run test:e2e`, `pytest` and
//! `pytest --runslow`. That one of them passed says nothing about the others.

use super::super::review::{is_test_path, CheckKind};
use super::super::review_names::holds;
use super::super::review_options::ENVIRONMENT;
use super::super::review_runners::{name_kind, name_parts};
use super::super::shell::is_assignment;
use super::super::test_output::Runner;
use super::{language_of, Scope, MARKS};
use std::collections::BTreeSet;
use std::path::Path;

/// What tells the tests of a run from other ones of the project, by its
/// words. The names of files and tests are not in it, for those are of the
/// same suite: `pytest -k login`.
#[derive(Debug, Clone, PartialEq)]
pub(in super::super) struct TestSet {
    /// `e2e` of `npm run test:e2e`.
    kinds: BTreeSet<String>,
    /// The same, when that is a folder of the project: `web` of `test:web`.
    folders: BTreeSet<String>,
    /// With these, more tests run: `--runslow`, `--features postgres`,
    /// `DATABASE_URL=…`.
    more: BTreeSet<String>,
    /// And with these, others: `--config e2e.config.ts`, and any option that
    /// is not known.
    others: BTreeSet<String>,
}

/// Kinds of tests that are about all of the code, also when a folder has this
/// name.
const KINDS: &[&str] = &[
    "acceptance",
    "browser",
    "contract",
    "cypress",
    "e2e",
    "functional",
    "integration",
    "playwright",
    "regression",
    "smoke",
    "system",
    "visual",
];

/// Options with which more tests run. Of the others in [`Scope::more`], more
/// of the same tests fail.
const MORE_TESTS: &[&str] = &[
    "--all",
    "--doc",
    "--doctest-glob",
    "--doctest-modules",
    "--include",
    "--include-ignored",
    "--include-workspace-root",
    "--recurse",
    "--recursive",
    "--run-skipped",
    "--run-slow",
    "--runslow",
    "--typecheck",
    "--typecheck.enabled",
    "-r",
];

fn is_kind(part: &str) -> bool {
    KINDS.contains(&part)
}

impl TestSet {
    /// `is_folder`: whether a folder of the project has this name.
    pub fn of(scope: &Scope, is_folder: impl Fn(&str) -> bool) -> Self {
        /// Names for the usual tests.
        const USUAL: &[&str] = &["spec", "specs", "unit", "units"];
        /// What Gradle has a task for each of: `jvmTest`.
        const TARGETS: &[&str] = &["common", "desktop", "js", "jvm", "native", "test", "tests"];
        let is_gradle = scope.runner == Runner::Gradle;
        let mut parts = scope.named_parts();
        parts.retain(|part| {
            let part = part.as_str();
            // The tests in `npm run verify` are the usual ones.
            scope.kind == CheckKind::Test
                && !USUAL.contains(&part)
                && !(is_gradle && TARGETS.contains(&part))
        });
        if scope.known_tool().is_none() {
            // `node e2e/run.mjs`
            let words = scope.tool.iter().flat_map(|word| name_parts(word));
            parts.extend(words.filter(|part| is_kind(part)));
        }
        let is_of_code = |part: &String| !is_kind(part) && is_folder(part);
        let (folders, kinds) = parts.into_iter().partition(is_of_code);
        let mut set = Self {
            kinds,
            folders,
            more: BTreeSet::new(),
            others: BTreeSet::new(),
        };
        let is_more = |text: &&String| {
            let option = text.split([' ', '=']).next().unwrap_or(text);
            match option.starts_with('-') {
                true => MORE_TESTS.contains(&option),
                // `make test e2e`
                false => name_kind(text) == Some(CheckKind::Test),
            }
        };
        set.more.extend(scope.more.iter().filter(is_more).cloned());
        // Tests of the whole program run there, and not in `test`.
        let is_late = match (scope.runner, scope.tool.last().map(String::as_str)) {
            (Runner::Maven, step) => matches!(
                step,
                Some("integration-test" | "verify" | "install" | "deploy")
            ),
            (Runner::Gradle, task) => matches!(task, Some("check" | "build")),
            _ => false,
        };
        if is_late {
            set.more.insert("integration-test".to_string());
        }
        for (kind, chosen) in &scope.only {
            let is_mark = MARKS.contains(&kind.as_str());
            // `-m 'not slow'` leaves some out, and `-e py312` says with what.
            let is_usual = |value: &&String| {
                let is_python = value.starts_with("py") && kind == ENVIRONMENT;
                !is_python && !value.starts_with("not ")
            };
            let chosen = chosen.iter().filter(is_usual).filter(|_| is_mark);
            set.more
                .extend(chosen.map(|value| format!("{kind} {value}")));
        }
        for text in &scope.other {
            match choice(scope.runner, text) {
                Choice::None => false,
                Choice::More => set.more.insert(text.clone()),
                Choice::Others => set.others.insert(text.clone()),
            };
        }
        set
    }

    /// Whether a folder of this name has tests that are about all of the code:
    /// `web-e2e`.
    pub fn is_name_of_a_kind(name: &str) -> bool {
        let parts = name_parts(name);
        parts.iter().any(|part| is_kind(part))
    }

    /// Whether the tests of `other` are all in it, as far as is known.
    pub fn holds(&self, other: &Self) -> bool {
        other.kinds.is_subset(&self.kinds) && self.has_options_of(other)
    }

    /// The same, when the names of the scripts say nothing.
    pub fn has_options_of(&self, other: &Self) -> bool {
        other.more.is_subset(&self.more) && other.others == self.others
    }

    /// Whether it can be about the file at `path` in the project.
    /// `is_for_browsers`: its tool drives one.
    pub fn is_about(&self, path: &Path, is_for_browsers: bool) -> bool {
        let text = path.to_string_lossy();
        let own = name_parts(&text);
        if !self.folders.iter().all(|folder| own.contains(folder)) {
            return false;
        }
        let (folder, name) = text.rsplit_once('/').unwrap_or(("", &text));
        let is_of_browser = |word: &str| matches!(word, "cy" | "pw");
        let mut middle = name.split('.').skip(1);
        let has_kind = middle.any(|word| is_kind(word) || is_of_browser(word));
        if !(has_kind || is_test_path(&text)) || language_of(path).is_none() {
            return true;
        }
        // It has tests: `e2e/login.spec.ts`, `src/login.e2e.ts`.
        let mut folders = folder.split('/');
        let is_beside_code = folders.any(|name| matches!(name, "src" | "__tests__"));
        let mut words = name_parts(name).into_iter();
        let is_of_kind = words.any(|word| is_kind(&word) || is_of_browser(&word))
            || (!is_beside_code && Self::is_name_of_a_kind(folder));
        let runs_kinds = is_for_browsers || self.kinds.iter().any(|kind| is_kind(kind));
        match is_of_kind {
            true => runs_kinds,
            false => !(runs_kinds && (is_beside_code || name.contains(".test."))),
        }
    }
}

impl Scope {
    /// Whether `other` ran a folder of tests, or a file in one, that is not
    /// among what this run was told to run: `node --test integration`, and
    /// then `node --test test`. `path`: the file that the tests of both can be
    /// about.
    pub fn misses_tests_of(&self, other: &Self, path: Option<&Path>, checkout: &Path) -> bool {
        let inner = path.map(|path| path.strip_prefix(checkout).unwrap_or(path));
        // Tests of one kind do not depend on those of another.
        if inner.is_some_and(|inner| is_test_path(&inner.to_string_lossy())) {
            return false;
        }
        let own = self.where_told(checkout);
        let is_part = matches!(
            self.runner,
            Runner::Vitest | Runner::Jest | Runner::Bun | Runner::Playwright
        );
        let has = |tests: &String| {
            let mut names = self.names.iter();
            let is_found = || self.finds(&checkout.join(tests).to_string_lossy());
            own.iter().any(|own| own.is_empty() || holds(own, tests)) && is_found()
                || (is_part && names.any(|name| tests.contains(name.as_str())))
        };
        let mut tests = other.where_told(checkout).into_iter();
        tests.any(|tests| {
            around_tests(&tests).is_some_and(|around| {
                inner.is_none_or(|inner| inner.starts_with(around)) && !has(&tests)
            })
        })
    }

    /// Whether it was told to run files, and each of them is outside of
    /// `checkout` or `is_gone`: tests that were there only for a while.
    pub fn is_for_a_while(&self, checkout: &Path, is_gone: impl Fn(&Path) -> bool) -> bool {
        let told = self.where_told(checkout);
        let mut files = told.iter().filter(|told| !told.is_empty()).peekable();
        files.peek().is_some()
            && files.all(|file| Path::new(file).is_absolute() || is_gone(&checkout.join(file)))
    }

    /// Whether the folders that it was told to run are those that each tool
    /// looks in: `tests`.
    pub fn is_of_usual_tests(&self, checkout: &Path) -> bool {
        let is_usual = |told: &String| {
            let mut parts = told.split('/');
            told.is_empty() || parts.any(|part| matches!(part, "test" | "tests"))
        };
        self.where_told(checkout).iter().all(is_usual)
    }

    /// The files and folders in `checkout` that it was told to run: its
    /// names, or else its script or its folder. None when they are names of
    /// tests. One in another place has its whole path.
    fn where_told(&self, checkout: &Path) -> Vec<String> {
        use Runner as R;
        let has_paths = self.is_go()
            || self.known_tool().is_none()
            || matches!(
                self.language,
                Some("JavaScript" | "Python" | "Ruby" | "PHP" | "Dart")
            )
            || matches!(self.runner, R::Bats | R::Prove);
        let Some(folder) = self.folder.as_deref().filter(|_| has_paths) else {
            return Vec::new();
        };
        let inner = |name: &str| {
            let name = name.trim_end_matches("...").trim_end_matches('/');
            let path = folder.join(if name == "." { "" } else { name });
            let inner = path.strip_prefix(checkout).unwrap_or(&path);
            inner.to_string_lossy().trim_end_matches('/').to_string()
        };
        match (self.told(), self.tool.as_slice()) {
            ([], [script]) if self.runner == R::Script && script.contains(['/', '.']) => {
                vec![inner(script)]
            }
            ([], _) => vec![inner("")],
            (names, _) => names.iter().map(|name| inner(name)).collect(),
        }
    }
}

/// The folder whose tests are at `path`, when that is in a folder for tests:
/// `web` for `web/e2e/login.spec.ts`.
fn around_tests(path: &str) -> Option<&Path> {
    const TESTS: &[&str] = &[
        "check", "checks", "spec", "specs", "t", "test", "tests", "xt",
    ];
    let mut before = 0;
    for part in path.split('/') {
        let is_file = before + part.len() == path.len() && part.contains('.');
        let words = name_parts(part);
        let mut words = words.iter().map(String::as_str);
        if !is_file && words.any(|word| TESTS.contains(&word) || is_kind(word)) {
            return Some(Path::new(path[..before].trim_end_matches('/')));
        }
        before += part.len() + 1;
    }
    None
}

/// What an option says about which tests run.
#[derive(Debug, PartialEq)]
enum Choice {
    /// Nothing: only how they are built and run.
    None,
    /// More than without it.
    More,
    /// Others, or that is not known.
    Others,
}

/// What `text`, one of [`Scope::other`], says to `runner`.
fn choice(runner: Runner, text: &str) -> Choice {
    use Runner as R;
    const MORE: &[&str] = &[
        "--all-features",
        "--all-targets",
        "--build-tags",
        "--features",
        "--tags",
        "--traits",
        "-F",
        "-tags",
    ];
    const NONE: &[&str] = &[
        "--anyio-mode",
        "--asyncio-mode",
        "--bun",
        "--cargo-profile",
        "--conditions",
        "--data-file",
        "--dev",
        "--edition",
        "--env-file",
        "--headed",
        "--import",
        "--import-mode",
        "--loader",
        "--no-check",
        "--no-isolate",
        "--no-threads",
        "--node-modules-dir",
        "--order",
        "--order-by",
        "--pool",
        "--poolOptions",
        "--preload",
        "--profile",
        "--pythonwarnings",
        "--rcfile",
        "--release",
        "--require",
        "--sequence",
        "--snapshot-update",
        "--target",
        "--testUpdateSnapshots",
        "--tsconfig",
        "--update",
        "--update-snapshots",
        "--updateSnapshot",
        "--updateSnapshots",
        "-W",
        "-Z",
        "-asmflags",
        "-buildmode",
        "-compiler",
        "-cpu",
        "-gcflags",
        "-ldflags",
        "-mod",
        "-modfile",
        "-overlay",
        "-r",
        "-u",
        "-vet",
    ];
    /// Of tools that build what they run: for what, and how.
    const BUILD: &[&str] = &[
        "--arch",
        "--build-config",
        "--configuration",
        "--framework",
        "--os",
        "--property",
        "--runtime",
        "-C",
        "-Xcc",
        "-Xlinker",
        "-Xswiftc",
        "-a",
        "-arch",
        "-c",
        "-configuration",
        "-destination",
        "-f",
        "-p",
        "-sdk",
        "-toolchain",
        "-xcconfig",
    ];
    /// Variables that tests can fail by, and that leave none out.
    const VARIABLES: &[&str] = &[
        "APP_ENV",
        "CGO_ENABLED",
        "GOARCH",
        "GOFLAGS",
        "GOOS",
        "LANG",
        "LC_ALL",
        "NODE_ENV",
        "NODE_OPTIONS",
        "PYTHONHASHSEED",
        "PYTHONWARNINGS",
        "RACK_ENV",
        "RAILS_ENV",
        "RUSTDOCFLAGS",
        "RUSTFLAGS",
        "TZ",
    ];
    let (option, value) = text.split_once([' ', '=']).unwrap_or((text, ""));
    if is_assignment(text) {
        let is_known = VARIABLES.contains(&option) && !value.contains("-tags");
        return if is_known { Choice::None } else { Choice::More };
    }
    // `--poolOptions.threads.maxThreads`
    let name = option.split('.').next().unwrap_or(option);
    let is_built = matches!(runner, R::Dotnet | R::Swift | R::Ctest | R::Xcode);
    let is_config = matches!(
        name,
        "-c" | "--config" | "--configFile" | "--config-file" | "--configuration"
    );
    // `-o cache_dir=/tmp/x`
    let is_of_output = matches!(name, "-o" | "--override-ini")
        && (value.starts_with("cache_dir") || value.starts_with("log_"));
    // `cargo +nightly test`, `node --experimental-strip-types --test`
    let is_version = name.starts_with('+') || name.starts_with("--experimental-");
    if (runner != R::Nx && NONE.contains(&name))
        || is_version
        || is_of_output
        || (is_built && BUILD.contains(&name))
        || (is_config && is_usual_config(value))
    {
        Choice::None
    } else if MORE.contains(&name)
        || matches!(runner, R::Gradle | R::Maven)
            && (name.starts_with("-P") || name.starts_with("-D"))
    {
        Choice::More
    } else {
        Choice::Others
    }
}

/// Whether a tool takes the settings at `path` also when it is not told so:
/// `vitest.config.ts`, `pytest.ini`.
fn is_usual_config(path: &str) -> bool {
    const PARTS: &[&str] = &[
        "cfg",
        "cjs",
        "conf",
        "config",
        "cts",
        "cypress",
        "dist",
        "ini",
        "jest",
        "js",
        "json",
        "mjs",
        "mocharc",
        "mts",
        "phpunit",
        "playwright",
        "pyproject",
        "pytest",
        "setup",
        "toml",
        "tox",
        "ts",
        "vite",
        "vitest",
        "xml",
        "yml",
    ];
    let name = path.trim_start_matches("./");
    let parts = name_parts(name);
    !name.contains('/') && !parts.is_empty() && parts.iter().all(|part| PARTS.contains(&&**part))
}

#[cfg(test)]
#[path = "review_test_sets_tests.rs"]
mod tests;
