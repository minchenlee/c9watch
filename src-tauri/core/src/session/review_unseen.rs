//! Tests and checks that can have run although the card knows of no run.
//!
//! No list of test tools is ever complete, and a script of the project does
//! not say what it runs. So before the card says that no tests ran, or not
//! again, it asks here what else there was ([`Can`]): a program that is not
//! known and whose words speak of tests (`please test`, `docker compose run
//! app test`), a script, target or program of the project that is named after
//! a check (`npm run verify`, `scripts/gui-checks.sh`), a command whose output
//! shows the result of tests (`make`, a hook of `git commit`), or a tool of a
//! server (for Xcode, for a browser).

use super::review::{CheckKind, RunResult};
use super::review_launchers::{launch, launched};
use super::review_programs::is_known_program;
use super::review_rules::pattern;
use super::review_rules::GIT_OPTIONS;
use super::review_runners::{
    check_kind, commands_in, is_interpreter, known_tool, manager_command, name_parts, past_options,
    run_at, script_at, tool_name,
};
use super::shell::{is_assignment, skip_options, Segment, SHELL_PROGRAMS};
use super::test_output::{ends_with_failure, may_be_result, said_at_end, By, Said};
use regex::Regex;
use std::sync::LazyLock;

/// What something that is no known test run can have done, from the least to
/// the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Can {
    /// Built the project, to start it or a part of it: `cargo run`, `make`,
    /// `./scripts/dev.sh`.
    Build,
    /// Checked it: a tool that says so by its name.
    Check,
    /// Run tests.
    Test,
}

/// Programs that run others in a container, and build one.
const CONTAINERS: &[&str] = &[
    "docker",
    "podman",
    "nerdctl",
    "docker-compose",
    "podman-compose",
];

/// Tools that run what the project gives a name: `make smoke`.
const BY_TARGET: &[&str] = &[
    "bazel",
    "cabal",
    "concurrently",
    "devbox",
    "dune",
    "earthly",
    "fastlane",
    "gmake",
    "gradle",
    "gradlew",
    "grunt",
    "gulp",
    "hardhat",
    "inv",
    "invoke",
    "just",
    "lein",
    "lerna",
    "mage",
    "make",
    "meson",
    "mise",
    "molecule",
    "moon",
    "mvn",
    "mvnw",
    "ninja",
    "npm-run-all",
    "npm-run-all2",
    "nx",
    "pants",
    "rails",
    "rake",
    "run-p",
    "run-s",
    "rush",
    "sail",
    "sbt",
    "stack",
    "task",
    "tuist",
    "turbo",
];

/// Tools that build the project before they start it.
const BUILDERS: &[&str] = &[
    "astro",
    "cargo",
    "cross",
    "dart",
    "dotnet",
    "flutter",
    "go",
    "mix",
    "next",
    "ng",
    "nuxi",
    "nuxt",
    "react-scripts",
    "swift",
    "tauri",
    "vite",
    "zig",
];

/// Package managers, which run its scripts.
const MANAGERS: &[&str] = &[
    "bun", "composer", "deno", "hatch", "npm", "pdm", "pipenv", "pixi", "pnpm", "poe", "rye",
    "yarn",
];

/// Other agents, with what makes them work.
const AGENTS: &[&str] = &["claude", "codex", "cursor-agent", "gemini", "opencode"];
const AT_WORK: &[&str] = &["-p", "--print", "--prompt", "e", "exec", "run"];

/// What a part of a command can have done, by its words. `None`: nothing of
/// that, or the card knows it as a run.
pub(super) fn can(segment: &Segment) -> Option<Can> {
    let known = run_at(segment).map(|run| run.kind);
    if known == Some(CheckKind::Test) {
        return None;
    }
    let is_container = |word: &String| CONTAINERS.contains(&tool_name(word).as_str());
    if let Some(at) = segment.words.iter().position(is_container) {
        return in_container(&segment.words[at + 1..]);
    }
    let words = launch(&segment.words)?.program;
    let (program, args) = words.split_first()?;
    let has = |words: &[&str]| args.iter().any(|arg| words.contains(&arg.as_str()));
    if has(&["--help", "--version", "--list", "--dry-run", "-h"]) {
        return None;
    }
    let name = tool_name(program);
    // Runs the workflows of GitHub here, all when it is given no job.
    let is_act = match name.as_str() {
        "act" => known.is_some() && !has(&["-j", "--job"]),
        "gh" => args.first().is_some_and(|command| command == "act"),
        _ => false,
    };
    if is_act || (AGENTS.contains(&name.as_str()) && has(AT_WORK)) {
        return Some(Can::Test);
    }
    if is_interpreter(&name) && script_at(&name, args).is_none() {
        let code = args.iter().map(String::as_str);
        let mut code = code.chain(segment.input.as_deref());
        return code.any(loads_tests).then_some(Can::Test);
    }
    let started = Started::by(program, &name, args)?;
    // `APP_CHECK=1 ./app`
    let set = segment.words.iter().take_while(|word| is_assignment(word));
    let set = set.filter_map(|word| word.split('=').next());
    let is_set = |name: &str| name != "CI" && speaks_of_tests(name);
    let is_test = started.names.iter().any(|name| is_about_tests(name))
        || (known.is_none() && set.into_iter().any(is_set));
    match known {
        // `npm run verify` can run the tests too.
        _ if is_test => Some(Can::Test),
        None if started.is_of_project => Some(Can::Build),
        _ => None,
    }
}

/// What the image starts gets the rest: `docker compose run app test`.
fn in_container(args: &[String]) -> Option<Can> {
    // Names, folders and the like: `docker run -d --name test-db postgres`.
    const VALUES: &[&str] = &[
        "--name",
        "-n",
        "--network",
        "--net",
        "-v",
        "--volume",
        "--mount",
        "-e",
        "--env",
        "--env-file",
        "-p",
        "--publish",
        "-f",
        "--file",
        "-t",
        "--tag",
        "-w",
        "--workdir",
        "-u",
        "--user",
        "-l",
        "--label",
        "--hostname",
        "--project-name",
        "--cache-from",
    ];
    let starts = |arg: &String| matches!(arg.as_str(), "run" | "exec" | "build" | "up" | "bake");
    if !args.iter().any(starts) {
        return None;
    }
    let is_value = |at: usize| at > 0 && VALUES.contains(&args[at - 1].as_str());
    let mut words = args.iter().enumerate().filter(|(at, _)| !is_value(*at));
    let is_test = words.any(|(_, word)| !word.starts_with('-') && is_about_tests(word));
    Some(if is_test { Can::Test } else { Can::Build })
}

/// What a command starts that is not known here.
struct Started<'a> {
    /// The names that it has, and the words that it gets.
    names: Vec<&'a str>,
    /// It is a script, target or program of the project.
    is_of_project: bool,
}

impl<'a> Started<'a> {
    /// `None`: nothing, or something that is known to be no check.
    fn by(program: &'a str, name: &str, args: &'a [String]) -> Option<Self> {
        let is_word = |arg: &&String| !arg.starts_with(['-', '+']) && !is_assignment(arg);
        let words = |args: &'a [String]| args.iter().filter(is_word).map(String::as_str);
        let of_project = |names: Vec<&'a str>| Self {
            names,
            is_of_project: true,
        };
        if MANAGERS.contains(&name) {
            let at = manager_command(name, args);
            let command = args.get(at)?.as_str();
            if matches!(command, "run" | "run-script" | "task") {
                let script = args.get(past_options(name, args, at + 1))?;
                return Some(of_project(vec![script]));
            }
            // Their other words are commands of their own: `npm ci`.
            let is_script = matches!(command, "start" | "dev" | "build")
                || (name != "npm" && command != "ci" && speaks_of_tests(command));
            return is_script.then(|| of_project(vec![command]));
        }
        if BY_TARGET.contains(&name) {
            return Some(of_project(words(args).collect()));
        }
        if BUILDERS.contains(&name) {
            let mut words = words(args);
            return match words.next()? {
                "run" | "r" | "make" | "xtask" => Some(of_project(words.collect())),
                "archive" | "bench" | "bundle" | "dev" | "install" | "pack" | "package"
                | "preview" | "publish" | "serve" | "start" => Some(of_project(Vec::new())),
                _ => None,
            };
        }
        if known_tool(name, args).is_some() || is_known_program(name) {
            return None;
        }
        if is_interpreter(name) || SHELL_PROGRAMS.contains(&name) {
            // Code is judged by what it prints.
            let at = script_at(name, args)?;
            let mut names = vec![args[at].as_str()];
            names.extend(words(&args[at + 1..]));
            return Some(of_project(names));
        }
        // `./gen.sh`, and not `/usr/local/bin/gen`.
        let of_machine = [
            "/usr/",
            "/opt/",
            "/bin/",
            "/sbin/",
            "/Applications/",
            "/System/",
        ];
        let is_of_project =
            program.contains('/') && !of_machine.iter().any(|folder| program.starts_with(folder));
        let mut names = vec![program];
        names.extend(words(args));
        Some(Self {
            names,
            is_of_project,
        })
    }
}

/// Whether code that is given to an interpreter loads tests, or a tool for
/// them: `await import('./test/a.test.mjs')`. That it names a test is not
/// enough: it can edit it.
fn loads_tests(code: &str) -> bool {
    static LOADS: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r#"(?xm)
            (?: \b(?: import | require | run_path | import_module ) \s* \( \s* | \b(?:import|from) \s+ )
                ["'] [^"'\n]* (?: \.(?:test|spec)\.[cm]?[jt]sx? | \btest_\w+\.py | _test\.py ) ["']
            | \b(?: from \s+ | import \s+ | require \s* \( \s* ) ["'] (?:node:test|vitest/node) ["']
            | ^ \s* (?: from | import ) \s+ (?:\w+\.)* (?: test_\w+ | tests ) \b
            | ^ \s* import \s+ (?:[\w.]+ \s* , \s*)* (?: unittest | pytest | doctest ) \s* (?: $ | [,;] )
            | \b run_module \( \s* ["'] (?: unittest | pytest | doctest ) ["']"#,
        )
    });
    LOADS.is_match(code)
}

/// Whether a name or an argument says that something is about tests: `smoke`,
/// `scripts/gui-checks.sh`, `tests/login`, `npm test`.
fn is_about_tests(word: &str) -> bool {
    if word.contains(' ') {
        return check_kind(word) == Some(CheckKind::Test);
    }
    if word.contains("://") {
        return false;
    }
    const FOLDERS: &[&str] = &["__tests__", "e2e", "spec", "specs", "test", "tests"];
    let mut folders = word.trim_end_matches('/').rsplit('/');
    folders.next().is_some_and(speaks_of_tests) || folders.any(|folder| FOLDERS.contains(&folder))
}

/// Whether a name of the project says that what has it tests or checks
/// something. What such a script does is not known: `verify` can run the
/// tests, and `test-image` can run none.
fn speaks_of_tests(name: &str) -> bool {
    const WORDS: &[&str] = &[
        "acceptance",
        "ci",
        "e2e",
        "integration",
        "qa",
        "regression",
        "regressions",
        "smoke",
        "spec",
        "specs",
        "suite",
        "suites",
    ];
    // They only look like it.
    const OTHERS: &[&str] = &[
        "checkbox",
        "checkout",
        "checkpoint",
        "checkpoints",
        "checksum",
        "checksums",
        "contest",
        "fastest",
        "greatest",
        "latest",
        "testnet",
    ];
    // Checks that run no code.
    const STATIC: &[&str] = &[
        "clippy",
        "eslint",
        "fmt",
        "format",
        "lint",
        "prettier",
        "tsc",
        "typecheck",
        "types",
    ];
    let parts = name_parts(name);
    let has = |words: &[&str]| parts.iter().any(|part| words.contains(&part.as_str()));
    let is_one = |part: &String| {
        let starts = ["check", "valid", "verif"].iter();
        let is_like =
            part.contains("test") || starts.into_iter().any(|word| part.starts_with(word));
        is_like && !OTHERS.contains(&part.as_str())
    };
    (has(WORDS) || parts.iter().any(is_one)) && !has(STATIC)
}

/// What a tool of a server can have done, by its name:
/// `mcp__XcodeBuildMCP__test_sim`.
pub(super) fn tool_can(tool: &str) -> Option<Can> {
    let parts = name_parts(tool.rsplit("__").next().unwrap_or(tool));
    let has = |words: &[&str]| parts.iter().any(|part| words.contains(&part.as_str()));
    // `mcp__github__get_check_runs`
    if has(&[
        "describe", "get", "list", "read", "search", "show", "status",
    ]) {
        return None;
    }
    let is_test = |part: &String| part.contains("test") && part != "latest";
    if name_parts(tool).iter().any(is_test) {
        return Some(Can::Test);
    }
    let checks = [
        "build",
        "check",
        "compile",
        "diagnostics",
        "lint",
        "typecheck",
        "validate",
        "verify",
    ];
    has(&checks).then_some(Can::Check)
}

/// Whether a part of a command can have printed the result of tests that it
/// ran. One that reads a log or asks a service shows what another run
/// printed.
pub(super) fn starts_others(segment: &Segment) -> bool {
    let Some((program, args)) = segment.words.split_first() else {
        return false;
    };
    let name = tool_name(program);
    if name == "git" {
        // Its hooks can run tests.
        let command = args.get(skip_options(args, 0, GIT_OPTIONS));
        let hooked = [
            "commit",
            "push",
            "merge",
            "rebase",
            "am",
            "cherry-pick",
            "revert",
        ];
        return command.is_some_and(|command| hooked.contains(&command.as_str()));
    }
    CONTAINERS.contains(&name.as_str()) || !is_known_program(&name)
}

/// Whether a part of a command, which is no known run, can print lines about
/// tests: it shows a file or what git has, or see [`starts_others`].
pub(super) fn can_speak_of_tests(segment: &Segment) -> bool {
    const READERS: &[&str] = &[
        "awk", "bat", "cat", "curl", "diff", "egrep", "gh", "grep", "head", "jq", "less", "more",
        "rg", "sed", "tac", "tail",
    ];
    let Some((program, args)) = segment.words.split_first() else {
        return false;
    };
    let name = tool_name(program);
    if name == "git" {
        let command = args.get(skip_options(args, 0, GIT_OPTIONS));
        let shows = ["blame", "diff", "grep", "log", "show"];
        return command.is_some_and(|command| shows.contains(&command.as_str()));
    }
    READERS.contains(&name.as_str()) || starts_others(segment)
}

/// Whether a part of a command starts a script or a program of the project by
/// its file (`node tools/report.mjs`, `./run.sh`), or a script of
/// `package.json`. It can have checks of its own, whatever it is called. A tool
/// that builds the project says in the same words that it could not.
pub(super) fn starts_a_script(segment: &Segment) -> bool {
    let program = launched(&segment.words).and_then(|words| words.split_first());
    let Some((program, args)) = program else {
        return false;
    };
    let name = tool_name(program);
    if is_interpreter(&name) || SHELL_PROGRAMS.contains(&name.as_str()) {
        return script_at(&name, args).is_some();
    }
    if MANAGERS.contains(&name.as_str()) {
        let command = args.get(manager_command(&name, args));
        return command.is_some_and(|command| matches!(command.as_str(), "run" | "run-script"));
    }
    let is_builder = [BY_TARGET, BUILDERS, CONTAINERS]
        .iter()
        .any(|tools| tools.contains(&name.as_str()));
    program.contains('/') && !is_builder && !is_known_program(&name)
}

/// The result of tests that the output of `command`, which is no known run,
/// shows all the same.
pub(crate) fn shows_tests(command: &str, output: &str) -> Option<RunResult> {
    if !may_be_result(output) {
        return None;
    }
    if !can_show_others(command) {
        return None;
    }
    match said_at_end(output)? {
        Said::Failed { by, .. } => (by == By::Tests).then_some(RunResult::Failed),
        Said::Passed(line) => line.map(|_| RunResult::Passed),
        Said::Unclear(_) | Said::PartFailed(_) => Some(RunResult::Unknown),
        _ => None,
    }
}

/// Whether the output of `command`, which is no known run, ends with words of
/// a failure.
pub(crate) fn says_failed(command: &str, output: &str) -> bool {
    ends_with_failure(output) && can_show_others(command)
}

/// Whether the output of `command` can show what something else did, and no
/// known run.
fn can_show_others(command: &str) -> bool {
    let segments = commands_in(command);
    let is_known = segments.iter().any(|segment| run_at(segment).is_some());
    !is_known && segments.iter().any(starts_others)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The most that a part of `command` can have done.
    fn most(command: &str) -> Option<Can> {
        commands_in(command).iter().filter_map(can).max()
    }

    #[test]
    fn a_command_can_run_tests_with_a_tool_that_is_not_known() {
        for command in [
            "apptester run",
            "act",
            "gh act",
            "gh act -j build",
            "please test",
            "./waf test",
            "dagger call test",
            "parallel ::: 'npm test'",
            "docker build --target test .",
            "docker compose run --rm app test",
            "docker compose run --rm test",
            "docker compose up --exit-code-from tests",
            "podman run --rm app:test",
            "python run.py tests",
            "node scripts/run.mjs test",
            "cd api && mytool verify-specs",
            // Its own programs and scripts.
            ".build/debug/AppChecks > /tmp/checks.txt 2>&1",
            "ONLY=login scripts/gui-checks.sh offline | tail -4",
            "python3 -I tools/verify_all.py",
            "bash -x scripts/smoke.sh",
            "APP_CHECK=1 ./build/app",
            "npm run test:update",
            "npm run qa",
            "yarn regression",
            "make -C web smoke",
            "just integration",
            "cargo run --bin selftest",
            "swift run AppChecks",
            // These are known as checks, and can be more.
            "npm run verify",
            "pnpm --filter web run ci",
            "make check",
            "./scripts/validate.sh",
            // Code that loads them.
            "node -e \"await import('./test/a.test.mjs')\"",
            "node --import ./hook.mjs -e 'import \"./a.spec.ts\"'",
            "node -e \"require('./test/a.test.js')\"",
            "node --input-type=module -e \"import { run } from 'node:test'; run({ files })\"",
            "python3 - <<'EOF'\nimport runpy\nrunpy.run_path('tests/test_a.py')\nEOF",
            "python3 -c 'from tests.test_a import LoginTests\nLoginTests(\"test_x\").debug()'",
            "python3 -c 'import sys, unittest\nunittest.defaultTestLoader.discover(\".\")'",
            "python3 -c 'import test_a; test_a.test_login()'",
            // What another agent does is not in the record.
            "claude -p 'Fix the login'",
        ] {
            assert_eq!(most(command), Some(Can::Test), "{command}");
        }
        for command in [
            // Seen as what they are.
            "npm test",
            "pytest -q",
            "npx tsc --noEmit",
            "npm run lint",
            "npm run check:types",
            "cargo clippy --all-targets",
            // No tests.
            "apptester --help",
            "act -l",
            "act -j lint",
            "docker ps --filter name=test",
            "docker compose logs test",
            "gh pr view 12",
            "gh workflow run test.yml",
            "git commit -m 'Add a test'",
            "git checkout test",
            "grep -rn test src",
            "cat test/a.test.ts",
            "ls test",
            "test -f package.json",
            "python -c \"print('test')\"",
            "python - <<'EOF'\nprint('test')\nEOF",
            // Code that edits them.
            "python - <<'EOF'\np = 'tests/test_a.py'\ns = open(p).read()\nopen(p, 'w').write(s.replace('import pytest', 'import os, pytest'))\nEOF",
            "node -e \"fs.writeFileSync('test/a.test.mjs', text)\"",
            "python3 -c 'from unittest.mock import patch; from app import main'",
            "python3 -c 'from latest import x; import contest'",
            "mkdir -p test/fixtures",
            "npm install vitest@latest",
            "npm ci",
            "yarn add vitest",
            "npx playwright install",
            "psql test",
            "claude mcp list",
            "some-tool deploy",
        ] {
            assert_eq!(most(command), None, "{command}");
        }
    }

    #[test]
    fn a_command_can_have_built_the_project() {
        for command in [
            "make",
            "make install",
            "npm start",
            "npm run deploy",
            "cargo run",
            "swift run App",
            "go run ./cmd/app",
            "./scripts/dev.sh",
            "bash scripts/package.sh",
            "python3 tools/release.py",
            "docker compose up -d",
            "docker run -d --name test-db postgres",
        ] {
            assert_eq!(most(command), Some(Can::Build), "{command}");
        }
    }

    #[test]
    fn a_tool_can_check_by_its_name() {
        for (tool, expected) in [
            ("mcp__XcodeBuildMCP__test_sim", Some(Can::Test)),
            ("mcp__vitest__run", Some(Can::Test)),
            ("mcp__XcodeBuildMCP__build_sim", Some(Can::Check)),
            ("mcp__ide__getDiagnostics", None),
            ("mcp__XcodeBuildMCP__list_sims", None),
            ("mcp__github__get_check_runs", None),
            ("mcp__playwright__browser_click", None),
            ("update_plan", None),
        ] {
            assert_eq!(tool_can(tool), expected, "{tool}");
        }
    }

    #[test]
    fn the_output_of_a_command_can_show_tests() {
        let pytest = "building\n============ 5 passed in 0.10s ============\n";
        let vitest = " Test Files  1 failed (1)\n      Tests  1 failed | 4 passed (5)\n";
        for command in [
            "make",
            "make all",
            "./x.sh",
            "npm run all",
            "git commit -m 'Fix it'",
            "git -C web push origin HEAD",
            "python tools/release.py | tail -5",
            "python - <<'EOF'\nimport subprocess\nsubprocess.run(['pytest'])\nEOF",
            "docker compose up",
        ] {
            assert_eq!(
                shows_tests(command, pytest),
                Some(RunResult::Passed),
                "{command}"
            );
            assert_eq!(
                shows_tests(command, vitest),
                Some(RunResult::Failed),
                "{command}"
            );
            assert_eq!(shows_tests(command, "done\n"), None, "{command}");
            assert_eq!(shows_tests(command, "Found 0 errors.\n"), None, "{command}");
        }
        for command in [
            "npm test",
            "cat out.log",
            "tail -5 out.log",
            "grep -h passed logs/*.log",
            "gh run view 12 --log",
            "git log -3",
            "git show HEAD:docs/results.md",
        ] {
            assert_eq!(shows_tests(command, pytest), None, "{command}");
        }
    }
}
