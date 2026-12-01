//! Residency through one `MTLResidencySet` on the queue: every buffer and
//! texture joins it when made and leaves it before it is released, so
//! command buffers declare nothing per draw or dispatch. Additions wait for
//! the next submission and go in one batch; a removal goes at once, before
//! the release. Where the set cannot be made (an older victorymsc or
//! macOS), `active` stays false and draws and dispatches declare what they
//! use, as before.

use super::*;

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
    let s = state();
    s.set != 0 && !s.failed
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

/// The writable alias `[at, at + len)` (`alias`) is freed once the work
/// sent before is done, after the buffer over it (let go before it).
pub(crate) fn release_alias(at: usize, len: usize) {
    match submit::ticket() {
        Some(t) => state().aliases.push((at, len, t)),
        None => alias::free(at, len),
    }
}

/// Adds what is pending, and lets go of what no work still uses, before
/// a submission.
pub(crate) fn flush(gpu: &Gpu) {
    let mut s = state();
    let (ready, later): (Vec<_>, Vec<_>) = std::mem::take(&mut s.retired)
        .into_iter()
        .partition(|&(_, _, t)| submit::reached(t));
    s.retired = later;
    let remove: Vec<Handle> = ready.iter().filter(|r| r.1).map(|r| r.0).collect();
    if !s.failed && (s.set == 0 || !s.pending.is_empty() || !remove.is_empty()) {
        apply(gpu, &mut s, &remove);
    }
    let (aliases, later): (Vec<_>, Vec<_>) = std::mem::take(&mut s.aliases)
        .into_iter()
        .partition(|&(_, _, t)| submit::reached(t));
    s.aliases = later;
    drop(s);
    for (h, _, _) in ready {
        // SAFETY: our object, released once, out of the set and of any work.
        unsafe { (gpu.wm.NSObject_release)(h) };
    }
    // After the buffers over them.
    for (at, len, _) in aliases {
        alias::free(at, len);
    }
}

fn apply(gpu: &Gpu, s: &mut State, remove: &[Handle]) {
    let Some(msc) = gpu.msc else {
        s.failed = true;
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
}
