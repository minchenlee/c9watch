//! Which clock an import may prune by.
//!
//! Pruning deletes rows that may be the only copy left (their transcript is
//! gone), so scheduled pruning must not delete rows because the clock was
//! wrong for a while. The index keeps a trusted clock, the *anchor*
//! (`clock_anchor_ms` in `meta`), apart from `last_import_ms`, which is only
//! shown. A pass is *plausible* when an anchor exists and
//! `anchor <= now <= anchor + CLOCK_STEP_MS`: it moves the anchor to `now`
//! and may prune. Any other pass (no anchor in an index that has rows, an
//! unreadable anchor, a clock before the anchor or more than
//! `CLOCK_STEP_MS` after it) prunes nothing and leaves the anchor alone. It
//! records a *candidate* clock instead (`clock_candidate_first_ms`,
//! `clock_candidate_last_ms`), extended by each implausible pass that is
//! consistent with it (`last <= now <= last + CLOCK_STEP_MS`) and restarted
//! by any other. Once a candidate has run for `CLOCK_ADOPT_MS`, the pass
//! adopts it (anchor = now, candidate cleared) without pruning; pruning
//! resumes on the next plausible pass. A plausible pass clears the
//! candidate, so a clock that goes back and forth never gets adopted.
//!
//! The 30-day step and the 7-day adoption are choices (see
//! `docs/roadmap-2026-12-decisions.md`, M14), not limits of the design.

/// The largest forward step from the anchor at which a pass is plausible.
pub const CLOCK_STEP_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// How long an implausible clock must stay consistent before it is adopted.
pub const CLOCK_ADOPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The stored anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Missing,
    /// A value is stored but is not a number.
    Unreadable,
    At(i64),
}

/// What `meta` holds about the clock before a pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockMeta {
    pub anchor: Anchor,
    /// `(first, last)`; `None` when missing or unreadable.
    pub candidate: Option<(i64, i64)>,
    /// Whether the index has any session row.
    pub has_rows: bool,
}

/// The decision for one pass and what to write back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockStep {
    /// Whether this pass may prune (and clamp record times to `now`).
    pub plausible: bool,
    /// The anchor to store, `None` to leave it as it is.
    pub new_anchor: Option<i64>,
    /// The candidate to store: `None` clears it.
    pub new_candidate: Option<(i64, i64)>,
    /// The trusted clock before this pass, if one was readable.
    pub previous_anchor: Option<i64>,
}

/// The pure rule; [`super::LocalIndex::advance_prune_clock`] reads and
/// writes `meta` around it in one transaction.
pub fn step(meta: ClockMeta, now_ms: i64) -> ClockStep {
    let previous_anchor = match meta.anchor {
        Anchor::At(anchor) => Some(anchor),
        _ => None,
    };
    let plausible = match meta.anchor {
        Anchor::At(anchor) => anchor <= now_ms && now_ms - anchor <= CLOCK_STEP_MS,
        // The very first pass: nothing is stored, so nothing can be pruned
        // by a wrong clock. An index with rows but no anchor comes from an
        // earlier build and goes through the candidate path.
        Anchor::Missing => !meta.has_rows,
        Anchor::Unreadable => false,
    };
    if plausible {
        return ClockStep {
            plausible: true,
            new_anchor: Some(now_ms),
            new_candidate: None,
            previous_anchor,
        };
    }
    let candidate = match meta.candidate {
        Some((first, last)) if last <= now_ms && now_ms - last <= CLOCK_STEP_MS => (first, now_ms),
        _ => (now_ms, now_ms),
    };
    if candidate.1 - candidate.0 >= CLOCK_ADOPT_MS {
        ClockStep {
            plausible: false,
            new_anchor: Some(now_ms),
            new_candidate: None,
            previous_anchor,
        }
    } else {
        ClockStep {
            plausible: false,
            new_anchor: None,
            new_candidate: Some(candidate),
            previous_anchor,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_780_272_000_000;
    const HOUR: i64 = 60 * 60 * 1000;
    const DAY: i64 = 24 * HOUR;

    /// Runs passes through `step`, keeping `meta` as the store would.
    struct Sim {
        meta: ClockMeta,
    }

    impl Sim {
        fn new(anchor: Anchor, has_rows: bool) -> Self {
            Self {
                meta: ClockMeta {
                    anchor,
                    candidate: None,
                    has_rows,
                },
            }
        }

        fn pass(&mut self, now: i64) -> bool {
            let step = step(self.meta, now);
            if let Some(anchor) = step.new_anchor {
                self.meta.anchor = Anchor::At(anchor);
            }
            self.meta.candidate = step.new_candidate;
            self.meta.has_rows = true;
            step.plausible
        }
    }

    #[test]
    fn the_first_pass_of_an_empty_index_sets_the_anchor() {
        let mut sim = Sim::new(Anchor::Missing, false);
        assert!(sim.pass(T));
        assert_eq!(sim.meta.anchor, Anchor::At(T));
        assert!(sim.pass(T + 3 * HOUR));
    }

    #[test]
    fn the_plausible_window_is_inclusive() {
        let meta = ClockMeta {
            anchor: Anchor::At(T),
            candidate: None,
            has_rows: true,
        };
        assert!(step(meta, T).plausible);
        assert!(step(meta, T + CLOCK_STEP_MS).plausible);
        assert!(!step(meta, T + CLOCK_STEP_MS + 1).plausible);
        assert!(!step(meta, T - 1).plausible);
    }

    #[test]
    fn ten_wrong_clock_passes_in_a_row_prune_nothing() {
        let mut sim = Sim::new(Anchor::Missing, false);
        assert!(sim.pass(T));
        let future = T + 2 * 365 * DAY;
        for i in 0..10 {
            assert!(!sim.pass(future + i * 3 * HOUR), "pass {i}");
        }
        assert_eq!(sim.meta.anchor, Anchor::At(T), "anchor moved");
        // Back to the right time: plausible again, candidate dropped.
        assert!(sim.pass(T + DAY));
        assert_eq!(sim.meta.candidate, None);
    }

    #[test]
    fn a_clock_that_moved_for_good_is_adopted_after_seven_days() {
        let mut sim = Sim::new(Anchor::Missing, false);
        assert!(sim.pass(T));
        let moved = T + 400 * DAY;
        let mut now = moved;
        while now - moved < CLOCK_ADOPT_MS {
            assert!(!sim.pass(now));
            assert_eq!(sim.meta.anchor, Anchor::At(T));
            now += 3 * HOUR;
        }
        // This pass adopts but does not prune.
        assert!(!sim.pass(now));
        assert_eq!(sim.meta.anchor, Anchor::At(now));
        assert!(sim.pass(now + 3 * HOUR));
    }

    #[test]
    fn a_clock_going_back_and_forth_never_prunes_by_the_wrong_side() {
        let mut sim = Sim::new(Anchor::Missing, false);
        assert!(sim.pass(T));
        let mut real = T;
        for _ in 0..200 {
            real += 3 * HOUR;
            assert!(!sim.pass(real + 5 * 365 * DAY), "the future side pruned");
            real += 3 * HOUR;
            assert!(sim.pass(real));
        }
        assert_eq!(sim.meta.anchor, Anchor::At(real));
    }

    #[test]
    fn a_reset_to_the_past_never_prunes() {
        let mut sim = Sim::new(Anchor::Missing, false);
        assert!(sim.pass(T));
        for i in 0..5 {
            assert!(!sim.pass(DAY + i * 3 * HOUR));
        }
        assert_eq!(sim.meta.anchor, Anchor::At(T));
        assert!(sim.pass(T + 3 * HOUR));
    }

    #[test]
    fn a_machine_off_for_sixty_days_prunes_after_the_candidate_period() {
        let mut sim = Sim::new(Anchor::Missing, false);
        assert!(sim.pass(T));
        let back = T + 60 * DAY;
        assert!(!sim.pass(back));
        assert!(!sim.pass(back + 3 * DAY));
        assert!(!sim.pass(back + 7 * DAY), "adopting pass");
        assert_eq!(sim.meta.anchor, Anchor::At(back + 7 * DAY));
        assert!(sim.pass(back + 7 * DAY + 3 * HOUR));
    }

    #[test]
    fn a_gap_in_the_candidate_restarts_it() {
        let mut sim = Sim::new(Anchor::At(T), true);
        let moved = T + 100 * DAY;
        assert!(!sim.pass(moved));
        // More than 30 days after the candidate's last pass: restart.
        assert!(!sim.pass(moved + 40 * DAY));
        assert_eq!(
            sim.meta.candidate,
            Some((moved + 40 * DAY, moved + 40 * DAY))
        );
        // Backwards from the candidate: restart too.
        assert!(!sim.pass(moved + 39 * DAY));
        assert_eq!(
            sim.meta.candidate,
            Some((moved + 39 * DAY, moved + 39 * DAY))
        );
    }

    #[test]
    fn an_unreadable_or_missing_anchor_with_rows_goes_through_the_candidate() {
        for anchor in [Anchor::Unreadable, Anchor::Missing] {
            let mut sim = Sim::new(anchor, true);
            assert!(!sim.pass(T), "{anchor:?}");
            assert!(!sim.pass(T + 3 * DAY), "{anchor:?}");
            assert_eq!(sim.meta.anchor, anchor, "moved before adoption");
            assert!(!sim.pass(T + 7 * DAY), "{anchor:?}: adopting pass");
            assert_eq!(sim.meta.anchor, Anchor::At(T + 7 * DAY));
            assert!(sim.pass(T + 7 * DAY + HOUR));
        }
    }
}
