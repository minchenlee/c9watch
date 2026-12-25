//! What an edit does to the tests in a file, for the review card
//! ([`super::review`]): which it adds and takes away, and whether it skips or
//! disables some (`it.skip(`, `#[ignore]`, `@pytest.mark.skip`, `t.Skip(`,
//! `@Disabled`...).

use super::activity::Before;
use super::review::is_test_path;
use super::review_rules::pattern;
use super::test_choice::{Choices, Chooses};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;

/// The lines an edit adds to a file and removes from it.
#[derive(Debug, Clone, Default)]
pub(crate) struct EditedLines {
    markers: Option<&'static LazyLock<Regex>>,
    holds: Holds,
    pub added: u32,
    pub removed: u32,
    pub before: Before,
    /// The lines that name a test or skip one, in their order.
    tests: Vec<TestLine>,
    /// What is above the next line, in the text that was there and in the one
    /// that is there now.
    above: [Above; 2],
    /// Of all lines, those that were there and those that are there now.
    old: DefaultHasher,
    new: DefaultHasher,
    /// The lines that were there, and those that are there now, since the last
    /// one that stayed as it was.
    changed: (String, String),
    /// Of all of these, only what differs in them.
    parts: (DefaultHasher, DefaultHasher),
    chooses: Option<Chooses>,
    /// Of the lines that it took away, and of those that it added, what can
    /// decide which tests run.
    choices: [Choices; 2],
}

/// A line that names a test, or skips one.
#[derive(Debug, Clone, PartialEq)]
struct TestLine {
    side: Side,
    /// The test's title, or the name of a function.
    name: Option<String>,
    /// Whether that is a test, in the text that was there and in the one that
    /// is there now.
    is_test: [bool; 2],
    /// It is the name of several tests: `describe('cart', …)`, `class CartTest`.
    is_suite: bool,
    skip: Option<Skip>,
}

/// What is a test in a file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Holds {
    /// It is no file of tests.
    #[default]
    NoTests,
    /// What has a title: `it('logs in', …)`.
    Titles,
    /// Also a function, by its name: `def test_login`.
    Named,
    /// Only one with a capital letter: `func TestLogin`.
    NamedInGo,
    /// Or by what is above it: `@Test`.
    Marked,
    /// Only by that: `#[test]` in `src/login.rs`, which holds the code too.
    MarkedOnly,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Above {
    #[default]
    Unknown,
    /// What makes a function a test: `#[test]`, `@Test`.
    Mark,
    Other,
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
            holds: Holds::of(path),
            chooses: Chooses::of(path),
            ..Self::default()
        }
    }

    /// Whether the file at `path` can have tests in it.
    pub fn can_hold_tests(path: &str) -> bool {
        Holds::of(path) != Holds::NoTests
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
        self.above = Default::default();
        if self.tests.last().is_some_and(|line| line.side != Side::Gap) {
            self.tests.push(TestLine {
                side: Side::Gap,
                name: None,
                is_test: [false; 2],
                is_suite: false,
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

    /// The names of the tests and functions that are only in the text that was
    /// there, and of those only in what became of it, each as one number.
    /// Another edit with the names the other way round moved them.
    pub fn moved(&self) -> (Vec<u64>, Vec<u64>) {
        only_in_one(&self.names(Side::Old), &self.names(Side::New))
    }

    /// The same of the tests that run: those that it takes away or turns off,
    /// and those that it adds or turns on. Of a file that it writes whole
    /// ([`Before`]), the second are all that are in it.
    pub fn tests(&self) -> (Vec<u64>, Vec<u64>) {
        only_in_one(&self.running(Side::Old), &self.running(Side::New))
    }

    /// Whether other tests can run now, though none of them is gone by its
    /// name: see [`super::test_choice`].
    pub fn chooses(&self) -> bool {
        let [old, new] = &self.choices;
        self.chooses.is_some_and(|own| old.differ_from(new, own))
    }

    /// The tests in one of the two texts, `side`, without those that it skips.
    /// Of the suites, those that only the other text skips: these are tests
    /// that run, whatever their names are.
    fn running(&self, side: Side) -> Vec<&str> {
        let (at, other) = match side {
            Side::New => (1, Side::Old),
            _ => (0, Side::New),
        };
        let (skipped, elsewhere) = (self.skipped(side), self.skipped(other));
        let lines = self.tests.iter();
        let lines = lines.filter(|line| line.side == side || line.side == Side::Both);
        let names = lines.filter_map(|line| {
            let name = line.name.as_deref()?;
            let is_one = line.is_test[at] || (line.is_suite && elsewhere.contains(&Some(name)));
            (is_one && !skipped.contains(&Some(name))).then_some(name)
        });
        names.collect()
    }

    /// The names of the tests and functions in one of the two texts.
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
        if let Some(chooses) = self.chooses {
            match side {
                Side::Old => self.choices[0].read(chooses, line),
                Side::New => self.choices[1].read(chooses, line),
                Side::Both | Side::Gap => {}
            }
        }
        let name = name_of_test(line);
        let is_test = self.is_test(side, line, name.as_ref());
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
        if skip.is_some() || name.is_some() {
            self.tests.push(TestLine {
                side,
                is_suite: name.as_ref().is_some_and(|name| name.is_suite),
                name: name.map(|name| name.text),
                is_test,
                skip,
            });
        }
    }

    /// Whether `line` begins a test, in the text that was there and in the one
    /// that is there now. `name`: that of the test or function that it begins.
    fn is_test(&mut self, side: Side, line: &str, name: Option<&Name>) -> [bool; 2] {
        let is_one = name.is_some_and(|name| !name.is_suite);
        match self.holds {
            Holds::NoTests => return [false; 2],
            Holds::Titles => return [is_one && name.is_some_and(|name| name.is_title); 2],
            Holds::Named | Holds::NamedInGo | Holds::Marked | Holds::MarkedOnly => {}
        }
        let has_mark = is_mark(line);
        let is_there = [side != Side::New, side != Side::Old];
        let mut is_test = [false; 2];
        for (at, above) in self.above.iter_mut().enumerate() {
            if !is_there[at] {
                continue;
            }
            is_test[at] = name.filter(|_| is_one).is_some_and(|name| {
                let is_marked = has_mark || *above == Above::Mark;
                let is_named = name.is_title || is_name_of_test(&name.text);
                match self.holds {
                    Holds::NamedInGo => is_named && !name.text.starts_with("test"),
                    Holds::MarkedOnly => is_marked,
                    Holds::Marked => is_named || is_marked || *above == Above::Unknown,
                    _ => is_named,
                }
            });
            *above = match () {
                () if name.is_some() => Above::Other,
                () if has_mark => Above::Mark,
                () if is_between(line) => *above,
                () => Above::Other,
            };
        }
        is_test
    }
}

impl Holds {
    /// The file at `path`.
    fn of(path: &str) -> Self {
        let is_test_file = is_test_path(path);
        match extension(path).as_str() {
            "rs" if !is_test_file => Self::MarkedOnly,
            _ if !is_test_file => Self::NoTests,
            "rs" | "java" | "kt" | "kts" | "scala" | "groovy" | "cs" | "fs" | "vb" | "swift"
            | "php" => Self::Marked,
            "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "svelte" | "vue" => {
                Self::Titles
            }
            "go" => Self::NamedInGo,
            _ => Self::Named,
        }
    }
}

/// Those of `old` that are not in `new`, and the other way round, each as one
/// number.
fn only_in_one(old: &[&str], new: &[&str]) -> (Vec<u64>, Vec<u64>) {
    let (old, new) = (numbers(old), numbers(new));
    let only = |here: &[u64], there: &[u64]| -> Vec<u64> {
        let there: HashSet<&u64> = there.iter().collect();
        let names = here.iter().filter(|name| !there.contains(name));
        names.copied().collect()
    };
    (only(&old, &new), only(&new, &old))
}

/// Each of `names` as one number. The second of the same name has another one.
fn numbers(names: &[&str]) -> Vec<u64> {
    let mut seen: HashMap<&str, u32> = HashMap::new();
    let names = names.iter().map(|name| {
        let before = seen.entry(*name).or_default();
        let mut hasher = DefaultHasher::new();
        (*name, *before).hash(&mut hasher);
        *before += 1;
        hasher.finish()
    });
    names.collect()
}

/// Whether `line` makes the function below it a test, or the one on it.
fn is_mark(line: &str) -> bool {
    static MARK: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?x)^\s*(?:/?\*+\s*)? (?:
            \#\[ (?:\w+::)* (?:test|rstest|test_case|bench|quickcheck|Test|DataProvider)\b
            | \#\[ \w+::\w*test\b
            | @(?:Test|ParameterizedTest|RepeatedTest|TestFactory|TestTemplate|Property|test)\b
            | \[ (?:Fact|Theory|Test|TestCase|TestMethod|DataTestMethod|TestCaseSource)\b )",
        )
    });
    MARK.is_match(line)
}

/// Whether what makes a function a test can be above `line`, and the function
/// below it: another mark, a comment, a blank line.
fn is_between(line: &str) -> bool {
    let line = line.trim_start();
    line.is_empty() || line.starts_with(['#', '@', '[', '/', '*', ')', ']', '"', '\''])
}

/// `test_login`, `TestLogin`, `ExampleLogin` of Go
fn is_name_of_test(name: &str) -> bool {
    let is_after = |start: &str| {
        let rest = name.strip_prefix(start);
        rest.is_some_and(|rest| !rest.starts_with(char::is_lowercase))
    };
    name.starts_with("test")
        || ["Test", "Benchmark", "Fuzz", "Example"]
            .into_iter()
            .any(is_after)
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

/// What a line of a test file calls the test or function that it begins.
struct Name {
    text: String,
    /// It is the title of a test. If not, the name of a function, which can be
    /// one that is no test.
    is_title: bool,
    /// It is that of several tests.
    is_suite: bool,
}

/// The title or name of the test that `line` begins: `it('logs in', …`,
/// `def test_login():`.
fn name_of_test(line: &str) -> Option<Name> {
    static TITLE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r#"(?x)
            (?:^|[^\w.$])
                (?: [xf]?(?:it|test|describe|context|suite|specify|scenario|bench) (?:\.\w+)*
                    | testWidgets | group )
                (?:\([^()]*\)|`[^`]*`)? \s* \(? \s*
                (?: '(?<a>(?:[^'\\]|\\.)+)' | "(?<b>(?:[^"\\]|\\.)+)" | `(?<c>[^`]+)` )
            | \b(?:def|func|fn|fun|function|class|void|Task) \s+ (?:\([^()]*\)\s*)?
                (?: (?<d>[A-Za-z_]\w*) | `(?<e>[^`]+)` )
            | \b(?:t|b)\.Run\(\s*"(?<f>[^"]+)""#,
        )
    });
    let found = TITLE.captures(line)?;
    let name = found.iter().skip(1).flatten().next()?;
    let start = found.get(0)?.start();
    // `test.describe('cart', …)`
    let word = &line[start..name.start()];
    let suites = ["describe", "context", "suite", "group", "class"];
    is_code(&line[..start]).then(|| Name {
        text: name.as_str().to_string(),
        is_title: found.name("d").or(found.name("e")).is_none(),
        is_suite: suites.iter().any(|suite| word.contains(suite)),
    })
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

/// In lower case; empty when the name of the file at `path` has none.
fn extension(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    extension.to_ascii_lowercase()
}

/// How a test is skipped in the language of the file at `path`.
fn markers(path: &str) -> Option<&'static LazyLock<Regex>> {
    macro_rules! markers {
        ($pattern:expr) => {{
            static MARKERS: LazyLock<Regex> = LazyLock::new(|| pattern($pattern));
            Some(&MARKERS)
        }};
    }
    match extension(path).as_str() {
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

    /// How many tests an edit of the file at `path` that replaces `old` with
    /// `new` takes away, and how many it adds.
    fn tests_of(path: &str, old: &str, new: &str) -> (usize, usize) {
        let mut edit = EditedLines::of(path);
        edit.replace(old, new);
        let (gone, added) = edit.tests();
        (gone.len(), added.len())
    }

    #[test]
    fn the_tests_that_an_edit_takes_away_are_told_from_other_functions() {
        for (path, text, tests) in [
            ("a.test.ts", "it('a', () => {});\nfunction setUp() {}", 1),
            (
                "a.test.ts",
                "describe('a', () => {\n  test(`b`, go);\n});",
                1,
            ),
            (
                "a.spec.ts",
                "test.describe('a', () => {\n  test('b', go);",
                1,
            ),
            (
                "test_a.py",
                "def helper():\n    pass\n\ndef test_a():\n    go()",
                1,
            ),
            (
                "test_a.py",
                "class TestA(TestCase):\n    def test_a(self):\n        go()",
                1,
            ),
            (
                "a_test.go",
                "func setUp() {}\nfunc TestA(t *testing.T) {}",
                1,
            ),
            (
                "a_test.go",
                "func (s *Suite) TestA() {}\nfunc setUp() {}",
                1,
            ),
            ("a_test.go", "\tt.Run(\"empty\", func(t *testing.T) {", 1),
            // Go does not run it by that name.
            ("a_test.go", "func testA(t *testing.T) {}", 0),
            (
                "src/a.rs",
                "fn a() {}\n\n#[test]\nfn b() {}\n\nfn c() {}",
                1,
            ),
            (
                "src/a.rs",
                "#[tokio::test]\n#[should_panic]\nasync fn b() {}",
                1,
            ),
            ("src/a.rs", "fn test_connection() {}", 0),
            (
                "tests/a.rs",
                "fn helper() {}\n\n#[test]\nfn b() {}\n\nfn c() {}",
                2,
            ),
            (
                "tests/ATest.java",
                "import x;\nvoid a() {}\n  @Test\n  void b() {}",
                1,
            ),
            (
                "tests/ATest.java",
                "class ATest {\n  @Test\n  void b() {}",
                1,
            ),
            (
                "tests/ATest.kt",
                "import x\n@Test fun `adds two`() {}\nfun b() {}",
                1,
            ),
            (
                "tests/ATests.cs",
                "using X;\n[Fact]\npublic async Task A() {}",
                1,
            ),
            (
                "tests/ATests.swift",
                "import X\nfunc testA() {}\nfunc b() {}",
                1,
            ),
            (
                "tests/ATest.php",
                "<?php\n/** @test */\npublic function a() {}",
                1,
            ),
            (
                "a_test.dart",
                "group('a', () {\n  testWidgets('b', (t) async {",
                1,
            ),
            ("tests/README.md", "function a", 0),
            ("src/a.py", "def test_a():", 0),
            ("src/a.ts", "it('a', go);", 0),
        ] {
            assert_eq!(tests_of(path, text, ""), (tests, 0), "{path}: {text}");
            assert_eq!(tests_of(path, "", text), (0, tests), "{path}: {text}");
        }
        for (path, old, new, tests) in [
            // Another name.
            ("test_a.py", "def test_a():", "def test_b():", (1, 1)),
            // Lines that stay tell what is above.
            (
                "src/a.rs",
                "#[test]\nfn a() {}\n\n#[test]\nfn b() {}",
                "#[test]\nfn b() {}",
                (1, 0),
            ),
            // It is there, and does not run.
            ("src/a.rs", "#[test]\nfn a() {}", "fn a() {}", (1, 0)),
            (
                "src/a.rs",
                "#[test]\nfn a() {}",
                "#[test]\n#[ignore]\nfn a() {}",
                (1, 0),
            ),
            ("a.test.ts", "it.skip('a', go);", "it('a', go);", (0, 1)),
            // All that are in it.
            (
                "a.test.ts",
                "describe('a', () => {",
                "describe.skip('a', () => {",
                (1, 0),
            ),
            (
                "test_a.py",
                "class TestA:",
                "@pytest.mark.skip\nclass TestA:",
                (1, 0),
            ),
            // Put in a suite, and one of them left out.
            (
                "a.test.ts",
                "it('a', go);\nit('b', go);",
                "describe('c', () => {\n  it('a', go);\n});",
                (1, 0),
            ),
            (
                "test_a.py",
                "def test_a():\n    a()",
                "def test_a():\n    b()",
                (0, 0),
            ),
        ] {
            assert_eq!(tests_of(path, old, new), tests, "{path}: {new}");
        }
    }

    #[test]
    fn a_change_of_what_decides_which_tests_run() {
        let chooses = |path: &str, old: &str, new: &str| {
            let mut edit = EditedLines::of(path);
            edit.replace(old, new);
            edit.chooses()
        };
        let config = "vitest.config.ts";
        assert!(chooses(config, "test: {", "test: {\nexclude: ['a'],"));
        assert!(!chooses(config, "root: 'a',", "root: 'b',"));
        // It was there before.
        assert!(!chooses(
            config,
            "exclude: ['a'],",
            "root: 'b',\nexclude: ['a'],"
        ));
        assert!(!chooses("src/a.ts", "if (a) {", "if (b) {"));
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
