use super::super::super::review_places::Manifest;
use super::super::super::shell_edits::{acts, Does};
use super::*;

/// Of the run in `command`, which starts in `/app`: `web: npm test` for one in
/// `/app/web`.
fn of(command: &str) -> Scope {
    let (folder, command) = command.split_once(": ").unwrap_or(("", command));
    let folder = Path::new("/app").join(folder);
    let mut acts = acts(command, Some(&folder), None).into_iter();
    let run = acts.find(|act| act.does == Does::Run).expect(command);
    let segment = &run.run.expect(command);
    let scope = Scope::of(segment, &run.around, run.folder, |_| Manifest::Unknown);
    scope.expect(command)
}

/// In a project with the folders `web` and `api`.
fn set(command: &str) -> TestSet {
    TestSet::of(&of(command), |name| matches!(name, "web" | "api"))
}

#[test]
fn whether_a_run_has_the_suite_of_another() {
    // `(the first, a later one, whether that has all suites of the first)`
    for (first, later, expected) in [
        ("npm test", "npm run test:ci", true),
        ("npm run test:unit", "npm test", true),
        ("npm run test:e2e", "npm test", false),
        ("npm test", "npm run test:e2e", true),
        ("npm run test:web", "npm run test:api", true),
        ("node e2e/run.mjs", "npm test", false),
        ("npm run verify", "npm test", true),
        ("make test", "make test e2e", true),
        ("make test e2e", "make test", false),
        ("pytest -k login tests/a.py", "pytest", true),
        ("pytest --runslow", "pytest", false),
        ("pytest -x --lf", "pytest", true),
        ("pytest -m slow", "pytest", false),
        ("pytest -m 'not slow'", "pytest", true),
        ("tox -e py312", "tox", true),
        ("tox -e e2e", "tox", false),
        ("TEST_DB=x pytest", "pytest", false),
        ("TZ=UTC NODE_ENV=test npm test", "npm test", true),
        ("pytest -c other.ini", "pytest", false),
        ("pytest -c pytest.ini", "pytest", true),
        ("pytest", "pytest -c other.ini", false),
        ("pytest -o cache_dir=/tmp/x", "pytest", true),
        ("pytest -o addopts=", "pytest", false),
        ("cargo test --features x", "cargo test", false),
        ("cargo test", "cargo test --features x", true),
        ("cargo test -- --ignored", "cargo test", false),
        ("cargo test --release --target x", "cargo test", true),
        ("cargo +nightly test -Z x", "cargo test", true),
        ("go test -tags e2e ./...", "go test ./...", false),
        ("GOFLAGS=-tags=e2e go test ./...", "go test ./...", false),
        ("GOFLAGS=-mod=mod go test ./...", "go test ./...", true),
        ("mvn verify", "mvn test", false),
        ("mvn test", "mvn install", true),
        ("mvn test -Pit", "mvn test", false),
        ("./gradlew check", "./gradlew test", false),
        ("./gradlew jvmTest", "./gradlew test", true),
        ("dotnet test -c Release", "dotnet test", true),
        ("npx vitest run -c e2e.config.ts", "npx vitest run", false),
        ("npx vitest run --typecheck", "npx vitest run", false),
        ("npx vitest run --pool forks", "npx vitest run", true),
        ("npx mocha --recursive", "npx mocha", false),
    ] {
        assert_eq!(set(later).holds(&set(first)), expected, "{first} > {later}");
    }
}

#[test]
fn whether_a_suite_is_about_a_file() {
    let browser = |command: &str| command.contains("playwright");
    let is_about =
        |command: &str, path: &str| set(command).is_about(Path::new(path), browser(command));
    for (command, path) in [
        ("npm test", "src/a.ts"),
        ("npm test", "src/a.test.ts"),
        ("npm test", "src/browser/a.test.ts"),
        ("npx playwright test", "src/a.ts"),
        ("npx playwright test", "e2e/a.spec.ts"),
        ("npx playwright test", "tests/a.spec.ts"),
        ("npx playwright test", "src/a.e2e.ts"),
        ("npm test", "src/browser.ts"),
        ("npm run test:web", "web/a.ts"),
        ("npm run test:e2e", "src/a.ts"),
        ("npm run test:e2e", "test/e2e/a.ts"),
        ("npm test", "test/e2e/data.json"),
    ] {
        assert!(is_about(command, path), "{command}: {path}");
    }
    for (command, path) in [
        ("npm test", "e2e/a.spec.ts"),
        ("npm test", "src/a.e2e.ts"),
        ("npm test", "src/a.cy.ts"),
        ("npx playwright test", "src/a.test.ts"),
        ("npx playwright test", "src/browser/a.test.ts"),
        ("npm run test:web", "api/a.ts"),
        ("npm run test:e2e", "test/a.test.ts"),
    ] {
        assert!(!is_about(command, path), "{command}: {path}");
    }
}

#[test]
fn whether_a_run_leaves_out_a_folder_of_tests() {
    let misses = |first: &str, later: &str, path: &str| {
        of(later).misses_tests_of(&of(first), Some(Path::new(path)), Path::new("/app"))
    };
    for (first, later, path) in [
        ("node --test integration", "node --test test", "/app/a.js"),
        ("pytest tests checks", "pytest tests", "/app/a.py"),
        ("tests/slow: pytest", "tests/fast: pytest", "/app/a.py"),
        ("pytest web/tests", "pytest api/tests", "/app/web/a.py"),
        ("python3 checks/test_all.py", "pytest tests", "/app/a.py"),
    ] {
        assert!(misses(first, later, path), "{first} > {later}");
    }
    for (first, later, path) in [
        ("node --test test/a.js", "node --test test", "/app/a.js"),
        ("node --test integration", "node --test", "/app/a.js"),
        (
            "npx vitest run test/unit",
            "npx vitest run test",
            "/app/a.ts",
        ),
        // It is about another folder, or its name is not that of tests.
        ("pytest web/tests", "pytest api/tests", "/app/api/a.py"),
        ("pytest web", "pytest api", "/app/web/a.py"),
        // One test does not depend on another.
        (
            "node --test integration",
            "node --test test",
            "/app/test/a.js",
        ),
        // These are names of tests.
        ("cargo test checks", "cargo test tests", "/app/a.rs"),
    ] {
        assert!(!misses(first, later, path), "{first} > {later}");
    }
}

#[test]
fn tests_that_are_there_only_for_a_while() {
    let is_for_a_while = |command: &str| {
        let is_gone = |path: &Path| path.starts_with("/app/scratch");
        of(command).is_for_a_while(Path::new("/app"), is_gone)
    };
    for command in [
        "node --test /tmp/x/a.test.mjs",
        "node --test scratch/a.test.mjs scratch/b.test.mjs",
        "python3 scratch/test_a.py",
    ] {
        assert!(is_for_a_while(command), "{command}");
    }
    for command in [
        "npm test",
        "node --test scratch/a.test.mjs test/a.test.mjs",
        "pytest",
        "cargo test scratch",
    ] {
        assert!(!is_for_a_while(command), "{command}");
    }
}

#[test]
fn settings_that_a_tool_takes_anyway() {
    for path in [
        "vitest.config.ts",
        "./vite.config.js",
        "pytest.ini",
        "setup.cfg",
        ".mocharc.json",
        "phpunit.xml.dist",
        "pyproject.toml",
    ] {
        assert!(is_usual_config(path), "{path}");
    }
    for path in [
        "vitest.e2e.config.ts",
        "e2e/playwright.config.ts",
        "integration.ini",
        "",
    ] {
        assert!(!is_usual_config(path), "{path}");
    }
}
