//! Reads what a function of a shell text does where the text calls it.
//!
//! `t() { npm test -- "$1" | tail -5; }; t a; t b` runs the tests twice, and
//! not the same ones. So the body is put in the place of each call, with the
//! arguments of that call. What is not called, as far as the text tells
//! (`export -f t; parallel t ::: a b`), stays where it is written, and it is
//! not known whether it runs.

use super::{is_assignment, mark_group, program_at, program_name, Group, Reader, RedirectKind};
use super::{Segment, MAX_DEPTH};
use regex::{Captures, Regex};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

/// A function that the text defines.
#[derive(Debug, PartialEq)]
pub(super) struct Function {
    name: String,
    /// Another one for each definition.
    number: usize,
    /// The list that the definition is in.
    list: usize,
    /// `name() ( … )`
    is_subshell: bool,
}

/// Where a function that was read is in [`Reader::out`].
struct Defined {
    function: Arc<Function>,
    start: usize,
    end: usize,
    is_called: bool,
}

/// When a text has more commands than this, no more calls are read.
const MAX_COMMANDS: usize = 2000;

impl Reader<'_> {
    /// Makes the commands read since `start` the body of a function.
    pub(super) fn define(&mut self, name: String, start: usize, list: usize, is_subshell: bool) {
        self.lists += 1;
        let function = Arc::new(Function {
            name,
            number: self.lists,
            list,
            is_subshell,
        });
        let body = &mut self.out[start..];
        mark_group(body, list, Group::Function);
        belong_to(body, &function);
    }

    /// Puts what the functions do in the place of their calls.
    pub(super) fn put_in_functions(&mut self) {
        let mut known: Vec<Defined> = Vec::new();
        // The calls that the next command comes from: where their commands end,
        // and the number of the function.
        let mut calls: Vec<(usize, usize)> = Vec::new();
        let mut at = 0;
        while at < self.out.len() {
            calls.retain(|(end, _)| at < *end);
            if let Some(function) = self.out[at].body_of.clone() {
                let is_of_it = |segment: &&Segment| segment.body_of.as_ref() == Some(&function);
                let end = at + self.out[at..].iter().take_while(is_of_it).count();
                known.push(Defined {
                    function,
                    start: at,
                    end,
                    is_called: false,
                });
                at = end;
                continue;
            }
            let is_free = |defined: &Defined| {
                let number = defined.function.number;
                !calls.iter().any(|(_, active)| *active == number)
            };
            let name = call_of(&self.out[at]).map(|name| self.out[at].words[name].as_str());
            let is_called = |defined: &&mut Defined| Some(defined.function.name.as_str()) == name;
            let latest = known.iter_mut().rev().find(is_called);
            let can_go_on = self.out.len() < MAX_COMMANDS && calls.len() < MAX_DEPTH as usize;
            let Some(called) = latest.filter(|latest| can_go_on && is_free(latest)) else {
                at += 1;
                continue;
            };
            called.is_called = true;
            let (function, body) = (Arc::clone(&called.function), called.start..called.end);
            let before = self.out.len();
            let end = self.call(at, &function, body);
            let more = self.out.len() - before;
            for (end, _) in &mut calls {
                *end += more;
            }
            calls.push((end, function.number));
        }
        for defined in known.iter().rev() {
            let body = &mut self.out[defined.start..defined.end];
            if defined.is_called {
                let nothing = in_place_of(body, &defined.function);
                self.out.splice(defined.start..defined.end, [nothing]);
            } else {
                leave_as_written(body);
            }
        }
    }

    /// Replaces the call at `at` with the commands of `function`, which are at
    /// `body`. Returns where they end.
    fn call(&mut self, at: usize, function: &Function, body: std::ops::Range<usize>) -> usize {
        let call = self.out[at].clone();
        let mut commands = self.out[body].to_vec();
        let name = call_of(&call).unwrap_or(0);
        let set = call.words[..name].iter().filter(|word| is_assignment(word));
        let set: Vec<String> = set.cloned().collect();
        let args = call.words[name + 1..].iter().cloned();
        let mut args = Args(Some(args.collect()));

        let is_own = |segment: &Segment| segment.list == function.list;
        strip_groups_around(&mut commands, function);
        let mut lists = HashMap::from([(function.list, call.list)]);
        let mut scripts = Vec::new();
        let to_file = |kind: RedirectKind| !matches!(kind, RedirectKind::Read | RedirectKind::Text);
        let redirects = call.redirects.iter().filter(|to| to_file(to.kind));
        let mut before: Option<Segment> = None;
        for (index, segment) in commands.iter_mut().enumerate() {
            let as_written = segment.clone();
            if args.fill_in(segment) {
                scripts.push(index);
            }
            if is_own(segment) {
                args.shift(&as_written, before.as_ref());
                before = Some(as_written);
                segment.redirects.splice(0..0, redirects.clone().cloned());
                segment.conditional |= call.conditional;
                segment.negated |= call.negated;
                segment.times = match (segment.times, call.times) {
                    (Some(own), Some(times)) => own.checked_mul(times),
                    _ => None,
                };
                if program_at(&segment.words).is_some() {
                    segment.words.splice(0..0, set.iter().cloned());
                    segment.quoted.splice(0..0, set.iter().map(|_| false));
                }
            }
            segment.elevated |= call.elevated;
            segment.remote |= call.remote;
            segment.pipefail |= call.pipefail;
            segment.errexit |= call.errexit;
            segment.within.splice(0..0, call.within.iter().cloned());
            segment.body_of = None;
            segment.list = *lists.entry(segment.list).or_insert_with(|| {
                self.lists += 1;
                self.lists
            });
        }
        let mut own = commands.iter_mut().filter(|one| one.list == call.list);
        if let Some(first) = own.next() {
            first.opens.splice(0..0, call.opens);
            if first.input.is_none() {
                first.input = call.input;
            }
        }
        if let Some(last) = commands.iter_mut().rfind(|one| one.list == call.list) {
            last.closes += call.closes;
            last.background |= call.background;
            last.op = call.op;
        }
        let count = commands.len();
        self.out.splice(at..=at, commands);
        // `t bash -c 'npm test'`, with `"$@"` in the body.
        let end_from = self.out.len() - (at + count);
        for index in scripts.into_iter().rev() {
            self.expand_at(at + index, 0);
        }
        self.out.len() - end_from
    }
}

/// Which word of a command is the name of the function that it can call.
fn call_of(segment: &Segment) -> Option<usize> {
    let at = program_at(&segment.words)?.at;
    // `command npm` is the program, also when a function has that name.
    let is_before = |word: &String| is_assignment(word) || word == "time";
    segment.words[..at].iter().all(is_before).then_some(at)
}

/// Makes `commands` a part of the body of `function`. Functions that are
/// defined in it are not looked for.
pub(super) fn belong_to(commands: &mut [Segment], function: &Arc<Function>) {
    leave_as_written(commands);
    for segment in commands {
        segment.body_of = Some(Arc::clone(function));
    }
}

/// It is not known whether the functions among `commands` run.
fn leave_as_written(commands: &mut [Segment]) {
    for segment in commands {
        if segment.body_of.take().is_some() {
            segment.conditional = true;
            let is_function = |kind: &&mut Group| **kind == Group::Function;
            for kind in segment.opens.iter_mut().filter(is_function) {
                *kind = Group::Branch;
            }
        }
    }
}

/// How many groups around `function` begin and end with its body.
fn groups_around(body: &[Segment], function: &Function) -> (usize, usize) {
    let own = || body.iter().filter(|segment| segment.list == function.list);
    let of_it = |kind: &Group| *kind == Group::Function;
    let begin = own()
        .next()
        .and_then(|first| first.opens.iter().position(of_it));
    let begin = begin.unwrap_or(0);
    let opened: usize = own().map(|segment| segment.opens.len()).sum();
    let closed: usize = own().map(|segment| segment.closes).sum();
    (begin, closed.saturating_sub(opened - begin))
}

/// Leaves only the group that the function itself is.
fn strip_groups_around(body: &mut [Segment], function: &Function) {
    let (begin, end) = groups_around(body, function);
    let is_own = |segment: &&mut Segment| segment.list == function.list;
    if let Some(first) = body.iter_mut().find(is_own) {
        first.opens.drain(..begin);
        if let Some(kind) = first.opens.first_mut().filter(|_| function.is_subshell) {
            *kind = Group::Subshell;
        }
    }
    if let Some(last) = body.iter_mut().rfind(is_own) {
        last.closes -= end.min(last.closes);
        last.op = "";
    }
}

/// A command that does nothing, for the definition of `function` with this
/// body.
fn in_place_of(body: &[Segment], function: &Function) -> Segment {
    let (begin, end) = groups_around(body, function);
    let own = || body.iter().filter(|segment| segment.list == function.list);
    let around = own().next().map_or(&[][..], |first| &first.opens[..begin]);
    Segment {
        words: vec![":".to_string()],
        quoted: vec![false],
        opens: around.to_vec(),
        closes: end,
        op: own().next_back().map_or("", |last| last.op),
        list: function.list,
        times: Some(1),
        ..Segment::default()
    }
}

/// What a call gives to its function; `None` when that is not known.
struct Args(Option<Vec<String>>);

impl Args {
    /// Puts the values of `$1` and `$@` in the words of `segment`. Whether
    /// that can have made it the command of another script.
    fn fill_in(&self, segment: &mut Segment) -> bool {
        let Some(args) = &self.0 else {
            return false;
        };
        let has_one = |text: &String| text.contains('$');
        for redirect in segment
            .redirects
            .iter_mut()
            .filter(|to| has_one(&to.target))
        {
            redirect.target = in_text(&redirect.target, args);
        }
        if !segment.words.iter().any(has_one) {
            return false;
        }
        let program = program_at(&segment.words).map_or(usize::MAX, |program| program.at);
        // `$1` is a field or a group there.
        let is_code = segment.words.get(program).is_some_and(|word| {
            let name = program_name(word);
            ["awk", "gawk", "mawk", "perl", "sed", "jq", "ruby", "node"].contains(&name.as_str())
        });
        let (mut words, mut quoted) = (Vec::new(), Vec::new());
        let old = std::mem::take(&mut segment.words).into_iter();
        for (at, (word, is_quoted)) in old.zip(std::mem::take(&mut segment.quoted)).enumerate() {
            let values = match word.trim_start_matches('$').trim_matches(['{', '}']) {
                _ if !word.starts_with('$') => None,
                "@" | "*" => Some(args.clone()),
                number => number
                    .parse()
                    .ok()
                    .filter(|number| *number > 0)
                    .map(|number: usize| args.get(number - 1).cloned().into_iter().collect()),
            };
            match values {
                // `eval "$1"`, `bash -c "$*"`, or `$1` as it is: more than one
                // word.
                Some(values) if at == program && !is_quoted => {
                    words.extend(["eval".to_string(), values.join(" ")]);
                    quoted.extend([false, true]);
                }
                Some(values) if values.is_empty() && is_quoted && word != "$@" => {
                    words.push(String::new());
                    quoted.push(true);
                }
                Some(values) => {
                    quoted.extend(values.iter().map(|_| is_quoted));
                    words.extend(values);
                }
                None => {
                    let is_text = has_one(&word) && !is_code;
                    words.push(if is_text { in_text(&word, args) } else { word });
                    quoted.push(is_quoted);
                }
            }
        }
        (segment.words, segment.quoted) = (words, quoted);
        true
    }

    /// Follows `shift` and `set -- a b`. `before`: the command before it.
    fn shift(&mut self, segment: &Segment, before: Option<&Segment>) {
        let word = |at: usize| segment.words.get(at).map(String::as_str);
        match word(0) {
            Some("shift") => {
                let count = word(1).map_or(Some(1), |count| count.parse().ok());
                let is_sure = !segment.conditional
                    && before.is_none_or(|before| {
                        !matches!(before.op, "&&" | "||") || works_always(&before.words)
                    });
                let args = self.0.take();
                self.0 = args
                    .zip(count.filter(|_| is_sure))
                    .map(|(mut args, count)| {
                        args.drain(..count.min(args.len()));
                        args
                    });
            }
            Some("set") if segment.words.iter().any(|word| word == "--") => self.0 = None,
            _ => {}
        }
    }
}

/// `local name=$1`
fn works_always(words: &[String]) -> bool {
    let is_one = |word: &String| {
        [
            "local", "declare", "typeset", "echo", "printf", "export", "shift",
        ]
        .contains(&word.as_str())
    };
    words
        .first()
        .is_none_or(|word| is_one(word) || is_assignment(word))
}

/// `text` with the values of the arguments that it names.
fn in_text(text: &str, args: &[String]) -> String {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\$(?:([1-9@*#])|\{([1-9][0-9]*|[@*#])(?::?-([^}]*))?\})")
            .expect("a valid pattern")
    });
    let value = |found: &Captures| {
        let name = found
            .get(1)
            .or(found.get(2))
            .map_or("", |name| name.as_str());
        let value = match name {
            "@" | "*" => args.join(" "),
            "#" => args.len().to_string(),
            number => {
                let at = number.parse::<usize>().map_or(0, |number| number - 1);
                args.get(at).cloned().unwrap_or_default()
            }
        };
        match found.get(3) {
            Some(usual) if value.is_empty() => usual.as_str().to_string(),
            _ => value,
        }
    };
    NAMED.replace_all(text, value).into_owned()
}

#[cfg(test)]
mod tests {
    use super::super::{segments, steps, Part, Step};
    use super::*;

    /// The commands of the text as they run: `( … )` a subshell, `< … >` a
    /// function, `[ … ]` what is not known to run.
    fn shape(command: &str) -> String {
        fn write(segments: &[Segment], steps: &[Step]) -> String {
            let texts = steps.iter().map(|step| {
                let text = match &step.part {
                    Part::Command(at) => segments[*at].words.join(" "),
                    Part::Group(kind, inner) => {
                        let (open, close) = match kind {
                            Group::Brace => ('{', '}'),
                            Group::Subshell | Group::Shell => ('(', ')'),
                            Group::Function => ('<', '>'),
                            Group::Branch => ('[', ']'),
                        };
                        format!("{open}{}{close}", write(segments, inner))
                    }
                };
                format!("{text}{}", step.op)
            });
            texts.collect::<Vec<_>>().join(" ")
        }
        let segments = segments(command);
        write(&segments, &steps(&segments, 0))
    }

    #[test]
    fn a_function_runs_where_it_is_called() {
        for (command, expected) in [
            ("t() { a; b; }; t; c", ":; <a; b>; c"),
            ("t() { a; b; }\nt\nt", ":; <a; b>; <a; b>"),
            ("function t { a; }; t && c", ":; <a>&& c"),
            ("function t () { a; }; t || c", ":; <a>|| c"),
            ("t() ( cd web; a ); t; b", ":; (cd web; a); b"),
            ("t() { a | b; }; t | c; d", ":; <a| b>| c; d"),
            ("t() { { a; b; } | c; }; t", ":; <{a; b}| c>"),
            // The one before it, and what another one calls.
            ("t() { a; }; t; t() { b; }; t", ":; <a>; :; <b>"),
            ("m() { t x; }; t() { a $1; }; m", ":; :; <<a x>>"),
            ("t() { t; }; t", ":; <t>"),
            // Not called, as far as is known.
            ("t() { a; }; xargs t", "[a]; xargs t"),
            ("t() { a; }; command t", "[a]; command t"),
            // The definition is in a group.
            ("if a; then t() { b; }; fi; t; c", "[a; :]; <b>; c"),
            ("(t() { b; }; t); c", "(:; <b>); c"),
            ("for d in a b; do t() { b; }; t $d; done", "[:; <b>]"),
        ] {
            assert_eq!(shape(command), expected, "{command}");
        }
    }

    #[test]
    fn a_function_has_the_arguments_of_its_call() {
        for (call, expected) in [
            // (body, call), and what then runs
            (("npm test -- \"$1\"", "t a.ts"), "<npm test -- a.ts>"),
            (("npm test -- $1 $2", "t a.ts"), "<npm test -- a.ts>"),
            (("npm test -- \"$@\"", "t a b"), "<npm test -- a b>"),
            (("npm test -- ${2:-all} $#", "t a"), "<npm test -- all 1>"),
            (("a > logs/$1.txt; b $1", "t x"), "<a; b x>"),
            (
                ("local d=$1; shift; \"$@\"", "t web npm test"),
                "<local d=web; shift; npm test>",
            ),
            (
                ("local d=$1 && shift && $@", "t web npm test"),
                "<local d=web&& shift&& {npm test}>",
            ),
            // It is not known how often.
            (
                ("[ $1 = x ] && shift; a $1", "t x y"),
                "<[ x = x ]&& shift; a $1>",
            ),
            // The arguments are a command.
            (("$1", "t 'npm test'"), "<{npm test}>"),
            (
                ("eval \"$2\"", "t x 'cd web && npm test'"),
                "<{{cd web&& npm test}}>",
            ),
            (("bash -c \"$*\"", "t npm test"), "<({npm test})>"),
            (
                ("\"$@\"", "t bash -c 'cd web && npm test'"),
                "<(cd web&& npm test)>",
            ),
            // A field, not an argument.
            (("a $1 | awk '{print $1}'", "t x"), "<a x| awk {print $1}>"),
            // Its variables are those of what it runs.
            (("x=1; npm test", "CI=1 t"), "<x=1; CI=1 npm test>"),
        ] {
            let (body, line) = call;
            let command = format!("t() {{ {body}; }}; {line}");
            assert_eq!(shape(&command), format!(":; {expected}"), "{command}");
        }
    }

    #[test]
    fn a_call_says_how_its_commands_run() {
        let all = segments("t() { a \"$(b $1)\"; }\nset -e\nfor d in x y z; do t $d; done > log");
        let shown: Vec<_> = all.iter().map(|one| one.words.join(" ")).collect();
        assert_eq!(shown, [":", "set -e", "b $d", "a $(b $d)"]);
        let [.., inner, own] = &all[..] else {
            panic!("no commands");
        };
        assert!(own.conditional && own.errexit && own.times == Some(3));
        assert_eq!((own.list, own.redirects.len()), (0, 1));
        assert!(inner.list != 0 && inner.redirects.is_empty());
        // What does not end: each call makes two others.
        let mut many = "f0() { a; }\n".to_string();
        for at in 1..40 {
            many += &format!("f{at}() {{ f{0}; f{0}; }}\n", at - 1);
        }
        assert!(segments(&(many + "f39")).len() < 2 * MAX_COMMANDS);
    }
}
