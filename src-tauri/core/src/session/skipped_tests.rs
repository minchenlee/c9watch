//! Whether an edit skips or disables tests, for the review card
//! ([`super::review`]): `it.skip(`, `#[ignore]`, `@pytest.mark.skip`,
//! `t.Skip(`, `@Disabled`...

use regex::Regex;
use std::sync::LazyLock;

/// The lines an edit adds to a file and removes from it.
#[derive(Debug, Clone, Default)]
pub(crate) struct EditedLines {
    markers: Option<&'static LazyLock<Regex>>,
    pub added: u32,
    pub removed: u32,
    skips_added: u32,
    skips_removed: u32,
}

impl EditedLines {
    pub fn of(path: &str) -> Self {
        Self {
            markers: markers(path),
            ..Self::default()
        }
    }

    pub fn add(&mut self, line: &str) {
        self.added = self.added.saturating_add(1);
        self.skips_added += u32::from(self.skips_a_test(line));
    }

    pub fn remove(&mut self, line: &str) {
        self.removed = self.removed.saturating_add(1);
        self.skips_removed += u32::from(self.skips_a_test(line));
    }

    /// Lines that skip a test, beyond those that were there: moving or
    /// rewording one skips nothing.
    pub fn skips(&self) -> u32 {
        self.skips_added.saturating_sub(self.skips_removed)
    }

    fn skips_a_test(&self, line: &str) -> bool {
        self.markers.is_some_and(|markers| {
            markers.find_iter(line).any(|found| {
                // A match can begin at the character before the marker.
                !found.as_str().starts_with(['\'', '"', '`']) && is_code(&line[..found.start()])
            })
        })
    }
}

/// How a test is skipped in the language of the file at `path`.
fn markers(path: &str) -> Option<&'static LazyLock<Regex>> {
    macro_rules! markers {
        ($pattern:expr) => {{
            static MARKERS: LazyLock<Regex> =
                LazyLock::new(|| Regex::new($pattern).expect("a valid pattern"));
            Some(&MARKERS)
        }};
    }
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    match extension.to_ascii_lowercase().as_str() {
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "svelte" | "vue" => markers!(
            r"(?x)
            # it.skip('…'), test.describe.fixme('…'), describe.skip.each`…`
            (?:^|[^\w.$]) (?:it|test|describe|context|suite|specify|bench)
                (?:\.\w+)* \.(?:skip|skipIf|todo|fixme|failing) (?:\.\w+)* \s* [(`]
            # xit('…')
            | (?:^|[^\w.$]) x(?:it|test|describe|context|specify) (?:\.\w+)* \s* [(`]
            # test('…', { skip: true }, …)
            | (?:^|[^\w.$]) (?:it|test|describe|suite) \s* \( .* \b(?:skip|todo): \s* (?:true|['\x22`])
            | \b(?:this|t|ctx|context) \.skip\("
        ),
        "py" => markers!(
            r"@pytest\.mark\.(?:skip|skipif|xfail)\b|\bpytest\.(?:skip|xfail)\(|@(?:unittest\.)?skip(?:If|Unless)?\b|\bself\.skipTest\(|\braise (?:unittest\.)?SkipTest\b|\bpytestmark\s*=.*\bskip"
        ),
        "go" => markers!(r"\b[tbf]\.Skip(?:f|Now)?\("),
        "rs" => markers!(r"#\[ignore\b|#\[cfg_attr\(.*\bignore\b"),
        "java" | "kt" | "kts" | "groovy" | "scala" => {
            markers!(r"@(?:Disabled|Ignore)\w*\b|\bignore\(")
        }
        "swift" => markers!(r"\bXCTSkip(?:If|Unless)?\b|@(?:Test|Suite)\(.*\.disabled\("),
        "cs" | "fs" | "vb" => {
            markers!(r"\[(?:Fact|Theory|Test|TestCase)\(.*\b(?:Skip|Ignore)\s*=|\[Ignore\b")
        }
        "rb" => markers!(
            r"(?:^|[^\w.])x(?:it|describe|context|specify|example)\b\s*[('\x22]|^\s*(?:skip|pending)\b\s*(?:[('\x22]|$)"
        ),
        "ex" | "exs" => markers!(r"@(?:module|describe)?tag\s+:?skip\b"),
        "php" => markers!(r"->markTest(?:Skipped|Incomplete)\("),
        "dart" => markers!(r"\b(?:test|group|testWidgets)\(.*\bskip:\s*(?:true|['\x22])"),
        "bats" => markers!(r"^\s*skip\b"),
        _ => None,
    }
}

/// Whether what follows `before` on its line is code: not a comment, and
/// not inside quotes.
fn is_code(before: &str) -> bool {
    let start = before.trim_start();
    if ["//", "/*", "*", "# ", "--", "<!--"]
        .iter()
        .any(|comment| start.starts_with(comment))
        || start == "#"
        || before.contains(" // ")
    {
        return false;
    }
    let mut quote = None;
    let mut chars = before.chars();
    while let Some(c) = chars.next() {
        match (c, quote) {
            ('\\', _) => {
                chars.next();
            }
            ('\'' | '"' | '`', None) => quote = Some(c),
            (c, Some(open)) if c == open => quote = None,
            _ => {}
        }
    }
    quote.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skips(path: &str, line: &str) -> bool {
        let mut edit = EditedLines::of(path);
        edit.add(line);
        edit.skips() == 1
    }

    #[test]
    fn a_skipped_test_is_seen_in_its_language() {
        for (path, line) in [
            ("a.test.ts", "  it.skip('logs in', async () => {"),
            ("a.test.ts", "describe.skip.each`"),
            ("a.spec.ts", "test.describe.fixme('cart', () => {"),
            (
                "a.spec.ts",
                "  test.skip(browserName === 'firefox', 'not yet')",
            ),
            ("a.test.js", "xit('logs in', () => {"),
            ("a.test.js", "    xdescribe(\"cart\", () => {"),
            ("a.test.js", "test('cart', { skip: true }, () => {"),
            ("a.test.js", "    this.skip();"),
            ("test_a.py", "@pytest.mark.skip(reason=\"flaky\")"),
            ("test_a.py", "@pytest.mark.xfail"),
            ("test_a.py", "@unittest.skip(\"later\")"),
            ("test_a.py", "    pytest.skip(\"no database\")"),
            ("a_test.go", "\tt.Skip(\"flaky\")"),
            ("a_test.go", "\tt.SkipNow()"),
            ("src/lib.rs", "    #[ignore = \"slow\"]"),
            ("src/lib.rs", "    #[ignore]"),
            ("ATest.java", "  @Disabled(\"later\")"),
            ("ATest.kt", "  @Ignore"),
            ("ATests.swift", "    throw XCTSkip(\"later\")"),
            ("ATests.swift", "@Test(.disabled(\"later\")) func a() {"),
            ("ATests.cs", "[Fact(Skip = \"later\")]"),
            ("a_spec.rb", "  xit 'logs in' do"),
            ("a_spec.rb", "    skip \"later\""),
            ("a_test.exs", "  @tag :skip"),
            ("a.bats", "  skip \"later\""),
        ] {
            assert!(skips(path, line), "{path}: {line}");
        }
    }

    #[test]
    fn what_only_looks_like_a_skipped_test_is_not_one() {
        for (path, line) in [
            ("a.test.ts", "  process.exit(1)"),
            ("a.test.ts", "  if (failed) exit(1);"),
            ("a.test.ts", "  // it.skip('logs in') was here"),
            ("a.test.ts", "  expect(skips(\"it.skip('a')\")).toBe(true)"),
            ("a.test.ts", "  const rest = rows.skip(5)"),
            ("a.test.ts", "  useQuery(QUERY, { skip: true })"),
            ("a.test.ts", "  const xitem = xitems(1)"),
            ("a.test.ts", "  submit.skip(1)"),
            ("test_a.py", "# @pytest.mark.skip"),
            ("test_a.py", "    sys.exit(1)"),
            ("a.rs", "    let rest = t.skip(3);"),
            ("a.rs", "    // #[ignore] is for slow tests"),
            ("a.rs", "    assert!(skips(\"#[ignore]\"));"),
            ("notes.md", "it.skip('a')"),
            ("a.json", "\"skip: true\""),
        ] {
            assert!(!skips(path, line), "{path}: {line}");
        }
    }

    #[test]
    fn a_skipped_test_that_was_there_already_is_not_counted() {
        let mut edit = EditedLines::of("a.test.ts");
        edit.remove("it.skip('old name', () => {");
        edit.add("it.skip('new name', () => {");
        assert_eq!((edit.added, edit.removed, edit.skips()), (1, 1, 0));
        edit.add("it.skip('another', () => {");
        assert_eq!(edit.skips(), 1);
    }
}
