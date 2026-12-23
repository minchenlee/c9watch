//! Opt-in installer for the Codex hooks that run `c9watch report --from codex`
//! (roadmap M10). It runs only from `c9watch report --install codex` or
//! `--uninstall codex`, never from the app or from a hook event.
//!
//! Modelled on `c9watch hooks --install`: it backs up the previous file,
//! writes atomically, is idempotent, refuses a symlinked or unparseable file
//! (leaving it untouched) and only ever adds or removes its own entries.

use crate::claude_usage::shell_quote;
use crate::state_file::{self, Access};
use serde_json::{json, Value};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

/// The Codex events c9watch's hook runs on, with each entry's timeout in
/// seconds. `Interrupt` and `SessionEnd` keep Codex's short default.
pub const CODEX_EVENTS: &[(&str, Option<u64>)] = &[
    ("SessionStart", Some(5)),
    ("UserPromptSubmit", Some(5)),
    ("PermissionRequest", Some(5)),
    ("PostToolUse", Some(5)),
    ("PreModelRequest", Some(5)),
    ("Stop", Some(5)),
    ("Interrupt", None),
    ("SessionEnd", None),
];

const HOOKS_FILE: &str = "hooks.json";
const COMMAND_SUFFIX: &str = " report --from codex";
const MAX_HOOKS_BYTES: u64 = 1024 * 1024;
/// The one backup of the file before c9watch's last change; replaced by the
/// next change.
const BACKUP_FILE: &str = "hooks.c9watch-backup.json";
/// The executable names whose entries the installer recognises as its own.
const EXECUTABLE_NAMES: &[&str] = &["c9watch", "c9watch.exe"];

/// Codex's config folder: `$CODEX_HOME` when set, else `~/.codex`.
pub fn codex_dir() -> Result<PathBuf, String> {
    match std::env::var_os("CODEX_HOME").filter(|v| !v.is_empty()) {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => Ok(dirs::home_dir()
            .ok_or("Home directory unavailable")?
            .join(".codex")),
    }
}

fn hook_command(executable: &Path) -> Result<String, String> {
    if !executable.is_absolute() {
        return Err("Cannot locate the c9watch executable".into());
    }
    let name = executable
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    if !EXECUTABLE_NAMES.contains(&name) {
        return Err(format!(
            "This executable is named '{name}', not c9watch, so c9watch would not recognise \
the entries it writes (nor remove them). Run the binary named c9watch, or add the hooks by hand \
(docs/report.md). Nothing written"
        ));
    }
    Ok(format!(
        "{}{COMMAND_SUFFIX}",
        shell_quote(executable.to_str().ok_or("Invalid executable path")?)
    ))
}

fn hook_entry(command: &str, timeout: Option<u64>) -> Value {
    match timeout {
        Some(t) => json!({"type": "command", "command": command, "timeout": t}),
        None => json!({"type": "command", "command": command}),
    }
}

/// An entry this installer wrote for `event`, for any c9watch executable path.
fn is_ours(hook: &Value, timeout: Option<u64>) -> bool {
    let Some(command) = hook["command"].as_str() else {
        return false;
    };
    let Some(quoted) = command.strip_suffix(COMMAND_SUFFIX) else {
        return false;
    };
    let Some(path) = quoted.strip_prefix('\'').and_then(|p| p.strip_suffix('\'')) else {
        return false;
    };
    let executable = PathBuf::from(path.replace("'\\''", "'"));
    hook_command(&executable).is_ok_and(|expected| expected == command)
        && *hook == hook_entry(command, timeout)
}

/// A group this installer may hold an entry in: one without a `matcher`
/// (it writes none). An entry in a group with a matcher is never its own.
fn plain_group(group: &Value) -> bool {
    group.get("matcher").is_none()
}

/// c9watch's own entries in a list of groups.
fn ours_in(groups: &Value, timeout: Option<u64>) -> usize {
    groups.as_array().map_or(0, |groups| {
        groups
            .iter()
            .filter(|g| plain_group(g))
            .filter_map(|g| g["hooks"].as_array())
            .flatten()
            .filter(|h| is_ours(h, timeout))
            .count()
    })
}

/// A hook that runs `report --from codex` but that this installer did not write.
fn is_foreign(group: &Value, hook: &Value, timeout: Option<u64>) -> bool {
    hook["command"]
        .as_str()
        .is_some_and(|c| c.contains("report --from codex"))
        && !(plain_group(group) && is_ours(hook, timeout))
}

/// What an install or uninstall changes in one hooks file.
#[derive(Debug)]
pub struct Plan {
    pub path: PathBuf,
    /// `(event, matcher group)` added under `hooks`.
    pub added: Vec<(String, Value)>,
    /// `(event, hook entry)` removed.
    pub removed: Vec<(String, Value)>,
    /// Hooks that already run `report --from codex` but are not c9watch's own
    /// entries; left as they are.
    pub foreign: usize,
    existed: bool,
    /// Uninstall: the file holds nothing else and install created it.
    pub removes_file: bool,
    /// The permission bits of the existing file, kept when it is rewritten.
    mode: Option<u32>,
    original: Option<Vec<u8>>,
    next: Option<Value>,
}

impl Plan {
    pub fn changes(&self) -> bool {
        self.next.is_some()
    }
}

#[cfg(unix)]
fn mode_of(meta: &fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn mode_of(_meta: &fs::Metadata) -> Option<u32> {
    None
}

#[cfg(unix)]
fn links_of(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.nlink()
}

#[cfg(not(unix))]
fn links_of(_meta: &fs::Metadata) -> u64 {
    1
}

/// The permission bits of the hooks file, if it exists.
fn hooks_mode(path: &Path) -> Option<u32> {
    fs::symlink_metadata(path).ok().as_ref().and_then(mode_of)
}

/// Reads the hooks file. `None` when it does not exist. A link (symbolic or
/// hard), a folder or a file over 1 MiB is refused.
fn read_hooks(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(format!("Cannot read {}", path.display())),
    };
    if meta.file_type().is_symlink() {
        return Err(format!(
            "{} is a symlink; c9watch leaves it untouched. Add the hooks by hand (docs/report.md)",
            path.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if links_of(&meta) > 1 {
        return Err(format!(
            "{} has other hard links; c9watch leaves it untouched. Add the hooks by hand (docs/report.md)",
            path.display()
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(MAX_HOOKS_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| format!("Cannot read {}", path.display()))?;
    if bytes.len() as u64 > MAX_HOOKS_BYTES {
        return Err(format!(
            "{} is over 1 MiB; c9watch leaves it untouched",
            path.display()
        ));
    }
    Ok(Some(bytes))
}

/// Parses the file and checks the parts c9watch would change. Anything else
/// in it is kept as it is.
fn parse_hooks(path: &Path, bytes: &[u8]) -> Result<Value, String> {
    let refuse = |why: &str| format!("{} {why}; c9watch leaves it untouched", path.display());
    let value: Value = serde_json::from_slice(bytes).map_err(|_| refuse("is not valid JSON"))?;
    if let Some(number) = changed_number(bytes) {
        return Err(refuse(&format!(
            "has a number c9watch could not write back exactly ({number})"
        )));
    }
    if !value.is_object() {
        return Err(refuse("is not a JSON object"));
    }
    if value.get("hooks").is_some_and(|h| !h.is_object()) {
        return Err(refuse("has a `hooks` value that is not an object"));
    }
    for (event, _) in CODEX_EVENTS {
        if value["hooks"]
            .get(*event)
            .is_some_and(|groups| !groups.is_array())
        {
            return Err(refuse(&format!(
                "has a `hooks.{event}` value that is not a list"
            )));
        }
    }
    Ok(value)
}

/// The first number in valid JSON `bytes` that would be written back with
/// other text (`1.10`, `1e3`, a 30-digit integer): rewriting must not change
/// a value the user wrote.
fn changed_number(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut chars = text.char_indices().peekable();
    let mut in_string = false;
    while let Some((i, c)) = chars.next() {
        if in_string {
            match c {
                '\\' => {
                    chars.next();
                }
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        if c == '"' {
            in_string = true;
        } else if c == '-' || c.is_ascii_digit() {
            let mut end = i + c.len_utf8();
            while let Some(&(j, d)) = chars.peek() {
                if d.is_ascii_digit() || matches!(d, '.' | 'e' | 'E' | '+' | '-') {
                    end = j + d.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let token = &text[i..end];
            let again = serde_json::from_str::<Value>(token)
                .ok()
                .and_then(|v| serde_json::to_string(&v).ok());
            if again.as_deref() != Some(token) {
                return Some(token.to_string());
            }
        }
    }
    None
}

fn load(directory: &Path) -> Result<(PathBuf, Option<Vec<u8>>, Value), String> {
    let path = directory.join(HOOKS_FILE);
    let original = read_hooks(&path)?;
    let value = match original.as_deref() {
        Some(bytes) => parse_hooks(&path, bytes)?,
        None => json!({}),
    };
    Ok((path, original, value))
}

fn count_foreign(value: &Value) -> usize {
    CODEX_EVENTS
        .iter()
        .map(|(event, timeout)| {
            value["hooks"][*event].as_array().map_or(0, |groups| {
                groups
                    .iter()
                    .flat_map(|g| {
                        g["hooks"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(move |h| is_foreign(g, h, *timeout))
                    })
                    .count()
            })
        })
        .sum()
}

/// Removes c9watch's entries, dropping groups and events left empty by that.
fn remove_ours(value: &mut Value) -> Vec<(String, Value)> {
    let mut removed = Vec::new();
    let Some(hooks) = value.get_mut("hooks").and_then(Value::as_object_mut) else {
        return removed;
    };
    for (event, timeout) in CODEX_EVENTS {
        let Some(groups) = hooks.get_mut(*event).and_then(Value::as_array_mut) else {
            continue;
        };
        groups.retain_mut(|group| {
            if !plain_group(group) {
                return true;
            }
            let Some(entries) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let before = entries.len();
            entries.retain(|hook| {
                if is_ours(hook, *timeout) {
                    removed.push((event.to_string(), hook.clone()));
                    false
                } else {
                    true
                }
            });
            before == entries.len() || !entries.is_empty()
        });
        if groups.is_empty() {
            hooks.remove(*event);
        }
    }
    if hooks.is_empty() {
        value.as_object_mut().map(|v| v.remove("hooks"));
    }
    removed
}

/// Plans adding c9watch's hook to every event in [`CODEX_EVENTS`]. Entries
/// for another c9watch path are replaced; nothing else is changed.
pub fn plan_install(directory: &Path, executable: &Path) -> Result<Plan, String> {
    let command = hook_command(executable)?;
    let (path, original, value) = load(directory)?;
    if original.is_none() && !directory.is_dir() {
        return Err(format!(
            "{} does not exist; is Codex installed? Nothing written",
            directory.display()
        ));
    }
    let groups: Vec<(String, Value)> = CODEX_EVENTS
        .iter()
        .map(|(event, timeout)| {
            (
                event.to_string(),
                json!({"hooks": [hook_entry(&command, *timeout)]}),
            )
        })
        .collect();
    let foreign = count_foreign(&value);
    let mode = hooks_mode(&path);
    let already = CODEX_EVENTS
        .iter()
        .zip(&groups)
        .all(|((event, timeout), (_, group))| {
            let current = &value["hooks"][*event];
            current.as_array().is_some_and(|g| g.contains(group)) && ours_in(current, *timeout) == 1
        });
    if already {
        return Ok(Plan {
            path,
            added: Vec::new(),
            removed: Vec::new(),
            foreign,
            existed: original.is_some(),
            removes_file: false,
            mode,
            original,
            next: None,
        });
    }
    let mut next = value;
    let removed = remove_ours(&mut next);
    let hooks = next
        .as_object_mut()
        .expect("checked by parse_hooks")
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("checked by parse_hooks");
    for (event, group) in &groups {
        hooks
            .entry(event.clone())
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .expect("checked by parse_hooks")
            .push(group.clone());
    }
    Ok(Plan {
        path,
        added: groups,
        removed,
        foreign,
        existed: original.is_some(),
        removes_file: false,
        mode,
        original,
        next: Some(next),
    })
}

/// Plans removing c9watch's entries. Nothing else is changed. When that
/// leaves `{}` and there is no c9watch backup next to the file (install
/// made no backup, so it created the file), the file itself is removed.
pub fn plan_uninstall(directory: &Path) -> Result<Plan, String> {
    let (path, original, mut value) = load(directory)?;
    let removed = remove_ours(&mut value);
    let foreign = count_foreign(&value);
    let removes_file = !removed.is_empty()
        && value == json!({})
        && fs::symlink_metadata(directory.join(BACKUP_FILE)).is_err();
    Ok(Plan {
        path: path.clone(),
        added: Vec::new(),
        next: (!removed.is_empty()).then_some(value),
        removed,
        foreign,
        existed: original.is_some(),
        removes_file,
        mode: hooks_mode(&path),
        original,
    })
}

/// Writes a planned change: the previous file is copied to
/// `hooks.c9watch-backup.json` next to it first (replacing an earlier
/// backup). The file keeps its permission bits. Returns the backup.
pub fn apply(plan: &Plan) -> Result<Option<PathBuf>, String> {
    let Some(next) = plan.next.as_ref() else {
        return Ok(None);
    };
    let directory = plan.path.parent().ok_or("Invalid hooks path")?;
    // The file must still be the one that was planned on.
    if read_hooks(&plan.path)? != plan.original {
        return Err(format!(
            "{} changed while c9watch was reading it; nothing written. Try again",
            plan.path.display()
        ));
    }
    if plan.removes_file {
        fs::remove_file(&plan.path)
            .map_err(|_| format!("Cannot remove {}", plan.path.display()))?;
        return Ok(None);
    }
    let mode = plan.mode.unwrap_or(0o600);
    let backup = match plan.original.as_ref() {
        Some(bytes) => {
            let backup = directory.join(BACKUP_FILE);
            state_file::write_no_follow(&backup, bytes, Access::Mode(mode))
                .map_err(|e| format!("Cannot write the Codex hooks backup: {e}"))?;
            Some(backup)
        }
        None => None,
    };
    let mut bytes = serde_json::to_vec_pretty(next).map_err(|_| "Cannot encode hooks")?;
    bytes.push(b'\n');
    state_file::write_no_follow(&plan.path, &bytes, Access::Mode(mode))
        .map_err(|e| format!("Cannot write the Codex hooks file: {e}"))?;
    Ok(backup)
}

fn compact(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// The text `report --install`/`--uninstall` prints: exactly what is added or
/// removed, then what was written.
pub fn describe(plan: &Plan, install: bool, dry_run: bool, backup: Option<&Path>) -> String {
    let mut out = vec![format!("Codex hooks file: {}", plan.path.display())];
    if !plan.changes() {
        out.push(if install {
            "c9watch's Codex hooks are already installed. Nothing written.".into()
        } else if plan.existed {
            "No c9watch Codex hooks in this file. Nothing written.".into()
        } else {
            "The file does not exist. Nothing written.".into()
        });
    } else {
        if !plan.removed.is_empty() {
            out.push(if install {
                "Removes c9watch entries for another c9watch path:".into()
            } else {
                "Removes these entries (other entries stay as they are):".into()
            });
            out.extend(
                plan.removed
                    .iter()
                    .map(|(event, hook)| format!("  {event}: {}", compact(hook))),
            );
        }
        if !plan.added.is_empty() {
            out.push(
                "Adds one group to each of these events under \"hooks\" (other entries stay as they are):"
                    .into(),
            );
            out.extend(
                plan.added
                    .iter()
                    .map(|(event, group)| format!("  {event}: {}", compact(group))),
            );
        }
        out.push(match (dry_run, backup) {
            (true, _) => "Dry run: nothing written.".into(),
            (false, Some(backup)) => format!(
                "Written. The previous file is saved as {} (replacing an earlier c9watch backup, if any).",
                backup.display()
            ),
            (false, None) if plan.removes_file => {
                "Removed the file: install had created it and nothing else is in it.".into()
            }
            (false, None) => "Written. There was no file before.".into(),
        });
    }
    if plan.foreign > 0 {
        out.push(format!(
            "Note: {} other hook(s) in this file already run `report --from codex`; c9watch did not write them and leaves them as they are.",
            plan.foreign
        ));
    }
    if install {
        out.push(
            "Codex runs new or changed hooks only after you review them: open Codex and run /hooks once."
                .into(),
        );
        out.push("To remove them: c9watch report --uninstall codex".into());
    }
    out.join("\n")
}

/// Entry point for `c9watch report --install codex` / `--uninstall codex`.
pub fn run(install: bool, dry_run: bool) -> Result<String, String> {
    run_in(
        &codex_dir()?,
        install,
        dry_run,
        &std::env::current_exe().map_err(|_| "Cannot locate the c9watch executable")?,
    )
}

pub fn run_in(
    directory: &Path,
    install: bool,
    dry_run: bool,
    executable: &Path,
) -> Result<String, String> {
    let plan = if install {
        plan_install(directory, executable)?
    } else {
        plan_uninstall(directory)?
    };
    let backup = if dry_run { None } else { apply(&plan)? };
    Ok(describe(&plan, install, dry_run, backup.as_deref()))
}

#[cfg(test)]
#[path = "codex_hooks_install_tests.rs"]
mod tests;
