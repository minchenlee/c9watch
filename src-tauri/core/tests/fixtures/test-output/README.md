# What test runners and checks print

Recorded in December 2026 on Linux: small sample projects with passing,
failing, skipped and broken tests, run with the then current release of each
tool. One file per tool; each run starts with

```
######## exit <status>[, no test ran]: <command>
```

The sample folder is written as `/work`, the home folder as `/home/dev`. Long
stack traces are cut with `[...]`, and Maven's download lines are left out.

`session/review_runs_tests.rs` reads every recording as `tail`, `head`, `grep`
and a cut record would leave it, and checks that the result is never the
opposite of what the exit status said. `not-started.txt` holds runs that never
reached a test: a missing tool, script or file.

To add a tool, record a passing and a failing run with a non-terminal stdout
(`<command> > out.txt 2>&1`), as agents do. Swift, Xcode and Cypress have no
recording; their summary lines come from their source.
