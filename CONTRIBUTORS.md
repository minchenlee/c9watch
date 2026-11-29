# Contributors

Thank you to everyone who has contributed to c9watch! 🙏

## Core Contributors

- **Min-Chen Lee** ([@minchenlee](https://github.com/minchenlee)) - Creator and maintainer

## Contributors

We appreciate all contributions, big and small. Thank you to the following people who have helped make c9watch better:

### Platform Support

- **Ray Lee** ([@cynaptic](https://github.com/cynaptic)) - Added Linux support ([#2](https://github.com/minchenlee/c9watch/pull/2))

### Features

- **Ray Lee** ([@cynaptic](https://github.com/cynaptic)) - Added mobile web client support via WebSocket ([#6](https://github.com/minchenlee/c9watch/pull/6))
- **Grimmer Kang** ([@grimmerk](https://github.com/grimmerk)) - Added iTerm2 tab focusing via TTY matching ([#5](https://github.com/minchenlee/c9watch/pull/5))
- **Grimmer Kang** ([@grimmerk](https://github.com/grimmerk)) - Show iTerm2 tab title as hint when renaming session ([#9](https://github.com/minchenlee/c9watch/pull/9))
- **Stanimir** ([@stanimir93](https://github.com/stanimir93)) - Added JetBrains IDE support for open session ([#26](https://github.com/minchenlee/c9watch/pull/26))
- **Grimmer Kang** ([@grimmerk](https://github.com/grimmerk)) - Restore thinking toggle in conversation preview ([#45](https://github.com/minchenlee/c9watch/pull/45))
- **Grimmer Kang** ([@grimmerk](https://github.com/grimmerk)) - Restore minimized terminal windows on Open click ([#49](https://github.com/minchenlee/c9watch/pull/49))
- **Grimmer Kang** ([@grimmerk](https://github.com/grimmerk)) - Add list item numbers to history session rows ([#50](https://github.com/minchenlee/c9watch/pull/50))
- **Grimmer Kang** ([@grimmerk](https://github.com/grimmerk)) - Multi-word AND search in history ([#51](https://github.com/minchenlee/c9watch/pull/51))
- **Grimmer Kang** ([@grimmerk](https://github.com/grimmerk)) - Custom title and ACTIVE badge in history ([#52](https://github.com/minchenlee/c9watch/pull/52))
- **Jeff Carey** ([@jeff-carey](https://github.com/jeff-carey)) - Added exact Terminal.app window and tab focusing via TTY matching ([#109](https://github.com/minchenlee/c9watch/pull/109))
- **Mamed** ([@mamedium](https://github.com/mamedium)) - Added exact Supacode tab and surface focusing when opening a session ([#114](https://github.com/minchenlee/c9watch/pull/114))
- **Jamie Goodfellow** ([@boogle42](https://github.com/boogle42)) - Show background and entrypoint badges on session cards ([#134](https://github.com/minchenlee/c9watch/pull/134))
- **Jamie Goodfellow** ([@boogle42](https://github.com/boogle42)) - Added an opt-in Claude Code hook bridge and fixed false Needs Attention from sub-agents ([#136](https://github.com/minchenlee/c9watch/pull/136))
- **Jamie Goodfellow** ([@boogle42](https://github.com/boogle42)) - Show an elapsed-window marker under usage meters ([#140](https://github.com/minchenlee/c9watch/pull/140))

### Performance

- **Grimmer Kang** ([@grimmerk](https://github.com/grimmerk)) - Reduce CPU usage by optimizing sysinfo process scanning ([#14](https://github.com/minchenlee/c9watch/pull/14))
- **Grimmer Kang** ([@grimmerk](https://github.com/grimmerk)) - Sliding window rendering for large conversations ([#53](https://github.com/minchenlee/c9watch/pull/53))
- **Jamie Goodfellow** ([@boogle42](https://github.com/boogle42)) - Cache subagent detection and message counts so old sessions are not re-parsed every poll ([#133](https://github.com/minchenlee/c9watch/pull/133))
- **Jamie Goodfellow** ([@boogle42](https://github.com/boogle42)) - Cut dashboard and idle energy use: fewer CLI spawns, no updates for hidden windows, lighter status-bar animation ([#138](https://github.com/minchenlee/c9watch/pull/138))
- **Benjamin Dupin** ([@bnjdpn](https://github.com/bnjdpn)) - Stop the desktop webview from retaining an animation on every refresh ([#251](https://github.com/minchenlee/c9watch/pull/251))

### UI/UX

- **Max Harris** ([@maxyharr](https://github.com/maxyharr)) - Draggable title bar and mobile responsive styling ([#58](https://github.com/minchenlee/c9watch/pull/58))
- **Grimmer Kang** ([@grimmerk](https://github.com/grimmerk)) - Remove forced uppercase on session titles ([#67](https://github.com/minchenlee/c9watch/pull/67))
- **Grimmer Kang** ([@grimmerk](https://github.com/grimmerk)) - Sort history by last activity instead of creation time ([#68](https://github.com/minchenlee/c9watch/pull/68))

### Bug Fixes

- **josh.dev** ([@josh-dev-cho](https://github.com/josh-dev-cho)) - Fix dot character in path encoding for session matching ([#57](https://github.com/minchenlee/c9watch/pull/57))
- **Vladan** ([@vladan-me](https://github.com/vladan-me)) - Focus existing JetBrains window instead of opening new one ([#69](https://github.com/minchenlee/c9watch/pull/69))
- **Alex Jones-Wolsey** ([@ajonesw](https://github.com/ajonesw)) - Detect claude processes by cmd args on macOS ([#77](https://github.com/minchenlee/c9watch/pull/77))
- **Jamie Goodfellow** ([@boogle42](https://github.com/boogle42)) - Drop dead pids from `claude agents --json` before status inference ([#132](https://github.com/minchenlee/c9watch/pull/132))
- **Jamie Goodfellow** ([@boogle42](https://github.com/boogle42)) - Find `claude` outside the launchd PATH and stop matching Claude Desktop helpers ([#139](https://github.com/minchenlee/c9watch/pull/139))
- **Alex Popescu** ([@pax](https://github.com/pax)) - Fix the web dashboard getSessions reply ([#162](https://github.com/minchenlee/c9watch/pull/162))
- **Mohammad Adineh** ([@Adineh55](https://github.com/Adineh55)) - Show running Agent SDK programs that write a transcript ([#257](https://github.com/minchenlee/c9watch/pull/257))

---

## How to Get Listed

Make a meaningful contribution to the project! This includes:
- Code contributions (features, bug fixes, refactoring)
- Documentation improvements
- Bug reports with detailed reproduction steps
- Design contributions
- Testing and platform validation

See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines on how to contribute.

---

*This list is manually maintained. If we missed you, please let us know!*
