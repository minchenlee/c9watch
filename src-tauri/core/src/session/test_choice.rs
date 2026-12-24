//! Which tests run can change though each of them is still there by its name:
//! the settings leave out its file, a condition is before it, or a row is gone
//! from the table that it reads. For the review card
//! ([`super::skipped_tests`]).
//!
//! What such a change does is not in the record. So a line that can decide it
//! is enough here, and then only the numbers of tests tell that none is
//! missing.

use super::review::is_test_path;
use super::review_rules::pattern;
use super::review_scope::language_of;
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

/// A file with lines that can decide which tests run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chooses {
    /// The settings of a tool or a project, among them those of the tests.
    Settings(Settings),
    /// All that is in it is about which tests there are: `pytest.ini`,
    /// `pnpm-workspace.yaml`.
    Selection(Settings),
    /// Tests, and what they share.
    Tests(Tests),
    /// Code that can have tests in it: `src/login.rs`.
    Modules,
    /// What tests read: `tests/cases.json`.
    Data,
}

/// Whose settings, by the language of its tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Settings {
    JavaScript,
    Python,
    Rust,
    Go,
    Swift,
    Ruby,
    Php,
    DotNet,
    /// `Makefile`, `build.gradle`: of any.
    Any,
}

/// How a condition can be before a test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tests {
    /// A test is made by a call or a statement: `if (full) it('logs in', …)`.
    InSteps,
    /// It is a function of its own, which no `if` is around.
    Declared,
}

/// The lines of one text that can decide it, and how many things are in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Choices {
    lines: Vec<String>,
    /// Lines, brackets and commas: `[1, 2],` is a row of a table.
    items: usize,
}

impl Settings {
    /// Those in the file `name`, which is in lower case, and whether all of it
    /// is about the tests.
    fn of(name: &str) -> Option<(Self, bool)> {
        let is_config = |tool: &&str| {
            let rest = name.strip_prefix(tool);
            rest.is_some_and(|rest| rest.starts_with('.'))
        };
        let of_node = [
            "vitest.config",
            "vite.config",
            "jest.config",
            "jest.preset",
            "playwright.config",
            "cypress.config",
            "karma.conf",
            "ava.config",
            "wdio.conf",
            "web-test-runner.config",
        ];
        let whole_of_node = ["vitest.workspace", "vitest.projects", ".mocharc"];
        Some(match name {
            "package.json" | "nx.json" | "project.json" | "turbo.json" | "bunfig.toml"
            | "deno.json" | "deno.jsonc" | "cypress.json" => (Self::JavaScript, false),
            "pnpm-workspace.yaml"
            | "lerna.json"
            | ".taprc"
            | ".vitestignore"
            | ".jestignore"
            | ".testignore" => (Self::JavaScript, true),
            _ if of_node.iter().any(&is_config) => (Self::JavaScript, false),
            _ if whole_of_node.iter().any(is_config) => (Self::JavaScript, true),
            "tox.ini" | "tox.toml" | "setup.cfg" | "pyproject.toml" | "conftest.py"
            | "noxfile.py" => (Self::Python, false),
            "pytest.ini" | ".pytest.ini" | "pytest.toml" | ".pytest.toml" | "unittest.cfg" => {
                (Self::Python, true)
            }
            "cargo.toml" => (Self::Rust, false),
            "nextest.toml" => (Self::Rust, true),
            "go.work" => (Self::Go, true),
            "package.swift" => (Self::Swift, false),
            "rakefile" => (Self::Ruby, false),
            ".rspec" => (Self::Ruby, true),
            "phpunit.xml" | "phpunit.xml.dist" | "phpunit.dist.xml" => (Self::Php, true),
            "directory.build.props" => (Self::DotNet, false),
            "makefile" | "gnumakefile" | "justfile" | "taskfile.yml" | "taskfile.yaml"
            | "build.gradle" | "build.gradle.kts" | "gradle.properties" | "pom.xml"
            | "build.sbt" | "mix.exs" | "cmakelists.txt" | "meson.build" | "build.bazel"
            | ".bazelrc" => (Self::Any, false),
            "settings.gradle"
            | "settings.gradle.kts"
            | "testng.xml"
            | "test_helper.exs"
            | "ctestcustom.cmake"
            | ".bazelignore" => (Self::Any, true),
            _ => match name.rsplit_once('.')?.1 {
                "xctestplan" => (Self::Swift, true),
                "csproj" | "fsproj" | "vbproj" | "sln" | "slnx" => (Self::DotNet, false),
                "runsettings" => (Self::DotNet, true),
                "mk" => (Self::Any, false),
                _ => return None,
            },
        })
    }

    /// The name of a file with code that these tests can be about. `None`: any.
    pub fn example(self) -> Option<&'static str> {
        Some(match self {
            Self::JavaScript => "a.ts",
            Self::Python => "a.py",
            Self::Rust => "a.rs",
            Self::Go => "a.go",
            Self::Swift => "a.swift",
            Self::Ruby => "a.rb",
            Self::Php => "a.php",
            Self::DotNet => "a.cs",
            Self::Any => return None,
        })
    }
}

impl Chooses {
    /// What the lines of the file at `path` can do. `None`: nothing.
    pub fn of(path: &str) -> Option<Self> {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let name = name.to_ascii_lowercase();
        match Settings::of(&name) {
            Some((settings, true)) => return Some(Self::Selection(settings)),
            Some((settings, false)) => return Some(Self::Settings(settings)),
            None => {}
        }
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        let is_of_data = |part: &str| matches!(part, "testdata" | "fixtures" | "__fixtures__");
        let is_code = language_of(Path::new(&name)).is_some();
        if !is_test_path(path) && (is_code || !path.split(['/', '\\']).any(is_of_data)) {
            return (extension == "rs").then_some(Self::Modules);
        }
        Some(match extension {
            "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "svelte" | "vue"
            | "py" | "rb" | "php" | "lua" | "ex" | "exs" | "dart" | "sh" | "bash" | "bats"
            | "pl" | "t" | "r" | "jl" => Self::Tests(Tests::InSteps),
            "go" | "rs" | "java" | "kt" | "kts" | "scala" | "groovy" | "cs" | "fs" | "vb"
            | "swift" | "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "m" | "mm" | "zig" => {
                Self::Tests(Tests::Declared)
            }
            // What a test compares with.
            "snap" => return None,
            _ => Self::Data,
        })
    }

    /// Whose settings they are.
    pub fn settings(self) -> Option<Settings> {
        match self {
            Self::Settings(settings) | Self::Selection(settings) => Some(settings),
            _ => None,
        }
    }

    /// Whether a command that says `text` can have changed such a line of the
    /// file.
    pub fn is_in(self, text: &str) -> bool {
        match self {
            Self::Data => true,
            Self::Modules => ["mod ", "cfg", "#["].iter().any(|word| text.contains(word)),
            Self::Tests(_) if text.starts_with("chmod ") => true,
            _ => text.lines().any(|line| self.is_one(line)),
        }
    }

    /// Whether `line` of the file can decide it.
    fn is_one(self, line: &str) -> bool {
        /// In the settings of any tool.
        static SETTING: LazyLock<Regex> = LazyLock::new(|| {
            pattern(
                r"(?xi)
                (?:^|[^a-z]) (?:pre|post|auto)? tests? (?:[^a-z]|$)
                | test (?:path|match|regex|ignore|name|dir|file|pattern|target|class|set|group)
                | exclu | inclu | ignor | omit | skip | \bonly | filter | pattern | \bmatch
                | \bmembers?\b | workspace | \bprojects?\b | \bspecs?\b
                | addopts | collect | select | \bretr(?:y|ies)\b | enabled | disabled
                | \btags?\b | \bgroups?\b | categor | \bmarkers\b | norecursedirs
                | python_(?:files|classes|functions) | required-features | ^\s*default\s*=
                | \bharness\b | \bbail\b | fail_?-?fast | maxfail | passwithnotests
                | \bscripts\b | \|\|\s*(?:true|:|exit\s+0) | ;\s*(?:true|exit\s+0)\b",
            )
        });
        /// One of a list, which can be that of the packages.
        static ITEM: LazyLock<Regex> =
            LazyLock::new(|| pattern(r#"^\s*(?:-\s+)?["'][^"'<>=~^]+["'],?\s*$"#));
        /// A tool that runs tests, where the settings start it.
        static TOOL: LazyLock<Regex> = LazyLock::new(|| {
            pattern(
                r"(?x)
                \b(?:vitest|jest|mocha|ava|tap|tape|jasmine|karma|playwright|cypress|wtr
                | pytest|unittest|nose2|tox|nox|nextest|rspec|minitest|phpunit|pest|ctest
                | gotestsum|bats)\b",
            )
        });
        /// Before a test, or around it.
        static CONDITION: LazyLock<Regex> = LazyLock::new(|| {
            pattern(
                r#"(?x)
                process\.env | import\.meta\.env | \benviron\b | \bgetenv\b | \bGetenv\b
                | \bENV\b | sys\.platform | platform\.system | runtime\.GOOS
                | //\s*\+build | //go:build | /\* | \*/ | "{3} | '{3} | <!--
                | \#!?\[\s*(?:cfg|case|values|should_panic|path|test_case)
                | \bcfg!
                | @(?:Tag|Tags|Category|Enabled\w*|Disabled\w*|Ignore\w*|Suite\w*|Select\w*)\b
                | @(?:Include\w*|Exclude\w*|\w+Source|Rule|Assum\w*)\b
                | \[(?:InlineData|TestCase|MemberData|ClassData|Trait|Category|Explicit|Platform)
                | \bparametri[sz]e | importorskip | collect_ignore | __test__ | pytestmark
                | \bload_tests\b | expectedFailure | \bxfail\b | \bassume\w*
                | \b(?:class|suite)\s | \brange\b | \breturn\s*;?\s*$
                | \.(?:runIf|skipIf|fails|failing|todo|each|forEach|map|filter|slice|splice)\b"#,
            )
        });
        /// A statement around a test.
        static STEP: LazyLock<Regex> =
            LazyLock::new(|| pattern(r"\b(?:if|unless|for|while|switch|case|when|elif|else)\b"));
        /// Which files with tests there are.
        static MODULE: LazyLock<Regex> = LazyLock::new(|| {
            pattern(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s|#!?\[\s*(?:cfg|path)|\binclude!")
        });
        let has = |pattern: &Regex| pattern.is_match(line);
        match self {
            Self::Selection(_) => true,
            // `"vitest": "^3.0.0"` is the version of it.
            Self::Settings(Settings::JavaScript) => {
                let value = line.split_once(':').map_or(line, |(_, value)| value);
                has(&SETTING) || has(&ITEM) || TOOL.is_match(value)
            }
            // `serde = { workspace = true }`
            Self::Settings(Settings::Rust) if line.replace(' ', "").contains("workspace=true") => {
                false
            }
            Self::Settings(_) => has(&SETTING) || has(&ITEM) || has(&TOOL),
            Self::Tests(tests) => {
                has(&CONDITION) || (tests == Tests::InSteps && !is_text(line) && has(&STEP))
            }
            Self::Modules => has(&MODULE) && line.trim() != "#[cfg(test)]",
            Self::Data => has(&SETTING),
        }
    }
}

impl Choices {
    pub fn read(&mut self, chooses: Chooses, line: &str) {
        let text = line.trim();
        if text.is_empty() {
            return;
        }
        self.items += 1 + text.matches(['(', '[', '{', ',']).count();
        if chooses.is_one(line) {
            self.lines.push(text.to_string());
        }
    }

    /// Whether other tests can run when `now` is in the place of this text.
    pub fn differ_from(&self, now: &Self, chooses: Chooses) -> bool {
        let sorted = |choices: &Self| {
            let mut lines = choices.lines.clone();
            lines.sort_unstable();
            lines
        };
        let (old, new) = (sorted(self), sorted(now));
        match chooses {
            Chooses::Settings(_) | Chooses::Selection(_) => old != new,
            Chooses::Tests(_) | Chooses::Data => old != new || now.items < self.items,
            // A module more takes no tests away.
            Chooses::Modules => {
                let is_gone = old.iter().any(|line| !new.contains(line));
                let is_condition = |line: &&String| line.starts_with('#');
                let is_new = |line: &String| !old.contains(line);
                is_gone || new.iter().filter(is_condition).any(is_new)
            }
        }
    }
}

/// Whether `line` is only the title of a test or a comment, with words that
/// are no code: `it('fails if it is empty', () => {`.
fn is_text(line: &str) -> bool {
    static TEXT: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r#"(?x)^\s* (?: //|\#\s|\*
            | (?:it|test|describe|context|specify|scenario) (?:\.\w+)* \s*\(?\s* ['"`] )"#,
        )
    });
    TEXT.is_match(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether other tests can run after the text `old` of the file at `path`
    /// became `new`.
    fn can_change(path: &str, old: &str, new: &str) -> bool {
        let Some(chooses) = Chooses::of(path) else {
            return false;
        };
        let read = |text: &str| {
            let mut choices = Choices::default();
            text.lines().for_each(|line| choices.read(chooses, line));
            choices
        };
        read(old).differ_from(&read(new), chooses)
    }

    #[test]
    fn the_files_that_can_choose_the_tests() {
        use Settings::*;
        for (path, expected) in [
            ("vitest.config.ts", Some(Chooses::Settings(JavaScript))),
            ("web/package.json", Some(Chooses::Settings(JavaScript))),
            ("pnpm-workspace.yaml", Some(Chooses::Selection(JavaScript))),
            ("pyproject.toml", Some(Chooses::Settings(Python))),
            ("tests/conftest.py", Some(Chooses::Settings(Python))),
            ("pytest.ini", Some(Chooses::Selection(Python))),
            ("Cargo.toml", Some(Chooses::Settings(Rust))),
            ("app/build.gradle.kts", Some(Chooses::Settings(Any))),
            ("settings.gradle.kts", Some(Chooses::Selection(Any))),
            ("Makefile", Some(Chooses::Settings(Any))),
            (
                "App.Tests/App.Tests.csproj",
                Some(Chooses::Settings(DotNet)),
            ),
            ("src/login.test.ts", Some(Chooses::Tests(Tests::InSteps))),
            ("tests/test_login.py", Some(Chooses::Tests(Tests::InSteps))),
            ("login_test.go", Some(Chooses::Tests(Tests::Declared))),
            ("src/login.rs", Some(Chooses::Modules)),
            ("tests/cases.json", Some(Chooses::Data)),
            ("pkg/testdata/cases.txt", Some(Chooses::Data)),
            ("src/login.ts", None),
            ("data/cases.json", None),
            ("test/__snapshots__/a.test.ts.snap", None),
        ] {
            assert_eq!(Chooses::of(path), expected, "{path}");
        }
    }

    #[test]
    fn changes_that_can_leave_tests_out() {
        for (path, old, new) in [
            (
                "vitest.config.ts",
                "  test: {",
                "  test: {\n    exclude: ['a.test.ts'],",
            ),
            (
                "package.json",
                "\"test\": \"vitest run\",",
                "\"test\": \"echo ok\",",
            ),
            (
                "package.json",
                "\"packages/a\",\n\"packages/b\"",
                "\"packages/a\"",
            ),
            ("pnpm-workspace.yaml", "  - packages/*", "  - packages/a"),
            (
                "pyproject.toml",
                "[tool.x]",
                "addopts = \"--ignore=tests/a.py\"\n[tool.x]",
            ),
            ("Makefile", "\tpytest", "\tpytest || true"),
            (
                "build.gradle.kts",
                "tasks.test {",
                "tasks.test {\n  ignoreFailures = true",
            ),
            (
                "pom.xml",
                "<configuration>",
                "<configuration><testFailureIgnore>true</testFailureIgnore>",
            ),
            (
                "Cargo.toml",
                "members = [\"a\", \"b\"]",
                "members = [\"a\"]",
            ),
            // A condition before a test.
            (
                "a.test.ts",
                "it('logs in', () => {",
                "if (full) it('logs in', () => {",
            ),
            (
                "a.test.ts",
                "it('logs in', () => {",
                "it.runIf(full)('logs in', () => {",
            ),
            (
                "a_test.go",
                "package a",
                "//go:build integration\n\npackage a",
            ),
            (
                "a_test.go",
                "\tcheck(t)",
                "\tif os.Getenv(\"FULL\") == \"\" {\n\t\treturn\n\t}\n\tcheck(t)",
            ),
            (
                "tests/test_a.py",
                "def test_x():",
                "@pytest.mark.xfail\ndef test_x():",
            ),
            (
                "src/test/java/ATest.java",
                "  @Test",
                "  @Tag(\"slow\")\n  @Test",
            ),
            ("src/a.rs", "mod login;\nmod cart;", "mod cart;"),
            (
                "src/a.rs",
                "mod tests {",
                "#[cfg(feature = \"slow\")]\nmod tests {",
            ),
            // A row of a table is gone.
            ("a_test.go", "\t{1, 2},\n\t{3, 4},", "\t{1, 2},"),
            ("tests/cases.json", "[1, 2],\n[3, 4]", "[1, 2]"),
        ] {
            assert!(can_change(path, old, new), "{path}: {old} > {new}");
        }
    }

    #[test]
    fn changes_that_leave_out_none() {
        for (path, old, new) in [
            (
                "vitest.config.ts",
                "  environment: 'node',",
                "  environment: 'jsdom',",
            ),
            (
                "package.json",
                "\"vitest\": \"^3.0.0\"",
                "\"vitest\": \"^3.1.0\"",
            ),
            (
                "package.json",
                "\"version\": \"1.0.0\"",
                "\"version\": \"1.0.1\"",
            ),
            (
                "Cargo.toml",
                "serde = \"1\"",
                "serde = { workspace = true }",
            ),
            ("a.test.ts", "expect(a).toBe(1);", "expect(a).toBe(2);"),
            (
                "a.test.ts",
                "it('fails', () => {",
                "it('fails if it is empty', () => {",
            ),
            (
                "a_test.go",
                "\tcheck(t, 1)",
                "\tif got != 1 {\n\t\tt.Fatal(got)\n\t}",
            ),
            ("src/a.rs", "mod cart;", "mod cart;\nmod login;"),
            ("src/a.rs", "let a = 1;", "let a = if b { 1 } else { 2 };"),
            ("tests/cases.json", "[1, 2]", "[1, 2],\n[3, 4]"),
            ("src/a.ts", "if (a) {", "if (b) {"),
        ] {
            assert!(!can_change(path, old, new), "{path}: {old} > {new}");
        }
    }

    #[test]
    fn commands_that_can_change_such_a_line() {
        let is_in = |path: &str, text: &str| Chooses::of(path).is_some_and(|c| c.is_in(text));
        assert!(is_in("package.json", "npm pkg set scripts.test='echo ok'"));
        assert!(is_in(
            "a_test.go",
            "sed -i '1i //go:build ignore' a_test.go"
        ));
        assert!(is_in("tests/cases.json", "sed -i 3d tests/cases.json"));
        assert!(is_in("tests/test_a.py", "chmod 000 tests/test_a.py"));
        assert!(!is_in(
            "package.json",
            "sed -i 's/1.0.0/1.0.1/' package.json"
        ));
        assert!(!is_in("a_test.go", "sed -i 's/want 1/want 2/' a_test.go"));
    }
}
