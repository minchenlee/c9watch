use super::super::shell_edits::{acts, Does};
use super::Relation::*;
use super::*;

/// Of the run in `command`, which starts in `/app`: `web: npm test` for one in
/// `/app/web`. No manifest is known there but in `root`, whose workspace has
/// the packages `app` and `core`, in `all`, a workspace without a package at
/// its root, and in `one`, a package without a workspace.
fn of(command: &str) -> Scope {
    let (folder, command) = command.split_once(": ").unwrap_or(("", command));
    let folder = Path::new("/app").join(folder);
    let mut acts = acts(command, Some(&folder), None).into_iter();
    let run = acts.find(|act| act.does == Does::Run);
    let run = run.unwrap_or_else(|| panic!("{command}"));
    let segment = &run.run.unwrap();
    let manifest = |folder: &Path| match folder.to_str().unwrap() {
        "/app/root" => Manifest::Package("app".to_string()),
        "/app/root/core" => Manifest::Package("core".to_string()),
        "/app/all" => Manifest::Workspace,
        "/app/one" => Manifest::Alone,
        _ => Manifest::Unknown,
    };
    let scope = Scope::of(segment, &run.around, run.folder, manifest);
    scope.unwrap_or_else(|| panic!("{command}"))
}

/// `(failed, later, what the later run says about the one that failed)`
fn check(rows: &[(&str, &str, Relation)]) {
    let wrong: Vec<String> = rows
        .iter()
        .map(|(failed, later, expected)| (failed, later, expected, of(later).rerun_of(&of(failed))))
        .filter(|(.., expected, found)| *expected != found)
        .map(|(failed, later, expected, found)| {
            format!("{failed} > {later}: {found:?}, not {expected:?}")
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_same_tests_by_their_names() {
    check(&[
        ("npm test", "npm test", Covers),
        ("npm test", "npm run test", Covers),
        ("npm test -- a.test.ts", "npm test", Covers),
        ("npm test", "npm test -- a.test.ts", Narrower),
        ("npm test -- a.test.ts", "npm test -- b.test.ts", Other),
        ("npm run test:e2e", "npm run test:unit", Other),
        // What another script runs is not known.
        ("npm run test:unit", "npm test", Maybe),
        ("npm run test:e2e", "npm test", Maybe),
        ("npm test", "npm run test:unit", Maybe),
        ("npx vitest run src/a.test.ts", "npx vitest run", Covers),
        ("npx vitest run src/a.test.ts", "npm test", Maybe),
        ("npm test", "npx vitest run src/a.test.ts", Narrower),
        ("npm test", "npx vitest run", Maybe),
        ("npx playwright test", "npm test", Maybe),
        ("npx playwright test", "npx vitest run", Other),
        ("npx vitest run", "yarn vitest run", Covers),
        ("cargo test login", "cargo t", Covers),
        ("cargo test login", "cargo test logout", Other),
        ("cargo test login_works", "cargo test login", Covers),
        ("cargo test login", "cargo test login_works", Narrower),
        (
            "npx vitest run src/login.test.ts",
            "npx vitest run login",
            Covers,
        ),
        ("npm test -- src/login.test.ts", "npm test -- login", Maybe),
        ("cargo test", "make test", Maybe),
        ("cargo test", "npm test", Other),
        ("make test", "npm test", Maybe),
        ("make test", "make lint test", Covers),
        ("make lint test", "make test", Maybe),
        ("bash scripts/test.sh", "./scripts/test.sh", Covers),
        // What a script does with a word is not known.
        ("./scripts/test.sh", "./scripts/test.sh unit", Maybe),
        ("./scripts/test.sh staging", "./scripts/test.sh", Maybe),
        ("just test unit", "just test unit", Covers),
        (
            "./scripts/test.sh",
            "./scripts/test.sh tests/unit/a.py",
            Narrower,
        ),
        ("python tests/test_a.py", "pytest", Maybe),
        ("pytest tests/a.py::test_x", "pytest tests/a.py", Covers),
        ("pytest tests/a.py", "python3 -m pytest -q", Covers),
        ("pytest tests/", "pytest ./tests -v", Covers),
        ("pytest", "pytest -q .", Covers),
        ("pytest tests/a", "pytest tests/ab", Other),
        ("pytest", "pytest tests/unit", Narrower),
        // That can be all of them.
        ("pytest", "pytest tests", Maybe),
        ("npx vitest run", "npx vitest run src", Maybe),
        ("node --test", "node --test 'test/**/*.test.js'", Maybe),
        // Not what is in the folders there.
        ("npx mocha 'test/**/*.js'", "npx mocha test/", Maybe),
        ("npx mocha test/a/b.js", "npx mocha test", Maybe),
        ("npx mocha test/a.js", "npx mocha test", Covers),
        (
            "npx mocha test/a/b.js",
            "npx mocha --recursive test",
            Covers,
        ),
        (
            "npx mocha 'test/**/*.js'",
            "npx mocha 'test/**/*login*.js'",
            Narrower,
        ),
        ("pytest", "python -m unittest", Maybe),
        (
            "python -m unittest tests.test_login",
            "python -m unittest tests",
            Covers,
        ),
        (
            "python -m unittest tests/test_login.py",
            "python -m unittest discover -s tests",
            Covers,
        ),
        ("go test ./pkg/...", "go test ./...", Covers),
        ("go test ./pkg", "go test ./pkg/...", Covers),
        ("go test ./pkg/...", "go test ./pkg", Narrower),
        ("go test ./...", "go test", Narrower),
        ("go test", "go test .", Covers),
        ("go test ./web", "go test ./webhook", Other),
        ("dotnet test App.sln", "dotnet test", Covers),
        ("mvn test", "mvn clean test", Covers),
        ("mvn test", "mvn -q verify", Covers),
        ("mvn verify", "mvn test", Maybe),
        ("./gradlew test", "gradle clean check", Covers),
        ("./gradlew :app:test", "./gradlew test", Covers),
        ("./gradlew test", "./gradlew :app:test", Narrower),
        ("./gradlew :web:test", "./gradlew :app:test", Other),
        ("npx nx test web", "npx nx run web:test", Covers),
        ("npx nx test web", "npx nx test api", Other),
        (
            "xcodebuild test -scheme A",
            "xcodebuild -scheme A clean test",
            Covers,
        ),
    ]);
}

#[test]
fn the_same_tests_by_their_options() {
    check(&[
        // These say nothing about which tests run.
        ("npm test", "CI=1 npm test -- --reporter=dot", Covers),
        ("npm test -- --reporter dot | tail -3", "npm test", Covers),
        ("npm test", "npm test -- --run", Covers),
        ("npx vitest --run src/a.test.ts", "npx vitest --run", Covers),
        ("npx jest", "npx jest --color always --bail 1", Covers),
        ("cargo test -- --nocapture", "cargo test", Covers),
        ("cargo test", "RUST_BACKTRACE=1 cargo test -q", Covers),
        ("pytest -x", "pytest -q --tb=short", Covers),
        ("pytest", "pytest -p no:cacheprovider -xvs", Covers),
        ("go test ./...", "go test -count=1 ./... -v", Covers),
        ("dotnet test", "dotnet test -v q", Covers),
        ("uv run pytest -x -q", "uv run pytest", Covers),
        // These too, but what comes of the tests can depend on them.
        ("npx mocha", "npx mocha -t 10000", Maybe),
        ("npx mocha -t 10000", "npx mocha -t 10000", Covers),
        ("npx jest", "npx jest --runInBand", Maybe),
        (
            "npx playwright test",
            "npx playwright test --workers=1",
            Maybe,
        ),
        ("pytest", "pytest -n auto", Maybe),
        ("pytest -n auto", "pytest -n auto -q", Covers),
        ("pytest -n auto", "pytest", Maybe),
        ("pytest", "python3 -Im pytest", Maybe),
        ("go test ./...", "go test -p 1 ./...", Maybe),
        ("dotnet test", "dotnet test --no-build -v q", Maybe),
        ("cargo test", "RUST_LOG=debug cargo test", Maybe),
        ("npm test", "TMPDIR=/tmp/x npm test", Maybe),
        ("pytest", "PYTHONPATH=src pytest", Covers),
        ("pytest", "PYTHONPATH=/opt/lib pytest", Maybe),
        // Fewer run.
        ("npm test", "npm run test -- -t login", Narrower),
        ("cargo test", "cargo test --lib", Narrower),
        ("cargo test --lib", "cargo test", Covers),
        ("cargo test --lib", "cargo test --tests", Covers),
        ("cargo test --test api", "cargo test --test web", Other),
        ("cargo test --test api", "cargo test --lib", Other),
        ("cargo test", "cargo test -- --skip=slow", Narrower),
        ("pytest", "pytest -k login", Narrower),
        ("pytest", "pytest --lf", Narrower),
        ("pytest --lf", "pytest", Covers),
        ("pytest --lf", "pytest --lf -q", Covers),
        ("pytest", "pytest --ignore=tests/slow", Narrower),
        ("pytest", "pytest -m 'not slow'", Narrower),
        ("npx vitest run", "npx vitest run --changed", Narrower),
        ("npx jest", "npx jest -o", Narrower),
        ("npx jest", "npx jest --testPathPattern login", Narrower),
        (
            "npx jest src/login.test.ts",
            "npx jest --testPathPattern login",
            Covers,
        ),
        (
            "npx playwright test",
            "npx playwright test --grep-invert=@slow",
            Narrower,
        ),
        (
            "bundle exec rspec",
            "bundle exec rspec --only-failures",
            Narrower,
        ),
        ("mix test", "mix test --stale", Narrower),
        ("swift test", "swift test --skip SlowTests", Narrower),
        ("go test ./...", "go test ./... -short", Narrower),
        ("ctest", "ctest -E slow", Narrower),
        ("mvn test", "mvn test -DskipITs", Narrower),
        ("./gradlew test", "./gradlew test -x :app:test", Narrower),
        ("make test", "make test TEST=login", Narrower),
        ("make test TEST=login", "make test TEST=signup", Other),
        ("make test PKG=core", "make test TEST=login", Maybe),
        (
            "vendor/bin/phpunit",
            "vendor/bin/phpunit --group a",
            Narrower,
        ),
        // In other ways, or others.
        (
            "npm test -- -t login",
            "npm test -- src/login.test.ts",
            Maybe,
        ),
        ("pytest -k login", "pytest tests/test_login.py", Maybe),
        ("pytest -k 'login and not slow'", "pytest -k login", Maybe),
        ("pytest -k login", "pytest -k logout", Other),
        ("pytest tests/a.py", "pytest tests/b.py -k login", Other),
        ("pytest -k login", "pytest --lf", Maybe),
        // More run, or more makes them fail.
        ("npm test", "npm test -- --coverage", Covers),
        ("npm test -- --coverage=false", "npm test", Covers),
        ("npx vitest run --coverage false", "npx vitest run", Covers),
        ("npm test -- --coverage", "npm test", Maybe),
        ("pytest --runslow", "pytest", Maybe),
        ("pytest --cov=app --cov-fail-under=80", "pytest", Maybe),
        ("cargo test -- --include-ignored", "cargo test", Maybe),
        ("cargo test", "cargo test -- --include-ignored", Covers),
        ("go test -race ./...", "go test ./...", Maybe),
        ("go test ./...", "go test -race ./...", Covers),
        // Another run.
        ("cargo test -- --ignored", "cargo test", Maybe),
        ("cargo test --release", "cargo test", Maybe),
        (
            "cargo test --features cli",
            "cargo test --features cli",
            Covers,
        ),
        ("cargo test --features cli", "cargo test", Maybe),
        ("cargo +1.80 test", "cargo test", Maybe),
        ("npx jest", "npx jest -u", Maybe),
        ("npm test", "npm test -- --config other.config.ts", Maybe),
        ("make test", "make test ARCH=arm64", Maybe),
        ("RUN_SLOW=1 pytest", "pytest", Maybe),
        ("npx nx run-many -t e2e", "npx nx run-many -t test", Maybe),
        ("docker compose exec web pytest", "pytest", Maybe),
        (
            "docker compose exec -T web pytest",
            "docker compose exec web pytest -q",
            Covers,
        ),
        // One that is not known can be any of these.
        ("pytest --smoke", "pytest", Maybe),
        ("pytest", "pytest --smoke", Maybe),
        (
            "pytest --smoke tests/a.py",
            "pytest --smoke tests/a.py",
            Covers,
        ),
        ("pytest --smoke tests/a.py", "pytest --smoke", Maybe),
        ("npm test", "npm test -- --smoke -t login", Maybe),
    ]);
}

#[test]
fn the_same_tests_by_their_packages() {
    check(&[
        ("pnpm --filter web test", "pnpm --filter api test", Other),
        (
            "pnpm --filter web test",
            "pnpm --filter @app/web test",
            Maybe,
        ),
        ("pnpm --filter web test", "pnpm -r test", Covers),
        ("pnpm -r test", "pnpm --filter web test", Narrower),
        ("npm test -w web", "npm test --workspace=web", Covers),
        ("npm test -w web", "npm test --workspaces", Covers),
        // What it runs at the root is not known.
        ("npm test -w web", "npm test", Maybe),
        ("npm test", "npm test -w web", Maybe),
        ("yarn workspace web test", "yarn workspace api test", Other),
        (
            "yarn workspace web test",
            "yarn workspaces foreach -A run test",
            Covers,
        ),
        (
            "npx turbo run test --filter=web",
            "npx turbo run test",
            Covers,
        ),
        (
            "npx turbo run test",
            "npx turbo run test --affected",
            Narrower,
        ),
        ("npx nx run-many -t test", "npx nx affected -t test", Maybe),
        ("mvn test", "mvn test -pl core", Narrower),
        ("mvn test -pl core", "mvn test -pl app", Other),
        // Cargo without a manifest that is known.
        ("cargo test", "cargo test --workspace", Covers),
        ("cargo test --workspace", "cargo test", Maybe),
        ("cargo test", "cargo test -p core", Maybe),
        ("cargo test -p core", "cargo test", Maybe),
        ("cargo test -p core", "cargo test -p app", Other),
        ("cargo test -p app-core", "cargo test -p app", Other),
        ("cargo test --package=core", "cargo test -p core", Covers),
        ("cargo test --workspace", "cargo test -p core", Narrower),
        (
            "cargo test --workspace --exclude=app",
            "cargo test --workspace",
            Covers,
        ),
        (
            "cargo test --workspace",
            "cargo test --workspace --exclude=app",
            Narrower,
        ),
        // In the package `app` of a workspace.
        ("root: cargo test --workspace", "root: cargo test", Narrower),
        ("root: cargo test -p app", "root: cargo test", Covers),
        ("root: cargo test", "root: cargo test -p app", Covers),
        ("root: cargo test -p core", "root: cargo test", Other),
        ("root: cargo test", "root: cargo test -p core", Other),
        ("root: cargo test --lib", "root: cargo test -p core", Other),
        // At the root of a workspace.
        ("all: cargo test --workspace", "all: cargo test", Covers),
        ("all: cargo test -p core", "all: cargo test", Covers),
        ("all: cargo test", "all: cargo test -p core", Narrower),
        // There is only one.
        ("one: cargo test --workspace", "one: cargo test", Covers),
        ("one: cargo test", "one: cargo test -p one", Covers),
        // The one starts a program for each test.
        ("cargo nextest run", "cargo test", Maybe),
        ("cargo test", "cargo nextest run", Maybe),
    ]);
}

#[test]
fn the_same_tests_in_another_folder() {
    check(&[
        ("web: npm test", "api: npm test", Other),
        ("web: npm test", "npm test", Maybe),
        ("npm test", "web: npm test", Maybe),
        ("web: pytest tests", "pytest web/tests", Maybe),
        ("web: pytest tests", "pytest web/tests -k login", Maybe),
        ("web: go test", "go test ./...", Maybe),
        ("web: go test ./a", "go test ./web/a", Maybe),
        ("web: npm test", "api: make test", Maybe),
    ]);
    // The folder is not known.
    let unknown = Scope {
        folder: None,
        ..of("npm test")
    };
    assert_eq!(unknown.rerun_of(&of("npm test")), Maybe);
    assert_eq!(of("npm test").rerun_of(&unknown), Maybe);
}

#[test]
fn the_same_checks() {
    check(&[
        ("npm run lint", "npm run lint", Covers),
        ("npm run lint", "npm run typecheck", Other),
        ("npx tsc --noEmit", "npm run check", Maybe),
        ("npx tsc --noEmit", "npx eslint .", Other),
        ("npx eslint . --max-warnings 0", "npx eslint .", Maybe),
        ("npx eslint .", "npx eslint . --fix", Covers),
        ("npx eslint .", "npx eslint src/a.ts", Narrower),
        ("ruff check .", "ruff check src/a.py", Narrower),
        ("cargo clippy -- -D warnings", "cargo clippy", Maybe),
        ("cargo clippy", "cargo clippy -- -D warnings", Covers),
        ("cargo check", "cargo clippy", Covers),
        ("cargo clippy", "cargo check", Maybe),
        ("cargo build", "cargo test", Covers),
        ("cargo build", "cargo test login", Covers),
        ("cargo build", "cargo test --lib", Other),
        ("cargo build --release", "cargo test", Maybe),
        ("root: cargo build -p core", "root: cargo test", Other),
        ("root: cargo build", "root: cargo test --workspace", Covers),
        ("cargo clippy", "cargo test", Other),
        ("go build ./...", "go test ./...", Covers),
        ("go build ./...", "go test ./web", Other),
        ("go vet ./...", "go test ./...", Other),
        ("npm run build", "npm test", Other),
    ]);
}

#[test]
fn the_values_of_what_a_command_names() {
    let each = |names: &str| format!("for t in {names}; do pytest tests/$t.py; done");
    check(&[
        ("pytest tests/a.py", "T=tests/a.py; pytest $T", Covers),
        ("pytest tests/a.py", "T=tests/b.py; pytest $T", Other),
        ("T=a; pytest tests/$T.py", "T=b; pytest tests/$T.py", Other),
        (&each("a b"), "pytest tests/a.py tests/b.py", Covers),
        (&each("a b"), &each("b a"), Covers),
        (&each("a b"), &each("a"), Narrower),
        (&each("a b"), &each("c"), Other),
        (
            "pytest tests/x.py",
            &each("a b c d e f g h i j k l m n o p q r"),
            Maybe,
        ),
        (
            "python -m unittest tests.test_b",
            "for t in a b; do python -m unittest tests.test_$t; done",
            Covers,
        ),
        (
            "go test ./web",
            "for p in web api; do go test ./$p; done",
            Covers,
        ),
        ("pytest -k b", "for t in a b; do pytest -k $t; done", Covers),
        (
            "cargo test --test b",
            "for t in a b; do cargo test --test $t; done",
            Covers,
        ),
        // Not known, and it can be something else each time.
        ("pytest $FILES", "pytest $FILES", Maybe),
        ("pytest $FILES", "pytest", Maybe),
        ("pytest $FILES", "pytest tests/a.py", Maybe),
        ("pytest tests/a.py", "pytest $FILES", Maybe),
        ("pytest", "pytest $FILES", Maybe),
        ("pytest", "pytest $(git diff --name-only)", Maybe),
        ("pytest tests/a.py", "pytest `cat failed.txt`", Maybe),
        (
            "while read t; do pytest $t; done",
            "pytest tests/a.py",
            Maybe,
        ),
        // The end of a pattern.
        (
            "go test -run 'TestA$' ./...",
            "go test -run 'TestB$' ./...",
            Other,
        ),
    ]);
}

#[test]
fn a_run_of_several_is_the_sum_of_its_parts() {
    let parts = |command: &str| {
        let parts = of(command).parts().into_iter();
        parts.collect::<Vec<Scope>>()
    };
    assert_eq!(parts("npm test"), [of("npm test")]);
    assert_eq!(
        parts("npx vitest run a.test.ts b.test.ts"),
        [
            of("npx vitest run a.test.ts"),
            of("npx vitest run b.test.ts")
        ]
    );
    assert_eq!(
        parts("cargo test -p a -p b login"),
        [of("cargo test -p a login"), of("cargo test -p b login")]
    );
}

#[test]
fn the_files_that_a_run_is_about() {
    let is_about = |command: &str, path: &str| {
        let (scope, path) = (of(command), Path::new(path));
        scope.knows(path, &[]) && scope.is_around(path)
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

/// Whether the tests in a file can be among those that ran.
#[test]
fn the_test_files_that_a_run_can_read() {
    let can_run = |command: &str, path: &str| of(command).can_run(Path::new(path));
    for (command, path) in [
        ("npm test", "/app/src/a.test.ts"),
        ("npx vitest run src", "/app/src/a.test.ts"),
        ("npx vitest run a.test.ts", "/app/src/a.test.ts"),
        ("npx jest 'src/(a|b)'", "/app/web/c.test.ts"),
        ("pytest tests/test_a.py", "/app/tests/test_a.py"),
        ("go test ./web/...", "/app/web/api/a_test.go"),
        ("cargo test login", "/app/src/a.rs"),
        // It names a folder of another place.
        ("web: pytest ../tests", "/app/tests/test_a.py"),
        (
            "web: python3 -m unittest discover -s /app/api/tests",
            "/app/api/tests/test_a.py",
        ),
        ("web: npx vitest run --dir=/app/api", "/app/api/a.test.ts"),
    ] {
        assert!(can_run(command, path), "{command}: {path}");
    }
    for (command, path) in [
        ("web: npm test", "/app/api/a.test.ts"),
        ("npx vitest run src/b.test.ts", "/app/src/a.test.ts"),
        ("pytest tests/test_b.py", "/app/tests/test_a.py"),
        ("go test ./web", "/app/api/a_test.go"),
    ] {
        assert!(!can_run(command, path), "{command}: {path}");
    }
}

/// Whether all tests ran that can be about a file.
#[test]
fn the_part_of_the_tests_that_ran() {
    let part = |command: &str, path: &str| {
        // `core:/app/root/core/a.rs`: in the package `core`
        let (package, path) = path.split_once(':').unwrap_or(("", path));
        let path = Some(path).filter(|path| !path.is_empty()).map(Path::new);
        let package = Some(package).filter(|package| !package.is_empty());
        of(command).part_for(path, package)
    };
    for (command, path) in [
        ("npm test", "/app/src/a.ts"),
        ("npm test", ""),
        ("npm test -- --coverage --reporter dot", "/app/src/a.ts"),
        // All tests of a folder, or of the file itself.
        ("pytest tests", "/app/src/a.py"),
        ("pytest tests/", ""),
        ("pytest web/tests", "/app/web/a.py"),
        ("python -m unittest discover -s tests", "/app/src/a.py"),
        ("npx mocha 'test/**/*.test.js'", "/app/src/a.js"),
        ("npx vitest run web", "/app/web/a.ts"),
        ("npx vitest run a.test.ts", "/app/a.test.ts"),
        ("npx vitest related src/a.ts", "/app/src/a.ts"),
        ("go test ./...", "/app/web/a.go"),
        ("go test ./web", "/app/web/a.go"),
        ("go test", "/app/a.go"),
        ("dotnet test App.sln", "/app/src/a.cs"),
        // Of its package.
        ("npm test -w web", "/app/web/a.ts"),
        ("pnpm --filter @app/web test", "/app/packages/web/a.ts"),
        ("mvn test -pl web", "/app/web/src/A.java"),
        ("./gradlew :app:test", "/app/app/src/a.kt"),
        ("root: cargo test", "app:/app/root/src/a.rs"),
        ("root: cargo test -p core", "core:/app/root/core/a.rs"),
        ("root: cargo test --workspace", "core:/app/root/core/a.rs"),
        ("all: cargo test", "core:/app/all/core/a.rs"),
        // Which package it is in is not known.
        ("cargo test", "/app/core/a.rs"),
        ("cargo test -p core", "/app/core/a.rs"),
        // The file of tests that was edited.
        ("cargo test --test login", "/app/tests/login.rs"),
        ("cargo test --test login --test cart", "/app/tests/cart.rs"),
        ("cargo test --tests", "/app/tests/login.rs"),
        ("cargo nextest run --test login", "/app/tests/login/main.rs"),
        (
            "root: cargo test -p core --test login",
            "core:/app/root/core/tests/login.rs",
        ),
        // In one environment.
        ("tox -e py312", "/app/src/a.py"),
        // A linter with fewer rules checks all files.
        ("npx eslint . --quiet", "/app/src/a.ts"),
        ("npx eslint src/a.ts", "/app/src/a.ts"),
    ] {
        assert_eq!(part(command, path), None, "{command}: {path}");
    }
    for (command, path) in [
        ("npx vitest run src/a.test.ts", "/app/src/a.ts"),
        ("npx vitest run src/a.test.ts", ""),
        ("npm test -- -t login", "/app/src/a.ts"),
        ("pytest tests/unit", "/app/src/a.py"),
        ("pytest --lf", "/app/src/a.py"),
        ("pytest tests/a.py::test_x", "/app/tests/a.py"),
        ("pytest --smoke tests/a.py", "/app/src/a.py"),
        ("pytest web/tests", "/app/api/a.py"),
        ("cargo test login", "/app/login/src/a.rs"),
        ("cargo test --lib", "/app/src/a.rs"),
        ("cargo test --lib", "/app/tests/login.rs"),
        ("cargo test --test login", "/app/src/login.rs"),
        ("cargo test --test login", "/app/src/main.rs"),
        ("cargo test --test login", "/app/tests/cart.rs"),
        ("cargo test --test login", "/app/tests/common/mod.rs"),
        ("cargo test --test login fails", "/app/tests/login.rs"),
        (
            "cargo test --test login -- --skip fails",
            "/app/tests/login.rs",
        ),
        ("cargo test --test login", ""),
        ("go test ./web", "/app/web/api/a.go"),
        ("go test", "/app/web/a.go"),
        ("go test", ""),
        ("npm test -w web", "/app/api/a.ts"),
        ("npm test -w web", ""),
        ("cargo test --workspace --exclude app", "/app/core/a.rs"),
        ("make test TEST=login", "/app/src/a.c"),
        ("./scripts/test.sh unit", "/app/src/a.c"),
        ("python tests/test_a.py", "/app/src/a.py"),
        ("npx playwright test --project chromium", "/app/src/a.ts"),
        ("for t in a b; do npx vitest run $t; done", "/app/src/a.ts"),
        ("npx eslint src/b.ts", "/app/src/a.ts"),
    ] {
        assert_eq!(part(command, path), Some(Part::Chosen), "{command}: {path}");
    }
    for (command, path, package) in [
        ("root: cargo test", "core:/app/root/core/a.rs", "app"),
        ("root: cargo test -p core", "app:/app/root/src/a.rs", "core"),
        ("root/core: cargo clippy", "app:/app/root/src/a.rs", "core"),
        (
            "root: cargo test -p core --test login",
            "app:/app/root/tests/login.rs",
            "core",
        ),
    ] {
        let expected = Some(Part::Package(package.to_string()));
        assert_eq!(part(command, path), expected, "{command}: {path}");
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

/// Runs of a script or a target whose name says which tests it runs.
#[test]
fn a_script_for_some_of_the_tests() {
    let part = |command: &str, path: &str| of(command).part_for(Some(Path::new(path)), None);
    for (command, path, script) in [
        ("npm run test:unit", "/app/src/a.ts", "test:unit"),
        ("npm run test:cards", "/app/src/a.ts", "test:cards"),
        ("make test-api", "/app/web/a.c", "make test-api"),
        (
            "./scripts/test-api.sh",
            "/app/web/a.c",
            "scripts/test-api.sh",
        ),
        (
            "./gradlew integrationTest",
            "/app/src/A.java",
            "gradle integrationTest",
        ),
    ] {
        let expected = Some(Part::Script(script.to_string()));
        assert_eq!(part(command, path), expected, "{command}: {path}");
    }
    for (command, path) in [
        ("npm run test:ci", "/app/src/a.ts"),
        ("npm run test:web", "/app/packages/web/a.ts"),
        ("yarn test:jest", "/app/src/a.ts"),
        ("make test-api", "/app/api/a.c"),
        ("./run-tests.sh", "/app/src/a.c"),
        ("./gradlew testDebugUnitTest", "/app/src/A.java"),
    ] {
        assert_eq!(part(command, path), None, "{command}: {path}");
    }
}

#[test]
fn runs_that_build_nothing() {
    use Old::*;
    for (command, expected) in [
        ("dotnet test --no-build", Some(Build)),
        ("ctest --test-dir build", Some(Build)),
        ("build: make test", Some(Build)),
        ("node --test dist/a.test.js", Some(Build)),
        ("node --test dist", Some(Build)),
        ("npx mocha build/test", Some(Build)),
        ("xcodebuild test-without-building -scheme App", Some(Build)),
        ("./build/unit_tests", Some(Build)),
        ("./unit_tests", Some(Program)),
        // It is code as it is, or it is built first.
        ("ctest --build-and-test . build", None),
        ("dotnet test", None),
        ("make test", None),
        ("./run-tests.sh", None),
        ("node --test test/dist.test.js", None),
        ("npx vitest run dist", None),
        ("python3 build/test_a.py", None),
        ("cargo test build", None),
        ("pytest build", None),
    ] {
        assert_eq!(of(command).old, expected, "{command}");
    }
}

/// The folder whose tests a run names, and not those of the folders in it.
#[test]
fn the_folder_that_the_tests_are_beside() {
    for (command, path, expected) in [
        ("pytest tests", "/app/api/a.py", Some("/app")),
        ("pytest tests api/tests", "/app/api/a.py", Some("/app/api")),
        ("tests: pytest", "/app/api/a.py", Some("/app")),
        ("node --test test", "/app/api/a.js", Some("/app")),
        // All that are in there, or nothing is named.
        ("pytest", "/app/api/a.py", None),
        ("pytest api", "/app/api/a.py", None),
        ("pytest tests api", "/app/api/a.py", None),
        ("npx vitest run test", "/app/api/a.ts", None),
        ("go test ./...", "/app/api/a.go", None),
    ] {
        let found = of(command).tests_beside(Path::new(path));
        assert_eq!(
            found.as_deref(),
            expected.map(Path::new),
            "{command}: {path}"
        );
    }
}

#[test]
fn the_language_that_a_file_is_about() {
    for (path, expected) in [
        ("/app/src/a.ts", Some("JavaScript")),
        ("/app/package.json", Some("JavaScript")),
        ("/app/web/pnpm-lock.yaml", Some("JavaScript")),
        ("/app/pyproject.toml", Some("Python")),
        ("/app/Cargo.toml", Some("Rust")),
        ("/app/go.mod", Some("Go")),
        ("/app/Gemfile.lock", Some("Ruby")),
        ("/app/data/a.json", None),
        ("/app/Makefile", None),
    ] {
        assert_eq!(language_about(Path::new(path)), expected, "{path}");
    }
}
