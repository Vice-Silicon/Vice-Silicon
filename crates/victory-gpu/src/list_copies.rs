//! The host textures a host list's title textures had when the list last
//! asked (`crate::host::HostList::host_copy`): every texture read of every
//! draw asks, two or three times, and asking the resource takes its lock
//! and a reference on the shared host texture, which title threads
//! recording at once fight over. A list asks its own copy instead, which
//! stands while the resource's host texture generation
//! (`crate::resource::host_gen`) is the one it was read at.
//!
//! The list holds each host texture it was given until it is reset, as it
//! holds every texture it moves between states anyway: an answer it hands
//! out stays alive while the list records.

use std::sync::Arc;

use crate::object::This;
use crate::resource::HostTexture;

/// `VICTORY_LIST_FAST=1` (off by default): lists keep their own answers,
/// and `crate::resource::alias_source` looks at its counts before its
/// lock. Off, the resources are asked every time, as before (the answers
/// are the same either way).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_LIST_FAST");
        if on {
            tracing::info!("title threads record with fewer shared locks (VICTORY_LIST_FAST=1)");
        }
        on
    })
}

/// A multiplicative hash of a pointer (the keys are resource addresses).
#[derive(Default)]
pub(crate) struct PtrHasher(u64);

impl std::hash::Hasher for PtrHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn write_usize(&mut self, n: usize) {
        self.0 = (n as u64 ^ self.0)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(29);
    }
}

type Hasher = std::hash::BuildHasherDefault<PtrHasher>;

/// One list's answers.
#[derive(Default)]
pub(crate) struct Copies {
    /// By title resource: the host texture generation read before asking,
    /// and the answer (held in `held`).
    by_title: std::collections::HashMap<usize, (u64, *const HostTexture), Hasher>,
    /// Every host texture handed out since the reset, kept alive.
    held: Vec<Arc<HostTexture>>,
}

/// A host texture the list holds until it is reset: an `Arc` that takes
/// no reference of its own (or, without `VICTORY_LIST_FAST`, one that does).
pub(crate) enum CopyRef<'a> {
    Held(
        std::mem::ManuallyDrop<Arc<HostTexture>>,
        std::marker::PhantomData<&'a ()>,
    ),
    Own(Arc<HostTexture>),
}

impl std::ops::Deref for CopyRef<'_> {
    type Target = Arc<HostTexture>;

    fn deref(&self) -> &Arc<HostTexture> {
        match self {
            CopyRef::Held(copy, _) => copy,
            CopyRef::Own(copy) => copy,
        }
    }
}

impl Copies {
    /// `resource`'s host texture ([`crate::resource::host_copy`]), the
    /// list's answer if the resource's host texture did not change since.
    ///
    /// # Safety
    ///
    /// The answer must not be used after [`Copies::clear`].
    pub(crate) unsafe fn get<'a>(&mut self, resource: This) -> Option<CopyRef<'a>> {
        if resource.is_null() {
            return None;
        }
        if !on() {
            return crate::resource::host_copy(resource).map(CopyRef::Own);
        }
        let generation = crate::resource::host_gen(resource);
        let at = match self.by_title.get(&(resource as usize)) {
            Some(&(seen, at)) if seen == generation => at,
            _ => {
                let copy = crate::resource::host_copy(resource)?;
                let at = Arc::as_ptr(&copy);
                if !self
                    .held
                    .iter()
                    .rev()
                    .take(8)
                    .any(|h| Arc::ptr_eq(h, &copy))
                {
                    self.held.push(copy);
                }
                self.by_title.insert(resource as usize, (generation, at));
                at
            }
        };
        // SAFETY: `held` keeps one reference until `clear`, which the
        // caller does not outlive; this `Arc` gives none back.
        let copy = std::mem::ManuallyDrop::new(unsafe { Arc::from_raw(at) });
        Some(CopyRef::Held(copy, std::marker::PhantomData))
    }

    /// The list is reset: what it held goes.
    pub(crate) fn clear(&mut self) {
        self.by_title.clear();
        self.held.clear();
    }
}
