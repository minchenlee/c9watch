//! Commands in the shapes that agents write them, made up after real ones: a
//! card said something wrong about each.

use super::work::{check, says, PASSED};

/// The code is broken to see a test fail, and put back.
#[test]
fn a_test_that_is_to_fail_first() {
    // In one command, with a tool around the later runs that waits for its
    // turn, and their output in files.
    let step = r#"ok S=/tmp/scratch/s1 && cp crates/ledger/src/moves.rs $S/moves.rs.keep && python3 - <<'EOF'
p = 'crates/ledger/src/moves.rs'
s = open(p).read()
open(p, 'w').write(s.replace('if entry.closed', 'if false'))
EOF
cargo test -p ledger --lib -- closed_entry_is_refused 2>&1 | grep -E "^test |test result" | head -4
cp $S/moves.rs.keep crates/ledger/src/moves.rs
git diff --stat
queuectl run --who ledger-lane --pool default --max 30 -- cargo test --workspace > $S/t1.txt 2>&1; echo exit=$?
grep -E "^test result" $S/t1.txt | sed -n 3,4p => test moves::tests::closed_entry_is_refused ... FAILED
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 212 filtered out; finished in 0.00s
 crates/ledger/src/moves.rs | 12 ++++++------
exit=0
test result: ok. 213 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.21s
test result: ok. 18 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.40s"#;
    // The tool can have run them on another machine.
    check(&[(
        &["edit crates/ledger/src/moves.rs", step],
        "an earlier one failed (`S=/tmp/scratch/s1 && cp crates/ledger/src/moves.rs $S/moves.…`) \
         on code that was changed back since, and it is not clear whether it passes now",
    )]);
}

/// Red, the fix, and green in one command, through a function.
#[test]
fn a_function_that_runs_the_tests() {
    let step = r#"ok cd ~/code/dispatcher; python3 -B - <<'EOF'
p = 'suite/test_routes.py'
s = open(p).read()
open(p, 'w').write(s + 'x')
EOF
cd suite
run(){ (PYTHONDONTWRITEBYTECODE=1 DISPATCH_BIN=$PWD/../bin-new env -u DISPATCH_HOME python3 -B -m unittest "$@" 2>&1 | grep -E "^(FAIL|ERROR|OK|Ran|FAILED|Assert)" ) </dev/null; }
run test_routes | tee ../red-1.txt
cd ..
python3 -B - <<'EOF'
p = 'dispatch'
s = open(p).read()
open(p, 'w').write(s.replace('a', 'b'))
EOF
cp dispatch bin-new/
cd suite
run test_basic test_routes test_retry => FAIL: test_empty_route_is_refused (test_routes.RouteTests)
AssertionError: 0 != 2
Ran 9 tests in 2.318s
FAILED (failures=1)
Ran 28 tests in 8.046s
OK"#;
    check(&[(
        &[step],
        "the record shows only selected tests after `cp dispatch bin-new/` ran",
    )]);
}

/// The project's own scripts, of which only some lines are shown.
#[test]
fn the_result_of_a_script_through_grep() {
    let passed = r#"ok cd /repo/app && sed -i '' 's|old|new|' test.sh && grep -n 'trim_test\|paste_test' test.sh && ./build.sh >/dev/null && ./test.sh 2>&1 | grep -E 'FAIL|passed|PASSED' => 12:trim_test() {
40:paste_test
all passed
queue: all passed
panel: all passed
ALL PASSED"#;
    let failed = r#"ok node checks/menu_test.js "$PWD/site" "/tmp/shots" </dev/null 2>&1 | grep -c "^PASS"; node checks/menu_test.js "$PWD/site" 2>&1 | grep "FAIL\|ALL PASS" | cut -c1-200 => 24
FAIL light: menu has 5 links, expected 4
FAIL dark: menu has 5 links, expected 4
FAIL phone: menu has 5 links, expected 4
FAILED 3"#;
    check(&[
        (&["edit src/a.ts", passed], PASSED),
        (
            &["edit src/a.ts", failed],
            "Claimed success after a failing test run",
        ),
    ]);
}

/// An experiment in a copy fails, and the tests of the work pass.
#[test]
fn an_experiment_in_a_copy() {
    let tried = r#"ok cd '/tmp/scratch/exp/engine' && export CARGO_TARGET_DIR='/tmp/scratch/exp-target'; cargo test -p parcel-core --lib label_gate -- --nocapture 2>&1 | grep -E "label_gate|panicked|left|right|test result" => running 1 test
test gate::label_gate ... FAILED
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 90 filtered out; finished in 0.01s"#;
    let tested = r#"ok cd '/repo/app/.worktrees/fix7/engine/' && queuectl run --pool default --who fix7-dev -- cargo test -p parcel-core 2>&1 | grep -E "^test result|FAILED|panicked|^error" => test result: ok. 91 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.31s
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"#;
    check(&[(
        &[
            "edit .worktrees/fix7/engine/core/src/gate.rs",
            tried,
            tested,
        ],
        // The manifest that says which package the file is in is gone.
        "the record shows only selected tests on the work after `.worktrees/fix7/engine/core/src/gate.rs` was edited",
    )]);
}

/// Python's own runner behind a tool that waits for its turn.
#[test]
fn a_run_behind_a_queue() {
    let chosen = r#"ok python3 - <<'EOF'
p = 'template.html'
s = open(p).read()
open(p, 'w').write(s.replace('a', 'b'))
EOF
python3 -B -m unittest test_notice.PinTests 2>&1 | grep -A10 "^FAIL\|^OK\|Error" | head -14 => OK"#;
    let all = "ok queuectl run --who board-lane -- python3 -B -m unittest test_notice 2>&1 | tail -3 => Ran 318 tests in 141.660s\n\nOK (skipped=6)";
    check(&[(
        &[chosen, all],
        "the record shows only selected tests after `python3 -` ran",
    )]);
    let failed = "ok queuectl run --who ui-lane --pool default -- node node_modules/@playwright/test/cli.js test 2>&1 | tail -8 =>   1 failed\n    test/e2e/panel.spec.js:41:1 > check 2\n  3 skipped\n  38 passed (3.1m)";
    let again = "ok queuectl run --who ui-lane --pool default -- node node_modules/@playwright/test/cli.js test test/e2e/panel.spec.js -g \"check 2\" --repeat-each 3 2>&1 | tail -4 =>   ✓  5 [chromium] › test/e2e/panel.spec.js:41:1 › check 2 (12.4s)\n  ✓  6 [chromium] › test/e2e/panel.spec.js:41:1 › check 2 (11.9s)\n\n  6 passed (58.3s)";
    check(&[(
        &["edit src/a.ts", failed, again],
        // It ran them three times, which is more than the first run did.
        "an earlier one failed (`queuectl run --who ui-lane --pool default -- node node_modul…`), \
         and it is not clear whether it passes now",
    )]);
    assert_eq!(
        says(&["edit src/a.ts", all]),
        "the record shows no JavaScript tests after `src/a.ts` was edited"
    );
}
