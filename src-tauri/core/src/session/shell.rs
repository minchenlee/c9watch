//! Reads the text of a shell command as its simple commands, for the rules
//! of the review card ([`super::review_rules`], [`super::review_danger`]).
//!
//! It is not a shell. Nothing is run and nothing is expanded: a word is the
//! text as written, without its quotes. What it does read is where one
//! command ends and the next begins, over several lines: quotes, comments,
//! heredocs, `$( … )`, groups, `if` and loops. The rules need that to tell
//! `cargo test` from the text `"cargo test"`, and a run whose exit status
//! the record holds from one that something follows. What a function of the
//! text does is read where it is called ([`functions`]).
//!
//! Text it cannot read (an unclosed quote, say) gives the commands read so
//! far, never an error.

use std::sync::Arc;

#[path = "shell_functions.rs"]
mod functions;

/// A redirection of one command (`2>&1`, `> out.log`, `<<EOF`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Redirect {
    /// The descriptor: 0, 1, 2..., or [`BOTH`] for `&>`.
    pub fd: u8,
    pub kind: RedirectKind,
    /// The file, or for [`RedirectKind::Dup`] the other descriptor.
    pub target: String,
}

/// `&> file`: standard output and standard error.
pub(crate) const BOTH: u8 = 255;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RedirectKind {
    /// `< file`
    Read,
    /// `<<EOF` and `<<<`. The text is not a file.
    Text,
    /// `> file`, `>| file`
    Write,
    /// `>> file`
    Append,
    /// `2>&1`
    Dup,
}

/// One simple command, and the operator after it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Segment {
    /// Words without their quotes. A quoted word stays one word, so the
    /// text of `git commit -m "…"` is not read as commands. Redirections
    /// are not words.
    pub words: Vec<String>,
    /// For each word, whether any of it was in quotes.
    pub quoted: Vec<bool>,
    pub redirects: Vec<Redirect>,
    /// The text of its heredoc.
    pub input: Option<Arc<str>>,
    /// `&&`, `||`, `|`, `;`, `&` or `` (the end).
    pub op: &'static str,
    /// The list the command is in: 0 for the text itself, another number
    /// for each `$( … )`, backtick or `<( … )`. Those come before the
    /// command whose words they are part of.
    pub list: usize,
    /// The exit status 0 of the whole does not show that this command ran:
    /// it is in a branch, a loop, or the body of a function.
    pub conditional: bool,
    /// How many times it runs, when it is in loops over words that are
    /// written out (`for d in a b c`): the product. `None`: not known.
    pub times: Option<u32>,
    /// The variables of those loops, and the words that each goes through.
    pub each: Vec<(String, Vec<String>)>,
    /// `! command`: its exit status is turned around.
    pub negated: bool,
    /// Run through `sudo bash -c '…'`.
    pub elevated: bool,
    /// Run on another machine: `ssh host '…'`.
    pub remote: bool,
    /// `set -o pipefail` holds: a pipe fails when any of its commands does.
    pub pipefail: bool,
    /// `set -e` holds: the text ends at the first command that fails.
    pub errexit: bool,
    /// The groups that begin with this command, outermost first.
    pub opens: Vec<Group>,
    /// How many groups end after this command. `op` is then the operator
    /// after the outermost of them.
    pub closes: usize,
    /// `( command & )`: in the background of the group that ends here.
    pub background: bool,
    /// The words of the commands whose script it is in, outermost first:
    /// `docker exec app sh -c '…'`.
    pub within: Vec<Arc<[String]>>,
    /// The function in whose body it is, until [`functions`] has put that
    /// where it is called.
    body_of: Option<Arc<functions::Function>>,
}

/// Commands that the shell runs as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    /// `{ … }`, and the text of `eval`.
    Brace,
    /// `( … )`: `exit` ends only the group.
    Subshell,
    /// The script of `bash -c`: a shell of its own, which does not know how
    /// what was before it ended.
    Shell,
    /// What a function does, where it is called: `return` ends only the group.
    Function,
    /// `if`, `case`, a loop or the body of a function that is not called: what
    /// runs in it, and how often, is not known.
    Branch,
}

/// One command or group of a list, and the operator after it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Step {
    pub part: Part,
    pub op: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Part {
    /// Index of the command in the result of [`segments`].
    Command(usize),
    Group(Group, Vec<Step>),
}

/// The commands of one list with their groups.
pub(crate) fn steps(segments: &[Segment], list: usize) -> Vec<Step> {
    let mut open: Vec<(Group, Vec<Step>)> = Vec::new();
    let mut out: Vec<Step> = Vec::new();
    for (index, segment) in segments.iter().enumerate().filter(|(_, s)| s.list == list) {
        open.extend(segment.opens.iter().map(|kind| (*kind, Vec::new())));
        let mut step = Step {
            part: Part::Command(index),
            op: segment.op,
        };
        for _ in 0..segment.closes {
            let Some((kind, mut inner)) = open.pop() else {
                break;
            };
            // The operator is the group's.
            let is_command = matches!(step.part, Part::Command(_));
            step.op = if is_command && segment.background {
                "&"
            } else {
                ""
            };
            inner.push(step);
            step = Step {
                part: Part::Group(kind, inner),
                op: segment.op,
            };
        }
        match open.last_mut() {
            Some((_, inner)) => inner.push(step),
            None => out.push(step),
        }
    }
    // A group that never ends: its commands as they are.
    for (_, inner) in open {
        out.extend(inner);
    }
    out
}

/// The simple commands of `command`, in the order they are written. The
/// text of `bash -c '<script>'` and `eval '<script>'` is read in its place,
/// and so are a heredoc given to a shell (`bash <<'EOF'`) and the body of a
/// function. Other heredocs are left out.
pub(crate) fn segments(command: &str) -> Vec<Segment> {
    segments_of(command, &|words| {
        let text = script_of(words)?;
        Some(Script {
            text: Some(text),
            remote: false,
            once: true,
        })
    })
}

/// [`segments`], where `script_in` gives the script that the words of a
/// command run, which is read in its place.
pub(crate) fn segments_of(command: &str, script_in: &ScriptIn) -> Vec<Segment> {
    let mut reader = Reader::new(command, 0, script_in);
    reader.read_list(End::Text, 0, 0, &Context::default());
    reader.put_in_functions();
    reader.out
}

type ScriptIn = dyn Fn(&[String]) -> Option<Script>;

/// The script that a command gives to a shell.
pub(crate) struct Script {
    /// `None`: it is on the command's standard input (`<<EOF`).
    pub text: Option<String>,
    pub remote: bool,
    /// It runs once. If not, it is read as the body of a loop.
    pub once: bool,
}

/// Nesting beyond this is left as text.
const MAX_DEPTH: u32 = 12;

/// What closes the list being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Text,
    Paren,
    Backtick,
}

/// What a command inherits from the groups around it.
#[derive(Debug, Clone)]
struct Context {
    conditional: bool,
    times: Option<u32>,
    each: Vec<(String, Vec<String>)>,
    elevated: bool,
    remote: bool,
    pipefail: bool,
    errexit: bool,
}

impl Default for Context {
    fn default() -> Self {
        Self {
            conditional: false,
            times: Some(1),
            each: Vec::new(),
            elevated: false,
            remote: false,
            pipefail: false,
            errexit: false,
        }
    }
}

impl Context {
    /// `set -euo pipefail`, `set +e`, `setopt pipefail`.
    fn apply_set(&mut self, words: &[String]) {
        let mut words = words.iter().map(String::as_str);
        let first = words.next();
        if first == Some("setopt") {
            for name in words {
                match name.to_ascii_lowercase().replace('_', "").as_str() {
                    "pipefail" => self.pipefail = true,
                    "errexit" => self.errexit = true,
                    _ => {}
                }
            }
            return;
        }
        if first != Some("set") {
            return;
        }
        let words: Vec<&str> = words.collect();
        for (at, word) in words.iter().enumerate() {
            let on = word.starts_with('-');
            if word.starts_with("--") || !(on || word.starts_with('+')) {
                continue;
            }
            if word.contains('e') {
                self.errexit = on;
            }
            if word.ends_with('o') {
                match words.get(at + 1) {
                    Some(&"pipefail") => self.pipefail = on,
                    Some(&"errexit") => self.errexit = on,
                    _ => {}
                }
            }
        }
    }
}

/// A heredoc whose body starts at the next line.
struct Heredoc {
    tag: String,
    strip_tabs: bool,
    /// Which command it belongs to: see [`Reader::bodies`].
    key: usize,
}

/// One word being read.
#[derive(Default)]
struct Word {
    text: String,
    quoted: bool,
    started: bool,
}

/// The kind of an open group, by the word that opened it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupKind {
    /// `{ … }`
    Brace,
    /// `if … fi`
    If,
    /// `for … done`, `while … done`, `until … done`
    Loop,
    /// `case … esac`
    Case,
}

struct OpenGroup {
    kind: GroupKind,
    /// Index in `Reader::out` of its first command.
    start: usize,
    /// The context outside it.
    outer: Context,
    /// How often a loop's body runs.
    times: Option<u32>,
    /// Its variable, and the words that it goes through.
    each: (String, Vec<String>),
    /// The function whose body it is.
    function: Option<String>,
}

struct Reader<'a> {
    script_in: &'a ScriptIn,
    chars: Vec<char>,
    at: usize,
    out: Vec<Segment>,
    /// Lists numbered so far.
    lists: usize,
    heredocs: Vec<Heredoc>,
    /// Bodies read, by [`Heredoc::key`].
    bodies: Vec<Option<String>>,
}

impl<'a> Reader<'a> {
    fn new(text: &str, lists: usize, script_in: &'a ScriptIn) -> Self {
        Self {
            script_in,
            chars: text.chars().collect(),
            at: 0,
            out: Vec::new(),
            lists,
            heredocs: Vec::new(),
            bodies: Vec::new(),
        }
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Reads commands up to `end`. `outer` is what the commands inherit.
    fn read_list(&mut self, end: End, list: usize, depth: u32, outer: &Context) {
        let mut state = ListState {
            list,
            depth,
            context: outer.clone(),
            groups: Vec::new(),
            segment: Segment::default(),
            word: Word::default(),
            negated: false,
            closed: None,
            pattern: false,
            header: None,
            function: None,
            options_before: None,
            heredoc_keys: Vec::new(),
            scripts: Vec::new(),
        };
        while let Some(c) = self.peek(0) {
            match c {
                ')' if end == End::Paren && !state.pattern => {
                    self.at += 1;
                    break;
                }
                '`' if end == End::Backtick => {
                    self.at += 1;
                    break;
                }
                '\\' => {
                    if self.peek(1) == Some('\n') {
                        self.at += 2;
                    } else if let Some(next) = self.peek(1) {
                        state.word.push(next);
                        self.at += 2;
                    } else {
                        self.at += 1;
                    }
                }
                '\'' => self.single_quoted(&mut state.word),
                '"' => self.double_quoted(&mut state),
                '$' => self.dollar(&mut state, false),
                '`' => {
                    let start = self.at;
                    self.at += 1;
                    self.nested(End::Backtick, &state);
                    state.word.push_str(&self.text(start));
                }
                '#' if !state.word.started => self.skip_line(),
                ' ' | '\t' | '\r' => {
                    self.end_word(&mut state);
                    self.at += 1;
                }
                '\n' => {
                    self.at += 1;
                    self.end_command(&mut state, ";");
                    self.read_heredocs();
                    self.expand(&mut state);
                }
                ';' => {
                    self.at += 1;
                    if self.peek(0) == Some(';') {
                        self.at += 1;
                        if self.peek(0) == Some('&') {
                            self.at += 1;
                        }
                        self.end_command(&mut state, ";");
                        state.pattern = state.in_case();
                    } else {
                        self.end_command(&mut state, ";");
                    }
                }
                '&' if self.peek(1) == Some('>') => {
                    self.end_word(&mut state);
                    self.at += 2;
                    let append = self.peek(0) == Some('>');
                    if append {
                        self.at += 1;
                    }
                    let kind = if append {
                        RedirectKind::Append
                    } else {
                        RedirectKind::Write
                    };
                    self.redirect(&mut state, BOTH, kind);
                }
                '&' => {
                    self.at += 1;
                    if self.peek(0) == Some('&') {
                        self.at += 1;
                        self.end_command(&mut state, "&&");
                    } else {
                        self.end_command(&mut state, "&");
                    }
                }
                '|' if state.pattern => {
                    // `case x in a|b)`.
                    self.end_word(&mut state);
                    self.at += 1;
                }
                '|' => {
                    self.at += 1;
                    match self.peek(0) {
                        Some('|') => {
                            self.at += 1;
                            self.end_command(&mut state, "||");
                        }
                        Some('&') => {
                            self.at += 1;
                            state.segment.redirects.push(Redirect {
                                fd: 2,
                                kind: RedirectKind::Dup,
                                target: "1".to_string(),
                            });
                            self.end_command(&mut state, "|");
                        }
                        _ => self.end_command(&mut state, "|"),
                    }
                }
                '<' | '>' => self.angle(&mut state),
                '(' => self.open_paren(&mut state),
                ')' => {
                    // The end of a `case` pattern, or a stray one.
                    self.at += 1;
                    if state.pattern {
                        state.pattern = false;
                        state.word = Word::default();
                        state.segment = Segment::default();
                    } else {
                        self.end_word(&mut state);
                    }
                }
                _ => {
                    state.word.push(c);
                    self.at += 1;
                }
            }
        }
        self.end_command(&mut state, "");
        if end == End::Text {
            self.read_heredocs();
        }
        self.expand(&mut state);
    }

    /// The text from `start` up to here.
    fn text(&self, start: usize) -> String {
        self.chars[start.min(self.at)..self.at.min(self.chars.len())]
            .iter()
            .collect()
    }

    fn skip_line(&mut self) {
        while self.peek(0).is_some_and(|c| c != '\n') {
            self.at += 1;
        }
    }

    fn single_quoted(&mut self, word: &mut Word) {
        word.quote();
        self.at += 1;
        while let Some(c) = self.peek(0) {
            self.at += 1;
            if c == '\'' {
                break;
            }
            word.text.push(c);
        }
    }

    /// `$'…'`: C escapes. Only the ones that change where the word ends
    /// matter; the rest are kept as the character after the backslash.
    fn ansi_quoted(&mut self, word: &mut Word) {
        word.quote();
        self.at += 2;
        while let Some(c) = self.peek(0) {
            self.at += 1;
            match c {
                '\'' => break,
                '\\' => {
                    if let Some(next) = self.peek(0) {
                        self.at += 1;
                        word.text.push(match next {
                            'n' => '\n',
                            't' => '\t',
                            other => other,
                        });
                    }
                }
                _ => word.text.push(c),
            }
        }
    }

    fn double_quoted(&mut self, state: &mut ListState) {
        state.word.quote();
        self.at += 1;
        while let Some(c) = self.peek(0) {
            match c {
                '"' => {
                    self.at += 1;
                    return;
                }
                '\\' => {
                    match self.peek(1) {
                        Some('\n') => {}
                        Some(next @ ('"' | '\\' | '$' | '`')) => state.word.text.push(next),
                        Some(next) => {
                            state.word.text.push('\\');
                            state.word.text.push(next);
                        }
                        None => {}
                    }
                    self.at += 2;
                }
                '$' => self.dollar(state, true),
                '`' => {
                    let start = self.at;
                    self.at += 1;
                    self.nested(End::Backtick, state);
                    let text = self.text(start);
                    state.word.text.push_str(&text);
                }
                _ => {
                    state.word.text.push(c);
                    self.at += 1;
                }
            }
        }
    }

    /// At a `$`: a substitution's commands are read as a list of their own,
    /// and its text goes into the word.
    fn dollar(&mut self, state: &mut ListState, in_quotes: bool) {
        let start = self.at;
        match self.peek(1) {
            Some('(') if self.peek(2) == Some('(') => {
                // Arithmetic: no commands.
                self.at += 3;
                self.skip_arithmetic();
                state.word.push_str(&self.text(start));
            }
            Some('(') => {
                self.at += 2;
                self.nested(End::Paren, state);
                state.word.push_str(&self.text(start));
            }
            Some('{') => {
                self.at += 2;
                let mut open = 1;
                while let Some(c) = self.peek(0) {
                    self.at += 1;
                    match c {
                        '\\' => self.at += 1,
                        '{' => open += 1,
                        '}' => {
                            open -= 1;
                            if open == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                state.word.push_str(&self.text(start));
            }
            Some('\'') if !in_quotes => self.ansi_quoted(&mut state.word),
            _ => {
                state.word.push('$');
                self.at += 1;
            }
        }
    }

    /// Up to the `))` that closes an arithmetic expression.
    fn skip_arithmetic(&mut self) {
        let mut open = 0;
        while let Some(c) = self.peek(0) {
            self.at += 1;
            match c {
                '(' => open += 1,
                ')' if open > 0 => open -= 1,
                ')' => {
                    if self.peek(0) == Some(')') {
                        self.at += 1;
                    }
                    return;
                }
                _ => {}
            }
        }
    }

    /// The commands of a substitution, as a list of their own. The reader
    /// is past the opening; it ends past the closing.
    fn nested(&mut self, end: End, state: &ListState) {
        self.lists += 1;
        let list = self.lists;
        if state.depth >= MAX_DEPTH {
            // Left as text: skip to a closing that may be the right one.
            let close = if end == End::Backtick { '`' } else { ')' };
            while let Some(c) = self.peek(0) {
                self.at += 1;
                if c == close {
                    break;
                }
            }
            return;
        }
        let context = Context {
            conditional: false,
            times: Some(1),
            ..state.context.clone()
        };
        self.read_list(end, list, state.depth + 1, &context);
    }

    /// `<` or `>`: a redirection, a heredoc or a process substitution.
    fn angle(&mut self, state: &mut ListState) {
        let open = self.chars[self.at];
        if self.peek(1) == Some('(') && !state.word.started {
            // `<( … )`: a word.
            let start = self.at;
            self.at += 2;
            self.nested(End::Paren, state);
            state.word.push_str(&self.text(start));
            return;
        }
        // The descriptor is the word before it, when that is a number.
        let fd = if state.word.started
            && !state.word.quoted
            && state.word.text.len() <= 2
            && state.word.text.chars().all(|c| c.is_ascii_digit())
        {
            std::mem::take(&mut state.word).text.parse().ok()
        } else {
            None
        };
        self.end_word(state);
        self.at += 1;
        if open == '<' {
            let fd = fd.unwrap_or(0);
            match (self.peek(0), self.peek(1)) {
                (Some('<'), Some('<')) => {
                    self.at += 2;
                    self.redirect(state, fd, RedirectKind::Text);
                }
                (Some('<'), next) => {
                    self.at += 1;
                    let strip_tabs = next == Some('-');
                    if strip_tabs {
                        self.at += 1;
                    }
                    self.heredoc(state, strip_tabs);
                }
                (Some('&'), _) => {
                    self.at += 1;
                    self.redirect(state, fd, RedirectKind::Dup);
                }
                (Some('>'), _) => {
                    self.at += 1;
                    self.redirect(state, fd, RedirectKind::Write);
                }
                _ => self.redirect(state, fd, RedirectKind::Read),
            }
            return;
        }
        let fd = fd.unwrap_or(1);
        match self.peek(0) {
            Some('>') => {
                self.at += 1;
                self.redirect(state, fd, RedirectKind::Append);
            }
            Some('|') => {
                self.at += 1;
                self.redirect(state, fd, RedirectKind::Write);
            }
            Some('&') => {
                self.at += 1;
                self.redirect(state, fd, RedirectKind::Dup);
            }
            _ => self.redirect(state, fd, RedirectKind::Write),
        }
    }

    /// The word after a redirection operator is its target.
    fn redirect(&mut self, state: &mut ListState, fd: u8, kind: RedirectKind) {
        while matches!(self.peek(0), Some(' ' | '\t')) {
            self.at += 1;
        }
        // One word, read as any other.
        while let Some(c) = self.peek(0) {
            match c {
                '<' | '>' if self.peek(1) == Some('(') && !state.word.started => {
                    // `done < <(git ls-files)`.
                    let start = self.at;
                    self.at += 2;
                    self.nested(End::Paren, state);
                    state.word.push_str(&self.text(start));
                }
                ' ' | '\t' | '\r' | '\n' | ';' | '|' | '&' | '<' | '>' | '(' | ')' | '`' => break,
                '\\' => {
                    if let Some(next) = self.peek(1).filter(|next| *next != '\n') {
                        state.word.push(next);
                    }
                    self.at += 2;
                }
                '\'' => self.single_quoted(&mut state.word),
                '"' => self.double_quoted(state),
                '$' => self.dollar(state, false),
                _ => {
                    state.word.push(c);
                    self.at += 1;
                }
            }
        }
        let target = std::mem::take(&mut state.word).text;
        let is_fd = target == "-" || target.chars().all(|c| c.is_ascii_digit() || c == '-');
        let (fd, kind) = match kind {
            // `>& file` is `&> file`; `2>&1` names a descriptor.
            RedirectKind::Dup if !is_fd => (BOTH, RedirectKind::Write),
            kind => (fd, kind),
        };
        let redirect = Redirect { fd, kind, target };
        match &mut state.closed {
            // `{ …; } > out.log`: for every command of the group. They come
            // before the command's own, which win.
            Some(closed) if state.segment.words.is_empty() => {
                for segment in &mut self.out[closed.start..closed.end] {
                    if segment.list == state.list {
                        let at = closed.redirects.min(segment.redirects.len());
                        segment.redirects.insert(at, redirect.clone());
                    }
                }
                closed.redirects += 1;
            }
            _ => state.segment.redirects.push(redirect),
        }
    }

    /// After `<<`: the tag. The body is read at the end of the line.
    fn heredoc(&mut self, state: &mut ListState, strip_tabs: bool) {
        while matches!(self.peek(0), Some(' ' | '\t')) {
            self.at += 1;
        }
        let mut tag = String::new();
        while let Some(c) = self.peek(0) {
            match c {
                '\'' | '"' => {
                    self.at += 1;
                    while let Some(inner) = self.peek(0) {
                        self.at += 1;
                        if inner == c {
                            break;
                        }
                        tag.push(inner);
                    }
                }
                '\\' => self.at += 1,
                c if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '!' | '%') => {
                    tag.push(c);
                    self.at += 1;
                }
                _ => break,
            }
        }
        if tag.is_empty() {
            return;
        }
        let key = self.bodies.len();
        self.bodies.push(None);
        self.heredocs.push(Heredoc {
            tag,
            strip_tabs,
            key,
        });
        state.heredoc_keys.push(key);
        state.segment.redirects.push(Redirect {
            fd: 0,
            kind: RedirectKind::Text,
            target: String::new(),
        });
    }

    /// At the start of a line: the bodies of the heredocs the line before
    /// it opened.
    fn read_heredocs(&mut self) {
        for heredoc in std::mem::take(&mut self.heredocs) {
            let mut body = String::new();
            while self.at < self.chars.len() {
                let start = self.at;
                self.skip_line();
                let line = self.text(start);
                if self.peek(0) == Some('\n') {
                    self.at += 1;
                }
                let bare = line.trim_end_matches('\r');
                let bare = if heredoc.strip_tabs {
                    bare.trim_start_matches('\t')
                } else {
                    bare
                };
                // Closed with white space around the tag, too: an agent's
                // text is often indented as a whole.
                if bare.trim() == heredoc.tag {
                    // The rest of a line that also closes a `$( … )` is
                    // read as usual.
                    break;
                }
                if let Some(rest) = bare.strip_prefix(heredoc.tag.as_str()) {
                    // `EOF)"`: the tag and the end of the substitution.
                    if rest.starts_with([')', '"', '`']) {
                        self.at = start + (line.chars().count() - rest.chars().count());
                        break;
                    }
                }
                body.push_str(&line);
                body.push('\n');
            }
            self.bodies[heredoc.key] = Some(body);
        }
    }

    /// `(`: a subshell, a function definition or an array.
    fn open_paren(&mut self, state: &mut ListState) {
        if state.pattern {
            // `case x in (a) …`.
            self.at += 1;
            return;
        }
        if state.word.started {
            if self.peek(1) == Some(')') && !state.word.quoted && state.segment.words.is_empty() {
                // `name() { … }`: the body does not run here.
                self.at += 2;
                state.function = Some(std::mem::take(&mut state.word).text);
                state.header = Some(Header::Function);
                return;
            }
            // `files=(a b)`, or a glob: up to the closing one, as text.
            let start = self.at;
            self.at += 1;
            let mut open = 1;
            while let Some(c) = self.peek(0) {
                self.at += 1;
                match c {
                    '(' => open += 1,
                    ')' => {
                        open -= 1;
                        if open == 0 {
                            break;
                        }
                    }
                    '\'' | '"' => {
                        while let Some(inner) = self.peek(0) {
                            self.at += 1;
                            if inner == c {
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }
            state.word.push_str(&self.text(start));
            return;
        }
        if !state.segment.words.is_empty() {
            // `function name ()`, or text that is not shell.
            self.at += 1;
            if self.peek(0) == Some(')') {
                self.at += 1;
            }
            return;
        }
        let is_function = matches!(state.header, Some(Header::Function));
        if is_function && self.peek(1) == Some(')') {
            // `function name ()`
            self.at += 2;
            return;
        }
        if self.peek(1) == Some('(') {
            // `(( … ))`.
            self.at += 2;
            self.skip_arithmetic();
            return;
        }
        // A subshell: its commands are part of this list, for the rules
        // the same as `{ … }`.
        self.at += 1;
        let start = self.out.len();
        if state.depth >= MAX_DEPTH {
            return;
        }
        let context = state.context.clone();
        // `name() ( … )`
        let function = state.function.take().filter(|_| is_function);
        if is_function {
            state.header = None;
        }
        let negated = std::mem::take(&mut state.negated);
        self.read_list(End::Paren, state.list, state.depth + 1, &context);
        for segment in &mut self.out[start..] {
            segment.negated |= negated;
        }
        match function {
            Some(name) => self.define(name, start, state.list, true),
            None => mark_group(&mut self.out[start..], state.list, Group::Subshell),
        }
        state.closed = Some(Closed::new(start, self.out.len()));
    }

    /// Ends the word being read. At the start of a command a shell keyword
    /// is taken as such.
    fn end_word(&mut self, state: &mut ListState) {
        if !state.word.started {
            return;
        }
        let word = std::mem::take(&mut state.word);
        if state.pattern {
            if word.text == "esac" && !word.quoted {
                state.pattern = false;
                self.close_group(state, GroupKind::Case);
            }
            return;
        }
        if let Some(header) = state.header {
            if self.header_word(state, header, &word) {
                return;
            }
        }
        if state.segment.words.is_empty() && !word.quoted && self.keyword(state, &word.text) {
            return;
        }
        if state.segment.words.is_empty() && state.segment.redirects.is_empty() {
            state.closed = None;
        }
        state.segment.words.push(word.text);
        state.segment.quoted.push(word.quoted);
    }

    /// A word of `for x in …`, `case x in` or a function's header. Whether
    /// it was taken.
    fn header_word(&mut self, state: &mut ListState, header: Header, word: &Word) -> bool {
        match header {
            Header::Function => {
                // `{` opens the body.
                if word.text == "{" && !word.quoted {
                    state.header = None;
                    state.groups.push(OpenGroup {
                        kind: GroupKind::Brace,
                        start: self.out.len(),
                        outer: state.context.clone(),
                        times: Some(1),
                        each: Default::default(),
                        function: Some(state.function.take().unwrap_or_default()),
                    });
                    return true;
                }
                // `function name`.
                state.function = Some(word.text.clone());
                true
            }
            Header::For { items, listing } => {
                if let Some(OpenGroup { each, .. }) = state.groups.last_mut() {
                    match listing {
                        true => each.1.push(word.text.clone()),
                        false if word.text != "in" => each.0.clone_from(&word.text),
                        false => {}
                    }
                }
                state.header = Some(if !listing {
                    Header::For {
                        items,
                        listing: word.text == "in",
                    }
                } else {
                    let literal = word.quoted && !word.text.contains('$')
                        || !word.text.contains(['$', '*', '?', '[', '{', '`', '(', '~']);
                    Header::For {
                        items: items.filter(|_| literal).map(|n| n + 1),
                        listing,
                    }
                });
                true
            }
            Header::Case => {
                if word.text == "in" && !word.quoted {
                    state.header = None;
                    state.pattern = true;
                }
                true
            }
        }
    }

    /// Whether `word`, where a command could start, is a keyword.
    fn keyword(&mut self, state: &mut ListState, word: &str) -> bool {
        let open = |reader: &Self, state: &mut ListState, kind: GroupKind, times: Option<u32>| {
            let outer = state.context.clone();
            state.groups.push(OpenGroup {
                kind,
                start: reader.out.len(),
                outer,
                times,
                each: Default::default(),
                function: None,
            });
        };
        match word {
            "!" => state.negated = !state.negated,
            "{" => open(self, state, GroupKind::Brace, Some(1)),
            "}" => self.close_group(state, GroupKind::Brace),
            "if" => {
                open(self, state, GroupKind::If, Some(1));
                state.context.conditional = true;
            }
            "then" | "else" | "elif" if state.in_group(GroupKind::If) => {
                state.context.conditional = true;
            }
            "fi" => self.close_group(state, GroupKind::If),
            "while" | "until" => {
                open(self, state, GroupKind::Loop, None);
                state.context.conditional = true;
                state.context.times = None;
            }
            "for" | "select" => {
                open(self, state, GroupKind::Loop, None);
                state.header = Some(Header::For {
                    items: Some(0),
                    listing: false,
                });
            }
            "do" => {
                if let Some(group) = state
                    .groups
                    .last()
                    .filter(|group| group.kind == GroupKind::Loop)
                {
                    state.context.conditional = true;
                    state.context.times = match (group.outer.times, group.times) {
                        (Some(outer), Some(own)) => outer.checked_mul(own),
                        _ => None,
                    };
                    if group.times.is_some() {
                        state.context.each.push(group.each.clone());
                    }
                }
            }
            "done" => self.close_group(state, GroupKind::Loop),
            "case" => {
                open(self, state, GroupKind::Case, Some(1));
                state.context.conditional = true;
                state.header = Some(Header::Case);
            }
            "esac" => self.close_group(state, GroupKind::Case),
            "function" => state.header = Some(Header::Function),
            "[[" => {
                // A test: its `&&`, `||`, `<` and `(` are not operators.
                let start = self.at;
                while self.at < self.chars.len()
                    && !(self.peek(0) == Some(']') && self.peek(1) == Some(']'))
                {
                    self.at += 1;
                }
                self.at = (self.at + 2).min(self.chars.len());
                let text = self.text(start);
                state.segment.words.push("[[".to_string());
                state.segment.words.push(text.trim().to_string());
                state.segment.quoted.extend([false, true]);
            }
            _ => return false,
        }
        true
    }

    /// Closes the innermost open group of `kind`, and what is open in it.
    fn close_group(&mut self, state: &mut ListState, kind: GroupKind) {
        let Some(at) = state.groups.iter().rposition(|group| group.kind == kind) else {
            return;
        };
        let group = state.groups.swap_remove(at);
        state.groups.truncate(at);
        let kind = match kind {
            GroupKind::Brace => Group::Brace,
            _ => Group::Branch,
        };
        match group.function {
            Some(name) => self.define(name, group.start, state.list, false),
            None => mark_group(&mut self.out[group.start..], state.list, kind),
        }
        state.context = group.outer;
        state.header = None;
        state.closed = Some(Closed::new(group.start, self.out.len()));
    }

    /// Ends the command being read, with the operator after it.
    fn end_command(&mut self, state: &mut ListState, op: &'static str) {
        self.end_word(state);
        if let Some(Header::For { items, .. }) = state.header.take_if(|h| h.is_for()) {
            // `for x in a b c` ends here; `do` follows.
            if let Some(group) = state.groups.last_mut() {
                group.times = items.filter(|n| *n > 0);
            }
            return;
        }
        let mut segment = std::mem::take(&mut state.segment);
        let writes = |to: &Redirect| to.kind == RedirectKind::Write;
        if segment.words.is_empty() && segment.redirects.iter().any(writes) {
            // `> file` empties it, as `: > file` does.
            segment.words.push(":".to_string());
            segment.quoted.push(false);
        }
        if segment.words.is_empty() {
            match &state.closed {
                // After a group: the operator is the group's.
                Some(Closed { start, end, .. }) if *end == self.out.len() && start < end => {
                    let last = &mut self.out[*end - 1];
                    if last.list == state.list && !op.is_empty() {
                        last.op = op;
                    }
                }
                _ => {
                    // `cmd &` then a line break: the `&` stays.
                    if let Some(last) = self
                        .out
                        .last_mut()
                        .filter(|last| last.list == state.list && last.op.is_empty())
                    {
                        last.op = op;
                    }
                }
            }
            state.negated = false;
            // A group's own operator is read once.
            if !op.is_empty() {
                state.closed = None;
            }
            return;
        }
        segment.op = op;
        segment.list = state.list;
        segment.conditional = state.context.conditional;
        segment.times = state.context.times;
        segment.each.clone_from(&state.context.each);
        segment.elevated = state.context.elevated;
        segment.remote = state.context.remote;
        segment.pipefail = state.context.pipefail;
        segment.errexit = state.context.errexit;
        segment.negated = std::mem::take(&mut state.negated);
        state.closed = None;
        let before = self.out.last().filter(|last| last.list == state.list);
        let before = before.map_or("", |last| last.op);
        // In a pipe or the background it runs in a shell of its own; after
        // `||` it may not run.
        if !matches!(op, "|" | "&") && !matches!(before, "|" | "||") {
            let options = (state.context.pipefail, state.context.errexit);
            state.context.apply_set(&segment.words);
            if before == "&&" {
                state.options_before.get_or_insert(options);
            }
        }
        if !matches!(op, "&&" | "|") {
            if let Some((pipefail, errexit)) = state.options_before.take() {
                (state.context.pipefail, state.context.errexit) = (pipefail, errexit);
            }
        }
        let index = self.out.len();
        self.out.push(segment);
        if !state.heredoc_keys.is_empty() || (self.script_in)(&self.out[index].words).is_some() {
            state
                .scripts
                .push((index, std::mem::take(&mut state.heredoc_keys)));
        }
    }

    /// Puts the commands of `bash -c '…'`, `eval '…'` and `bash <<EOF` in
    /// the place of the command that runs them. Done once the line's
    /// heredocs are read.
    fn expand(&mut self, state: &mut ListState) {
        // Last first, so the indexes of the others stay right.
        for (index, keys) in std::mem::take(&mut state.scripts).into_iter().rev() {
            let body = keys
                .iter()
                .rev()
                .find_map(|key| self.bodies[*key].as_deref());
            self.out[index].input = body.map(Arc::from);
            self.expand_at(index, state.depth);
        }
    }

    /// Puts the commands of the script that the one at `index` runs, if it
    /// runs one, in its place.
    fn expand_at(&mut self, index: usize, depth: u32) {
        let segment = &self.out[index];
        let script = (self.script_in)(&segment.words).or_else(|| {
            reads_script_from_input(&segment.words).then_some(Script {
                text: None,
                remote: false,
                once: true,
            })
        });
        let Some(script) = script.filter(|_| depth < MAX_DEPTH) else {
            return;
        };
        let on_input = || segment.input.as_deref().map(str::to_string);
        let Some(text) = script.text.or_else(on_input) else {
            return;
        };
        let mut inner = Reader::new(&text, self.lists, self.script_in);
        let mut context = Context {
            conditional: segment.conditional || !script.once,
            times: segment.times.filter(|_| script.once),
            each: Vec::new(),
            elevated: segment.elevated
                || program_at(&segment.words).is_some_and(|program| program.elevated),
            remote: segment.remote || script.remote,
            pipefail: false,
            errexit: false,
        };
        shell_options(&segment.words, &mut context);
        inner.read_list(End::Text, segment.list, depth + 1, &context);
        self.lists = inner.lists;
        if !inner.out.iter().any(|s| s.list == segment.list) {
            return;
        }
        let is_eval = program_at(&segment.words)
            .is_some_and(|program| program_name(&segment.words[program.at]) == "eval");
        let kind = if !script.once {
            Group::Branch
        } else if is_eval {
            Group::Brace
        } else {
            Group::Shell
        };
        self.replace(index, kind, inner.out);
    }

    /// Replaces the command at `index` with `commands`, which take over its
    /// place: its operator, its groups and its redirections.
    fn replace(&mut self, index: usize, kind: Group, mut commands: Vec<Segment>) {
        let old = self.out[index].clone();
        // The commands' own redirections come after, and win.
        let outer = old
            .redirects
            .iter()
            .filter(|r| !matches!(r.kind, RedirectKind::Read | RedirectKind::Text));
        for segment in commands.iter_mut().filter(|s| s.list == old.list) {
            segment.negated |= old.negated;
            segment.redirects.splice(0..0, outer.clone().cloned());
        }
        let words: Arc<[String]> = old.words.into();
        for segment in &mut commands {
            segment.within.insert(0, Arc::clone(&words));
        }
        if let Some(function) = &old.body_of {
            functions::belong_to(&mut commands, function);
        }
        mark_group(&mut commands, old.list, kind);
        if let Some(first) = commands.iter_mut().find(|s| s.list == old.list) {
            first.opens.splice(0..0, old.opens);
        }
        if let Some(last) = commands.iter_mut().rfind(|s| s.list == old.list) {
            last.closes += old.closes;
            if !old.op.is_empty() {
                last.op = old.op;
            }
        }
        self.out.splice(index..=index, commands);
    }
}

/// Marks the commands of `list` among `commands` as one group.
fn mark_group(commands: &mut [Segment], list: usize, kind: Group) {
    if let Some(first) = commands.iter_mut().find(|s| s.list == list) {
        first.opens.insert(0, kind);
    }
    if let Some(last) = commands.iter_mut().rfind(|s| s.list == list) {
        // What follows the group is read after this.
        if last.closes == 0 {
            last.background = last.op == "&";
        }
        last.op = "";
        last.closes += 1;
    }
}

/// What is being read of one list.
struct ListState {
    list: usize,
    depth: u32,
    context: Context,
    groups: Vec<OpenGroup>,
    segment: Segment,
    word: Word,
    negated: bool,
    /// The group that ended right before this point.
    closed: Option<Closed>,
    /// In a `case`, before the `)` of a pattern.
    pattern: bool,
    header: Option<Header>,
    /// The name in the header of a function.
    function: Option<String>,
    /// `pipefail` and `errexit` before a `set` that comes after `&&`: when
    /// what is before it fails, the text goes on without it.
    options_before: Option<(bool, bool)>,
    /// Heredocs of the command being read.
    heredoc_keys: Vec<usize>,
    /// Commands of this line that run a script of their own, with their
    /// heredocs: read by [`Reader::expand`].
    scripts: Vec<(usize, Vec<usize>)>,
}

/// A group that has ended: `{ … }`, `( … )`, `if … fi`, a loop.
struct Closed {
    /// Its commands in [`Reader::out`]: `start..end`.
    start: usize,
    end: usize,
    /// Redirections read after it so far.
    redirects: usize,
}

impl Closed {
    fn new(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            redirects: 0,
        }
    }
}

impl ListState {
    fn in_group(&self, kind: GroupKind) -> bool {
        self.groups.last().is_some_and(|group| group.kind == kind)
    }

    fn in_case(&self) -> bool {
        self.in_group(GroupKind::Case)
    }
}

/// Words that belong to a keyword before them.
#[derive(Debug, Clone, Copy)]
enum Header {
    /// `for x in a b c`: the words counted so far, `None` when one of them
    /// stands for several.
    For { items: Option<u32>, listing: bool },
    /// `case x`, up to `in`.
    Case,
    /// `function name` or `name()`, up to `{`.
    Function,
}

impl Header {
    fn is_for(&self) -> bool {
        matches!(self, Self::For { .. })
    }
}

impl Word {
    fn push(&mut self, c: char) {
        self.started = true;
        self.text.push(c);
    }

    fn push_str(&mut self, text: &str) {
        self.started = true;
        self.text.push_str(text);
    }

    fn quote(&mut self) {
        self.started = true;
        self.quoted = true;
    }
}

// ── The program a command runs ──────────────────────────────────────

/// Where the program of a command is, after `NAME=value` words and the
/// programs that only run another one (`sudo`, `env`, `timeout 300`...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProgramAt {
    /// Index of the program word.
    pub at: usize,
    /// Run with `sudo` or `doas`.
    pub elevated: bool,
}

/// A word's program name: no folder, lowercase.
pub(crate) fn program_name(word: &str) -> String {
    word.rsplit('/').next().unwrap_or(word).to_ascii_lowercase()
}

/// Whether `word` sets a variable (`NAME=value`).
pub(crate) fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        let name = name.strip_suffix('+').unwrap_or(name);
        let name = name.split('[').next().unwrap_or(name);
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// Skips the options from `at` on; those in `with_value` take the word
/// after them.
pub(crate) fn skip_options(words: &[String], mut at: usize, with_value: &[&str]) -> usize {
    while let Some(word) = words.get(at) {
        if word == "--" {
            return at + 1;
        }
        if with_value.contains(&word.as_str()) {
            at += 2;
        } else if word.starts_with('-') && word.len() > 1 {
            at += 1;
        } else {
            break;
        }
    }
    at
}

/// The program of a simple command, or `None` when there is none (only
/// assignments).
pub(crate) fn program_at(words: &[String]) -> Option<ProgramAt> {
    let mut at = 0;
    let mut elevated = false;
    while words.get(at).is_some_and(|word| is_assignment(word)) {
        at += 1;
    }
    loop {
        let name = program_name(words.get(at)?);
        let next = match name.as_str() {
            "sudo" | "doas" => {
                elevated = true;
                skip_options(
                    words,
                    at + 1,
                    &["-u", "-g", "-C", "-h", "-p", "-U", "-D", "-R", "-T"],
                )
            }
            "env" => skip_options(words, at + 1, &["-u", "-C", "-S"]),
            "timeout" | "gtimeout" => {
                skip_options(words, at + 1, &["-s", "--signal", "-k", "--kill-after"]) + 1
            }
            "nice" => skip_options(words, at + 1, &["-n", "--adjustment"]),
            "ionice" => skip_options(words, at + 1, &["-c", "-n", "-p"]),
            "stdbuf" => skip_options(words, at + 1, &["-i", "-o", "-e"]),
            "xvfb-run" => skip_options(words, at + 1, &["-n", "-s", "-e", "-f", "-p", "-w"]),
            // `command -v x` and `exec` with nothing after are themselves.
            "command"
                if words
                    .get(at + 1)
                    .is_some_and(|w| w.starts_with("-v") || w == "-V") =>
            {
                break
            }
            "xcrun" => skip_options(
                words,
                at + 1,
                &["--sdk", "-sdk", "--toolchain", "-toolchain"],
            ),
            "time" | "nohup" | "exec" | "command" | "caffeinate" | "setsid" | "unbuffer"
            | "arch" | "builtin" => skip_options(words, at + 1, &["-t", "-w", "-a"]),
            _ => break,
        };
        // `time CI=1 npm test`
        let next = next
            + words[next.min(words.len())..]
                .iter()
                .take_while(|w| is_assignment(w))
                .count();
        if next >= words.len() {
            // Nothing is run through it (`env`, `sudo -v`): when it is
            // `sudo` the word itself is the program.
            break;
        }
        at = next;
    }
    Some(ProgramAt { at, elevated })
}

/// Programs that run a script given with `-c` or on standard input.
pub(crate) const SHELL_PROGRAMS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh"];

/// The script of `bash -c '<script>'` (also `-lc`, `-ec`...) and
/// `eval '<script>'`.
pub(crate) fn script_of(words: &[String]) -> Option<String> {
    let at = program_at(words)?.at;
    let name = program_name(&words[at]);
    let args = &words[at + 1..];
    if name == "eval" {
        return (!args.is_empty()).then(|| args.join(" "));
    }
    if !SHELL_PROGRAMS.contains(&name.as_str()) {
        return None;
    }
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        if takes_value(arg) {
            i += 2;
        } else if arg.starts_with('-') && !arg.starts_with("--") && arg.contains('c') {
            // `-c`: the next word that is not an option.
            return args[i + 1..]
                .iter()
                .find(|word| !word.starts_with('-'))
                .cloned();
        } else if arg.starts_with('-') || arg.starts_with('+') {
            i += 1;
        } else {
            return None;
        }
    }
    None
}

/// A shell option that takes the word after it (`-o pipefail`, `-eo
/// pipefail`).
fn takes_value(arg: &str) -> bool {
    matches!(arg, "--rcfile" | "--init-file")
        || (arg.starts_with(['-', '+']) && !arg.starts_with("--") && arg.ends_with(['o', 'O']))
}

/// The options `bash -eo pipefail -c '…'` sets for its script.
fn shell_options(words: &[String], context: &mut Context) {
    let Some(at) = program_at(words).map(|p| p.at) else {
        return;
    };
    let mut options = vec!["set".to_string()];
    for word in &words[at + 1..] {
        let after_o = options.last().is_some_and(|last| takes_value(last));
        if !(word.starts_with(['-', '+']) || after_o) {
            break;
        }
        options.push(word.clone());
        if word.starts_with('-') && !word.starts_with("--") && word.contains('c') {
            break;
        }
    }
    context.apply_set(&options);
}

/// Whether a command is a shell that reads its script from standard input:
/// no script file and no `-c`.
pub(crate) fn reads_script_from_input(words: &[String]) -> bool {
    let Some(at) = program_at(words).map(|p| p.at) else {
        return false;
    };
    let name = program_name(&words[at]);
    if !SHELL_PROGRAMS.contains(&name.as_str()) || script_of(words).is_some() {
        return false;
    }
    let mut args = words[at + 1..].iter();
    while let Some(arg) = args.next() {
        if arg == "-s" || arg == "-" {
            return true;
        }
        if takes_value(arg) {
            args.next();
        } else if !arg.starts_with(['-', '+']) {
            return false;
        }
    }
    true
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
