//! What the options of a test tool say about which tests run, for
//! [`super::review_scope`].
//!
//! `pytest -q` runs the tests that `pytest` does, `pytest --lf` only those
//! that failed, and `pytest --runslow` more. `pytest --timeout=60` runs the
//! same ones, and one that failed can pass for that. An option that is not
//! listed here is not known. It can be one of the project (`pytest
//! --smoke`), so a run with it is not taken for one without.
//!
//! The lists are from what each tool prints for `--help` or has in its
//! documentation (December 2026). What starts a tool has options too: those
//! are in [`super::review_launchers`].

use super::test_output::Runner;
use Means::{
    AllPackages, LeavesOut, Less, More, Nothing, Only, Other, Package, Sets, Setting, Unknown, With,
};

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
    /// `--include-ignored`, `--coverage`, `--repeat-each=5`.
    More,
    /// Some that fail without it can pass: `--retries=3`, one at a time.
    Less,
    /// The same tests run, and what comes of them can depend on it:
    /// `--timeout=60`, `--workers=4`, `--rootdir=web`.
    Setting,
    /// The same tests run, and find the same: `--verbose`. Only for how the
    /// result is shown, how the tests are built, and when to stop.
    Nothing,
    /// Not the same run as without it: `--release`.
    Other,
    /// The version of this that they run with: `--python=3.9`.
    With(&'static str),
    /// A package that they run with: `-p node@18`, `--with django==5`.
    Needs,
    /// A variable that is set for them: `--env TZ=UTC`.
    Sets,
    /// What comes next is the program that runs: `python -m pytest`.
    Program,
    /// Its value is what a shell runs: `nix-shell --run 'make test'`.
    Text,
    /// Not listed.
    Unknown,
}

/// An option of a command.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Meaning {
    pub option: String,
    pub means: Means,
    /// The letters before it in the same word, when one is a
    /// [`Means::Setting`]: `-I` in `-Im pytest`.
    pub after: Option<String>,
    /// The one in the same word: `--filter=web`, `-n4`.
    pub value: Option<String>,
    /// The next word is its value.
    pub has_next: bool,
}

impl Meaning {
    pub fn new(option: impl Into<String>, means: Means) -> Self {
        Self {
            option: option.into(),
            means,
            after: None,
            value: None,
            has_next: false,
        }
    }

    /// See [`Means::With`].
    pub fn with(name: &'static str, value: &str) -> Self {
        Self {
            value: Some(value.to_string()),
            ..Self::new(name, With(name))
        }
    }
}

/// The options of a tool, by what they say. One that ends with `=` has a
/// value; what is written after that is for this value alone. `*` at the end
/// stands for any.
pub(super) type Table = &'static [(Means, &'static str)];

/// What `option` says in `table`, and whether it has a value. `value`: the
/// one that it has, as far as that is known.
fn find(table: Table, option: &str, value: Option<&str>) -> Option<(Means, bool)> {
    /// How well a listed text fits one.
    fn fit(listed: &str, text: &str) -> u8 {
        match listed.strip_suffix('*') {
            _ if listed == text => 2,
            Some(start) if text.starts_with(start) => 1,
            _ => 0,
        }
    }
    let mut best = ((0, 0), None);
    // Most lists do not have it, and it takes longer to read them.
    let can_have = |list: &str| list.contains(option) || list.contains('*');
    for (means, list) in table.iter().filter(|(_, list)| can_have(list)) {
        for listed in list.split_ascii_whitespace() {
            let (name, of_value) = match listed.split_once('=') {
                Some((name, of_value)) => (name, Some(of_value)),
                None => (listed, None),
            };
            let of_name = fit(name, option);
            let of_value_fit = match of_value {
                None | Some("") => 1,
                Some(of_value) => match value.map_or(0, |value| fit(of_value, value)) {
                    0 => continue,
                    fits => fits + 1,
                },
            };
            if of_name > 0 && (of_name, of_value_fit) > best.0 {
                best = ((of_name, of_value_fit), Some((*means, of_value.is_some())));
            }
        }
    }
    best.1
}

/// The kind of [`Means::Only`] for what kind of target runs: `--lib`.
pub(super) const TARGET: &str = "target";
/// And for a file or folder, as one without an option: `-s tests`.
pub(super) const PATH: &str = "path";
/// And for the files that another command lists for it.
pub(super) const LISTED: &str = "listed";
/// And for the environment that all tests run in: `-e py312`; also of
/// [`Means::With`]: `conda run -n py312`.
pub(super) const ENVIRONMENT: &str = "environment";
/// And for the rules of a check: they are in place of those that it has
/// without the option.
pub(super) const RULE: &str = "rule";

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
        "npm" => NPM,
        "pnpm" => PNPM,
        "bun" => BUN_RUN,
        "yarn" => YARN,
        "pdm" => PDM,
        "hatch" => HATCH,
        "pipenv" => PIPENV,
        "rye" | "pixi" | "poe" => PIXI,
        _ => COMPOSER,
    };
    read(word, (&[own, MANAGER, COMMON], false))
}

/// What the option `word` says by the first of `tables` that has it.
/// `has_letters`: `-xvs` is `-x -v -s`.
pub(super) fn read(word: &str, (tables, has_letters): (&[Table], bool)) -> Meaning {
    let find = |option: &str, value: Option<&str>| {
        let of_first = |option: &str| tables.iter().find_map(|table| find(table, option, value));
        // `--test-name-pattern` is `--testNamePattern` to Jest and Vitest.
        of_first(option).or_else(|| of_first(&in_camel_case(option)?))
    };
    let (option, value) = match word.split_once(['=', ':']) {
        Some((option, value)) => (option, Some(value)),
        None => (word, None),
    };
    let meaning = |option: &str, value: Option<&str>, found: (Means, bool)| Meaning {
        value: value.map(str::to_string),
        has_next: found.1 && value.is_none(),
        ..Meaning::new(option, found.0)
    };
    // `--isolate=false` is `--no-isolate`, and `--coverage=false` nothing.
    if let (Some(name), Some("false")) = (option.strip_prefix("--"), value) {
        let off = format!("--no-{name}");
        if let Some((means, _)) = find(&off, None) {
            return Meaning::new(off, means);
        }
        if find(option, None).is_some_and(|(_, has_value)| !has_value) {
            return Meaning::new(option, Nothing);
        }
    }
    if let Some(found) = find(option, value) {
        return meaning(option, value, found);
    }
    let letters = option.strip_prefix('-').filter(|letters| {
        has_letters && letters.len() > 1 && letters.starts_with(|c: char| c.is_ascii_alphabetic())
    });
    // `-xvs`, `-n4`, `-qk login`: the last one can have a value.
    let mut after = None;
    for (at, letter) in letters.unwrap_or_default().char_indices() {
        let end = at + 1 + letter.len_utf8();
        let rest = &option[end..];
        let one = format!("-{letter}");
        let value = Some(rest).filter(|rest| !rest.is_empty()).or(value);
        let (means, has_value) = match find(&one, value) {
            Some((Nothing, false)) if !rest.is_empty() => continue,
            Some((Setting, false)) if !rest.is_empty() => {
                after = Some(option[..end].to_string());
                continue;
            }
            Some(found) => found,
            None => break,
        };
        if !has_value && !rest.is_empty() {
            break;
        }
        let value = value.filter(|_| has_value || means != Nothing);
        return Meaning {
            after,
            ..meaning(&one, value, (means, has_value))
        };
    }
    // Whether it has a value is not known either.
    meaning(option, value, (Unknown, true))
}

/// `--testNamePattern` for `--test-name-pattern`.
fn in_camel_case(option: &str) -> Option<String> {
    let mut words = option.strip_prefix("--")?.split('-');
    let mut name = format!("--{}", words.next()?);
    let first = name.len();
    for word in words {
        let mut letters = word.chars();
        name.extend(letters.next()?.to_uppercase());
        name.push_str(letters.as_str());
    }
    (name.len() > first).then_some(name)
}

fn tables(runner: Runner, tool: &str) -> &'static [Table] {
    use Runner as R;
    match tool {
        "nox" => return &[NOX, TOX, COMMON],
        "flutter" => return &[FLUTTER, DART, COMMON],
        "mix" => return &[MIX, COMMON],
        "golangci-lint" => return &[GOLANGCI, COMMON],
        "make" | "gmake" | "ninja" | "cmake" => return &[MAKE, COMMON],
        "lerna" => return &[LERNA, COMMON],
        "ginkgo" => return &[GINKGO, COMMON],
        "forge" => return &[FORGE, COMMON],
        _ => {}
    }
    match runner {
        R::CargoTest => &[CARGO_TEST, CARGO, COMMON],
        R::Nextest => &[NEXTEST, CARGO_TEST, CARGO, COMMON],
        R::CargoBuild => &[CARGO_BUILD, CARGO, COMMON],
        R::Go | R::GoBuild => &[GO, COMMON],
        R::Pytest => &[PYTEST, COMMON],
        R::Unittest => &[UNITTEST, COMMON],
        R::Tox => &[TOX, COMMON],
        R::Jest => &[JEST, JS, COMMON],
        R::Bun => &[BUN, JS, COMMON],
        R::Mocha => &[MOCHA, JS, COMMON],
        R::Playwright => &[PLAYWRIGHT, JS, COMMON],
        R::Cypress => &[CYPRESS, JS, COMMON],
        R::Ava => &[AVA, JS, COMMON],
        R::Vitest | R::Tap | R::Counted | R::Script | R::Yarn => &[JS, COMMON],
        R::Deno => &[DENO, COMMON],
        R::Rspec => &[RSPEC, COMMON],
        R::Minitest => &[MINITEST, COMMON],
        R::Phpunit => &[PHPUNIT, COMMON],
        R::Swift => &[SWIFT, COMMON],
        R::Xcode | R::XcodeBuild => &[XCODE, COMMON],
        R::Dotnet | R::DotnetBuild => &[DOTNET, COMMON],
        R::Dart => &[DART, COMMON],
        R::Zig => &[ZIG, COMMON],
        R::Ctest => &[CTEST, COMMON],
        R::Bats => &[BATS, COMMON],
        R::Prove => &[PROVE, COMMON],
        R::Gradle => &[GRADLE, COMMON],
        R::Maven => &[MAVEN, COMMON],
        R::Turbo => &[TURBO, COMMON],
        R::Nx => &[NX, COMMON],
        R::Tsc => &[TSC, COMMON],
        R::Eslint => &[ESLINT, COMMON],
        R::SvelteCheck => &[SVELTE_CHECK, COMMON],
        R::Biome => &[BIOME, COMMON],
        R::Ruff => &[RUFF, COMMON],
        R::Mypy => &[MYPY, COMMON],
        R::Pyright => &[PYRIGHT, COMMON],
        R::Flake8 => &[FLAKE8, COMMON],
        R::Golangci => &[GOLANGCI, COMMON],
        R::Coverage => &[COVERAGE, COMMON],
        R::Build => &[BUILD, COMMON],
    }
}

/// In tools of every kind.
pub(super) const COMMON: Table = &[
    (Setting, "--debug"),
    // `act`
    (Other, "--container-architecture="),
    (
        Nothing,
        "-v -vv -vvv -q -qq --verbose --quiet --silent --color --colors --no-color \
         --no-colors --no-colour --progress --no-progress",
    ),
];

// ── Package managers ────────────────────────────────────────────────

const NPM: Table = &[
    (Package, "-w= --workspace="),
    (AllPackages, "-ws --workspaces"),
];

const PNPM: Table = &[
    (Package, "-F= --filter= --filter-prod="),
    (AllPackages, "-r --recursive recursive"),
    (Other, "-w --workspace-root"),
];

const BUN_RUN: Table = &[
    (Package, "-F= --filter="),
    (AllPackages, "--workspaces"),
    (
        Other,
        "--bun -b --env-file= --preload= -r= --define= --conditions=",
    ),
    (Setting, "--smol"),
    (Nothing, "--elide-lines="),
];

const YARN: Table = &[
    (Package, "--include= workspace="),
    (
        AllPackages,
        "workspaces foreach -A --all -R --recursive -W --worktree",
    ),
    (Other, "-T --top-level"),
];

const MANAGER: Table = &[
    (
        LeavesOut,
        "--exclude= --since= --no-private --resume-from= --changed-files-ignore-pattern=",
    ),
    (
        Setting,
        "--parallel -p -i -t --interlaced --shell-emulator -j= --jobs= \
         --workspace-concurrency=",
    ),
    (
        Nothing,
        "-s --bail --no-bail --stream --aggregate-output -y --yes --topological \
         --topological-dev --sort --no-sort --reverse --report-summary \
         --foreground-scripts --no-fund --no-audit --no-update-notifier --reporter= \
         --loglevel= --prefix= -C= --dir= --cwd=",
    ),
    (Less, "--if-present"),
    (More, "--include-workspace-root"),
];

const LERNA: Table = &[
    (Package, "--scope="),
    (
        LeavesOut,
        "--ignore= --since= --no-private --exclude-dependents",
    ),
    (Setting, "--parallel --concurrency= --npm-client="),
    (
        Nothing,
        "--stream --no-bail --no-prefix --sort --no-sort --skip-nx-cache --loglevel=",
    ),
];

const PDM: Table = &[
    (With(ENVIRONMENT), "--venv="),
    (Sets, "--env="),
    (Setting, "--recreate"),
    (Nothing, "-n --non-interactive --no-cache"),
    (
        Other,
        "-p= --project= --working-dir= --env-file= -c= --config= -k= --skip= -g --global \
         -s --site-packages -I --ignore-python",
    ),
];

const HATCH: Table = &[
    (With(ENVIRONMENT), "-e= --env="),
    (Setting, "--data-dir="),
    (Nothing, "--interactive --no-interactive --cache-dir="),
    (Other, "-p= --project= --config="),
];

const PIPENV: Table = &[
    (With("python"), "--python="),
    (Setting, "--clear --pypi-mirror= --no-site-packages"),
    (Nothing, "--bare"),
    (Other, "--system --site-packages"),
];

/// Also of Rye and Poe.
const PIXI: Table = &[
    (With(ENVIRONMENT), "-e= --environment="),
    (
        Setting,
        "--frozen --locked --no-install --no-lockfile-update --as-is --force-activate",
    ),
    (Nothing, "--no-completions"),
    (
        Other,
        "--manifest-path= --clean-env --pyproject= -C= --directory= -x --executable",
    ),
];

const COMPOSER: Table = &[
    (Setting, "--timeout="),
    (
        Nothing,
        "-n --no-interaction --ansi --no-ansi --no-cache --profile",
    ),
    (
        Other,
        "-d= --working-dir= --dev --no-dev --no-plugins --no-scripts",
    ),
];

// ── Rust and Go ─────────────────────────────────────────────────────

const CARGO: Table = &[
    (Package, "-p= --package="),
    (AllPackages, "--workspace --all"),
    (LeavesOut, "--exclude= --no-deps -A="),
    (More, "-D= -W= --fail-on-warnings"),
    (Setting, "--ignore-rust-version --lockfile-path= -m="),
    (
        Nothing,
        "--no-fail-fast --fail-fast --locked --offline --frozen --keep-going \
         --future-incompat-report --timings --fix --allow-dirty --allow-staged \
         --allow-no-vcs --broken-code -j= --jobs= --message-format= --target-dir= \
         --manifest-path= -C=",
    ),
    (
        Other,
        "--release -r --all-features --no-default-features --features= -F= --profile= \
         --target= --config= -Z= --edition=",
    ),
];

const CARGO_TEST: Table = &[
    (Only(TARGET), "--lib --bins --bin= --tests --test= --doc"),
    (Only("expression"), "-E= --filter-expr= --filterset="),
    (LeavesOut, "--skip= --partition="),
    (
        More,
        "--include-ignored --fail-under= --fail-under-lines= --fail-under-functions= \
         --fail-under-regions= --fail-uncovered-lines= --shuffle --shuffle-seed= \
         --stress-count= --stress-duration=",
    ),
    (Less, "--test-threads=1 --retries="),
    (
        Setting,
        "--nff --ff --test-threads= --no-tests= --engine= --timeout= \
         --ignore-filename-regex=",
    ),
    (
        Nothing,
        "--nocapture --no-capture --show-output --report-time --hide-progress-bar \
         --cargo-quiet --no-clean --no-report --skip-clean --open --html --text --lcov \
         --json --cobertura --summary-only --format= --max-fail= --retries=0 \
         --status-level= --final-status-level= --failure-output= --success-output= \
         --show-progress= --build-jobs= --cargo-message-format= --output-path= \
         --output-dir= --out=",
    ),
    (
        Other,
        "--benches --all-targets --exact --ignored --run-ignored= -P= --cargo-profile= \
         --bench= --examples --example=",
    ),
];

/// Also in Nextest: one test at a time, for their output not to mix.
const NEXTEST: Table = &[(Less, "--nocapture --no-capture")];

/// Without one of its targets it builds the library and the programs.
const CARGO_BUILD: Table = &[
    (Only(TARGET), "--lib --bins --bin="),
    (
        More,
        "--all-targets --tests --examples --benches --test= --example= --bench=",
    ),
];

const GO: Table = &[
    (Only("name"), "-run="),
    (LeavesOut, "-skip= -short"),
    (More, "-race -msan -asan -count= -shuffle="),
    (Less, "-parallel=1 -p=1 -rerun-fails"),
    (
        Setting,
        "-timeout= -parallel= -p= -max-fails= -trimpath -buildvcs",
    ),
    (
        Nothing,
        "-json -failfast -fullpath -cover -benchmem -a -x -work -artifacts -count=1 \
         -shuffle=off -covermode= -coverprofile= -coverpkg= -outputdir= -benchtime= \
         -blockprofile= -blockprofilerate= -cpuprofile= -memprofile= -memprofilerate= \
         -mutexprofile= -mutexprofilefraction= -trace= -C= -o= -pkgdir= -modcacherw \
         -format= -f= -junitfile= -jsonfile= -hide-summary= -no-summary= \
         -post-run-command=",
    ),
    (
        Other,
        "-tags= -mod= -modfile= -overlay= -vet= -bench= -cpu= -exec= -toolexec= \
         -buildmode= -compiler= -gcflags= -ldflags= -asmflags= -gccgoflags= -linkshared \
         -pgo= -fuzz= -checks= -tests=",
    ),
];

const GINKGO: Table = &[
    (
        Only("name"),
        "--focus= -focus= --focus-file= --label-filter=",
    ),
    (LeavesOut, "--skip= -skip= --skip-file= --skip-package="),
    (
        More,
        "--race -race --cover --fail-on-pending --until-it-fails --repeat= --randomize-all \
         --seed= -r",
    ),
    (Less, "--flake-attempts="),
    (Setting, "-p --procs= --timeout="),
    (Nothing, "--keep-going --fail-fast --trace --junit-report="),
    (Other, "--tags="),
];

const GOLANGCI: Table = &[
    (Only(RULE), "--enable-only="),
    (
        LeavesOut,
        "--new --new-from-rev= --new-from-patch= --new-from-merge-base= -D= --disable= \
         --disable-all --skip-dirs= --skip-files= --exclude= --fast --fast-only",
    ),
    (More, "-E= --enable= --enable-all --whole-files"),
    (Setting, "--timeout= -j= --concurrency= --path-mode="),
    (
        Nothing,
        "--fix --allow-parallel-runners --allow-serial-runners --show-stats --out-format= \
         --output.* --max-issues-per-linter= --max-same-issues= --uniq-by-line= \
         --path-prefix= --print-*",
    ),
    (
        Other,
        "-c= --config= --no-config --build-tags= --go= -p= --presets= --default= --tests= \
         --modules-download-mode=",
    ),
];

const FORGE: Table = &[
    (
        Only("name"),
        "--match-test= --mt= --match-contract= --mc= --match-path= --mp=",
    ),
    (
        LeavesOut,
        "--no-match-test= --nmt= --no-match-contract= --nmc= --no-match-path= --nmp= \
         --rerun",
    ),
    (More, "--fuzz-runs= --fuzz-seed="),
    (Setting, "--offline -j= --root="),
    (
        Nothing,
        "-vvvv -vvvvv --gas-report --summary --detailed --json",
    ),
];

// ── Python ──────────────────────────────────────────────────────────

const PYTEST: Table = &[
    (Only("name"), "-k="),
    (Only("mark"), "-m="),
    (
        LeavesOut,
        "--ignore= --ignore-glob= --deselect= --lf --last-failed --sw --stepwise --sw-skip \
         --stepwise-skip --testmon --picked --splits= --group= --shard-id= --num-shards=",
    ),
    (
        More,
        "--strict --strict-markers --strict-config --runxfail --runslow --run-slow \
         --doctest-modules --doctest-glob= --max-warnings= --cov= --cov-fail-under= \
         --cov-branch --count= --randomly-seed= --random-order --random-order-bucket= \
         --random-order-seed= --flake-finder --flake-runs= -p=",
    ),
    (
        Less,
        "--reruns= --retries= --force-flaky --max-runs= --min-passes= --forked --no-cov \
         -p=no:cov -p=no:warnings",
    ),
    (
        Setting,
        "--ff --failed-first --nf --new-first --pdb --reuse-db --create-db \
         --no-migrations --nomigrations -n= --numprocesses= --dist= --maxprocesses= \
         --max-worker-restart= --basetemp= --rootdir= --timeout= --timeout-method= \
         --assert=",
    ),
    (
        Nothing,
        "-x --exitfirst -s --capture= -l --showlocals --no-showlocals --no-header --no-summary \
         --disable-warnings --disable-pytest-warnings --no-cov-on-fail --cov-append \
         --cache-clear --full-trace --setup-show --trace-config --xfail-tb \
         --force-short-summary --no-fold-skipped --self-contained-html \
         --continue-on-collection-errors --json-report --maxfail= --tb= --show-capture= \
         -r= --report-chars= --durations= --durations-min= --verbosity= --code-highlight= \
         --junitxml= --junit-xml= --html= --json-report-file= --cov-report= \
         --cov-context= --log-* --reruns-delay= --count=1 --lfnf= \
         --last-failed-no-failures= --pdbcls= -p=no:cacheprovider -p=no:sugar",
    ),
    (
        Other,
        "-c= --config-file= -o= --override-ini= -W= --pythonwarnings= --import-mode= \
         --confcutdir= --noconftest --pyargs --snapshot-update --inline-snapshot= --ds= \
         --dc= --asyncio-mode= --anyio-mode= --browser= --headed --benchmark-only \
         --benchmark-skip --setup-only --disable-plugin-autoload -p=no:*",
    ),
];

const UNITTEST: Table = &[
    (Only("name"), "-k="),
    (Only("tag"), "--tag="),
    (Only(PATH), "-s= --start-directory="),
    (LeavesOut, "--exclude-tag="),
    (More, "--shuffle --reverse"),
    (
        Setting,
        "-c --catch --keepdb --debug-mode --pdb --parallel -t= --top-level-directory=",
    ),
    (
        Nothing,
        "-f --failfast -b --buffer --locals --noinput --no-input --timing --traceback \
         --durations= --verbosity=",
    ),
    (Other, "--settings= --testrunner= -p= --pattern="),
];

const TOX: Table = &[
    (Only(ENVIRONMENT), "-e= -s= --session= --sessions= --env="),
    (Only("tag"), "-k= -m= -t= --tags= --keywords="),
    (
        Setting,
        "-r -R --recreate --skip-missing-interpreters --skip-pkg-install --develop \
         --no-error-on-missing-interpreters --reuse-existing-virtualenvs -p= --parallel= \
         --workdir=",
    ),
    (Nothing, "--stop-on-first-error --result-json="),
    (Other, "-c= --conf= --notest -f= --noxfile="),
];

const NOX: Table = &[(Only(ENVIRONMENT), "-p= --python= --pythons=")];

/// `coverage report`
const COVERAGE: Table = &[
    (LeavesOut, "--include= --omit= --contexts="),
    (More, "--fail-under="),
    (Setting, "-i --ignore-errors --precision="),
    (
        Nothing,
        "-m --show-missing --skip-covered --skip-empty --no-skip-covered --sort= --format=",
    ),
    (Other, "--rcfile= --data-file="),
];

const RUFF: Table = &[
    (Only(RULE), "--select="),
    (
        LeavesOut,
        "--ignore= --extend-ignore= --exclude= --extend-exclude= --per-file-ignores= \
         --extend-per-file-ignores=",
    ),
    (More, "--extend-select= --preview"),
    (Setting, "--respect-gitignore --force-exclude"),
    (
        Nothing,
        "--fix --no-fix --unsafe-fixes --no-unsafe-fixes --show-fixes --no-show-fixes -n \
         --no-cache --statistics --show-source --exit-non-zero-on-fix -s --output-format= \
         --output-file= -o= --cache-dir=",
    ),
    (
        Other,
        "--config= --target-version= --isolated --ignore-noqa --no-preview --fixable= \
         --unfixable= --stdin-filename= --line-length= --extension=",
    ),
    (Less, "--diff --fix-only --show-files"),
];

const MYPY: Table = &[
    (Only("module"), "-m= --module= -p= --package="),
    (
        LeavesOut,
        "--exclude= --exclude-gitignore --disable-error-code= --allow-* \
         --ignore-missing-imports --untyped-calls-exclude= --deprecated-calls-exclude=",
    ),
    (
        More,
        "--strict --strict-* --disallow-* --warn-* --check-untyped-defs --extra-checks \
         --no-implicit-reexport --no-implicit-optional --enable-error-code=",
    ),
    (
        Setting,
        "--explicit-package-bases --namespace-packages --skip-*",
    ),
    (
        Nothing,
        "--pretty --no-pretty --no-color-output --no-error-summary --show-* --hide-* \
         --install-types --non-interactive --no-incremental --sqlite-cache --tb \
         --raise-exceptions --cache-fine-grained --no-fixed-format-cache -O= --output= \
         --cache-dir= -n= --num-workers= --junit-xml= --junit-format= --html-report= \
         --txt-report= --xml-report=",
    ),
    (With("python"), "--python-version="),
    (
        Other,
        "--config-file= --python-executable= --platform= --follow-imports= \
         --follow-untyped-imports --no-site-packages --always-true= --always-false= \
         --no-strict-optional --implicit-optional -c= --no-namespace-packages",
    ),
];

const PYRIGHT: Table = &[
    (More, "--warnings"),
    (
        Setting,
        "--pythonpath= -v= --venvpath= --venv-path= -t= --typeshedpath= --typeshed-path=",
    ),
    (Nothing, "--outputjson --stats --dependencies --threads="),
    (With("python"), "--pythonversion="),
    (
        Other,
        "-p= --project= --pythonplatform= --level= --skipunannotated --verifytypes= \
         --ignoreexternal --createstub=",
    ),
];

const FLAKE8: Table = &[
    (Only(RULE), "--select="),
    (
        LeavesOut,
        "--ignore= --extend-ignore= --exclude= --extend-exclude= --filename= \
         --per-file-ignores=",
    ),
    (
        More,
        "--extend-select= --max-complexity= --max-line-length= --max-doc-length=",
    ),
    (
        Nothing,
        "--count --statistics --show-source --no-show-source --benchmark --tee --format= \
         --output-file= -j= --jobs=",
    ),
    (
        Other,
        "--config= --append-config= --isolated --disable-noqa --stdin-display-name=",
    ),
];

// ── JavaScript ──────────────────────────────────────────────────────

/// Of Vitest, Jest, `node --test`, Bun and others: a script of the package
/// (`npm test -- -t login`) can start any of them. Of two ways to write one,
/// `--test-name-pattern` and `--testNamePattern`, the second is enough.
const JS: Table = &[
    (
        Only("name"),
        "-t= --testNamePattern= -g= --grep= --fgrep= --match= -m=",
    ),
    (Only("project"), "--project= --projects= --selectProjects="),
    (
        Only(PATH),
        "--testPathPattern= --testPathPatterns= --spec= --dir=",
    ),
    (Only("tag"), "--tagsFilter="),
    (
        LeavesOut,
        "--changed --changedSince= --onlyChanged --onlyFailures --lastFailed --lastCommit \
         --shard= --exclude= --ignore= --grepInvert= --invert --testPathIgnorePatterns= \
         --ignoreProjects= --testSkipPattern= --testOnly --only --todo \
         --pathIgnorePatterns= --testShard= --testMatch= --testRegex= --roots= --filter= \
         --include= --testRerunFailures=",
    ),
    (
        More,
        "--coverage --codeCoverage --collectCoverage --coverage.enabled \
         --coverage.thresholds* --typecheck --typecheck.enabled --forbidOnly \
         --no-allowOnly --strictTags --errorOnDeprecated --detectAsyncLeaks \
         --experimentalTestCoverage --testCoverageLines= --testCoverageBranches= \
         --testCoverageFunctions= --maxWarnings= --ci --repeats= --repeatEach= \
         --rerunEach= --randomize --seed= --sequence.shuffle* --sequence.seed= \
         --concurrent --sequence.concurrent",
    ),
    (
        Less,
        "-i --runInBand --no-fileParallelism --no-file-parallelism --singleThread \
         --poolOptions.threads.singleThread --poolOptions.forks.singleFork --maxWorkers=1 \
         --workers=1 --maxConcurrency=1 --testConcurrency=1 --retry= --retries= --retry.* \
         --dangerouslyIgnoreUnhandledErrors --detectOpenHandles --passWithNoTests \
         --allowOnly --no-coverage --forceExit --exit --testForceExit",
    ),
    (
        Setting,
        "--watchAll --watch --fileParallelism --isolate --globals --threads \
         --sequence.hooks= --expect.* --maxWorkers= --minWorkers= --workers= \
         --maxConcurrency= --testConcurrency= --testTimeout= --hookTimeout= \
         --teardownTimeout= --timeout= --coverageProvider= --coverage.* --prefix= -C= \
         --cwd= --root= --rootDir= --findRelatedTests",
    ),
    (
        Nothing,
        "--run --logHeapUsage --cache --no-cache --no-watch --hideSkippedTests \
         --printConsoleTrace --disableConsoleIntercept --clearScreen --json \
         --noStackTrace --useStderr --watchman --no-watchman --showSeed --bail --failFast \
         --expandSnapshotDiff --no-warnings --enableSourceMaps --diff.* --reporter= \
         --reporters= --outputFile= --outputFile.*= --testReporter= \
         --testReporterDestination= --retry=0 --retries=0 --output= --coverageDirectory= \
         --coverageReporters= --coverageReporter= --coverageDir= --reporterOutfile= \
         --slowTestThreshold= --logLevel= --loglevel= --test --runTestsByPath \
         --coverage.reporter= --coverage.reportsDirectory=",
    ),
    (
        Other,
        "-u --update --updateSnapshot --updateSnapshots --testUpdateSnapshots -c= \
         --config= --configFile= --environment= --env= --envFile= --mode= --browser= \
         --browsers= --tsconfig= --testEnvironment= --import= --loader= -r= --require= \
         --preload= --conditions= --setupFilesAfterEnv= --globalSetup= --no-isolate \
         --testIsolation= --no-threads --pool= --poolOptions.* --sequence.*",
    ),
];

const JEST: Table = &[
    (LeavesOut, "-o -f"),
    (Less, "-w=1"),
    (Setting, "-w="),
    (Nothing, "-b -e"),
];

const BUN: Table = &[(Setting, "--smol"), (Nothing, "--onlyFailures --dots")];

const MOCHA: Table = &[
    (Only("name"), "-f="),
    (LeavesOut, "-i"),
    (More, "--recursive --forbidPending"),
    (
        Setting,
        "-p --parallel --checkLeaks --delay --allowUncaught -t= -j= --jobs=",
    ),
    (
        Nothing,
        "-b -c --diff --inlineDiffs --fullTrace -R= -s= --slow= -O= --reporterOption= \
         --reporterOptions=",
    ),
];

const PLAYWRIGHT: Table = &[
    (LeavesOut, "-G= --testList= --testListInvert="),
    (More, "--failOnFlakyTests --fullyParallel --shuffle"),
    (Less, "-j=1 --ignoreSnapshots"),
    (Setting, "--headed -j= --globalTimeout="),
    (
        Nothing,
        "-x --maxFailures= --trace= --video= --uiPort= --uiHost=",
    ),
];

const CYPRESS: Table = &[
    (Only(PATH), "-s="),
    (LeavesOut, "--parallel"),
    (Setting, "--headed --headless -p= --port= -P= --project="),
    (
        Nothing,
        "--record --no-exit --no-runner-ui --runner-ui -r= -o= --reporter-options= -k= \
         --key= --group= --ci-build-id= -t= --tag= --auto-cancel-after-failures=",
    ),
    (Other, "-b= -e= --component --e2e"),
];

const AVA: Table = &[
    (Less, "-s --serial -c=1 --concurrency=1"),
    (Setting, "--no-worker-threads -T= -c= --concurrency="),
    (Nothing, "-t --tap"),
];

const DENO: Table = &[
    (Only("name"), "--filter="),
    (LeavesOut, "--ignore="),
    (More, "--doc --check --shuffle"),
    (
        Setting,
        "-A --allow-* -R -W -N -E -S --unstable* --parallel --no-lock --frozen \
         --permit-no-files",
    ),
    (
        Nothing,
        "--no-prompt --trace-leaks --trace-ops --cached-only --clean --fail-fast \
         --coverage --reporter= --junit-path= --cwd=",
    ),
    (
        Other,
        "-c= --config= --import-map= --no-check --node-modules-dir --env-file --deny-*",
    ),
];

const TURBO: Table = &[
    (Package, "-F= --filter= --scope="),
    (LeavesOut, "--affected --since= --ignore= --only"),
    (Setting, "--parallel --concurrency= --env-mode="),
    (
        Nothing,
        "--force --no-cache --no-daemon --daemon --summarize --remote-only \
         --no-update-notifier --skip-infer --continue --cache= --output-logs= \
         --log-order= --log-prefix= --ui= --cache-dir= --token= --team= --api= --profile= \
         --trace= --verbosity= --cwd=",
    ),
];

const NX: Table = &[
    (Package, "-p= --projects= --project="),
    (
        LeavesOut,
        "--exclude= --base= --head= --files= --uncommitted --untracked",
    ),
    (More, "--all"),
    (Setting, "--parallel= --maxParallel= --runner="),
    (
        Nothing,
        "--skip-nx-cache --skipNxCache --nx-bail --nxBail --no-cloud --no-tui --tui= \
         --output-style= --outputStyle=",
    ),
    (
        Other,
        "-c= --configuration= -t= --target= --targets= --args=",
    ),
];

const TSC: Table = &[
    (
        More,
        "--strict --strict* --noUnused* --noImplicit* --noUnchecked* --noFallthrough* \
         --exactOptionalPropertyTypes --declaration",
    ),
    (Setting, "--emitDeclarationOnly"),
    (
        Nothing,
        "--noEmit --pretty --incremental --noErrorTruncation --diagnostics \
         --extendedDiagnostics --listFiles --traceResolution --explainFiles \
         --preserveWatchOutput --force -f --outDir= --tsBuildInfoFile= --generateTrace= \
         --locale=",
    ),
    (
        Other,
        "-b --build --skipLibCheck -p= --project= --lib= -t= --target= -m= --module= \
         --types= --jsx= --moduleResolution=",
    ),
];

const ESLINT: Table = &[
    (LeavesOut, "--ignore-pattern= --ignore-path="),
    (
        More,
        "--max-warnings= --report-unused-* --no-inline-config --no-ignore",
    ),
    (
        Nothing,
        "--fix --fix-dry-run --cache --no-cache --stats --exit-on-fatal-error --fix-type= \
         --cache-location= --cache-file= --cache-strategy= -f= --format= -o= \
         --output-file= --concurrency=",
    ),
    (
        Other,
        "-c= --config= --no-eslintrc --no-config-lookup --ext= --rule= --rulesdir= \
         --plugin= --parser= --parser-options= --env= --global= --flag= --suppress-* \
         --suppressions-location= --resolve-plugins-relative-to=",
    ),
    (
        Less,
        "--quiet --no-error-on-unmatched-pattern --pass-on-no-patterns --no-warn-ignored",
    ),
];

const SVELTE_CHECK: Table = &[
    (LeavesOut, "--ignore="),
    (More, "--fail-on-warnings"),
    (Nothing, "--preserveWatchOutput --output= --workspace="),
    (
        Other,
        "--no-tsconfig --tsgo --incremental --tsconfig= --threshold= --compiler-warnings= \
         --diagnostic-sources=",
    ),
];

const BIOME: Table = &[
    (Only(RULE), "--only="),
    (LeavesOut, "--skip= --changed --staged --since="),
    (More, "--error-on-warnings"),
    (Setting, "--files-max-size="),
    (
        Nothing,
        "--write --fix --apply --apply-unsafe --unsafe --use-server --max-diagnostics= \
         --reporter= --colors= --log-level= --log-kind=",
    ),
    (
        Other,
        "--diagnostic-level= --config-path= --stdin-file-path=",
    ),
    (Less, "--no-errors-on-unmatched"),
];

const BUILD: Table = &[(
    Nothing,
    "--clearScreen --emptyOutDir -l= --logLevel= --outDir= --sourcemap",
)];

// ── Ruby, PHP, Elixir ───────────────────────────────────────────────

const RSPEC: Table = &[
    (Only("name"), "-e= --example= -E= --example-matches="),
    (Only("tag"), "-t= --tag="),
    (Only("pattern"), "-P= --pattern="),
    (
        LeavesOut,
        "--exclude-pattern= --only-failures -n --next-failure",
    ),
    (More, "--seed="),
    (Setting, "-X --drb --no-drb -I= --drb-port="),
    (
        Nothing,
        "-b --backtrace -c --force-color --force-colour -w --warnings --fail-fast \
         --no-fail-fast -p --profile --no-profile -f= --format= -o= --out= \
         --deprecation-out=",
    ),
    (
        Other,
        "-r= --require= -O= --options= --bisect --order= --failure-exit-code= \
         --error-exit-code=",
    ),
];

const MINITEST: Table = &[
    (Only("name"), "-n= --name= -i= --include="),
    (LeavesOut, "--exclude= -x="),
    (More, "-s= --seed="),
    (Setting, "--no-plugins -j= --jobs="),
    (
        Nothing,
        "-f --fail-fast -b --backtrace -d --defer-output -c -p --pride --show-skips -w \
         --warnings",
    ),
    (Other, "-e= --environment="),
];

const PHPUNIT: Table = &[
    (Only("name"), "--filter= --run-test-id="),
    (Only("suite"), "--testsuite="),
    (Only("group"), "--group="),
    (Only("covers"), "--covers= --uses="),
    (
        LeavesOut,
        "--exclude-filter= --exclude-testsuite= --exclude-group= --dirty --todos --shard= \
         --only-impacted --impacted-by= --impacted-by-file=",
    ),
    (
        More,
        "--coverage --min= --strict-* --require-coverage-contribution \
         --disallow-test-output --enforce-time-limit --fail-on-* --type-coverage --all \
         --ci --repeat= --random-order --random-seed= --random-order-seed= \
         --reverse-order",
    ),
    (Less, "--retry --no-coverage"),
    (
        Setting,
        "--process-isolation --reverse-list --resolve-dependencies --ignore-dependencies \
         -p --parallel --recreate-databases --processes=",
    ),
    (
        Nothing,
        "--testdox --testdox-summary --stop-on-* --display-* --no-results --no-output \
         --no-logging --compact --teamcity --stderr --cache-result --do-not-cache-result \
         --profile --bail --coverage-text --branch-coverage --path-coverage --columns= \
         --cache-directory= --log-*= --coverage-*= --testdox-html= --testdox-text=",
    ),
    (
        Other,
        "-c= --configuration= --bootstrap= -d= --include-path= --extension= \
         --use-baseline= --test-suffix= --no-configuration --no-extensions --env= \
         --do-not-fail-on-* --order-by=",
    ),
];

const MIX: Table = &[
    (Only("tag"), "--only="),
    (LeavesOut, "--exclude= --failed --stale --partitions="),
    (
        More,
        "--include= --warnings-as-errors --cover --seed= --repeat-until-failure=",
    ),
    (Less, "--max-cases=1 --trace"),
    (Setting, "--no-compile --seed=0 --timeout= --max-cases="),
    (
        Nothing,
        "--force --raise --no-deps-check --no-archives-check --no-elixir-version-check \
         --preload-modules --listen-on-stdin --slowest= --slowest-modules= \
         --max-failures= --formatter= --profile-require= --export-coverage=",
    ),
];

// ── Swift, .NET, Dart, Zig, C, shell ────────────────────────────────

const SWIFT: Table = &[
    (Only("name"), "--filter= -s= --specifier="),
    (
        LeavesOut,
        "--skip= --disable-xctest --disable-swift-testing",
    ),
    (More, "--sanitize="),
    (Less, "--no-parallel"),
    (
        Setting,
        "--parallel --skip-build --enable-xctest --enable-swift-testing --num-workers=",
    ),
    (
        Nothing,
        "--skip-update --enable-code-coverage --disable-code-coverage --disable-sandbox \
         --disable-automatic-resolution --force-resolved-versions --very-verbose --vv \
         --package-path= --build-path= --scratch-path= --cache-path= -j= --jobs= \
         --xunit-output= --attachments-path= --event-stream-output-path=",
    ),
    (
        Other,
        "-c= --configuration= --triple= --swift-sdk= --arch= --traits= --build-system= \
         --product= --target= -Xswiftc= -Xcc= -Xlinker= -Xcxx=",
    ),
];

const XCODE: Table = &[
    (Only("name"), "-only-testing="),
    (Only("configuration"), "-only-test-configuration="),
    (LeavesOut, "-skip-testing= -skip-test-configuration="),
    (
        More,
        "-enableThreadSanitizer= -enableAddressSanitizer= \
         -enableUndefinedBehaviorSanitizer= -test-iterations= -run-tests-until-failure",
    ),
    (Less, "-retry-tests-on-failure -parallel-testing-enabled=NO"),
    (
        Setting,
        "-parallel-testing-enabled= -parallel-testing-worker-count= \
         -maximum-parallel-testing-workers= \
         -maximum-concurrent-test-simulator-destinations= -destination-timeout= \
         -test-timeouts-enabled=",
    ),
    (
        Nothing,
        "-quiet -verbose -json -allowProvisioningUpdates \
         -allowProvisioningDeviceRegistration -skipPackagePluginValidation \
         -skipMacroValidation -skipPackageUpdates -parallelizeTargets \
         -onlyUsePackageVersionsFromResolvedFile -disableAutomaticPackageResolution \
         -hideShellScriptEnvironment -showBuildTimingSummary -resultBundlePath= \
         -resultStreamPath= -derivedDataPath= -clonedSourcePackagesDirPath= \
         -packageCachePath= -enableCodeCoverage= -jobs= -collect-test-diagnostics=",
    ),
    (
        Other,
        "-scheme= -project= -workspace= -testPlan= -configuration= -sdk= -arch= -target= \
         -xctestrun= -xcconfig= -destination= -toolchain= -alltargets",
    ),
];

const DOTNET: Table = &[
    (Only("name"), "--filter="),
    (Less, "--retry-failed-tests="),
    (
        Setting,
        "--no-build -o= --output= --artifacts-path= --test-adapter-path=",
    ),
    (
        Nothing,
        "--no-restore --nologo --interactive --disable-build-servers --blame --blame-crash \
         --blame-crash-collect-always --blame-hang --blame-hang-timeout= \
         --blame-hang-dump-type= --blame-crash-dump-type= -l= --logger= --collect= \
         --results-directory= -d= --diag= -v= --verbosity= -m -maxcpucount --tl -clp",
    ),
    (
        Other,
        "-c= --configuration= -f= --framework= -r= --runtime= -a= --arch= --os= -s= \
         --settings= -p= --property= -e= --environment= -warnaserror \
         --use-current-runtime",
    ),
];

const DART: Table = &[
    (Only("name"), "-n= --name= -N= --plain-name="),
    (Only("tag"), "-t= --tag= --tags="),
    (
        LeavesOut,
        "-x= --exclude-tag= --exclude-tags= --total-shards= --shard-index=",
    ),
    (
        More,
        "--run-skipped --no-retry --test-randomize-ordering-seed=",
    ),
    (Less, "-j=1 --concurrency=1 --ignore-timeouts"),
    (
        Setting,
        "-j= --concurrency= --timeout= --suite-load-timeout=",
    ),
    (
        Nothing,
        "--chain-stack-traces --no-chain-stack-traces --fail-fast --pub --no-pub --machine \
         --verbose-trace --js-trace --offline --branch-coverage --track-widget-creation \
         -r= --reporter= --file-reporter= --coverage= --coverage-path= \
         --coverage-package=",
    ),
    (
        Other,
        "-p= --platform= -c= --compiler= -P= --preset= -d= --device-id= --dart-define= \
         --dart-define-from-file= --flavor= --enable-experiment= --web-renderer= \
         --update-goldens --wasm --enable-impeller",
    ),
];

const FLUTTER: Table = &[(Nothing, "--coverage --merge-coverage")];

const ZIG: Table = &[
    (Only("name"), "--test-filter= -Dtest-filter="),
    (
        Nothing,
        "-fincremental -fno-incremental --summary= -j* --cache-dir= --global-cache-dir=",
    ),
    (Other, "-D*"),
];

const CTEST: Table = &[
    (Only("name"), "-R= --tests-regex="),
    (Only("label"), "-L= --label-regex="),
    (Only("number"), "-I= --tests-information="),
    (
        LeavesOut,
        "-E= --exclude-regex= -LE= --label-exclude= -FA= -FS= -FC= --rerun-failed",
    ),
    (
        More,
        "--repeat-until-fail= --repeat=until-fail* --schedule-random",
    ),
    (Less, "--repeat="),
    (
        Setting,
        "-F -j= -j* --parallel= --timeout= --no-tests= --test-load=",
    ),
    (
        Nothing,
        "-V -VV --extra-verbose -Q --output-on-failure --stop-on-failure \
         --no-label-summary --no-subproject-summary --no-compress-output --test-dir= -O= \
         --output-log= --output-junit= --max-width= --test-output-size-passed= \
         --test-output-size-failed=",
    ),
    (Other, "-C= --build-config= --preset= -U --union"),
];

const BATS: Table = &[
    (Only("name"), "-f= --filter="),
    (Only("tag"), "--filter-tags="),
    (LeavesOut, "--filter-status= --negative-filter="),
    (More, "-r --recursive"),
    (
        Setting,
        "--no-parallelize-across-files --no-parallelize-within-files -j= --jobs=",
    ),
    (
        Nothing,
        "-t --tap -p --pretty -T --timing -x --trace --print-output-on-failure \
         --show-output-of-passing-tests --no-tempdir-cleanup --verbose-run -F= \
         --formatter= --report-formatter= -o= --output= --gather-test-outputs-in=",
    ),
];

const PROVE: Table = &[
    (More, "-r --recurse -s --shuffle"),
    (
        Setting,
        "-l --lib -b --blib --trap -j= --jobs= -I= --harness=",
    ),
    (
        Nothing,
        "-f -o -m --merge -Q --timer --comments --directives --failures --normalize \
         --count --nocount --parse --formatter= -a= --archive=",
    ),
    (Other, "--state= -e= --exec= --ext= --source= --rules= -P="),
];

const MAKE: Table = &[
    (Setting, "-j= --jobs= --parallel="),
    (
        Nothing,
        "-k --keep-going -s -B --always-make -w --trace --no-print-directory \
         --output-on-failure --output-sync -O -l= --load-average= -C= --directory= \
         --build=",
    ),
    (Less, "-i --ignore-errors"),
];

// ── Java ────────────────────────────────────────────────────────────

const GRADLE: Table = &[
    (Only("name"), "--tests="),
    (LeavesOut, "-x= --exclude-task= -a --no-rebuild"),
    (
        Setting,
        "--parallel --no-parallel --max-workers= -g= --gradle-user-home= -Dorg.gradle.*",
    ),
    (
        Nothing,
        "-i --info -d -s --stacktrace -S --full-stacktrace -w --warn --daemon --no-daemon \
         --continue --no-continue --rerun-tasks --rerun --rerun-task --build-cache \
         --no-build-cache --configuration-cache --no-configuration-cache \
         --configure-on-demand --no-configure-on-demand --offline --scan --no-scan \
         --profile -U --refresh-dependencies --refresh-keys --write-locks --watch-fs \
         --no-watch-fs --problems-report --no-problems-report --foreground --console= \
         --warning-mode= --priority= -p= --project-dir= --project-cache-dir= \
         --configuration-cache-problems=",
    ),
    (
        Other,
        "-P* -D* -b= --build-file= -c= --settings-file= -I= --init-script= --include-build=",
    ),
];

const MAVEN: Table = &[
    (Only("name"), "-Dtest= -Dit.test="),
    (Only("group"), "-Dgroups= -Dgroup="),
    (Package, "-pl= --projects="),
    (
        LeavesOut,
        "-DskipITs -DskipUTs -DexcludedGroups= -rf= --resume-from= -N --non-recursive",
    ),
    (
        Less,
        "-Dsurefire.rerunFailingTestsCount= -Dfailsafe.rerunFailingTestsCount=",
    ),
    (
        Setting,
        "-T* --threads= -DfailIfNoTests= -Dsurefire.failIfNoSpecifiedTests=",
    ),
    (
        Nothing,
        "-B --batch-mode -o --offline -U --update-snapshots -e --errors -X -ntp \
         --no-transfer-progress -nsu --no-snapshot-updates -ff --fail-fast -fae \
         --fail-at-end -V --show-version -am --also-make -amd --also-make-dependents -C \
         --strict-checksums -c --lax-checksums -l= --log-file= -Dstyle.color= \
         -Dsurefire.useFile= -DtrimStackTrace= -Dmaven.repo.local=",
    ),
    (
        Other,
        "-P* --activate-profiles= -D* -f= --file= -s= --settings= -gs= --global-settings= \
         -t= --toolchains=",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_option_says() {
        for (runner, tool, word, means, value, has_next) in [
            (Runner::Pytest, "pytest", "-q", Nothing, None, false),
            (Runner::Pytest, "pytest", "-xvs", Nothing, None, false),
            (Runner::Pytest, "pytest", "-n4", Setting, Some("4"), false),
            (Runner::Pytest, "pytest", "-n", Setting, None, true),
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
            (Runner::Mocha, "mocha", "-t", Setting, None, true),
            (Runner::Ava, "ava", "-t", Nothing, None, false),
            (Runner::Jest, "jest", "-o", LeavesOut, None, false),
            (Runner::Rspec, "rspec", "-fd", Nothing, Some("d"), false),
            (Runner::CargoTest, "cargo", "-p", Package, None, true),
            (Runner::Go, "go", "-p", Setting, None, true),
            (Runner::Tox, "tox", "-p", Setting, None, true),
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
            (Runner::Maven, "mvn", "-T4", Setting, None, false),
            // The name that is listed, before one that only starts so.
            (
                Runner::Gradle,
                "gradlew",
                "-Dorg.gradle.jvmargs=-Xmx2g",
                Setting,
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
        let tables = [
            ("COMMON", COMMON),
            ("NPM", NPM),
            ("PNPM", PNPM),
            ("BUN_RUN", BUN_RUN),
            ("YARN", YARN),
            ("MANAGER", MANAGER),
            ("LERNA", LERNA),
            ("PDM", PDM),
            ("HATCH", HATCH),
            ("PIPENV", PIPENV),
            ("PIXI", PIXI),
            ("COMPOSER", COMPOSER),
            ("CARGO", CARGO),
            ("CARGO_TEST", CARGO_TEST),
            ("CARGO_BUILD", CARGO_BUILD),
            ("GO", GO),
            ("GINKGO", GINKGO),
            ("GOLANGCI", GOLANGCI),
            ("FORGE", FORGE),
            ("PYTEST", PYTEST),
            ("UNITTEST", UNITTEST),
            ("TOX", TOX),
            ("NOX", NOX),
            ("COVERAGE", COVERAGE),
            ("RUFF", RUFF),
            ("MYPY", MYPY),
            ("PYRIGHT", PYRIGHT),
            ("FLAKE8", FLAKE8),
            ("JS", JS),
            ("JEST", JEST),
            ("BUN", BUN),
            ("MOCHA", MOCHA),
            ("PLAYWRIGHT", PLAYWRIGHT),
            ("CYPRESS", CYPRESS),
            ("AVA", AVA),
            ("DENO", DENO),
            ("TURBO", TURBO),
            ("NX", NX),
            ("TSC", TSC),
            ("ESLINT", ESLINT),
            ("SVELTE_CHECK", SVELTE_CHECK),
            ("BIOME", BIOME),
            ("BUILD", BUILD),
            ("RSPEC", RSPEC),
            ("MINITEST", MINITEST),
            ("PHPUNIT", PHPUNIT),
            ("MIX", MIX),
            ("SWIFT", SWIFT),
            ("XCODE", XCODE),
            ("DOTNET", DOTNET),
            ("DART", DART),
            ("FLUTTER", FLUTTER),
            ("ZIG", ZIG),
            ("CTEST", CTEST),
            ("BATS", BATS),
            ("PROVE", PROVE),
            ("MAKE", MAKE),
            ("GRADLE", GRADLE),
            ("MAVEN", MAVEN),
        ];
        for (name, table) in tables {
            let mut seen = std::collections::HashSet::new();
            for option in table
                .iter()
                .flat_map(|(_, list)| list.split_ascii_whitespace())
            {
                let option = option.strip_suffix('=').unwrap_or(option);
                assert!(seen.insert(option), "{name}: {option}");
            }
        }
    }
}
