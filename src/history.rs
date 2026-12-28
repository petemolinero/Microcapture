//! Undo and redo for how the pictures are arranged.
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use eframe::egui::Pos2;

use crate::picture::{Alignment, Orientation};

/// Everything that undo brings back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arrangement {
    pub alignment: Alignment,
    pub orientations: BTreeMap<String, Orientation>,
    pub slots: [Option<String>; 2],
    /// Measured lines on the pictures of each device that has any.
    pub lines: BTreeMap<String, Vec<[Pos2; 2]>>,
}

impl Arrangement {
    /// Whether the pictures lie as they did, whatever is drawn on them.
    pub fn is_same_view(&self, other: &Self) -> bool {
        self.alignment == other.alignment
            && self.orientations == other.orientations
            && self.slots == other.slots
    }

    /// Whether both show the same pictures, in either order.
    fn is_comparable(&self, other: &Self) -> bool {
        let [a, b] = &self.slots;
        self.slots == other.slots || [b, a] == [&other.slots[0], &other.slots[1]]
    }
}

/// Watches the arrangement, so that no change can be forgotten. Changes in
/// quick succession, such as a drag or a few nudges, become one step.
pub struct History {
    past: Vec<Arrangement>,
    future: Vec<Arrangement>,
    current: Arrangement,
    seen: Arrangement,
    since: Instant,
}

const SETTLED: Duration = Duration::from_millis(400);

impl History {
    pub fn new(now: Arrangement) -> Self {
        Self {
            past: Vec::new(),
            future: Vec::new(),
            current: now.clone(),
            seen: now,
            since: Instant::now(),
        }
    }

    /// Call often. `busy` holds a step open, for example during a drag.
    pub fn observe(&mut self, now: Arrangement, busy: bool) {
        if !now.is_comparable(&self.current) {
            // Other pictures: the old steps no longer mean anything.
            *self = Self::new(now);
        } else if now != self.seen || busy {
            self.seen = now;
            self.since = Instant::now();
        } else if self.since.elapsed() >= SETTLED {
            self.commit(now);
        }
    }

    /// Ends the step that is still being watched.
    pub fn commit(&mut self, now: Arrangement) {
        if now != self.current {
            self.past.push(std::mem::replace(&mut self.current, now));
            self.future.clear();
        }
    }

    pub fn can_undo(&self, now: &Arrangement) -> bool {
        !self.past.is_empty() || *now != self.current
    }

    pub fn can_redo(&self, now: &Arrangement) -> bool {
        !self.future.is_empty() && *now == self.current
    }

    pub fn undo(&mut self, now: Arrangement) -> Option<Arrangement> {
        self.commit(now);
        let before = self.past.pop()?;
        self.future
            .push(std::mem::replace(&mut self.current, before.clone()));
        self.seen = before.clone();
        Some(before)
    }

    pub fn redo(&mut self, now: Arrangement) -> Option<Arrangement> {
        self.commit(now);
        let after = self.future.pop()?;
        self.past
            .push(std::mem::replace(&mut self.current, after.clone()));
        self.seen = after.clone();
        Some(after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turned(degrees: f32) -> Arrangement {
        Arrangement {
            alignment: Alignment {
                degrees,
                ..Alignment::default()
            },
            slots: [Some("x".into()), Some("y".into())],
            ..Arrangement::default()
        }
    }

    #[test]
    fn steps_back_and_forth() {
        let mut history = History::new(turned(0.0));
        assert!(!history.can_undo(&turned(0.0)));
        // A drag passes through many values but is one step.
        for degrees in [1.0, 2.0, 3.0] {
            history.observe(turned(degrees), true);
        }
        history.commit(turned(3.0));
        // Not settled yet, but undo still includes it.
        history.observe(turned(9.0), false);
        assert!(history.can_undo(&turned(9.0)));
        assert_eq!(history.undo(turned(9.0)), Some(turned(3.0)));
        assert_eq!(history.undo(turned(3.0)), Some(turned(0.0)));
        assert_eq!(history.undo(turned(0.0)), None);
        assert_eq!(history.redo(turned(0.0)), Some(turned(3.0)));
        // A new change drops what was undone.
        history.commit(turned(5.0));
        assert!(!history.can_redo(&turned(5.0)));
        assert_eq!(history.undo(turned(5.0)), Some(turned(3.0)));
    }

    #[test]
    fn a_swap_is_a_step_but_another_camera_starts_over() {
        let mut history = History::new(turned(0.0));
        let mut swapped = turned(0.0);
        swapped.slots.swap(0, 1);
        history.observe(swapped.clone(), false);
        history.commit(swapped.clone());
        assert!(history.can_undo(&swapped));
        let mut other = turned(0.0);
        other.slots[1] = Some("z".into());
        history.observe(other.clone(), false);
        assert!(!history.can_undo(&other));
    }
}
