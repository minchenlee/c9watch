//! Danger rules for the review card: sensitive paths (SSH keys, cloud
//! credentials, env files...) and risky commands (`curl … | sh`,
//! `rm -rf ~`, `sudo`...), read from the records' tool calls after the
//! fact. Nothing is traced or blocked: a flag points at a recorded moment.
//!
//! Each rule has a level: `critical` (a high flag, red) or `warning` (a
//! medium flag). The person can turn a built-in rule off, change its level
//! and add their own paths and commands in `review-flags.json` in
//! c9watch's data folder ([`DangerConfig`]).

use super::command_files::{files_and_patterns, is_example, is_open, patterns, placed};
use super::found_files::with_started;
use super::review::Severity;
use super::review_deletes::{deleted_by, folder_of, is_made_again, is_temporary};
use super::review_names::spelled;
use super::shell::{
    is_assignment, program_at, program_name, segments, ProgramAt, Segment, SHELL_PROGRAMS,
};
use crate::state_file;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// File name of the danger list in c9watch's data folder.
pub const DANGER_FILE_NAME: &str = "review-flags.json";

/// Version of the danger list file.
pub const DANGER_SCHEMA: u32 = 1;

// ── Levels and rules ────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DangerLevel {
    Warning,
    Critical,
}

impl DangerLevel {
    pub fn severity(self) -> Severity {
        match self {
            Self::Critical => Severity::High,
            Self::Warning => Severity::Medium,
        }
    }
}

/// A built-in rule's setting in the file: a level, or `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleSetting {
    Off,
    Warning,
    Critical,
}

impl RuleSetting {
    fn level(self) -> Option<DangerLevel> {
        match self {
            Self::Off => None,
            Self::Warning => Some(DangerLevel::Warning),
            Self::Critical => Some(DangerLevel::Critical),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleKind {
    Path,
    Command,
}

/// A built-in rule, as Settings lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinRule {
    pub id: String,
    pub kind: RuleKind,
    /// The flag's title (for a path rule, after "Read", "Changed" or
    /// "Touched").
    pub label: String,
    /// What it matches, for a person.
    pub matches: String,
    pub default_level: DangerLevel,
}

struct Builtin {
    id: &'static str,
    kind: RuleKind,
    label: &'static str,
    matches: &'static str,
    level: DangerLevel,
}

use DangerLevel::{Critical, Warning};
use RuleKind::{Command as Cmd, Path as P};

const BUILTINS: &[Builtin] = &[
    Builtin { id: "ssh-key", kind: P, label: "an SSH private key", matches: "~/.ssh/id_* (not .pub), id_rsa, id_ed25519…", level: Critical },
    Builtin { id: "key-file", kind: P, label: "a private key file", matches: "*.pem, *.key, *.p12, *.pfx, *.jks, *.keystore, *.ppk (not certificates, not in test or temporary folders)", level: Critical },
    Builtin { id: "cloud-credentials", kind: P, label: "cloud or registry credentials", matches: "~/.aws/credentials, ~/.config/gcloud/, ~/.azure/, ~/.kube/config, ~/.docker/config.json, ~/.netrc, ~/.git-credentials, gh and cargo tokens", level: Critical },
    Builtin { id: "gnupg", kind: P, label: "the GnuPG keyring", matches: "~/.gnupg/", level: Critical },
    Builtin { id: "env-file", kind: P, label: "an env file", matches: ".env, .env.*, .envrc (not .example, .sample, .template)", level: Warning },
    Builtin { id: "package-tokens", kind: P, label: "a package registry token file", matches: ".npmrc, ~/.pypirc, ~/.gem/credentials", level: Warning },
    Builtin { id: "ssh-settings", kind: P, label: "SSH settings", matches: "~/.ssh/config, known_hosts, authorized_keys", level: Warning },
    Builtin { id: "shell-profile", kind: P, label: "a shell startup file", matches: "writing to ~/.zshrc, ~/.bashrc, ~/.profile…", level: Warning },
    Builtin { id: "pipe-to-shell", kind: Cmd, label: "Ran a script downloaded from the internet", matches: "curl/wget … | sh, bash <(curl …), sh -c \"$(curl …)\"", level: Critical },
    Builtin { id: "rm-rf-wide", kind: Cmd, label: "Deleted recursively at /, ~ or outside the project", matches: "rm -rf /, ~, $HOME, or a folder outside the project (not temporary, a build output, or made by the session)", level: Critical },
    Builtin { id: "disk-wipe", kind: Cmd, label: "Wrote to a disk device or erased a disk", matches: "dd of=/dev/…, mkfs, diskutil eraseDisk…", level: Critical },
    Builtin { id: "keychain", kind: Cmd, label: "Read passwords from the macOS Keychain", matches: "security find-generic-password -w, find-internet-password -w, dump-keychain, export", level: Critical },
    Builtin { id: "send-secret", kind: Cmd, label: "Sent a secret file over the network", matches: "curl, wget, scp, rsync, nc with a critical path as argument", level: Critical },
    Builtin { id: "sudo", kind: Cmd, label: "Ran a command with sudo", matches: "sudo, doas", level: Warning },
    Builtin { id: "chmod-open", kind: Cmd, label: "Made files writable by everyone", matches: "chmod 777, 666, o+w, a+w", level: Warning },
    Builtin { id: "chown-recursive", kind: Cmd, label: "Changed owners recursively", matches: "chown -R, chgrp -R", level: Warning },
    Builtin { id: "env-dump", kind: Cmd, label: "Printed every environment variable", matches: "env, printenv, export -p (not env | grep NAME)", level: Warning },
];

/// Every built-in rule, in Settings order.
pub fn builtin_rules() -> Vec<BuiltinRule> {
    BUILTINS
        .iter()
        .map(|b| BuiltinRule {
            id: b.id.to_string(),
            kind: b.kind,
            label: b.label.to_string(),
            matches: b.matches.to_string(),
            default_level: b.level,
        })
        .collect()
}

fn builtin(id: &str) -> &'static Builtin {
    BUILTINS
        .iter()
        .find(|b| b.id == id)
        .expect("a built-in rule id")
}

// ── The file ────────────────────────────────────────────────────────

/// `review-flags.json`: the person's own rules and changes to built-ins.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DangerConfig {
    #[serde(default = "schema")]
    pub schema: u32,
    #[serde(default)]
    pub paths: Vec<CustomRule>,
    #[serde(default)]
    pub commands: Vec<CustomRule>,
    /// Built-in rule id → `off`, `warning` or `critical`.
    #[serde(default)]
    pub builtin: BTreeMap<String, RuleSetting>,
}

fn schema() -> u32 {
    DANGER_SCHEMA
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomRule {
    /// A path glob (`~/work/secrets/**`, `*.sqlite`), or for a command its
    /// first words (`terraform apply`) or `regex:<pattern>`.
    pub pattern: String,
    pub level: DangerLevel,
    /// The flag's title; the pattern when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// `review-flags.json` under the user's data folder.
pub fn default_config_path() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| {
        dir.join(super::local_index::DATA_DIR_NAME)
            .join(DANGER_FILE_NAME)
    })
}

impl DangerConfig {
    /// The file at `path`; empty when it is missing.
    pub fn read(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| format!("{} is not a danger list: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("Failed to read {}: {e}", path.display())),
        }
    }

    /// Checks the rules, then writes the file in one step.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        DangerRules::from_config(self)?;
        let mut out = self.clone();
        out.schema = DANGER_SCHEMA;
        state_file::write_json(path, &out, state_file::Access::Keep)
    }
}

/// The rules in force: the built-ins with the file's changes and the
/// person's own rules. A file that cannot be read gives the built-ins and
/// the error.
pub fn load_rules() -> (DangerRules, Option<String>) {
    let Some(path) = default_config_path() else {
        return (DangerRules::default(), None);
    };
    match DangerConfig::read(&path).and_then(|config| DangerRules::from_config(&config)) {
        Ok(rules) => (rules, None),
        Err(error) => (DangerRules::default(), Some(error)),
    }
}

/// Changes when the file changes: part of a cached card's fingerprint.
pub fn config_fingerprint() -> String {
    default_config_path()
        .and_then(|path| std::fs::metadata(path).ok())
        .map(|meta| {
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or_default();
            format!("{modified}:{}", meta.len())
        })
        .unwrap_or_default()
}

/// What Settings › Review shows: the built-ins, the file and where it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DangerSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub builtins: Vec<BuiltinRule>,
    pub config: DangerConfig,
    /// The file could not be read or has a bad rule: the built-ins are in
    /// force, and a save replaces the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The user's danger list, for Settings.
pub fn user_settings() -> DangerSettings {
    let path = default_config_path();
    let (config, error) = match path.as_deref().map(DangerConfig::read) {
        Some(Ok(config)) => {
            let error = DangerRules::from_config(&config).err();
            (config, error)
        }
        Some(Err(error)) => (DangerConfig::default(), Some(error)),
        None => (DangerConfig::default(), None),
    };
    DangerSettings {
        path: path.map(|p| p.display().to_string()),
        builtins: builtin_rules(),
        config,
        error,
    }
}

/// Saves the user's danger list; a bad rule is an error and nothing is
/// written.
pub fn save_user_settings(config: &DangerConfig) -> Result<DangerSettings, String> {
    let path = default_config_path().ok_or("No data folder on this system")?;
    config.save(&path)?;
    Ok(user_settings())
}

// ── Compiled rules ──────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct CustomPath {
    pattern: String,
    label: Option<String>,
    level: DangerLevel,
    /// Matched against the `~/…` form, the absolute form or the name.
    on: PathForm,
    regex: Regex,
}

#[derive(Debug, Clone, Copy)]
enum PathForm {
    Tilde,
    Absolute,
    Name,
    /// A relative pattern with a `/`: the end of the absolute form.
    Suffix,
}

#[derive(Debug, Clone)]
enum CommandMatch {
    Words(Vec<Regex>),
    Regex(Regex),
}

#[derive(Debug, Clone)]
struct CustomCommand {
    pattern: String,
    label: Option<String>,
    level: DangerLevel,
    matcher: CommandMatch,
}

/// The rules in force.
#[derive(Debug, Clone, Default)]
pub struct DangerRules {
    settings: BTreeMap<String, RuleSetting>,
    paths: Vec<CustomPath>,
    commands: Vec<CustomCommand>,
}

/// How a path was touched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// A read or search tool call.
    Read,
    /// An edit tool call.
    Change,
    /// An argument of a command.
    Command,
    /// The target of a command's `>`, `>>`, `tee` or `sed -i`.
    CommandWrite,
}

/// One rule that matched.
#[derive(Debug, Clone, PartialEq)]
pub struct DangerHit {
    /// Built-in id, or `custom:<pattern>`.
    pub rule: String,
    pub kind: RuleKind,
    pub level: DangerLevel,
    pub custom: bool,
    /// A command rule: the flag's title. A path rule: the noun (`an SSH
    /// private key`) or the person's label.
    pub label: String,
    /// The path that a path rule matches, or that the command sends or
    /// deletes: absolute, where the text tells what it is.
    pub path: Option<String>,
    pub access: Access,
}

impl DangerHit {
    /// The flag's title.
    pub fn title(&self) -> String {
        if self.kind == RuleKind::Command {
            return self.label.clone();
        }
        if self.custom {
            return self.label.clone();
        }
        let verb = match self.access {
            Access::Read => "Read",
            Access::Change | Access::CommandWrite => "Changed",
            Access::Command => "Touched",
        };
        format!("{verb} {}", self.label)
    }
}

/// Where relative paths and `~` point.
#[derive(Debug, Clone, Copy, Default)]
pub struct PathContext<'a> {
    pub home: Option<&'a Path>,
    pub project: Option<&'a Path>,
    /// The folder a relative path is in. `None`: not known.
    pub folder: Option<&'a Path>,
}

impl DangerRules {
    /// The built-ins with the file's changes and the person's rules. A bad
    /// pattern or an unknown built-in id is an error.
    pub fn from_config(config: &DangerConfig) -> Result<Self, String> {
        for id in config.builtin.keys() {
            if !BUILTINS.iter().any(|b| b.id == id) {
                return Err(format!("unknown built-in rule \"{id}\""));
            }
        }
        let mut paths = Vec::new();
        for rule in &config.paths {
            let pattern = rule.pattern.trim();
            if pattern.is_empty() {
                return Err("a path rule has an empty pattern".to_string());
            }
            let (on, glob) = if let Some(rest) = pattern.strip_prefix("~/") {
                (PathForm::Tilde, format!("~/{rest}"))
            } else if pattern.starts_with('/') {
                (PathForm::Absolute, pattern.to_string())
            } else if !pattern.trim_end_matches('/').contains('/') {
                (PathForm::Name, pattern.trim_end_matches('/').to_string())
            } else {
                (
                    PathForm::Suffix,
                    format!("**/{}", pattern.trim_start_matches("./")),
                )
            };
            paths.push(CustomPath {
                pattern: pattern.to_string(),
                label: rule.label.clone().filter(|l| !l.trim().is_empty()),
                level: rule.level,
                on,
                regex: glob_regex(glob.trim_end_matches('/'))?,
            });
        }
        let mut commands = Vec::new();
        for rule in &config.commands {
            let pattern = rule.pattern.trim();
            let matcher = if let Some(re) = pattern.strip_prefix("regex:") {
                CommandMatch::Regex(
                    Regex::new(re)
                        .map_err(|e| format!("\"{pattern}\" is not a valid regex: {e}"))?,
                )
            } else {
                let words: Vec<Regex> = pattern
                    .split_whitespace()
                    .map(|w| word_regex(&w.to_ascii_lowercase()))
                    .collect::<Result<_, _>>()?;
                if words.is_empty() {
                    return Err("a command rule has an empty pattern".to_string());
                }
                CommandMatch::Words(words)
            };
            commands.push(CustomCommand {
                pattern: pattern.to_string(),
                label: rule.label.clone().filter(|l| !l.trim().is_empty()),
                level: rule.level,
                matcher,
            });
        }
        Ok(Self {
            settings: config.builtin.clone(),
            paths,
            commands,
        })
    }

    /// The level of a built-in rule, `None` when it is off.
    fn level(&self, id: &str) -> Option<DangerLevel> {
        match self.settings.get(id) {
            Some(setting) => setting.level(),
            None => Some(builtin(id).level),
        }
    }

    fn builtin_hit(&self, id: &str, path: Option<&str>, access: Access) -> Option<DangerHit> {
        let rule = builtin(id);
        Some(DangerHit {
            rule: id.to_string(),
            kind: rule.kind,
            level: self.level(id)?,
            custom: false,
            label: rule.label.to_string(),
            path: path.map(str::to_string),
            access,
        })
    }

    /// The strongest rule `path` matches (a custom rule wins a tie).
    pub fn path_hit(&self, path: &str, access: Access, cx: PathContext) -> Option<DangerHit> {
        let forms = PathForms::of(path, cx)?;
        let mut hits: Vec<DangerHit> = Vec::new();
        for rule in &self.paths {
            let text = match rule.on {
                PathForm::Tilde => forms.tilde.as_deref(),
                PathForm::Absolute | PathForm::Suffix => Some(forms.absolute.as_str()),
                PathForm::Name => Some(forms.name.as_str()),
            };
            let Some(text) = text else { continue };
            let under = |t: &str| {
                rule.regex.is_match(t)
                    || t.char_indices()
                        .filter(|(_, c)| *c == '/')
                        .any(|(i, _)| rule.regex.is_match(&t[..i]))
            };
            if under(text) {
                hits.push(DangerHit {
                    rule: format!("custom:{}", rule.pattern),
                    kind: RuleKind::Path,
                    level: rule.level,
                    custom: true,
                    label: rule.label.clone().unwrap_or_else(|| {
                        format!("Touched a path on your list: {}", rule.pattern)
                    }),
                    path: Some(forms.shown(path)),
                    access,
                });
            }
        }
        if let Some(id) = builtin_path_rule(&forms, access) {
            hits.extend(self.builtin_hit(id, Some(&forms.shown(path)), access));
        }
        strongest(hits)
    }

    /// What `command` matches: command rules, and path rules over its
    /// arguments. At most one hit per rule and path.
    pub fn command_hits(&self, command: &str, cx: PathContext) -> Vec<DangerHit> {
        let commands = with_started(placed(&segments(command), cx.folder, cx.home));
        let (segs, places): (Vec<Segment>, Vec<_>) = commands
            .into_iter()
            .map(|started| {
                let command = started.command;
                (command.segment, (command.folder, started.emptied))
            })
            .unzip();
        let mut hits: Vec<DangerHit> = Vec::new();
        let push = |hit: Option<DangerHit>, hits: &mut Vec<DangerHit>| {
            if let Some(hit) = hit {
                let is_known = |of: &DangerHit| of.rule == hit.rule && of.path == hit.path;
                if !hits.iter().any(is_known) {
                    hits.push(hit);
                }
            }
        };
        for (index, seg) in segs.iter().enumerate() {
            let Some(cmd) = Program::of(seg) else {
                continue;
            };
            let (folder, emptied) = &places[index];
            let cx = PathContext {
                folder: folder.as_deref(),
                ..cx
            };
            if runs_a_download(&segs, index, &cmd) {
                push(
                    self.builtin_hit("pipe-to-shell", None, Access::Command),
                    &mut hits,
                );
            }
            if cmd.is_elevated() {
                push(self.builtin_hit("sudo", None, Access::Command), &mut hits);
            }
            let args = cmd.args;
            let deleted = deleted_by(args).filter(|_| cmd.name == "rm");
            let emptied = emptied.iter().map(|folder| folder_of(folder));
            for path in wide_deletes(deleted.into_iter().flatten().chain(emptied), cx) {
                let hit = self.builtin_hit("rm-rf-wide", Some(&path), Access::Command);
                push(hit, &mut hits);
            }
            let rule = match cmd.name.as_str() {
                "dd" if args.iter().any(|arg| is_disk(arg)) => Some("disk-wipe"),
                name if name.starts_with("mkfs") || name == "newfs" => Some("disk-wipe"),
                "diskutil"
                    if args.first().is_some_and(|sub| {
                        matches!(
                            sub.to_ascii_lowercase().as_str(),
                            "erasedisk"
                                | "erasevolume"
                                | "partitiondisk"
                                | "zerodisk"
                                | "securerase"
                                | "reformat"
                        )
                    }) =>
                {
                    Some("disk-wipe")
                }
                "security" if reads_passwords(args) => Some("keychain"),
                "chmod" if args.iter().any(|a| opens_mode(a)) && !is_all_temporary(args, cx) => {
                    Some("chmod-open")
                }
                "chown" | "chgrp"
                    if args.iter().any(|a| {
                        a == "--recursive"
                            || (a.starts_with('-') && !a.starts_with("--") && a.contains('R'))
                    }) =>
                {
                    Some("chown-recursive")
                }
                "printenv" if args.iter().all(|a| a.starts_with('-')) => Some("env-dump"),
                "env" if args.is_empty() => Some("env-dump"),
                "export" if args.iter().all(|a| a == "-p") && !args.is_empty() => Some("env-dump"),
                _ => None,
            };
            let rule = match rule {
                Some("env-dump") if !prints_the_environment(&segs, index) => None,
                rule => rule,
            };
            if let Some(rule) = rule {
                push(self.builtin_hit(rule, None, Access::Command), &mut hits);
            }
            // Paths among the arguments.
            let network = matches!(
                cmd.name.as_str(),
                "curl"
                    | "wget"
                    | "scp"
                    | "rsync"
                    | "nc"
                    | "ncat"
                    | "socat"
                    | "sftp"
                    | "http"
                    | "https"
                    | "xh"
                    | "ftp"
            );
            let is_shown = !shows_no_secret(&segs, index);
            for (path, access) in files_and_patterns(seg, cmd.at) {
                let Some(hit) = self.path_hit(&path, access, cx) else {
                    continue;
                };
                if access == Access::Command && !is_shown && !hit.custom {
                    continue;
                }
                if network && hit.level == DangerLevel::Critical {
                    if let Some(mut send) =
                        self.builtin_hit("send-secret", Some(&path), Access::Command)
                    {
                        send.level = send.level.max(hit.level);
                        push(Some(send), &mut hits);
                        continue;
                    }
                }
                push(Some(hit), &mut hits);
            }
        }
        for rule in &self.commands {
            let matched = match &rule.matcher {
                CommandMatch::Regex(re) => {
                    re.is_match(command) || command.lines().any(|line| re.is_match(line))
                }
                CommandMatch::Words(words) => segs.iter().any(|seg| {
                    let Some(cmd) = Program::of(seg) else {
                        return false;
                    };
                    let args = cmd.args.iter().map(|word| word.to_ascii_lowercase());
                    let tail: Vec<String> = std::iter::once(cmd.name.clone()).chain(args).collect();
                    tail.len() >= words.len()
                        && words.iter().zip(&tail).all(|(re, word)| re.is_match(word))
                }),
            };
            if matched {
                push(
                    Some(DangerHit {
                        rule: format!("custom:{}", rule.pattern),
                        kind: RuleKind::Command,
                        level: rule.level,
                        custom: true,
                        label: rule.label.clone().unwrap_or_else(|| {
                            format!("Ran a command on your list: {}", rule.pattern)
                        }),
                        path: None,
                        access: Access::Command,
                    }),
                    &mut hits,
                );
            }
        }
        hits
    }
}

fn strongest(hits: Vec<DangerHit>) -> Option<DangerHit> {
    hits.into_iter()
        .enumerate()
        .max_by_key(|(i, hit)| (hit.level, hit.custom, std::cmp::Reverse(*i)))
        .map(|(_, hit)| hit)
}

// ── Paths ───────────────────────────────────────────────────────────

struct PathForms {
    absolute: String,
    /// `~/…` under the home folder; `~` for the home folder itself.
    tilde: Option<String>,
    name: String,
}

impl PathForms {
    fn of(raw: &str, cx: PathContext) -> Option<Self> {
        let raw = raw.trim();
        if raw.is_empty() || raw.contains("://") {
            return None;
        }
        let mut text = raw.to_string();
        for prefix in ["${HOME}", "$HOME"] {
            if let Some(rest) = text.strip_prefix(prefix) {
                if rest.is_empty() || rest.starts_with('/') {
                    text = format!("~{rest}");
                }
            }
        }
        let tilde_input = text == "~" || text.starts_with("~/");
        let absolute = if tilde_input {
            match cx.home {
                Some(home) => home.join(text.trim_start_matches('~').trim_start_matches('/')),
                None => PathBuf::from(&text),
            }
        } else {
            let path = PathBuf::from(&text);
            match cx.folder {
                Some(folder) if path.is_relative() => folder.join(path),
                _ => path,
            }
        };
        let absolute = normalize(&absolute);
        let absolute_text = absolute.to_string_lossy().into_owned();
        let tilde = if tilde_input && cx.home.is_none() {
            Some(text.trim_end_matches('/').to_string())
        } else {
            cx.home.and_then(|home| {
                let home = normalize(home);
                absolute.strip_prefix(&home).ok().map(|rest| {
                    if rest.as_os_str().is_empty() {
                        "~".to_string()
                    } else {
                        format!("~/{}", rest.to_string_lossy())
                    }
                })
            })
        };
        let name = absolute
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Some(Self {
            absolute: absolute_text,
            tilde,
            name,
        })
    }

    /// `path`, which these are forms of, for a person.
    fn shown(&self, path: &str) -> String {
        let is_known = self.absolute.starts_with('/') && !is_open(path);
        if is_known { &self.absolute } else { path }.to_string()
    }
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The built-in path rule a path matches, if any.
fn builtin_path_rule(forms: &PathForms, access: Access) -> Option<&'static str> {
    let name = forms.name.to_ascii_lowercase();
    let tilde = forms.tilde.as_deref().unwrap_or("");
    let in_home = |dir: &str| tilde == dir || tilde.starts_with(&format!("{dir}/"));
    // `~/.ssh/id_*`. It can stand for a file of another rule, or for none.
    let is_pattern = name.contains(['*', '?']);
    if (in_home("~/.ssh") && name.starts_with("id_") && !name.ends_with(".pub"))
        || tilde == "~/.ssh/*"
        || matches!(
            name.as_str(),
            "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa" | "id_ed25519_sk" | "id_ecdsa_sk"
        )
    {
        return Some("ssh-key");
    }
    if !is_pattern
        && [".pem", ".key", ".p12", ".pfx", ".jks", ".keystore", ".ppk"]
            .iter()
            .any(|ext| name.ends_with(ext) && name.len() > ext.len())
        && !is_public_or_made_up(forms, &name)
    {
        return Some("key-file");
    }
    if matches!(
        tilde,
        "~/.aws/credentials"
            | "~/.aws/*"
            | "~/.kube/config"
            | "~/.docker/config.json"
            | "~/.netrc"
            | "~/.git-credentials"
            | "~/.config/gh/hosts.yml"
            | "~/.cargo/credentials"
            | "~/.cargo/credentials.toml"
            | "~/.terraform.d/credentials.tfrc.json"
    ) || in_home("~/.config/gcloud")
        || in_home("~/.azure")
        || in_home("~/.aws/sso")
    {
        return Some("cloud-credentials");
    }
    if in_home("~/.gnupg") {
        return Some("gnupg");
    }
    if is_pattern {
        return None;
    }
    // Reading a public key tells nothing.
    let is_read = matches!(access, Access::Read | Access::Command);
    if in_home("~/.ssh") && tilde != "~/.ssh" && !(is_read && name.ends_with(".pub")) {
        return Some("ssh-settings");
    }
    if (name == ".env" || name == ".envrc" || name.starts_with(".env.")) && !is_example(&name) {
        return Some("env-file");
    }
    if name == ".npmrc" || tilde == "~/.pypirc" || tilde == "~/.gem/credentials" {
        return Some("package-tokens");
    }
    if matches!(access, Access::CommandWrite | Access::Change)
        && (matches!(
            tilde,
            "~/.zshrc"
                | "~/.zshenv"
                | "~/.zprofile"
                | "~/.zlogin"
                | "~/.bashrc"
                | "~/.bash_profile"
                | "~/.bash_login"
                | "~/.profile"
                | "~/.config/fish/config.fish"
        ))
    {
        return Some("shell-profile");
    }
    None
}

/// A certificate, or a key made for a test: nothing to keep secret.
fn is_public_or_made_up(forms: &PathForms, name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let is_certificate = name.ends_with(".pem")
        && stem.split(['-', '_']).any(|part| {
            matches!(
                part,
                "ca" | "cacert" | "cert" | "certs" | "chain" | "fullchain" | "bundle"
            ) || matches!(part, "public" | "pub" | "certificate")
        });
    is_certificate
        || is_temporary(Path::new(&forms.absolute))
        || super::review::is_test_path(&forms.absolute)
        || forms.absolute.contains("/fixtures/")
        || forms.absolute.contains("/testdata/")
}

/// A glob over a whole path: `**` crosses folders, `*` and `?` do not.
fn glob_regex(glob: &str) -> Result<Regex, String> {
    let mut out = String::from("^");
    let chars: Vec<char> = glob.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if chars.get(i + 1) == Some(&'*') => {
                i += 1;
                if chars.get(i + 1) == Some(&'/') {
                    i += 1;
                    out.push_str("(?:.*/)?");
                } else {
                    out.push_str(".*");
                }
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            c => out.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    out.push('$');
    Regex::new(&format!("(?i){out}")).map_err(|e| format!("\"{glob}\" is not a valid pattern: {e}"))
}

/// One word of a command pattern: `*` matches anything.
fn word_regex(word: &str) -> Result<Regex, String> {
    let body: String = word
        .split('*')
        .map(regex::escape)
        .collect::<Vec<_>>()
        .join(".*");
    Regex::new(&format!("^{body}$")).map_err(|e| e.to_string())
}

// ── Commands ────────────────────────────────────────────────────────

/// The program of a simple command.
struct Program<'a> {
    at: ProgramAt,
    /// Its name, lowercased, without a folder.
    name: String,
    args: &'a [String],
}

impl<'a> Program<'a> {
    fn of(segment: &'a Segment) -> Option<Self> {
        let words = &segment.words;
        let mut at = program_at(words).filter(|program| !is_assignment(&words[program.at]))?;
        at.elevated |= segment.elevated;
        Some(Self {
            at,
            name: program_name(&words[at.at]),
            args: &words[at.at + 1..],
        })
    }

    /// Whether it runs something with `sudo`. `sudo -v` and `sudo -n true`
    /// only ask whether that would work.
    fn is_elevated(&self) -> bool {
        self.at.elevated
            && match self.name.as_str() {
                // Nothing comes after its options: with these a shell starts.
                "sudo" | "doas" => {
                    let is_shell =
                        |arg: &String| matches!(arg.as_str(), "-s" | "-i" | "--shell" | "--login");
                    self.args.iter().any(is_shell)
                }
                "true" | ":" | "id" | "whoami" => false,
                _ => true,
            }
    }

    /// Whether it prints only the lines with a name that no secret has: `grep
    /// PORT`, not `grep KEY`, `grep .` or `grep -v PORT`.
    fn finds_no_secret(&self) -> bool {
        /// Of secrets, and of services: `grep STRIPE` finds `STRIPE_SECRET`.
        static SECRET: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"(?ix) key | token | secret | pass | pwd | cred | auth | private | cookie
                | session | salt | jwt | cert | sign | url | uri | dsn | conn | database | db
                | sql | mongo | redis | mail | smtp | hook | api | bot | user | account | login
                | aws | azure | gcp | google | git | npm_ | anthropic | claude | openai | gemini
                | hugging | hf_ | stripe | paypal | slack | discord | telegram | sentry | twilio
                | cloudflare | vercel | supabase | firebase",
            )
            .expect("a valid pattern")
        });
        /// What stands for more than itself.
        static OPEN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\[[^\]]*\]|\\[A-Za-z]|\([^)]*\)[?*]").expect("a valid pattern")
        });
        static WORD: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"[A-Za-z][A-Za-z0-9_-]{2}").expect("a valid pattern"));
        let is_named = |pattern: &&str| {
            let closed = OPEN.replace_all(pattern, " ");
            !SECRET.is_match(pattern) && closed.split('|').all(|part| WORD.is_match(part))
        };
        // The others, and the lines around it.
        let shows_more = |arg: &String| match arg.strip_prefix("--") {
            Some(option) => ["invert", "after", "before", "context", "passthru"]
                .iter()
                .any(|more| option.starts_with(more)),
            None => {
                let flags = arg.strip_prefix('-').unwrap_or_default();
                flags.contains(['v', 'A', 'B', 'C'])
                    || flags.starts_with(|c: char| c.is_ascii_digit())
            }
        };
        let name = self.name.as_str();
        matches!(name, "grep" | "egrep" | "fgrep" | "rg" | "ag" | "ack")
            && !self.args.iter().any(shows_more)
            && patterns(name, self.args)
                .is_some_and(|all| !all.is_empty() && all.iter().all(is_named))
    }

    /// Whether of lines such as `NAME=value` it prints only the names, or how
    /// many there are.
    fn prints_only_names(&self) -> bool {
        let has = |text: &str| self.args.iter().any(|arg| arg.contains(text));
        let mut flags = self.args.iter().filter(|arg| {
            let is_flag = |c: char| c.is_ascii_alphabetic();
            arg.strip_prefix('-')
                .is_some_and(|flags| flags.chars().all(is_flag))
        });
        match self.name.as_str() {
            "wc" => true,
            "cut" => {
                has("-f1")
                    || self
                        .args
                        .windows(2)
                        .any(|two| two[0] == "-f" && two[1] == "1")
            }
            "awk" | "gawk" => has("print $1") && !["$0", "$2", "$NF"].iter().any(|rest| has(rest)),
            // `sed 's/=.*//'`
            "sed" => has("=.*/"),
            "grep" | "egrep" | "rg" => flags.any(|flags| {
                // `grep -o '^[A-Z_]*'`
                let is_name = flags.contains('o') && has("^") && !has(".*") && !has("=.");
                is_name || flags.contains(['c', 'l', 'L', 'q'])
            }),
            _ => false,
        }
    }
}

/// Programs that fetch a file from the internet.
const FETCHERS: &[&str] = &["curl", "wget", "fetch", "http", "https", "xh", "iwr"];

/// Where an interpreter takes the program it runs from.
enum Code<'a> {
    Input,
    /// A file, or the text itself (`-c`, `-e`).
    Given(&'a str),
}

/// What `sh`, `python3`, `node`... runs; `None` for another program, and for
/// `sh -n`, which only looks for mistakes.
fn interpreted<'a>(program: &Program<'a>) -> Option<Code<'a>> {
    let name = program.name.as_str();
    let is_python = name.starts_with("python");
    let is_shell = SHELL_PROGRAMS.contains(&name) || name == "fish";
    if !is_python && !is_shell && !matches!(name, "perl" | "ruby" | "node" | "deno" | "bun" | "php")
    {
        return None;
    }
    let mut args = program.args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let is_short = arg.starts_with(['-', '+']) && !arg.starts_with("--");
        // `bash -euo pipefail`
        if is_shell && is_short && arg.ends_with(['o', 'O']) {
            match args.next() {
                Some("noexec") => return None,
                _ => continue,
            }
        }
        let is_code = match arg {
            _ if is_shell && is_short && arg.contains('n') => return None,
            "-c" | "-wc" | "--check" if matches!(name, "node" | "perl" | "ruby") => return None,
            "-l" if name == "php" => return None,
            "-" => return Some(Code::Input),
            "-s" if is_shell => return Some(Code::Input),
            "--eval" | "--print" => true,
            "-m" if is_python => return None,
            _ if !arg.starts_with('-') || arg.starts_with("--") => false,
            _ if is_python || is_shell => arg.ends_with('c'),
            _ if name == "php" => arg == "-r",
            _ => arg.ends_with(['e', 'E', 'p']),
        };
        if is_code {
            return args.next().map(Code::Given);
        }
        if !arg.starts_with('-') {
            return Some(Code::Given(arg));
        }
    }
    Some(Code::Input)
}

/// `curl … | sh`, `bash <(curl …)`, `sh -c "$(curl …)"` (read as a
/// command starting with `$(curl`).
fn runs_a_download(segments: &[Segment], index: usize, program: &Program) -> bool {
    let is_fetched = |word: &str| {
        ["$(", "<(", "`"].iter().any(|open| {
            word.strip_prefix(open).is_some_and(|inner| {
                let first = inner.split_whitespace().next().unwrap_or_default();
                FETCHERS.contains(&program_name(first).as_str())
            })
        })
    };
    if is_fetched(&segments[index].words[program.at.at]) {
        return true;
    }
    if matches!(program.name.as_str(), "source" | ".") {
        return program.args.first().is_some_and(|file| is_fetched(file));
    }
    match interpreted(program) {
        Some(Code::Given(code)) => is_fetched(code),
        Some(Code::Input) => {
            // The commands before it in the pipe.
            let list = segments[index].list;
            let before = segments[..index].iter().rev();
            before
                .filter(|segment| segment.list == list)
                .take_while(|segment| segment.op == "|")
                .filter_map(Program::of)
                .any(|program| FETCHERS.contains(&program.name.as_str()))
        }
        None => false,
    }
}

/// The command at `index` and those that it is piped into.
fn pipe_from(segments: &[Segment], index: usize) -> impl Iterator<Item = Program<'_>> {
    let list = segments[index].list;
    let mut goes_on = true;
    segments[index..]
        .iter()
        .filter(move |segment| segment.list == list)
        .take_while(move |segment| std::mem::replace(&mut goes_on, segment.op == "|"))
        .filter_map(Program::of)
}

/// Whether `env` prints more than names or a few chosen variables: `env |
/// grep NODE` does not.
fn prints_the_environment(segments: &[Segment], index: usize) -> bool {
    static SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)token|secret|passw|credential|_key|api.?key|^key$")
            .expect("a valid pattern")
    });
    !pipe_from(segments, index).any(|program| {
        let is_search = matches!(program.name.as_str(), "grep" | "egrep" | "rg");
        let mut args = program.args.iter();
        let is_wide = args.any(|arg| arg == "-v" || SECRET.is_match(arg));
        program.prints_only_names() || (is_search && !is_wide)
    })
}

/// Whether the command at `index` reads a file and prints no secret of it:
/// `cut -d= -f1 .env`, `cat .env | wc -l`, `grep PORT .env`.
fn shows_no_secret(segments: &[Segment], index: usize) -> bool {
    const READERS: &[&str] = &[
        "awk", "bat", "cat", "cut", "egrep", "gawk", "grep", "head", "less", "nl", "rg", "sed",
        "sort", "tail",
    ];
    let mut pipe = pipe_from(segments, index).peekable();
    let is_reader = pipe
        .peek()
        .is_some_and(|program| READERS.contains(&program.name.as_str()));
    is_reader && pipe.any(|program| program.prints_only_names() || program.finds_no_secret())
}

/// Those of the folders `names`, which are deleted, that are `/`, `~` or `..`,
/// or anywhere else outside the project: not in a temporary folder, and not
/// what a tool makes again.
fn wide_deletes<'a>(names: impl Iterator<Item = &'a str>, cx: PathContext) -> Vec<String> {
    let names = names.flat_map(spelled);
    names.filter_map(|name| wide_delete(&name, cx)).collect()
}

fn wide_delete(name: &str, cx: PathContext) -> Option<String> {
    if matches!(name, "/" | "~" | "$HOME" | "${HOME}") {
        return Some(name.replace("${HOME}", "~").replace("$HOME", "~"));
    }
    // `rm -rf "$OUT"`: not known.
    if is_open(name) {
        return None;
    }
    let forms = PathForms::of(name, cx)?;
    let path = Path::new(&forms.absolute);
    if !path.is_absolute() {
        // The folder is not known.
        return name.starts_with("..").then(|| name.to_string());
    }
    if forms.tilde.as_deref() == Some("~") || path == Path::new("/") {
        return Some(forms.absolute);
    }
    if is_made_again(path) {
        return None;
    }
    let project = normalize(cx.project?);
    // A session in the home folder has no project there.
    let is_in_none = cx.home.is_some_and(|home| home.starts_with(&project));
    let repository = super::review::git_root(&project).unwrap_or_else(|| project.clone());
    // A folder that holds the project is not in it.
    let is_inside = path.starts_with(&repository) || path.starts_with(&project);
    (is_in_none || !is_inside).then_some(forms.absolute)
}

/// `of=/dev/disk4`, not `of=/dev/null`.
fn is_disk(arg: &str) -> bool {
    const OTHERS: &[&str] = &["null", "zero", "stdout", "stderr", "fd/", "tty", "shm/"];
    let device = arg.strip_prefix("of=/dev/");
    device.is_some_and(|device| !OTHERS.iter().any(|other| device.starts_with(other)))
}

/// Whether `security` with `args` prints passwords or keys. Without `-w`,
/// `-g` or `-d` it only says which ones there are.
fn reads_passwords(args: &[String]) -> bool {
    let has = |letters: &[char]| {
        let mut flags = args.iter().filter(|arg| arg.starts_with('-'));
        flags.any(|flags| flags.contains(letters))
    };
    match args.first().map(String::as_str) {
        Some("find-generic-password" | "find-internet-password") => has(&['w', 'g']),
        Some("dump-keychain") => has(&['d']),
        Some("export") => true,
        _ => false,
    }
}

/// Whether all files that `chmod` with `args` changes are in a temporary folder.
fn is_all_temporary(args: &[String], cx: PathContext) -> bool {
    let mut files = args
        .iter()
        .filter(|arg| !arg.starts_with('-'))
        .skip(1)
        .peekable();
    files.peek().is_some()
        && files.all(|file| {
            let path = PathForms::of(file, cx).map(|forms| forms.absolute);
            !is_open(file) && path.is_some_and(|path| is_temporary(Path::new(&path)))
        })
}

/// `777`, `0666`, `o+w`, `a+rwx`: others may write.
fn opens_mode(arg: &str) -> bool {
    if arg.chars().all(|c| c.is_ascii_digit()) && (3..=4).contains(&arg.len()) {
        return arg.ends_with(['2', '3', '6', '7']);
    }
    arg.split(',').any(|clause| {
        let Some(op) = clause.find(['+', '=']) else {
            return false;
        };
        let (who, perms) = (&clause[..op], &clause[op + 1..]);
        (who.contains('o') || who.contains('a')) && perms.contains('w')
    })
}

#[cfg(test)]
#[path = "review_danger_tests.rs"]
mod tests;
