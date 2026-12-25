# Classic visual harness

This suite proves that Classic stays pixel-identical. It is the M-c0 gate of the core-public plan.

## What it does

- Playwright renders the built Svelte frontend in WebKit. It runs headless only.
- No Tauri runs. `@tauri-apps/api/mocks` answers the app's Tauri commands. Session fixtures enter through the real shared data layer.
- The answers come from recorded fixtures in `classic/fixtures/index.ts`. Demo mode uses the fixture transport in `src/lib/data/demo.ts`.
- The page clock is fixed at 2026-03-10 15:30 UTC. It stays paused, so app timers do not fire.
- CSS animations and transitions are off. A test-only init script adds this style. App code is unchanged.
- The tests wait for every bundled font in `static/fonts`.
- Each screenshot allows 0 changed pixels.
- A test fails when the app calls a command that has no fixture.

## Files

- `playwright.config.ts`: WebKit, viewport, clock zone, and the `vite build` + `vite preview` server.
- `harness/ipc-mock.ts`: the init script with `mockIPC`. It is bundled before the run.
- `harness/classic.ts`: open a page, settle it, take a screenshot.
- `classic/*.spec.ts`: one test per screen and state.
- `classic/__screenshots__/`: the baselines. Only CI makes them.

## Pictures for the README and the website

`site/` is not part of the suite. It makes the pictures in `docs/screenshots`
and `website/public/screenshots` from the same build and made-up data. Run it
when the interface changes, before a release:

```sh
npm ci --prefix website            # sharp, once
npx vite build
node tests/visual/site/shots.mjs   # all pictures, or name some of them
node tests/visual/site/demo.mjs    # demo.mp4 and demo.gif; needs ffmpeg
```

## Run it

```sh
npm run test:visual          # compare with the baselines
npm run test:visual:update   # write new snapshots
```

The first run needs WebKit: `npx playwright install webkit`.

## Baselines

- Never commit a baseline that you made on your machine. Fonts and WebKit builds differ between machines.
- The CI job `visual-classic` runs on `macos-15`. Playwright is pinned exactly, so WebKit is pinned too.
- With no baselines, the job makes them, runs the suite a second time against them, and uploads the artifact `classic-baseline`.
- The owner checks the images. Then a PR adds them to `classic/__screenshots__/` and deletes that path from `tests/visual/.gitignore`.

The committed 39 PNGs came from `visual-classic`, main run `41216712918`
at `14a548a`. They were copied unchanged, with matching SHA-256 digests.
The owner still needs to eyeball the supplied images and the real WKWebView app.

### Tests whose baseline is not committed yet

Two tests have no committed baseline yet: `monitor.spec.ts` › `activity
summary` (the expanded card with the Activity panel, `overlay-activity.png`)
and › `tool rows show duration, failure and changed files from the activity`
(`overlay-activity-tool-rows.png`). Both use `snapOrSkipWithoutBaseline` in
`harness/classic.ts`.

- A comparing run (`npm run test:visual`, the `visual-classic` job) checks the
  content, then skips the screenshot. The list reporter shows the test
  as skipped with the reason, and on CI the log has a `::warning::` line. The
  job stays green.
- A run that may write snapshots (`--update-snapshots=missing`, `changed` or
  `all`) writes the PNG.
- Once the PNG is committed, every run compares it like every other screen.

To add the baseline:

1. Run the workflow **Visual baseline** (`.github/workflows/visual-baseline.yml`,
   Actions → Visual baseline → Run workflow, or
   `gh workflow run visual-baseline.yml --ref <branch>`) on the branch that
   holds the test. GitHub offers a manual workflow only once its file is on
   the default branch; until then, run it after this file reaches `main`. It runs on the
   `visual-classic` runner image with `--update-snapshots=missing`: it writes
   only the missing PNGs, compares the committed ones, commits nothing, and
   uploads the new PNGs as the artifact `classic-new-baselines`.
2. Download that artifact and look at each image.
3. Commit the approved PNGs to `classic/__screenshots__/` in a PR.

The Timeline screens (`timeline.spec.ts`: `overlay-timeline.png`,
`overlay-timeline-inspect.png`, `overlay-timeline-rich.png`) and
`tabs.spec.ts` › `history tab` › `transcript removed` (`history-gone.png`,
`history-gone-overlay.png`) used to be in this list too. Their baselines were
committed from Visual baseline run `47504252480` at `c004a2c`, so they are
compared now.

## Make the job blocking

- With baselines in the repo, any changed pixel fails the job.
- To block merges, add `visual-classic` to the required status checks of `main`.

## Local stability check

Run the suite twice into two temporary folders. Then compare the folders.

```sh
C9_VISUAL_SNAPSHOT_DIR=/tmp/a npm run test:visual:update
C9_VISUAL_SNAPSHOT_DIR=/tmp/b npm run test:visual:update
C9_VISUAL_SNAPSHOT_DIR=/tmp/a npm run test:visual   # 0 changed pixels expected
```

## Add a screen

1. Add the fixture data to `classic/fixtures/index.ts`. Use fixed times relative to `FIXED_NOW`.
2. Add the command to `harness/ipc-mock.ts` if it is new.
3. Add a test that calls `openClassic`, then `snap`.
