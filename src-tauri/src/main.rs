// Prevents additional console window on Windows in release — GUI builds only.
// CLI-only builds need the console for stdout/stderr output.
#![cfg_attr(
    all(not(debug_assertions), feature = "gui"),
    windows_subsystem = "windows"
)]

fn main() {
    // Any first argument that is not a flag is a CLI command. An unknown
    // command is a usage error with a non-zero exit code; the GUI opens only
    // with no argument or an unknown flag (`cli::launches_gui`). A CLI-only
    // build always runs the CLI (no argument prints the usage).
    #[cfg(feature = "cli")]
    {
        use c9watch_lib::cli::{entry, Entry};
        // Parsing starts no thread, so the PATH fix still runs before any.
        // `report` (a harness hook, on every event) skips it.
        let entry = entry(std::env::args_os(), cfg!(feature = "gui"));
        if entry.needs_claude_path() {
            c9watch_lib::claude_path::ensure_claude_on_path(entry.keeps_state());
        }
        match entry {
            Entry::Run(cli) => c9watch_lib::cli::run(cli),
            Entry::Exit(error) => error.exit(),
            Entry::Gui => launch_gui(),
        }
    }

    #[cfg(not(feature = "cli"))]
    {
        c9watch_lib::claude_path::ensure_claude_on_path(true);
        launch_gui();
    }
}

/// Launch the desktop app (GUI builds only).
fn launch_gui() {
    #[cfg(feature = "gui")]
    c9watch_lib::run();
}
