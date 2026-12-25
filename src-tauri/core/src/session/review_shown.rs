//! What the commands of a session show of the files that they changed: to
//! tell those that changed on disk while it ran and that its record does not
//! show, see [`super::review::SessionReview::files`].

use super::shell_edits::Does;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The call id of a command that the code of a `REPL` call of Claude Code
/// runs. Its record has the time when that code ended.
const FROM_CODE: &str = "repl_";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShownChanges {
    /// The files and folders that a command wrote.
    paths: Vec<PathBuf>,
    /// When a command ran that can have changed others (milliseconds): from,
    /// and to. In the order of their start, and apart from each other.
    times: Vec<(i64, i64)>,
}

impl ShownChanges {
    /// Adds what a command did that ran from `start` to `end`.
    pub(super) fn add(&mut self, does: &Does, (start, end): (i64, i64)) {
        match does {
            Does::Write(paths) | Does::Edit(paths) | Does::Empty(paths) if !paths.is_empty() => {
                self.paths.extend(paths.iter().cloned());
            }
            Does::Copy { to, .. } | Does::Move { to, .. } => self.paths.push(to.clone()),
            Does::Push | Does::DropBranches(_) => {}
            _ => self.times.push((start, end)),
        }
    }

    /// Puts together what is the same.
    pub(super) fn sorted(mut self) -> Self {
        self.paths.sort();
        self.paths.dedup();
        self.times.sort_unstable();
        self.times.dedup_by(|next, last| {
            let is_one = next.0 <= last.1;
            if is_one {
                last.1 = last.1.max(next.1);
            }
            is_one
        });
        self
    }

    /// Whether a command shows the change of the file at `path`, which was
    /// last changed `at`.
    pub(super) fn explains(&self, path: &Path, at: i64) -> bool {
        // The start is when the call was written, and what a command wrote
        // can get to the disk after its end.
        const SLACK_MS: i64 = 2000;
        let is_then = |(start, end): &(i64, i64)| {
            at >= start.saturating_sub(SLACK_MS) && at <= end.saturating_add(SLACK_MS)
        };
        self.times.iter().any(is_then) || self.paths.iter().any(|of| path.starts_with(of))
    }
}

/// Whether the command with this call id is one that code started.
pub(super) fn is_from_code(call_id: Option<&str>) -> bool {
    call_id.is_some_and(|id| id.starts_with(FROM_CODE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_shows_what_it_wrote_and_when_it_ran() {
        let mut shown = ShownChanges::default();
        let path = |path: &str| PathBuf::from(path);
        shown.add(&Does::Write(vec![path("/app/docs/tour.gif")]), (0, 1));
        shown.add(
            &Does::Copy {
                paths: vec![path("/app/a")],
                to: path("/app/b"),
            },
            (0, 1),
        );
        shown.add(&Does::MayEdit, (50_000, 60_000));
        shown.add(&Does::Edit(Vec::new()), (20_000, 30_000));
        shown.add(&Does::MayEdit, (25_000, 40_000));
        let shown = shown.sorted();
        assert_eq!(shown.times, [(20_000, 40_000), (50_000, 60_000)]);
        for (file, at, expected) in [
            ("/app/docs/tour.gif", 90_000, true),
            ("/app/b/c.ts", 90_000, true),
            ("/app/c.ts", 90_000, false),
            ("/app/c.ts", 35_000, true),
            ("/app/c.ts", 19_000, true),
            ("/app/c.ts", 45_000, false),
        ] {
            assert_eq!(shown.explains(Path::new(file), at), expected, "{file} {at}");
        }
    }
}
