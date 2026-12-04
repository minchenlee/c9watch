//! Which clock an import may prune by, and how far.
//!
//! Pruning deletes rows that may be the only copy left (their transcript is
//! gone), so scheduled pruning must not delete rows because the clock was
//! wrong for a while. Every rule here measures the machine's clock, the
//! only clock there is: none of them can tell real time from a clock that
//! is wrong in a consistent way. What they bound is how fast pruning may
//! follow the clock.
//!
//! The index keeps a trusted time, the *anchor* (`clock_anchor_ms` in
//! `meta`), apart from `last_import_ms`, which is only shown. A pass is
//! *plausible* when an anchor exists and
//! `anchor <= now <= anchor + CLOCK_STEP_MS` (judged against the anchor as
//! stored). A plausible pass prunes at the *effective time*
//! `min(now, anchor + PRUNE_ADVANCE_MS)` and moves the anchor to it, so
//! pruning moves at most `PRUNE_ADVANCE_MS` per pass, however far the clock
//! jumped. Any other pass (no anchor in an index that has rows, an
//! unreadable or out-of-range anchor, a clock before the anchor or more
//! than `CLOCK_STEP_MS` after it) prunes nothing and leaves the anchor
//! alone.
//!
//! A pass that does not prune at its own clock (an implausible pass, or a
//! plausible one held back by the advance limit) records a *candidate*
//! clock (`clock_candidate_first_ms`, `clock_candidate_last_ms`,
//! `clock_candidate_passes`), extended by each such pass consistent with it
//! (`last <= now <= last + CLOCK_STEP_MS`) and restarted by any other. A
//! candidate that has run for `CLOCK_ADOPT_MS` on its own clock over at
//! least `CLOCK_ADOPT_PASSES` passes is adopted: the anchor becomes `now`.
//! An implausible adopting pass prunes nothing; a plausible one prunes at
//! its effective time as usual. A pass that prunes at its own clock clears
//! the candidate, so a clock that goes back and forth never gets adopted.
//!
//! Convergence: a correct clock with passes at most `CLOCK_STEP_MS` apart
//! always catches up. Passes at most `PRUNE_ADVANCE_MS` apart are never
//! held back; sparser passes are held back, feed the candidate and are
//! adopted within `CLOCK_ADOPT_PASSES` passes (once the candidate spans
//! `CLOCK_ADOPT_MS`). Passes always more than `CLOCK_STEP_MS` apart never
//! prune: the safe side.
//!
//! Stored times outside `0..=MAX_SANE_MS` are treated as unreadable: an
//! anchor is never trusted, a candidate is restarted. Arithmetic is
//! checked, so no stored value can overflow.
//!
//! The numbers are choices (see `docs/roadmap-2026-12-decisions.md`, M14),
//! not limits of the design.

/// The largest forward step from the anchor at which a pass is plausible,
/// and between two passes of a candidate.
pub const CLOCK_STEP_MS: i64 = 30 * DAY_MS;

/// How far one pass may move the pruning time forward.
pub const PRUNE_ADVANCE_MS: i64 = 2 * DAY_MS;

/// How long, on its own clock, a candidate must run before it is adopted.
pub const CLOCK_ADOPT_MS: i64 = 7 * DAY_MS;

/// How many consistent passes a candidate needs before it is adopted.
pub const CLOCK_ADOPT_PASSES: u32 = 5;

/// The last millisecond of the year 9999: later stored times are not
/// readable times.
pub const MAX_SANE_MS: i64 = 253_402_300_799_999;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Whether `ms` is a time this rule can use.
pub fn is_sane_ms(ms: i64) -> bool {
    (0..=MAX_SANE_MS).contains(&ms)
}

/// The stored anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Missing,
    /// A value is stored but is not a usable time (not a number, or out of
    /// `0..=MAX_SANE_MS`).
    Unreadable,
    At(i64),
}

impl Anchor {
    /// `At` with an out-of-range time is `Unreadable`.
    fn sanitized(self) -> Self {
        match self {
            Self::At(ms) if !is_sane_ms(ms) => Self::Unreadable,
            other => other,
        }
    }
}

/// A candidate clock: the first and last time of its passes, and how many
/// passes it has had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub first: i64,
    pub last: i64,
    pub passes: u32,
}

impl Candidate {
    fn start(now_ms: i64) -> Self {
        Self {
            first: now_ms,
            last: now_ms,
            passes: 1,
        }
    }

    /// Usable as stored: times in range, in order, at least one pass.
    fn is_valid(&self) -> bool {
        is_sane_ms(self.first)
            && is_sane_ms(self.last)
            && self.first <= self.last
            && self.passes > 0
    }

    /// The stored candidate extended by a pass at `now_ms`, or a new one
    /// when the pass is not consistent with it (or it is not usable).
    fn extended(stored: Option<Self>, now_ms: i64) -> Self {
        match stored.filter(Self::is_valid) {
            Some(candidate)
                if candidate.last <= now_ms
                    && now_ms
                        .checked_sub(candidate.last)
                        .is_some_and(|step| step <= CLOCK_STEP_MS) =>
            {
                Self {
                    first: candidate.first,
                    last: now_ms,
                    passes: candidate.passes.saturating_add(1),
                }
            }
            _ => Self::start(now_ms),
        }
    }

    fn adoptable(&self) -> bool {
        self.passes >= CLOCK_ADOPT_PASSES
            && self
                .last
                .checked_sub(self.first)
                .is_some_and(|span| span >= CLOCK_ADOPT_MS)
    }
}

/// What `meta` holds about the clock before a pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockMeta {
    pub anchor: Anchor,
    /// `None` when missing or unreadable.
    pub candidate: Option<Candidate>,
    /// Whether the index has any session row.
    pub has_rows: bool,
}

/// The decision for one pass and what to write back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockStep {
    /// Whether this pass may prune (and clamp record times to `now`).
    pub plausible: bool,
    /// The time this pass prunes at: `Some` exactly when `plausible`, never
    /// later than `now` nor more than [`PRUNE_ADVANCE_MS`] after the
    /// previous anchor.
    pub prune_at: Option<i64>,
    /// The anchor to store, `None` to leave it as it is.
    pub new_anchor: Option<i64>,
    /// The candidate to store: `None` clears it.
    pub new_candidate: Option<Candidate>,
    /// The trusted clock before this pass, if one was readable and in range.
    pub previous_anchor: Option<i64>,
}

/// The pure rule; [`super::LocalIndex::advance_prune_clock`] reads and
/// writes `meta` around it in one transaction.
pub fn step(meta: ClockMeta, now_ms: i64) -> ClockStep {
    let anchor = meta.anchor.sanitized();
    let previous_anchor = match anchor {
        Anchor::At(anchor) => Some(anchor),
        _ => None,
    };
    if !is_sane_ms(now_ms) {
        // A clock before 1970 or past the year 9999 decides nothing.
        return ClockStep {
            plausible: false,
            prune_at: None,
            new_anchor: None,
            new_candidate: meta.candidate.filter(Candidate::is_valid),
            previous_anchor,
        };
    }
    let prune_at = match anchor {
        Anchor::At(anchor) => (anchor <= now_ms
            && now_ms
                .checked_sub(anchor)
                .is_some_and(|step| step <= CLOCK_STEP_MS))
        .then(|| now_ms.min(anchor.saturating_add(PRUNE_ADVANCE_MS))),
        // The very first pass: nothing is stored, so nothing can be pruned
        // by a wrong clock. An index with rows but no anchor comes from an
        // earlier build and goes through the candidate path.
        Anchor::Missing => (!meta.has_rows).then_some(now_ms),
        Anchor::Unreadable => None,
    };
    if prune_at == Some(now_ms) {
        return ClockStep {
            plausible: true,
            prune_at,
            new_anchor: Some(now_ms),
            new_candidate: None,
            previous_anchor,
        };
    }
    // Held back by the advance limit, or implausible: this clock is a
    // candidate.
    let candidate = Candidate::extended(meta.candidate, now_ms);
    let (new_anchor, new_candidate) = if candidate.adoptable() {
        (Some(now_ms), None)
    } else {
        (prune_at, Some(candidate))
    };
    ClockStep {
        plausible: prune_at.is_some(),
        prune_at,
        new_anchor,
        new_candidate,
        previous_anchor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_780_272_000_000;
    const MINUTE: i64 = 60 * 1000;
    const HOUR: i64 = 60 * MINUTE;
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

        fn anchored(at: i64) -> Self {
            Self::new(Anchor::At(at), true)
        }

        /// The time this pass prunes at, if it prunes.
        fn pass(&mut self, now: i64) -> Option<i64> {
            let step = step(self.meta, now);
            assert_eq!(step.plausible, step.prune_at.is_some());
            if let Some(anchor) = step.new_anchor {
                self.meta.anchor = Anchor::At(anchor);
            }
            self.meta.candidate = step.new_candidate;
            self.meta.has_rows = true;
            step.prune_at
        }
    }

    #[test]
    fn the_first_pass_of_an_empty_index_sets_the_anchor() {
        let mut sim = Sim::new(Anchor::Missing, false);
        assert_eq!(sim.pass(T), Some(T));
        assert_eq!(sim.meta.anchor, Anchor::At(T));
        assert_eq!(sim.pass(T + 3 * HOUR), Some(T + 3 * HOUR));
    }

    #[test]
    fn the_plausible_window_is_inclusive_and_judged_against_the_stored_anchor() {
        let meta = ClockMeta {
            anchor: Anchor::At(T),
            candidate: None,
            has_rows: true,
        };
        assert!(step(meta, T).plausible);
        let edge = step(meta, T + CLOCK_STEP_MS);
        assert!(edge.plausible);
        assert_eq!(edge.prune_at, Some(T + PRUNE_ADVANCE_MS));
        assert!(!step(meta, T + CLOCK_STEP_MS + 1).plausible);
        assert!(!step(meta, T - 1).plausible);
    }

    #[test]
    fn ten_wrong_clock_passes_in_a_row_prune_nothing() {
        let mut sim = Sim::new(Anchor::Missing, false);
        assert!(sim.pass(T).is_some());
        let future = T + 2 * 365 * DAY;
        for i in 0..10 {
            assert_eq!(sim.pass(future + i * 3 * HOUR), None, "pass {i}");
        }
        assert_eq!(sim.meta.anchor, Anchor::At(T), "anchor moved");
        // Back to the right time: plausible again, candidate dropped.
        assert_eq!(sim.pass(T + DAY), Some(T + DAY));
        assert_eq!(sim.meta.candidate, None);
    }

    /// Review finding 1: an anchor or candidate of `i64::MIN` overflowed
    /// (a panic in debug builds, a wrapped and trusted anchor in release).
    #[test]
    fn extreme_stored_times_are_unreadable_and_never_overflow() {
        for bad in [i64::MIN, -1, MAX_SANE_MS + 1, i64::MAX] {
            let meta = ClockMeta {
                anchor: Anchor::At(bad),
                candidate: None,
                has_rows: true,
            };
            let step = step(meta, T);
            assert!(!step.plausible, "{bad}");
            assert_eq!(step.previous_anchor, None, "{bad}: trusted");
            assert_eq!(step.new_anchor, None, "{bad}");
            for candidate in [
                Candidate {
                    first: bad,
                    last: T,
                    passes: 9,
                },
                Candidate {
                    first: T - 30 * DAY,
                    last: bad,
                    passes: 9,
                },
            ] {
                let meta = ClockMeta {
                    anchor: Anchor::At(bad),
                    candidate: Some(candidate),
                    has_rows: true,
                };
                let step = super::step(meta, T + 1);
                assert!(!step.plausible, "{bad}");
                assert_eq!(step.new_anchor, None, "{bad}: adopted a broken candidate");
                assert_eq!(step.new_candidate, Some(Candidate::start(T + 1)));
            }
        }
        // A clock outside the range decides nothing.
        let mut sim = Sim::anchored(T);
        for now in [i64::MIN, -1, i64::MAX] {
            assert_eq!(sim.pass(now), None);
            assert_eq!(sim.meta.anchor, Anchor::At(T));
        }
    }

    /// An out-of-range anchor is replaced through the normal adoption.
    #[test]
    fn an_out_of_range_anchor_is_replaced_by_adoption() {
        let mut sim = Sim::anchored(i64::MIN);
        let mut now = T;
        let mut passes = 0;
        while sim.meta.anchor == Anchor::At(i64::MIN) {
            assert_eq!(sim.pass(now), None);
            passes += 1;
            now += DAY;
        }
        assert_eq!(passes, 8, "adopted on day 7, the 8th daily pass");
        assert_eq!(sim.meta.anchor, Anchor::At(T + 7 * DAY));
        assert_eq!(sim.pass(T + 8 * DAY), Some(T + 8 * DAY));
    }

    /// Review sequence: the clock jumps +1 year, +1 year + 7 days, then 10
    /// minutes later. Before, the third pass pruned (adopted on the second,
    /// seven days "on the clock").
    #[test]
    fn adoption_needs_five_passes_as_well_as_seven_days() {
        let mut sim = Sim::anchored(T);
        let jump = T + 365 * DAY;
        for now in [jump, jump + 7 * DAY, jump + 7 * DAY + 10 * MINUTE] {
            assert_eq!(sim.pass(now), None);
            assert_eq!(sim.meta.anchor, Anchor::At(T));
        }
        // Two more consistent passes: adopted on the fifth, not pruning.
        assert_eq!(sim.pass(jump + 7 * DAY + 20 * MINUTE), None);
        assert_eq!(sim.meta.anchor, Anchor::At(T));
        assert_eq!(sim.pass(jump + 7 * DAY + 30 * MINUTE), None);
        assert_eq!(sim.meta.anchor, Anchor::At(jump + 7 * DAY + 30 * MINUTE));
        let next = jump + 7 * DAY + 40 * MINUTE;
        assert_eq!(sim.pass(next), Some(next));
    }

    /// Review sequence: chained jumps of 29 days, minutes apart. Before,
    /// every jump was plausible and moved pruning 29 days. Now no pass
    /// prunes more than 2 days past the anchor, and the clock is adopted
    /// only on the fifth consistent pass.
    #[test]
    fn chained_29_day_jumps_move_pruning_two_days_a_pass() {
        let mut sim = Sim::anchored(T);
        let mut now = T;
        let mut adopted_at = None;
        for i in 1..=12 {
            now += 29 * DAY + 5 * MINUTE;
            let Anchor::At(before) = sim.meta.anchor else {
                panic!("no anchor")
            };
            if let Some(at) = sim.pass(now) {
                assert!(at <= before + PRUNE_ADVANCE_MS, "pass {i}");
            }
            if i < 5 {
                assert!(
                    sim.meta.anchor == Anchor::At(T) || sim.meta.anchor == Anchor::At(T + 2 * DAY),
                    "pass {i}: {:?}",
                    sim.meta
                );
            }
            if adopted_at.is_none() && sim.meta.anchor == Anchor::At(now) {
                adopted_at = Some(i);
            }
        }
        assert_eq!(adopted_at, Some(5), "{:?}", sim.meta);
    }

    #[test]
    fn a_clock_that_moved_for_good_is_adopted_after_seven_days_and_five_passes() {
        let mut sim = Sim::new(Anchor::Missing, false);
        assert!(sim.pass(T).is_some());
        let moved = T + 400 * DAY;
        let mut now = moved;
        while now - moved < CLOCK_ADOPT_MS {
            assert_eq!(sim.pass(now), None);
            assert_eq!(sim.meta.anchor, Anchor::At(T));
            now += 3 * HOUR;
        }
        // This pass adopts but does not prune.
        assert_eq!(sim.pass(now), None);
        assert_eq!(sim.meta.anchor, Anchor::At(now));
        assert_eq!(sim.pass(now + 3 * HOUR), Some(now + 3 * HOUR));
    }

    #[test]
    fn a_clock_going_back_and_forth_never_prunes_by_the_wrong_side() {
        let mut sim = Sim::new(Anchor::Missing, false);
        assert!(sim.pass(T).is_some());
        let mut real = T;
        for _ in 0..200 {
            real += 3 * HOUR;
            assert_eq!(
                sim.pass(real + 5 * 365 * DAY),
                None,
                "the future side pruned"
            );
            real += 3 * HOUR;
            assert_eq!(sim.pass(real), Some(real));
        }
        assert_eq!(sim.meta.anchor, Anchor::At(real));
    }

    #[test]
    fn a_reset_to_the_past_never_prunes() {
        let mut sim = Sim::new(Anchor::Missing, false);
        assert!(sim.pass(T).is_some());
        for i in 0..5 {
            assert_eq!(sim.pass(DAY + i * 3 * HOUR), None);
        }
        assert_eq!(sim.meta.anchor, Anchor::At(T));
        assert_eq!(sim.pass(T + 3 * HOUR), Some(T + 3 * HOUR));
    }

    /// An index copied from a machine whose clock was 60 days ahead: this
    /// machine's clock is before the anchor, so nothing prunes until its
    /// own clock is adopted.
    #[test]
    fn a_copied_index_with_an_anchor_ahead_waits_for_adoption() {
        let mut sim = Sim::anchored(T + 60 * DAY);
        for day in 0..7 {
            assert_eq!(sim.pass(T + day * DAY), None, "day {day}");
        }
        assert_eq!(sim.pass(T + 7 * DAY), None, "adopting pass");
        assert_eq!(sim.meta.anchor, Anchor::At(T + 7 * DAY));
        assert_eq!(sim.pass(T + 8 * DAY), Some(T + 8 * DAY));
    }

    /// Away for three weeks: the first pass back is plausible but prunes
    /// only 2 days ahead; the following passes catch up.
    #[test]
    fn three_weeks_away_catch_up_two_days_a_pass() {
        let mut sim = Sim::anchored(T);
        let back = T + 21 * DAY;
        assert_eq!(sim.pass(back), Some(T + 2 * DAY));
        assert_eq!(sim.meta.anchor, Anchor::At(T + 2 * DAY));
        let mut now = back;
        let mut passes = 1;
        while sim.meta.anchor != Anchor::At(now) {
            now += 3 * HOUR;
            let at = sim.pass(now).expect("every pass back is plausible");
            assert!(at <= now);
            passes += 1;
        }
        assert_eq!(passes, 12);
    }

    /// A correct clock with sparse passes always catches up: pruning is
    /// held back by the advance limit, the held-back passes feed the
    /// candidate, and it is adopted within five passes.
    #[test]
    fn a_correct_clock_with_sparse_passes_catches_up() {
        for gap_days in [3, 7, 14, 30] {
            let gap = gap_days * DAY;
            let mut sim = Sim::anchored(T);
            let mut now = T;
            let mut caught_up = 0;
            let mut pruned = 0;
            for _ in 0..40 {
                now += gap;
                if sim.pass(now).is_some() {
                    pruned += 1;
                }
                if sim.meta.anchor == Anchor::At(now) {
                    caught_up += 1;
                }
            }
            assert!(
                caught_up >= 8,
                "{gap_days} days: caught up {caught_up} times"
            );
            assert!(pruned >= 8, "{gap_days} days: pruned {pruned} times");
        }
    }

    /// Passes always more than 30 days apart never prune (the safe side).
    #[test]
    fn passes_always_more_than_thirty_days_apart_never_prune() {
        let mut sim = Sim::anchored(T);
        let mut now = T;
        for _ in 0..12 {
            now += 31 * DAY;
            assert_eq!(sim.pass(now), None);
        }
    }

    #[test]
    fn a_gap_in_the_candidate_restarts_it() {
        let mut sim = Sim::anchored(T);
        let moved = T + 100 * DAY;
        assert_eq!(sim.pass(moved), None);
        // More than 30 days after the candidate's last pass: restart.
        assert_eq!(sim.pass(moved + 40 * DAY), None);
        assert_eq!(sim.meta.candidate, Some(Candidate::start(moved + 40 * DAY)));
        // Backwards from the candidate: restart too.
        assert_eq!(sim.pass(moved + 39 * DAY), None);
        assert_eq!(sim.meta.candidate, Some(Candidate::start(moved + 39 * DAY)));
    }

    #[test]
    fn an_unreadable_or_missing_anchor_with_rows_goes_through_the_candidate() {
        for anchor in [Anchor::Unreadable, Anchor::Missing] {
            let mut sim = Sim::new(anchor, true);
            for day in 0..7 {
                assert_eq!(sim.pass(T + day * DAY), None, "{anchor:?} day {day}");
                assert_eq!(sim.meta.anchor, anchor, "moved before adoption");
            }
            assert_eq!(sim.pass(T + 7 * DAY), None, "{anchor:?}: adopting pass");
            assert_eq!(sim.meta.anchor, Anchor::At(T + 7 * DAY));
            assert_eq!(sim.pass(T + 7 * DAY + HOUR), Some(T + 7 * DAY + HOUR));
        }
    }
}
