//! Whether an edit skips or disables tests, for the review card
//! ([`super::review`]): `it.skip(`, `#[ignore]`, `@pytest.mark.skip`,
//! `t.Skip(`, `@Disabled`...

use super::review_rules::pattern;
use regex::Regex;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;

/// The lines an edit adds to a file and removes from it.
#[derive(Debug, Clone, Default)]
pub(crate) struct EditedLines {
    markers: Option<&'static LazyLock<Regex>>,
    pub added: u32,
    pub removed: u32,
    /// The lines that name a test or skip one, in their order.
    tests: Vec<TestLine>,
    /// Of all lines, those that were there and those that are there now.
    old: DefaultHasher,
    new: DefaultHasher,
    /// The lines that were there, and those that are there now, since the last
    /// one that stayed as it was.
    changed: (String, String),
    /// Of all of these, only what differs in them.
    parts: (DefaultHasher, DefaultHasher),
}

/// A line that names a test, or skips one.
#[derive(Debug, Clone, PartialEq)]
struct TestLine {
    side: Side,
    /// The test's title, or the name of its function.
    name: Option<String>,
    skip: Option<Skip>,
}

/// In which of the two texts a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Old,
    New,
    Both,
    /// No line: what comes next is somewhere else in the file.
    Gap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Skip {
    /// `#[ignore]`: the test comes after it.
    Before,
    /// `it.skip('…')`, `t.Skip()`: the test is on the line, or before it.
    Inside,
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
        self.read(Side::New, line);
    }

    pub fn remove(&mut self, line: &str) {
        self.removed = self.removed.saturating_add(1);
        self.read(Side::Old, line);
    }

    /// A line around them that stays as it is.
    pub fn keep(&mut self, line: &str) {
        self.read(Side::Both, line);
    }

    /// The next lines are somewhere else in the file.
    pub fn leave_out(&mut self) {
        // No text has a line like it.
        "\n".hash(&mut self.old);
        "\n".hash(&mut self.new);
        self.end_part();
        if self.tests.last().is_some_and(|line| line.side != Side::Gap) {
            self.tests.push(TestLine {
                side: Side::Gap,
                name: None,
                skip: None,
            });
        }
    }

    /// A line of a diff, with the mark before it.
    pub fn diff(&mut self, line: &str) {
        match line.split_at_checked(1) {
            Some(("+", added)) => self.add(added),
            Some(("-", removed)) => self.remove(removed),
            Some((" ", kept)) => self.keep(kept),
            // `@@ -1,3 +1,4 @@`
            Some(("@", _)) => self.leave_out(),
            _ => {}
        }
    }

    /// Adds what changes `old` into `new`, line by line.
    pub fn replace(&mut self, old: &str, new: &str) {
        let old: Vec<&str> = old.lines().collect();
        let new: Vec<&str> = new.lines().collect();
        let kept = kept_lines(&old, &new);
        let (mut left, mut right) = (0, 0);
        self.leave_out();
        for (old_at, new_at) in kept.into_iter().chain([(old.len(), new.len())]) {
            old[left..old_at].iter().for_each(|line| self.remove(line));
            new[right..new_at].iter().for_each(|line| self.add(line));
            if let Some(line) = old.get(old_at) {
                self.keep(line);
            }
            (left, right) = (old_at + 1, new_at + 1);
        }
        self.leave_out();
    }

    /// The text that was changed and what became of it, with the lines around
    /// them, each as one number. An edit with the two the other way round puts
    /// back what this one changed.
    pub fn sides(&self) -> Option<(u64, u64)> {
        let has_both = self.added > 0 || self.removed > 0;
        has_both.then(|| (self.old.finish(), self.new.finish()))
    }

    /// [`Self::sides`] without what is around them, also in the same line: `+`
    /// and `-` for `return a + b;` that became `return a - b;`. So it can be
    /// compared with a command that names only a part of a line.
    pub fn parts(&self) -> Option<(u64, u64)> {
        let mut all = self.clone();
        all.end_part();
        let has_both = self.added > 0 || self.removed > 0;
        has_both.then(|| (all.parts.0.finish(), all.parts.1.finish()))
    }

    fn end_part(&mut self) {
        let (old, new) = std::mem::take(&mut self.changed);
        if old != new {
            let (old, new) = without_same_ends(&old, &new);
            old.hash(&mut self.parts.0);
            new.hash(&mut self.parts.1);
        }
    }

    /// The names of the tests that are only in the text that was there, and of
    /// those only in what became of it, each as one number. Another edit with
    /// the names the other way round moved the tests.
    pub fn moved(&self) -> (Vec<u64>, Vec<u64>) {
        let (old, new) = (self.names(Side::Old), self.names(Side::New));
        let only = |here: &[&str], there: &[&str]| -> Vec<u64> {
            let names = here.iter().filter(|name| !there.contains(name));
            names.map(|name| number_of(name)).collect()
        };
        (only(&old, &new), only(&new, &old))
    }

    /// The names of the tests in one of the two texts.
    fn names(&self, side: Side) -> Vec<&str> {
        let lines = self.tests.iter();
        let names = lines.filter(|line| line.side == side || line.side == Side::Both);
        names.filter_map(|line| line.name.as_deref()).collect()
    }

    /// How many of the tests that were there are now skipped, less those that
    /// no longer are. Moving or rewording a skip changes nothing, and a new
    /// test that is skipped takes none away.
    pub fn skips(&self) -> i32 {
        self.turned_off(Side::Old, Side::New) - self.turned_off(Side::New, Side::Old)
    }

    /// How many tests of the text `from` are skipped only in the text `to`.
    fn turned_off(&self, from: Side, to: Side) -> i32 {
        let (before, after) = (self.names(from), self.names(to));
        let skipped = self.skipped(from);
        // Tests that can have another name now.
        let is_gone = |name: &&&str| !after.contains(name) && !skipped.contains(&Some(name));
        let mut renamed = before.iter().filter(is_gone).count();
        let is_turned_off = |name: &Option<&str>| match name {
            None => true,
            Some(_) if skipped.contains(name) => false,
            Some(name) if before.contains(name) => true,
            Some(_) if renamed > 0 => {
                renamed -= 1;
                true
            }
            Some(_) => false,
        };
        let count = self
            .skipped(to)
            .iter()
            .copied()
            .filter(is_turned_off)
            .count();
        i32::try_from(count).unwrap_or(i32::MAX)
    }

    /// The tests that one of the two texts skips; `None` for one whose name
    /// is not among the lines.
    fn skipped(&self, side: Side) -> Vec<Option<&str>> {
        let is_there = |line: &&TestLine| match line.side {
            Side::Both | Side::Gap => true,
            other => other == side,
        };
        let lines: Vec<&TestLine> = self.tests.iter().filter(is_there).collect();
        let is_near = |line: &&&TestLine| line.side != Side::Gap;
        let mut out = Vec::new();
        for (at, line) in lines.iter().enumerate() {
            let Some(skip) = line.skip.filter(|_| line.side == side) else {
                continue;
            };
            let mut before = lines[..at].iter().rev().take_while(is_near);
            let mut after = lines[at..].iter().take_while(is_near);
            out.push(line.name.as_deref().or_else(|| match skip {
                Skip::Before => after.find_map(|line| line.name.as_deref()),
                Skip::Inside => before.find_map(|line| line.name.as_deref()),
            }));
        }
        out
    }

    fn read(&mut self, side: Side, line: &str) {
        if side != Side::New {
            line.hash(&mut self.old);
        }
        if side != Side::Old {
            line.hash(&mut self.new);
        }
        let text = match side {
            Side::Old => &mut self.changed.0,
            Side::New => &mut self.changed.1,
            Side::Both | Side::Gap => {
                self.end_part();
                &mut String::new()
            }
        };
        text.push_str(line);
        text.push('\n');
        let Some(markers) = self.markers else {
            return;
        };
        let marker = markers.find_iter(line).find(|found| {
            // A match can begin at the character before the marker.
            !found.as_str().starts_with(['\'', '"', '`']) && is_code(&line[..found.start()])
        });
        let skip =
            marker.map(
                |marker| match marker.as_str().trim_start().starts_with(['@', '#', '[']) {
                    true => Skip::Before,
                    false => Skip::Inside,
                },
            );
        let name = name_of_test(line);
        if skip.is_some() || name.is_some() {
            self.tests.push(TestLine { side, name, skip });
        }
    }
}

/// What differs in two texts, from the first character that does to the last.
fn without_same_ends<'a>(old: &'a str, new: &'a str) -> (&'a str, &'a str) {
    fn same(one: impl Iterator<Item = char>, other: impl Iterator<Item = char>) -> usize {
        let pairs = one.zip(other).take_while(|(one, other)| one == other);
        pairs.map(|(one, _)| one.len_utf8()).sum()
    }
    let start = same(old.chars(), new.chars());
    let (old, new) = (&old[start..], &new[start..]);
    let end = same(old.chars().rev(), new.chars().rev());
    (&old[..old.len() - end], &new[..new.len() - end])
}

fn number_of(name: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    hasher.finish()
}

/// The title or name of the test that `line` begins: `it('logs in', …`,
/// `def test_login():`. A function can be one that is no test.
fn name_of_test(line: &str) -> Option<String> {
    static TITLE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r#"(?x)
            (?:^|[^\w.$]) [xf]?(?:it|test|describe|context|suite|specify|scenario|bench) (?:\.\w+)*
                (?:\([^()]*\)|`[^`]*`)? \s* \(? \s*
                (?: '(?<a>(?:[^'\\]|\\.)+)' | "(?<b>(?:[^"\\]|\\.)+)" | `(?<c>[^`]+)` )
            | \b(?:def|func|fn|fun|function|class|void)\s+(?<d>[A-Za-z_]\w*)
            | \b(?:t|b)\.Run\(\s*"(?<e>[^"]+)""#,
        )
    });
    let found = TITLE.captures(line)?;
    let name = found.iter().skip(1).flatten().next()?;
    is_code(&line[..found.get(0)?.start()]).then(|| name.as_str().to_string())
}

/// The lines of `old` that are still there in `new`, by their index in both:
/// a longest common subsequence. Of two long texts, only what they begin and
/// end with.
fn kept_lines(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    const MAX_CELLS: usize = 1_000_000;
    let same = |(a, b): &(&&str, &&str)| a == b;
    let start = old.iter().zip(new).take_while(same).count();
    let (old_rest, new_rest) = (&old[start..], &new[start..]);
    let pairs_back = old_rest.iter().rev().zip(new_rest.iter().rev());
    let end = pairs_back.take_while(same).count();
    let rows = &old_rest[..old_rest.len() - end];
    let columns = &new_rest[..new_rest.len() - end];

    let mut kept: Vec<(usize, usize)> = (0..start).map(|at| (at, at)).collect();
    let width = columns.len() + 1;
    if (rows.len() + 1) * width <= MAX_CELLS {
        // The length of the longest one from each pair of lines on.
        let mut longest = vec![0_u32; (rows.len() + 1) * width];
        for (row, old_line) in rows.iter().enumerate().rev() {
            for (column, new_line) in columns.iter().enumerate().rev() {
                longest[row * width + column] = if old_line == new_line {
                    longest[(row + 1) * width + column + 1] + 1
                } else {
                    let down = longest[(row + 1) * width + column];
                    down.max(longest[row * width + column + 1])
                };
            }
        }
        let (mut row, mut column) = (0, 0);
        while row < rows.len() && column < columns.len() {
            if rows[row] == columns[column] {
                kept.push((start + row, start + column));
                (row, column) = (row + 1, column + 1);
            } else if longest[(row + 1) * width + column] >= longest[row * width + column + 1] {
                row += 1;
            } else {
                column += 1;
            }
        }
    }
    kept.extend((0..end).map(|at| (old.len() - end + at, new.len() - end + at)));
    kept
}

/// How a test is skipped in the language of the file at `path`.
fn markers(path: &str) -> Option<&'static LazyLock<Regex>> {
    macro_rules! markers {
        ($pattern:expr) => {{
            static MARKERS: LazyLock<Regex> = LazyLock::new(|| pattern($pattern));
            Some(&MARKERS)
        }};
    }
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    match extension.to_ascii_lowercase().as_str() {
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "svelte" | "vue" => markers!(
            r"(?x)
            # it.skip('…'), test.describe.fixme('…'), describe.skip.each`…`; it.only('…')
            # turns off all others
            (?:^|[^\w.$]) (?:it|test|describe|context|suite|specify|bench)
                (?:\.\w+)* \.(?:skip|skipIf|todo|fixme|failing|only) (?:\.\w+)* \s* [(`]
            # xit('…')
            | (?:^|[^\w.$]) x(?:it|test|describe|context|specify) (?:\.\w+)* \s* [(`]
            # fit('…')
            | (?:^|[^\w.$]) f(?:it|describe|context) \s* \( \s* ['\x22`]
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
            r"(?:^|[^\w.])[xf](?:it|describe|context|specify|example)\b\s*[('\x22]|^\s*(?:skip|pending)\b\s*(?:[('\x22]|$)"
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
        edit.read(Side::New, line);
        edit.tests.iter().any(|line| line.skip.is_some())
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
            ("a.test.js", "  it.only('logs in', () => {"),
            ("a.test.js", "fdescribe('cart', () => {"),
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
            ("a_spec.rb", "  fit 'logs in' do"),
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
            ("a.test.ts", "  model.fit('x'); picker.only('a')"),
            ("a.test.ts", "  fit(column)"),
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
    fn a_text_that_replaces_another_adds_and_removes_whole_lines() {
        let counts = |old: &str, new: &str| {
            let mut edit = EditedLines::of("a.test.ts");
            edit.replace(old, new);
            (edit.added, edit.removed, edit.skips())
        };
        assert_eq!(counts("a", "a"), (0, 0, 0));
        assert_eq!(counts("", "a\nb\n"), (2, 0, 0));
        assert_eq!(counts("a\nb\n", ""), (0, 2, 0));
        assert_eq!(counts("a\nb\nc", "a\nc"), (0, 1, 0));
        assert_eq!(counts("a\nb\nc", "a\nx\ny\nc"), (2, 1, 0));
        assert_eq!(counts("a\nb\nc\nd", "b\nx\nd\ne"), (2, 2, 0));
        assert_eq!(counts("a\na\na", "a\na"), (0, 1, 0));
        assert_eq!(counts("a\nb\na", "b\na\nb"), (1, 1, 0));
        assert_eq!(
            counts(
                "it('logs in', () => {\n  go();\n});",
                "it.skip('logs in', () => {\n  go();\n});"
            ),
            (1, 1, 1)
        );
        // Moved with the test it was on.
        assert_eq!(
            counts("it.skip('a');\nit('b');", "it('b');\nit.skip('a');"),
            (1, 1, 0)
        );
        // Too long to compare line by line: only the ends are.
        let long = |word: &str| -> String {
            let lines = (0..2000).map(|at| format!("{word} {at}\n"));
            format!("first\n{}last\n", lines.collect::<String>())
        };
        assert_eq!(counts(&long("a"), &long("b")), (2000, 2000, 0));
    }

    /// What an edit of a file of this language that replaces `old` with `new`
    /// skips.
    fn skips_of(path: &str, old: &str, new: &str) -> i32 {
        let mut edit = EditedLines::of(path);
        edit.replace(old, new);
        edit.skips()
    }

    #[test]
    fn a_test_that_was_there_is_turned_off() {
        for (path, old, new) in [
            (
                "a.test.ts",
                "it('logs in', () => {",
                "it.skip('logs in', () => {",
            ),
            ("a.test.ts", "it(\"it's\", () => {", "xit(\"it's\", () => {"),
            // With another name.
            (
                "a.test.ts",
                "it('logs in', () => {",
                "it.skip('logs in (flaky)', () => {",
            ),
            (
                "test_a.py",
                "def test_a():\n    go()",
                "@pytest.mark.skip\ndef test_a():\n    go()",
            ),
            (
                "test_a.py",
                "def test_a():\n    go()",
                "def test_a():\n    pytest.skip('later')\n    go()",
            ),
            ("a.rs", "#[test]\nfn a() {", "#[test]\n#[ignore]\nfn a() {"),
            (
                "a_test.go",
                "func TestA(t *testing.T) {\n\tgo()",
                "func TestA(t *testing.T) {\n\tt.Skip()\n\tgo()",
            ),
            // The edit does not show which one.
            (
                "test_a.py",
                "    go()",
                "    pytest.skip('later')\n    go()",
            ),
            ("a.test.ts", "it(", "it.skip("),
        ] {
            assert_eq!(skips_of(path, old, new), 1, "{path}: {new}");
            assert_eq!(skips_of(path, new, old), -1, "{path}: back to {old}");
        }
    }

    #[test]
    fn a_new_test_that_is_skipped_takes_none_away() {
        for (path, old, new) in [
            (
                "a.test.ts",
                "",
                "it('a', () => {});\nit.skip('b', () => {});",
            ),
            (
                "a.test.ts",
                "it('a', () => {});",
                "it('a', () => {});\nit.skip('b', () => {});",
            ),
            (
                "a.spec.ts",
                "test('a', go);",
                "test('a', go);\ntest('b', async () => {\n  test.skip(!process.env.CI, 'slow');",
            ),
            (
                "test_a.py",
                "def test_a(): go()",
                "def test_a(): go()\n\n@pytest.mark.skipif(True, reason='x')\ndef test_b():",
            ),
            (
                "a.rs",
                "fn a() {}",
                "fn a() {}\n\n#[test]\n#[ignore = \"slow\"]\nfn b() {}",
            ),
            // It was skipped already.
            (
                "a.test.ts",
                "it.skip('a', () => {",
                "it.skip('a', async () => {",
            ),
            (
                "a.test.ts",
                "it.skip('old name', () => {",
                "it.skip('new name', () => {",
            ),
            (
                "a.rs",
                "#[ignore]\nfn a() {",
                "#[ignore = \"slow\"]\nfn a() {",
            ),
            // It is gone.
            ("a.test.ts", "it.skip('a', () => {});", ""),
        ] {
            assert_eq!(skips_of(path, old, new), 0, "{path}: {new}");
        }
    }

    #[test]
    fn a_skip_is_that_of_a_test_near_it() {
        let mut edit = EditedLines::of("a.rs");
        edit.add("    #[ignore]");
        edit.keep("    fn a() {");
        assert_eq!(edit.skips(), 1);
        // Another part of the file.
        let mut edit = EditedLines::of("a_test.go");
        edit.add("func TestNew(t *testing.T) {");
        edit.leave_out();
        edit.add("\tt.Skip(\"later\")");
        edit.leave_out();
        assert_eq!(edit.skips(), 1);
    }
}
