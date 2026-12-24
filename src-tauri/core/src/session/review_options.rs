//! What the options of a test tool say about which tests run, for
//! [`super::review_scope`].
//!
//! `pytest -q` runs the tests that `pytest` does, `pytest --lf` only those
//! that failed, and `pytest --runslow` more. An option that is not listed
//! here is not known. It can be one of the project (`pytest --smoke`), so a
//! run with it is not taken for one without.
//!
//! The lists are from what each tool prints for `--help` or has in its
//! documentation (December 2026).

use super::test_output::Runner;

/// What an option says about the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Means {
    /// Only what its value names runs: `-k login`. Of several of one kind,
    /// all that they name.
    Only(&'static str),
    /// Only this package: `cargo test -p core`.
    Package,
    /// Every package: `cargo test --workspace`.
    AllPackages,
    /// Some tests do not run: `--lf`, `--ignore tests/slow`.
    LeavesOut,
    /// More tests run than without it, or more makes them fail:
    /// `--include-ignored`, `--coverage`.
    More,
    /// The same tests run, and find the same: `--verbose`.
    Nothing,
    /// Not the same run as without it: `--release`.
    Other,
    /// Not listed.
    Unknown,
}

/// An option of a command.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Meaning {
    pub option: String,
    pub means: Means,
    /// The one in the same word: `--filter=web`, `-n4`.
    pub value: Option<String>,
    /// The next word is its value.
    pub has_next: bool,
}

/// The options of a tool, by what they say. With `=` at its end, one has a
/// value; with `*`, any that starts so is meant.
struct Table {
    only: &'static [(&'static str, &'static str)],
    package: &'static str,
    all_packages: &'static str,
    out: &'static str,
    more: &'static str,
    nothing: &'static str,
    other: &'static str,
}

impl Table {
    /// What `option` says, and whether it has a value.
    fn find(&self, option: &str) -> Option<(Means, bool)> {
        let only = self.only.iter();
        let lists = only.map(|(kind, list)| (Means::Only(kind), *list)).chain([
            (Means::Package, self.package),
            (Means::AllPackages, self.all_packages),
            (Means::LeavesOut, self.out),
            (Means::More, self.more),
            (Means::Nothing, self.nothing),
            (Means::Other, self.other),
        ]);
        let mut starts = None;
        for (means, list) in lists {
            for listed in list.split_ascii_whitespace() {
                let name = listed.trim_end_matches('=');
                let has_value = name.len() < listed.len();
                if name == option {
                    return Some((means, has_value));
                }
                let start = name.strip_suffix('*');
                if start.is_some_and(|start| option.starts_with(start)) {
                    starts = starts.or(Some((means, has_value)));
                }
            }
        }
        starts
    }
}

/// The kind of [`Means::Only`] for what kind of target runs: `--lib`.
pub(super) const TARGET: &str = "target";
/// And for a file or folder, as one without an option: `-s tests`.
pub(super) const PATH: &str = "path";
/// And for the environment that all tests run in: `-e py312`.
pub(super) const ENVIRONMENT: &str = "environment";

/// What the option `word` says to `tool`, the program of a run of `runner`.
pub(super) fn meaning(runner: Runner, tool: &str, word: &str) -> Meaning {
    let is_go = matches!(runner, Runner::Go | Runner::GoBuild) && tool != "golangci-lint";
    // `go test --run X` is `go test -run X`.
    let is_long = is_go && word.starts_with("--") && word.len() > 2;
    read(word.get(usize::from(is_long)..).unwrap_or(word), {
        // `-race`, `-only-testing:AppTests`
        let has_letters = !is_go
            && !matches!(
                runner,
                Runner::Xcode
                    | Runner::XcodeBuild
                    | Runner::Maven
                    | Runner::Ctest
                    | Runner::Zig
                    | Runner::Dotnet
                    | Runner::DotnetBuild
            );
        (tables(runner, tool), has_letters)
    })
}

/// What an option of a package manager says, before the name of the script:
/// `pnpm --filter web test`.
pub(super) fn manager_meaning(manager: &str, word: &str) -> Meaning {
    let own = match manager {
        "npm" => &NPM,
        "pnpm" | "bun" => &PNPM,
        _ => &YARN,
    };
    read(word, (&[own, &MANAGER, &COMMON], false))
}

fn read(word: &str, (tables, has_letters): (&[&Table], bool)) -> Meaning {
    let find = |option: &str| tables.iter().find_map(|table| table.find(option));
    let (option, value) = match word.split_once(['=', ':']) {
        Some((option, value)) => (option, Some(value)),
        None => (word, None),
    };
    let meaning = |option: &str, value: Option<&str>, found: (Means, bool)| Meaning {
        option: option.to_string(),
        means: found.0,
        has_next: found.1 && value.is_none(),
        value: value.map(str::to_string),
    };
    if let Some(found) = find(option) {
        return meaning(option, value, found);
    }
    let letters = option.strip_prefix('-').filter(|letters| {
        has_letters && letters.len() > 1 && letters.starts_with(|c: char| c.is_ascii_alphabetic())
    });
    // `-xvs`, `-n4`, `-qk login`: the last one can have a value.
    for (at, letter) in letters.unwrap_or_default().char_indices() {
        let rest = &option[at + 1 + letter.len_utf8()..];
        let option = format!("-{letter}");
        match find(&option) {
            Some((Means::Nothing, false)) if rest.is_empty() => {
                return meaning(&option, None, (Means::Nothing, false));
            }
            Some((Means::Nothing, false)) => {}
            Some(found) if found.1 => {
                let value = Some(rest).filter(|rest| !rest.is_empty()).or(value);
                return meaning(&option, value, found);
            }
            Some(found) if rest.is_empty() => return meaning(&option, value, found),
            _ => break,
        }
    }
    // Whether it has a value is not known either.
    meaning(option, value, (Means::Unknown, true))
}

fn tables(runner: Runner, tool: &str) -> &'static [&'static Table] {
    use Runner as R;
    match tool {
        "nox" => return &[&NOX, &TOX, &COMMON],
        "flutter" => return &[&FLUTTER, &DART, &COMMON],
        "mix" => return &[&MIX, &COMMON],
        "golangci-lint" => return &[&GOLANGCI, &COMMON],
        "make" | "gmake" | "ninja" | "cmake" => return &[&MAKE, &COMMON],
        "lerna" => return &[&LERNA, &COMMON],
        _ => {}
    }
    match runner {
        R::CargoTest | R::Nextest => &[&CARGO_TEST, &CARGO, &COMMON],
        R::CargoBuild => &[&CARGO_BUILD, &CARGO, &COMMON],
        R::Go | R::GoBuild => &[&GO, &COMMON],
        R::Pytest => &[&PYTEST, &COMMON],
        R::Unittest => &[&UNITTEST, &COMMON],
        R::Tox => &[&TOX, &COMMON],
        R::Jest => &[&JEST, &JS, &COMMON],
        R::Mocha => &[&MOCHA, &JS, &COMMON],
        R::Playwright => &[&PLAYWRIGHT, &JS, &COMMON],
        R::Cypress => &[&CYPRESS, &JS, &COMMON],
        R::Ava => &[&AVA, &JS, &COMMON],
        R::Vitest | R::Tap | R::Bun | R::Counted => &[&JS, &COMMON],
        R::Script | R::Yarn => &[&JS, &COMMON],
        R::Deno => &[&DENO, &COMMON],
        R::Rspec => &[&RSPEC, &COMMON],
        R::Minitest => &[&MINITEST, &COMMON],
        R::Phpunit => &[&PHPUNIT, &COMMON],
        R::Swift => &[&SWIFT, &COMMON],
        R::Xcode | R::XcodeBuild => &[&XCODE, &COMMON],
        R::Dotnet | R::DotnetBuild => &[&DOTNET, &COMMON],
        R::Dart => &[&DART, &COMMON],
        R::Zig => &[&ZIG, &COMMON],
        R::Ctest => &[&CTEST, &COMMON],
        R::Bats => &[&BATS, &COMMON],
        R::Prove => &[&PROVE, &COMMON],
        R::Gradle => &[&GRADLE, &COMMON],
        R::Maven => &[&MAVEN, &COMMON],
        R::Turbo => &[&TURBO, &COMMON],
        R::Nx => &[&NX, &COMMON],
        R::Tsc => &[&TSC, &COMMON],
        R::Eslint => &[&ESLINT, &COMMON],
        R::SvelteCheck => &[&SVELTE_CHECK, &COMMON],
        R::Biome => &[&BIOME, &COMMON],
        R::Ruff => &[&RUFF, &COMMON],
        R::Mypy => &[&MYPY, &COMMON],
        R::Pyright => &[&PYRIGHT, &COMMON],
        R::Flake8 => &[&FLAKE8, &COMMON],
        R::Golangci => &[&GOLANGCI, &COMMON],
        R::Build | R::Coverage => &[&BUILD, &COMMON],
    }
}

/// In tools of every kind.
const COMMON: Table = Table {
    nothing: "-v -vv -vvv -q -qq --verbose --quiet --silent --color --colors --no-color \
              --no-colors --no-colour --ci --progress --no-progress --debug",
    ..NONE
};

const NONE: Table = Table {
    only: &[],
    package: "",
    all_packages: "",
    out: "",
    more: "",
    nothing: "",
    other: "",
};

// ── Package managers ────────────────────────────────────────────────

const NPM: Table = Table {
    package: "-w= --workspace=",
    all_packages: "-ws --workspaces",
    ..NONE
};

const PNPM: Table = Table {
    package: "-F= --filter= --filter-prod=",
    all_packages: "-r --recursive recursive",
    other: "-w --workspace-root",
    ..NONE
};

const YARN: Table = Table {
    package: "--include= workspace=",
    all_packages: "workspaces foreach -A --all -R --recursive -W --worktree",
    ..NONE
};

const MANAGER: Table = Table {
    out: "--exclude= --since= --no-private --resume-from= --changed-files-ignore-pattern=",
    nothing: "-s --if-present --bail --no-bail --parallel --stream --aggregate-output -p -i -t \
              --interlaced --topological --topological-dev --sort --no-sort --reverse \
              --report-summary --foreground-scripts --no-fund --no-audit --no-update-notifier \
              --include-workspace-root --shell-emulator -j= --jobs= --workspace-concurrency= \
              --reporter= --loglevel= --prefix= -C= --dir= --cwd=",
    ..NONE
};

const LERNA: Table = Table {
    package: "--scope=",
    out: "--ignore= --since= --no-private --exclude-dependents",
    nothing: "--stream --parallel --no-bail --no-prefix --sort --no-sort --skip-nx-cache \
              --concurrency= --npm-client= --loglevel=",
    ..NONE
};

// ── Rust and Go ─────────────────────────────────────────────────────

const CARGO: Table = Table {
    package: "-p= --package=",
    all_packages: "--workspace --all",
    out: "--exclude= --no-deps -A=",
    more: "-D= -W= --fail-on-warnings",
    nothing: "--no-fail-fast --fail-fast --locked --offline --frozen --keep-going \
              --ignore-rust-version --future-incompat-report --timings --fix --allow-dirty \
              --allow-staged --allow-no-vcs --broken-code -j= --jobs= --message-format= \
              --target-dir= --manifest-path= -m= --lockfile-path= -C=",
    other: "--release -r --all-features --no-default-features --features= -F= --profile= \
            --target= --config= -Z= --edition=",
    ..NONE
};

const CARGO_TEST: Table = Table {
    only: &[
        (
            TARGET,
            "--lib --bins --bin= --tests --test= --examples --example= --doc",
        ),
        ("expression", "-E= --filter-expr= --filterset="),
    ],
    out: "--skip= --partition=",
    more: "--include-ignored --fail-under= --fail-under-lines= --fail-under-functions= \
           --fail-under-regions= --fail-uncovered-lines=",
    nothing: "--nocapture --no-capture --show-output --report-time --shuffle --nff --ff \
              --hide-progress-bar --cargo-quiet --no-clean --no-report --skip-clean --open \
              --html --text --lcov --json --cobertura --summary-only --test-threads= --format= \
              --shuffle-seed= --max-fail= --retries= --status-level= --final-status-level= \
              --failure-output= --success-output= --show-progress= --no-tests= --build-jobs= \
              --cargo-message-format= --output-path= --output-dir= --out= --engine= --timeout= \
              --ignore-filename-regex=",
    other: "--benches --all-targets --exact --ignored --run-ignored= -P= --cargo-profile= --bench=",
    ..NONE
};

/// Without one of its targets it builds the library and the programs.
const CARGO_BUILD: Table = Table {
    only: &[(TARGET, "--lib --bins --bin=")],
    more: "--all-targets --tests --examples --benches --test= --example= --bench=",
    ..NONE
};

const GO: Table = Table {
    only: &[("name", "-run=")],
    out: "-skip= -short",
    more: "-race -msan -asan",
    nothing: "-json -failfast -fullpath -cover -benchmem -a -x -work -trimpath -buildvcs \
              -artifacts -count= -timeout= -parallel= -p= -shuffle= -covermode= -coverprofile= \
              -coverpkg= -outputdir= -benchtime= -blockprofile= -blockprofilerate= -cpuprofile= \
              -memprofile= -memprofilerate= -mutexprofile= -mutexprofilefraction= -trace= -C= -o= \
              -pkgdir= -modcacherw -format= -f= -junitfile= -jsonfile= -max-fails= -rerun-fails \
              -hide-summary= -no-summary= -post-run-command=",
    other: "-tags= -mod= -modfile= -overlay= -vet= -bench= -cpu= -exec= -toolexec= -buildmode= \
            -compiler= -gcflags= -ldflags= -asmflags= -gccgoflags= -linkshared -pgo= -fuzz= \
            -checks= -tests=",
    ..NONE
};

const GOLANGCI: Table = Table {
    only: &[("linter", "--enable-only=")],
    out: "--new --new-from-rev= --new-from-patch= --new-from-merge-base= -D= --disable= \
          --disable-all --skip-dirs= --skip-files= --exclude= --fast --fast-only",
    more: "-E= --enable= --enable-all --whole-files",
    nothing: "--fix --allow-parallel-runners --allow-serial-runners --show-stats --timeout= \
              --out-format= --output.* -j= --concurrency= --max-issues-per-linter= \
              --max-same-issues= --uniq-by-line= --path-prefix= --path-mode= --print-*",
    other: "-c= --config= --no-config --build-tags= --go= -p= --presets= --default= --tests= \
            --modules-download-mode=",
    ..NONE
};

// ── Python ──────────────────────────────────────────────────────────

const PYTEST: Table = Table {
    only: &[("name", "-k="), ("mark", "-m=")],
    out: "--ignore= --ignore-glob= --deselect= --lf --last-failed --sw --stepwise --sw-skip \
          --stepwise-skip --testmon --picked --splits= --group= --shard-id= --num-shards=",
    more: "--strict --strict-markers --strict-config --runxfail --runslow --run-slow \
           --doctest-modules --doctest-glob= --max-warnings= --cov= --cov-fail-under= --cov-branch",
    nothing: "-x --exitfirst -s -l --showlocals --no-showlocals --no-header --no-summary \
              --disable-warnings --disable-pytest-warnings --no-cov --no-cov-on-fail --cov-append \
              --cache-clear --ff --failed-first --nf --new-first --full-trace --setup-show \
              --trace-config --forked --xfail-tb --force-short-summary --no-fold-skipped --pdb \
              --self-contained-html --continue-on-collection-errors --json-report --reuse-db \
              --create-db --no-migrations --nomigrations --random-order --maxfail= --tb= \
              --capture= --show-capture= -r= --report-chars= --durations= --durations-min= \
              --verbosity= --code-highlight= -n= --numprocesses= --dist= --maxprocesses= \
              --max-worker-restart= --basetemp= --rootdir= --junitxml= --junit-xml= --html= \
              --json-report-file= --cov-report= --cov-context= --log-* --timeout= \
              --timeout-method= --reruns= --reruns-delay= -p= --randomly-seed= \
              --random-order-seed= --count= --lfnf= --last-failed-no-failures= --pdbcls=",
    other: "-c= --config-file= -o= --override-ini= -W= --pythonwarnings= --import-mode= \
            --confcutdir= --noconftest --pyargs --assert= --snapshot-update --inline-snapshot= \
            --ds= --dc= --asyncio-mode= --anyio-mode= --browser= --headed --benchmark-only \
            --benchmark-skip --setup-only --disable-plugin-autoload",
    ..NONE
};

const UNITTEST: Table = Table {
    only: &[
        ("name", "-k="),
        ("tag", "--tag="),
        (PATH, "-s= --start-directory="),
    ],
    out: "--exclude-tag=",
    nothing: "-f --failfast -c --catch -b --buffer --locals --keepdb --noinput --no-input \
              --debug-mode --reverse --shuffle --timing --traceback --pdb --parallel \
              --durations= -t= --top-level-directory= --verbosity=",
    other: "--settings= --testrunner= -p= --pattern=",
    ..NONE
};

const TOX: Table = Table {
    only: &[
        (ENVIRONMENT, "-e= -s= --session= --sessions= --env="),
        ("tag", "-k= -m= -t= --tags= --keywords="),
    ],
    nothing: "-r -R --recreate --skip-missing-interpreters --skip-pkg-install --develop \
              --stop-on-first-error --no-error-on-missing-interpreters \
              --reuse-existing-virtualenvs -p= --parallel= --result-json= --workdir=",
    other: "-c= --conf= --notest -f= --noxfile=",
    ..NONE
};

const NOX: Table = Table {
    only: &[(ENVIRONMENT, "-p= --python= --pythons=")],
    ..NONE
};

const RUFF: Table = Table {
    only: &[("rule", "--select=")],
    out: "--ignore= --extend-ignore= --exclude= --extend-exclude= --per-file-ignores= \
          --extend-per-file-ignores=",
    more: "--extend-select= --preview",
    nothing: "--fix --no-fix --unsafe-fixes --no-unsafe-fixes --show-fixes --no-show-fixes --diff \
              --fix-only -n --no-cache --statistics --show-files --show-source \
              --exit-non-zero-on-fix --respect-gitignore --force-exclude -s --output-format= \
              --output-file= -o= --cache-dir=",
    other: "--config= --target-version= --isolated --ignore-noqa --no-preview --fixable= \
            --unfixable= --stdin-filename= --line-length= --extension=",
    ..NONE
};

const MYPY: Table = Table {
    only: &[("module", "-m= --module= -p= --package=")],
    out: "--exclude= --exclude-gitignore --disable-error-code= --allow-* \
          --ignore-missing-imports --untyped-calls-exclude= --deprecated-calls-exclude=",
    more: "--strict --strict-* --disallow-* --warn-* --check-untyped-defs --extra-checks \
           --no-implicit-reexport --no-implicit-optional --enable-error-code=",
    nothing: "--pretty --no-pretty --no-color-output --no-error-summary --show-* --hide-* \
              --install-types --non-interactive --no-incremental --sqlite-cache --skip-* --tb \
              --raise-exceptions --explicit-package-bases --namespace-packages \
              --cache-fine-grained --no-fixed-format-cache -O= --output= --cache-dir= -n= \
              --num-workers= --junit-xml= --junit-format= --html-report= --txt-report= \
              --xml-report= --python-executable=",
    other: "--config-file= --python-version= --platform= --follow-imports= \
            --follow-untyped-imports --no-site-packages --always-true= --always-false= \
            --no-strict-optional --implicit-optional -c= --no-namespace-packages",
    ..NONE
};

const PYRIGHT: Table = Table {
    more: "--warnings",
    nothing: "--outputjson --stats --dependencies --pythonpath= -v= --venvpath= --venv-path= -t= \
              --typeshedpath= --typeshed-path= --threads=",
    other: "-p= --project= --pythonversion= --pythonplatform= --level= --skipunannotated \
            --verifytypes= --ignoreexternal --createstub=",
    ..NONE
};

const FLAKE8: Table = Table {
    only: &[("rule", "--select=")],
    out: "--ignore= --extend-ignore= --exclude= --extend-exclude= --filename= --per-file-ignores=",
    more: "--extend-select= --max-complexity= --max-line-length= --max-doc-length=",
    nothing: "--count --statistics --show-source --no-show-source --benchmark --tee --format= \
              --output-file= -j= --jobs=",
    other: "--config= --append-config= --isolated --disable-noqa --stdin-display-name=",
    ..NONE
};

// ── JavaScript ──────────────────────────────────────────────────────

/// Of Vitest, Jest, `node --test`, Bun and others: a script of the package
/// (`npm test -- -t login`) can start any of them.
const JS: Table = Table {
    only: &[
        (
            "name",
            "-t= --testNamePattern= --test-name-pattern= -g= --grep= --fgrep= --match= -m=",
        ),
        ("project", "--project= --projects= --selectProjects="),
        (
            PATH,
            "--testPathPattern= --testPathPatterns= --spec= --dir=",
        ),
        ("tag", "--tagsFilter="),
    ],
    out: "--changed --changedSince= --onlyChanged --only-changed --onlyFailures --lastFailed \
          --last-failed --lastCommit --shard= --exclude= --ignore= \
          --grep-invert= --invert --testPathIgnorePatterns= --ignoreProjects= \
          --test-skip-pattern= --test-only --only --todo --path-ignore-patterns= --test-shard= \
          --testMatch= --testRegex= --roots= --filter= --include=",
    more: "--coverage --code-coverage --collectCoverage --coverage.enabled \
           --coverage.thresholds* --typecheck --typecheck.enabled --forbid-only --strictTags \
           --errorOnDeprecated --detectAsyncLeaks --experimental-test-coverage \
           --test-coverage-lines= --test-coverage-branches= --test-coverage-functions= \
           --max-warnings=",
    nothing: "--run -i --runInBand --forceExit --detectOpenHandles --logHeapUsage --cache \
              --no-cache --watchAll --no-watch --watch --fileParallelism --no-file-parallelism \
              --isolate --no-isolate --passWithNoTests --pass-with-no-tests --no-coverage \
              --hideSkippedTests --printConsoleTrace --disableConsoleIntercept \
              --disable-console-intercept --clearScreen --globals --json --noStackTrace \
              --useStderr --watchman --no-watchman --showSeed --exit --bail --fail-fast \
              --no-threads --threads --single-thread --expandSnapshotDiff --runTestsByPath \
              --test-force-exit --only-failures --dots --smol --concurrent --randomize \
              --no-warnings --enable-source-maps --coverage.* --sequence.* --poolOptions.* \
              --diff.* --expect.* --retry.* --reporter= --reporters= --outputFile= \
              --outputFile.*= --maxWorkers= --minWorkers= --workers= --maxConcurrency= \
              --max-concurrency= --test-concurrency= --test-reporter= \
              --test-reporter-destination= --test-timeout= --test-isolation= --testTimeout= \
              --hookTimeout= --teardownTimeout= --timeout= --retry= --retries= --repeats= --pool= \
              --seed= --rerun-each= --output= --coverageDirectory= --coverageReporters= \
              --coverageProvider= --coverage-reporter= --coverage-dir= --reporter-outfile= \
              --slowTestThreshold= --logLevel= --loglevel= --prefix= -C= --cwd= --root= --rootDir= \
              --test --findRelatedTests",
    other: "-u --update --updateSnapshot --update-snapshots --test-update-snapshots -c= --config= \
            --configFile= --environment= --env= --env-file= --mode= --browser= --browsers= \
            --tsconfig= --testEnvironment= --import= --loader= -r= --require= --preload= \
            --conditions= --setupFilesAfterEnv= --globalSetup=",
    ..NONE
};

const JEST: Table = Table {
    out: "-o -f",
    nothing: "-b -e -w=",
    ..NONE
};

const MOCHA: Table = Table {
    only: &[("name", "-f=")],
    out: "-i",
    more: "--recursive --forbid-pending",
    nothing: "-b -c -p --parallel --diff --inline-diffs --full-trace --check-leaks --delay \
              --allow-uncaught -R= -t= -s= --slow= -j= --jobs= -O= --reporter-option= \
              --reporter-options=",
    ..NONE
};

const PLAYWRIGHT: Table = Table {
    out: "-G= --test-list= --test-list-invert=",
    more: "--fail-on-flaky-tests",
    nothing: "-x --headed --fully-parallel --shuffle -j= --repeat-each= --max-failures= \
              --global-timeout= --trace= --video= --ui-port= --ui-host=",
    ..NONE
};

const CYPRESS: Table = Table {
    only: &[(PATH, "-s=")],
    out: "--parallel",
    nothing: "--headed --headless --record --no-exit --no-runner-ui --runner-ui -r= -o= \
              --reporter-options= -k= --key= --group= --ci-build-id= -t= --tag= -p= --port= -P= \
              --project= --auto-cancel-after-failures=",
    other: "-b= -e= --component --e2e",
    ..NONE
};

const AVA: Table = Table {
    nothing: "-s --serial -t --tap --no-worker-threads -T= -c= --concurrency=",
    ..NONE
};

const DENO: Table = Table {
    only: &[("name", "--filter=")],
    out: "--ignore=",
    more: "--doc --check",
    nothing: "-A --allow-* -R -W -N -E -S --unstable* --parallel --no-prompt --trace-leaks \
              --trace-ops --cached-only --no-lock --frozen --permit-no-files --clean --shuffle \
              --fail-fast --coverage --reporter= --junit-path= --cwd=",
    other: "-c= --config= --import-map= --no-check --node-modules-dir --env-file",
    ..NONE
};

const TURBO: Table = Table {
    package: "-F= --filter= --scope=",
    out: "--affected --since= --ignore= --only",
    nothing: "--force --no-cache --no-daemon --daemon --summarize --remote-only --parallel \
              --no-update-notifier --skip-infer --continue --cache= --concurrency= \
              --output-logs= --log-order= --log-prefix= --ui= --cache-dir= --env-mode= --token= \
              --team= --api= --profile= --trace= --verbosity= --cwd=",
    ..NONE
};

const NX: Table = Table {
    package: "-p= --projects= --project=",
    out: "--exclude= --base= --head= --files= --uncommitted --untracked",
    more: "--all",
    nothing: "--skip-nx-cache --skipNxCache --nx-bail --nxBail --no-cloud --no-tui --tui= \
              --parallel= --maxParallel= --output-style= --outputStyle= --runner=",
    other: "-c= --configuration= -t= --target= --targets= --args=",
    ..NONE
};

const TSC: Table = Table {
    more: "--strict --strict* --noUnused* --noImplicit* --noUnchecked* --noFallthrough* \
           --exactOptionalPropertyTypes",
    nothing: "--noEmit --pretty --incremental --noErrorTruncation --diagnostics \
              --extendedDiagnostics --listFiles --traceResolution --explainFiles \
              --preserveWatchOutput --emitDeclarationOnly --declaration --force -f --outDir= \
              --tsBuildInfoFile= --generateTrace= --locale=",
    other: "-b --build --skipLibCheck -p= --project= --lib= -t= --target= -m= --module= --types= \
            --jsx= --moduleResolution=",
    ..NONE
};

const ESLINT: Table = Table {
    out: "--ignore-pattern= --ignore-path= --quiet",
    more: "--max-warnings= --report-unused-* --no-inline-config --no-ignore",
    nothing: "--fix --fix-dry-run --cache --no-cache --no-error-on-unmatched-pattern \
              --pass-on-no-patterns --no-warn-ignored --stats --exit-on-fatal-error --fix-type= \
              --cache-location= --cache-file= --cache-strategy= -f= --format= -o= --output-file= \
              --concurrency=",
    other: "-c= --config= --no-eslintrc --no-config-lookup --ext= --rule= --rulesdir= --plugin= \
            --parser= --parser-options= --env= --global= --flag= --suppress-* \
            --suppressions-location= --resolve-plugins-relative-to=",
    ..NONE
};

const SVELTE_CHECK: Table = Table {
    out: "--ignore=",
    more: "--fail-on-warnings",
    nothing: "--preserveWatchOutput --output= --workspace=",
    other: "--no-tsconfig --tsgo --incremental --tsconfig= --threshold= --compiler-warnings= \
            --diagnostic-sources=",
    ..NONE
};

const BIOME: Table = Table {
    only: &[("rule", "--only=")],
    out: "--skip= --changed --staged --since=",
    more: "--error-on-warnings",
    nothing: "--write --fix --apply --apply-unsafe --unsafe --no-errors-on-unmatched \
              --use-server --max-diagnostics= --reporter= --colors= --log-level= --log-kind= \
              --files-max-size=",
    other: "--diagnostic-level= --config-path= --stdin-file-path=",
    ..NONE
};

const BUILD: Table = Table {
    nothing: "--clearScreen --emptyOutDir -l= --logLevel= --outDir= --sourcemap",
    ..NONE
};

// ── Ruby, PHP, Elixir ───────────────────────────────────────────────

const RSPEC: Table = Table {
    only: &[
        ("name", "-e= --example= -E= --example-matches="),
        ("tag", "-t= --tag="),
        ("pattern", "-P= --pattern="),
    ],
    out: "--exclude-pattern= --only-failures -n --next-failure",
    nothing: "-b --backtrace -c --force-color --force-colour -w --warnings --fail-fast \
              --no-fail-fast -p --profile --no-profile -X --drb --no-drb -f= --format= -o= \
              --out= --seed= --order= --deprecation-out= -I= --drb-port=",
    other: "-r= --require= -O= --options= --bisect --failure-exit-code= --error-exit-code=",
    ..NONE
};

const MINITEST: Table = Table {
    only: &[("name", "-n= --name= -i= --include=")],
    out: "--exclude= -x=",
    nothing: "-f --fail-fast -b --backtrace -d --defer-output -c -p --pride --show-skips \
              --no-plugins -w --warnings -s= --seed= -j= --jobs=",
    other: "-e= --environment=",
    ..NONE
};

const PHPUNIT: Table = Table {
    only: &[
        ("name", "--filter= --run-test-id="),
        ("suite", "--testsuite="),
        ("group", "--group="),
        ("covers", "--covers= --uses="),
    ],
    out: "--exclude-filter= --exclude-testsuite= --exclude-group= --dirty --todos --shard= \
          --only-impacted --impacted-by= --impacted-by-file=",
    more: "--coverage --min= --strict-* --require-coverage-contribution --disallow-test-output \
           --enforce-time-limit --fail-on-* --type-coverage --all",
    nothing: "--testdox --testdox-summary --stop-on-* --display-* --no-results --no-output \
              --no-logging --no-coverage --process-isolation --compact --teamcity --stderr \
              --reverse-list --reverse-order --random-order --resolve-dependencies \
              --ignore-dependencies --cache-result --do-not-cache-result --profile --bail -p \
              --parallel --recreate-databases --coverage-text --branch-coverage --path-coverage \
              --processes= --columns= --order-by= --random-seed= --random-order-seed= \
              --cache-directory= --log-*= --coverage-*= --testdox-html= --testdox-text=",
    other: "-c= --configuration= --bootstrap= -d= --include-path= --extension= --use-baseline= \
            --test-suffix= --no-configuration --no-extensions --env= --do-not-fail-on-*",
    ..NONE
};

const MIX: Table = Table {
    only: &[("tag", "--only=")],
    out: "--exclude= --failed --stale --partitions=",
    more: "--include= --warnings-as-errors --cover",
    nothing: "--force --trace --raise --no-compile --no-deps-check --no-archives-check \
              --no-elixir-version-check --preload-modules --listen-on-stdin --seed= --slowest= \
              --slowest-modules= --timeout= --max-cases= --max-failures= --formatter= \
              --profile-require= --export-coverage=",
    ..NONE
};

// ── Swift, .NET, Dart, Zig, C, shell ────────────────────────────────

const SWIFT: Table = Table {
    only: &[("name", "--filter= -s= --specifier=")],
    out: "--skip= --disable-xctest --disable-swift-testing",
    more: "--sanitize=",
    nothing: "--parallel --no-parallel --skip-build --skip-update --enable-code-coverage \
              --disable-code-coverage --enable-xctest --enable-swift-testing --disable-sandbox \
              --disable-automatic-resolution --force-resolved-versions --very-verbose --vv \
              --num-workers= --package-path= --build-path= --scratch-path= --cache-path= -j= \
              --jobs= --xunit-output= --attachments-path= --event-stream-output-path=",
    other: "-c= --configuration= --triple= --swift-sdk= --arch= --traits= --build-system= \
            --product= --target= -Xswiftc= -Xcc= -Xlinker= -Xcxx=",
    ..NONE
};

const XCODE: Table = Table {
    only: &[
        ("name", "-only-testing="),
        ("configuration", "-only-test-configuration="),
    ],
    out: "-skip-testing= -skip-test-configuration=",
    more: "-enableThreadSanitizer= -enableAddressSanitizer= -enableUndefinedBehaviorSanitizer=",
    nothing: "-quiet -verbose -json -retry-tests-on-failure -allowProvisioningUpdates \
              -allowProvisioningDeviceRegistration -skipPackagePluginValidation \
              -skipMacroValidation -skipPackageUpdates -parallelizeTargets \
              -onlyUsePackageVersionsFromResolvedFile -disableAutomaticPackageResolution \
              -hideShellScriptEnvironment -showBuildTimingSummary -resultBundlePath= \
              -resultStreamPath= -derivedDataPath= -clonedSourcePackagesDirPath= \
              -packageCachePath= -parallel-testing-enabled= -parallel-testing-worker-count= \
              -maximum-parallel-testing-workers= \
              -maximum-concurrent-test-simulator-destinations= -test-iterations= \
              -enableCodeCoverage= -jobs= -destination-timeout= -collect-test-diagnostics= \
              -test-timeouts-enabled=",
    other: "-scheme= -project= -workspace= -testPlan= -configuration= -sdk= -arch= -target= \
            -xctestrun= -xcconfig= -destination= -toolchain= -alltargets",
    ..NONE
};

const DOTNET: Table = Table {
    only: &[("name", "--filter=")],
    nothing: "--no-build --no-restore --nologo --interactive --disable-build-servers --blame \
              --blame-crash --blame-crash-collect-always --blame-hang --blame-hang-timeout= \
              --blame-hang-dump-type= --blame-crash-dump-type= -l= --logger= --collect= \
              --results-directory= -o= --output= --artifacts-path= -d= --diag= -v= --verbosity= \
              -m -maxcpucount --tl --test-adapter-path= -clp",
    other: "-c= --configuration= -f= --framework= -r= --runtime= -a= --arch= --os= -s= \
            --settings= -p= --property= -e= --environment= -warnaserror --use-current-runtime",
    ..NONE
};

const DART: Table = Table {
    only: &[
        ("name", "-n= --name= -N= --plain-name="),
        ("tag", "-t= --tag= --tags="),
    ],
    out: "-x= --exclude-tag= --exclude-tags= --total-shards= --shard-index=",
    more: "--run-skipped",
    nothing: "--ignore-timeouts --chain-stack-traces --no-chain-stack-traces --no-retry \
              --fail-fast --pub --no-pub --machine --verbose-trace --js-trace --offline \
              --branch-coverage --track-widget-creation -r= --reporter= --file-reporter= -j= \
              --concurrency= --timeout= --suite-load-timeout= --test-randomize-ordering-seed= \
              --coverage= --coverage-path= --coverage-package=",
    other: "-p= --platform= -c= --compiler= -P= --preset= -d= --device-id= --dart-define= \
            --dart-define-from-file= --flavor= --enable-experiment= --web-renderer= \
            --update-goldens --wasm --enable-impeller",
    ..NONE
};

const FLUTTER: Table = Table {
    nothing: "--coverage --merge-coverage",
    ..NONE
};

const ZIG: Table = Table {
    only: &[("name", "--test-filter= -Dtest-filter=")],
    nothing: "-fincremental -fno-incremental --summary= -j* --cache-dir= --global-cache-dir=",
    other: "-D*",
    ..NONE
};

const CTEST: Table = Table {
    only: &[
        ("name", "-R= --tests-regex="),
        ("label", "-L= --label-regex="),
        ("number", "-I= --tests-information="),
    ],
    out: "-E= --exclude-regex= -LE= --label-exclude= -FA= -FS= -FC= --rerun-failed",
    nothing: "-V -VV --extra-verbose -Q -F --output-on-failure --stop-on-failure \
              --schedule-random --no-label-summary --no-subproject-summary \
              --no-compress-output -j= -j* --parallel= --timeout= --test-dir= --repeat= \
              --repeat-until-fail= -O= --output-log= --output-junit= --max-width= --no-tests= \
              --test-load= --test-output-size-passed= --test-output-size-failed=",
    other: "-C= --build-config= --preset= -U --union",
    ..NONE
};

const BATS: Table = Table {
    only: &[("name", "-f= --filter="), ("tag", "--filter-tags=")],
    out: "--filter-status= --negative-filter=",
    more: "-r --recursive",
    nothing: "-t --tap -p --pretty -T --timing -x --trace --print-output-on-failure \
              --show-output-of-passing-tests --no-tempdir-cleanup --verbose-run \
              --no-parallelize-across-files --no-parallelize-within-files -j= --jobs= -F= \
              --formatter= --report-formatter= -o= --output= --gather-test-outputs-in=",
    ..NONE
};

const PROVE: Table = Table {
    more: "-r --recurse",
    nothing: "-l --lib -b --blib -f -o -s --shuffle -m --merge -Q --timer --comments --directives \
              --failures --normalize --count --nocount --trap --parse -j= --jobs= -I= --harness= \
              --formatter= -a= --archive=",
    other: "--state= -e= --exec= --ext= --source= --rules= -P=",
    ..NONE
};

const MAKE: Table = Table {
    nothing: "-k --keep-going -s -B --always-make -w -i --ignore-errors --trace \
              --no-print-directory --output-on-failure --output-sync -O -j= --jobs= -l= \
              --load-average= -C= --directory= --build= --parallel=",
    ..NONE
};

// ── Java ────────────────────────────────────────────────────────────

const GRADLE: Table = Table {
    only: &[("name", "--tests=")],
    out: "-x= --exclude-task= -a --no-rebuild",
    nothing: "-i --info -d -s --stacktrace -S --full-stacktrace -w --warn --daemon --no-daemon \
              --continue --no-continue --rerun-tasks --rerun --rerun-task --build-cache \
              --no-build-cache --configuration-cache --no-configuration-cache \
              --configure-on-demand --no-configure-on-demand --parallel --no-parallel --offline \
              --scan --no-scan --profile -U --refresh-dependencies --refresh-keys --write-locks \
              --watch-fs --no-watch-fs --problems-report --no-problems-report --foreground \
              --console= --warning-mode= --max-workers= --priority= -p= --project-dir= -g= \
              --gradle-user-home= --project-cache-dir= --configuration-cache-problems= \
              -Dorg.gradle.*",
    other: "-P* -D* -b= --build-file= -c= --settings-file= -I= --init-script= --include-build=",
    ..NONE
};

const MAVEN: Table = Table {
    only: &[
        ("name", "-Dtest= -Dit.test="),
        ("group", "-Dgroups= -Dgroup="),
    ],
    package: "-pl= --projects=",
    out: "-DskipITs -DskipUTs -DexcludedGroups= -rf= --resume-from= -N --non-recursive",
    nothing: "-B --batch-mode -o --offline -U --update-snapshots -e --errors -X -ntp \
              --no-transfer-progress -nsu --no-snapshot-updates -ff --fail-fast -fae \
              --fail-at-end -V --show-version -am --also-make -amd --also-make-dependents -C \
              --strict-checksums -c --lax-checksums -T* --threads= -l= --log-file= \
              -Dstyle.color= -DfailIfNoTests= -Dsurefire.failIfNoSpecifiedTests= \
              -Dsurefire.useFile= -DtrimStackTrace= -Dmaven.repo.local=",
    other: "-P* --activate-profiles= -D* -f= --file= -s= --settings= -gs= --global-settings= -t= \
            --toolchains=",
    ..NONE
};

#[cfg(test)]
mod tests {
    use super::*;
    use Means::*;

    #[test]
    fn what_an_option_says() {
        for (runner, tool, word, means, value, has_next) in [
            (Runner::Pytest, "pytest", "-q", Nothing, None, false),
            (Runner::Pytest, "pytest", "-xvs", Nothing, None, false),
            (Runner::Pytest, "pytest", "-n4", Nothing, Some("4"), false),
            (Runner::Pytest, "pytest", "-n", Nothing, None, true),
            (Runner::Pytest, "pytest", "-rA", Nothing, Some("A"), false),
            (Runner::Pytest, "pytest", "-qk", Only("name"), None, true),
            (Runner::Pytest, "pytest", "--lf", LeavesOut, None, false),
            (
                Runner::Pytest,
                "pytest",
                "--deselect=a.py::b",
                LeavesOut,
                Some("a.py::b"),
                false,
            ),
            // One of the project, or a typo.
            (Runner::Pytest, "pytest", "--smoke", Unknown, None, true),
            (
                Runner::Pytest,
                "pytest",
                "--smoke=1",
                Unknown,
                Some("1"),
                false,
            ),
            // The same letter in several tools.
            (Runner::Vitest, "vitest", "-t", Only("name"), None, true),
            (Runner::Mocha, "mocha", "-t", Nothing, None, true),
            (Runner::Ava, "ava", "-t", Nothing, None, false),
            (Runner::Jest, "jest", "-o", LeavesOut, None, false),
            (Runner::Rspec, "rspec", "-fd", Nothing, Some("d"), false),
            (Runner::CargoTest, "cargo", "-p", Package, None, true),
            (Runner::Go, "go", "-p", Nothing, None, true),
            (Runner::Tox, "tox", "-p", Nothing, None, true),
            (Runner::Tox, "nox", "-p", Only(ENVIRONMENT), None, true),
            // With one dash or two.
            (Runner::Go, "go", "--short", LeavesOut, None, false),
            (Runner::Go, "go", "-race", More, None, false),
            (Runner::Go, "go", "-racy", Unknown, None, true),
            (
                Runner::Xcode,
                "xcodebuild",
                "-only-testing:AppTests/A",
                Only("name"),
                Some("AppTests/A"),
                false,
            ),
            (
                Runner::Maven,
                "mvn",
                "-Dtest=LoginTest",
                Only("name"),
                Some("LoginTest"),
                false,
            ),
            (Runner::Maven, "mvn", "-Dspring=x", Other, Some("x"), false),
            (Runner::Maven, "mvn", "-T4", Nothing, None, false),
            // The name that is listed, before one that only starts so.
            (
                Runner::Gradle,
                "gradlew",
                "-Dorg.gradle.jvmargs=-Xmx2g",
                Nothing,
                Some("-Xmx2g"),
                false,
            ),
            (
                Runner::Phpunit,
                "phpunit",
                "--coverage-text",
                Nothing,
                None,
                false,
            ),
            (
                Runner::Phpunit,
                "phpunit",
                "--coverage-html",
                Nothing,
                None,
                true,
            ),
            // The same tests with another meaning for a check.
            (
                Runner::CargoTest,
                "cargo",
                "--tests",
                Only(TARGET),
                None,
                false,
            ),
            (Runner::CargoBuild, "cargo", "--tests", More, None, false),
        ] {
            let found = meaning(runner, tool, word);
            let (found_value, expected) = (found.value.as_deref(), (means, value, has_next));
            assert_eq!(
                (found.means, found_value, found.has_next),
                expected,
                "{tool} {word}"
            );
        }
        let of = |manager: &str, word: &str| manager_meaning(manager, word).means;
        assert_eq!(of("npm", "-w"), Package);
        assert_eq!(of("pnpm", "-w"), Other);
        assert_eq!(of("pnpm", "-r"), AllPackages);
        assert_eq!(of("yarn", "foreach"), AllPackages);
        assert_eq!(of("npm", "--prefix=web"), Nothing);
    }

    /// An option in two lists of one tool is a mistake in one of them.
    #[test]
    fn no_option_is_listed_twice() {
        let tables: [(&str, &Table); 46] = [
            ("COMMON", &COMMON),
            ("NPM", &NPM),
            ("PNPM", &PNPM),
            ("YARN", &YARN),
            ("MANAGER", &MANAGER),
            ("LERNA", &LERNA),
            ("CARGO", &CARGO),
            ("CARGO_TEST", &CARGO_TEST),
            ("CARGO_BUILD", &CARGO_BUILD),
            ("GO", &GO),
            ("GOLANGCI", &GOLANGCI),
            ("PYTEST", &PYTEST),
            ("UNITTEST", &UNITTEST),
            ("TOX", &TOX),
            ("NOX", &NOX),
            ("RUFF", &RUFF),
            ("MYPY", &MYPY),
            ("PYRIGHT", &PYRIGHT),
            ("FLAKE8", &FLAKE8),
            ("JS", &JS),
            ("JEST", &JEST),
            ("MOCHA", &MOCHA),
            ("PLAYWRIGHT", &PLAYWRIGHT),
            ("CYPRESS", &CYPRESS),
            ("AVA", &AVA),
            ("DENO", &DENO),
            ("TURBO", &TURBO),
            ("NX", &NX),
            ("TSC", &TSC),
            ("ESLINT", &ESLINT),
            ("SVELTE_CHECK", &SVELTE_CHECK),
            ("BIOME", &BIOME),
            ("BUILD", &BUILD),
            ("RSPEC", &RSPEC),
            ("MINITEST", &MINITEST),
            ("PHPUNIT", &PHPUNIT),
            ("MIX", &MIX),
            ("SWIFT", &SWIFT),
            ("XCODE", &XCODE),
            ("DOTNET", &DOTNET),
            ("DART", &DART),
            ("FLUTTER", &FLUTTER),
            ("ZIG", &ZIG),
            ("CTEST", &CTEST),
            ("BATS", &BATS),
            ("PROVE", &PROVE),
        ];
        for (name, table) in
            tables
                .into_iter()
                .chain([("MAKE", &MAKE), ("GRADLE", &GRADLE), ("MAVEN", &MAVEN)])
        {
            let only = table.only.iter().map(|(_, list)| *list);
            let lists = only.chain([
                table.package,
                table.all_packages,
                table.out,
                table.more,
                table.nothing,
                table.other,
            ]);
            let mut seen = std::collections::HashSet::new();
            for word in lists.flat_map(str::split_ascii_whitespace) {
                let option = word.trim_end_matches('=');
                assert!(seen.insert(option), "{name}: {option}");
            }
        }
    }
}
