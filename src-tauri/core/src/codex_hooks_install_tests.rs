use super::*;

const EXE: &str = "/opt/c9 watch's/c9watch";

struct Home {
    _dir: tempfile::TempDir,
    codex: PathBuf,
}

impl Home {
    /// A temp HOME with an empty `.codex` folder; the real home is never read.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let codex = dir.path().join(".codex");
        fs::create_dir(&codex).unwrap();
        Home { _dir: dir, codex }
    }

    fn file(&self) -> PathBuf {
        self.codex.join("hooks.json")
    }

    fn write(&self, value: &Value) {
        fs::write(self.file(), serde_json::to_vec_pretty(value).unwrap()).unwrap();
    }

    fn read(&self) -> Value {
        serde_json::from_slice(&fs::read(self.file()).unwrap()).unwrap()
    }

    fn install(&self) -> Result<String, String> {
        run_in(&self.codex, true, false, Path::new(EXE))
    }

    fn uninstall(&self) -> Result<String, String> {
        run_in(&self.codex, false, false, Path::new(EXE))
    }

    fn backups(&self) -> usize {
        fs::read_dir(&self.codex)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("hooks.c9watch-backup")
            })
            .count()
    }
}

fn command() -> String {
    hook_command(Path::new(EXE)).unwrap()
}

fn others() -> Value {
    json!({
        "hooks": {
            "PermissionRequest": [
                {"matcher": "Bash", "hooks": [{"type": "command", "command": "notify-me", "timeout": 3}]}
            ],
            "PreToolUse": [{"hooks": [{"type": "command", "command": "audit"}]}]
        },
        "unrelated": {"keep": [1, 2, 3]}
    })
}

#[test]
fn fresh_file_gets_one_entry_per_event_and_says_what_it_added() {
    let home = Home::new();
    let dry = run_in(&home.codex, true, true, Path::new(EXE)).unwrap();
    assert!(dry.contains("Dry run: nothing written."), "{dry}");
    assert!(!home.file().exists());

    let out = home.install().unwrap();
    let hooks = home.read();
    for (event, timeout) in CODEX_EVENTS {
        let groups = hooks["hooks"][*event].as_array().unwrap();
        assert_eq!(
            groups,
            &vec![json!({"hooks": [hook_entry(&command(), *timeout)]})]
        );
        assert!(out.contains(&format!(
            "  {event}: {}",
            compact(&json!({"hooks": [hook_entry(&command(), *timeout)]}))
        )));
    }
    assert_eq!(hooks.as_object().unwrap().len(), 1);
    assert!(out.contains("Written. There was no file before."), "{out}");
    assert!(out.contains("run /hooks once"), "{out}");
    assert!(out.contains("c9watch report --uninstall codex"), "{out}");
    assert_eq!(home.backups(), 0);
    // The command is the quoted absolute path, safe in a shell.
    assert_eq!(
        command(),
        "'/opt/c9 watch'\\''s/c9watch' report --from codex"
    );
}

#[test]
fn existing_hooks_are_kept_and_a_backup_is_written() {
    let home = Home::new();
    home.write(&others());
    let before = fs::read(home.file()).unwrap();
    home.install().unwrap();
    let after = home.read();
    assert_eq!(after["unrelated"], others()["unrelated"]);
    assert_eq!(
        after["hooks"]["PreToolUse"],
        others()["hooks"]["PreToolUse"]
    );
    let permission = after["hooks"]["PermissionRequest"].as_array().unwrap();
    assert_eq!(permission[0], others()["hooks"]["PermissionRequest"][0]);
    assert_eq!(permission.len(), 2);
    assert_eq!(home.backups(), 1);
    let backup = fs::read_dir(&home.codex)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.to_string_lossy().contains("c9watch-backup"))
        .unwrap();
    assert_eq!(fs::read(backup).unwrap(), before);

    // Uninstall gives back the same content, minus nothing of the user's.
    let out = home.uninstall().unwrap();
    assert!(out.contains("Removes these entries"), "{out}");
    assert_eq!(home.read(), others());
}

#[test]
fn installing_twice_writes_nothing_the_second_time() {
    let home = Home::new();
    home.write(&others());
    home.install().unwrap();
    let first = fs::read(home.file()).unwrap();
    let out = home.install().unwrap();
    assert!(out.contains("already installed. Nothing written."), "{out}");
    assert_eq!(fs::read(home.file()).unwrap(), first);
    assert_eq!(home.backups(), 1);
}

#[test]
fn another_c9watch_path_is_replaced_not_duplicated() {
    let home = Home::new();
    run_in(&home.codex, true, false, Path::new("/old/place/c9watch")).unwrap();
    let out = home.install().unwrap();
    assert!(
        out.contains("Removes c9watch entries for another c9watch path"),
        "{out}"
    );
    let hooks = home.read();
    for (event, timeout) in CODEX_EVENTS {
        assert_eq!(
            hooks["hooks"][*event],
            json!([{"hooks": [hook_entry(&command(), *timeout)]}])
        );
    }
}

#[test]
fn malformed_files_are_refused_and_left_untouched() {
    for bytes in [
        &b"{ not json"[..],
        b"[1, 2]",
        br#"{"hooks": []}"#,
        br#"{"hooks": {"Stop": {"hooks": []}}}"#,
        b"// a comment\n{}",
    ] {
        let home = Home::new();
        fs::write(home.file(), bytes).unwrap();
        let err = home.install().unwrap_err();
        assert!(err.contains("c9watch leaves it untouched"), "{err}");
        assert_eq!(fs::read(home.file()).unwrap(), bytes);
        let err = home.uninstall().unwrap_err();
        assert!(err.contains("c9watch leaves it untouched"), "{err}");
        assert_eq!(fs::read(home.file()).unwrap(), bytes);
        assert_eq!(home.backups(), 0);
    }
}

#[test]
fn uninstall_leaves_other_hooks_and_similar_entries_intact() {
    let home = Home::new();
    // A hand-written entry that runs the same command is not c9watch's own.
    let mut mine = others();
    mine["hooks"]["Stop"] = json!([{"hooks": [
        {"type": "command", "command": "c9watch report --from codex", "timeout": 5}
    ]}]);
    home.write(&mine);
    let out = home.install().unwrap();
    assert!(out.contains("Note: 1 other hook(s)"), "{out}");
    // c9watch's entry shares no group with the user's.
    assert_eq!(home.read()["hooks"]["Stop"].as_array().unwrap().len(), 2);
    let out = home.uninstall().unwrap();
    assert!(out.contains("Note: 1 other hook(s)"), "{out}");
    assert_eq!(home.read(), mine);
    let out = home.uninstall().unwrap();
    assert!(
        out.contains("No c9watch Codex hooks in this file. Nothing written."),
        "{out}"
    );
}

#[test]
fn a_group_holding_both_keeps_the_users_entry() {
    let home = Home::new();
    home.install().unwrap();
    let mut hooks = home.read();
    hooks["hooks"]["Stop"][0]["hooks"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type": "command", "command": "say done"}));
    home.write(&hooks);
    home.uninstall().unwrap();
    assert_eq!(
        home.read(),
        json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "say done"}]}]}})
    );
}

#[test]
fn uninstall_without_a_file_writes_nothing() {
    let home = Home::new();
    let out = home.uninstall().unwrap();
    assert!(
        out.contains("The file does not exist. Nothing written."),
        "{out}"
    );
    assert!(!home.file().exists());
}

#[test]
fn install_needs_the_codex_folder() {
    let dir = tempfile::tempdir().unwrap();
    let err = run_in(&dir.path().join(".codex"), true, false, Path::new(EXE)).unwrap_err();
    assert!(err.contains("is Codex installed?"), "{err}");
    assert!(!dir.path().join(".codex").exists());
}

#[cfg(unix)]
#[test]
fn a_symlinked_hooks_file_is_refused_and_its_target_untouched() {
    let home = Home::new();
    let target = home.codex.join("dotfiles-hooks.json");
    fs::write(&target, serde_json::to_vec(&others()).unwrap()).unwrap();
    std::os::unix::fs::symlink(&target, home.file()).unwrap();
    let before = fs::read(&target).unwrap();
    for result in [home.install(), home.uninstall()] {
        let err = result.unwrap_err();
        assert!(err.contains("is a symlink"), "{err}");
    }
    assert_eq!(fs::read(&target).unwrap(), before);
    assert!(fs::symlink_metadata(home.file())
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(home.backups(), 0);
}

#[test]
fn a_dry_run_uninstall_lists_what_it_would_remove() {
    let home = Home::new();
    home.install().unwrap();
    let before = fs::read(home.file()).unwrap();
    let out = run_in(&home.codex, false, true, Path::new(EXE)).unwrap();
    assert!(out.contains("  PermissionRequest: "), "{out}");
    assert!(out.contains("Dry run: nothing written."), "{out}");
    assert_eq!(fs::read(home.file()).unwrap(), before);
}

#[test]
fn a_file_changed_after_planning_is_not_overwritten() {
    let home = Home::new();
    home.write(&others());
    let plan = plan_install(&home.codex, Path::new(EXE)).unwrap();
    home.write(&json!({"hooks": {}}));
    let err = apply(&plan).unwrap_err();
    assert!(
        err.contains("changed while c9watch was reading it"),
        "{err}"
    );
    assert_eq!(home.read(), json!({"hooks": {}}));
}

#[test]
fn an_executable_not_named_c9watch_is_refused() {
    let home = Home::new();
    let err = run_in(&home.codex, true, false, Path::new("/opt/bin/c9watch-cli")).unwrap_err();
    assert!(err.contains("not c9watch"), "{err}");
    assert!(!home.file().exists());
    assert!(run_in(&home.codex, true, true, Path::new("/opt/bin/c9watch.exe")).is_ok());
}

#[test]
fn only_one_backup_is_kept() {
    let home = Home::new();
    home.write(&others());
    home.install().unwrap();
    run_in(&home.codex, true, false, Path::new("/new/place/c9watch")).unwrap();
    let out = home.uninstall().unwrap();
    assert!(out.contains("replacing an earlier c9watch backup"), "{out}");
    assert_eq!(home.backups(), 1);
    assert!(home.codex.join("hooks.c9watch-backup.json").exists());
}

#[cfg(unix)]
#[test]
fn the_file_keeps_its_permission_bits() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new();
    home.write(&others());
    fs::set_permissions(home.file(), fs::Permissions::from_mode(0o644)).unwrap();
    home.install().unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&home.file()), 0o644);
    assert_eq!(mode(&home.codex.join("hooks.c9watch-backup.json")), 0o644);
}

#[cfg(unix)]
#[test]
fn a_hard_linked_file_is_refused() {
    let home = Home::new();
    home.write(&others());
    let other = home.codex.join("elsewhere.json");
    fs::hard_link(home.file(), &other).unwrap();
    let before = fs::read(&other).unwrap();
    for result in [home.install(), home.uninstall()] {
        let err = result.unwrap_err();
        assert!(err.contains("hard links"), "{err}");
    }
    assert_eq!(fs::read(&other).unwrap(), before);
    assert_eq!(home.backups(), 0);
}

#[test]
fn a_number_that_would_change_is_refused() {
    for text in [
        r#"{"x": 1.10}"#,
        r#"{"x": 1e3}"#,
        r#"{"x": 123456789012345678901234567890}"#,
        r#"{"x": -0.0e0}"#,
    ] {
        let home = Home::new();
        fs::write(home.file(), text).unwrap();
        let err = home.install().unwrap_err();
        assert!(
            err.contains("could not write back exactly"),
            "{text}: {err}"
        );
        assert_eq!(fs::read_to_string(home.file()).unwrap(), text);
    }
    // Numbers that round-trip, and digits inside strings, are fine.
    let home = Home::new();
    fs::write(
        home.file(),
        r#"{"x": [1, -2, 3.5, 0.25], "y": "1.10 1e3", "z": 18446744073709551615}"#,
    )
    .unwrap();
    home.install().unwrap();
    assert_eq!(home.read()["z"], json!(18446744073709551615u64));
}

#[test]
fn uninstall_removes_a_file_that_install_created() {
    let home = Home::new();
    home.install().unwrap();
    let out = home.uninstall().unwrap();
    assert!(out.contains("Removed the file"), "{out}");
    assert!(!home.file().exists());
    // A file that existed before install is kept, even when left empty.
    home.write(&json!({}));
    home.install().unwrap();
    home.uninstall().unwrap();
    assert_eq!(home.read(), json!({}));
}

#[test]
fn an_entry_in_a_group_with_a_matcher_is_never_ours() {
    let home = Home::new();
    let lookalike =
        json!({"hooks": {"Stop": [{"matcher": "x", "hooks": [hook_entry(&command(), Some(5))]}]}});
    home.write(&lookalike);
    let out = home.install().unwrap();
    assert!(out.contains("Note: 1 other hook(s)"), "{out}");
    assert_eq!(
        home.read()["hooks"]["Stop"][0],
        lookalike["hooks"]["Stop"][0]
    );
    home.uninstall().unwrap();
    assert_eq!(home.read(), lookalike);
}

#[test]
fn a_write_failure_names_the_hooks_file() {
    let home = Home::new();
    home.write(&others());
    // A folder where the backup goes: the write fails, also as root.
    fs::create_dir(home.codex.join("hooks.c9watch-backup.json")).unwrap();
    fs::write(home.codex.join("hooks.c9watch-backup.json/x"), b"x").unwrap();
    let before = fs::read(home.file()).unwrap();
    let err = home.install().unwrap_err();
    assert!(
        err.contains("Codex hooks backup") && !err.contains("usage"),
        "{err}"
    );
    assert_eq!(fs::read(home.file()).unwrap(), before);
}
