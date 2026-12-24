//! The files, folders and patterns that a run names, for
//! [`super::review_scope`]: which of them hold which others.
//!
//! `mocha 'test/**/*.test.js'` runs what is in `test/api`, and `mocha
//! 'test/*.test.js'` does not.

use super::review_runners::name_parts;
use super::shell::Segment;
use std::path::Path;

/// How a `**` without quotes is kept. bash takes it for `*`, zsh for any
/// number of folders, and the record does not say which shell it was.
const LOOSE: &str = "**?";

/// Any number of folders.
const DEEP: &str = "**";

/// `src/{a,b}.test.js` can stand for this many names.
const MAX_NAMES: usize = 16;

/// The words of a command, with [`LOOSE`].
pub(super) fn words_of(segment: &Segment) -> Vec<String> {
    let words = segment.words.iter().zip(&segment.quoted);
    let word = |(word, is_quoted): (&String, &bool)| match word.contains(DEEP) && !is_quoted {
        true => word.replace(DEEP, LOOSE),
        false => word.clone(),
    };
    words.map(word).collect()
}

/// The names that a word stands for: `./test/`, `src/{a,b}.test.js`,
/// `tests/*`.
pub(super) fn names_in(word: &str) -> Vec<String> {
    let names = spelled(word);
    let bare = |name: String| {
        let mut name = name.trim_start_matches("./").trim_end_matches('/');
        while let Some((folder, "*" | DEEP | LOOSE)) = name.rsplit_once('/') {
            name = folder;
        }
        match name {
            "*" | DEEP | LOOSE => String::new(),
            name => name.to_string(),
        }
    };
    names.into_iter().map(bare).collect()
}

/// `src/{a,b}.js` as `src/a.js` and `src/b.js`, in this order.
pub(super) fn spelled(word: &str) -> Vec<String> {
    let mut names = vec![word.to_string()];
    while let Some(at) = names.iter().position(|name| pair_of_braces(name).is_some()) {
        let name = names.remove(at);
        let Some((before, options, after)) = pair_of_braces(&name) else {
            break;
        };
        let options = options.split(',');
        let options = options.map(|option| format!("{before}{option}{after}"));
        names.splice(at..at, options.collect::<Vec<_>>());
        if names.len() > MAX_NAMES {
            return vec![word.to_string()];
        }
    }
    names
}

/// The first `{a,b}` in `name`, with what is before and after it.
fn pair_of_braces(name: &str) -> Option<(&str, &str, &str)> {
    let end = name.find('}')?;
    let start = name[..end].rfind('{')?;
    let options = &name[start + 1..end];
    let is_pair = options.contains(',') && !name[..start].ends_with('$');
    is_pair.then_some((&name[..start], options, &name[end + 1..]))
}

/// Whether all that `inner` stands for is in `name`. Each is a file, a
/// folder, a pattern or a test in a file: `a.py::test_x`.
pub(super) fn holds(name: &str, inner: &str) -> bool {
    if !name.contains('*') {
        let rest = inner.strip_prefix(name);
        return rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', ':']));
    }
    let own: Vec<&str> = name.split('/').collect();
    let file = inner.split(':').next().unwrap_or(inner);
    let parts: Vec<&str> = file.split('/').collect();
    let has_all = |own: &[&str]| matches(own, &parts, |part| *part == DEEP, |a, b| fits(a, b));
    if name == inner || has_all(&own) {
        return true;
    }
    // The tests of a folder have such names: `test/**/*.test.js` holds
    // `test/api`.
    let is_folder = !inner.contains(['*', '.', ':']);
    match own.as_slice() {
        [.., DEEP, last] => is_folder && is_usual(last) && has_all(&own[..own.len() - 1]),
        _ => false,
    }
}

/// Whether one test can be in both.
pub(super) fn can_share(a: &str, b: &str) -> bool {
    let (a, b) = (a.replace(LOOSE, DEEP), b.replace(LOOSE, DEEP));
    if holds(&a, &b) || holds(&b, &a) {
        return true;
    }
    let is_file = |name: &str| !name.contains('*') && name.contains(['.', ':']);
    let is_pattern = a.contains('*') || b.contains('*');
    let (a_base, b_base) = (Path::new(base(&a)), Path::new(base(&b)));
    is_pattern
        && !is_file(&a)
        && !is_file(&b)
        && (a_base.starts_with(b_base) || b_base.starts_with(a_base))
}

/// The folder that a pattern starts in: `src/a` for `src/a/b*/*.js`.
fn base(name: &str) -> &str {
    match name.find('*') {
        Some(at) => name[..at].rsplit_once('/').map_or("", |(folder, _)| folder),
        None => name,
    }
}

/// The folder that the tests at `name` are about: `web` for `web/tests`, and
/// the one where they run for `tests` and `test/*.test.js`.
pub(super) fn beside_tests(name: &str) -> &Path {
    let mut folder = name;
    while folder.contains('*') {
        let (before, last) = folder.rsplit_once('/').unwrap_or(("", folder));
        if !is_usual(last) {
            break;
        }
        folder = before;
    }
    let mut folder = Path::new(folder);
    while let (Some(last), Some(parent)) = (folder.file_name(), folder.parent()) {
        let mut usual = ["test", "tests", "spec", "specs", "__tests__", "t", "src"].iter();
        if !usual.any(|usual| last == *usual) {
            break;
        }
        folder = parent;
    }
    folder
}

/// Whether a part of a pattern is one that all files of tests have: `**`,
/// `*.test.js`.
fn is_usual(part: &str) -> bool {
    const USUAL: &[&str] = &[
        "test", "tests", "spec", "specs", "js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts",
        "py", "rb", "php", "exs", "bats", "t", "svelte", "vue",
    ];
    let mut words = name_parts(part).into_iter();
    part.contains('*') && words.all(|word| USUAL.contains(&word.as_str()))
}

/// Whether all that the part `inner` of a path stands for fits `part`.
fn fits(part: &str, inner: &str) -> bool {
    match (part, inner) {
        (_, DEEP) => false,
        (LOOSE, _) => true,
        (_, LOOSE) => false,
        _ => {
            let chars = |text: &str| text.chars().collect::<Vec<char>>();
            let is_star = |c: &char| *c == '*';
            // A `*` in `inner` stands for more than any other sign.
            let is_one = |own: &char, c: &char| own == c || (*own == '?' && *c != '*');
            matches(&chars(part), &chars(inner), is_star, is_one)
        }
    }
}

/// Whether `pattern` fits all of `text`. What `is_star` stands for any number
/// of items, and each other one for an item that it `fits`.
fn matches<T>(
    pattern: &[T],
    text: &[T],
    is_star: impl Fn(&T) -> bool,
    fits: impl Fn(&T, &T) -> bool,
) -> bool {
    let (mut at, mut read) = (0, 0);
    // The last star, and the text after what it stands for so far.
    let mut star = None;
    while read < text.len() {
        match pattern.get(at) {
            Some(item) if is_star(item) => {
                star = Some((at, read));
                at += 1;
            }
            Some(item) if fits(item, &text[read]) => {
                at += 1;
                read += 1;
            }
            _ => {
                let Some((star_at, after)) = &mut star else {
                    return false;
                };
                *after += 1;
                (at, read) = (*star_at + 1, *after);
            }
        }
    }
    pattern[at..].iter().all(is_star)
}

#[cfg(test)]
mod tests {
    use super::super::shell::segments;
    use super::*;

    #[test]
    fn what_a_word_stands_for() {
        for (command, names) in [
            ("x ./test/", &["test"][..]),
            ("x tests/*", &["tests"]),
            ("x 'tests/**/*'", &["tests"]),
            ("x '**/*.test.js'", &["**/*.test.js"]),
            ("x test/**/*.test.js", &["test/**?/*.test.js"]),
            ("x src/{a,b}.test.js", &["src/a.test.js", "src/b.test.js"]),
            (
                "x {a,b}/{c,d}.js",
                &["a/c.js", "a/d.js", "b/c.js", "b/d.js"],
            ),
            ("x ${DIR}/a.js", &["${DIR}/a.js"]),
            ("x '{a}/b.js'", &["{a}/b.js"]),
        ] {
            let words = words_of(&segments(command)[0]);
            let mut found = names_in(&words[1]);
            found.sort();
            assert_eq!(found, names, "{command}");
        }
        let many = format!("{}.js", "{a,b}".repeat(12));
        assert_eq!(names_in(&many), std::slice::from_ref(&many));
    }

    #[test]
    fn what_a_name_holds() {
        for (name, inner, all, some) in [
            ("test", "test/a.test.js", true, true),
            ("test", "test/**/*.test.js", true, true),
            ("test", "tests/a.test.js", false, false),
            ("a.py", "a.py::test_x", true, true),
            // All in the folder, or only what is right in it.
            ("test/**/*.test.js", "test", true, true),
            ("test/**/*.test.js", "test/api/a.test.js", true, true),
            ("test/**/*.test.js", "test/*.test.js", true, true),
            ("test/*.test.js", "test", false, true),
            ("test/*.test.js", "test/**/*.test.js", false, true),
            ("test/*.test.js", "test/a.test.js:12", true, true),
            ("test/*.test.js", "test/api/a.test.js", false, false),
            ("test/*/*.test.js", "test/api/a.test.js", true, true),
            // Without quotes it is not known.
            ("test/**?/*.test.js", "test/a.test.js", false, true),
            ("test/**?/*.test.js", "test/api/a.test.js", true, true),
            ("test/**?/*.test.js", "test/x/y/a.test.js", false, true),
            ("test/**/*.test.js", "test/**?/*.test.js", true, true),
            ("test/**?/*.test.js", "test/**/*.test.js", false, true),
            // Other names.
            ("test/*.spec.js", "test/a.test.js", false, false),
            ("test/**/*.unit.test.js", "test", false, true),
            ("test/login*.js", "test/login_a.js", true, true),
            ("test/login*.js", "test/log*.js", false, true),
            ("test/log*.js", "test/login*.js", true, true),
            ("api/*.js", "web/*.js", false, false),
        ] {
            assert_eq!(holds(name, inner), all, "{name} {inner}");
            assert_eq!(can_share(name, inner), some, "{name} {inner}");
        }
        // Not more than the product of their lengths.
        let (stars, text) = ("a*".repeat(400), "a".repeat(4000));
        assert!(!holds(&format!("{stars}b"), &text));
    }

    #[test]
    fn what_tests_are_about() {
        for (name, folder) in [
            ("tests", ""),
            ("web/tests", "web"),
            ("test/*.test.js", ""),
            ("web/test/**/*.test.js", "web"),
            ("test/login*.test.js", "test/login*.test.js"),
        ] {
            assert_eq!(beside_tests(name), Path::new(folder), "{name}");
        }
    }
}
