//! What `sed -i` and `perl -pi` do to the text of a file, for
//! [`super::shell_edits`].
//!
//! Only `s/old/new/` and lines that are added are read. All else can leave
//! some of the text out: `/^it('a'/,/^});/d`.

use super::review_code::Replaced;
use std::iter::Peekable;
use std::str::Chars;

/// What `sed` or `perl` (`program`) with its arguments does.
pub(super) fn replaced_by_sed(program: &str, args: &[String]) -> Replaced {
    let mut texts = Vec::new();
    let scripts = scripts(program, args);
    let is_all = scripts.is_some_and(|scripts| {
        let read = |script: &&str| read(script, program == "sed", &mut texts).is_some();
        scripts.iter().filter(|script| !script.is_empty()).all(read)
    });
    Replaced { texts, is_all }
}

/// The scripts in `args`. `None` when they are in a file, or when only what
/// they print is kept (`-n`).
fn scripts<'a>(program: &str, args: &'a [String]) -> Option<Vec<&'a str>> {
    let mut scripts = Vec::new();
    let mut names = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if let Some(option) = arg.strip_prefix("--") {
            match option.split_once('=').unwrap_or((option, "")) {
                ("expression", "") => scripts.push(args.next()?),
                ("expression", script) => scripts.push(script),
                ("file" | "quiet" | "silent", _) => return None,
                _ => {}
            }
        } else if let Some(flags) = arg.strip_prefix('-') {
            // `-i.bak`: the rest is the name of the copy. `-MData::Dumper`
            let flags = flags.split(['i', 'M']).next().unwrap_or(flags);
            if flags.contains(['n', 'f']) {
                return None;
            }
            if let Some((_, script)) = flags.split_once('e') {
                scripts.push(match script {
                    "" => args.next()?,
                    // `-es/a/b/`
                    _ => arg.split_once('e')?.1,
                });
            }
        } else if !arg.is_empty() {
            names.push(arg);
        }
    }
    if scripts.is_empty() && program == "sed" {
        scripts.extend(names.first());
    }
    (!scripts.is_empty()).then_some(scripts)
}

/// Reads what `script` puts in the place of what into `texts`. `None`: it
/// does something else too.
fn read(script: &str, is_sed: bool, texts: &mut Vec<(String, String)>) -> Option<()> {
    let mut chars = script.chars().peekable();
    loop {
        while chars
            .next_if(|c| c.is_whitespace() || matches!(c, ';' | '{' | '}'))
            .is_some()
        {}
        if chars.peek().is_none() {
            return Some(());
        }
        skip_address(&mut chars)?;
        match chars.next()? {
            // `/x/{s/a/b/}`
            '{' => {}
            's' => texts.push(substitution(&mut chars)?),
            // `1i import x`
            'a' | 'i' if is_sed => texts.push((String::new(), added(&mut chars))),
            _ => return None,
        }
    }
}

/// `10,20`, `$`, `/describe/`, `/a/,/b/!`
fn skip_address(chars: &mut Peekable<Chars>) -> Option<()> {
    loop {
        let mark = match chars.peek()? {
            '0'..='9' | '$' | ',' | '~' | '+' | '!' | ' ' | '\t' => {
                chars.next();
                continue;
            }
            '/' => chars.next()?,
            // `\|a/b|`
            '\\' => chars.nth(1)?,
            _ => return Some(()),
        };
        while let Some(c) = chars.next().filter(|c| *c != mark) {
            if c == '\\' {
                chars.next();
            }
        }
        while chars.next_if(|c| matches!(c, 'I' | 'M')).is_some() {}
    }
}

/// The two texts of `s/old/new/`, after the `s`, without what escapes a
/// character.
fn substitution(chars: &mut Peekable<Chars>) -> Option<(String, String)> {
    let mark = chars.next()?;
    // `s{old}{new}`
    if mark.is_alphanumeric() || mark.is_whitespace() || "{([<\\".contains(mark) {
        return None;
    }
    let mut parts = [String::new(), String::new()];
    for part in &mut parts {
        loop {
            match chars.next()? {
                c if c == mark => break,
                '\\' => match chars.next()? {
                    'n' => part.push('\n'),
                    // Perl: `\Qa * b\E`
                    'Q' | 'E' => {}
                    other => part.push(other),
                },
                c => part.push(c),
            }
        }
    }
    // `e` runs the new text as code, and `w` writes to another file.
    while let Some(flag) = chars.next_if(|c| c.is_alphanumeric()) {
        if matches!(flag, 'e' | 'w') {
            return None;
        }
    }
    let [old, new] = parts;
    Some((old, new))
}

/// The lines that `a` or `i` adds, after that letter: to the end of the line,
/// or further when a backslash is before it.
fn added(chars: &mut Peekable<Chars>) -> String {
    let mut text = String::new();
    while let Some(c) = chars.next() {
        match c {
            '\\' => text.extend(chars.next()),
            '\n' => break,
            c => text.push(c),
        }
    }
    text.trim_start().to_string()
}

#[cfg(test)]
mod tests {
    use super::super::shell::segments;
    use super::*;

    #[test]
    fn what_a_script_replaces() {
        let pair = |old: &str, new: &str| (old.to_string(), new.to_string());
        for (command, texts, is_all) in [
            (
                "sed -i 's/it(/it.skip(/' a",
                vec![pair("it(", "it.skip(")],
                true,
            ),
            (
                "sed -i '' -e 's|a\\.b|c/d|g' a",
                vec![pair("a.b", "c/d")],
                true,
            ),
            (
                "sed -i -E '/login/s/it(/x(/' a",
                vec![pair("it(", "x(")],
                true,
            ),
            (
                "sed -i '10,20s/a/b/;$!s/c/d/2g' a",
                vec![pair("a", "b"), pair("c", "d")],
                true,
            ),
            (
                "sed -i.bak -e s/a/b/ -e 's/c/d/' a",
                vec![pair("a", "b"), pair("c", "d")],
                true,
            ),
            (
                "sed --in-place --expression=s/a/b/ a",
                vec![pair("a", "b")],
                true,
            ),
            (
                "sed -i '/x/{s/a/b/\ns/c/d/}' a",
                vec![pair("a", "b"), pair("c", "d")],
                true,
            ),
            ("sed -i '1i import x' a", vec![pair("", "import x")], true),
            (
                "sed -i '/x/a\\  one\\\ntwo' a",
                vec![pair("", "one\ntwo")],
                true,
            ),
            (
                "perl -pi -e 's/\\Qa*b\\E/c/' a",
                vec![pair("a*b", "c")],
                true,
            ),
            (
                "perl -0777 -i.bak -pe 's/a\\n/b/gs' a",
                vec![pair("a\n", "b")],
                true,
            ),
            // Something else too.
            ("sed -i 's/a/b/;/skip me/d' a", vec![pair("a", "b")], false),
            ("sed -i '3d' a", vec![], false),
            ("sed -i '12,$ d' a", vec![], false),
            ("sed -i '/a/,/b/c\\x' a", vec![], false),
            ("sed -i 'y/abc/xyz/' a", vec![], false),
            ("sed -ni '/a/p' a", vec![], false),
            ("sed -i -f fix.sed a", vec![], false),
            ("sed -i 's/a/date/e' a", vec![], false),
            ("sed -i \"$script\" a", vec![], false),
            ("sed -i s/a a", vec![], false),
            ("perl -ni -e 'print unless /a/' a", vec![], false),
            ("perl -pi -e 's{a}{b}' a", vec![], false),
            (
                "perl -pi -e 's/a/b/; $_ = \"\" if /c/' a",
                vec![pair("a", "b")],
                false,
            ),
            ("perl -pi a", vec![], false),
        ] {
            let words = &segments(command)[0].words;
            let found = replaced_by_sed(&words[0], &words[1..]);
            assert_eq!((found.texts, found.is_all), (texts, is_all), "{command}");
        }
    }
}
