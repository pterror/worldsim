//! Event-driven scheduler.
//!
//! The world advances from one scheduled event to the next; nothing runs between events. Events at the
//! same instant run in the order they were scheduled.

use crate::time::Time;
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashSet};
use std::rc::Rc;

/// A read handle on the current simulation time, for code that runs outside a handler (flecs observers,
/// hooks) and so has no `&Sim`. Clones share the same clock.
#[derive(Clone, Default, Debug)]
pub struct Clock(Rc<Cell<Time>>);

impl Clock {
    pub fn now(&self) -> Time {
        self.0.get()
    }
    pub(crate) fn set(&self, t: Time) {
        self.0.set(t)
    }
}

/// Index of a registered event kind. Obtained from [`crate::Sim::event_kind`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventKind(pub u32);

/// Identity of one scheduled event, unique for the lifetime of a world. Used to cancel it.
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(transparent)]
pub struct EventId(pub u64);

/// A scheduled event. `subject` and `arg` are opaque to the engine; by convention `subject` is an entity
/// id or 0. Events are kept small because an infinite world schedules many of them.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub id: EventId,
    pub at: Time,
    pub kind: EventKind,
    pub subject: u64,
    pub arg: u64,
}

impl Ord for Event {
    fn cmp(&self, other: &Self) -> Ordering {
        // Reversed: BinaryHeap is a max-heap and the earliest event must come out first.
        other.at.cmp(&self.at).then_with(|| other.id.cmp(&self.id))
    }
}
impl PartialOrd for Event {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Default)]
pub(crate) struct Scheduler {
    pub(crate) now: Clock,
    next_id: u64,
    queue: BinaryHeap<Event>,
    /// Events in `queue` that have not been cancelled.
    live: HashSet<EventId>,
    /// Cancelled events still in `queue`; dropped when they reach the front.
    cancelled: HashSet<EventId>,
}

impl Scheduler {
    pub(crate) fn schedule(
        &mut self,
        at: Time,
        kind: EventKind,
        subject: u64,
        arg: u64,
    ) -> EventId {
        let at = at.max(self.now.now());
        self.next_id += 1;
        let id = EventId(self.next_id);
        self.queue.push(Event {
            id,
            at,
            kind,
            subject,
            arg,
        });
        self.live.insert(id);
        id
    }

    /// Returns whether the event was still pending.
    pub(crate) fn cancel(&mut self, id: EventId) -> bool {
        let was_live = self.live.remove(&id);
        if was_live {
            self.cancelled.insert(id);
        }
        was_live
    }

    pub(crate) fn is_pending(&self, id: EventId) -> bool {
        self.live.contains(&id)
    }

    fn drop_cancelled_front(&mut self) {
        while let Some(front) = self.queue.peek() {
            if self.cancelled.remove(&front.id) {
                self.queue.pop();
            } else {
                break;
            }
        }
    }

    pub(crate) fn peek_time(&mut self) -> Option<Time> {
        self.drop_cancelled_front();
        self.queue.peek().map(|e| e.at)
    }

    /// Pops the next live event if it is due at or before `limit`, and moves `now` to it.
    pub(crate) fn pop_due(&mut self, limit: Time) -> Option<Event> {
        self.drop_cancelled_front();
        if self.queue.peek()?.at > limit {
            return None;
        }
        let ev = self.queue.pop()?;
        self.live.remove(&ev.id);
        self.now.set(ev.at);
        Some(ev)
    }

    pub(crate) fn pending(&self) -> usize {
        self.live.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earliest_first_then_fifo() {
        let mut s = Scheduler::default();
        let k = EventKind(0);
        s.schedule(Time(10), k, 1, 0);
        s.schedule(Time(5), k, 2, 0);
        s.schedule(Time(10), k, 3, 0);
        let order: Vec<u64> = std::iter::from_fn(|| s.pop_due(Time::MAX))
            .map(|e| e.subject)
            .collect();
        assert_eq!(order, vec![2, 1, 3]);
        assert_eq!(s.now.now(), Time(10));
    }

    #[test]
    fn cancel_only_pending() {
        let mut s = Scheduler::default();
        let k = EventKind(0);
        let a = s.schedule(Time(1), k, 1, 0);
        let b = s.schedule(Time(2), k, 2, 0);
        assert!(s.cancel(a));
        assert!(!s.cancel(a));
        assert_eq!(s.pending(), 1);
        assert_eq!(s.pop_due(Time::MAX).unwrap().id, b);
        assert!(!s.cancel(b));
        assert!(s.cancelled.is_empty());
    }

    #[test]
    fn never_schedules_into_the_past() {
        let mut s = Scheduler::default();
        s.now.set(Time(100));
        s.schedule(Time(3), EventKind(0), 0, 0);
        assert_eq!(s.pop_due(Time::MAX).unwrap().at, Time(100));
    }
}
