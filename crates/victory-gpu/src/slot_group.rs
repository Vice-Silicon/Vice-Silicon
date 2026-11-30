//! One take of a view heap's lock per heap per list for table slots
//! (`VICTORY_SLOT_GROUP=1`, off by default).
//!
//! Today (#796) a list's consecutive table slots of one heap are looked up
//! under one take of `Viewed.inner`; any other step ends the run. In a world
//! frame that is ~20,500 takes for ~51,000 slots, almost all of them repeats
//! of a heap within the same list, and ~15 % of them find the lock held by
//! the title's recording threads, which take it for every view they make.
//!
//! With the switch set, a list keeps one pending index list per heap and
//! looks them all up before a step that needs today's order ([`barrier`])
//! and at its end. A slot's lookup only queues the ranges it views
//! (`Batch::add`); the copy is done at the batch's next flush, so the steps
//! crossed (other heaps' slots, refreshes, constants, fills and snapshots,
//! textures, heaps, page tables) only queue more or read title memory. The
//! barriers are those that flush the batch or change slots: a shader write
//! (it snapshots the host copy for the copy-back), a title copy or move, host
//! work, and a table remade.
//!
//! A later lookup reads the slot as it is then, which the title may have
//! rewritten since: `Step::Slot` already brings "the current buffer view"
//! up to date, and what the title's threads write meanwhile is for later
//! submissions.

/// The switch's setting.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Off,
    /// One take per heap per list.
    On,
}

/// `VICTORY_SLOT_GROUP`: unset or `0` off, else on.
pub(crate) fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let mode = match std::env::var("VICTORY_SLOT_GROUP").as_deref() {
            Err(_) | Ok("") | Ok("0") => Mode::Off,
            Ok(_) => Mode::On,
        };
        if mode != Mode::Off {
            tracing::info!(?mode, "table slots looked up once per heap per list (VICTORY_SLOT_GROUP)");
        }
        mode
    })
}

/// A list step's kind, as far as the rule needs it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Copy,
    Move,
    Fill,
    Snapshot,
    Constant,
    Refresh,
    Slot,
    Table,
    Host,
    GpuWrite,
    Texture,
    Heap,
    Memory,
}

/// Whether pending slot lookups must be done before a step of `kind`: it
/// flushes the batch or changes slots, so it needs today's order.
pub(crate) fn barrier(kind: Kind) -> bool {
    matches!(kind, Kind::GpuWrite | Kind::Copy | Kind::Move | Kind::Host | Kind::Table)
}

/// A list's pending lookups: per heap (keyed by `K`), its slot indices in
/// the order asked, heaps in first-seen order.
pub(crate) struct Groups<K> {
    heaps: Vec<(K, Vec<u32>)>,
}

impl<K: PartialEq> Default for Groups<K> {
    fn default() -> Self {
        Self { heaps: Vec::new() }
    }
}

impl<K: PartialEq> Groups<K> {
    pub(crate) fn push(&mut self, heap: K, index: u32) {
        match self.heaps.iter_mut().find(|(k, _)| *k == heap) {
            Some((_, indices)) => indices.push(index),
            None => self.heaps.push((heap, vec![index])),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.heaps.is_empty()
    }

    /// The pending lookups, heaps in first-seen order; none are left.
    pub(crate) fn drain(&mut self) -> std::vec::Drain<'_, (K, Vec<u32>)> {
        self.heaps.drain(..)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_barrier_kind_needs_todays_order() {
        for kind in [Kind::GpuWrite, Kind::Copy, Kind::Move, Kind::Host, Kind::Table] {
            assert!(barrier(kind), "{kind:?} flushes the batch or changes slots");
        }
    }

    #[test]
    fn steps_that_only_queue_or_read_are_crossed() {
        for kind in [
            Kind::Slot,
            Kind::Refresh,
            Kind::Constant,
            Kind::Fill,
            Kind::Snapshot,
            Kind::Texture,
            Kind::Heap,
            Kind::Memory,
        ] {
            assert!(!barrier(kind), "{kind:?} only queues ranges or reads title memory");
        }
    }

    #[test]
    fn a_heap_asked_again_after_other_heaps_joins_its_first_group() {
        let mut groups = Groups::default();
        groups.push('a', 1);
        groups.push('b', 7);
        groups.push('a', 2);
        let got: Vec<_> = groups.drain().collect();
        assert_eq!(got, vec![('a', vec![1, 2]), ('b', vec![7])], "heaps in first-seen order");
        assert!(groups.is_empty());
    }

    #[test]
    fn duplicate_indices_are_kept_in_order() {
        let mut groups = Groups::default();
        for index in [3, 3, 5, 3] {
            groups.push(0usize, index);
        }
        assert_eq!(groups.drain().collect::<Vec<_>>(), vec![(0, vec![3, 3, 5, 3])]);
    }

    #[test]
    fn a_list_that_ends_with_pending_lookups_hands_them_all_over() {
        let mut groups = Groups::default();
        groups.push(1u8, 10);
        groups.push(2u8, 20);
        assert!(!groups.is_empty());
        assert_eq!(groups.drain().count(), 2);
        assert!(groups.is_empty(), "nothing is left after the list's end");
    }
}
