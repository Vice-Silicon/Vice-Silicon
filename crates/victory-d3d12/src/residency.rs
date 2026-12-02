//! Residency through one `MTLResidencySet` on the queue: every buffer and
//! texture joins it when made and leaves it before it is released, so
//! command buffers declare nothing per draw or dispatch. Additions wait for
//! the next submission and go in one batch; a removal goes at once, before
//! the release. Where the set cannot be made (an older victorymsc or
//! macOS), `active` stays false and draws and dispatches declare what they
//! use, as before.

use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

/// Lock-free mirror of `STATE.set != 0 && !STATE.failed`, queried on every draw
/// and dispatch without locking `STATE`.
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Minimum number of ready in-set retired allocations before `flush` triggers a
/// pure-removal `MTLResidencySet` commit between frames when no additions are
/// pending (smaller batches piggyback on the next addition or on `drain` at
/// `Present`).
const DEFER_REMOVALS: usize = 64;

#[derive(Default)]
struct State {
    set: Handle,
    pending: Vec<Handle>,
    failed: bool,
    /// Objects let go while work sent before may still use them: whether
    /// each is in the set, and the work it waits for (`submit::ticket`).
    retired: Vec<(Handle, bool, u64)>,
    /// Writable aliases of title memory (`alias`) let go: address, bytes,
    /// and the work they wait for, freed after the buffers over them.
    aliases: Vec<(usize, usize, u64)>,
}

static STATE: Mutex<State> = Mutex::new(State {
    set: 0,
    pending: Vec::new(),
    failed: false,
    retired: Vec::new(),
    aliases: Vec::new(),
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether every allocation is resident through the set
/// (`VICTORY_D3D12_NO_RESIDENCY` turns the set off, for comparing).
pub(crate) fn active() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *OFF.get_or_init(|| std::env::var_os("VICTORY_D3D12_NO_RESIDENCY").is_some()) {
        return false;
    }
    ACTIVE.load(Ordering::Acquire)
}

/// `h` joins the set at the next submission.
pub(crate) fn add(h: Handle) {
    if h != 0 {
        state().pending.push(h);
    }
}

/// `h` is let go: it leaves the set and is released, once the work sent
/// before is done (submissions are not waited for, and Metal keeps no
/// object alive that work reaches through argument buffers and the set).
/// An object that never joined the set, with the set in use, no work used:
/// it goes now.
pub(crate) fn release(gpu: &Gpu, h: Handle) {
    if h == 0 {
        return;
    }
    let ticket = submit::ticket();
    let mut s = state();
    let active = s.set != 0 && !s.failed;
    let was_pending = match s.pending.iter().position(|&p| p == h) {
        Some(i) => {
            s.pending.swap_remove(i);
            true
        }
        None => false,
    };
    let in_set = active && !was_pending;
    match ticket {
        Some(t) if !(was_pending && active) => s.retired.push((h, in_set, t)),
        _ => {
            if in_set {
                apply(gpu, &mut s, &[h]);
            }
            drop(s);
            // SAFETY: our object, released once, out of the set and of any
            // work.
            unsafe { (gpu.wm.NSObject_release)(h) };
        }
    }
}

/// `h`, which its maker releases itself (victorymsc's `tiles` calls, which
/// release a heap and the buffer over it together), leaves the set as
/// [`release`] has it leave: once the work sent before is done. The set's
/// reference taken here keeps it alive until then.
pub(crate) fn leave(gpu: &Gpu, h: Handle) {
    if h == 0 {
        return;
    }
    // SAFETY: our live object; `release` drops this reference.
    unsafe { (gpu.wm.NSObject_retain)(h) };
    release(gpu, h);
}

/// The writable alias `[at, at + len)` (`alias`) is freed once the work
/// sent before is done, after the buffer over it (let go before it).
pub(crate) fn release_alias(at: usize, len: usize) {
    match submit::ticket() {
        Some(t) => state().aliases.push((at, len, t)),
        None => alias::free(at, len),
    }
}

/// Adds what is pending, and lets go of what no work still uses, before
/// a submission. Pure-removal `MTLResidencySet` commits (when no new
/// allocations are pending) are deferred until at least [`DEFER_REMOVALS`]
/// ready allocations accumulate or [`drain`] runs at `Present`, avoiding
/// per-submission residency-set commits on the hot submit path.
pub(crate) fn flush(gpu: &Gpu) {
    flush_inner(gpu, false);
}

/// Drains all retired allocations and aliases whose GPU work has completed,
/// called once per frame after `Present`.
pub(crate) fn drain(gpu: &Gpu) {
    flush_inner(gpu, true);
}

fn flush_inner(gpu: &Gpu, force_remove: bool) {
    let done = submit::done_ticket();
    let mut s = state();
    let needs_add = !s.failed && (s.set == 0 || !s.pending.is_empty());
    let mut ready_in_set = 0usize;
    let mut ready_other = 0usize;
    for &(_, in_set, t) in &s.retired {
        if t <= done {
            if in_set {
                ready_in_set += 1;
            } else {
                ready_other += 1;
            }
        }
    }
    let do_remove = ready_in_set > 0
        && (needs_add || force_remove || s.failed || ready_in_set >= DEFER_REMOVALS);
    let any_ready_aliases =
        !do_remove && ready_in_set == 0 && s.aliases.iter().any(|&(_, _, t)| t <= done);
    if !needs_add && !do_remove && ready_other == 0 && !any_ready_aliases {
        return;
    }

    let mut ready_release = Vec::new();
    let mut remove = Vec::new();
    if do_remove || ready_other > 0 {
        let mut keep = Vec::with_capacity(s.retired.len());
        for item in s.retired.drain(..) {
            if item.2 <= done && (do_remove || !item.1) {
                if item.1 {
                    remove.push(item.0);
                }
                ready_release.push(item.0);
            } else {
                keep.push(item);
            }
        }
        s.retired = keep;
    }

    if !s.failed && (needs_add || !remove.is_empty()) {
        apply(gpu, &mut s, &remove);
    }

    // Aliases must only be freed after the buffers over them have been
    // released: skip freeing aliases when ready in-set buffers were deferred.
    let mut ready_aliases = Vec::new();
    if (do_remove || ready_in_set == 0) && !s.aliases.is_empty() {
        let mut keep = Vec::with_capacity(s.aliases.len());
        for item in s.aliases.drain(..) {
            if item.2 <= done {
                ready_aliases.push((item.0, item.1));
            } else {
                keep.push(item);
            }
        }
        s.aliases = keep;
    }
    drop(s);
    for h in ready_release {
        // SAFETY: our object, released once, out of the set and of any work.
        unsafe { (gpu.wm.NSObject_release)(h) };
    }
    // After the buffers over them.
    for (at, len) in ready_aliases {
        alias::free(at, len);
    }
}

fn apply(gpu: &Gpu, s: &mut State, remove: &[Handle]) {
    let Some(msc) = gpu.msc else {
        s.failed = true;
        ACTIVE.store(false, Ordering::Release);
        return;
    };
    let add = std::mem::take(&mut s.pending);
    let first = s.set == 0;
    // SAFETY: our device, queue and set; the allocations are live (a
    // removal comes before its release).
    let done = unsafe { msc.residency(gpu.device, gpu.queue, &mut s.set, &add, remove) };
    if first && done.is_ok() {
        tracing::info!("victory-d3d12: allocations resident through a residency set");
        eprintln!("victory-d3d12: allocations resident through a residency set");
    }
    if let Err(why) = done {
        eprintln!("victory-d3d12: no residency set ({why}); draws declare what they use");
        s.failed = true;
    }
    ACTIVE.store(s.set != 0 && !s.failed, Ordering::Release);
}
