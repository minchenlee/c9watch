use super::*;

fn runner(command: &str) -> Option<Runner> {
    let segments = commands_in(command);
    let mut runs = segments.iter().filter_map(|s| run_in(&s.words));
    runs.next().map(|run| run.runner)
}

#[test]
fn test_runs() {
    for (command, expected) in [
        ("npx vitest run", Runner::Vitest),
        ("npx vitest@latest run src/a.test.ts", Runner::Vitest),
        ("node_modules/.bin/jest --ci", Runner::Jest),
        ("npx c8 --reporter=text mocha", Runner::Mocha),
        ("node --test tests/", Runner::Tap),
        ("npx playwright test", Runner::Playwright),
        ("CI=1 npm test", Runner::Script),
        ("npm t", Runner::Script),
        ("npm -w web test", Runner::Script),
        ("pnpm --filter web test:unit", Runner::Script),
        ("pnpm vitest run", Runner::Vitest),
        ("yarn test --watch=false", Runner::Yarn),
        ("yarn workspaces foreach -A run test", Runner::Yarn),
        ("bun test", Runner::Bun),
        ("deno test -A", Runner::Deno),
        ("cargo +nightly test --workspace", Runner::CargoTest),
        ("RUST_BACKTRACE=1 cargo -q test", Runner::CargoTest),
        ("cargo nextest run", Runner::Nextest),
        ("go test ./...", Runner::Go),
        ("go -C api test ./...", Runner::Go),
        (".venv/bin/python -m pytest -q", Runner::Pytest),
        ("uv run --with x pytest", Runner::Pytest),
        ("coverage run -m pytest", Runner::Pytest),
        ("python manage.py test", Runner::Unittest),
        ("bundle exec rspec", Runner::Rspec),
        ("vendor/bin/phpunit", Runner::Phpunit),
        ("php artisan test", Runner::Phpunit),
        ("./gradlew :app:testDebugUnitTest", Runner::Gradle),
        ("./mvnw -q verify", Runner::Maven),
        ("xcodebuild test -scheme App", Runner::Xcode),
        ("swift test", Runner::Swift),
        ("dotnet test", Runner::Dotnet),
        ("make -C core test", Runner::Script),
        ("./scripts/run-tests.sh", Runner::Script),
        ("bash tests/run.sh", Runner::Script),
        ("timeout 300 cargo test", Runner::CargoTest),
        ("time (cd web && npx vitest run)", Runner::Vitest),
        ("nice -n 10 env A=1 cargo test", Runner::CargoTest),
        ("docker compose exec -T app pytest", Runner::Pytest),
        ("npx turbo run test --filter=web", Runner::Turbo),
        (
            "find . -name '*.test.js' | xargs -n1 npx mocha",
            Runner::Mocha,
        ),
    ] {
        assert_eq!(check_kind(command), Some(CheckKind::Test), "{command}");
        assert_eq!(runner(command), Some(expected), "{command}");
    }
}

#[test]
fn checks() {
    for (command, expected) in [
        ("npx tsc --noEmit", Runner::Tsc),
        ("npx eslint src --max-warnings=0", Runner::Eslint),
        (
            "cargo clippy --all-targets -- -D warnings",
            Runner::CargoBuild,
        ),
        ("cargo test --no-run", Runner::CargoBuild),
        ("go vet ./...", Runner::GoBuild),
        ("ruff check .", Runner::Ruff),
        ("uvx mypy src", Runner::Mypy),
        ("npm run typecheck", Runner::Script),
        ("npm run test:types", Runner::Script),
        ("pnpm build", Runner::Script),
        ("yarn lint", Runner::Yarn),
        ("npx svelte-check", Runner::SvelteCheck),
        ("npx vite build", Runner::Build),
        ("make lint", Runner::Script),
        ("./gradlew assembleDebug", Runner::Gradle),
        ("pre-commit run --all-files", Runner::Script),
        ("./scripts/lint.sh", Runner::Script),
    ] {
        assert_eq!(check_kind(command), Some(CheckKind::Check), "{command}");
        assert_eq!(runner(command), Some(expected), "{command}");
    }
}

#[test]
fn commands_that_only_name_a_test() {
    for command in [
        "ls tests",
        "cat src/a.test.ts",
        "grep -rn 'npm test' docs",
        "echo cargo test",
        "git commit -m 'run npm test'",
        "git add tests/ && git commit -m test",
        "gh run watch 1 # the test job",
        "npm install --save-dev vitest",
        "npm ci",
        "npx playwright install",
        "npx playwright show-report",
        "npx vitest --help",
        "npx jest --listTests",
        "pytest --collect-only -q",
        "cargo nextest list",
        "npm run test:watch -- --help",
        "npm run test:update-snapshots",
        "npm run generate:test-data",
        "prettier --check .",
        "npm run format:check",
        "make fmt-check",
        "bash -n scripts/test.sh",
        "node --check src/test.js",
        "node -e 'require(\"./test\")'",
        // Scratch files try something out.
        "python3 /tmp/test_parse.py",
        "node /private/tmp/claude/test.js",
        "make -n test",
        "test -f package.json",
        "[ -d tests ] && ls",
        "python check_prices.py",
    ] {
        assert_eq!(check_kind(command), None, "{command}");
    }
}

#[test]
fn a_run_on_another_machine_or_in_a_container() {
    let words = |command: &str| -> Vec<(String, bool)> {
        let segments = commands_in(command);
        let each = segments.iter();
        each.map(|s| (s.words.join(" "), s.times == Some(1)))
            .collect()
    };
    let once = |texts: &[&str]| -> Vec<(String, bool)> {
        let each = texts.iter();
        each.map(|text| ((*text).to_string(), true)).collect()
    };
    for command in [
        "ssh -p 22 box 'cd app && npm test 2>&1 | tail -5'",
        "ssh box cd app '&&' npm test '2>&1' '|' tail -5",
        "docker exec -it app sh -c 'cd app && npm test 2>&1 | tail -5'",
        "docker compose run --rm app bash -lc 'cd app && npm test 2>&1 | tail -5'",
        "timeout 60 bash -c 'cd app && npm test 2>&1 | tail -5'",
    ] {
        assert_eq!(
            words(command),
            once(&["cd app", "npm test", "tail -5"]),
            "{command}"
        );
        assert_eq!(check_kind(command), Some(CheckKind::Test), "{command}");
    }
    assert_eq!(words("ssh box"), once(&["ssh box"]));
    // Once for each file.
    let each = "xargs -I{} sh -c 'npm test -- {}'";
    assert_eq!(words(each), [("npm test -- {}".to_string(), false)]);
}

#[test]
fn what_the_options_of_a_run_change() {
    let run = |command: &str| {
        let segments = commands_in(command);
        segments.iter().find_map(|s| run_in(&s.words)).unwrap()
    };
    for (command, goes_on) in [
        ("npm test", false),
        ("npm test -w web", false),
        ("npm test --workspaces --if-present", true),
        ("npm test -w web -w api", true),
        ("pnpm test", false),
        ("pnpm --filter web test", false),
        ("pnpm -r test", true),
        ("pnpm --filter './packages/*' test", true),
        ("yarn workspaces foreach -A run test", true),
        ("make test", false),
        ("make -j4 test", false),
        ("make -kj4 test", true),
        ("make -C kit test", false),
        ("make --keep-going test", true),
        ("mvn -Dmaven.test.failure.ignore=true verify", true),
        ("./run-tests.sh", true),
        ("bash scripts/test.sh", true),
        // One file of tests has one summary.
        ("node login.test.mjs", false),
        ("ruby test/login_test.rb", false),
    ] {
        assert_eq!(run(command).goes_on, goes_on, "{command}");
    }
    for (command, by_status) in [
        ("ruff check .", true),
        ("ruff check --exit-zero .", false),
        ("golangci-lint run --issues-exit-code=0", false),
        ("mvn -fn verify", false),
        // npm 7 and 8 end with 0 when the tests of a package fail.
        ("npm test --workspaces", false),
        // `find` does not care either, but for `-exec … +`.
        ("find . -name '*.test.js' -exec npx mocha {} ';'", false),
        ("find . -name '*.test.js' -exec npx mocha {} +", true),
        ("find . -name '*.test.js' | xargs npx mocha", true),
    ] {
        assert_eq!(run(command).by_status, by_status, "{command}");
    }
    for (command, repeated) in [
        ("xargs npx mocha", false),
        ("xargs -n1 npx mocha", true),
        ("xargs -P 4 -I{} npx mocha {}", true),
        ("find . -exec npx mocha {} ';'", true),
    ] {
        assert_eq!(run(command).repeated, repeated, "{command}");
    }
    assert!(run("npx eslint . --max-warnings 0").strict);
    assert!(!run("npx eslint .").strict);
}

#[test]
fn which_tests_a_run_covers() {
    let covers = |run: &str, other: &str| {
        let of = |command: &str| RunScope::of(command).expect(command);
        of(run).covers(&of(other))
    };
    for (all, some) in [
        ("npm test", "npm test src/auth.test.ts"),
        ("npm test", "npm run test -- -t login"),
        ("cargo test", "cargo test parser::"),
        ("cargo test 2>&1 | tail -5", "cd core && cargo test parser"),
        ("cargo test", "cargo test -p core"),
        ("pytest", "pytest tests/test_a.py::test_b -x"),
        ("pytest tests", "pytest tests/test_a.py"),
        ("pytest tests/test_a.py", "pytest tests/test_a.py::test_b"),
        ("go test ./...", "go test ./api -run TestLogin"),
        ("npx vitest run", "npx vitest run -t login"),
    ] {
        assert!(covers(all, some), "{all} > {some}");
        assert!(!covers(some, all), "{some} > {all}");
    }
    for (one, same) in [
        ("npm test", "npm run test"),
        ("npm test", "CI=1 npm test -- --reporter=dot"),
        ("npm test", "npm test -- --reporter dot | tail -3"),
        ("cargo test", "RUST_BACKTRACE=1 cargo test -- --nocapture"),
        ("pytest", "pytest -q ."),
        ("pytest tests/", "pytest ./tests -n 4"),
    ] {
        assert!(covers(one, same), "{one} > {same}");
        assert!(covers(same, one), "{same} > {one}");
    }
    for (one, other) in [
        ("npm test", "npm run test:e2e"),
        ("cargo test -p core", "cargo test -p app"),
        ("pytest tests/a", "pytest tests/ab"),
        ("cargo test", "npm test"),
    ] {
        assert!(!covers(one, other), "{one} > {other}");
        assert!(!covers(other, one), "{other} > {one}");
    }
}

#[test]
fn the_language_of_a_run() {
    let of = |command| languages(command).map(|found| found.join(" "));
    for (command, expected) in [
        ("cd core && cargo test -p a", "Rust"),
        ("cargo nextest run && cargo clippy", "Rust"),
        ("npm test", "Node"),
        ("npx vitest run src/a.test.ts | tail -5", "Node"),
        ("docker compose exec web npm run test:unit", "Node"),
        ("uv run pytest -k login", "Python"),
        ("python3 -m unittest", "Python"),
        ("go test ./... && npm test", "Go Node"),
    ] {
        assert_eq!(of(command).as_deref(), Some(expected), "{command}");
    }
    // Can be any, or is no run.
    for command in [
        "make test",
        "./scripts/test.sh",
        "cargo test && make test",
        "ls",
    ] {
        assert_eq!(of(command), None, "{command}");
    }
}
