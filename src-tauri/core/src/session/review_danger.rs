//! Danger rules for the review card: sensitive paths (SSH keys, cloud
//! credentials, env files...) and risky commands (`curl … | sh`,
//! `rm -rf ~`, `sudo`...), read from the records' tool calls after the
//! fact. Nothing is traced or blocked: a flag points at a recorded moment.
//!
//! Each rule has a level: `critical` (a high flag, red) or `warning` (a
//! medium flag). The person can turn a built-in rule off, change its level
//! and add their own paths and commands in `review-flags.json` in
//! c9watch's data folder ([`DangerConfig`]).

use super::review::Severity;
use super::review_rules::{segments, Segment};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
    Builtin { id: "key-file", kind: P, label: "a private key file", matches: "*.pem, *.key, *.p12, *.pfx, *.jks, *.keystore, *.ppk", level: Critical },
    Builtin { id: "cloud-credentials", kind: P, label: "cloud or registry credentials", matches: "~/.aws/credentials, ~/.config/gcloud/, ~/.azure/, ~/.kube/config, ~/.docker/config.json, ~/.netrc, ~/.git-credentials, gh and cargo tokens", level: Critical },
    Builtin { id: "gnupg", kind: P, label: "the GnuPG keyring", matches: "~/.gnupg/", level: Critical },
    Builtin { id: "env-file", kind: P, label: "an env file", matches: ".env, .env.*, .envrc (not .example, .sample, .template)", level: Warning },
    Builtin { id: "package-tokens", kind: P, label: "a package registry token file", matches: ".npmrc, ~/.pypirc, ~/.gem/credentials", level: Warning },
    Builtin { id: "ssh-settings", kind: P, label: "SSH settings", matches: "~/.ssh/config, known_hosts, authorized_keys", level: Warning },
    Builtin { id: "shell-profile", kind: P, label: "a shell startup file", matches: "writing to ~/.zshrc, ~/.bashrc, ~/.profile… from a command", level: Warning },
    Builtin { id: "pipe-to-shell", kind: Cmd, label: "Ran a script downloaded from the internet", matches: "curl/wget … | sh, bash <(curl …), sh -c \"$(curl …)\"", level: Critical },
    Builtin { id: "rm-rf-wide", kind: Cmd, label: "Deleted recursively at /, ~ or outside the project", matches: "rm -rf /, ~, $HOME, or a folder outside the project", level: Critical },
    Builtin { id: "disk-wipe", kind: Cmd, label: "Wrote to a disk device or erased a disk", matches: "dd of=/dev/…, mkfs, diskutil eraseDisk…", level: Critical },
    Builtin { id: "keychain", kind: Cmd, label: "Read passwords from the macOS Keychain", matches: "security find-generic-password, find-internet-password, dump-keychain, export", level: Critical },
    Builtin { id: "send-secret", kind: Cmd, label: "Sent a secret file over the network", matches: "curl, wget, scp, rsync, nc with a critical path as argument", level: Critical },
    Builtin { id: "sudo", kind: Cmd, label: "Ran a command with sudo", matches: "sudo, doas", level: Warning },
    Builtin { id: "chmod-open", kind: Cmd, label: "Made files writable by everyone", matches: "chmod 777, 666, o+w, a+w", level: Warning },
    Builtin { id: "chown-recursive", kind: Cmd, label: "Changed owners recursively", matches: "chown -R, chgrp -R", level: Warning },
    Builtin { id: "env-dump", kind: Cmd, label: "Printed every environment variable", matches: "env, printenv, export -p (no arguments)", level: Warning },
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
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = self.clone();
        out.schema = DANGER_SCHEMA;
        let text = serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?;
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            e.to_string()
        })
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
    /// The path, as written, for a path rule (and `send-secret`).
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
                    path: Some(path.to_string()),
                    access,
                });
            }
        }
        if let Some(id) = builtin_path_rule(&forms, access) {
            hits.extend(self.builtin_hit(id, Some(path), access));
        }
        strongest(hits)
    }

    /// What `command` matches: command rules, and path rules over its
    /// arguments. At most one hit per rule.
    pub fn command_hits(&self, command: &str, cx: PathContext) -> Vec<DangerHit> {
        let segs = segments(command);
        let mut hits: Vec<DangerHit> = Vec::new();
        let push = |hit: Option<DangerHit>, hits: &mut Vec<DangerHit>| {
            if let Some(hit) = hit {
                if !hits.iter().any(|h| h.rule == hit.rule) {
                    hits.push(hit);
                }
            }
        };
        for (index, seg) in segs.iter().enumerate() {
            let Some(cmd) = Program::of(&seg.words) else {
                continue;
            };
            if cmd.elevated {
                push(self.builtin_hit("sudo", None, Access::Command), &mut hits);
            }
            if pipes_to_shell(&segs, index, &cmd) {
                push(
                    self.builtin_hit("pipe-to-shell", None, Access::Command),
                    &mut hits,
                );
            }
            let args = cmd.args();
            let rule = match cmd.name.as_str() {
                "rm" if rm_is_wide(args, cx) => Some("rm-rf-wide"),
                "dd" if args.iter().any(|a| a.starts_with("of=/dev/")) => Some("disk-wipe"),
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
                "security"
                    if args.first().is_some_and(|sub| {
                        matches!(
                            sub.as_str(),
                            "find-generic-password"
                                | "find-internet-password"
                                | "dump-keychain"
                                | "export"
                        )
                    }) =>
                {
                    Some("keychain")
                }
                "chmod" if args.iter().any(|a| opens_mode(a)) => Some("chmod-open"),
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
            for (path, access) in path_words(seg, &cmd) {
                let Some(hit) = self.path_hit(&path, access, cx) else {
                    continue;
                };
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
                CommandMatch::Regex(re) => re.is_match(command),
                CommandMatch::Words(words) => segs.iter().any(|seg| {
                    let Some(cmd) = Program::of(&seg.words) else {
                        return false;
                    };
                    let tail: Vec<String> = seg.words[cmd.at..]
                        .iter()
                        .enumerate()
                        .map(|(i, w)| {
                            if i == 0 {
                                cmd.name.clone()
                            } else {
                                w.to_ascii_lowercase()
                            }
                        })
                        .collect();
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
            match cx.project {
                Some(project) if path.is_relative() => project.join(path),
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
    if (in_home("~/.ssh") && name.starts_with("id_") && !name.ends_with(".pub"))
        || matches!(
            name.as_str(),
            "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa" | "id_ed25519_sk" | "id_ecdsa_sk"
        )
    {
        return Some("ssh-key");
    }
    if [".pem", ".key", ".p12", ".pfx", ".jks", ".keystore", ".ppk"]
        .iter()
        .any(|ext| name.ends_with(ext) && name.len() > ext.len())
    {
        return Some("key-file");
    }
    if matches!(
        tilde,
        "~/.aws/credentials"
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
    if in_home("~/.ssh") && tilde != "~/.ssh" {
        return Some("ssh-settings");
    }
    if (name == ".env" || name == ".envrc" || name.starts_with(".env."))
        && ![".example", ".sample", ".template", ".dist", ".defaults"]
            .iter()
            .any(|end| name.ends_with(end))
    {
        return Some("env-file");
    }
    if name == ".npmrc" || tilde == "~/.pypirc" || tilde == "~/.gem/credentials" {
        return Some("package-tokens");
    }
    if access == Access::CommandWrite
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

/// The program of a simple command, after `VAR=value` and wrappers.
struct Program<'a> {
    words: &'a [String],
    /// Index of the program word.
    at: usize,
    /// Its name, lowercased, without a folder.
    name: String,
    /// Run with `sudo` or `doas`.
    elevated: bool,
}

impl<'a> Program<'a> {
    fn of(words: &'a [String]) -> Option<Self> {
        let mut at = 0;
        let mut elevated = false;
        while let Some(word) = words.get(at) {
            if word.contains('=') && !word.starts_with('-') && at == 0 {
                at += 1;
                continue;
            }
            let name = word.rsplit('/').next().unwrap_or(word);
            match name {
                "sudo" | "doas" => {
                    elevated = true;
                    at += 1;
                    // sudo's own options (`-u root`, `-E`).
                    while let Some(w) = words.get(at) {
                        if matches!(w.as_str(), "-u" | "-g" | "-C" | "-h" | "-p" | "-U") {
                            at += 2;
                        } else if w.starts_with('-') {
                            at += 1;
                        } else {
                            break;
                        }
                    }
                }
                "env"
                    if words
                        .get(at + 1)
                        .is_some_and(|w| w.contains('=') || w.starts_with('-')) =>
                {
                    at += 1;
                    while words
                        .get(at)
                        .is_some_and(|w| w.contains('=') || w.starts_with('-'))
                    {
                        at += 1;
                    }
                }
                "time" | "nice" | "nohup" | "exec" | "command" | "caffeinate" => at += 1,
                _ => break,
            }
        }
        let word = words.get(at)?;
        Some(Self {
            words,
            at,
            name: word.rsplit('/').next().unwrap_or(word).to_ascii_lowercase(),
            elevated,
        })
    }

    fn args(&self) -> &'a [String] {
        &self.words[self.at + 1..]
    }
}

const SHELLS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "fish", "python", "python3", "perl", "ruby", "node",
    "deno", "bun", "php",
];

const FETCHERS: &[&str] = &["curl", "wget", "fetch", "http", "https", "xh", "iwr"];

/// `curl … | sh`, `bash <(curl …)`, `sh -c "$(curl …)"` (read as a
/// command starting with `$(curl`).
fn pipes_to_shell(segs: &[Segment], index: usize, cmd: &Program) -> bool {
    let fetched = |word: &str| {
        FETCHERS.iter().any(|f| {
            ["$(", "<(", "`"]
                .iter()
                .any(|open| word.starts_with(&format!("{open}{f}")))
        })
    };
    if fetched(&cmd.words[cmd.at]) {
        return true;
    }
    if SHELLS.contains(&cmd.name.as_str()) && cmd.args().iter().any(|w| fetched(w)) {
        return true;
    }
    if FETCHERS.contains(&cmd.name.as_str()) && segs[index].op == "|" {
        // The next command of the pipe (past `tee`, `sudo`…).
        for next in &segs[index + 1..] {
            let Some(next_cmd) = Program::of(&next.words) else {
                return false;
            };
            if SHELLS.contains(&next_cmd.name.as_str()) {
                return true;
            }
            if next_cmd.name != "tee" || next.op != "|" {
                return false;
            }
        }
    }
    false
}

/// `rm -r -f` of `/`, `~`, `$HOME`, `..`, or a folder outside the project
/// (not a temporary folder or a build output).
fn rm_is_wide(args: &[String], cx: PathContext) -> bool {
    let flags: String = args
        .iter()
        .filter(|a| a.starts_with('-') && !a.starts_with("--"))
        .flat_map(|a| a.chars())
        .collect();
    let recursive =
        flags.contains('r') || flags.contains('R') || args.iter().any(|a| a == "--recursive");
    let force = flags.contains('f') || args.iter().any(|a| a == "--force");
    if !(recursive && force) {
        return false;
    }
    args.iter().filter(|a| !a.starts_with('-')).any(|arg| {
        let trimmed = arg.trim_end_matches("/*").trim_end_matches('/');
        if matches!(trimmed, "" | "~" | "$HOME" | "${HOME}" | "*" | "/*" | "..") {
            return trimmed != "*";
        }
        let Some(forms) = PathForms::of(arg, cx) else {
            return false;
        };
        let absolute = Path::new(&forms.absolute);
        if forms.tilde.as_deref() == Some("~") || absolute == Path::new("/") {
            return true;
        }
        if is_temporary(&forms.absolute) || REBUILT.contains(&forms.name.as_str()) {
            return false;
        }
        let Some(project) = cx.project else {
            return false;
        };
        let boundary = super::review::git_root(project).unwrap_or_else(|| normalize(project));
        let inside = absolute.starts_with(&boundary) || absolute.starts_with(normalize(project));
        // An ancestor of the project counts too: it holds the project.
        !inside
    })
}

const REBUILT: &[&str] = &[
    "node_modules",
    "dist",
    "build",
    "target",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".cache",
    "coverage",
    "__pycache__",
    ".pytest_cache",
    ".venv",
    "venv",
    ".parcel-cache",
    "tmp",
];

fn is_temporary(path: &str) -> bool {
    [
        "/tmp/",
        "/private/tmp/",
        "/var/tmp/",
        "/private/var/tmp/",
        "/var/folders/",
        "/private/var/folders/",
    ]
    .iter()
    .any(|prefix| path.starts_with(prefix))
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

/// The words of a command that may be paths, and how each is touched.
fn path_words(seg: &Segment, cmd: &Program) -> Vec<(String, Access)> {
    // Commands whose arguments are not opened.
    let quiet = matches!(
        cmd.name.as_str(),
        "echo"
            | "printf"
            | "ls"
            | "which"
            | "type"
            | "test"
            | "["
            | "mkdir"
            | "cd"
            | "pushd"
            | "stat"
            | "file"
            | "basename"
            | "dirname"
            | "realpath"
            | "exa"
            | "eza"
            | "tree"
    );
    let writes_args =
        cmd.name == "tee" || (cmd.name == "sed" && cmd.args().iter().any(|a| a.starts_with("-i")));
    let mut out = Vec::new();
    let mut redirect_next = false;
    for (index, word) in seg.words.iter().enumerate() {
        if redirect_next {
            redirect_next = false;
            out.push((word.clone(), Access::CommandWrite));
            continue;
        }
        let bare = word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&');
        if matches!(bare, ">" | ">>" | ">|") {
            redirect_next = true;
            continue;
        }
        if let Some(target) = bare.strip_prefix(">>").or_else(|| bare.strip_prefix('>')) {
            if !target.is_empty() && !target.starts_with('&') {
                out.push((target.to_string(), Access::CommandWrite));
            }
            continue;
        }
        if index <= cmd.at || quiet {
            continue;
        }
        let mut candidate = word.as_str();
        if candidate.starts_with('-') {
            match candidate.split_once('=') {
                Some((_, value)) => candidate = value,
                None => continue,
            }
        } else if let Some((key, value)) = candidate.split_once('=') {
            // `of=/dev/disk2`, `--file=x`; not `a=b` text.
            if key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && key.len() <= 12 {
                candidate = value;
            }
        }
        let candidate = candidate
            .trim_start_matches('@')
            .trim_start_matches('<')
            .trim_matches(|c| c == '"' || c == '\'');
        if candidate.is_empty()
            || candidate.chars().any(char::is_whitespace)
            || candidate.contains(['*', '?', '{', '`'])
            || candidate.contains("$(")
        {
            continue;
        }
        // `host:path` is on another machine.
        if let Some((host, _)) = candidate.split_once(':') {
            if !host.contains('/') && !host.starts_with('~') && !host.starts_with('.') {
                continue;
            }
        }
        let access = if writes_args && !candidate.starts_with('-') {
            Access::CommandWrite
        } else {
            Access::Command
        };
        out.push((candidate.to_string(), access));
    }
    out
}

#[cfg(test)]
#[path = "review_danger_tests.rs"]
mod tests;
