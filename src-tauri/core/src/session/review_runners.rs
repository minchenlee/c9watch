//! Which commands run tests, a build, a lint or a type check, for the
//! review card ([`super::review`]): by the names of the tools, of a
//! package's scripts (`npm run test:unit`) and of script files
//! (`./scripts/test.sh`).

use super::review::CheckKind;
use super::shell::{
    is_assignment, program_at, program_name, script_of, segments_of, skip_options, Script, Segment,
    SHELL_PROGRAMS,
};
use super::test_output::Runner;
use regex::Regex;
use std::sync::LazyLock;

/// Whether a command runs tests (`test`) or a build, lint or type check
/// (`check`). A test in any of its commands makes it a test run.
pub fn check_kind(command: &str) -> Option<CheckKind> {
    if !may_be_run(command) {
        return None;
    }
    kind_of(commands_in(command).iter().filter_map(|s| run_in(&s.words)))
}

/// The commands of `command`, with those that it gives to a shell on another
/// machine or in a container: `ssh host 'cd app && npm test'`,
/// `docker exec app sh -c '…'`.
pub(crate) fn commands_in(command: &str) -> Vec<Segment> {
    segments_of(command, &|words| {
        let program = launched(words)?;
        let text = if program_name(&program[0]) == "ssh" {
            let host = skip_options(
                program,
                1,
                &["-i", "-p", "-o", "-l", "-F", "-J", "-L", "-R", "-D", "-S"],
            );
            let script = program.get(host + 1..)?;
            (!script.is_empty()).then(|| script.join(" "))?
        } else {
            script_of(program)?
        };
        let before = &words[..words.len() - program.len()];
        let once = rounds(before).is_none();
        Some(Script { text, once })
    })
}

pub(crate) fn kind_of(runs: impl Iterator<Item = Found>) -> Option<CheckKind> {
    runs.map(|run| run.kind)
        .min_by_key(|kind| *kind != CheckKind::Test)
}

/// A quick look, before the text is read as commands: most commands are no
/// run.
pub(crate) fn may_be_run(command: &str) -> bool {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)test|spec|check|lint|build|compile|assemble|verify|valid|tsc|tsgo|jest|clippy|phpunit|mypy|ruff|pyright|flake8|biome|cucumber|playwright|cypress|\b(?:vet|tox|nox|ava|tap|tape|mocha|karma|bats|pest|prove|jasmine|e2e|ci|webpack|rollup|tsup|tsdown|parcel|ninja|prek|npm t|npm tst|cargo [cbt]|llvm-cov|tarpaulin|analyze|archive|pre-commit|lefthook|package|install|wdio|wtr|nightwatch|behave|credo|dialyzer|xcodebuild)\b",
        )
        .expect("a valid pattern")
    });
    WORDS.is_match(command)
}

/// A test run or a check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Found {
    pub kind: CheckKind,
    pub runner: Runner,
    /// Exit status 0 says that it passed. Not so with `--exit-zero`.
    pub by_status: bool,
    /// After a part that failed it runs the next, and when that passes the
    /// last lines do not say that one failed: `npm test --workspaces`,
    /// `./run-tests.sh`.
    pub goes_on: bool,
    /// It runs more than once, and how often is not known: `xargs -n1
    /// pytest`.
    pub repeated: bool,
    /// Warnings make it fail too: `eslint --max-warnings 0`.
    pub strict: bool,
}

impl Found {
    const fn new(kind: CheckKind, runner: Runner) -> Self {
        Self {
            kind,
            runner,
            by_status: true,
            goes_on: false,
            repeated: false,
            strict: false,
        }
    }

    /// [`Self::new`], for a program and its arguments.
    fn with_options(self, name: &str, args: &[String]) -> Self {
        let has = |flags: &[&str]| args.iter().any(|arg| flags.contains(&arg.as_str()));
        let starts = |flag: &str| args.iter().any(|arg| arg.starts_with(flag));
        // `-k`, `-ki`, `-kj4`.
        let has_letter = |letters: &[char]| {
            args.iter().any(|arg| {
                let flags = arg.strip_prefix('-').unwrap_or_default();
                let letters_only = flags.trim_end_matches(|c: char| c.is_ascii_digit());
                !letters_only.starts_with(['-', 'C', 'f', 'I', 'o', 'W'])
                    && letters_only.chars().all(|c| c.is_ascii_alphabetic())
                    && letters_only.contains(letters)
            })
        };
        // The scripts of several packages.
        let of_packages = match name {
            "npm" => {
                let named = args
                    .iter()
                    .filter(|arg| *arg == "-w" || arg.starts_with("--workspace"));
                has(&["-ws", "--workspaces", "--include-workspace-root"])
                    || starts("--workspaces=")
                    || named.count() > 1
            }
            "pnpm" | "bun" => {
                has(&["-r", "--recursive", "recursive"])
                    || args.windows(2).any(|pair| {
                        matches!(pair[0].as_str(), "--filter" | "-F")
                            && pair[1].contains(['*', '.', '{', '[', '!'])
                    })
                    || args.iter().any(|arg| {
                        arg.strip_prefix("--filter=")
                            .is_some_and(|names| names.contains(['*', '.', '{', '[', '!']))
                    })
            }
            "yarn" => has(&["foreach"]),
            _ => false,
        };
        // It ends with 0 whatever it finds, or can.
        let hides_status = match name {
            // npm 7 and 8 do.
            "npm" => of_packages,
            "mvn" | "mvnw" => {
                has(&["-fn", "--fail-never"])
                    || args.iter().any(|arg| {
                        let arg = arg.to_ascii_lowercase();
                        arg.contains("failure.ignore") || arg.contains("testfailureignore")
                    })
            }
            _ => {
                has(&["--exit-zero", "--ignore-run-fail"])
                    || starts("--issues-exit-code")
                    || starts("--failure-exit-code")
            }
        };
        Self {
            by_status: self.by_status && !hides_status,
            goes_on: self.goes_on
                || of_packages
                || match name {
                    "make" | "gmake" => {
                        has(&["--keep-going", "--ignore-errors"]) || has_letter(&['k', 'i'])
                    }
                    "ninja" | "cmake" => has_letter(&['k']),
                    "mvn" | "mvnw" => hides_status,
                    _ => false,
                },
            strict: starts("--max-warnings")
                || has(&["--fail-on-warnings", "--error-on-warnings", "--warnings"]),
            ..self
        }
    }
}

const fn test(runner: Runner) -> Option<Found> {
    Some(Found::new(CheckKind::Test, runner))
}

const fn check(runner: Runner) -> Option<Found> {
    Some(Found::new(CheckKind::Check, runner))
}

/// The run of a kind, in a format that is not known.
fn script(kind: CheckKind) -> Option<Found> {
    Some(Found::new(kind, Runner::Script))
}

/// A run of the file at `path`. Whether a script ends at the first failure is
/// not known; a file of tests has one summary.
fn file_run(path: &str) -> Option<Found> {
    Some(Found {
        goes_on: !is_test_file(path),
        ..Found::new(file_kind(path)?, Runner::Script)
    })
}

/// What a simple command runs, if that is tests or a check. The script of
/// `ssh` or of a shell is no run by itself: see [`commands_in`].
pub(crate) fn run_in(words: &[String]) -> Option<Found> {
    let program = launched(words)?;
    let found = run_of(program)?;
    let name = tool_name(&program[0]);
    let rounds = rounds(&words[..words.len() - program.len()]);
    let found = found.with_options(&name, &program[1..]);
    Some(Found {
        // `find` ends with 0 whatever `-exec … ;` does.
        by_status: found.by_status && !(rounds == Some("find") && words.last()? != "+"),
        repeated: rounds.is_some(),
        ..found
    })
}

/// What of the words before a program runs it again and again.
fn rounds(before: &[String]) -> Option<&'static str> {
    let at = |name: &str| before.iter().position(|word| program_name(word) == name);
    if at("find").is_some() {
        return Some("find");
    }
    let options = &before[at("xargs")? + 1..];
    options
        .iter()
        .any(|arg| {
            ["-n", "-L", "-I", "-P", "-i", "-l", "--max", "--replace"]
                .iter()
                .any(|flag| arg.starts_with(flag))
        })
        .then_some("xargs")
}

fn run_of(words: &[String]) -> Option<Found> {
    let (program, args) = words.split_first()?;
    let has = |flags: &[&str]| args.iter().any(|arg| flags.contains(&arg.as_str()));
    if has(&[
        "--help",
        "--version",
        "--list",
        "--listTests",
        "--list-tests",
        "--collect-only",
        "--co",
        "--dry-run",
        "--showConfig",
        "--print-config",
        "--init",
        "--watch",
    ]) {
        return None;
    }
    let name = tool_name(program);
    if let Some(found) = known_tool(&name, args) {
        return found;
    }
    if is_interpreter(&name) || SHELL_PROGRAMS.contains(&name.as_str()) {
        return script_run(&name, args);
    }
    if program.contains('/') {
        return file_run(program);
    }
    None
}

/// The languages of the code that the runs in `command` test or check;
/// `None` when that can be any: `make test`, `./ci.sh`.
pub(crate) fn languages(command: &str) -> Option<Vec<&'static str>> {
    let segments = commands_in(command);
    let runs = segments.iter().filter(|s| run_in(&s.words).is_some());
    let mut found = runs
        .map(|segment| language(launched(&segment.words)?))
        .collect::<Option<Vec<_>>>()?;
    found.sort_unstable();
    found.dedup();
    (!found.is_empty()).then_some(found)
}

fn language(words: &[String]) -> Option<&'static str> {
    use Runner as R;
    let runner = run_in(words)?.runner;
    Some(match runner {
        R::CargoTest | R::Nextest | R::CargoBuild => "Rust",
        R::Vitest | R::Jest | R::Mocha | R::Tap | R::Ava | R::Playwright | R::Cypress => "Node",
        R::Bun | R::Deno | R::Yarn | R::Tsc | R::Eslint | R::SvelteCheck | R::Biome => "Node",
        R::Pytest | R::Unittest | R::Ruff | R::Mypy | R::Pyright | R::Flake8 => "Python",
        R::Go | R::GoBuild | R::Golangci => "Go",
        R::Swift | R::Xcode | R::XcodeBuild => "Swift",
        R::Rspec | R::Minitest => "Ruby",
        R::Phpunit => "PHP",
        R::Dotnet | R::DotnetBuild => ".NET",
        R::Dart => "Dart",
        R::Zig => "Zig",
        // The scripts of a `package.json`.
        R::Script | R::Build => match tool_name(&words[0]).as_str() {
            "npm" | "pnpm" | "bun" => "Node",
            _ => return None,
        },
        _ => return None,
    })
}

/// Which tests a test run asks for.
#[derive(Debug, PartialEq)]
pub(crate) struct RunScope {
    /// `cargo test`, `npm run test:unit`
    program: Vec<String>,
    /// Files, folders and names after it; none for all tests.
    names: Vec<String>,
    /// Options that choose among them (`-k login`).
    filters: Vec<String>,
}

impl RunScope {
    /// Of the first run in `command`.
    pub fn of(command: &str) -> Option<Self> {
        let segments = commands_in(command);
        let mut each = segments.iter().map(|segment| segment.words.as_slice());
        let words = each.find(|words| run_in(words).is_some())?;
        let words = &words[program_at(words)?.at..];
        let end = (1..=words.len()).find(|end| run_in(&words[..*end]).is_some())?;
        let mut scope = Self {
            program: words[..end].to_vec(),
            names: Vec::new(),
            filters: Vec::new(),
        };
        // `npm test` is `npm run test`.
        scope.program.retain(|word| word != "run");
        let mut rest = words[end..].iter();
        while let Some(word) = rest.next() {
            let option = word.split(['=', ':']).next().unwrap_or(word);
            if CHOOSING_OPTIONS.contains(&option) {
                let value = if option.len() < word.len() {
                    None
                } else {
                    rest.next()
                };
                scope
                    .filters
                    .push(format!("{word} {}", value.map_or("", |value| value)));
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

    /// Whether all that `other` runs is in this run too.
    pub fn covers(&self, other: &Self) -> bool {
        let holds = |name: &str, inner: &str| {
            inner
                .strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', ':']))
        };
        self.program == other.program
            && self
                .filters
                .iter()
                .all(|filter| other.filters.contains(filter))
            && (self.names.is_empty()
                || !other.names.is_empty()
                    && other
                        .names
                        .iter()
                        .all(|inner| self.names.iter().any(|name| holds(name, inner))))
    }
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
    "--spec",
    "--project",
    "--testsuite",
    "-only-testing",
    "-Dtest",
    "--example",
    "--bin",
];

/// Options whose value is no test.
const VALUE_OPTIONS: &[&str] = &[
    "-j",
    "-n",
    "-c",
    "-o",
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
];

/// `vitest@latest`, `/usr/bin/pytest`, `phpunit.phar`: the tool's name.
fn tool_name(program: &str) -> String {
    let name = program_name(program);
    let name = name.split('@').next().unwrap_or(&name);
    [".exe", ".cmd", ".phar", ".js", ".mjs", ".cjs", ".py"]
        .iter()
        .find_map(|end| name.strip_suffix(end))
        .unwrap_or(name)
        .to_string()
}

fn is_interpreter(name: &str) -> bool {
    matches!(
        name,
        "node" | "tsx" | "ts-node" | "ruby" | "php" | "perl" | "lua" | "pwsh"
    ) || name.starts_with("python")
        || name.starts_with("pypy")
}

/// The words of the program that does the work, past what only starts it:
/// `npx`, `uv run`, `bundle exec`, `python -m`, `docker exec app`...
fn launched(words: &[String]) -> Option<&[String]> {
    let mut words = words;
    for _ in 0..8 {
        words = &words[program_at(words)?.at..];
        let name = tool_name(&words[0]);
        let is = |at: usize, options: &[&str]| {
            words
                .get(at)
                .is_some_and(|word| options.contains(&word.as_str()))
        };
        let past_dashes = || words.iter().position(|word| word == "--").map(|at| at + 1);
        let next = match name.as_str() {
            "npx" | "pnpx" | "bunx" | "corepack" | "xargs" | "c8" | "nyc" => Some(skip_options(
                words,
                1,
                &[
                    "-p",
                    "--package",
                    "-w",
                    "--workspace",
                    "-n",
                    "-P",
                    "-I",
                    "-L",
                    "-d",
                    "-r",
                    "--reporter",
                    "--include",
                    "--exclude",
                ],
            )),
            "uvx" => Some(skip_options(words, 1, UV_OPTIONS)),
            "find" => words
                .iter()
                .position(|word| matches!(word.as_str(), "-exec" | "-execdir"))
                .map(|at| at + 1),
            "npm" | "pnpm" | "yarn" | "bun" => {
                let sub = skip_options(words, 1, MANAGER_OPTIONS);
                is(sub, &["exec", "dlx", "x"]).then(|| skip_options(words, sub + 1, UV_OPTIONS))
            }
            "uv" | "poetry" | "conda" | "mamba" | "micromamba" | "pipx" | "coverage" => {
                let sub = skip_options(words, 1, UV_OPTIONS);
                is(sub, &["run"]).then(|| {
                    let at = skip_options(words, sub + 1, UV_OPTIONS);
                    // `coverage run -m pytest`.
                    let module = words[sub + 1..at.min(words.len())]
                        .iter()
                        .position(|word| word == "-m");
                    module.map_or(at, |module| sub + 1 + module + 1)
                })
            }
            "bundle" => is(1, &["exec"]).then_some(2),
            "direnv" => is(1, &["exec"]).then_some(3),
            "cross-env" => Some(
                1 + words[1..]
                    .iter()
                    .take_while(|word| is_assignment(word))
                    .count(),
            ),
            "mise" | "dotenvx" | "dotenv" | "op" | "doppler" | "infisical" => past_dashes(),
            "nix" => words
                .iter()
                .position(|word| word == "-c" || word == "--command")
                .map(|at| at + 1),
            "docker" | "podman" | "docker-compose" => {
                let mut sub = skip_options(words, 1, DOCKER_OPTIONS);
                if is(sub, &["compose"]) {
                    sub = skip_options(words, sub + 1, DOCKER_OPTIONS);
                }
                // The container or image, then the command.
                is(sub, &["exec", "run"]).then(|| skip_options(words, sub + 1, DOCKER_OPTIONS) + 1)
            }
            "kubectl" => is(1, &["exec"]).then(past_dashes).flatten(),
            name if name.starts_with("python") || name == "py" => {
                let at = skip_options(words, 1, &["-W", "-X"]);
                words[..at.min(words.len())]
                    .iter()
                    .position(|word| word == "-m")
                    .map(|module| module + 1)
            }
            _ => None,
        };
        match next.filter(|next| *next < words.len()) {
            Some(next) if next > 0 => words = &words[next..],
            _ => break,
        }
    }
    Some(words)
}

const UV_OPTIONS: &[&str] = &[
    "--with",
    "--with-requirements",
    "--from",
    "--python",
    "-p",
    "--package",
    "--env-file",
    "--extra",
    "--group",
    "--project",
    "--directory",
    "-n",
    "--name",
    "--source",
    "--rcfile",
];

const MANAGER_OPTIONS: &[&str] = &[
    "-C",
    "--prefix",
    "--dir",
    "--cwd",
    "--workspace",
    "--filter",
    "-F",
    "--loglevel",
    "--reporter",
];

const DOCKER_OPTIONS: &[&str] = &[
    "-e",
    "--env",
    "--env-file",
    "-w",
    "--workdir",
    "-u",
    "--user",
    "-v",
    "--volume",
    "--mount",
    "--name",
    "--network",
    "-p",
    "--publish",
    "--entrypoint",
    "--platform",
    "-f",
    "--file",
    "--profile",
    "--project-name",
    "--index",
];

/// A tool this module knows: `Some(None)` when what it does here is no run.
fn known_tool(name: &str, args: &[String]) -> Option<Option<Found>> {
    let has = |flags: &[&str]| args.iter().any(|arg| flags.contains(&arg.as_str()));
    let words = || args.iter().filter(|arg| !arg.starts_with('-'));
    let sub_with = |options: &[&str]| {
        // `cargo +nightly test`.
        let from = usize::from(args.first().is_some_and(|arg| arg.starts_with('+')));
        let at = skip_options(args, from, options);
        (args.get(at).map_or("", String::as_str), at)
    };
    let sub = sub_with(&[]).0;
    let targets = |runner: Runner| {
        let kinds = words()
            .filter(|word| !is_assignment(word))
            .filter_map(|word| name_kind(word));
        kinds
            .min_by_key(|kind| *kind != CheckKind::Test)
            .map(|kind| Found::new(kind, runner))
    };
    Some(match name {
        "pytest" | "py.test" => test(Runner::Pytest),
        "unittest" => test(Runner::Unittest),
        "vitest" if matches!(sub, "list" | "init") => None,
        "vitest" => test(Runner::Vitest),
        "jest" => test(Runner::Jest),
        "mocha" => test(Runner::Mocha),
        "ava" => test(Runner::Ava),
        "tape" | "tap" => test(Runner::Tap),
        "jasmine" => test(Runner::Counted),
        "karma" | "testcafe" | "nightwatch" | "wdio" | "web-test-runner" | "wtr"
        | "cucumber-js" | "cucumber" | "behave" => test(Runner::Script),
        "playwright" if sub == "test" => test(Runner::Playwright),
        "cypress" if sub == "run" => test(Runner::Cypress),
        "playwright" | "cypress" => None,
        "rspec" => test(Runner::Rspec),
        "phpunit" | "pest" => test(Runner::Phpunit),
        "ctest" if has(&["-N", "--show-only"]) => None,
        "ctest" => test(Runner::Ctest),
        "bats" => test(Runner::Bats),
        "prove" => test(Runner::Prove),
        "tox" | "nox" => test(Runner::Tox),
        "npm" | "pnpm" | "yarn" | "bun" | "pdm" | "hatch" | "pixi" | "rye" | "poe" | "pipenv"
        | "composer" => return Some(package_script(name, args)),
        "cargo" => match sub_with(&["--manifest-path", "-p", "--package", "--config", "-Z"]).0 {
            "test" | "t" | "llvm-cov" | "tarpaulin" if has(&["--no-run"]) => {
                check(Runner::CargoBuild)
            }
            "llvm-cov" if has(&["nextest"]) => test(Runner::Nextest),
            "test" | "t" | "llvm-cov" | "tarpaulin" => test(Runner::CargoTest),
            "nextest" if has(&["list", "show-config"]) => None,
            "nextest" => test(Runner::Nextest),
            "check" | "c" | "clippy" | "build" | "b" => check(Runner::CargoBuild),
            "xtask" | "make" => return Some(targets(Runner::Script)),
            _ => None,
        },
        "go" => match sub_with(&["-C"]).0 {
            "test" if has(&["-list"]) => None,
            "test" if has(&["-c"]) => check(Runner::GoBuild),
            "test" => test(Runner::Go),
            "build" | "vet" => check(Runner::GoBuild),
            _ => None,
        },
        "gotestsum" => test(Runner::Go),
        "deno" => match sub {
            "test" => test(Runner::Deno),
            "check" | "lint" => check(Runner::Script),
            "task" => words()
                .nth(1)
                .and_then(|task| name_kind(task))
                .and_then(script),
            _ => None,
        },
        "swift" => match sub_with(&["--package-path", "-c", "--configuration"]).0 {
            "test" if has(&["list"]) => None,
            "test" => test(Runner::Swift),
            "build" => check(Runner::Build),
            _ => None,
        },
        "xcodebuild" if has(&["-list", "-version", "-showsdks", "-showBuildSettings"]) => None,
        "xcodebuild" if has(&["test", "test-without-building"]) => test(Runner::Xcode),
        "xcodebuild" => check(Runner::XcodeBuild),
        "dotnet" => match sub {
            "test" => test(Runner::Dotnet),
            "build" => check(Runner::DotnetBuild),
            _ => None,
        },
        "mix" => match sub {
            "test" => test(Runner::Counted),
            "compile" | "credo" | "dialyzer" => check(Runner::Script),
            _ => None,
        },
        "dart" | "flutter" => match sub {
            "test" => test(Runner::Dart),
            "analyze" | "build" => check(Runner::Script),
            _ => None,
        },
        "zig" => match sub {
            "test" => test(Runner::Zig),
            "build" if has(&["test"]) => test(Runner::Script),
            "build" => check(Runner::Script),
            _ => None,
        },
        "mvn" | "mvnw" if has(&["test", "verify", "integration-test"]) => test(Runner::Maven),
        "mvn" | "mvnw" if has(&["compile", "test-compile", "package", "install"]) => {
            check(Runner::Maven)
        }
        "gradle" | "gradlew" => {
            let mut kind = None;
            let mut excluded = false;
            for task in args {
                let left_out = std::mem::replace(&mut excluded, task == "-x");
                if left_out || task.starts_with('-') {
                    continue;
                }
                // `:app:testDebugUnitTest`: which variant says nothing.
                let task = task.rsplit(':').next().unwrap_or(task);
                let task = task.replace("Debug", "").replace("Release", "");
                kind = match name_kind(&task) {
                    Some(CheckKind::Test) => Some(CheckKind::Test),
                    None if task.starts_with("assemble") => kind.or(Some(CheckKind::Check)),
                    found => kind.or(found),
                };
            }
            kind.map(|kind| Found::new(kind, Runner::Gradle))
        }
        "make" | "gmake" if has(&["-n", "--just-print"]) => None,
        "make" | "gmake" | "just" | "task" | "rake" | "mage" | "invoke" | "inv" | "gulp"
        | "grunt" | "bazel" | "bazelisk" | "buck2" | "meson" | "earthly" | "rails" => {
            targets(Runner::Script)
        }
        "ninja" => targets(Runner::Script).or(check(Runner::Script)),
        "cmake" if has(&["--build"]) => targets(Runner::Script).or(check(Runner::Script)),
        "turbo" => targets(Runner::Turbo),
        "nx" => args
            .iter()
            .filter_map(|arg| name_kind(arg.rsplit(['=', ':']).next().unwrap_or(arg)))
            .min_by_key(|kind| *kind != CheckKind::Test)
            .map(|kind| Found::new(kind, Runner::Nx)),
        "pre-commit" | "prek" | "lefthook" if sub == "run" => check(Runner::Script),
        "tsc" | "vue-tsc" | "tsgo" => check(Runner::Tsc),
        "svelte-check" => check(Runner::SvelteCheck),
        "eslint" => check(Runner::Eslint),
        "oxlint" | "pylint" | "clippy-driver" => check(Runner::Script),
        "ruff" if matches!(sub, "format" | "clean" | "rule" | "server") => None,
        "ruff" => check(Runner::Ruff),
        "mypy" | "dmypy" => check(Runner::Mypy),
        "pyright" | "basedpyright" => check(Runner::Pyright),
        "flake8" => check(Runner::Flake8),
        "golangci-lint" if sub == "run" => check(Runner::Golangci),
        "staticcheck" => check(Runner::GoBuild),
        "biome" if matches!(sub, "check" | "lint" | "ci") => check(Runner::Biome),
        "vite" | "next" | "astro" | "nuxt" | "nuxi" | "ng" | "react-scripts" | "tauri"
        | "vue-cli-service" => match name_kind(sub) {
            Some(CheckKind::Test) => test(Runner::Script),
            Some(CheckKind::Check) if sub == "build" => check(Runner::Build),
            Some(CheckKind::Check) => check(Runner::Script),
            None => None,
        },
        "webpack" | "rollup" | "tsup" | "tsdown" | "esbuild" | "parcel" => check(Runner::Build),
        "mvn" | "mvnw" | "cmake" | "golangci-lint" | "biome" | "pre-commit" | "prek"
        | "lefthook" => None,
        _ => return None,
    })
}

/// `npm test`, `pnpm --filter web test:unit`, `yarn vitest run`: a script
/// of the package, or a tool it installed.
fn package_script(manager: &str, args: &[String]) -> Option<Found> {
    let mut at = skip_options(args, 0, MANAGER_OPTIONS);
    if manager == "npm" && args.get(at.wrapping_sub(1)).is_some_and(|arg| arg == "-w") {
        at += 1; // `npm -w web test`; pnpm's `-w` takes no value.
    }
    if args.get(at).is_some_and(|arg| arg == "workspace") {
        at += 2;
    } else if args.get(at).is_some_and(|arg| arg == "workspaces") {
        // `yarn workspaces foreach -A run test`.
        at = args.iter().position(|arg| arg == "run")?;
    }
    let sub = args.get(at)?.as_str();
    let is_run = matches!(sub, "run" | "run-script");
    if is_run {
        at = skip_options(args, at + 1, MANAGER_OPTIONS);
    }
    let name = args.get(at)?.as_str();
    let runner = if manager == "yarn" {
        Runner::Yarn
    } else {
        Runner::Script
    };
    let found = |kind| Some(Found::new(kind, runner));
    if !is_run {
        match (manager, name) {
            ("bun", "test") => return test(Runner::Bun),
            ("bun", "build") => return check(Runner::Build),
            ("npm" | "pnpm", "t" | "tst") => return found(CheckKind::Test),
            // Its other words are not scripts (`npm ci`).
            ("npm", name) if name != "test" => return None,
            (_, "ci") => return None,
            _ => {}
        }
    }
    let script = args.get(at..)?;
    match known_tool(&tool_name(name), &script[1..]) {
        // `yarn test` is no tool of that name.
        Some(tool) if name_kind(name) != Some(CheckKind::Test) || tool.is_some() => tool,
        _ => name_kind(name).and_then(found),
    }
}

/// `node --test`, `python tests/run.py`, `bash scripts/test.sh`.
fn script_run(interpreter: &str, args: &[String]) -> Option<Found> {
    if matches!(interpreter, "node" | "tsx") && args.iter().any(|arg| arg == "--test") {
        return test(Runner::Tap);
    }
    let at = skip_options(
        args,
        0,
        &["-r", "--require", "--import", "--loader", "-W", "-X", "-I"],
    );
    // `node -e '…'`, `python -c '…'`, `bash -n file`.
    if args[..at.min(args.len())]
        .iter()
        .any(|arg| matches!(arg.as_str(), "-e" | "-c" | "-p" | "-n" | "--check" | "-"))
    {
        return None;
    }
    let file = args.get(at)?;
    let rest = &args[at + 1..];
    match (tool_name(file).as_str(), rest.first().map(String::as_str)) {
        ("manage" | "setup", Some("test")) => return test(Runner::Unittest),
        ("manage" | "setup", Some("check")) => return check(Runner::Script),
        ("artisan", Some("test")) => return test(Runner::Phpunit),
        ("manage" | "setup" | "artisan", _) => return None,
        (name, _) if file.contains("/node_modules/") || file.contains("bin/") => {
            if let Some(found) = known_tool(name, rest) {
                return found;
            }
        }
        _ => {}
    }
    file_run(file)
}

/// `login.test.ts`, `login_test.rb`, `test_login.py`.
fn is_test_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    [".test.", ".spec.", "_test."]
        .iter()
        .any(|part| name.contains(part))
        || (name.starts_with("test_") && name.ends_with(".py"))
}

/// The kind of a script file of the project, by its name. A scratch file
/// (`/tmp/test.py`) tries something out: it is no test run.
fn file_kind(path: &str) -> Option<CheckKind> {
    if [
        "/tmp/",
        "/private/tmp/",
        "/var/folders/",
        "$TMPDIR",
        "${TMPDIR",
    ]
    .iter()
    .any(|temp| path.starts_with(temp))
    {
        return None;
    }
    let mut folders = path.rsplit('/');
    let name = folders.next().unwrap_or(path);
    let stem = name.split('.').next().unwrap_or(name);
    // `tests/run.sh`
    let runs_its_folder = matches!(stem, "run" | "all" | "run-all" | "run_all" | "main")
        && folders.next().and_then(name_kind) == Some(CheckKind::Test);
    match name_kind(stem) {
        Some(CheckKind::Test) => Some(CheckKind::Test),
        _ if is_test_file(path) || runs_its_folder => Some(CheckKind::Test),
        // `check_prices.py` is not a check of the code.
        Some(CheckKind::Check)
            if name_parts(stem).iter().all(|part| {
                matches!(
                    part.as_str(),
                    "lint"
                        | "build"
                        | "check"
                        | "checks"
                        | "typecheck"
                        | "types"
                        | "verify"
                        | "ci"
                        | "all"
                        | "run"
                )
            }) =>
        {
            Some(CheckKind::Check)
        }
        _ => None,
    }
}

/// The parts of a name: `test:unit`, `check-types`, `testDebugUnitTest`.
fn name_parts(name: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut after_lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() || (c.is_uppercase() && after_lower) {
            parts.push(String::new());
        }
        if c.is_alphanumeric() {
            if let Some(part) = parts.last_mut() {
                part.extend(c.to_lowercase());
            }
        }
        after_lower = !c.is_uppercase() && c.is_alphanumeric();
    }
    parts.retain(|part| !part.is_empty());
    parts
}

/// What a script or target of this name runs.
fn name_kind(name: &str) -> Option<CheckKind> {
    let parts = name_parts(name);
    let has = |words: &[&str]| parts.iter().any(|part| words.contains(&part.as_str()));
    if has(&[
        "watch",
        "setup",
        "install",
        "prepare",
        "clean",
        "gen",
        "generate",
        "codegen",
        "update",
        "create",
        "new",
        "add",
        "serve",
        "server",
        "start",
        "stop",
        "dev",
        "ui",
        "open",
        "debug",
        "data",
        "seed",
        "report",
        "docs",
        "deploy",
        "publish",
        "release",
        "env",
        "config",
        "up",
        "down",
        "reset",
        "fixture",
        "fixtures",
        "download",
        "browsers",
        "image",
        "storybook",
        // Says nothing about whether the code works (`cargo fmt --check`).
        "format",
        "fmt",
        "prettier",
    ]) {
        None
    } else if has(&[
        "lint",
        "types",
        "typecheck",
        "tsc",
        "build",
        "compile",
        "eslint",
        "clippy",
    ]) {
        Some(CheckKind::Check)
    } else if has(&[
        "test",
        "tests",
        "e2e",
        "spec",
        "specs",
        "unittest",
        "unittests",
        "runtests",
    ]) {
        Some(CheckKind::Test)
    } else if has(&["check", "checks", "verify", "validate", "ci"]) {
        Some(CheckKind::Check)
    } else {
        None
    }
}

#[cfg(test)]
#[path = "review_runners_tests.rs"]
mod tests;
