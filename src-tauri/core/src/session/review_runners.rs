//! Which commands run tests, a build, a lint or a type check, for the
//! review card ([`super::review`]): by the names of the tools, of a
//! package's scripts (`npm run test:unit`) and of script files
//! (`./scripts/test.sh`).

use super::review::CheckKind;
use super::review_launchers::{is_python, launch};
use super::review_options::{manager_meaning, Means};
use super::review_rules::pattern;
use super::shell::{
    is_assignment, program_name, reads_script_from_input, script_of, segments_of, skip_options,
    Script, Segment, SHELL_PROGRAMS,
};
use super::test_output::Runner;
use regex::Regex;
use std::sync::{Arc, LazyLock};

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
/// `docker exec app sh -c '…'`, `ssh host <<EOF`.
pub(crate) fn commands_in(command: &str) -> Vec<Segment> {
    segments_of(command, &|words| {
        let launch = launch(words)?;
        let program = launch.program;
        let remote = program_name(&program[0]) == "ssh";
        let text = if let Some(script) = launch.script {
            Some(script.to_string())
        } else if remote {
            let host = skip_options(
                program,
                1,
                &["-i", "-p", "-o", "-l", "-F", "-J", "-L", "-R", "-D", "-S"],
            );
            let script = program.get(host + 1..)?;
            let on_input = script.is_empty() || reads_script_from_input(script);
            (!on_input).then(|| script.join(" "))
        } else if reads_script_from_input(program) {
            None
        } else {
            Some(script_of(program)?)
        };
        let once = launch.rounds.is_none();
        Some(Script { text, remote, once })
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
        pattern(
            r"(?i)test|spec|check|lint|build|compile|assemble|verify|valid|tsc|tsgo|jest|clippy|phpunit|mypy|ruff|pyright|flake8|biome|cucumber|playwright|cypress|kaocha|busted|\b(?:vet|tox|nox|ava|tap|tape|mocha|karma|bats|pest|prove|jasmine|e2e|ci|webpack|rollup|tsup|tsdown|parcel|ninja|prek|npm t|npm tst|cargo (?:[cbt]|mutants)|llvm-cov|tarpaulin|analyze|archive|pre-commit|lefthook|package|install|wdio|wtr|nightwatch|behave|credo|dialyzer|xcodebuild|ginkgo|nose2|trial|uvu|qunit|act|runCLI|coverage report)\b",
        )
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
    /// A tool that is not known started it. Most end as what they start, but
    /// that is no proof.
    pub by_another: bool,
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
            by_another: false,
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
            "make" | "gmake" => has(&["--ignore-errors"]) || has_letter(&['i']),
            "mvn" | "mvnw" | "mvnd" => {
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
        // Also when there is no such script.
        let hides_status = hides_status || has(&["--if-present"]);
        Self {
            by_status: self.by_status && !hides_status,
            goes_on: self.goes_on
                || of_packages
                || match name {
                    "make" | "gmake" => {
                        hides_status || has(&["--keep-going"]) || has_letter(&['k'])
                    }
                    "ninja" | "cmake" => has_letter(&['k']),
                    "mvn" | "mvnw" | "mvnd" => hides_status,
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

/// [`run_in`], of a command as it stands in its text.
pub(crate) fn run_at(segment: &Segment) -> Option<Found> {
    let found = run_in(&segment.words)?;
    // `queue run -- sh -c 'npm test'`
    let is_guess = |words: &Arc<[String]>| launch(words).is_some_and(|launch| launch.is_guess);
    Some(Found {
        by_another: found.by_another || segment.within.iter().any(is_guess),
        ..found
    })
}

/// What a simple command runs, if that is tests or a check. The script of
/// `ssh` or of a shell is no run by itself: see [`commands_in`].
pub(crate) fn run_in(words: &[String]) -> Option<Found> {
    let launch = launch(words)?;
    let found = run_of(launch.program)?;
    let name = tool_name(&launch.program[0]);
    let found = found.with_options(&name, &launch.program[1..]);
    // `find` ends with 0 whatever `-exec … ;` does.
    let hides_status = launch.rounds == Some("find") && words.last()? != "+";
    Some(Found {
        by_status: found.by_status && !hides_status,
        by_another: launch.is_guess,
        repeated: launch.rounds.is_some(),
        ..found
    })
}

/// [`run_in`], of the program itself.
pub(super) fn run_of(words: &[String]) -> Option<Found> {
    let (program, args) = words.split_first()?;
    let name = tool_name(program);
    if runs_nothing(&name, args) {
        return None;
    }
    if let Some(found) = known_tool(&name, args) {
        return found;
    }
    if is_interpreter(&name) || SHELL_PROGRAMS.contains(&name.as_str()) {
        return run_by_code(args).or_else(|| script_run(&name, args));
    }
    // `coverage run manage.py test`
    if program.ends_with(".py") {
        return script_run("python", words);
    }
    if program.contains('/') {
        return file_run(program);
    }
    // `python -m tests.test_login`
    if program.contains('.') {
        return file_run(&program.replace('.', "/"));
    }
    None
}

/// Whether the options of a tool say that it only lists or prepares what it
/// could run, or that it does not end.
fn runs_nothing(name: &str, args: &[String]) -> bool {
    let own = match name {
        "bats" => "-c --count",
        "bun" | "deno" => "--no-run",
        "just" => "-l -n -s --dump --evaluate --show --summary",
        "gradle" | "gradlew" => "-m",
        "make" | "gmake" => "-n --just-print -p --print-data-base -q --question -t --touch",
        "mocha" => "--list-interfaces --list-reporters",
        "prove" => "-D --dry",
        "rake" => "-n -D -P -T -W --describe --prereqs --tasks --where",
        "task" => "-a -l -n --dry --list-all --status --summary",
        "testcafe" => "-b --list-browsers",
        "tox" => "-a -l --listenvs --listenvs-all --notest --showconfig",
        "nox" => "-l --list-sessions",
        "ctest" => "-N --show-only",
        "bazel" | "bazelisk" => "--nobuild",
        _ => "",
    };
    let any = "--help --version --list --listTests --list-tests --collect-only --co --dry \
               --dry-run --showConfig --print-config --clearCache --init --watch";
    let holds = |options: &str, arg: &String| {
        // `--dry=json`
        let dry = arg.split('=').next().filter(|arg| arg.starts_with("--dry"));
        let mut options = options.split_whitespace();
        options.any(|option| option == arg || Some(option) == dry)
    };
    // What comes after these is for the tests: `tox -- -l`, `just test -n 4`.
    let is_end = |arg: &&String| *arg == "--" || (name == "just" && !arg.starts_with('-'));
    let mut before = args.iter().take_while(|arg| !is_end(arg));
    before.any(|arg| holds(own, arg)) || args.iter().any(|arg| holds(any, arg))
}

/// Code that calls a test tool: `node -e 'await startVitest(…)'`. What it
/// makes of the result is not known.
fn run_by_code(args: &[String]) -> Option<Found> {
    const CALLS: &[(&str, Runner)] = &[
        ("startVitest(", Runner::Vitest),
        ("createVitest(", Runner::Vitest),
        ("runCLI(", Runner::Jest),
        ("pytest.main(", Runner::Pytest),
        ("unittest.main(", Runner::Unittest),
        ("TextTestRunner(", Runner::Unittest),
    ];
    let is_called = |call: &str| args.iter().any(|arg| arg.contains(call));
    let (_, runner) = CALLS.iter().find(|(call, _)| is_called(call))?;
    Some(Found {
        by_status: false,
        ..Found::new(CheckKind::Test, *runner)
    })
}

/// `vitest@latest`, `/usr/bin/pytest`, `phpunit.phar`,
/// `node_modules/@playwright/test/cli.js`: the tool's name.
pub(super) fn tool_name(program: &str) -> String {
    let name = program_name(program);
    let name = name.split('@').next().unwrap_or(&name);
    let name = [".exe", ".cmd", ".phar", ".js", ".mjs", ".cjs", ".py"]
        .iter()
        .find_map(|end| name.strip_suffix(end))
        .unwrap_or(name);
    if matches!(name, "cli" | "index" | "main") {
        if let Some((_, path)) = program.rsplit_once("node_modules/") {
            let package = path.trim_start_matches('@').split('/').next();
            return package.unwrap_or(name).to_string();
        }
    }
    name.to_string()
}

pub(super) fn is_interpreter(name: &str) -> bool {
    matches!(
        name,
        "node" | "tsx" | "ts-node" | "ruby" | "php" | "perl" | "lua" | "pwsh"
    ) || is_python(name)
}

/// Whether `words` start with a tool, not with the name of a script: `pipenv
/// run pytest`, not `pipenv run test`.
pub(super) fn is_tool(words: &[String]) -> bool {
    let Some((program, args)) = words.split_first() else {
        return false;
    };
    let name = tool_name(program);
    is_interpreter(&name)
        || (name_kind(&name) != Some(CheckKind::Test)
            && matches!(known_tool(&name, args), Some(Some(_))))
}

/// A tool this module knows: `Some(None)` when what it does here is no run.
pub(super) fn known_tool(name: &str, args: &[String]) -> Option<Option<Found>> {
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
        | "cucumber-js" | "cucumber" | "behave" | "busted" | "kaocha" | "nosetests" | "nose2"
        | "trial" | "uvu" | "qunit" | "xctest" | "doctest" => test(Runner::Script),
        "playwright" if sub == "test" => test(Runner::Playwright),
        "cypress" if sub == "run" => test(Runner::Cypress),
        "playwright" | "cypress" => None,
        "rspec" => test(Runner::Rspec),
        "phpunit" | "pest" => test(Runner::Phpunit),
        "ctest" => test(Runner::Ctest),
        "bats" => test(Runner::Bats),
        "prove" => test(Runner::Prove),
        "tox" if matches!(sub, "config" | "devenv" | "list" | "quickstart") => None,
        "tox" | "nox" => test(Runner::Tox),
        "npm" | "pnpm" | "yarn" | "bun" | "pdm" | "hatch" | "pixi" | "rye" | "poe" | "pipenv"
        | "composer" => return Some(package_script(name, args)),
        "cargo" | "cross" => match sub_with(CARGO_OPTIONS).0 {
            "test" | "t" | "llvm-cov" | "tarpaulin" if has(&["--no-run"]) => {
                check(Runner::CargoBuild)
            }
            "llvm-cov" if has(&["nextest"]) => test(Runner::Nextest),
            "test" | "t" | "llvm-cov" | "tarpaulin" => test(Runner::CargoTest),
            "nextest" if has(&["list", "show-config"]) => None,
            "nextest" => test(Runner::Nextest),
            "check" | "c" | "clippy" | "build" | "b" => check(Runner::CargoBuild),
            "xtask" | "make" => return Some(targets(Runner::Script)),
            // These run cargo again: `cargo hack --each-feature test`.
            "hack" | "miri" | "careful" | "watch" => {
                let runs = |names: &[&str]| {
                    let mut commands = args.iter().filter_map(|arg| arg.split(' ').next());
                    commands.any(|command| names.contains(&command))
                };
                if runs(&["test", "t", "nextest"]) {
                    test(Runner::CargoTest)
                } else if runs(&["check", "clippy", "build"]) {
                    check(Runner::CargoBuild)
                } else {
                    None
                }
            }
            "mutants" => check(Runner::Script),
            _ => None,
        },
        "go" => match sub_with(&["-C"]).0 {
            "test" if has(&["-list", "-count=0"]) => None,
            "test" if has(&["-c"]) => check(Runner::GoBuild),
            "test" => test(Runner::Go),
            "build" | "vet" => check(Runner::GoBuild),
            _ => None,
        },
        "gotestsum" | "ginkgo" => test(Runner::Go),
        "deno" => match sub {
            "test" => test(Runner::Deno),
            "check" | "lint" => check(Runner::Script),
            "task" => {
                let from = 1 + args.iter().position(|arg| arg == "task").unwrap_or(0);
                let options = ["--cwd", "--config", "-c", "--filter", "-f"];
                let task = args.get(skip_options(args, from, &options));
                task.and_then(|task| name_kind(task)).and_then(script)
            }
            _ => None,
        },
        "swift" => match sub_with(&["--package-path", "-c", "--configuration"]).0 {
            "test" if has(&["list"]) => None,
            "test" => test(Runner::Swift),
            "build" => check(Runner::Build),
            // A program of the package: `swift run CoreTests`.
            "run" => words().nth(1).and_then(|name| file_run(name)),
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
            // `mix do compile, test`
            "do" if has(&["test"]) => test(Runner::Counted),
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
        "mvn" | "mvnw" | "mvnd" => {
            let skips = |arg: &String| {
                let option = arg.strip_suffix("=true").unwrap_or(arg);
                matches!(option, "-DskipTests" | "-Dmaven.test.skip")
            };
            // `mvn surefire:test`
            let has_tests = has(&["test", "package", "integration-test", "verify", "install"])
                || args.iter().any(|arg| arg.ends_with(":test"));
            if has_tests && !args.iter().any(skips) {
                test(Runner::Maven)
            } else if has_tests || has(&["compile", "test-compile"]) {
                check(Runner::Maven)
            } else {
                None
            }
        }
        "gradle" | "gradlew" => {
            let last_part = |task: &str| task.rsplit(':').next().unwrap_or(task).to_string();
            let skips_tests = args.windows(2).any(|pair| {
                pair[0] == "-x" && matches!(last_part(&pair[1]).as_str(), "test" | "check")
            });
            let mut kind = None;
            let mut excluded = false;
            for task in args {
                let left_out = std::mem::replace(&mut excluded, task == "-x");
                if left_out || task.starts_with('-') {
                    continue;
                }
                // `:app:testDebugUnitTest`: which variant says nothing.
                let task = last_part(task).replace("Debug", "").replace("Release", "");
                // `testClasses`, `compileTestJava`, `assembleAndroidTest`
                let prepares = task.ends_with("Classes")
                    || task.starts_with("assemble")
                    || task.starts_with("compile");
                kind = match name_kind(&task) {
                    _ if prepares => kind.or(Some(CheckKind::Check)),
                    // These run the tests too.
                    _ if !skips_tests && matches!(task.as_str(), "build" | "check") => {
                        Some(CheckKind::Test)
                    }
                    Some(CheckKind::Test) => Some(CheckKind::Test),
                    found => kind.or(found),
                };
            }
            kind.map(|kind| Found::new(kind, Runner::Gradle))
        }
        "bazel" | "bazelisk" | "buck2" => match sub {
            "test" | "coverage" => test(Runner::Script),
            "build" => check(Runner::Script),
            _ => None,
        },
        "make" | "gmake" | "just" | "task" | "rake" | "mage" | "invoke" | "inv" | "gulp"
        | "grunt" | "meson" | "earthly" | "rails" | "mise" | "devbox" | "melos" | "sail"
        | "stack" | "cabal" | "dune" | "lein" | "gleam" | "forge" | "crystal" | "nimble"
        | "pants" | "tuist" | "fastlane" | "hardhat" | "truffle" | "anchor" | "molecule" => {
            targets(Runner::Script)
        }
        "stestr" if sub == "run" => test(Runner::Script),
        "stestr" => None,
        // `sbt core/test`, `sbt "testOnly *Login"`
        "sbt" => args
            .iter()
            .filter_map(|task| name_kind(task.split(' ').next()?.rsplit(['/', ':']).next()?))
            .min_by_key(|kind| *kind != CheckKind::Test)
            .map(|kind| Found::new(kind, Runner::Script)),
        "terraform" | "tofu" | "helm" => match sub {
            "test" | "unittest" => test(Runner::Script),
            "validate" | "lint" => check(Runner::Script),
            _ => None,
        },
        // `clojure -M:test`
        "clojure" | "clj" => args
            .iter()
            .any(|arg| arg.starts_with('-') && arg.contains(":test"))
            .then(|| Found::new(CheckKind::Test, Runner::Script)),
        "rscript" | "julia" => {
            let calls = ["test(", "test_dir(", "test_file(", "test_local("];
            let is_test = args
                .iter()
                .any(|arg| calls.iter().any(|call| arg.contains(call)));
            is_test.then(|| Found::new(CheckKind::Test, Runner::Script))
        }
        // GitHub's workflows on this machine.
        "act" if has(&["-l", "-n", "--dryrun"]) => None,
        "act" => targets(Runner::Script).or(check(Runner::Script)),
        "nix" if sub == "flake" && has(&["check"]) => check(Runner::Script),
        "nix" => None,
        "coverage" => {
            let has_limit = args.iter().any(|arg| arg.starts_with("--fail-under"));
            (sub == "report" && has_limit).then(|| Found::new(CheckKind::Check, Runner::Coverage))
        }
        // `start-server-and-test start http://localhost:3000 test`
        "start-server-and-test" => args
            .last()
            .and_then(|name| name_kind(name))
            .and_then(script),
        "ninja" => targets(Runner::Script).or(check(Runner::Script)),
        "cmake" if has(&["--build", "--workflow"]) => {
            targets(Runner::Script).or(check(Runner::Script))
        }
        "npm-run-all" | "npm-run-all2" | "run-s" | "run-p" => targets(Runner::Script),
        "lerna" | "moon" | "rush" => args
            .iter()
            .filter_map(|arg| name_kind(arg.rsplit(':').next().unwrap_or(arg)))
            .min_by_key(|kind| *kind != CheckKind::Test)
            .map(|kind| Found::new(kind, Runner::Script)),
        // `concurrently npm:lint 'npm run test:unit'`
        "concurrently" => {
            let kinds = args.iter().filter_map(|arg| {
                let script = ["npm:", "yarn:", "pnpm:", "bun:", "node:"]
                    .iter()
                    .find_map(|manager| arg.strip_prefix(manager));
                match script {
                    Some(script) => name_kind(script),
                    None => check_kind(arg),
                }
            });
            kinds
                .min_by_key(|kind| *kind != CheckKind::Test)
                .map(|kind| Found::new(kind, Runner::Script))
        }
        "turbo" => targets(Runner::Turbo),
        "nx" if matches!(sub, "show" | "graph" | "list" | "report" | "reset") => None,
        "nx" => args
            .iter()
            .filter_map(|arg| name_kind(arg.rsplit(['=', ':']).next().unwrap_or(arg)))
            .min_by_key(|kind| *kind != CheckKind::Test)
            .map(|kind| Found::new(kind, Runner::Nx)),
        "pre-commit" | "prek" | "lefthook" if sub == "run" => check(Runner::Script),
        "tsc" | "vue-tsc" | "tsgo" => check(Runner::Tsc),
        "svelte-check" => check(Runner::SvelteCheck),
        "eslint" => check(Runner::Eslint),
        "oxlint" | "pylint" | "clippy-driver" | "lint-staged" => check(Runner::Script),
        "ty" | "pyrefly" if sub == "check" => check(Runner::Script),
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
        "cmake" | "golangci-lint" | "biome" | "pre-commit" | "prek" | "lefthook" => None,
        _ => return None,
    })
}

const CARGO_OPTIONS: &[&str] = &[
    "--manifest-path",
    "-p",
    "--package",
    "--config",
    "-Z",
    "-C",
    "--color",
];

/// Where the command of a package manager is among its arguments: `test` in
/// `pnpm --filter web test`.
pub(super) fn manager_command(manager: &str, args: &[String]) -> usize {
    past_options(manager, args, 0)
}

/// Where the options that a package manager has from the argument `at` on
/// end.
pub(super) fn past_options(manager: &str, args: &[String], mut at: usize) -> usize {
    while let Some(word) = args.get(at) {
        let option = manager_meaning(manager, word);
        let is_known = option.means != Means::Unknown;
        if word == "--" || !(is_known || word.starts_with('-')) {
            break;
        }
        at += if is_known && option.has_next { 2 } else { 1 };
    }
    at.min(args.len())
}

/// `npm test`, `pnpm --filter web test:unit`, `yarn vitest run`: a script
/// of the package, or a tool it installed.
fn package_script(manager: &str, args: &[String]) -> Option<Found> {
    let mut at = manager_command(manager, args);
    let sub = args.get(at)?.as_str();
    let is_run = matches!(sub, "run" | "run-script");
    if is_run {
        at = past_options(manager, args, at + 1);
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
    let at = script_at(interpreter, args)?;
    let (file, rest) = (&args[at], &args[at + 1..]);
    match (tool_name(file).as_str(), rest.first().map(String::as_str)) {
        ("manage" | "setup", Some("test")) => return test(Runner::Unittest),
        ("manage" | "setup", Some("check")) => return check(Runner::Script),
        ("artisan", Some("test")) => return test(Runner::Phpunit),
        ("manage" | "setup" | "artisan", _) => return None,
        _ => {}
    }
    file_run(file)
}

/// Where the script is among the arguments of an interpreter or a shell.
/// `None`: it is given code (`node -e '…'`, `python -c '…'`), or only looks at
/// the script (`bash -n file`).
pub(super) fn script_at(interpreter: &str, args: &[String]) -> Option<usize> {
    let at = skip_options(args, 0, options_with_value(interpreter));
    let options = args.get(..at)?;
    let is_code =
        |arg: &String| matches!(arg.as_str(), "-e" | "-c" | "-p" | "-n" | "--check" | "-");
    // `python3 -Bc 'import app; …'`, `python3 - <<EOF`
    let is_script = |file: &String| file != "-" && !file.contains(['\n', ';', '(']);
    (!options.iter().any(is_code) && args.get(at).is_some_and(is_script)).then_some(at)
}

/// The options of an interpreter or a shell that take the word after them.
pub(super) fn options_with_value(interpreter: &str) -> &'static [&'static str] {
    match interpreter {
        name if is_python(name) => &["-W", "-X"],
        "node" | "tsx" | "ts-node" => &[
            "-C",
            "--conditions",
            "--experimental-loader",
            "--import",
            "--loader",
            "-P",
            "--project",
            "-r",
            "--require",
            "--tsconfig",
        ],
        "ruby" => &["-C", "-E", "-I", "-r"],
        "perl" => &["-I"],
        "php" => &["-d"],
        "lua" => &["-l"],
        "pwsh" => &["-ExecutionPolicy"],
        _ => &["-o", "+o", "-O", "+O", "--init-file", "--rcfile"],
    }
}

/// `login.test.ts`, `login_test.rb`, `test_login.py`.
pub(super) fn is_test_file(path: &str) -> bool {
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
pub(super) fn name_parts(name: &str) -> Vec<String> {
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
pub(super) fn name_kind(name: &str) -> Option<CheckKind> {
    let parts = name_parts(name);
    let has = |words: &[&str]| parts.iter().any(|part| words.contains(&part.as_str()));
    if has(&[
        "watch",
        "list",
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
        "runtest",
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
