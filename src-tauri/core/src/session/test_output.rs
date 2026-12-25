//! What a test runner or a checker printed about its own result.
//!
//! An agent often runs `npm test 2>&1 | tail -20`: the exit status is
//! `tail`'s, and the only record of whether the tests passed is the summary
//! the runner printed. This module knows those summaries: which line says
//! that a run failed, and which lines must be there to say that it passed.
//!
//! The two are not treated alike. One line that says "failed" is enough. A
//! pass needs a summary of the whole run, and must rule out that a line
//! about a failure was cut away: `tail` hides what came before, `head` what
//! came after, `grep` everything that does not match. When that cannot be
//! ruled out, the result stays unknown.
//!
//! The lines come from real runs of the tools, passing, failing and broken
//! (`tests/fixtures/test-output/`); those of Swift, Xcode and Cypress, from
//! their source.

use super::review::CheckKind;
use super::review_rules::pattern;
use regex::{Regex, RegexSet};
use std::collections::HashMap;
use std::sync::LazyLock;

/// The program that prints the summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Runner {
    // Tests
    CargoTest,
    Nextest,
    Vitest,
    Jest,
    Mocha,
    /// `node --test`, tape, node-tap.
    Tap,
    Ava,
    Playwright,
    Cypress,
    Bun,
    Deno,
    Pytest,
    Unittest,
    Go,
    Swift,
    /// `xcodebuild test`
    Xcode,
    Rspec,
    Minitest,
    Phpunit,
    /// `5 tests, 0 failures`: ExUnit, Jasmine.
    Counted,
    Bats,
    Prove,
    /// `dotnet test`
    Dotnet,
    Ctest,
    Dart,
    Zig,
    /// tox and nox.
    Tox,
    /// A minimum of code that the tests must run, which any of them can
    /// check.
    Coverage,
    // Builds that also run tests
    Gradle,
    Maven,
    Turbo,
    Nx,
    // Checks
    CargoBuild,
    Tsc,
    Eslint,
    SvelteCheck,
    Ruff,
    Mypy,
    Pyright,
    Flake8,
    Biome,
    Golangci,
    GoBuild,
    DotnetBuild,
    XcodeBuild,
    /// `vite build`, `swift build`: a build that says it in its own words.
    Build,
    /// A script that starts one of the others, or something else: `npm
    /// test`, `make check`, `./run-tests.sh`.
    Script,
    /// [`Self::Script`] through Yarn 1, which ends a run that worked with
    /// `Done in 1.23s.`.
    Yarn,
}

impl Runner {
    pub(crate) fn is_script(self) -> bool {
        matches!(self, Self::Script | Self::Yarn)
    }

    /// Can be told to end with 0 when tests failed, where the command does
    /// not show it: in a script, a Makefile or a `pom.xml`.
    pub(crate) fn can_ignore_tests(self) -> bool {
        self.is_script() || matches!(self, Self::Maven | Self::Gradle)
    }

    /// Runs the tests itself: it is no script that can start any tool, and no
    /// check.
    pub(crate) fn has_own_tests(self) -> bool {
        !self.is_script()
            && !self.is_check()
            && !matches!(self, Self::Coverage | Self::Turbo | Self::Nx)
    }

    /// Prints nothing when all is well.
    fn is_silent(self) -> bool {
        matches!(
            self,
            Self::Tsc | Self::Eslint | Self::Flake8 | Self::GoBuild
        )
    }

    /// Runs no tests: its summary says nothing about them.
    fn is_check(self) -> bool {
        matches!(
            self,
            Self::CargoBuild
                | Self::Tsc
                | Self::Eslint
                | Self::SvelteCheck
                | Self::Ruff
                | Self::Mypy
                | Self::Pyright
                | Self::Flake8
                | Self::Biome
                | Self::Golangci
                | Self::GoBuild
                | Self::DotnetBuild
                | Self::XcodeBuild
                | Self::Build
        )
    }

    /// Runs on Node.js.
    fn is_node(self) -> bool {
        matches!(
            self,
            Self::Vitest
                | Self::Jest
                | Self::Mocha
                | Self::Tap
                | Self::Ava
                | Self::Playwright
                | Self::Cypress
                | Self::Counted
                | Self::Tsc
                | Self::Eslint
                | Self::SvelteCheck
                | Self::Build
        )
    }
}

/// What a line means for its runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// The whole run passed; nothing about a failure can come after it.
    Pass,
    /// A part of the run passed (one test binary, one package), or all of
    /// it, with the failures on lines of their own.
    PartPass,
    /// The run failed.
    Fail,
    /// One of its tests failed: that tells when the summary is not there.
    OneFail,
    /// What starts a script says that it failed. When a run passed after
    /// that, something went on, and the result is not clear.
    WeakFail,
    /// A program crashed: the script itself when nothing passed after it.
    Crash,
    /// It ended without running a test.
    Empty,
    /// Another part begins.
    Start,
    /// The first of the two lines a pass needs.
    First,
    /// The second.
    Second,
    /// A line that belongs to the summary.
    Part,
    /// The run was stopped: its summary covers only a part.
    Stopped,
}

struct Rule {
    runner: Runner,
    mark: Mark,
    /// The one group, if any, is the number of tests that ran.
    pattern: &'static str,
}

const fn rule(runner: Runner, mark: Mark, pattern: &'static str) -> Rule {
    Rule {
        runner,
        mark,
        pattern,
    }
}

use Mark::{
    Crash, Empty, Fail, First, OneFail, Part, PartPass, Pass, Second, Start, Stopped, WeakFail,
};
use Runner as R;

const RULES: &[Rule] = &[
    // cargo test: a summary per test binary; it stops at the first that
    // fails, and says so again on the last lines.
    rule(
        R::CargoTest,
        PartPass,
        r"^test result: ok\. ([0-9]+) passed; 0 failed;",
    ),
    rule(R::CargoTest, Fail, r"^test result: FAILED\."),
    rule(R::CargoTest, OneFail, r"^test .+ \.\.\. FAILED$"),
    rule(
        R::CargoTest,
        Fail,
        r"^error: (?:test failed, to rerun pass|[0-9]+ targets? failed:|could not compile )",
    ),
    rule(
        R::CargoTest,
        Start,
        r"^(?:running [0-9]+ tests?$| +Running (?:unittests |[a-z]+/)| +Doc-tests )",
    ),
    rule(
        R::Nextest,
        Pass,
        r"^ +Summary \[ *[0-9.]+s\] +([0-9]+) tests? run: [0-9]+ passed(?: \([^)]*\))?, [0-9]+ skipped$",
    ),
    rule(
        R::Nextest,
        Fail,
        r"^ +Summary \[ *[0-9.]+s\] .*(?:failed|timed out)",
    ),
    rule(
        R::Nextest,
        Fail,
        r"^error: (?:test run failed|could not compile )",
    ),
    // Vitest: a file that cannot be loaded fails without a failing test, so
    // both lines count; errors outside a test come after them.
    rule(
        R::Vitest,
        First,
        r"^\s*Test Files  [0-9]+ passed(?: \| [0-9]+ (?:skipped|todo))* \([0-9]+\)$",
    ),
    rule(R::Vitest, Fail, r"^\s*Test Files  (?:.* )?[0-9]+ failed"),
    rule(
        R::Vitest,
        Second,
        r"^\s*Tests  ([0-9]+) passed(?: \| [0-9]+ (?:expected fail|skipped|todo))* \([0-9]+\)$",
    ),
    rule(R::Vitest, Fail, r"^\s*Tests  (?:.* )?[0-9]+ failed"),
    rule(R::Vitest, Fail, r"^\s*(?:Type )?Errors  [0-9]+ errors?$"),
    rule(
        R::Vitest,
        Empty,
        r"^\s*Tests  [0-9]+ (?:skipped|todo)(?: \| [0-9]+ (?:skipped|todo))* \([0-9]+\)$",
    ),
    rule(
        R::Vitest,
        Empty,
        r"^No test files found, exiting with code [01]",
    ),
    rule(
        R::Vitest,
        OneFail,
        r"^⎯+ Failed (?:Tests|Suites) [0-9]+ ⎯+$|^ FAIL  (?:.+ )?\S+\.[cm]?[jt]sx?(?: > | \[ )",
    ),
    // Jest: the same two lines.
    rule(
        R::Jest,
        First,
        r"^Test Suites: (?:[0-9]+ skipped, )?[0-9]+ passed, [0-9]+ (?:of [0-9]+ )?total$",
    ),
    rule(R::Jest, Fail, r"^Test Suites: .*[0-9]+ failed"),
    rule(
        R::Jest,
        Second,
        r"^Tests: +(?:[0-9]+ (?:skipped|todo|pending), )*([0-9]+) passed, [0-9]+ total$",
    ),
    rule(R::Jest, Fail, r"^Tests: +[0-9]+ failed"),
    rule(
        R::Jest,
        Empty,
        r"^Tests: +(?:[0-9]+ (?:skipped|todo|pending), )*[0-9]+ total$",
    ),
    rule(R::Jest, Empty, r"^No tests found, exiting with code [01]"),
    rule(
        R::Jest,
        OneFail,
        r"^FAIL (?:\S+ )?\S+\.[cm]?[jt]sx?(?: \([0-9.]+ m?s\))?$",
    ),
    rule(R::Mocha, PartPass, r"^ +([0-9]+) passing(?: \(.*\))?$"),
    rule(R::Mocha, Fail, r"^ +[0-9]+ failing$"),
    // node --test: a cancelled test is not in `fail`.
    rule(R::Tap, Part, r"^(?:#|ℹ) pass +([0-9]+)$"),
    rule(R::Tap, First, r"^(?:#|ℹ) fail +0$"),
    rule(R::Tap, Second, r"^(?:#|ℹ) cancelled +0$"),
    rule(R::Tap, Fail, r"^(?:#|ℹ) (?:fail|cancelled) +[1-9][0-9]*$"),
    rule(R::Tap, Fail, NOT_OK),
    // One that is still to do says so after the time.
    rule(
        R::Tap,
        OneFail,
        r"^ *✖ (?:failing tests:|.+ \([0-9.]+ms\))$",
    ),
    rule(R::Tap, Pass, r"^# ok$"),
    rule(
        R::Tap,
        Pass,
        r"^# \{ total: [0-9]+, pass: ([0-9]+)(?:, (?:todo|skip): [0-9]+)* \}$",
    ),
    rule(R::Tap, Fail, r"^# \{ total: [0-9]+,.* fail: [1-9]"),
    rule(R::Ava, PartPass, r"^ +([0-9]+) tests? passed$"),
    rule(
        R::Ava,
        Fail,
        r"^ +[0-9]+ (?:(?:tests?|hooks?) failed|uncaught exceptions?|unhandled rejections?|tests? (?:timed out|remained pending))",
    ),
    // Playwright: what failed is listed above the line that counts what
    // passed.
    rule(
        R::Playwright,
        PartPass,
        r"^ +([0-9]+) passed \([0-9.]+(?:ms|s|m|h)\)$",
    ),
    rule(
        R::Playwright,
        Fail,
        r"^ +[0-9]+ (?:failed|interrupted|did not run)$",
    ),
    rule(
        R::Playwright,
        Fail,
        r"^ +[0-9]+ errors? (?:was|were) not a part of any test",
    ),
    rule(R::Playwright, Empty, r"^Error: No tests found"),
    rule(R::Playwright, Part, r"^ +[0-9]+ (?:skipped|flaky)$"),
    rule(R::Cypress, Pass, r"^ +[✔√] +All specs passed!"),
    rule(R::Cypress, Fail, r"^ +[✖×✗] +[0-9]+ of [0-9]+ failed"),
    rule(R::Bun, Part, r"^ *([0-9]+) pass$"),
    rule(R::Bun, First, r"^ *0 fail$"),
    rule(R::Bun, Second, r"^Ran [0-9]+ tests? across [0-9]+ files?\."),
    // A linter can say `1 error` too, without the space.
    rule(R::Bun, Fail, r"^ *[1-9][0-9]* fail$|^ +[0-9]+ errors?$"),
    rule(R::Deno, Pass, r"^ok \| ([0-9]+) passed.*\| 0 failed"),
    rule(R::Deno, Fail, r"^FAILED \| [0-9]+ passed"),
    rule(
        R::Pytest,
        Pass,
        r"^(?:=+ )?(?:[0-9]+ [a-z]+, )*([0-9]+) passed(?:, [0-9]+ [a-z]+)* in [0-9.]+s(?: \([0-9:]+\))?(?: =+)?$",
    ),
    rule(
        R::Pytest,
        Fail,
        r"^(?:=+ )?(?:[0-9]+ [a-z]+, )*[0-9]+ (?:failed|errors?)(?:, [0-9]+ [a-z]+)* in [0-9.]+s(?: \([0-9:]+\))?(?: =+)?$",
    ),
    rule(R::Pytest, OneFail, r"^FAILED \S+\.py::\S+"),
    rule(
        R::Pytest,
        Empty,
        r"^(?:=+ )?(?:no tests ran|[0-9]+ (?:skipped|deselected|warnings?)(?:, [0-9]+ (?:skipped|deselected|warnings?))*) in [0-9.]+s",
    ),
    rule(
        R::Pytest,
        Stopped,
        r"^!+ .*(?:KeyboardInterrupt|Interrupted|Exit).* !+$",
    ),
    rule(R::Unittest, First, r"^Ran ([0-9]+) tests? in [0-9.]+s$"),
    rule(
        R::Unittest,
        Second,
        r"^OK(?: \((?:skipped|expected failures)=.*\))?$",
    ),
    rule(
        R::Unittest,
        Fail,
        r"^FAILED \((?:failures|errors|unexpected successes)=",
    ),
    rule(R::Unittest, Empty, r"^NO TESTS RAN"),
    // go test: a line per package, and a bare FAIL at the end.
    rule(
        R::Go,
        PartPass,
        r"^ok\s+\S+\s+(?:\(cached\)|[0-9.]+s)(?:\s+coverage: .*)?$",
    ),
    rule(
        R::Go,
        Empty,
        r"^ok\s+\S+\s+(?:\(cached\)|[0-9.]+s).*\[no tests to run\]$",
    ),
    rule(R::Go, Empty, r"^\?\s+\S+\s+\[no test files\]$"),
    rule(R::Go, Fail, r"^(?:FAIL|FAIL\t.*|--- FAIL: .*)$"),
    // swift test runs XCTest, then Swift Testing.
    rule(
        R::Swift,
        First,
        r"^\s*Executed ([0-9]+) tests?, with (?:[0-9]+ tests? skipped and )?0 failures",
    ),
    rule(
        R::Swift,
        Fail,
        r"^\s*Executed [0-9]+ tests?, with (?:[0-9]+ tests? skipped and )?[1-9][0-9]* failures?",
    ),
    rule(
        R::Swift,
        Second,
        r"^.{1,3} Test run with ([0-9]+) tests?(?: in [0-9]+ suites?)? passed after",
    ),
    rule(R::Swift, Fail, r"^.{1,3} Test run with .* failed after"),
    rule(R::Swift, Start, r"^.{1,3} Test run started\."),
    rule(
        R::Swift,
        OneFail,
        r"^\S{1,3} (?:Test|Suite) .+ (?:failed after [0-9.]+ seconds|recorded an issue at )|^Test Case '.+' failed \(",
    ),
    rule(
        R::Swift,
        Fail,
        r"^error: (?:Exited with|fatalError|terminated|build had)|\.swift:[0-9]+(?::[0-9]+)?: error: ",
    ),
    rule(R::Xcode, Pass, r"^\*\* TEST (?:EXECUTE )?SUCCEEDED \*\*"),
    rule(R::Xcode, OneFail, r"^Test Case '.+' failed \("),
    rule(
        R::Xcode,
        Fail,
        r"^(?:\*\* (?:TEST |BUILD |EXECUTE )+FAILED \*\*|Testing failed:)",
    ),
    rule(
        R::Rspec,
        Pass,
        r"^([0-9]+) examples?, 0 failures(?:, [0-9]+ pending)?$",
    ),
    rule(
        R::Rspec,
        Fail,
        r"^[0-9]+ examples?, (?:[1-9][0-9]* failures?|.*errors? occurred outside of examples)",
    ),
    rule(R::Rspec, Fail, r"^rspec \S+(?::[0-9]+|\[[0-9:]+\]) # "),
    rule(
        R::Minitest,
        Pass,
        r"^([0-9]+) (?:runs|tests), [0-9]+ assertions, 0 failures, 0 errors",
    ),
    rule(
        R::Minitest,
        Fail,
        r"^[0-9]+ (?:runs|tests), [0-9]+ assertions, (?:[1-9][0-9]* failures|0 failures, [1-9][0-9]* errors)",
    ),
    rule(
        R::Phpunit,
        Pass,
        r"^OK \(([0-9]+) tests?, [0-9]+ assertions?\)$",
    ),
    rule(R::Phpunit, Pass, r"^OK, but "),
    rule(
        R::Phpunit,
        Fail,
        r"^(?:(?:FAILURES|ERRORS)!$|Tests: [0-9]+, Assertions: [0-9]+,.*(?:Failures|Errors): [1-9])",
    ),
    rule(R::Phpunit, Empty, r"^No tests executed!$"),
    rule(
        R::Phpunit,
        Pass,
        r"^ +Tests: +(?:[0-9]+ [a-z]+, )*([0-9]+) passed \([0-9]+ assertions?\)$",
    ),
    rule(R::Phpunit, Fail, r"^ +Tests: +(?:.* )?[0-9]+ failed"),
    rule(
        R::Counted,
        Pass,
        r"^(?:[0-9]+ (?:doctests?|propert(?:y|ies)), )*([0-9]+) (?:test|spec)s?, 0 failures(?:, .*)?$",
    ),
    rule(
        R::Counted,
        Fail,
        r"^(?:[0-9]+ (?:doctests?|propert(?:y|ies)), )*[0-9]+ (?:test|spec)s?, [1-9][0-9]* failures?(?:, .*)?$",
    ),
    rule(
        R::Bats,
        Pass,
        r"^([0-9]+) tests?, 0 failures(?:, .*| in .*)?$",
    ),
    rule(
        R::Bats,
        Fail,
        r"^[0-9]+ tests?, [1-9][0-9]* failures?(?:, .*| in .*)?$",
    ),
    rule(R::Bats, Fail, NOT_OK),
    rule(R::Bats, First, r"^1\.\.([0-9]+)$"),
    rule(R::Bats, Part, r"^ok [0-9]+"),
    rule(R::Prove, Pass, r"^Result: PASS$"),
    rule(R::Prove, Fail, r"^Result: FAIL$"),
    rule(R::Prove, Empty, r"^Result: NOTESTS$"),
    rule(
        R::Dotnet,
        PartPass,
        r"^Passed! +- Failed: +0, Passed: +([0-9]+),",
    ),
    rule(R::Dotnet, Fail, r"^Failed! +- Failed: "),
    rule(
        R::Dotnet,
        Pass,
        r"^(?:Test summary: total: ([0-9]+), failed: 0,|Test Run Successful\.)",
    ),
    rule(
        R::Dotnet,
        Fail,
        r"^(?:Test summary: total: [0-9]+, failed: [1-9]|Test Run Failed\.|Build FAILED|Build failed)",
    ),
    rule(
        R::Ctest,
        Pass,
        r"^100% tests passed(?:, 0 tests failed)? out of ([0-9]+)",
    ),
    rule(
        R::Ctest,
        Fail,
        r"^(?:[0-9]+% tests passed, [1-9][0-9]* tests failed out of|Errors while running CTest)",
    ),
    rule(R::Ctest, Empty, r"^No tests were found!!!"),
    rule(
        R::Dart,
        Pass,
        r"^[0-9:]+ \+([0-9]+)(?: ~[0-9]+)?: All tests passed!",
    ),
    rule(
        R::Dart,
        Empty,
        r"^(?:No tests ran\.|[0-9:]+ .*: (?:No tests ran\.|All tests skipped\.))$",
    ),
    rule(
        R::Dart,
        Fail,
        r"^(?:[0-9:]+ .*: Some tests failed\.|Failing tests:$|Consider enabling the flag chain-stack-traces )",
    ),
    rule(R::Zig, Pass, r"^All ([0-9]+) tests passed\."),
    rule(
        R::Zig,
        Fail,
        r"^[0-9]+ passed; (?:[0-9]+ skipped; )?[1-9][0-9]* failed\.",
    ),
    rule(R::Zig, Fail, r"^\S+\.zig:[0-9]+:[0-9]+: error: "),
    // The tests passed, and too little of the code ran in them. pytest-cov
    // and Jest say so above their summary, the others after it.
    rule(
        R::Coverage,
        Fail,
        r"^(?:FAIL Required test coverage of [0-9.]+% not reached|(?:ERROR: )?Coverage failure: total of )",
    ),
    rule(
        R::Coverage,
        Fail,
        r"^Jest: .*coverage threshold for .* not met: ",
    ),
    rule(
        R::Coverage,
        Fail,
        r"^ERROR: Coverage for [a-z]+ \([0-9.]+%\) does not meet ",
    ),
    rule(
        R::Coverage,
        Fail,
        r"^(?:#|ℹ) Error: [0-9.]+% [a-z]+ coverage does not meet threshold of ",
    ),
    rule(
        R::Coverage,
        Fail,
        r"^(?:Line|Branch) coverage .*is below the expected minimum coverage",
    ),
    rule(R::Tox, Pass, r"^ +congratulations :\)"),
    rule(
        R::Tox,
        Fail,
        r"^(?: +evaluation failed :\(|nox > (?:Session .* failed|\* .*: failed))",
    ),
    // nox: a line per session, and all of them again when there are more.
    rule(R::Tox, PartPass, r"^nox > Session .* was successful"),
    rule(R::Tox, Start, r"^nox > Ran ([0-9]+) sessions:$"),
    rule(R::Tox, Part, r"^nox > \* .*: (?:success|skipped)$"),
    rule(R::Gradle, Pass, r"^BUILD SUCCESSFUL in "),
    // With `ignoreFailures` the build is successful all the same.
    rule(
        R::Gradle,
        Fail,
        r"^(?:BUILD FAILED in |FAILURE: Build failed|There were failing tests\.)",
    ),
    // A build passes without tests too. These say of a part of it whether it
    // has any.
    rule(
        R::Gradle,
        Part,
        r"^> Task :(?:\S+:)?(?:test|\w*Test)(?: UP-TO-DATE| FROM-CACHE)?$",
    ),
    rule(
        R::Gradle,
        Start,
        r"^> Task :(?:\S+:)?(?:test|\w*Test) NO-SOURCE$",
    ),
    rule(R::Maven, Part, r"^\[[A-Z]+\] Tests run: [1-9]"),
    rule(R::Maven, Start, r"^\[INFO\] No tests to run\.$"),
    rule(R::Maven, Pass, r"^(?:\[INFO\] )?BUILD SUCCESS$"),
    rule(
        R::Maven,
        Fail,
        r"^(?:(?:\[INFO\] )?BUILD FAILURE$|\[ERROR\] (?:Failed to execute goal |\[Help 1\] ))",
    ),
    rule(
        R::Maven,
        Fail,
        r"^\[[A-Z]+\] Tests run: [0-9]+, (?:Failures: [1-9]|Failures: 0, Errors: [1-9])",
    ),
    rule(
        R::Turbo,
        Part,
        r"^ *Tasks: +[0-9]+ successful, [0-9]+ total$",
    ),
    rule(
        R::Turbo,
        Fail,
        r"^(?: *Failed: +\S+#\S+| *ERROR +run failed: )",
    ),
    rule(R::Nx, Pass, r"^ *NX +Successfully ran targets? "),
    rule(
        R::Nx,
        Fail,
        r"^(?: *NX +(?:Running|Ran) targets? .* failed|Failed tasks:$)",
    ),
    // Checks
    rule(R::CargoBuild, Pass, r"^ +Finished .*target\(s\) in "),
    rule(R::CargoBuild, Fail, r"^error: could not compile "),
    rule(R::Tsc, Fail, r"(?:^|: |- )error TS[0-9]+: "),
    rule(R::Eslint, Pass, r"^[✖×] [0-9]+ problems? \(0 errors"),
    rule(
        R::Eslint,
        Fail,
        r"^(?:[✖×] [0-9]+ problems? \([1-9][0-9]* errors?|ESLint found too many warnings )",
    ),
    rule(R::SvelteCheck, Pass, r"^svelte-check found 0 errors"),
    rule(
        R::SvelteCheck,
        Fail,
        r"^svelte-check found [1-9][0-9]* errors?",
    ),
    rule(R::Ruff, Pass, r"^All checks passed!$"),
    rule(R::Ruff, Fail, r"^Found [1-9][0-9]* errors?\."),
    rule(R::Mypy, Pass, r"^Success: no issues found in "),
    rule(R::Mypy, Fail, r"^Found [1-9][0-9]* errors? in "),
    rule(R::Pyright, Pass, r"^0 errors, [0-9]+ warnings?"),
    rule(R::Pyright, Fail, r"^[1-9][0-9]* errors?, [0-9]+ warnings?"),
    rule(R::Flake8, Fail, r"^\S+\.py:[0-9]+:[0-9]+: [A-Z]+[0-9]+ "),
    rule(
        R::Biome,
        PartPass,
        r"^Checked [0-9]+ files? in .*\. (?:No fixes applied|Fixed [0-9]+ files?)\.$",
    ),
    rule(R::Biome, Fail, r"^Found [1-9][0-9]* errors?\."),
    rule(R::Golangci, Pass, r"^0 issues\.$"),
    rule(R::Golangci, Fail, r"^[1-9][0-9]* issues:$"),
    rule(
        R::GoBuild,
        Fail,
        r"^(?:vet: )?(?:\./|/)?\S+\.go:[0-9]+:[0-9]+: ",
    ),
    rule(
        R::DotnetBuild,
        Pass,
        r"^(?:Build succeeded| +0 Error\(s\)$)",
    ),
    rule(
        R::DotnetBuild,
        Fail,
        r"^(?:Build FAILED|Build failed| +[1-9][0-9]* Error\(s\)$)",
    ),
    rule(
        R::XcodeBuild,
        Pass,
        r"^\*\* (?:TEST |BUILD |ANALYZE |ARCHIVE |CLEAN )+SUCCEEDED \*\*",
    ),
    rule(
        R::XcodeBuild,
        Fail,
        r"^\*\* (?:TEST |BUILD |ANALYZE |ARCHIVE |CLEAN )+FAILED \*\*",
    ),
    rule(R::Build, Pass, r"(?:^|[^\S\n])✓ built in [0-9.]+m?s$"),
    rule(
        R::Build,
        Fail,
        r"^(?:error during build:|[✗x] Build failed in |✘ \[ERROR\] )",
    ),
    rule(R::Build, PartPass, r"^ *✓ Compiled successfully"),
    rule(R::Build, Fail, r"^ *Failed to compile\.?$"),
    rule(
        R::Build,
        Pass,
        r"^webpack [0-9.]+ compiled (?:successfully|with [0-9]+ warnings?) in ",
    ),
    rule(
        R::Build,
        Fail,
        r"^webpack [0-9.]+ compiled with [0-9]+ errors?",
    ),
    // Swift: all of it, or `--product App`.
    rule(
        R::Build,
        Pass,
        r"^Build (?:of (?:product|target) '[^']+' )?complete! \(",
    ),
    rule(R::Build, Fail, r"\.swift:[0-9]+:[0-9]+: error: "),
    // What starts a script says when it failed.
    rule(R::Script, WeakFail, r"^g?make(?:\[[0-9]+\])?: \*\*\* "),
    rule(
        R::Script,
        WeakFail,
        r"^npm (?:ERR!|error) +(?:Test failed|Missing script|Lifecycle script|Error: command failed|(?:code|path|workspace|location|command) \S|(?:in workspace|at location): )",
    ),
    rule(
        R::Script,
        WeakFail,
        r"^\s*(?:ELIFECYCLE|ERR_PNPM_[A-Z_]+)\s",
    ),
    rule(
        R::Script,
        WeakFail,
        r"^error Command failed with exit code [1-9]",
    ),
    rule(
        R::Script,
        WeakFail,
        r#"^error: script "[^"]+" exited with code [1-9]"#,
    ),
    rule(
        R::Script,
        WeakFail,
        r"^error: [Rr]ecipe .* failed (?:on|with) ",
    ),
    rule(
        R::Script,
        WeakFail,
        r"^\[(?:warn|error)\] Code style issues found",
    ),
    // `make -k`, `make -i` go on; the first says so at its end.
    rule(
        R::Script,
        WeakFail,
        r"^g?make(?:\[[0-9]+\])?: Target .* not remade because of errors",
    ),
    // The last line when an error ends the process.
    rule(R::Script, Crash, r"^Node\.js v[0-9]+\.[0-9]+\.[0-9]+$"),
    rule(R::Yarn, Pass, r"^(?:✨ +)?Done in [0-9.]+s\.$"),
];

/// A test that failed in the Test Anything Protocol, not one marked TODO.
const NOT_OK: &str = r"^not ok [0-9]+(?:[^#]|#[^ ]|# (?:[^tT]|[tT][^oO]))*$";

/// Every rule at once: most lines match none, and are read once.
static SET: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSet::new(RULES.iter().map(|rule| rule.pattern)).expect("the rules are valid patterns")
});

static EACH: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    RULES
        .iter()
        .map(|rule| Regex::new(rule.pattern).expect("a valid pattern"))
        .collect()
});

/// A line that means something to a runner.
struct Found {
    runner: Runner,
    mark: Mark,
    line: usize,
    /// The number in the line: tests that ran.
    ran: Option<u32>,
}

/// The lines of `output` as the rules read them: without colors, and of a
/// line that a program rewrote (a progress bar) only its last form.
pub(crate) fn clean_lines(output: &str) -> Vec<String> {
    static ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])")
            .expect("a valid pattern")
    });
    let plain = if output.contains('\x1b') {
        ESCAPES.replace_all(output, "")
    } else {
        output.into()
    };
    plain
        .split('\n')
        .map(|line| {
            let line = line.trim_end_matches('\r');
            let line = line.rsplit('\r').next().unwrap_or(line);
            line.trim_end().to_string()
        })
        .collect()
}

/// How much of what a run printed is in the lines, and what it went
/// through on the way.
#[derive(Debug, Clone, Default)]
pub(crate) struct View {
    /// Lines may be missing before the first (`tail`).
    pub start_cut: bool,
    /// Lines may be missing after the last (`head`, a record that is cut).
    pub end_cut: bool,
    /// `head -20`: the end is cut when there are as many lines.
    pub head: Option<usize>,
    /// `tail -20`: the same for the start.
    pub tail: Option<usize>,
    /// `grep`: only some lines are there.
    pub filters: Vec<LineFilter>,
    /// It went through a program that can have changed anything.
    pub opaque: bool,
    /// What it printed on standard error is not there.
    pub no_errors: bool,
    /// Only that is there.
    pub only_errors: bool,
    /// What cut the start read the output of other runs too, or of several
    /// rounds of a loop: the end of this run can be missing.
    pub joint: bool,
}

impl View {
    /// Whether `line` would be among the lines, had the run printed it.
    fn shows(&self, line: &str) -> bool {
        self.filters.iter().all(|filter| filter.lets(line))
    }
}

/// `grep PATTERN`.
#[derive(Debug, Clone)]
pub(crate) struct LineFilter {
    pub any_of: Vec<Regex>,
    /// `grep -v`.
    pub invert: bool,
}

impl LineFilter {
    pub(crate) fn lets(&self, line: &str) -> bool {
        self.any_of.iter().any(|re| re.is_match(line)) != self.invert
    }
}

/// A run whose output is in the lines.
#[derive(Debug, Clone)]
pub(crate) struct Run {
    pub kind: CheckKind,
    pub runner: Runner,
    pub view: View,
    /// How many times it ran; [`u32::MAX`] when that is not known.
    pub times: u32,
    /// It also measures how much of the code the tests run, which can make
    /// it fail.
    pub coverage: bool,
    /// After a part that failed it runs the next, and its last lines need
    /// not say so: see [`Found::goes_on`](super::review_runners::Found).
    pub goes_on: bool,
    /// Warnings make it fail too.
    pub strict: bool,
    /// The words of its command.
    pub words: Vec<String>,
    /// Where the command goes before it (`cd web && …`).
    pub folders: Vec<String>,
    /// Before its lines there can be some about other tests, and after them:
    /// `npm test; cat old.log`.
    pub others: (bool, bool),
}

/// What the output says about a run.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Said {
    /// With the line that says so. A checker that has nothing to say
    /// prints none.
    Passed(Option<String>),
    /// It looks passed, but the lines may leave out that it failed.
    Unclear(String),
    /// It looks passed, but before that a part of it failed, as the line
    /// says. That line can also be of something else that the command printed.
    PartFailed(String),
    Failed {
        line: String,
        by: By,
        /// It ran others after that, which passed.
        then_passed: bool,
    },
    /// It ended without running a test.
    NoneRan {
        line: String,
        /// Nothing else can have made it fail.
        at_end: bool,
    },
    /// The runner is not there, or the script or folder is not, or a sandbox
    /// kept it out.
    NotStarted(String),
}

/// What says that a run failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum By {
    /// A test runner, of its own tests.
    Tests,
    Check,
    /// The program that started the script: `npm error …`, `make: *** …`. Also
    /// a line that need not be of the tests: `npm test && cat old.log`.
    Wrapper,
}

/// One run's summary.
struct Report {
    runner: Runner,
    passed: bool,
    /// The line to show.
    line: usize,
    /// The last line that belongs to it.
    end: usize,
    ran: Option<u32>,
    /// For a pass: the view may hide that it failed.
    doubtful: bool,
    /// How many runs it can stand for (a line per test binary).
    count: u32,
    /// The line before it where a part of the script failed.
    after_failure: Option<usize>,
    /// For a pass: that of one of several parts.
    is_part: bool,
    /// It is no summary, but a line that names one failed test.
    is_one: bool,
}

impl Report {
    /// What says that `run` failed.
    fn failed_by(&self, run: &Run) -> By {
        match self.runner {
            R::Script | R::Yarn => By::Wrapper,
            runner if runner.is_check() || runner == R::Coverage => By::Check,
            _ if run.runner.is_script() && self.is_one => By::Wrapper,
            _ => By::Tests,
        }
    }

    /// Whether it is the summary of a tool that runs tests.
    fn is_of_tests(&self) -> bool {
        let is_other = self.runner.is_check() || self.runner.is_script();
        !is_other && self.runner != R::Coverage && !self.is_one
    }

    /// Whether it says that all the tests passed, and can be of `run`.
    fn is_whole_pass_of(&self, run: &Run) -> bool {
        self.passed && !self.is_part && self.is_of_tests() && run.can_print(self)
    }

    /// Whether it says that tests failed, and can be of something else than
    /// `run`, as that has a summary of its own.
    fn can_be_of_others(&self, run: &Run, reports: &[Self]) -> bool {
        let (before, after) = run.others;
        let is_beside =
            |pass: &Self| (after && pass.end < self.line) || (before && pass.line > self.end);
        let mut passes = reports.iter().filter(|other| other.is_whole_pass_of(run));
        !self.runner.is_script() && passes.any(is_beside)
    }
}

impl Run {
    /// Whether `report` can be this run's.
    fn can_print(&self, report: &Report) -> bool {
        if self.runner == report.runner {
            return true;
        }
        if report.runner == R::Coverage {
            return self.kind == CheckKind::Test;
        }
        // That `npm test` checked the types says nothing of its tests. That
        // it failed to is a failure.
        let is_crash = report.runner == R::Script && self.runner.is_node();
        is_crash
            || self.runner.is_script()
                && report.runner != R::Yarn
                && (self.kind == CheckKind::Check || !report.passed || !report.runner.is_check())
    }

    /// Whether the view may leave out that a part of the run failed.
    fn may_hide_a_part(&self) -> bool {
        // The last lines of the parts that one run can have, of tools that
        // do not count for each other.
        const FAILURES: &[&str] = &[
            "test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s",
            "      Tests  1 failed | 4 passed (5)",
            "Tests:       1 failed, 4 passed, 5 total",
            "# fail 1",
            "1 failed, 4 passed in 0.01s",
            "FAIL\tlab/a\t0.005s",
        ];
        let view = &self.view;
        let failures = match self.runner {
            R::CargoTest => &FAILURES[..1],
            _ => FAILURES,
        };
        // `npm error …`, `make: *** …` and Jest's summary are on standard
        // error, and more can come after a summary.
        (self.runner.is_script() && (view.no_errors || view.end_cut))
            || (self.goes_on
                && (view.start_cut
                    || view.end_cut
                    || failures.iter().any(|line| !view.shows(line))))
    }

    /// Whether the view may leave out that too little of the code ran in
    /// the tests.
    fn may_hide_coverage(&self, report: &Report) -> bool {
        let view = &self.view;
        self.coverage
            && (view.end_cut
                || (view.start_cut && report.line == 0)
                || !view.shows(
                    "FAIL Required test coverage of 90% not reached. Total coverage: 80.00%",
                )
                || !view
                    .shows("ERROR: Coverage for lines (80%) does not meet global threshold (90%)"))
    }
}

/// A quick look: whether `output` has a word for the result of tests.
pub(crate) fn may_be_result(output: &str) -> bool {
    static WORDS: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?i)\b(?:pass(?:ed|es|ing)?|fail(?:ed|ures?|ing)?|tests?|ok|examples|specs?)\b")
    });
    WORDS.is_match(output)
}

/// What the end of `output` says about tests, of whatever tool.
pub(crate) fn said_at_end(output: &str) -> Option<Said> {
    const LAST_BYTES: usize = 32 * 1024;
    let mut start = output.len().saturating_sub(LAST_BYTES);
    while !output.is_char_boundary(start) {
        start += 1;
    }
    let run = Run {
        kind: CheckKind::Test,
        runner: R::Script,
        view: View {
            start_cut: start > 0,
            ..View::default()
        },
        times: 1,
        coverage: false,
        goes_on: true,
        strict: false,
        words: Vec::new(),
        folders: Vec::new(),
        others: (false, false),
    };
    read(&clean_lines(&output[start..]), &[run]).pop()?
}

/// Reads what `lines` say about each of `runs`, which printed them, in that
/// order.
pub(crate) fn read(lines: &[String], runs: &[Run]) -> Vec<Option<Said>> {
    said(lines, runs, &reports(lines, runs))
}

/// What the summaries of a run say besides how it went.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Summaries {
    /// Of a script, the tools that printed them. None: that is not known.
    pub tools: Vec<Runner>,
    /// How many tests ran, by the one that is shown.
    pub ran: Option<u32>,
    /// How many tests there are, of Cargo in each program with tests. Empty:
    /// that is not known.
    pub counts: Vec<Count>,
}

/// How many tests there are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Count {
    /// With the skipped ones.
    pub all: u32,
    pub ran: u32,
}

impl Summaries {
    /// Whether a script, which can run anything, ran tests: their tool says so.
    pub(crate) fn have_tests(&self) -> bool {
        self.ran != Some(0) && self.tools.iter().any(|tool| tool.has_own_tests())
    }

    /// Whether fewer tests ran than `before`, or there are fewer. Not when
    /// that is not known.
    pub(crate) fn has_fewer(&self, before: &Self) -> bool {
        let is_less = |of: fn(&Count) -> u32| {
            let sorted = |counts: &[Count]| {
                let mut numbers: Vec<u32> = counts.iter().map(of).collect();
                numbers.sort_unstable_by(|a, b| b.cmp(a));
                numbers
            };
            let (now, then) = (sorted(&self.counts), sorted(&before.counts));
            now.len() < then.len() || now.iter().zip(&then).any(|(now, then)| now < then)
        };
        let is_known = !self.counts.is_empty() && !before.counts.is_empty();
        is_known && (is_less(|count| count.ran) || is_less(|count| count.all))
    }

    /// Whether all the tests of `before` ran, and `more`. Not when that is not
    /// known.
    pub(crate) fn has_all(&self, before: &Self, more: i64) -> bool {
        let has = |of: fn(&Count) -> u32| {
            let sum = |counts: &[Count]| counts.iter().map(|count| i64::from(of(count))).sum();
            let (now, then): (i64, i64) = (sum(&self.counts), sum(&before.counts));
            let mut each = self.counts.iter().zip(&before.counts);
            // After one that failed, Cargo runs no other.
            self.counts.len() >= before.counts.len()
                && each.all(|(now, then)| of(now) >= of(then))
                && now >= then + more
        };
        !before.counts.is_empty() && has(|count| count.ran) && has(|count| count.all)
    }

    /// What two looks at the output of one run say.
    pub(crate) fn joined(&self, other: &Self) -> Self {
        let tools = other.tools.iter().filter(|tool| !self.tools.contains(tool));
        let counts = match (self.counts.as_slice(), other.counts.as_slice()) {
            ([], counts) | (counts, []) => counts.to_vec(),
            (own, others) if own == others => own.to_vec(),
            _ => Vec::new(),
        };
        Self {
            tools: self.tools.iter().chain(tools).copied().collect(),
            ran: self.ran.or(other.ran),
            counts,
        }
    }
}

/// [`read`], with what else the summaries of each of `runs` say.
pub(crate) fn read_with_summaries(
    lines: &[String],
    runs: &[Run],
) -> Vec<(Option<Said>, Summaries)> {
    let reports = reports(lines, runs);
    let said = said(lines, runs, &reports).into_iter();
    // These print one for each test binary or package.
    let prints_more = |run: &Run| matches!(run.runner, R::CargoTest | R::Go | R::Dotnet);
    let is_one_each = are_one_each(runs, &reports) && !runs.iter().any(prints_more);
    let each = said.zip(runs).enumerate().map(|(at, (said, run))| {
        // `npm test && npm run e2e` with a summary of each.
        let (runs, reports) = match is_one_each {
            true => (&runs[at..=at], &reports[at..=at]),
            false => (runs, reports.as_slice()),
        };
        let is_of_tests = |report: &&Report| {
            let tool = report.runner;
            run.can_print(report) && !tool.is_check() && !tool.is_script() && tool != R::Coverage
        };
        let own = reports.iter().filter(is_of_tests);
        let shows = |report: &&Report| match &said {
            Some(Said::Passed(Some(line)) | Said::Failed { line, .. }) => {
                shown(&lines[report.line]) == *line
            }
            _ => false,
        };
        let ran = own.clone().find(shows);
        let ran = ran.and_then(|report| tests_by(lines, report));
        // A script can have run more, and what these printed is cut.
        let is_cut = run.runner.is_script() && run.view.start_cut;
        let own: Vec<&Report> = own.collect();
        let are_all = |tool: Runner| own.iter().all(|report| report.runner == tool);
        let of_all = match own.as_slice() {
            _ if is_cut => None,
            [report] => Some(report),
            // `4 passing`, `2 failing`
            [passed, failed] if are_all(R::Mocha) && passed.passed && !failed.passed => {
                Some(failed)
            }
            [first, ..] if are_all(R::CargoTest) && runs.len() == 1 => Some(first),
            _ => None,
        };
        let counts = of_all.map_or(Vec::new(), |report| counts_by(lines, report, run));
        let tools = tools(run, runs, reports);
        (said, Summaries { tools, ran, counts })
    });
    each.collect()
}

fn tools(run: &Run, runs: &[Run], reports: &[Report]) -> Vec<Runner> {
    let mut tools: Vec<Runner> = Vec::new();
    if !run.runner.is_script() {
        return tools;
    }
    for report in reports {
        let tool = report.runner;
        let is_own = run.can_print(report)
            && !(tool.is_script() || tool == R::Coverage)
            && (run.kind == CheckKind::Check || !tool.is_check());
        if !is_own || tools.contains(&tool) {
            continue;
        }
        // `make test && pytest`: one of the summaries is not the script's.
        let others = runs.iter().filter(|other| other.runner == tool);
        let others = others.fold(0, |sum: u32, other| sum.saturating_add(other.times));
        let printed = reports.iter().filter(|other| other.runner == tool);
        match others {
            // It prints one for each test binary or package.
            1.. if matches!(tool, R::CargoTest | R::Go | R::Dotnet) => return Vec::new(),
            1.. if printed.count() <= others as usize => {}
            _ => tools.push(tool),
        }
    }
    tools
}

/// Whether `report`, which is not of the tool of `run`, is of that of another
/// one of `runs`. A checker prints a line for each error, and those are its
/// own.
fn is_anothers(report: &Report, run: &Run, runs: &[Run]) -> bool {
    run.runner != report.runner && runs.iter().any(|other| other.runner == report.runner)
}

/// Whether each of `runs`, which are several, printed one of `reports`, in
/// that order.
fn are_one_each(runs: &[Run], reports: &[Report]) -> bool {
    let is_own = |(run, report): (&Run, &Report)| {
        run.times == 1 && run.can_print(report) && !is_anothers(report, run, runs)
    };
    let is_whole = |report: &Report| report.runner != R::Coverage && report.after_failure.is_none();
    runs.len() > 1
        && reports.len() == runs.len()
        && runs.iter().zip(reports).all(is_own)
        && reports.iter().all(is_whole)
}

/// [`read`], from the summaries in the lines.
fn said(lines: &[String], runs: &[Run], reports: &[Report]) -> Vec<Option<Said>> {
    let mut out: Vec<Option<Said>> = vec![None; runs.len()];
    // `npm test` failed because its script or its tool is not there.
    let is_wrapper = |report: &Report| report.runner == R::Script && !report.passed;
    // `✘ [ERROR] Failed to write to log file`: a tool that Vitest loads.
    let is_none_of_tests =
        |report: &Report| is_wrapper(report) || (report.runner == R::Build && !report.passed);
    for (out, run) in out.iter_mut().zip(runs) {
        let own = || reports.iter().filter(|report| run.can_print(report));
        let at = if own().all(is_wrapper) {
            not_started(lines, run).or_else(|| kept_out(lines))
        } else if own().all(is_none_of_tests) {
            kept_from_starting(lines).or_else(|| kept_from_loading(lines))
        } else if own().any(|report| !report.passed) {
            kept_from_loading(lines)
        } else {
            None
        };
        *out = at.map(|at| Said::NotStarted(shown(&lines[at])));
    }
    if out.iter().all(Option::is_some) {
        return out;
    }

    let said = |report: &Report, index: usize| {
        let run = &runs[index];
        let line = shown(&lines[report.line]);
        let view = &run.view;
        // Of the parts of a run, those with tests may be cut.
        let in_parts = matches!(report.runner, R::CargoTest | R::Go | R::Dotnet);
        let is_part = in_parts && (view.start_cut || !view.filters.is_empty());
        if !report.passed && report.can_be_of_others(run, reports) {
            Said::PartFailed(line)
        } else if !report.passed {
            let is_later_pass = |later: &Report| {
                let is_own = !later.runner.is_check() && run.can_print(later);
                is_own && later.passed && later.line > report.end
            };
            Said::Failed {
                line,
                by: report.failed_by(run),
                then_passed: runs.len() == 1 && run.times == 1 && reports.iter().any(is_later_pass),
            }
        } else if let Some(at) = report.after_failure.filter(|_| runs.len() == 1) {
            Said::PartFailed(shown(&lines[at]))
        } else if report.doubtful
            || run.may_hide_coverage(report)
            || run.may_hide_a_part()
            || (view.joint && (index + 1 < runs.len() || run.times != 1))
            || (in_parts && may_be_anothers(report, run, runs))
            || (run.strict && has_warnings(&line))
        {
            Said::Unclear(line)
        } else if report.ran == Some(0) && !is_part {
            Said::NoneRan {
                line,
                at_end: is_all_there_is(lines, report),
            }
        } else if report.ran == Some(0) && report.runner == R::Go {
            // `[no test files]` says nothing of the other packages.
            Said::Unclear(line)
        } else {
            Said::Passed(Some(line))
        }
    };
    if are_one_each(runs, reports) {
        for (index, (out, report)) in out.iter_mut().zip(reports).enumerate() {
            *out = Some(said(report, index));
        }
        return out;
    }
    let mut failed = reports.iter().filter(|report| !report.passed).peekable();
    if failed.peek().is_some() {
        // How many of the runs failed the lines do not tell: one can print
        // several of them.
        for report in failed {
            let is_own = |run: &Run| {
                run.runner == report.runner || (run.coverage && report.runner == R::Coverage)
            };
            let run = runs
                .iter()
                .position(is_own)
                .or_else(|| runs.iter().position(|run| run.can_print(report)));
            // What the tests say of themselves comes first.
            let is_better = |run: usize| match &out[run] {
                None | Some(Said::PartFailed(_)) => true,
                Some(Said::Failed { by, .. }) => {
                    *by != By::Tests && report.failed_by(&runs[run]) == By::Tests
                }
                Some(_) => false,
            };
            if let Some(run) = run.filter(|run| is_better(*run)) {
                out[run] = Some(said(report, run));
            }
        }
        return out;
    }

    // A pass: a summary for each run of the kind.
    for kind in [CheckKind::Test, CheckKind::Check] {
        let own: Vec<usize> = (0..runs.len())
            .filter(|run| runs[*run].kind == kind && out[*run].is_none())
            .collect();
        let mut left: Vec<(&Report, u32)> = reports
            .iter()
            .filter(|report| !report.doubtful)
            .map(|report| (report, report.count))
            .collect();
        let mut given: Vec<(usize, &Report)> = Vec::new();
        // The tools first: a script can have printed any of the others.
        let mut order = own.clone();
        order.sort_by_key(|run| runs[*run].runner.is_script());
        let last_script = runs.iter().rposition(|run| run.runner.is_script());
        for run in order {
            // When a script failed, what passed after that is not its own.
            let can_be_its = |report: &Report| {
                !runs[run].runner.is_script()
                    || report.after_failure.is_none()
                    || (last_script == Some(run) && !is_anothers(report, &runs[run], runs))
            };
            if let Some(report) = take_summaries(&mut left, &runs[run], can_be_its) {
                given.push((run, report));
            }
        }
        let without: Vec<usize> = own
            .iter()
            .copied()
            .filter(|run| given.iter().all(|(given, _)| given != run))
            .collect();
        for (run, report) in given {
            if without.iter().any(|other| runs[*other].can_print(report)) {
                // Whose summary it is cannot be told.
                continue;
            }
            // Of several summaries, the one with the most tests is shown.
            let best = reports
                .iter()
                .filter(|other| own.len() == 1 && other.passed && runs[run].can_print(other))
                .max_by_key(|other| (other.ran.unwrap_or(0), !other.doubtful, other.line));
            out[run] = Some(match (said(report, run), best) {
                (Said::Passed(_), Some(best)) => Said::Passed(Some(shown(&lines[best.line]))),
                (said, _) => said,
            });
        }
    }

    for (said, run) in out.iter_mut().zip(runs) {
        if said.is_none() && is_silent_pass(lines, run) {
            *said = Some(Said::Passed(None));
        }
    }
    // Whose words they are is known when only one is left that can say them.
    let mut left = (0..runs.len()).filter(|run| {
        let Run { runner, view, .. } = &runs[*run];
        out[*run].is_none() && runner.is_script() && !view.opaque && !view.only_errors
    });
    if let (Some(run), None) = (left.next(), left.next()) {
        out[run] = by_its_words(lines, &runs[run]);
    }
    if let ([out @ None], [run]) = (&mut out[..], runs) {
        let unclear = reports.iter().rev().find(|report| run.can_print(report));
        // One that is clear stands for fewer rounds than there were.
        *out = unclear.map(|report| Said::Unclear(shown(&lines[report.line])));
    }
    out
}

/// Takes a passing summary for each time that `run` ran out of `left` (with
/// how many runs each can stand for), when there are as many; the last one.
fn take_summaries<'a>(
    left: &mut [(&'a Report, u32)],
    run: &Run,
    can_be_its: impl Fn(&Report) -> bool,
) -> Option<&'a Report> {
    // What a tool printed itself is not what a script printed.
    let is_free = |report: &Report, count: u32| !run.runner.is_script() || count == report.count;
    let enough = left.iter_mut().find(|(report, count)| {
        *count >= run.times
            && run.can_print(report)
            && is_free(report, *count)
            && can_be_its(report)
    });
    if let Some((report, count)) = enough {
        *count -= run.times;
        return Some(report);
    }
    // A tool prints one each time. A script can print several.
    let mut own: Vec<_> = left
        .iter_mut()
        .filter(|(report, count)| *count > 0 && report.runner == run.runner)
        .collect();
    if run.runner.is_script() || u32::try_from(own.len()).ok()? < run.times {
        return None;
    }
    let mut last = None;
    for (report, count) in own.iter_mut().take(run.times as usize) {
        *count = 0;
        last = Some(*report);
    }
    last
}

/// Whether all the lines of `report`, one per test binary or package, can be
/// those of another run, or another round of it, because this one ended
/// before its first.
fn may_be_anothers(report: &Report, run: &Run, runs: &[Run]) -> bool {
    let ended_early = match report.runner {
        R::CargoTest => "error: could not compile `a` (lib test) due to 1 previous error",
        R::Go => "FAIL\tlab/a [build failed]",
        _ => "/work/a.cs(1,1): error CS1002: ; expected [/work/a.csproj]",
    };
    let several = runs.iter().filter(|run| run.can_print(report)).count() > 1 || run.times != 1;
    several && (run.view.no_errors || !run.view.shows(ended_early))
}

/// Whether the summary of a checker counts warnings.
fn has_warnings(line: &str) -> bool {
    static WARNINGS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b[1-9][0-9]* warnings?\b"));
    WARNINGS.is_match(line)
}

/// Whether a run that found no test ended there: a script can do more after
/// it, and fail at that.
fn is_all_there_is(lines: &[String], report: &Report) -> bool {
    match report.runner {
        // It says the exit status, and then where it looked.
        R::Vitest | R::Jest => !lines[report.line].ends_with("code 0"),
        _ => lines[report.end + 1..]
            .iter()
            .all(|line| line.is_empty() || line.starts_with("npm ") || BY_WRAPPER.is_match(line)),
    }
}

/// What the program that started a script prints after one that failed.
static BY_WRAPPER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^(?:g?make(?:\[[0-9]+\])?: | *(?:ELIFECYCLE|WARN) |error Command failed |info Visit |error: script "|error: [Rr]ecipe )"#,
    )
    .expect("a valid pattern")
});

/// The summaries in the lines that can be one of the runs', by line.
fn reports(lines: &[String], runs: &[Run]) -> Vec<Report> {
    let mut found: Vec<Found> = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        if line.is_empty() || line.len() > 2000 {
            continue;
        }
        // Most lines say nothing, and there can be many.
        let matches = SET.matches(line);
        if !matches.matched_any() {
            continue;
        }
        let own = matches.iter().map(|index| Found {
            runner: RULES[index].runner,
            mark: RULES[index].mark,
            line: at,
            ran: EACH[index]
                .captures(line)
                .and_then(|groups| groups.get(1)?.as_str().parse().ok()),
        });
        let mut own: Vec<Found> = own.collect();
        // `1 failed, 4 passed in 0.02s` is a failure.
        let failed = own.iter().filter(|f| f.mark == Mark::Fail);
        let failed: Vec<Runner> = failed.map(|f| f.runner).collect();
        own.retain(|f| f.mark == Mark::Fail || !failed.contains(&f.runner));
        found.append(&mut own);
    }
    let mut runners: Vec<Runner> = found.iter().map(|f| f.runner).collect();
    runners.sort_by_key(|runner| *runner as u8);
    runners.dedup();
    // `ok 1 - a test` is in the output of both.
    if runners.contains(&R::Tap) && runs.iter().all(|run| run.runner != R::Bats) {
        runners.retain(|runner| *runner != R::Bats);
    }
    let mut reports: Vec<Report> = Vec::new();
    for runner in runners {
        // The views of the runs this could be a summary of.
        let views: Vec<&View> = runs
            .iter()
            .filter(|run| {
                run.runner == runner
                    || (run.runner.is_script() && runner != R::Yarn)
                    || (run.runner.is_node() && runner == R::Script)
                    || (run.kind == CheckKind::Test && runner == R::Coverage)
            })
            .map(|run| &run.view)
            .collect();
        if views.is_empty() {
            continue;
        }
        let own: Vec<&Found> = found.iter().filter(|f| f.runner == runner).collect();
        reports.extend(reports_of(runner, &own, lines, &views));
    }
    let is_own = |runner: Runner| runs.iter().any(|run| run.runner == runner);
    // A test can print the line of another tool that failed.
    let summaries: Vec<(Runner, bool)> = reports
        .iter()
        .filter(|report| report.is_of_tests())
        .map(|report| (report.runner, report.is_part))
        .collect();
    reports.retain(|report| {
        let knows_better =
            |(runner, is_part): &(Runner, bool)| !is_part || *runner != report.runner;
        !report.is_one || is_own(report.runner) || !summaries.iter().any(knows_better)
    });
    // A line that fits the rules of two runners (`error: could not
    // compile`) is that of the one that ran, or ran first.
    reports.sort_by_key(|report| {
        let first = runs.iter().position(|run| run.runner == report.runner);
        // A compiler error in `./build.sh` is not one of a test.
        let is_tests = report.runner == R::Swift;
        (report.line, first.unwrap_or(runs.len()), is_tests)
    });
    reports.dedup_by_key(|report| (report.line, report.passed));

    // `make: *** Error 1` and a type error in a script are not its result
    // when tests passed after them: the script went on. Whether it passed
    // is not clear then, unless it was a check that it does not mind.
    let is_weak = |report: &Report| {
        report.runner == R::Script || (report.runner.is_check() && !is_own(report.runner))
    };
    let last_pass = reports
        .iter()
        .filter(|report| report.passed && !report.runner.is_check())
        .map(|report| report.end)
        .max();
    // `npm test -ws` and `pnpm -r test` print this for each package whose
    // tests failed.
    let is_package = |report: &Report| {
        let line = &lines[report.line];
        line.contains("ERR_PNPM_RECURSIVE_")
            || (line.starts_with("npm ") && line.contains(" Lifecycle script"))
    };
    let goes_on = runs.iter().all(|run| run.goes_on);
    let mut failed_part = None;
    reports.retain(|report| {
        if report.passed || !is_weak(report) || last_pass.is_none_or(|end| report.line > end) {
            return true;
        }
        // What the tests start can crash too, and that can be a test.
        let is_wrapper = report.runner == R::Script
            && (goes_on || runs.len() > 1 || !is_crash(&lines[report.line]));
        if is_wrapper {
            failed_part.get_or_insert(report.line);
        }
        is_wrapper && is_package(report) && goes_on
    });
    for report in reports.iter_mut().filter(|report| report.passed) {
        report.after_failure = failed_part.filter(|line| *line < report.line);
    }
    if let [run] = runs {
        let is_script = run.runner.is_script();
        let is_part = ((is_script || run.times != 1)
            && reports.iter().any(|report| found_none(lines, report)))
            || (is_script && run.view.start_cut && is_after_another(lines))
            // A suite that does not load can end without a summary.
            || (is_script && goes_on && lines.iter().any(|line| is_error(line)));
        for report in reports.iter_mut().filter(|report| report.passed) {
            report.doubtful |= is_part && report.ran != Some(0);
        }
    }

    // What a script does after the tests can fail in a way not known here.
    if runs.iter().any(|run| run.runner.is_script()) {
        if let Some(end) = reports.iter().map(|report| report.end).max() {
            if lines[end + 1..].iter().any(|line| says_trouble(line)) {
                for report in reports.iter_mut().filter(|report| !is_own(report.runner)) {
                    report.doubtful |= report.passed;
                }
            }
        }
    }
    reports
}

/// Whether `report` is of a runner that found no test, and ends with an error
/// at that.
fn found_none(lines: &[String], report: &Report) -> bool {
    let line = &lines[report.line];
    report.passed
        && report.ran == Some(0)
        && (matches!(
            report.runner,
            R::Pytest | R::Unittest | R::Playwright | R::Nextest | R::Dart
        ) || line.ends_with("exiting with code 1"))
}

/// Whether a package manager started a script after others: `> b@1.0.0 test`
/// with something before it.
fn is_after_another(lines: &[String]) -> bool {
    static HEADER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^> \S+@[0-9]\S* \S+(?: /.*)?$").expect("a valid pattern"));
    lines
        .iter()
        .skip_while(|line| line.is_empty())
        .skip(1)
        .any(|line| HEADER.is_match(line))
}

/// Whether a line is that of an error: `TypeError: …`, `Traceback (…`.
fn is_error(line: &str) -> bool {
    static ERROR: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"^\W*(?:(?:[A-Za-z_][\w.]*)?(?:Error|Exception)|ERROR|FATAL|FAIL(?:ED|URE)?|error|fatal|panic|Traceback|not ok)\b",
        )
    });
    ERROR.is_match(line)
}

/// Whether a line is the last that Node.js prints when an error ends it.
fn is_crash(line: &str) -> bool {
    line.starts_with("Node.js v")
}

/// Whether a line speaks of a failure.
fn says_trouble(line: &str) -> bool {
    static NONE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)\b(?:0|no|zero|without)(?: any)? (?:errors?|failures?|failed|failing|problems?)\b|\b(?:errors?|failures?|failed|fail|cancelled):? +0\b",
        )
    });
    static TROUBLE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)\b(?:errors?|err|fail|fails|failed|failures?|failing|fatal|panic|panicked|exception|traceback|abort|aborted|killed|denied|not ok|not found|no such|missing|invalid|unknown|unable|cannot|couldn't|can't|could not|did not|not the \w+ command)\b|\b(?:code|status) [1-9]|error:|ERR!|[✗✘✖❌]",
        )
    });
    !line.is_empty() && TROUBLE.is_match(&NONE.replace_all(line, ""))
}

/// The line that says that a run did not start: its program, its script or
/// its folder is not there. What runs in the tests can print such lines
/// too, so it has to be about what the command names.
fn not_started(lines: &[String], run: &Run) -> Option<usize> {
    /// The first group is what is missing.
    static MISSING: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            // bash, zsh, dash; Poetry, Bundler, pyenv, rbenv
            r"^(?:.*[:)] ?)?[Cc]ommand not found: (\S+)$",
            r"^(?:.*: )?([^\s:]+): command not found$",
            r"^\S*sh: (?:line )?[0-9]+: ([^\s:]+): not found$",
            r"^(?:.*: )?([^\s:]+): (?:No such file or directory|Permission denied)$",
            // Python, Node.js
            r"^\S*python\S*: No module named (\S+?)(?:\.__main__;.*)?$",
            r"can't open file '([^']+)'",
            r"^Error: Cannot find module '([^']+)'$",
            // The scripts of a package
            r#"^npm (?:ERR!|error) [Mm]issing script: "?([^"\s]+)"?$"#,
            r#"\bERR_PNPM_NO_SCRIPT\S*\s+Missing script: "?([^"\s]+)"#,
            r#"^(?:error |.*ERR_PNPM_RECURSIVE_EXEC_FIRST_FAIL +)?Command "([^"]+)" not found"#,
            r#"^(?:error: Script not found|note: a package\.json script) "([^"]+)""#,
            r#"^Usage Error: Couldn't find a script named "([^"]+)""#,
            // Other runners of tools and targets
            r"^error: Failed to spawn: `([^`]+)`",
            r"^Error: the command (\S+) could not be found within PATH",
            r"^error: no such command: `([^`]+)`",
            r"^g?make: \*\*\* No rule to make target ['`]([^']+)'\.  Stop",
            r"^error: Justfile does not contain recipe `([^`]+)`",
            r#"^task: Task "([^"]+)" does not exist"#,
            r"^Don't know how to build task '([^']+)'",
        ]
        .iter()
        .map(|text| pattern(text))
        .collect()
    });
    static FOLDER: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"\bcd(?::[0-9]+)?: (?:(?:no such file or directory|not a directory): (.+)|(.+): (?:No such file or directory|Not a directory))$",
        )
    });
    /// A program, and what it says when it has nothing to run.
    static NOTHING_THERE: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
        [
            ("npm", r"^npm (?:ERR!|error) (?:enoent Could not read package\.json|No workspaces found)|^-ws is not a valid "),
            ("npx", r"^npm (?:ERR!|error) (?:could not determine executable|npx canceled due to missing packages)"),
            ("tsc", r"This is not the tsc command"),
            ("pnpm", r"\bERR_PNPM_NO_IMPORTER_MANIFEST_FOUND\b"),
            ("yarn", r"^error Couldn't find a package\.json file"),
            ("cargo", r"^error: (?:could not find `Cargo\.toml`|unexpected argument |package ID specification .* did not match|no (?:test|bin|example|bench) target named )"),
            ("go", r"^go: (?:go\.mod file not found|cannot find main module)"),
            ("make", r"^g?make: \*\*\* No targets specified"),
            ("just", r"^error: No justfile found"),
            ("mvn", r"there is no POM in this directory"),
            ("docker", r"^(?:Error(?: response from daemon)?: No such (?:container|service)|(?:ERROR: )?Cannot connect to the Docker daemon|service .* is not running)"),
            ("ssh", r"^ssh: (?:connect to host |Could not resolve hostname )"),
        ]
        .iter()
        .map(|(program, text)| (*program, pattern(text)))
        .collect()
    });
    let words = &run.words;
    // The file with its folders, or its name alone.
    let is_named = |name: &str| {
        words.iter().any(|word| {
            word == name
                || (name.starts_with('/') && name.ends_with(&format!("/{word}")))
                || word.rsplit('/').next() == Some(name)
        }) || (name == "test"
            && words
                .iter()
                .any(|word| matches!(word.as_str(), "t" | "tst")))
    };
    // `npm test` starts `vitest`, which is not installed. npm prints the
    // script before it runs it.
    let is_scripts_own = |name: &str| {
        let starts = |script: &str| {
            super::shell::segments(script)
                .iter()
                .any(|segment| segment.words.iter().any(|word| word == name))
        };
        run.runner.is_script()
            && (super::review_runners::run_in(&[name.to_string()]).is_some()
                || lines.iter().filter_map(|line| script_in(line)).any(starts))
    };
    lines.iter().position(|line| {
        if let Some(groups) = FOLDER.captures(line) {
            let folder = groups.get(1).or(groups.get(2));
            return run.folders.iter().any(|own| {
                own.starts_with(['~', '$']) || folder.is_some_and(|folder| folder.as_str() == own)
            });
        }
        let missing = MISSING.iter().find_map(|pattern| pattern.captures(line));
        if let Some(name) = missing.and_then(|groups| groups.get(1)) {
            return is_named(name.as_str()) || is_scripts_own(name.as_str());
        }
        NOTHING_THERE.iter().any(|(program, pattern)| {
            words
                .iter()
                .any(|word| word.rsplit('/').next() == Some(program))
                && pattern.is_match(line)
        })
    })
}

/// What a system says of a file, a folder or a port that a program may not
/// have: it is in a sandbox, or has no permission.
static DENIED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\b(?:EPERM|EACCES|EROFS): |\b(?:Operation not permitted|Permission denied|Read-only file system) \(os error (?:1|13|30)\)$",
    )
});

/// The line that says what kept a run from its first test, when that is
/// nothing the tests can say: a sandbox, no permission, no network, or a
/// package that is not installed.
fn kept_out(lines: &[String]) -> Option<usize> {
    static BEFORE_IT: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"^npm (?:ERR!|error) code (?:EPERM|EACCES|EROFS|ENOSPC|ENOTFOUND|EAI_AGAIN|ETIMEDOUT|ECONNRESET|ECONNREFUSED)$|^sandbox-exec: sandbox_apply: Operation not permitted",
        )
    });
    // zsh, bash: it has no input.
    static NO_INPUT: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\bcan(?:no|')t create temp file for here[- ]document: "));
    let mut said = lines.iter().filter(|line| !line.is_empty());
    if said.all(|line| NO_INPUT.is_match(line)) {
        return find(lines, &NO_INPUT, 0);
    }
    if let Some(at) = find(lines, &BEFORE_IT, 0) {
        return Some(at);
    }
    if says_startup_error(lines).is_some() {
        return kept_from_starting(lines);
    }
    // Cargo, uv: `error: failed to open …`, `Caused by:`, and the reason.
    let error = lines.iter().position(|line| line.starts_with("error: "))?;
    let cause = lines[error..]
        .iter()
        .position(|line| line == "Caused by:")?
        + error;
    find(lines, &DENIED, cause).filter(|at| at - cause <= 4 && cause - error <= 4)
}

/// The first line that `pattern` matches, of those at `from` and after.
fn find(lines: &[String], pattern: &Regex, from: usize) -> Option<usize> {
    let mut at = from..lines.len();
    at.find(|at| pattern.is_match(&lines[*at]))
}

/// Vitest reads its configuration and starts a server before any test.
fn says_startup_error(lines: &[String]) -> Option<usize> {
    lines.iter().position(|line| {
        line.contains(" Startup Error ") || line.starts_with("failed to load config")
    })
}

/// The line that says what kept Vitest from its start.
fn kept_from_starting(lines: &[String]) -> Option<usize> {
    static NO_PACKAGE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"^(?:Error: )?Cannot find (?:module|package) '(?:@[\w.-]+/)?\w[\w.-]*(?:/[\w./-]+)?'",
        )
    });
    let at = says_startup_error(lines)?;
    find(lines, &DENIED, at).or_else(|| find(lines, &NO_PACKAGE, at))
}

/// The same for a run that says that it failed, and that no file with tests
/// could be read.
fn kept_from_loading(lines: &[String]) -> Option<usize> {
    static NONE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^ *Tests +no tests$|^Tests: +0 total$"));
    lines.iter().position(|line| NONE.is_match(line))?;
    lines.iter().position(|line| DENIED.is_match(line))
}

/// The script in a line that a package manager prints before it runs it:
/// `> vitest run`, and `$ vitest run` with Yarn and Bun.
fn script_in(line: &str) -> Option<&str> {
    line.strip_prefix("> ").or_else(|| line.strip_prefix("$ "))
}

/// Of `unittest`, a line above the last one.
static RAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Ran ([0-9]+) tests? in ").expect("a valid pattern"));

/// How many tests ran, by the summary `report`. Skipped ones did not. When
/// the tests are in several programs (`cargo test`), it is about one of them:
/// the one that failed, or the one with the most.
fn tests_by(lines: &[String], report: &Report) -> Option<u32> {
    // `Ran 5 tests in 0.002s`, an empty line, `FAILED (failures=1, skipped=1)`
    static SKIPPED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\bskipped=([0-9]+)").expect("a valid pattern"));
    // `ℹ pass 4`, `ℹ fail 1`; `  4 passing (9ms)`, `  1 failing`
    static PASSED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?:#|ℹ) pass +([0-9]+)| +([0-9]+) passing\b.*)$").expect("a valid pattern")
    });
    static FAILED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?:#|ℹ) fail +([0-9]+)| +([0-9]+) failing)$").expect("a valid pattern")
    });
    let near = |most: usize| {
        let end = (report.end + most).min(lines.len() - 1);
        lines[report.line.saturating_sub(most)..=end].iter()
    };
    let number = |pattern: &Regex, line: &String| -> Option<u32> {
        let found = pattern.captures(line)?;
        let number = found.iter().skip(1).flatten().next()?;
        number.as_str().parse().ok()
    };
    match report.runner {
        R::Unittest => {
            let own = &lines[report.line.saturating_sub(4)..=report.end];
            let all = own.iter().rev().find_map(|line| number(&RAN, line))?;
            let skipped = own.iter().rev().find_map(|line| number(&SKIPPED, line));
            Some(all.saturating_sub(skipped.unwrap_or(0)))
        }
        R::Tap | R::Mocha => {
            let passed = near(3).find_map(|line| number(&PASSED, line))?;
            let failed = near(3).find_map(|line| number(&FAILED, line));
            let is_known = failed.is_some() || (report.runner == R::Mocha && report.passed);
            is_known.then(|| passed + failed.unwrap_or(0))
        }
        _ => tests_in(&shown(&lines[report.line])),
    }
}

/// How many tests there are, by the only summary of `run`, or by all those
/// that Cargo prints. After a failure it can have stopped early, or left out
/// those of a file that does not load. Empty: that is so, or it is not known.
fn counts_by(lines: &[String], report: &Report, run: &Run) -> Vec<Count> {
    /// A run with one of these stops at the first failure.
    const STOPS: &[&str] = &[
        "--bail",
        "--exitfirst",
        "--fail-fast",
        "--failfast",
        "--max-failures",
        "--stop-on-defect",
        "--stop-on-error",
        "--stop-on-failure",
        "-b",
        "-x",
    ];
    static CARGO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"^test result: \w+\. ([0-9]+) passed; ([0-9]+) failed; ([0-9]+) ignored; ([0-9]+) measured;",
        )
        .expect("a valid pattern")
    });
    // `Summary [ 0.007s] 2/3 tests run: 1 passed, 1 failed, 1 skipped`
    static NEXTEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\] +(?:[0-9]+/)?([0-9]+) tests? run: .*\b([0-9]+) skipped")
            .expect("a valid pattern")
    });
    static NUMBERS: LazyLock<Vec<(Runner, Regex)>> = LazyLock::new(|| {
        [
            (
                R::Rspec,
                r"^([0-9]+) examples?, [0-9]+ failures?(?:, ([0-9]+) pending)?$",
            ),
            (
                R::Counted,
                r"^([0-9]+) tests?, [0-9]+ failures?(?:, ([0-9]+) (?:excluded|skipped))?$",
            ),
            (
                R::Minitest,
                r"^([0-9]+) runs, .*\b0 errors, ([0-9]+) skips$",
            ),
            (R::Phpunit, r"^OK \(([0-9]+) tests?, "),
            (
                R::Phpunit,
                r"^Tests: ([0-9]+), Assertions: [0-9]+(?:, (?:Failures|Skipped): [0-9]+)?\.$",
            ),
            (R::Ctest, r" tests failed out of ([0-9]+)$"),
        ]
        .map(|(runner, text)| (runner, Regex::new(text).expect("a valid pattern")))
        .into()
    });
    let view = &run.view;
    let line = lines[report.line].trim();
    let number = |found: Option<regex::Match>| found.and_then(|n| n.as_str().parse::<u32>().ok());
    let one = |all: u32, skipped: u32| {
        vec![Count {
            all,
            ran: all.saturating_sub(skipped),
        }]
    };
    let can_stop = || {
        let mut words = run.words.iter();
        // What a script gives its tool is not in the record.
        run.runner != report.runner
            || words.any(|word| STOPS.contains(&word.split('=').next().unwrap_or(word)))
    };
    match report.runner {
        R::CargoTest => {
            let is_whole = !(view.start_cut || view.end_cut || view.opaque)
                && ["ok", "FAILED"].iter().all(|word| {
                    let line = "1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out";
                    view.shows(&format!("test result: {word}. {line}; finished in 0.00s"))
                });
            let found = lines.iter().filter_map(|line| CARGO.captures(line));
            let each = found.map(|found| {
                let [passed, failed, ignored, measured] =
                    [1, 2, 3, 4].map(|at| number(found.get(at)).unwrap_or(0));
                let ran = passed + failed + measured;
                Count {
                    all: ran + ignored,
                    ran,
                }
            });
            match is_whole {
                true => each.collect(),
                false => Vec::new(),
            }
        }
        R::Nextest => {
            let found = NEXTEST.captures(line);
            let numbers =
                found.and_then(|found| Some((number(found.get(1))?, number(found.get(2))?)));
            numbers.map_or(Vec::new(), |(ran, skipped)| {
                vec![Count {
                    all: ran + skipped,
                    ran,
                }]
            })
        }
        R::Tap => {
            let near = lines[report.line.saturating_sub(4)..].iter().take(9);
            let near: Vec<_> = near.filter_map(|line| NODE.captures(line)).collect();
            let of = |word: &str| {
                let mut own = near.iter().filter(|found| &found[1] == word);
                own.next().and_then(|found| number(found.get(2)))
            };
            let numbers = [of("tests"), of("pass"), of("fail"), of("cancelled")];
            match numbers {
                [Some(all), Some(passed), Some(failed), Some(_)] => vec![Count {
                    all,
                    ran: passed + failed,
                }],
                // None is left that could have been cancelled.
                [Some(all), Some(passed), Some(failed), None] if all == passed + failed => {
                    vec![Count { all, ran: all }]
                }
                _ => Vec::new(),
            }
        }
        R::Rspec | R::Counted | R::Minitest | R::Phpunit | R::Ctest
            if report.passed || !can_stop() =>
        {
            let own = NUMBERS
                .iter()
                .filter(|(runner, _)| *runner == report.runner);
            let mut found = own.filter_map(|(_, pattern)| {
                let found = pattern.captures(line)?;
                Some(one(
                    number(found.get(1))?,
                    number(found.get(2)).unwrap_or(0),
                ))
            });
            found.next().unwrap_or_default()
        }
        R::Mocha if report.passed || !can_stop() => {
            let ran = tests_by(lines, report);
            let near = lines[report.line.saturating_sub(3)..].iter().take(7);
            let mut pending = near.filter_map(|line| line.trim().strip_suffix(" pending"));
            let pending = pending.next().and_then(|n| n.parse::<u32>().ok());
            ran.map_or(Vec::new(), |ran| {
                vec![Count {
                    all: ran + pending.unwrap_or(0),
                    ran,
                }]
            })
        }
        _ => {
            let (all, ran) = (total_by(lines, report, run), tests_by(lines, report));
            let count = all.zip(ran).map(|(all, ran)| Count { all, ran });
            count.into_iter().collect()
        }
    }
}

/// How many tests there are, by the only summary of `run`. `None`: see
/// [`counts_by`].
fn total_by(lines: &[String], report: &Report, run: &Run) -> Option<u32> {
    static EACH: LazyLock<Regex> = LazyLock::new(|| {
        let words = "passed|failed|skipped|todo|pending|xfailed|xpassed|expected fail";
        Regex::new(&format!(r"\b([0-9]+) (?:{words})\b")).expect("a valid pattern")
    });
    // `Tests  1 failed | 4 passed (5)`, `Tests: 1 failed, 4 passed, 5 total`
    static ALL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\(([0-9]+)\)$|, ([0-9]+) total$").expect("a valid pattern"));
    static FAILED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b([0-9]+) failed\b").expect("a valid pattern"));
    let number = |pattern: &Regex, line: &str| -> Option<u32> {
        let found = pattern.captures(line)?;
        let number = found.iter().skip(1).flatten().next()?;
        number.as_str().parse().ok()
    };
    let sum = |line: &str| -> u32 {
        let numbers = EACH.captures_iter(line);
        let numbers = numbers.filter_map(|found| found[1].parse::<u32>().ok());
        numbers.sum()
    };
    let view = &run.view;
    let line = &lines[report.line];
    let above = report.line.checked_sub(1).map(|above| &lines[above]);
    match report.runner {
        R::Pytest => {
            let stopped =
                "!!!!!!!!!!!!!!!!!!!!!!!!!! stopping after 1 failures !!!!!!!!!!!!!!!!!!!!!!!!!!!";
            let is_whole =
                || view.shows(stopped) && above.is_some_and(|above| !above.starts_with("!!!"));
            let is_known = !line.contains(" error") && (report.passed || is_whole());
            is_known.then(|| sum(line))
        }
        R::Unittest => {
            let words = &run.words;
            let can_stop = |word: &String| matches!(word.as_str(), "-f" | "--failfast");
            let is_whole = run.runner == R::Unittest && !words.iter().any(can_stop);
            let is_known = report.passed || (is_whole && !line.contains("errors="));
            let own = &lines[report.line.saturating_sub(4)..=report.end];
            let all = own.iter().rev().find_map(|line| number(&RAN, line));
            all.filter(|_| is_known)
        }
        R::Vitest | R::Jest => {
            let all = number(&ALL, line).filter(|all| *all == sum(line))?;
            let not_loaded = ["Failed Suites", "Test suite failed to run"];
            let is_seen = !(view.start_cut || view.end_cut || view.opaque)
                && not_loaded.iter().all(|heading| view.shows(heading))
                && !lines
                    .iter()
                    .any(|line| not_loaded.iter().any(|heading| line.contains(heading)));
            let is_whole = |files: &String| {
                let has_all = number(&ALL, files) == Some(sum(files)) && !files.contains(" of ");
                has_all && (is_seen || number(&FAILED, files) == Some(1))
            };
            (report.passed || above.is_some_and(is_whole)).then_some(all)
        }
        _ => None,
    }
}

/// How many tests ran, when `line`, as the card shows it, gives those that
/// passed and those that failed.
fn tests_in(line: &str) -> Option<u32> {
    // Vitest and Jest count the files too, and Playwright has a line for each
    // result.
    static NOT_ALL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^Test (?:Files|Suites)\b|^[0-9]+ (?:passed|failed)(?: \([^)]*\))?$")
            .expect("a valid pattern")
    });
    // `1 failed, 4 passed in 0.36s`, `FAILED | 2 passed | 1 failed (5ms)`
    static EACH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b([0-9]+) x?(?:passed|failed)\b").expect("a valid pattern"));
    // `3 examples, 1 failure, 1 pending`, `1 tests failed out of 2`
    static ALL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?x)^([0-9]+)\ (?:examples?|specs?|runs|tests?),\ (?:.*\ )?[0-9]+\ failures?\b
            | \ failed\ out\ of\ ([0-9]+)$
            | ^All\ ([0-9]+)\ tests\ passed\.$",
        )
        .expect("a valid pattern")
    });
    static LEFT_OUT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\b([0-9]+) (?:pending|skips|skipped|excluded)\b").expect("a valid pattern")
    });
    if NOT_ALL.is_match(line) {
        return None;
    }
    let sum = |pattern: &Regex| -> u32 {
        let numbers = pattern.captures_iter(line);
        numbers
            .filter_map(|found| found[1].parse::<u32>().ok())
            .sum()
    };
    if let Some(all) = ALL.captures(line) {
        let all: u32 = all.iter().skip(1).flatten().next()?.as_str().parse().ok()?;
        return Some(all.saturating_sub(sum(&LEFT_OUT)));
    }
    EACH.is_match(line).then(|| sum(&EACH))
}

/// A line as the card shows it.
fn shown(line: &str) -> String {
    let words: Vec<&str> = line.split_whitespace().collect();
    let text = words.join(" ");
    super::sanitize::truncate_chars(text.trim_matches('=').trim(), 160)
}

/// Whether the run is of checkers that print nothing when all is well, and
/// nothing in the lines speaks of a problem.
fn is_silent_pass(lines: &[String], run: &Run) -> bool {
    let view = &run.view;
    // A tool that is not there, or that crashes, says so on standard error.
    let is_cut = view.end_cut || view.opaque || view.no_errors || !view.filters.is_empty();
    if is_cut || lines.iter().any(|line| says_trouble(line)) {
        return false;
    }
    if !run.runner.is_script() {
        return run.runner.is_silent() && !view.start_cut;
    }
    // `npm run typecheck` prints the script's name, then the script:
    // `> tsc --noEmit`. Yarn and Bun only the script: `$ tsc --noEmit`.
    // What it printed after that is all there.
    let is_header = |at: usize| lines[at].starts_with("> ");
    let scripts: Vec<&str> = (0..lines.len())
        .filter(|at| match at.checked_sub(1) {
            Some(before) => !is_header(*at) || is_header(before),
            None => !is_header(*at) || view.start_cut,
        })
        .filter_map(|at| script_in(&lines[at]))
        .collect();
    let (mut silent, mut nested) = (0, 0);
    for segment in scripts
        .iter()
        .flat_map(|script| super::shell::segments(script))
    {
        match super::review_runners::run_in(&segment.words).map(|found| found.runner) {
            Some(runner) if runner.is_silent() => silent += 1,
            // `npm run lint` in a script prints its own.
            Some(runner) if runner.is_script() => nested += 1,
            None if segment.words.first().is_some_and(|word| word == "echo") => {}
            _ => return false,
        }
    }
    run.kind == CheckKind::Check && silent > 0 && scripts.len() > nested
}

/// A line of a script of the project about its own tests, which failed: `FAIL
/// menu: 5 links, expected 4`, `1 of 812 checks FAILED`, `1 failed, 4 passed`.
/// Not `3 of 10 uploads failed` or `3 failed, 9 done`.
static FAILED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?x) ^\W*(?:FAIL|FAILED|FAILURE)(?:[:\ ]|\W*$)
        | (?i) ^\W*[1-9][0-9]*(?:\ of\ [0-9]+)?\ 
            (?: (?:[a-z0-9-]+\ )?
                (?:tests?|checks?|specs?|suites?|cases?|examples?|scenarios?|assertions?|steps?)\ 
                (?:failed|failing|failures?)(?:,|\W*$)
              | (?:failed|failing|failures?)
                (?: \W*$
                  | ,\ [0-9]+\ (?:tests?\ |checks?\ )?(?:ok|pass(?:ed|es|ing)?|skipped|total)\b
                )
            )",
    )
});

/// Whether of the last lines of `output` that say how it went, the last one
/// says that something failed.
pub(crate) fn ends_with_failure(output: &str) -> bool {
    const LAST_LINES: usize = 12;
    const LAST_BYTES: usize = 4 * 1024;
    static WORKED: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)\b(?:pass(?:ed|es)?|ok|success|succeeded)\b|[✓✔✅]"));
    let mut start = output.len().saturating_sub(LAST_BYTES);
    while !output.is_char_boundary(start) {
        start += 1;
    }
    let end = &output[start..];
    // Most output has no such word.
    if !end.to_ascii_lowercase().contains("fail") {
        return false;
    }
    let lines = clean_lines(end);
    let mut latest_first = lines.iter().rev().filter(|line| !line.is_empty());
    let mut latest_first = latest_first.by_ref().take(LAST_LINES);
    let said = latest_first.find(|line| FAILED.is_match(line) || WORKED.is_match(line));
    said.is_some_and(|line| FAILED.is_match(line))
}

/// What a script of the project says in words of its own: [`FAILED`], `ALL
/// PASSED`.
fn by_its_words(lines: &[String], run: &Run) -> Option<Said> {
    static PASSED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)^\W*(?:all|everything)(?: [\w-]+){0,3}? (?:pass|passes|passed|passing|green|succeeded)\W*$",
        )
    });
    let view = &run.view;
    if let Some(line) = lines.iter().rev().find(|line| FAILED.is_match(line)) {
        let line = shown(line);
        return Some(match run.others.1 {
            true => Said::PartFailed(line),
            false => Said::Failed {
                line,
                by: By::Wrapper,
                then_passed: false,
            },
        });
    }
    let last = lines.iter().rev().find(|line| !line.is_empty())?;
    let is_whole = !(view.start_cut || view.end_cut || view.no_errors) && run.times == 1;
    let shows_failures = ["FAIL a: b", "FAILED", "1 failed", "error: a", "✗ a"];
    let shows_failures = shows_failures.iter().any(|line| view.shows(line));
    let is_passed = is_whole
        && shows_failures
        && PASSED.is_match(last)
        // "All checks passed!" is what Ruff says, of its own.
        && !SET.is_match(last)
        && !lines.iter().any(|line| says_trouble(line));
    is_passed.then(|| Said::Passed(Some(shown(last))))
}

/// How many tests there were, by `node --test`, which has no option to stop
/// early: `ℹ tests 6`, `ℹ cancelled 0`. tape writes `# pass  4`, and counts
/// what each test looks at.
static NODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:#|ℹ) (tests|pass|fail|cancelled) ([0-9]+)$").expect("a valid pattern")
});

/// The name in a line of XCTest, and what it says of that test: `Test Case
/// '-[AppTests testAdd]' passed (0.1 seconds).`
fn case_of(line: &str) -> Option<(&str, &str)> {
    line.trim_start()
        .strip_prefix("Test Case '")?
        .split_once("' ")
}

/// The last line that shows each test of XCTest to pass. With `xcodebuild test
/// -retry-tests-on-failure` that can be after one that shows it to fail.
fn passed_cases(lines: &[String]) -> HashMap<&str, usize> {
    let cases = lines.iter().enumerate().filter_map(|(at, line)| {
        let (test, said) = case_of(line)?;
        said.starts_with("passed (").then_some((test, at))
    });
    cases.collect()
}

/// The summaries of one runner.
fn reports_of(runner: Runner, own: &[&Found], lines: &[String], views: &[&View]) -> Vec<Report> {
    let report = |found: &Found, passed: bool| Report {
        runner,
        passed,
        line: found.line,
        end: found.line,
        ran: found.ran,
        doubtful: passed && views.iter().any(|view| view.opaque),
        count: 1,
        after_failure: None,
        is_part: passed && found.mark == Mark::PartPass,
        is_one: !passed && found.mark == Mark::OneFail,
    };
    // A failure that would come after the lines, or that a filter leaves
    // out, may be missing.
    let hides = |after: bool, failures: &[&str]| {
        views.iter().any(|view| {
            view.opaque || (after && view.end_cut) || failures.iter().any(|line| !view.shows(line))
        })
    };
    let mut out: Vec<Report> = own
        .iter()
        .filter(|f| matches!(f.mark, Mark::Fail | Mark::WeakFail | Mark::Crash))
        .map(|f| report(f, false))
        .collect();
    // A test can print such a line too, and a summary of all knows better.
    let is_whole = |f: &&Found| match runner {
        // One for each test binary, and for each suite.
        R::CargoTest | R::Swift => false,
        R::Vitest | R::Jest => f.mark == Mark::First,
        _ => matches!(f.mark, Mark::Pass | Mark::First),
    };
    let one = |f: &&&Found| f.mark == Mark::OneFail;
    let mut failed = own.iter().filter(one).peekable();
    if out.is_empty() && failed.peek().is_some() && !own.iter().any(is_whole) {
        let passed = passed_cases(lines);
        let is_left = |f: &&&Found| {
            let last = case_of(&lines[f.line]).and_then(|(test, _)| passed.get(test));
            last.is_none_or(|last| *last < f.line)
        };
        out.extend(failed.find(is_left).map(|f| report(f, false)));
    }
    if matches!(runner, R::Vitest | R::Jest) {
        // `Test Files  1 failed` and, below it, `Tests  2 failed` are one
        // summary: the number of tests is shown.
        out.dedup_by(|below, above| {
            let is_one =
                below.line == above.line + 1 && lines[below.line].trim_start().starts_with("Tests");
            if is_one {
                (above.line, above.end) = (below.line, below.end);
            }
            is_one
        });
    }
    let of = |mark: Mark| own.iter().filter(move |f| f.mark == mark);
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let stopped = |line: usize| of(Mark::Stopped).any(|f| f.line < line && line - f.line <= 3);
    for f in own {
        match f.mark {
            Mark::Pass if !stopped(f.line) => out.push(report(f, true)),
            Mark::Empty if runner != R::Go => out.push(Report {
                ran: Some(0),
                ..report(f, true)
            }),
            _ => {}
        }
    }
    match runner {
        R::CargoTest => {
            let results: Vec<&&Found> = of(Mark::PartPass).collect();
            if let Some(last) = results.last() {
                let unfinished = of(Mark::Start).any(|f| f.line > last.line);
                let best = results
                    .iter()
                    .max_by_key(|f| (f.ran, f.line))
                    .expect("there is a result");
                out.push(Report {
                    end: last.line,
                    ran: Some(results.iter().filter_map(|f| f.ran).sum()),
                    // `grep "test result"` does hide that a test binary
                    // crashed: that is rare, and the command is not.
                    doubtful: unfinished
                        || hides(true, &["test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"]),
                    count: count(results.len()),
                    ..report(best, true)
                });
            }
        }
        R::Go => {
            let oks: Vec<&&Found> = of(Mark::PartPass).collect();
            let empty: Vec<&&Found> = of(Mark::Empty).collect();
            if let Some(last) = oks.last().or(empty.last()) {
                // The packages come in any order; the last line says `FAIL`
                // when one of them failed.
                let is_end_hidden = |view: &&View| view.start_cut && !view.shows("FAIL");
                out.push(Report {
                    ran: if oks.is_empty() { Some(0) } else { None },
                    doubtful: hides(true, &["FAIL\tlab/a\t0.005s"])
                        || views.iter().any(is_end_hidden),
                    count: count(oks.len().max(1)),
                    ..report(last, true)
                });
            }
        }
        R::Mocha => {
            for f in of(Mark::PartPass) {
                out.push(Report {
                    doubtful: hides(true, &["  1 failing"]),
                    ..report(f, true)
                });
            }
        }
        R::Ava => {
            for f in of(Mark::PartPass) {
                out.push(Report {
                    doubtful: hides(true, &["  1 test failed", "  1 uncaught exception"]),
                    ..report(f, true)
                });
            }
        }
        R::Biome => {
            for f in of(Mark::PartPass) {
                out.push(Report {
                    doubtful: hides(true, &["Found 1 error."]),
                    ..report(f, true)
                });
            }
        }
        R::Build => {
            for f in of(Mark::PartPass) {
                out.push(Report {
                    doubtful: hides(true, &["Failed to compile."]),
                    ..report(f, true)
                });
            }
        }
        // A line per project, and none for all of them.
        R::Dotnet => {
            let oks: Vec<&&Found> = of(Mark::PartPass).collect();
            if let Some(last) = oks.last() {
                out.push(Report {
                    ran: Some(oks.iter().filter_map(|f| f.ran).sum()),
                    doubtful: hides(true, &["Failed!  - Failed:     1, Passed:     4,"])
                        || views.iter().any(|view| view.start_cut),
                    count: count(oks.len()),
                    ..report(last, true)
                });
            }
        }
        R::Tox => {
            let sessions: Vec<&&Found> = of(Mark::PartPass).collect();
            let list = of(Mark::Start).next_back();
            let listed: Vec<&&Found> = of(Mark::Part).collect();
            if let Some(last) = listed.last().or(sessions.last()) {
                let is_whole = match list {
                    Some(list) => list.ran == Some(count(listed.len())),
                    // Without a list, it was the only one.
                    None => listed.is_empty(),
                };
                out.push(Report {
                    doubtful: !is_whole || hides(true, &["nox > * tests: failed"]),
                    ..report(last, true)
                });
            }
        }
        R::Playwright => {
            for f in of(Mark::PartPass) {
                out.push(Report {
                    doubtful: hides(
                        true,
                        &["  1 failed", "  1 error was not a part of any test"],
                    ) || !playwright_block_starts(lines, f.line, views),
                    ..report(f, true)
                });
            }
        }
        // Two lines, the second within a few lines of the first.
        R::Vitest | R::Jest | R::Bun | R::Unittest | R::Tap => {
            for first in of(Mark::First) {
                let second =
                    of(Mark::Second).find(|f| f.line > first.line && f.line - first.line <= 6);
                // `Ran 9 tests in 2s`, `FAILED (failures=1)`, and then the lines
                // of another run.
                let is_anothers = |second: &&&Found| {
                    own.iter().any(|f| {
                        matches!(f.mark, Mark::First | Mark::Fail)
                            && (first.line + 1..second.line).contains(&f.line)
                    })
                };
                let Some(second) = second.filter(|second| !is_anothers(second)) else {
                    continue;
                };
                let ran = match runner {
                    R::Bun | R::Tap => of(Mark::Part)
                        .rfind(|f| f.line < first.line && first.line - f.line <= 6)
                        .and_then(|f| f.ran),
                    R::Unittest => first.ran,
                    _ => second.ran,
                };
                let show = match runner {
                    R::Bun | R::Tap => of(Mark::Part)
                        .rfind(|f| f.line < first.line && first.line - f.line <= 6)
                        .copied()
                        .unwrap_or(first),
                    R::Unittest => first,
                    _ => second,
                };
                // Vitest counts errors outside the tests on a line after.
                let after = match runner {
                    R::Vitest => hides(true, &["     Errors  1 error"]),
                    R::Bun => hides(false, &[" 1 error"]),
                    _ => hides(false, &[]),
                };
                out.push(Report {
                    end: second.line,
                    ran,
                    doubtful: after,
                    ..report(show, true)
                });
            }
            // One of the two alone: `Tests  5 passed (5)`. That can be there
            // with a file that could not be read. `OK` says it all.
            if out.is_empty() {
                let alone = of(Mark::Second).chain(of(Mark::Part)).last();
                let is_hidden = runner != R::Unittest || hides(true, &["FAILED (failures=1)"]);
                // Node: `ℹ tests 7`, `ℹ pass 7`, `ℹ fail 0`.
                let passed_all = |f: &Found| {
                    let all = lines[f.line.saturating_sub(2)..f.line].iter().rev();
                    let all = all.filter_map(|line| NODE.captures(line));
                    let mut all = all.filter(|found| &found[1] == "tests");
                    let all = all.next().and_then(|found| found[2].parse().ok());
                    let is_after = |fail: &&Found| (f.line + 1..=f.line + 2).contains(&fail.line);
                    runner == R::Tap
                        && all.is_some()
                        && all == f.ran
                        && of(Mark::First).any(is_after)
                };
                out.extend(alone.map(|f| Report {
                    doubtful: is_hidden && !passed_all(f),
                    ..report(f, true)
                }));
            }
        }
        R::Swift => {
            let old = of(Mark::First).next_back();
            let new = of(Mark::Second).next_back();
            let started = of(Mark::Start).next_back();
            let whole = views
                .iter()
                .all(|view| !view.start_cut && !view.end_cut && view.filters.is_empty());
            if let Some(last) = new.or(old) {
                let unfinished = started.is_some_and(|s| new.is_none_or(|new| new.line < s.line));
                let ran = [old, new].iter().flatten().filter_map(|f| f.ran).sum();
                let best = [old, new]
                    .into_iter()
                    .flatten()
                    .max_by_key(|f| f.ran)
                    .unwrap_or(last);
                out.push(Report {
                    end: last.line,
                    ran: Some(ran),
                    doubtful: unfinished
                        || views.iter().any(|view| view.opaque)
                        || !(whole || (old.is_some() && new.is_some())),
                    ..report(best, true)
                });
            }
        }
        // The Test Anything Protocol: a plan, and as many lines as it says.
        R::Bats => {
            for plan in of(Mark::First) {
                let oks: Vec<&&Found> = of(Mark::Part).filter(|f| f.line > plan.line).collect();
                if let Some(last) = oks.last().filter(|_| plan.ran == Some(count(oks.len()))) {
                    out.push(Report {
                        end: last.line,
                        ran: plan.ran,
                        doubtful: hides(false, &["not ok 1 x"]),
                        ..report(last, true)
                    });
                }
            }
        }
        R::Turbo => {
            for f in of(Mark::Part) {
                let numbers: Vec<u32> = lines[f.line]
                    .split(|c: char| !c.is_ascii_digit())
                    .filter_map(|n| n.parse().ok())
                    .collect();
                out.push(report(f, numbers.first() == numbers.get(1)));
            }
        }
        R::Maven | R::Gradle => {
            let is_whole = |view: &&View| !view.start_cut && view.filters.is_empty();
            let has_none = of(Mark::Part).next().is_none() && of(Mark::Start).next().is_some();
            if has_none && views.iter().all(is_whole) {
                for report in out.iter_mut().filter(|report| report.passed) {
                    report.ran = Some(0);
                }
            }
        }
        // `mix test` in a project of several (`==> app`): one for each.
        R::Counted if lines.iter().any(|line| line.starts_with("==> ")) => {
            let is_cut = views.iter().any(|view| view.start_cut);
            for report in &mut out {
                report.doubtful |= report.passed && is_cut;
            }
        }
        _ => {}
    }
    // After the summary it is of another run, or of an old log.
    if let Some(last) = own.iter().filter(one).map(|f| f.line).max() {
        for report in &mut out {
            report.doubtful |= report.passed && report.end < last;
        }
    }
    out
}

/// Whether the start of the summary that ends at `at` is there: Playwright
/// lists what failed above the number that passed.
fn playwright_block_starts(lines: &[String], at: usize, views: &[&View]) -> bool {
    static HEADING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^ +[0-9]+ (?:skipped|flaky)$").expect("a valid pattern"));
    let mut open_list = false;
    let mut at = at;
    while at > 0 {
        let line = &lines[at - 1];
        if HEADING.is_match(line) {
            open_list = false;
        } else if line.starts_with("    ") && line.contains(" › ") {
            open_list = true;
        } else {
            return !open_list;
        }
        at -= 1;
    }
    !open_list && views.iter().all(|view| !view.start_cut)
}

#[cfg(test)]
#[path = "test_output_tests.rs"]
pub(crate) mod tests;
