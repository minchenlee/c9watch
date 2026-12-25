//! What the code that a command gives to an interpreter does to files
//! (`python3 - <<'EOF'`, `node -e '…'`), for [`super::review_programs`].
//!
//! It is no interpreter. It finds the calls that write, move or remove a
//! file, and reads which file from what they are given: a text, a variable
//! that was set to one, the words of a loop, or what the calls of a function
//! pass to it. When none of these tells, the act names no file.

use super::review_programs::{changes, Context};
use super::review_rules::pattern;
use super::review_runners::is_test_file;
use super::shell_edits::{does, Does};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::LazyLock;

/// What the code `text` does, in its order.
pub(super) fn done_by_code(text: &str, cx: &Context) -> Vec<Does> {
    let code = Code::read(text);
    let calls = code.calls();
    let read = calls.iter().filter(|call| call.does == What::Read);
    let read: HashSet<&String> = read
        .filter_map(|call| call.files.as_ref())
        .flatten()
        .collect();
    let mut out: Vec<Does> = Vec::new();
    for call in calls.iter().filter(|call| call.does != What::Read) {
        // After `os.chdir(…)` it is not known where a relative path is.
        let is_known = |file: &String| !code.changes_folder || file.starts_with('/');
        let files = call.files.as_ref();
        let files = files.filter(|files| files.iter().all(is_known));
        let names = || files.into_iter().flatten().map(String::as_str);
        let one = |does: Option<Does>| does.into_iter().collect::<Vec<_>>();
        let done = match (call.does, files) {
            (What::Start, _) => match call.files.as_deref() {
                Some([command]) => does(command, cx),
                _ => vec![Does::MayEdit],
            },
            (What::Remove { is_deep }, None) => {
                let paths = Vec::new();
                vec![Does::Remove { paths, is_deep }]
            }
            (What::Copy, None) => {
                let to = call.to.iter().flatten().map(String::as_str);
                one(cx.write_of(to))
            }
            (_, None) => vec![Does::Edit(Vec::new())],
            (What::Write, _) if names().all(|name| !read.contains(&name.to_string())) => {
                one(cx.write_of(names()))
            }
            (What::Empty, _) => one(cx.empty_of(names())),
            (What::Remove { is_deep }, _) => one(cx.remove_of(names(), is_deep)),
            (What::Move, _) => match call.to.as_deref() {
                Some([to]) => one(cx.move_of(names(), to)),
                _ => vec![Does::Edit(Vec::new())],
            },
            (What::Copy, _) => match call.to.as_deref() {
                Some([to]) => one(cx.copy_of(names(), to)),
                _ => vec![Does::Edit(Vec::new())],
            },
            _ => one(cx.edit_of(names())),
        };
        for does in done {
            if !out.contains(&does) {
                out.push(does);
            }
        }
    }
    out
}

/// What code does to the text of a file.
pub(super) struct Replaced {
    /// The texts that it puts in the place of others: `s.replace(old, new)`,
    /// `re.sub(old, new, s)`.
    pub texts: Vec<(String, String)>,
    /// That is all, as far as it shows. If not, it can leave out some of the
    /// text.
    pub is_all: bool,
}

/// What the code `text` does to the text of a file.
pub(super) fn replaced_by_code(text: &str) -> Replaced {
    static REPLACES: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\b(?:replace|replaceAll|sub|subn|gsub)\s*\("));
    /// `lines[:3] + lines[9:]`, `if 'login' not in line`
    static LEAVES_OUT: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?x) \bdel\s | \.(?:pop|remove|splice|slice|substring|substr|filter)\s*\(
            | \.r?(?:split|partition)\s*\( | \[ [^\[\]\n]* : [^\[\]\n]* \]
            | \bnot\s+in\b | \bcontinue\b | \bunless\b
            | \bfor\s[^\n]*\sin\s[^\n]*\sif\s",
        )
    });
    let code = Code::read(text);
    let one = |values: Vec<String>| <[String; 1]>::try_from(values).ok().map(|[one]| one);
    let calls = REPLACES.find_iter(text);
    let calls = calls.filter(|call| !code.is_quoted(call.start()));
    let replaced: Vec<Option<(String, String)>> = calls
        .map(|call| {
            let (args, _) = code.split(call.end())?;
            let [old, new, ..] = args.as_slice() else {
                return None;
            };
            let value = |arg: &Range<usize>| one(code.value(arg.clone(), call.start(), 0)?);
            Some((value(old)?, value(new)?))
        })
        .collect();
    let mut left_out = LEAVES_OUT.find_iter(text);
    let leaves_out = left_out.any(|found| !code.is_quoted(found.start()));
    Replaced {
        is_all: !replaced.is_empty() && replaced.iter().all(Option::is_some) && !leaves_out,
        texts: replaced.into_iter().flatten().collect(),
    }
}

/// What a call does with the files that it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Read,
    /// Makes them, or writes them whole.
    Write,
    /// Changes them.
    Edit,
    /// Leaves nothing in them.
    Empty,
    Remove {
        is_deep: bool,
    },
    Move,
    Copy,
    /// Starts another program. The file is then its command.
    Start,
}

struct Call {
    does: What,
    /// `None`: not known.
    files: Option<Vec<String>>,
    /// Where [`What::Move`] and [`What::Copy`] put them.
    to: Option<Vec<String>>,
}

/// How a name gets its value. An expression is given by its start.
#[derive(Clone, Copy)]
enum Value<'a> {
    /// `p = 'a.py'`
    Is(usize),
    /// `for p in ['a.py', 'b.py']`: each part of the expression. With
    /// several names (`for p, old in …`), the one with this index of each.
    EachOf(usize, Option<usize>),
    /// The argument with this index in the calls of the function.
    Given(&'a str, usize),
    /// `p += '.bak'`
    Unknown,
}

struct Binding<'a> {
    name: &'a str,
    /// Where in the text it holds.
    range: Range<usize>,
    value: Value<'a>,
}

/// All places are indexes in `text`.
struct Code<'a> {
    text: &'a str,
    /// The parts of the text that are in quotes or comments.
    quoted: Vec<Range<usize>>,
    /// In the order of the text.
    bindings: Vec<Binding<'a>>,
    /// The names of the functions that it defines.
    functions: HashSet<&'a str>,
    /// The functions that it takes out of a module with those for files, by
    /// the name that they have here: `import { writeFile as w } from 'fs'`.
    taken: HashMap<&'a str, &'a str>,
    /// It changes the folder that it is in.
    changes_folder: bool,
}

/// How often a value is looked up in others.
const MAX_DEPTH: u32 = 8;

impl<'a> Code<'a> {
    fn read(text: &'a str) -> Self {
        let mut code = Self {
            text,
            quoted: quoted(text),
            bindings: Vec::new(),
            functions: HashSet::new(),
            taken: HashMap::new(),
            changes_folder: text.contains("chdir("),
        };
        code.bindings = code.bindings();
        code.functions = code.functions();
        code.taken = code.taken();
        code
    }

    /// See [`Self::taken`].
    fn taken(&self) -> HashMap<&'a str, &'a str> {
        static IMPORTS: LazyLock<Regex> = LazyLock::new(|| {
            pattern(
                r#"(?x)
                \bfrom\s+(?:shutil|os|subprocess)\s+import\s+ (?: \((?<a>[^)]*)\) | (?<b>[^\n;\#]+) )
                | \bimport\s*\{(?<c>[^}]*)\}\s*from\s*
                    ['"](?:node:)?(?:fs|fs/promises|fs-extra|child_process)['"]
                | \{(?<d>[^{}]*)\}\s*=\s* (?:
                    (?:await\s+)?(?:require|import)\s*\(\s*
                        ['"](?:node:)?(?:fs|fs/promises|fs-extra|child_process)['"]
                    | (?:fs|fsp)\b )"#,
            )
        });
        /// `rm = shutil.rmtree`
        static SETS: LazyLock<Regex> = LazyLock::new(|| {
            pattern(
                r"(?xm) \b(?<name>[A-Za-z_$][\w$]*) \s*=\s*
                (?:(?:fs|fsp|promises|shutil|os|subprocess)\.)+ (?<of>\w+) \s* (?: $ | [;,] )",
            )
        });
        let is_code = |at: usize| !self.is_quoted(at);
        let mut taken = HashMap::new();
        for found in IMPORTS.captures_iter(self.text) {
            let list = found.iter().skip(1).flatten().next();
            for one in list.filter(|list| is_code(list.start())).into_iter() {
                for name in one.as_str().split(',') {
                    let mut words = name.split([' ', ':', '\n', '\t']);
                    let mut words = words.by_ref().filter(|word| !matches!(*word, "" | "as"));
                    if let Some(of) = words.next() {
                        taken.insert(words.next().unwrap_or(of), of);
                    }
                }
            }
        }
        for found in SETS.captures_iter(self.text) {
            if let (Some(name), Some(of)) = (found.name("name"), found.name("of")) {
                if is_code(name.start()) {
                    taken.insert(name.as_str(), of.as_str());
                }
            }
        }
        taken
    }

    fn is_taken(&self, function: &str) -> bool {
        self.taken.values().any(|of| *of == function)
    }

    /// Where the code calls a function that has the name `name` only here,
    /// and where its arguments begin.
    fn calls_of(&self, name: &'a str) -> impl Iterator<Item = (usize, usize)> + '_ {
        let is_part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
        self.text.match_indices(name).filter_map(move |(at, _)| {
            let after = self.text[at + name.len()..].trim_start_matches([' ', '\t']);
            let args = after.strip_prefix('(')?;
            let is_call = !self.text[..at].ends_with(is_part) && !self.is_quoted(at);
            is_call.then_some((at, self.text.len() - args.len()))
        })
    }

    /// The names of the functions that it defines: `def unlink(path):`,
    /// `const copy = (from, to) => …`. A call of one of these is no call of
    /// the library's, which is found in the body of the function.
    fn functions(&self) -> HashSet<&'a str> {
        static DEFINES: LazyLock<Regex> = LazyLock::new(|| {
            pattern(
                r"(?x)
                \b(?:def|function|sub|fn)\s+ (?<named>[A-Za-z_$][\w$]*)
                | \b(?<set>[A-Za-z_$][\w$]*) \s*=\s* (?:
                    lambda\b
                    | (?:async\s+)? (?: function\b | (?:\([^()]*\)|[A-Za-z_$][\w$]*) \s*=> ) )",
            )
        });
        let found = DEFINES.captures_iter(self.text);
        let found = found.filter_map(|found| found.name("named").or(found.name("set")));
        found
            .filter(|name| !self.is_quoted(name.start()))
            .map(|name| name.as_str())
            .collect()
    }

    /// Whether the code calls a function of its own by `name`: `unlink(path)`,
    /// `self.unlink(path)`.
    fn is_own(&self, name: &str, of: Option<&Range<usize>>) -> bool {
        let of = of.map(|of| self.text[of.clone()].trim());
        self.functions.contains(name) && matches!(of, None | Some("self" | "this" | "cls"))
    }

    /// Whether the code does something with what the call at `call` gives:
    /// `check = run_path('a.py')['check']`.
    fn is_used(&self, call: Range<usize>) -> bool {
        let before = &self.text[..call.start];
        let line = before.rsplit(['\n', ';']).next().unwrap_or(before);
        let of = line.trim_end_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '.'));
        let is_kept = !matches!(of.trim(), "" | "_ =") && !of.trim_end().ends_with(':');
        is_kept || self.text[call.end..].starts_with(['[', '.'])
    }

    /// The part in quotes or the comment that this place is in.
    fn quoted_at(&self, at: usize) -> Option<&Range<usize>> {
        let after = self.quoted.partition_point(|range| range.start <= at);
        let last = self.quoted[..after].last()?;
        last.contains(&at).then_some(last)
    }

    fn is_quoted(&self, at: usize) -> bool {
        self.quoted_at(at).is_some()
    }

    fn bindings(&self) -> Vec<Binding<'a>> {
        static SETS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?xm)
                (?: ^ | ; ) [\ \t]* (?:(?:export\s+)?(?:const|let|var|my)\s+)?
                    (?<set>[A-Za-z_$][\w$]*(?:\s*,\s*[A-Za-z_$][\w$]*)*) \s*
                    (?::\s*[\w.\[\]]+\s*)? (?<more>[-+*/|&?]{0,2}) =
                | \bfor\s*\(?\s*(?:(?:const|let|var)\s+)?
                    \[?\s*(?<each>[A-Za-z_$][\w$]*(?:\s*,\s*[A-Za-z_$][\w$]*)*)\s*\]?
                    \s+(?:in|of)\s+
                | \b(?:def|function|sub)\s+(?<function>[A-Za-z_$][\w$]*)\s*
                    \((?<given>[^()]*)\)",
            )
            .expect("a valid pattern")
        });
        /// `(p, old) =>` at the start of what a name is set to.
        static ARROW: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^\s*(?:async\s*)?\(([^()]*)\)\s*=>").expect("a valid pattern")
        });
        let text = self.text;
        let mut out = Vec::new();
        for found in SETS.captures_iter(text) {
            let whole = found.get(0).expect("the match").range();
            if self.is_quoted(whole.end - 1) {
                continue;
            }
            let group = |name: &str| found.name(name).map(|group| group.as_str());
            let mut set = |name: &'a str, value: Value<'a>| {
                out.push(Binding {
                    name: name.trim(),
                    range: whole.end..text.len(),
                    value,
                });
            };
            if let Some(names) = group("set") {
                let rest = &text[whole.end..];
                // `a == b`, `a => b`
                if rest.starts_with(['=', '>', '~']) {
                    continue;
                }
                let is_plain = !names.contains(',') && group("more") == Some("");
                for name in names.split(',') {
                    let value = Value::Is(whole.end);
                    set(name, if is_plain { value } else { Value::Unknown });
                }
                if let Some(taken) = ARROW.captures(rest).and_then(|arrow| arrow.get(1)) {
                    out.extend(self.given(names, taken.as_str(), whole.start));
                }
            } else if let Some(names) = group("each") {
                let is_one = !names.contains(',');
                for (index, name) in names.split(',').enumerate() {
                    set(name, Value::EachOf(whole.end, (!is_one).then_some(index)));
                }
            } else if let (Some(name), Some(given)) = (group("function"), group("given")) {
                out.extend(self.given(name, given, whole.start));
            }
        }
        out
    }

    /// The parameters `names` of the function `function`, whose definition
    /// begins at `start`.
    fn given(&self, function: &'a str, names: &'a str, start: usize) -> Vec<Binding<'a>> {
        let range = start..self.end_of_function(start);
        let names = names.split(',').enumerate();
        names
            .filter_map(|(index, name)| {
                let name = name.trim().split([':', '=', ' ']).next()?;
                (!name.is_empty()).then(|| Binding {
                    name,
                    range: range.clone(),
                    value: Value::Given(function, index),
                })
            })
            .collect()
    }

    /// Where the function whose definition begins at `start` ends: before the
    /// next line that is not indented more than its first one.
    fn end_of_function(&self, start: usize) -> usize {
        let indent = |line: &str| line.len() - line.trim_start().len();
        let line = self.text[..start].rfind('\n').map_or(0, |at| at + 1);
        // The match begins at a `;` or a line break.
        let line =
            line + self.text[line..].len() - self.text[line..].trim_start_matches('\n').len();
        let mut lines = self.text[line..].split_inclusive('\n');
        let first = lines.next().unwrap_or_default();
        let mut end = line + first.len();
        for line in lines {
            if !line.trim().is_empty() && indent(line) <= indent(first) {
                break;
            }
            end += line.len();
        }
        end
    }

    /// The calls that read, write, move or remove a file, or start a program.
    fn calls(&self) -> Vec<Call> {
        static CALLS: LazyLock<Regex> = LazyLock::new(|| {
            pattern(
                r"(?x)
                \b(?: open | openSync | write_text | write_bytes | read_text | read_bytes | touch
                | (?:write|append|read|output)File(?:Sync)? | (?:write|read)TextFile(?:Sync)?
                | createWriteStream | file_put_contents | file_get_contents | binwrite
                | to_csv | savefig | write | read | file | input
                | unlink | unlinkSync | remove | removeSync | rm | rmSync | rmtree | rm_rf | rm_r
                | rm_f | delete | truncate | truncateSync
                | rename | renames | renameSync | replace | move | moveSync | mv
                | copy | copy2 | copyfile | copytree | copyFile | copyFileSync | cp | cpSync | cp_r
                | system | popen | Popen | run | call | check_call | check_output | getoutput
                | exec | execSync | execFile | execFileSync | spawn | spawnSync | execa | execvp
                | Command
                | extractall | extractAllTo | urlretrieve | run_path
                )\s*\(",
            )
        });
        // Text that a shell runs: `` $`ls` `` of zx and Bun, `%x(ls)` of
        // Ruby; what Ruby and Perl call without brackets: `system "ls"`; and
        // a file of code that is loaded only to run it: `import './fix.mjs'`.
        static SHELL: LazyLock<Regex> = LazyLock::new(|| {
            pattern(
                r#"(?xm)
                (?: ^ | [\s(=.] ) \$` | %x[\[({]
                | (?: ^ | [;{}] ) \s* (?:
                    (?: system | exec | rename | unlink ) \s+ ["'$@]
                    | (?: (?:await\s+)? (?:import|require) \s* \( | import\s ) \s*
                      ["'] (?<file> \.{0,2}/ [^"']* ) ["'] \s* \)? \s* (?: ; | $ )
                )"#,
            )
        });
        let is_code = |found: &regex::Match| !self.is_quoted(found.start());
        let calls = CALLS.find_iter(self.text).filter(is_code);
        let calls = calls.map(|call| {
            let name = call.as_str().trim_end_matches('(').trim_end();
            (name, call.range())
        });
        let renamed = self.taken.iter().filter(|(name, of)| name != of);
        let renamed = renamed.flat_map(|(name, of)| {
            let calls = self.calls_of(name);
            calls.map(|(from, to)| (*of, from..to))
        });
        let calls = calls.chain(renamed).filter_map(|(name, call)| {
            let (args, end) = self.split(call.end).unwrap_or_default();
            let before = self.text[..call.start].trim_end().strip_suffix('.');
            let of = before.map(receiver);
            if self.is_own(name, of.as_ref()) {
                return None;
            }
            // Only what it defines is used, as after an `import` of it.
            let is_loaded = || {
                let file = args
                    .first()
                    .and_then(|arg| Literal::read(&self.text[arg.clone()]));
                let is_script = file.is_none_or(|file| changes(stem(&file.text)));
                let is_main = self.text[call.end..end].contains("run_name");
                !is_script && !is_main && self.is_used(call.start..end)
            };
            if name == "run_path" && is_loaded() {
                return None;
            }
            let mut call = self.call(name, of, &args, call.start)?;
            // `open('a.py', 'w').close()`
            if call.does == What::Write && self.text[end..].starts_with(".close()") {
                call.does = What::Empty;
            }
            Some(call)
        });
        let mut shell = SHELL.captures_iter(self.text).filter(|found| {
            let is_part = found
                .name("file")
                .is_some_and(|file| is_part_of_program(file.as_str()));
            !is_part && found.get(0).is_some_and(|found| is_code(&found))
        });
        let shell = shell.next().map(|_| Call {
            does: What::Start,
            files: None,
            to: None,
        });
        calls.chain(shell).collect()
    }

    /// The call of `name` with `args` at the place `at`. `of`: the expression
    /// before its dot.
    fn call(
        &self,
        name: &str,
        of: Option<Range<usize>>,
        args: &[Range<usize>],
        at: usize,
    ) -> Option<Call> {
        let arg = |index: usize| args.get(index).cloned();
        let text = |index: usize| args.get(index).map(|arg| self.text[arg.clone()].trim());
        // `mode='w'`, `mode: 'w'`
        let named = |key: &str| {
            args.iter().find_map(|arg| {
                let text = &self.text[arg.clone()];
                let value = text.trim_start().strip_prefix(key)?.trim_start();
                let value = value.strip_prefix(['=', ':'])?;
                Some(arg.end - value.len()..arg.end)
            })
        };
        let value = |expression: Option<Range<usize>>| self.value(expression?, at, 0);
        let make = |does: What, file: Option<Range<usize>>| {
            Some(Call {
                does,
                files: value(file),
                to: None,
            })
        };
        let put_at = |does: What, file: Option<Range<usize>>, to: Option<Range<usize>>| {
            Some(Call {
                does,
                files: value(file),
                to: value(to),
            })
        };
        let move_to = |file, to| put_at(What::Move, file, to);
        let last = of.clone().map(|of| name_of_module(&self.text[of]));
        // Of a module, which is given the file: `os.remove(p)`. Without one it
        // can be a function that the code has from it.
        let is_taken = last.is_none() && self.is_taken(name);
        let is_module = is_taken || last.is_some_and(|of| MODULES.contains(&of));
        let is_given = is_module || (last.is_none() && self.text.contains("fs"));
        let mode = |mode: Option<Range<usize>>| {
            let mode = value(mode).and_then(|mode| mode.into_iter().next())?;
            let kind = mode.split(':').next().unwrap_or_default();
            let is_mode = !kind.is_empty() && kind.chars().all(|c| "rwaxbtU+".contains(c));
            match kind.chars().next()? {
                _ if !is_mode => None,
                'w' | 'x' => Some(What::Write),
                'a' => Some(What::Edit),
                _ => kind.contains('+').then_some(What::Edit),
            }
        };
        let is_empty = |index: usize| matches!(text(index), Some("''" | "\"\"" | "``"));
        let written = |index: usize| match is_empty(index) {
            true => What::Empty,
            false => What::Write,
        };
        match name {
            // `os.open('a.py', os.O_WRONLY)`
            "open" if last == Some("os") => {
                let writes = text(1).is_some_and(|how| {
                    ["O_WRONLY", "O_RDWR", "O_CREAT"]
                        .iter()
                        .any(|flag| how.contains(flag))
                });
                make(if writes { What::Edit } else { What::Read }, arg(0))
            }
            "extractall" | "extractAllTo" => {
                let folder = named("path").or(arg(0));
                folder.map_or(make(What::Edit, None), |to| make(What::Write, Some(to)))
            }
            "urlretrieve" => make(What::Write, Some(arg(1)?)),
            "open" | "openSync" if is_module || last.is_none() => {
                // An archive in memory.
                if named("fileobj").is_some() {
                    return None;
                }
                // Perl: `open(my $file, '>', 'a.txt')`
                let does = match text(1).map(|mode| mode.trim_matches(['"', '\''])) {
                    Some(">") => return make(What::Write, arg(2)),
                    Some(">>" | "+<") => return make(What::Edit, arg(2)),
                    _ => mode(named("mode").or(arg(1))),
                };
                make(does.unwrap_or(What::Read), named("file").or(arg(0)))
            }
            "open" => {
                let does = mode(named("mode").or(arg(0)));
                make(does.unwrap_or(What::Read), of)
            }
            "touch" | "write_bytes" if !is_module && of.is_some() => make(What::Write, of),
            "write_text" if of.is_some() => make(written(0), of),
            "read_text" | "read_bytes" if of.is_some() => make(What::Read, of),
            "readFile" | "readFileSync" | "readTextFile" | "readTextFileSync"
            | "file_get_contents" => make(What::Read, arg(0)),
            "read" | "file" if is_module => make(What::Read, arg(0)),
            // `for line in fileinput.input('a.py', inplace=True)`
            "input" if named("inplace").is_some() => make(What::Edit, arg(0)),
            "appendFile" | "appendFileSync" => make(What::Edit, arg(0)),
            "writeFile" | "writeFileSync" | "outputFile" | "outputFileSync" | "writeTextFile"
            | "writeTextFileSync" | "file_put_contents" => make(written(1), arg(0)),
            "createWriteStream" | "binwrite" => make(What::Write, arg(0)),
            "write" if matches!(last, Some("Bun" | "File" | "IO")) => make(What::Write, arg(0)),
            // Without a file they give a text.
            "to_csv" | "savefig" => make(What::Write, Some(arg(0)?)),
            "truncate" | "truncateSync" if is_module => make(What::Edit, arg(0)),

            "rmtree" | "rm_rf" | "rm_r" => make(What::Remove { is_deep: true }, arg(0)),
            "unlink" | "unlinkSync" | "removeSync" | "rmSync" | "rm_f" | "remove" | "rm"
            | "delete"
                if is_given || (last.is_none() && name.starts_with("unlink")) =>
            {
                let is_deep = args
                    .iter()
                    .any(|arg| self.text[arg.clone()].contains("recursive"));
                // `remove(x)` of the code itself.
                let is_known = is_module || !matches!(name, "remove" | "delete");
                is_known.then(|| make(What::Remove { is_deep }, arg(0)))?
            }
            "unlink" => make(What::Remove { is_deep: false }, of),

            "rename" | "renames" | "renameSync" | "move" | "moveSync" | "mv" if is_given => {
                move_to(arg(0), arg(1))
            }
            "replace" if last == Some("os") || is_taken => move_to(arg(0), arg(1)),
            // `p.replace(q)` of a path. That of a text changes no file.
            "rename" | "replace" if args.len() == 1 && self.is_path(of.clone()?, at) => {
                move_to(of, arg(0))
            }
            "copy" | "copy2" | "copyfile" | "copytree" | "copyFile" | "copyFileSync" | "cp"
            | "cpSync" | "cp_r"
                if is_given && args.len() >= 2 =>
            {
                put_at(What::Copy, arg(0), arg(1))
            }

            // The code of another file.
            "run_path" => make(What::Start, None),
            "exec" if last.is_none() && text(0).is_some_and(|code| code.contains("read")) => {
                make(What::Start, None)
            }
            "system" | "popen" | "Popen" | "run" | "call" | "check_call" | "check_output"
            | "getoutput" | "exec" | "execSync" | "execFile" | "execFileSync" | "spawn"
            | "spawnSync" | "execa" | "execvp" | "Command" => self.start(name, last, args, at),
            _ => None,
        }
    }

    /// The call that starts another program: `subprocess.run(['make'])`.
    fn start(
        &self,
        name: &str,
        of: Option<&str>,
        args: &[Range<usize>],
        at: usize,
    ) -> Option<Call> {
        let is_one = match of {
            Some(of) => {
                let modules = [
                    "subprocess",
                    "child_process",
                    "cp",
                    "sp",
                    "os",
                    "asyncio",
                    "Deno",
                ];
                modules.contains(&of)
            }
            None => match name {
                "run" | "call" | "Command" => self.is_taken(name),
                // That of Python runs code.
                "exec" => self.text.contains("child_process"),
                _ => true,
            },
        };
        let first = args.first().filter(|_| is_one)?;
        let is_list = |arg: &&Range<usize>| self.text[(*arg).clone()].trim_start().starts_with('[');
        let is_option = |arg: &&Range<usize>| {
            let text = self.text[(*arg).clone()].trim_start();
            text.is_empty() || text.starts_with('{') || KEYWORD.is_match(text)
        };
        let words = |arg: &Range<usize>| {
            let (parts, _) = self.split(self.after(arg.start, '[')?)?;
            let parts = parts
                .iter()
                .filter(|part| !self.text[(*part).clone()].trim().is_empty());
            let one = |part: &Range<usize>| {
                let [word] = <[String; 1]>::try_from(self.value(part.clone(), at, 0)?).ok()?;
                Some(word)
            };
            parts.map(one).collect::<Option<Vec<_>>>()
        };
        let command = match args.get(1) {
            _ if is_list(&first) => words(first).map(|words| shell_text(&words)),
            // `spawn('git', ['status'])`
            Some(second) if is_list(&second) => {
                let program = self.value(first.clone(), at, 0);
                let program = program.and_then(|program| program.into_iter().next());
                program.zip(words(second)).map(|(program, mut words)| {
                    words.insert(0, program);
                    shell_text(&words)
                })
            }
            Some(second) if !is_option(&second) => None,
            _ if name == "Command" => None,
            _ => {
                let commands = self.value(first.clone(), at, 0);
                let one = commands.and_then(|commands| <[String; 1]>::try_from(commands).ok());
                one.map(|[command]| command)
            }
        };
        Some(Call {
            does: What::Start,
            files: command.map(|command| vec![command]),
            to: None,
        })
    }

    /// Whether the expression at `from` is a `Path`, and no text.
    fn is_path(&self, range: Range<usize>, at: usize) -> bool {
        static PATH: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^\s*(?:pathlib\.)?(?:Pure|Posix)?Path\b").expect("a valid pattern")
        });
        let text = &self.text[range];
        if PATH.is_match(text) {
            return true;
        }
        let set = self.binding(text.trim(), at).map(|set| set.value);
        matches!(set, Some(Value::Is(from)) if PATH.is_match(&self.text[from..]))
    }

    fn binding(&self, name: &str, at: usize) -> Option<&Binding<'a>> {
        let mut latest_first = self.bindings.iter().rev();
        latest_first.find(|set| set.name == name && set.range.contains(&at))
    }

    /// Where the text goes on after `open`, if that comes next.
    fn after(&self, from: usize, open: char) -> Option<usize> {
        let rest = self.text[from..].trim_start().strip_prefix(open)?;
        Some(self.text.len() - rest.len())
    }

    /// The texts that an expression can be, with the values that names have at
    /// the place `at`. `None`: not known. What `range` holds after the
    /// expression, on another line or after a comma, is left out.
    fn value(&self, range: Range<usize>, at: usize, depth: u32) -> Option<Vec<String>> {
        let (mut values, mut end) = self.term(range.clone(), at, depth)?;
        loop {
            let rest = self.text[end..range.end].trim_start_matches([' ', '\t']);
            // A path and its parts, or a text.
            let is_path = match rest.chars().next() {
                Some('/') if !rest.starts_with("//") => true,
                Some('+') => false,
                Some('\n' | '\r' | ';' | ',' | ')' | ']' | '}' | ':' | '#' | '/') | None => {
                    return Some(values);
                }
                _ => return None,
            };
            let next = range.end - rest.len() + 1;
            let (more, after) = self.term(next..range.end, at, depth)?;
            let [more] = <[String; 1]>::try_from(more).ok()?;
            for value in &mut values {
                *value = match is_path {
                    true => join(value, &more),
                    false => format!("{value}{more}"),
                };
            }
            end = after;
        }
    }

    /// The values of the first part of an expression, and where it goes on
    /// after that.
    fn term(&self, range: Range<usize>, at: usize, depth: u32) -> Option<(Vec<String>, usize)> {
        if depth > MAX_DEPTH {
            return None;
        }
        let text = self.text[range.clone()].trim_start();
        let from = range.end - text.len();
        if let Some(literal) = Literal::read(text) {
            let value = self.filled_in(&literal, at, depth)?;
            return Some((vec![value], from + literal.end));
        }
        if text.starts_with('(') {
            let (parts, end) = self.split(from + 1)?;
            let [part] = parts.as_slice() else {
                return None;
            };
            return Some((self.value(part.clone(), at, depth + 1)?, end));
        }
        let found = NAME.captures(text)?;
        let name = found.get(1)?.as_str();
        let end = from + found.get(0)?.end();
        if found.get(2).is_none() {
            let is_part = text[end - from..].starts_with('[') || name.contains('.');
            return (!is_part).then_some((self.look_up(name, at, depth)?, end));
        }
        // `Path('a', 'b')`, `os.path.join(root, 'a')`
        let is_path = match name.rsplit('.').next().unwrap_or(name) {
            "Path" | "PurePath" | "PosixPath" | "str" | "String" | "expanduser" | "abspath"
            | "realpath" | "normpath" | "resolve" => true,
            "join" => matches!(name, "join" | "path.join" | "os.path.join" | "osp.join"),
            _ => false,
        };
        let (args, mut end) = self.split(end).filter(|_| is_path)?;
        let mut args = args.into_iter();
        let mut values = self.value(args.next()?, at, depth + 1)?;
        for arg in args {
            let more = self.value(arg, at, depth + 1)?;
            let [more] = <[String; 1]>::try_from(more).ok()?;
            for value in &mut values {
                *value = join(value, &more);
            }
        }
        // `Path('a').resolve()` is the same file.
        for same in [".resolve()", ".absolute()", ".expanduser()"] {
            if self.text[end..range.end.max(end)].starts_with(same) {
                end += same.len();
            }
        }
        Some((values, end))
    }

    /// A text with the values of what it names: `f"{root}/a.py"`.
    fn filled_in(&self, literal: &Literal, at: usize, depth: u32) -> Option<String> {
        let open = match literal.names {
            Names::None => return Some(literal.text.clone()),
            Names::Braces => "{",
            Names::Dollar => "${",
        };
        let mut out = String::new();
        let mut rest = literal.text.as_str();
        while let Some((before, after)) = rest.split_once(open) {
            out.push_str(before);
            if let Some(after) = after.strip_prefix('{').filter(|_| open == "{") {
                out.push('{');
                rest = after;
                continue;
            }
            let (name, after) = after.split_once('}')?;
            let [value] = <[String; 1]>::try_from(self.look_up(name, at, depth)?).ok()?;
            out.push_str(&value);
            rest = after;
        }
        out.push_str(rest);
        Some(out)
    }

    /// The texts that the variable `name` can be at the place `at`.
    fn look_up(&self, name: &str, at: usize, depth: u32) -> Option<Vec<String>> {
        if depth > MAX_DEPTH {
            return None;
        }
        let set = self.binding(name, at)?;
        // In `p = p + '.bak'` it has the value from before.
        let before = set.range.start.saturating_sub(1);
        match set.value {
            Value::Unknown => None,
            Value::Is(from) => self.value(from..self.text.len(), before, depth + 1),
            Value::EachOf(from, index) => self.each(from, index, before, depth + 1),
            Value::Given(function, index) => {
                let mut out = Vec::new();
                for (call, _) in self.text.match_indices(function) {
                    let before = self.text[..call].trim_end();
                    let is_word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
                    let is_other = self.text[..call].ends_with(is_word)
                        || ["def", "function", "sub"]
                            .iter()
                            .any(|word| before.ends_with(word));
                    let args = self.after(call + function.len(), '(');
                    let Some(args) = args.filter(|_| !is_other && !self.is_quoted(call)) else {
                        continue;
                    };
                    let (args, _) = self.split(args)?;
                    out.extend(self.value(args.get(index)?.clone(), call, depth + 1)?);
                }
                (!out.is_empty()).then_some(out)
            }
        }
    }

    /// The parts of the list at `from`, or with `index` that one of each part.
    fn each(
        &self,
        from: usize,
        index: Option<usize>,
        at: usize,
        depth: u32,
    ) -> Option<Vec<String>> {
        /// A list that has a name: `FILES`, `files.items()`,
        /// `Object.entries(files)`.
        static LIST: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?x)^(?: (?<items>[A-Za-z_$][\w$]*)\.items\(\)
                | Object\.entries\((?<entries>[A-Za-z_$][\w$]*)\)
                | (?<name>[A-Za-z_$][\w$]*) ) \s* (?: [:){\n] | $ )",
            )
            .expect("a valid pattern")
        });
        let text = self.text[from..].trim_start();
        let from = self.text.len() - text.len();
        // `'a.py b.py'.split()`
        if let Some(literal) = Literal::read(text) {
            let is_split = text[literal.end..].starts_with(".split()") && index.is_none();
            let words = literal.text.split_whitespace().map(str::to_string);
            return is_split.then(|| words.collect());
        }
        let list = |name: &str| match self.binding(name, at)?.value {
            Value::Is(from) => Some(from),
            _ => None,
        };
        let named = LIST.captures(text);
        let named = |group: &str| named.as_ref()?.name(group).map(|name| name.as_str());
        let (from, is_map) = match named("name") {
            Some(name) => (list(name)?, false),
            None => match named("items").or(named("entries")) {
                Some(name) => (list(name).filter(|_| index == Some(0))?, true),
                None => (from, false),
            },
        };
        let open = match is_map {
            true => self.after(from, '{')?,
            false => self.after(from, '[').or_else(|| self.after(from, '('))?,
        };
        let (parts, _) = self.split(open)?;
        let mut out = Vec::new();
        for part in parts {
            if self.text[part.clone()].trim().is_empty() {
                continue;
            }
            // Of a map, what is before the colon.
            let value = match index.filter(|_| !is_map) {
                None => part,
                Some(index) => {
                    let inner = self
                        .after(part.start, '(')
                        .or_else(|| self.after(part.start, '['));
                    self.split(inner?)?.0.get(index)?.clone()
                }
            };
            out.extend(self.value(value, at, depth + 1)?);
        }
        Some(out)
    }

    /// The parts between the commas from `from` on, up to the bracket that
    /// closes them, and where the text goes on after that.
    fn split(&self, from: usize) -> Option<(Vec<Range<usize>>, usize)> {
        let (mut parts, mut depth, mut start, mut at) = (Vec::new(), 0_u32, from, from);
        while let Some(c) = self.text[at..].chars().next() {
            if let Some(quoted) = self.quoted_at(at) {
                at = quoted.end;
                continue;
            }
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth == 0 => {
                    if !(parts.is_empty() && self.text[start..at].trim().is_empty()) {
                        parts.push(start..at);
                    }
                    return Some((parts, at + 1));
                }
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(start..at);
                    start = at + 1;
                }
                _ => {}
            }
            at += c.len_utf8();
        }
        None
    }
}

/// Modules and classes whose functions are given a file.
const MODULES: &[&str] = &[
    "aiofiles",
    "Bun",
    "bz2",
    "codecs",
    "Deno",
    "File",
    "FileUtils",
    "fs",
    "fse",
    "fsp",
    "fsPromises",
    "gzip",
    "IO",
    "io",
    "lzma",
    "os",
    "promises",
    "shutil",
    "tarfile",
];

/// `gen` for `scripts/gen.mjs`.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.split('.').next().unwrap_or(name)
}

/// Whether a file that code loads is a part of what the project makes, or a
/// test, by its folder and name: `./static/page.js`, `./test/page.test.mjs`.
/// Any other is a script, which can change files: `./gen.mjs`.
fn is_part_of_program(path: &str) -> bool {
    const PARTS: &[&str] = &[
        "__mocks__",
        "__tests__",
        "app",
        "apps",
        "client",
        "components",
        "fixtures",
        "lib",
        "mocks",
        "node_modules",
        "pages",
        "public",
        "server",
        "spec",
        "src",
        "static",
        "stub",
        "stubs",
        "test",
        "tests",
        "vendor",
        "web",
    ];
    const SCRIPTS: &[&str] = &["bin", "script", "scripts", "tools"];
    let mut folders = path.split('/').rev().skip(1);
    let is_part = folders.clone().any(|folder| PARTS.contains(&folder));
    let is_script = folders.any(|folder| SCRIPTS.contains(&folder)) || changes(stem(path));
    (is_part || is_test_file(path)) && !is_script
}

/// A name with its parts at the start of an expression, and whether it is a
/// call.
static NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:await\s+)?([A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*)\s*(\()?")
        .expect("a valid pattern")
});

/// `shell=True`
static KEYWORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\w+\s*=").expect("a valid pattern"));

/// `src` and `a.py` as one path.
fn join(folder: &str, name: &str) -> String {
    match name.starts_with('/') || folder.is_empty() {
        true => name.to_string(),
        false => format!("{}/{name}", folder.trim_end_matches('/')),
    }
}

/// `words` as a person would write them for a shell.
fn shell_text(words: &[String]) -> String {
    let quoted = words.iter().map(|word| {
        let is_plain = |c: char| c.is_alphanumeric() || "-_./=:@%+,".contains(c);
        match !word.is_empty() && word.chars().all(is_plain) {
            true => word.clone(),
            false => format!("'{}'", word.replace('\'', r"'\''")),
        }
    });
    quoted.collect::<Vec<_>>().join(" ")
}

/// `fs` for `require('node:fs')`, `promises` for `fs.promises`.
fn name_of_module(expression: &str) -> &str {
    static LOADED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?:require|__import__)\(\s*['"](?:node:)?(\w+)[\w/]*['"]\s*\)$"#)
            .expect("a valid pattern")
    });
    let loaded = LOADED.captures(expression).and_then(|found| found.get(1));
    match loaded {
        Some(name) => name.as_str(),
        None => expression.rsplit('.').next().unwrap_or(expression).trim(),
    }
}

/// The expression that ends where `before` does: `Path('a')`, `fs.promises`.
fn receiver(before: &str) -> Range<usize> {
    let end = before.trim_end().len();
    let mut start = end;
    if before[..end].ends_with(')') {
        let mut depth = 0;
        for (at, c) in before[..end].char_indices().rev() {
            match c {
                ')' => depth += 1,
                '(' => depth -= 1,
                _ => {}
            }
            start = at;
            if depth == 0 {
                break;
            }
        }
    }
    let is_name = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
    before[..start].trim_end_matches(is_name).len()..end
}

/// What a text in quotes names between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Names {
    None,
    /// `f"{name}"`
    Braces,
    /// `` `${name}` ``
    Dollar,
}

/// A text in quotes.
struct Literal {
    text: String,
    names: Names,
    /// Where the code goes on after it.
    end: usize,
}

impl Literal {
    /// The one at the start of `code`.
    fn read(code: &str) -> Option<Self> {
        let is_letter = |c: &char| "rRfFbu".contains(*c);
        let letters = code.chars().take(2).take_while(is_letter).count();
        let (letters, rest) = code.split_at(letters);
        let end = end_of_quoted(rest)?;
        let (quote, width) = (&rest[..1], width_of_quote(rest));
        let is_raw = letters.contains(['r', 'R']);
        let mut text = String::new();
        let mut chars = rest[width..end - width].chars();
        while let Some(c) = chars.next() {
            if c != '\\' || is_raw {
                text.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => text.push('\n'),
                Some('t') => text.push('\t'),
                Some('\n') | None => {}
                Some(other) => text.push(other),
            }
        }
        let names = match quote {
            "`" => Names::Dollar,
            _ if letters.contains(['f', 'F']) => Names::Braces,
            _ => Names::None,
        };
        Some(Self {
            text,
            names,
            end: letters.len() + end,
        })
    }
}

/// 3 for `'''`.
fn width_of_quote(code: &str) -> usize {
    let is_long = code.starts_with("'''") || code.starts_with("\"\"\"");
    if is_long {
        3
    } else {
        1
    }
}

/// Where the text in quotes at the start of `code` ends, with its quotes.
fn end_of_quoted(code: &str) -> Option<usize> {
    let quote = code.chars().next().filter(|c| "'\"`".contains(*c))?;
    if width_of_quote(code) == 3 {
        return Some(code[3..].find(&code[..3])? + 6);
    }
    let mut is_escaped = false;
    for (at, c) in code.char_indices().skip(1) {
        match c {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            '\n' if quote != '`' => return None,
            _ if c == quote => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// The parts of `code` that are texts in quotes or comments.
fn quoted(code: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    let mut before = '\n';
    while let Some(c) = code[at..].chars().next() {
        let rest = &code[at..];
        let is_comment =
            before.is_whitespace() && (rest.starts_with("# ") || rest.starts_with("// "));
        let length = match is_comment {
            true => rest.find('\n').or(Some(rest.len())),
            false => end_of_quoted(rest),
        };
        if let Some(length) = length {
            out.push(at..at + length);
        }
        at += length.unwrap_or(c.len_utf8());
        before = c;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn done(code: &str) -> Vec<Does> {
        let cx = Context {
            folder: Some(Path::new("/work/app")),
            home: Some(Path::new("/Users/me")),
            input: None,
        };
        done_by_code(code, &cx)
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        let names = names.iter();
        names
            .map(|name| Path::new("/work/app").join(name))
            .collect()
    }

    #[test]
    fn the_files_that_code_writes() {
        use Does::*;
        for (code, expected) in [
            // Made, or written whole.
            ("open('a.py', 'w').write('x')", Write(paths(&["a.py"]))),
            ("with open('a.py', mode='w', encoding='utf-8') as f:\n  f.write(x)", Write(paths(&["a.py"]))),
            ("from pathlib import Path\nPath('src/a.py').write_text(text)", Write(paths(&["src/a.py"]))),
            ("fs.writeFileSync(`src/a.ts`, text)", Write(paths(&["src/a.ts"]))),
            ("await Bun.write('a.json', '{}')", Write(paths(&["a.json"]))),
            ("File.write('a.rb', text)", Write(paths(&["a.rb"]))),
            ("df.to_csv('out.csv', index=False)", Write(paths(&["out.csv"]))),
            ("zipfile.ZipFile('a.zip').extractall('src')", Write(paths(&["src"]))),
            ("urllib.request.urlretrieve('https://a.test/a.py', 'a.py')", Write(paths(&["a.py"]))),
            (
                "shutil.copy('a.py', 'b.py')",
                Copy { paths: paths(&["a.py"]), to: paths(&["b.py"]).remove(0) },
            ),
            ("shutil.copy(name, 'b.py')", Write(paths(&["b.py"]))),
            ("open(my $file, '>', 'a.txt');", Write(paths(&["a.txt"]))),
            // Under a name that the code gives it.
            ("import {writeFile as w} from 'fs/promises'; await w('a.ts', 'x')", Write(paths(&["a.ts"]))),
            ("const { readFileSync, writeFileSync: put } = require(\"node:fs\");\nput('a.ts', x);", Write(paths(&["a.ts"]))),
            ("const save = fs.writeFileSync;\nsave('a.ts', x);", Write(paths(&["a.ts"]))),
            (
                "from shutil import (\n    copyfile as cf,\n    rmtree,\n)\ncf('a.py', 'b.py')",
                Copy { paths: paths(&["a.py"]), to: paths(&["b.py"]).remove(0) },
            ),
            // Changed: it reads them first, or adds to them.
            ("s = open('a.py').read()\nopen('a.py', 'w').write(s.replace('a', 'b'))", Edit(paths(&["a.py"]))),
            ("p = 'a.py'\ns = open(p).read()\nopen(p, 'w').write(s + 'x')", Edit(paths(&["a.py"]))),
            ("p = Path('a.py')\np.write_text(p.read_text().replace('a', 'b'))", Edit(paths(&["a.py"]))),
            ("const f = 'src/a.ts';\nlet s = fs.readFileSync(f, 'utf8');\nfs.writeFileSync(f, s);", Edit(paths(&["src/a.ts"]))),
            ("open('log.txt', 'a').write('x')", Edit(paths(&["log.txt"]))),
            ("fd = os.open('a.py', os.O_WRONLY)", Edit(paths(&["a.py"]))),
            // The names come from somewhere else in the code.
            ("root = 'src'\nopen(f'{root}/a.py', 'w').write(x)", Write(paths(&["src/a.py"]))),
            ("const root = 'src'\nfs.writeFileSync(`${root}/a.ts`, x)", Write(paths(&["src/a.ts"]))),
            ("root = Path('src')\n(root / 'a.py').write_text(x)", Write(paths(&["src/a.py"]))),
            ("open(os.path.join('src', 'a.py'), 'w')", Write(paths(&["src/a.py"]))),
            ("name = 'src/' + 'a.py'\nopen(name, 'w')", Write(paths(&["src/a.py"]))),
            ("for p in ['a.py', 'b.py']:\n    open(p, 'w').write(x)", Write(paths(&["a.py", "b.py"]))),
            ("for p in 'a.py b.py'.split():\n    open(p, 'w').write(x)", Write(paths(&["a.py", "b.py"]))),
            ("FILES = ['a.py', 'b.py']\nfor p in FILES:\n    open(p, 'w').write(x)", Write(paths(&["a.py", "b.py"]))),
            ("for p, old, new in [('a.py', 'x, y', 'z'), ('b.py', 'x', 'y')]:\n    s = open(p).read()\n    open(p, 'w').write(s.replace(old, new))", Edit(paths(&["a.py", "b.py"]))),
            ("for (const [p, old] of [['a.ts', 'x'], ['b.ts', 'y']]) fs.writeFileSync(p, old)", Write(paths(&["a.ts", "b.ts"]))),
            ("files = {'a.py': 'x', 'b.py': 'y'}\nfor p, text in files.items():\n    open(p, 'w').write(text)", Write(paths(&["a.py", "b.py"]))),
            (
                "def edit(path, old, new):\n    s = open(path).read()\n    assert old in s\n    open(path, 'w').write(s.replace(old, new))\n\nedit('a.py', 'x', 'y')\nedit('b.py', '''x\n''', 'y')",
                Edit(paths(&["a.py", "b.py"])),
            ),
            (
                "const edit = (p, a, b) => { fs.writeFileSync(p, fs.readFileSync(p, 'utf8').replace(a, b)); };\nedit('a.ts', 'x', 'y');",
                Edit(paths(&["a.ts"])),
            ),
            // Which ones is not known.
            ("open(sys.argv[1], 'w').write(x)", Edit(Vec::new())),
            ("open(name + '.py', 'w')", Edit(Vec::new())),
            ("open('a' if x else 'b', 'w')", Edit(Vec::new())),
            ("for p in glob.glob('src/*.py'):\n    open(p, 'w').write(x)", Edit(Vec::new())),
            ("os.chdir('web')\nopen('a.py', 'w')", Edit(Vec::new())),
            ("p = 'a'\np += '.py'\nopen(p, 'w')", Edit(Vec::new())),
            ("shutil.move(sys.argv[1], sys.argv[2])", Edit(Vec::new())),
            ("tarfile.open('a.tgz').extractall()", Edit(Vec::new())),
        ] {
            assert_eq!(done(code), [expected], "{code}");
        }
        // A name has the value that it was last given.
        let code = "p = 'a.md'\ns = open(p).read()\nopen(p, 'w').write(s)\np = 'b.json'\njson.dump(d, open(p, 'w'))\nopen(p, 'a').write('\\n')";
        let expected = [
            Edit(paths(&["a.md"])),
            Write(paths(&["b.json"])),
            Edit(paths(&["b.json"])),
        ];
        assert_eq!(done(code), expected);
    }

    #[test]
    fn the_files_that_code_takes_away() {
        use Does::*;
        for (code, names, is_deep) in [
            (
                "import os; os.remove('test/a.test.ts')",
                &["test/a.test.ts"][..],
                false,
            ),
            ("os.unlink(\"a.py\")", &["a.py"], false),
            ("Path('a.py').unlink(missing_ok=True)", &["a.py"], false),
            (
                "p = Path('a.py')\nif p.exists():\n    p.unlink()",
                &["a.py"],
                false,
            ),
            ("shutil.rmtree('test')", &["test"], true),
            (
                "from shutil import rmtree as gone; gone('test')",
                &["test"],
                true,
            ),
            (
                "from os import remove, path\nremove('a.py')",
                &["a.py"],
                false,
            ),
            (
                "require('fs').rmSync('test/a.test.ts')",
                &["test/a.test.ts"],
                false,
            ),
            (
                "fs.rmSync('test', { recursive: true, force: true })",
                &["test"],
                true,
            ),
            (
                "import { rm } from 'node:fs/promises'; await rm('a.ts')",
                &["a.ts"],
                false,
            ),
            ("await fs.promises.unlink('a.ts')", &["a.ts"], false),
            ("File.delete('a.rb')", &["a.rb"], false),
            (
                "for f in ['a.py', 'b.py']:\n    os.remove(f)",
                &["a.py", "b.py"],
                false,
            ),
            // Which ones is not known.
            (
                "for f in Path('test').glob('*.ts'):\n    f.unlink()",
                &[],
                false,
            ),
            (
                "for f in os.listdir('test'):\n    os.remove(os.path.join('test', f))",
                &[],
                false,
            ),
        ] {
            let paths = paths(names);
            assert_eq!(done(code), [Remove { paths, is_deep }], "{code}");
        }
        for code in [
            "Path('a.py').write_text('')",
            "fs.writeFileSync('a.py', '')",
        ] {
            assert_eq!(done(code), [Empty(paths(&["a.py"]))], "{code}");
        }
        for (code, from, to) in [
            ("os.rename('a.py', 'b.py')", "a.py", "b.py"),
            ("os.replace('a.py', 'b.py')", "a.py", "b.py"),
            (
                "from os import replace as put; put('a.py', 'b.py')",
                "a.py",
                "b.py",
            ),
            ("Path('a.py').rename('b.py')", "a.py", "b.py"),
            ("p = Path('a.py')\np.replace(Path('b.py'))", "a.py", "b.py"),
            ("fs.renameSync('a.ts', 'b.ts')", "a.ts", "b.ts"),
        ] {
            let (paths, to) = (paths(&[from]), Path::new("/work/app").join(to));
            assert_eq!(done(code), [Move { paths, to }], "{code}");
        }
    }

    #[test]
    fn code_that_leaves_files_alone() {
        for code in [
            "",
            "print(open('a.py').read())",
            "import json\nprint(json.load(open('a.json'))['x'])",
            "from os import path, remove\nprint(path.exists('a.py'))",
            "from subprocess import run\nrun(['git', 'status'])",
            "import { writeFile as w } from 'fs'; console.log('w(1)'); a.w('b.ts'); draw('b.ts')",
            "console.log(require('./package.json').version)",
            "const { a } = require('./src/a'); import b from './b.mjs'; import 'dotenv/config';",
            "fd = os.open('a.py', os.O_RDONLY)",
            "print(Path('a.py').read_text()[:200])",
            // Not of files.
            "rows.remove(x); rows.delete(1); s = s.replace('a', 'b')",
            "match = pattern.exec(text); suite.run()",
            "exec('print(1)')",
            "import tarfile, io\ntarfile.open(fileobj=io.BytesIO(), mode='w:gz')",
            "sys.stdout.write('x')",
            "df.to_csv()",
            "Image.open('x.png').show(); webbrowser.open('https://a.test')",
            // Only in a text or a comment.
            "print(\"open('a.py', 'w')\")",
            "# open('a.py', 'w')\nprint(1)",
            "import subprocess\nprint(subprocess.run(['git', 'status', '--short'], capture_output=True))",
            "require('child_process').execSync('git log --oneline | head')",
            "os.system('ls -la')",
            // Functions of its own, with the names of those of the library.
            "def unlink(path, **kw): paths.pop(path, None)\ndef replace(src, dst):\n    paths[dst] = paths.pop(src)\nwith patch.object(Path, 'unlink', unlink), patch.object(P.os, 'replace', replace):\n    P.save(Path('/fake/a.json'))",
            "class Store:\n    def remove(self, key): self.rows.pop(key)\n    def rename(self, key): self.unlink(key)\n    def unlink(self, key): pass",
            "const rm = (key) => rows.delete(key);\nconst fs = new Map();\nrm('a')",
            "copy = lambda a, b: b\ncopy('a.py', 'b.py')",
            // The functions of another file.
            "import runpy\ncheck = runpy.run_path('gate.py')['check']\nprint(check('rm -rf /'))",
            "import runpy; print(runpy.run_path('gate.py')['LIMIT'])",
            "ns = runpy.run_path('tools/gate.py')\nprint(ns['check']('x'))",
            // Parts of the program, and tests.
            "const lib = require('./static/lib.min.js');\nrequire('./static/page.js');\nconsole.log(globalThis.page.rows(1));",
            "await import('./test/page.test.mjs');",
            "import './a.spec.ts';",
            "require('../src/polyfill')",
        ] {
            assert_eq!(done(code), [], "{code}");
        }
        // What a program does that the code starts.
        for (code, expected) in [
            (
                "subprocess.run(['rm', '-f', 'a.py'])",
                Does::Remove {
                    paths: paths(&["a.py"]),
                    is_deep: false,
                },
            ),
            ("subprocess.run(['make', 'protos'])", Does::MayEdit),
            ("subprocess.run(command, shell=True)", Does::MayEdit),
            ("system \"./gen.sh\"", Does::MayEdit),
            ("my $x = 1; unlink $file;", Does::MayEdit),
            // Another file with code.
            ("exec(open('gen.py').read())", Does::MayEdit),
            ("import runpy; runpy.run_path('gen.py')", Does::MayEdit),
            (
                "import runpy\nif True:\n    runpy.run_path('one.py')",
                Does::MayEdit,
            ),
            ("import runpy; _ = runpy.run_path('one.py')", Does::MayEdit),
            (
                "import runpy\nns = runpy.run_path('one.py', run_name='__main__')",
                Does::MayEdit,
            ),
            (
                "import runpy\nrunpy.run_path('scripts/migrate.py')['main']()",
                Does::MayEdit,
            ),
            (
                "import runpy, sys\nns = runpy.run_path(sys.argv[1])",
                Does::MayEdit,
            ),
            // The function of its own calls the library's.
            (
                "def rm(p): os.remove(p)\nrm('a.py')",
                Does::Remove {
                    paths: paths(&["a.py"]),
                    is_deep: false,
                },
            ),
            (
                "const rm = (p) => fs.rmSync(p);\nrm('a.py')",
                Does::Remove {
                    paths: paths(&["a.py"]),
                    is_deep: false,
                },
            ),
            ("require('./src/scripts/seed')", Does::MayEdit),
            ("require('./src/generate')", Does::MayEdit),
            ("require('./scripts/gen')", Does::MayEdit),
            ("await import('./gen.mjs')", Does::MayEdit),
            ("import './gen.mjs'", Does::MayEdit),
            ("spawnSync('git', args)", Does::MayEdit),
            (
                "const { execSync } = require('child_process'); execSync('./gen.sh')",
                Does::MayEdit,
            ),
        ] {
            assert_eq!(done(code), [expected], "{code}");
        }
    }

    #[test]
    fn the_texts_that_code_replaces() {
        let pair = |old: &str, new: &str| (old.to_string(), new.to_string());
        for (code, expected, is_all) in [
            (
                "s = s.replace('it(', 'it.skip(')",
                vec![pair("it(", "it.skip(")],
                true,
            ),
            (
                "old = '''a\nb'''\nnew = \"\"\"c\"\"\"\ns = s.replace(old, new, 1)",
                vec![pair("a\nb", "c")],
                true,
            ),
            (
                "s = re.sub(r'a\\(', 'b(', s)",
                vec![pair("a\\(", "b(")],
                true,
            ),
            // It is only in a text that it writes.
            (
                "s = s.replace('a', 'b[1:]')",
                vec![pair("a", "b[1:]")],
                true,
            ),
            ("s = s.replace(old, new)", vec![], false),
            (
                "s = s.replace('a', 'b').replace(old, '')",
                vec![pair("a", "b")],
                false,
            ),
            ("s = s.replace('a', 'b')[:-1]", vec![pair("a", "b")], false),
            (
                "s = '\\n'.join(l for l in lines if 'a' in l)",
                vec![],
                false,
            ),
            ("del lines[3:9]", vec![], false),
        ] {
            let Replaced {
                texts,
                is_all: is_said,
            } = replaced_by_code(code);
            assert_eq!((texts, is_said), (expected, is_all), "{code}");
        }
    }

    #[test]
    fn code_that_is_cut_or_odd_is_no_error() {
        for code in [
            "open('a.py', 'w'",
            "open(",
            "'",
            "x = 'it''s",
            "p = p\nopen(p, 'w')",
            "def f(a):\n    f(a)\n    open(a, 'w')\nf(f)",
            "日本 = '語'\nopen(日本, 'w')",
            "for in of (",
            "a=`${",
            "f\"{\"",
        ] {
            done(code);
            replaced_by_code(code);
        }
    }
}
