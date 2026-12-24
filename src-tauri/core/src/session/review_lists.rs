//! Which tests a run gets from another command: `ls test/a* | xargs npx
//! vitest run`, `find tests -name 'test_a*.py' -exec pytest {} +`.
//!
//! The words of the run do not say that. When the other command only lists
//! files by their names, those are the names of the run
//! ([`super::review_scope`]). If not, some tests ran, and it is not known
//! which: that can be others each time.

use super::command_files::Placed;
use super::review_launchers::launch;
use super::review_options::{Meaning, Means, LISTED, PATH};
use super::shell::{program_name, RedirectKind};
use std::path::Path;

/// What says which files the run `commands[at]` gets from another command.
/// Nothing when it gets none.
pub(super) fn said_by_list(commands: &[Placed], at: usize) -> Vec<Meaning> {
    let segment = &commands[at].segment;
    let is_given = |words: &[String]| launch(words).is_some_and(|launch| launch.is_given_files);
    let own = launch(&segment.words).filter(|launch| launch.is_given_files);
    let names = match own {
        Some(launch) => match launch.finds {
            Some(find) => listed(find),
            None => {
                let end = segment.words.len() - launch.program.len();
                listed_before(commands, at).filter(|_| !reads_file(&segment.words[..end]))
            }
        },
        // `xargs sh -c 'npx vitest run {}'`
        None if segment.within.iter().any(|words| is_given(words)) => None,
        None => return Vec::new(),
    };
    let means = |kind, value| Meaning {
        value: Some(value),
        ..Meaning::new("", Means::Only(kind))
    };
    match names {
        Some(names) => names.into_iter().map(|name| means(PATH, name)).collect(),
        None => vec![means(LISTED, "$(…)".to_string())],
    }
}

/// `xargs -a tests.txt`
fn reads_file(words: &[String]) -> bool {
    let is_option = |word: &String| word == "-a" || word.starts_with("--arg-file");
    words.iter().any(is_option)
}

/// The files that the command before `commands[at]` lists for it. `None`: not
/// known, or others than those (`ls test | head -3 | xargs`).
fn listed_before(commands: &[Placed], at: usize) -> Option<Vec<String>> {
    let segment = &commands[at].segment;
    let is_input = |kind| matches!(kind, RedirectKind::Read | RedirectKind::Text);
    if segment.redirects.iter().any(|from| is_input(from.kind)) {
        return None;
    }
    let before = commands[..at].iter().map(|command| &command.segment);
    let is_in_pipe = before
        .rev()
        .take_while(|part| part.op == "|" && part.list == segment.list);
    let parts: Vec<_> = is_in_pipe.collect();
    match parts.as_slice() {
        [first] if first.closes == 0 => listed(&first.words),
        _ => None,
    }
}

/// The files that a command lists, as patterns: `src/**/*.test.ts` for `find
/// src -name '*.test.ts'`. `None` when its words do not say that.
fn listed(words: &[String]) -> Option<Vec<String>> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (program, args) = words.split_first()?;
    let program = program_name(program);
    if program == "find" {
        return found(args);
    }
    let (options, names): (Vec<&str>, Vec<&str>) =
        args.iter().partition(|arg| arg.starts_with('-'));
    let has_only = |known: &[&str]| options.iter().all(|option| known.contains(option));
    let as_they_are = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    match (program.as_str(), names.as_slice()) {
        // What is in a folder is listed without the name of that.
        ("ls", names) => {
            let is_file = |name: &&str| {
                Path::new(name).extension().is_some() || !name.ends_with('/') && name.contains('*')
            };
            let are_files = !names.is_empty() && names.iter().all(is_file);
            (are_files && has_only(&["-1", "-d"])).then(|| as_they_are(names))
        }
        ("echo", names) if options.is_empty() => Some(as_they_are(names)),
        ("go", ["list", names @ ..]) if options.is_empty() => Some(as_they_are(names)),
        ("git", ["ls-files", names @ ..]) if has_only(&["-z", "-c", "--cached", "--"]) => {
            // A `*` stands for folders too.
            let names = names.iter().map(|name| match name.rsplit_once('/') {
                _ if !name.contains('*') => name.to_string(),
                Some((folder, name)) => format!("{folder}/**/{name}"),
                None => format!("**/{name}"),
            });
            Some(names.collect())
        }
        _ => None,
    }
}

/// [`listed`], for the arguments of `find`: `src -type f -name '*.test.ts'`.
fn found(args: &[&str]) -> Option<Vec<String>> {
    let is_folder = |arg: &&&str| !arg.starts_with(['-', '(', '!']);
    let folders = args.iter().take_while(is_folder).count();
    let (folders, mut rest) = args.split_at(folders);
    let mut pattern = None;
    while let [first, ..] = rest {
        rest = match (*first, &rest[1..]) {
            ("-print" | "-print0", []) => &[],
            ("-type", ["f", rest @ ..]) => rest,
            ("-name", [name, rest @ ..]) if pattern.is_none() => {
                pattern = Some(*name);
                rest
            }
            ("-not" | "!", ["-path", path, rest @ ..]) if path.contains("node_modules") => rest,
            _ => return None,
        };
    }
    let pattern = pattern?;
    let folders = if folders.is_empty() { &["."] } else { folders };
    let folders = folders.iter().map(|folder| folder.trim_end_matches('/'));
    let names = folders.map(|folder| match folder {
        "." => format!("**/{pattern}"),
        folder => format!("{folder}/**/{pattern}"),
    });
    Some(names.collect())
}

#[cfg(test)]
mod tests {
    use super::super::command_files::placed;
    use super::super::shell::segments;
    use super::*;

    /// What the last command in `text` is given: the names, and `?` for those
    /// that are not known.
    fn given(text: &str) -> Vec<String> {
        let segments = segments(text);
        let commands = placed(&segments, None, None);
        let said = said_by_list(&commands, commands.len() - 1).into_iter();
        let name = |meaning: Meaning| match meaning.means {
            Means::Only(PATH) => meaning.value.unwrap(),
            _ => "?".to_string(),
        };
        said.map(name).collect()
    }

    #[test]
    fn the_files_that_a_run_is_given() {
        for (text, expected) in [
            ("npx vitest run a.test.ts", vec![]),
            ("ls test/a*.ts | xargs npx vitest run", vec!["test/a*.ts"]),
            (
                "ls -1 a.test.ts b.test.ts | xargs npx jest",
                vec!["a.test.ts", "b.test.ts"],
            ),
            ("echo tests/a.py | xargs pytest", vec!["tests/a.py"]),
            (
                "find test -name '*.test.js' | xargs node --test",
                vec!["test/**/*.test.js"],
            ),
            (
                "find . -type f -name 'test_*.py' -print0 | xargs -0 pytest",
                vec!["**/test_*.py"],
            ),
            (
                "find a b/ -name '*.py' -exec pytest {} +",
                vec!["a/**/*.py", "b/**/*.py"],
            ),
            (
                "git ls-files 'src/*.test.ts' | xargs npx vitest run",
                vec!["src/**/*.test.ts"],
            ),
            ("go list ./web/... | xargs go test", vec!["./web/..."]),
            // Not by the names alone.
            ("cat list.txt | xargs pytest", vec!["?"]),
            ("grep -rl login tests | xargs pytest", vec!["?"]),
            ("ls test/*.ts | head -3 | xargs npx vitest run", vec!["?"]),
            ("find . -name '*.py' -newer a | xargs pytest", vec!["?"]),
            ("ls test | xargs npx vitest run", vec!["?"]),
            ("xargs -a list.txt pytest", vec!["?"]),
            ("xargs pytest < list.txt", vec!["?"]),
            (
                "git diff --name-only | xargs -I{} sh -c 'pytest {}'",
                vec!["?"],
            ),
        ] {
            assert_eq!(given(text), expected, "{text}");
        }
    }
}
