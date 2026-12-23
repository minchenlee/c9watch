//! The files a shell command names, for the danger rules of the review
//! card ([`super::review_danger`]).
//!
//! A word of a command is a file, a pattern (`grep event.key`), a piece of
//! code (`node -e '…'`), a message... Only a file is touched, so the
//! arguments that are something else are left out, by what the common
//! programs do with them. What a command does to a file is read off its
//! redirections (`> file`) and its name (`tee`, `sed -i`).

use super::review_danger::Access;
use super::shell::{program_name, Group, ProgramAt, RedirectKind, Segment};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The files that `segment` names, and how each is touched.
pub(crate) fn files(segment: &Segment, program: ProgramAt) -> Vec<(String, Access)> {
    let mut out = Vec::new();
    for redirect in &segment.redirects {
        let access = match redirect.kind {
            RedirectKind::Write | RedirectKind::Append => Access::CommandWrite,
            RedirectKind::Read => Access::Command,
            RedirectKind::Text | RedirectKind::Dup => continue,
        };
        out.push((redirect.target.clone(), access));
    }
    let name = program_name(&segment.words[program.at]);
    let args = &segment.words[program.at + 1..];
    if only_names(&name, args) {
        return out;
    }
    let access = if name == "tee" || edits_in_place(&name, args) {
        Access::CommandWrite
    } else {
        Access::Command
    };
    let args = file_args(&name, args);
    // `cp .env.example .env`: the copy holds what the example does.
    if matches!(name.as_str(), "cp" | "mv" | "ln" | "install")
        && args.iter().any(|arg| is_example(arg))
    {
        return out;
    }
    for arg in args {
        let path = arg
            .trim_start_matches('@')
            .trim_matches(|c| c == '"' || c == '\'');
        if path.is_empty()
            || path.chars().any(char::is_whitespace)
            || path.contains(['*', '?', '{', '`'])
            || path.contains("$(")
            || is_elsewhere(path)
        {
            continue;
        }
        out.push((path.to_string(), access));
    }
    out
}

/// `sed -i`, `sed -Ei.bak`, `perl -pi`: it changes the files it reads.
fn edits_in_place(program: &str, args: &[String]) -> bool {
    let others = match program {
        "sed" => "nErsuz",
        "perl" | "ruby" => "pnlaw0",
        _ => return false,
    };
    args.iter().any(|arg| {
        let flags = arg.strip_prefix('-').unwrap_or_default();
        let flags = flags.trim_start_matches(|flag| others.contains(flag));
        flags.starts_with('i') || flags.starts_with("-in-place")
    })
}

/// `host:path` is on another machine.
fn is_elsewhere(path: &str) -> bool {
    path.split_once(':')
        .is_some_and(|(host, _)| !host.contains('/') && !host.starts_with(['~', '.']))
}

/// `.env.example` and the like: made to be read.
pub(crate) fn is_example(path: &str) -> bool {
    [".example", ".sample", ".template", ".dist", ".defaults"]
        .iter()
        .any(|end| path.to_ascii_lowercase().ends_with(end))
}

/// Whether a program does not open the files its arguments name.
fn only_names(program: &str, args: &[String]) -> bool {
    match program {
        "echo" | "printf" | "ls" | "which" | "type" | "test" | "[" | "[[" | "mkdir" | "cd"
        | "pushd" | "stat" | "file" | "basename" | "dirname" | "realpath" | "readlink" | "exa"
        | "eza" | "tree" | "export" | "unset" | "declare" | "typeset" | "local" | "readonly"
        | "alias" => true,
        "git" => args
            .iter()
            .find(|arg| !arg.starts_with('-'))
            .is_some_and(|sub| {
                matches!(
                    sub.as_str(),
                    "check-ignore" | "ls-files" | "ls-tree" | "log" | "status" | "rm" | "grep"
                )
            }),
        _ => false,
    }
}

/// What an option of a program takes, when that is not a file it opens.
fn takes_text(program: &str, option: &str) -> bool {
    let options: &[&str] = match program {
        "grep" | "egrep" | "fgrep" | "zgrep" | "ggrep" => &[
            "-e",
            "--regexp",
            "-A",
            "-B",
            "-C",
            "-m",
            "--include",
            "--exclude",
            "--exclude-dir",
        ],
        "rg" | "ag" | "ack" => &[
            "-e",
            "--regexp",
            "-A",
            "-B",
            "-C",
            "-m",
            "-g",
            "--glob",
            "--iglob",
            "-t",
            "--type",
            "-T",
            "--type-not",
            "-r",
            "--replace",
            "-j",
        ],
        "sed" => &["-e", "--expression"],
        "awk" | "gawk" | "mawk" => &["-F", "-v"],
        "jq" | "yq" | "gojq" => &["--arg", "--argjson", "--indent"],
        "find" | "fd" => &[
            "-name",
            "-iname",
            "-path",
            "-ipath",
            "-wholename",
            "-regex",
            "-iregex",
            "-type",
            "-E",
            "-e",
            "-x",
        ],
        "git" => &["-S", "-G", "-m", "--message", "--grep", "--author", "-c"],
        "gh" => &[
            "-t", "--title", "-b", "--body", "-q", "--jq", "--json", "-f", "-F", "-H",
        ],
        // A key to log in with, not a file to send.
        "ssh" | "scp" | "sftp" | "rsync" => &["-i", "-F", "-o", "-e", "--rsh"],
        "curl" => &[
            "-H",
            "--header",
            "-A",
            "--user-agent",
            "-u",
            "--user",
            "-X",
            "--request",
            "-w",
            "--write-out",
            "--key",
            "--cert",
            "-E",
            "--cacert",
            "--capath",
            "--proxy-cacert",
            "--netrc-file",
        ],
        "wget" => &[
            "--certificate",
            "--private-key",
            "--ca-certificate",
            "--header",
        ],
        "node" | "deno" | "bun" | "ruby" | "perl" | "tsx" | "ts-node" => &[
            "-e",
            "--eval",
            "-p",
            "--print",
            "-r",
            "--require",
            "--import",
        ],
        "php" => &["-r"],
        name if name.starts_with("python") => &["-c", "-m", "-W", "-X"],
        _ => return false,
    };
    options.contains(&option)
}

/// The arguments that can be files.
fn file_args<'a>(program: &str, args: &'a [String]) -> Vec<&'a str> {
    // `grep <pattern> <files>`, `sed <script> <files>`...
    let mut text_first = matches!(
        program,
        "grep"
            | "egrep"
            | "fgrep"
            | "zgrep"
            | "ggrep"
            | "rg"
            | "ag"
            | "ack"
            | "sed"
            | "awk"
            | "gawk"
            | "mawk"
            | "jq"
            | "yq"
            | "gojq"
    );
    let is_code = matches!(program, "perl" | "ruby" | "node" | "php");
    let mut out = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if arg.is_empty() || arg == "-" {
            continue;
        }
        if !arg.starts_with('-') {
            if std::mem::take(&mut text_first) {
                continue;
            }
            // `of=/dev/disk2`, not `a=b` text.
            out.push(match arg.split_once('=') {
                Some((key, value))
                    if key.len() <= 12
                        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') =>
                {
                    value
                }
                _ => arg,
            });
            continue;
        }
        // `-pe 's/…/…/'`, `-ne`
        let is_cluster = is_code && !arg.starts_with("--") && arg.ends_with('e');
        if takes_text(program, arg) || is_cluster {
            if matches!(arg, "-e" | "--regexp" | "--expression") {
                text_first = false;
            }
            args.next();
            if matches!(arg, "--arg" | "--argjson") {
                args.next();
            }
            continue;
        }
        if matches!(arg, "-f" | "--file" | "--from-file") {
            text_first = false;
        }
        match arg.split_once('=') {
            Some((option, value)) if !takes_text(program, option) => out.push(value),
            _ => {}
        }
    }
    out
}

/// The folder each command starts in, as far as the text tells (`cd web &&
/// …`). `None`: not known (`cd "$dir"`).
pub(crate) fn folders(
    segments: &[Segment],
    start: Option<&Path>,
    home: Option<&Path>,
) -> Vec<Option<PathBuf>> {
    let start = start.map(Path::to_path_buf);
    let mut now: HashMap<usize, Option<PathBuf>> = HashMap::new();
    let mut groups = Vec::new();
    segments
        .iter()
        .map(|segment| {
            // `$( … )` starts in the folder of the command it is part of.
            let outer = now.get(&0).cloned().unwrap_or_else(|| start.clone());
            let here = now.entry(segment.list).or_insert(outer).clone();
            for kind in &segment.opens {
                groups.push((*kind, here.clone()));
            }
            // In a pipe, `cd` changes the folder of its part only.
            if segment.op != "|" {
                if let Some(to) = cd(&segment.words, here.as_deref(), home) {
                    now.insert(segment.list, to);
                }
            }
            for _ in 0..segment.closes {
                if let Some((Group::Subshell, before)) = groups.pop() {
                    now.insert(segment.list, before);
                }
            }
            here
        })
        .collect()
}

/// Where `cd <folder>` goes, for a command that is one.
fn cd(words: &[String], here: Option<&Path>, home: Option<&Path>) -> Option<Option<PathBuf>> {
    let (program, args) = words.split_first()?;
    if !matches!(program.as_str(), "cd" | "pushd") {
        return None;
    }
    let to = args.iter().find(|arg| !arg.starts_with('-') || *arg == "-");
    Some(match to.map(String::as_str) {
        None => home.map(Path::to_path_buf),
        Some(to) if to == "-" || to.contains(['$', '`']) => None,
        Some(to) => match (to.strip_prefix('~'), here) {
            (Some(rest), _) => home.map(|home| home.join(rest.trim_start_matches('/'))),
            (None, _) if to.starts_with('/') => Some(PathBuf::from(to)),
            (None, here) => here.map(|here| here.join(to)),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::shell::{program_at, segments};

    fn named(command: &str) -> Vec<String> {
        segments(command)
            .iter()
            .flat_map(|segment| files(segment, program_at(&segment.words).unwrap()))
            .map(|(path, access)| match access {
                Access::CommandWrite => format!(">{path}"),
                _ => path,
            })
            .collect()
    }

    #[test]
    fn files_are_told_from_patterns_code_and_text() {
        for (command, expected) in [
            ("cat server.key", vec!["server.key"]),
            ("grep -n KEY .env", vec![".env"]),
            ("grep -rn event.key src", vec!["src"]),
            ("grep -e event.key -e other src/a.ts", vec!["src/a.ts"]),
            ("rg -t ts event.key src", vec!["src"]),
            ("jq .data.key config.json", vec!["config.json"]),
            ("jq --arg id x.key .items config.json", vec!["config.json"]),
            ("sed -n s/a.key/b/p notes", vec!["notes"]),
            ("sed -i '' 's/A=1/A=2/' .env", vec![">.env"]),
            ("awk -F= '{print $1}' .env", vec![".env"]),
            ("node -e event.key", vec![]),
            ("perl -pi -e 's/a/b/' .env", vec![">.env"]),
            ("perl -ne 'print if /i/' .env", vec![".env"]),
            ("python3 -c event.key", vec![]),
            ("find . -name server.key", vec!["."]),
            ("git log -S event.key", vec![]),
            ("git commit -m event.key", vec!["commit"]),
            ("git add .env", vec!["add", ".env"]),
            ("ssh -i ~/.ssh/id_rsa box ls", vec!["box", "ls"]),
            ("scp -i ~/.ssh/id_rsa out.tgz box:/tmp", vec!["out.tgz"]),
            (
                "curl --cacert ca.pem -d @data.json url",
                vec!["data.json", "url"],
            ),
            ("echo x >> ~/.zshrc", vec![">~/.zshrc"]),
            ("psql < dump.sql", vec!["dump.sql"]),
            (
                "cat <<'EOF' > notes.txt\nserver.key\nEOF",
                vec![">notes.txt"],
            ),
            ("cp .env.example .env", vec![]),
            ("cp .env .env.bak", vec![".env", ".env.bak"]),
            ("export KEY=server.key", vec![]),
            ("dd if=x.img of=/dev/disk4", vec!["x.img", "/dev/disk4"]),
        ] {
            assert_eq!(named(command), expected, "{command}");
        }
    }

    #[test]
    fn a_command_runs_where_cd_went() {
        let folders_of = |command: &str| -> Vec<String> {
            let home = Path::new("/home/dev");
            folders(&segments(command), Some(Path::new("/p")), Some(home))
                .into_iter()
                .map(|folder| folder.map_or("?".to_string(), |f| f.display().to_string()))
                .collect()
        };
        assert_eq!(folders_of("ls; cd web && ls"), ["/p", "/p", "/p/web"]);
        assert_eq!(folders_of("(cd web && ls); ls"), ["/p", "/p/web", "/p"]);
        assert_eq!(folders_of("cd ~/x && ls"), ["/p", "/home/dev/x"]);
        assert_eq!(folders_of("cd && ls"), ["/p", "/home/dev"]);
        assert_eq!(folders_of("cd \"$DIR\" && ls\nls"), ["/p", "?", "?"]);
        assert_eq!(folders_of("cd /a\ncd b\nls"), ["/p", "/a", "/a/b"]);
    }
}
