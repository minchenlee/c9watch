//! The commands that `find` starts for the files that it finds, with these
//! files in their place, for the danger rules of the review card
//! ([`super::review_danger`]): `find ~/.ssh -name id_rsa -exec cat {} +` is
//! `cat ~/.ssh/id_rsa`, and `find ~/Documents -type f -delete` takes away all
//! that is in the folder.

use super::command_files::Placed;
use super::review_deletes::deleted_by;
use super::review_launchers::launched;
use super::shell::{program_at, program_name};

/// A command of a text, or one that `find` starts.
pub(super) struct Started {
    pub command: Placed,
    /// The folders in which it deletes what `find` finds.
    pub emptied: Vec<String>,
}

/// `commands`, each with those after it that it starts for the files that
/// `find` finds.
pub(super) fn with_started(commands: Vec<Placed>) -> Vec<Started> {
    let mut out = Vec::with_capacity(commands.len());
    // What the command before finds, when that goes to this one, and its list.
    let mut piped: Option<(usize, Found)> = None;
    for command in commands {
        let segment = &command.segment;
        let words = program_at(&segment.words).map(|program| &segment.words[program.at..]);
        let words = words.unwrap_or_default();
        let before = piped.take().filter(|(list, _)| *list == segment.list);
        let (mut started, mut emptied) = (Vec::new(), Vec::new());
        match words.first().map(|word| program_name(word)).as_deref() {
            Some("find") => {
                let find = Find::with(&words[1..]);
                let found = find.found();
                started.extend(find.starts.iter().map(|inner| found.given_to(inner)));
                if find.deletes && found.is_all {
                    emptied.clone_from(&found.folders);
                }
                piped = (segment.op == "|").then_some((segment.list, found));
            }
            Some("xargs") => {
                let inner = launched(words).filter(|inner| inner.len() < words.len());
                if let (Some((_, found)), Some(inner)) = (before, inner) {
                    let mut inner = inner.to_vec();
                    if !inner.iter().any(|word| word == FILE) {
                        inner.push(FILE.to_string());
                    }
                    started.push(found.given_to(&inner));
                }
            }
            _ => {}
        }
        let started = started.into_iter().map(|(words, emptied)| {
            let mut segment = command.segment.clone();
            segment.quoted = vec![false; words.len()];
            segment.words = words;
            segment.redirects.clear();
            segment.input = None;
            let command = Placed {
                segment,
                folder: command.folder.clone(),
                set: Vec::new(),
            };
            Started { command, emptied }
        });
        let started: Vec<_> = started.collect();
        out.push(Started { command, emptied });
        out.extend(started);
    }
    out
}

/// What stands for a file in the command that `find` or `xargs` starts.
const FILE: &str = "{}";

/// The arguments of `find`.
#[derive(Default)]
struct Find<'a> {
    folders: Vec<&'a str>,
    /// `-name id_rsa`
    names: Vec<&'a str>,
    /// It does not take all that is in the folders: `-name '*.log'`, `-mtime
    /// +30`.
    is_narrowed: bool,
    /// The commands after `-exec`.
    starts: Vec<&'a [String]>,
    deletes: bool,
}

impl<'a> Find<'a> {
    fn with(args: &'a [String]) -> Self {
        let mut find = Self::default();
        let is_option = |arg: &&String| matches!(arg.as_str(), "-H" | "-L" | "-P" | "-E" | "-X");
        let mut at = args.iter().take_while(is_option).count();
        let folders = args[at..].iter();
        let folders = folders.take_while(|arg| !arg.starts_with(['-', '(', '!']));
        find.folders = folders.map(String::as_str).collect();
        at += find.folders.len();
        // After `!`, and after `-prune`.
        let (mut is_not, mut is_left_out) = (false, false);
        while let Some(arg) = args.get(at) {
            at += 1;
            let mut narrows = true;
            match arg.as_str() {
                "-name" | "-iname" => {
                    let name = args.get(at).filter(|_| !is_not);
                    find.names.extend(name.map(String::as_str));
                    at += 1;
                }
                "-exec" | "-execdir" | "-ok" | "-okdir" => {
                    let rest = &args[at..];
                    let end = rest.iter().position(|arg| arg == ";" || arg == "+");
                    let end = end.unwrap_or(rest.len());
                    find.starts.push(&rest[..end]);
                    at += end + 1;
                    narrows = false;
                }
                "-type" | "-mindepth" | "-maxdepth" => {
                    at += 1;
                    narrows = false;
                }
                "-delete" => (find.deletes, narrows) = (true, false),
                "-print" | "-print0" | "-depth" | "-d" | "-xdev" | "-mount" | "-x" => {
                    narrows = false;
                }
                // `-name node_modules -prune -o …`: all but these.
                "-prune" => is_left_out = true,
                "-o" | "-or" if std::mem::take(&mut is_left_out) => find.names.clear(),
                _ => {}
            }
            is_not = matches!(arg.as_str(), "!" | "-not");
            find.is_narrowed |= narrows;
        }
        find
    }

    fn found(&self) -> Found {
        /// More of them say nothing new.
        const MAX: usize = 50;
        let names: &[&str] = match self.is_narrowed {
            true => &self.names,
            false => &["*"],
        };
        let files = self.folders.iter().flat_map(|folder| {
            let folder = folder.trim_end_matches('/');
            names.iter().map(move |name| format!("{folder}/{name}"))
        });
        let folders = self.folders.iter().take(MAX);
        Found {
            files: files.take(MAX).collect(),
            is_all: !self.is_narrowed,
            folders: folders.map(|folder| folder.to_string()).collect(),
        }
    }
}

/// What `find` finds, as far as its arguments say.
struct Found {
    /// `~/.ssh/id_rsa`, or `~/.ssh/*`.
    files: Vec<String>,
    /// All that is in the folders.
    is_all: bool,
    folders: Vec<String>,
}

impl Found {
    /// The command `words` with these files, and the folders in which it
    /// deletes them.
    fn given_to(&self, words: &[String]) -> (Vec<String>, Vec<String>) {
        let words_from = program_at(words).map_or(&[][..], |program| &words[program.at..]);
        let is_emptied = words_from.split_first().is_some_and(|(program, args)| {
            // `-mtime +30 -exec rm -rf {} +`: it is not known which folders.
            let is_deep = deleted_by(args).is_some() && self.files.is_empty();
            program_name(program) == "rm" && (self.is_all || is_deep)
        });
        let (files, emptied) = match is_emptied {
            true => (&[][..], self.folders.clone()),
            false => (self.files.as_slice(), Vec::new()),
        };
        let words = words.iter().flat_map(|word| match word.as_str() {
            FILE => files,
            _ => std::slice::from_ref(word),
        });
        (words.cloned().collect(), emptied)
    }
}
