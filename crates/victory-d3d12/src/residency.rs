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
}

static STATE: Mutex<State> = Mutex::new(State {
    set: 0,
    pending: Vec::new(),
    failed: false,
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

/// `h` leaves the set now (call before releasing it).
pub(crate) fn remove(gpu: &Gpu, h: Handle) {
    let mut s = state();
    if let Some(i) = s.pending.iter().position(|&p| p == h) {
        s.pending.swap_remove(i);
        return;
    }
    if s.set == 0 || s.failed {
        return;
    }
    apply(gpu, &mut s, &[h]);
}

/// Adds what is pending, before a submission.
pub(crate) fn flush(gpu: &Gpu) {
    let mut s = state();
    if s.failed || (s.pending.is_empty() && s.set != 0) {
        return;
    }
    apply(gpu, &mut s, &[]);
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
