//! GPU memory census (`VICTORY_MEM_CENSUS=1`, off by default; print only).
//!
//! The diagnostics lines name host textures, host buffer copies and the
//! aliased title regions; at a run's low point they leave ~3 GB of what
//! D3DMetal itself reports in use unnamed. This module adds, at each frame
//! report:
//! - the bytes every creation site has made since the start, by kind and
//!   call site (the buffer makers take the caller's location), top first,
//!   with the bytes made since the last report;
//! - the live sizes of registries no line reports: the views' arena, the
//!   view bitmaps, the widened copies, the exact copies.
//!
//! Creations are not followed to their release (D3D12 objects give no
//! safe hook): "made" is an upper bound of what a site holds.

use std::collections::HashMap;
use std::panic::Location;
use std::sync::Mutex;

/// Whether the census runs (`VICTORY_MEM_CENSUS=1`).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = crate::switch::on("VICTORY_MEM_CENSUS");
        if on {
            tracing::info!("counting GPU memory made by creation site (VICTORY_MEM_CENSUS=1)");
        }
        on
    })
}

/// A creation site: (kind, file, line).
type Site = (&'static str, &'static str, u32);
/// Resources made, bytes made, bytes made since the last report.
type Counts = (u64, u64, u64);
/// Every site's counts.
type Made = HashMap<Site, Counts>;
static MADE: Mutex<Option<Made>> = Mutex::new(None);

/// A resource of `bytes` was made, of `kind`, at the caller.
#[track_caller]
pub(crate) fn made(kind: &'static str, bytes: u64) {
    if !on() {
        return;
    }
    let at = Location::caller();
    let mut map = MADE.lock().unwrap_or_else(|e| e.into_inner());
    let e = map.get_or_insert_with(Default::default).entry((kind, at.file(), at.line())).or_default();
    e.0 += 1;
    e.1 += bytes;
    e.2 += bytes;
}

/// A resource described by `desc` was made, of `kind`, at the caller: its
/// size is what the device allocates for it.
#[cfg(windows)]
#[track_caller]
pub(crate) fn made_desc(
    kind: &'static str,
    device: &windows::Win32::Graphics::Direct3D12::ID3D12Device,
    desc: &windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DESC,
) {
    if !on() {
        return;
    }
    // SAFETY: a plain query on a valid description.
    let info = unsafe { device.GetResourceAllocationInfo(0, std::slice::from_ref(desc)) };
    made(kind, info.SizeInBytes);
}

/// The frame report's lines.
pub(crate) fn log() {
    if !on() {
        return;
    }
    let mut rows: Vec<(Site, Counts)> = {
        let mut map = MADE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(map) = map.as_mut() else { return };
        let rows = map.iter().map(|(k, v)| (*k, *v)).collect();
        for v in map.values_mut() {
            v.2 = 0;
        }
        rows
    };
    rows.sort_by_key(|(_, v)| std::cmp::Reverse(v.1));
    let mb = |b: u64| b as f64 / 1e6;
    let mut by_kind: HashMap<&str, (u64, u64)> = HashMap::new();
    for ((kind, _, _), (n, bytes, _)) in &rows {
        let e = by_kind.entry(kind).or_default();
        e.0 += n;
        e.1 += bytes;
    }
    let mut kinds: Vec<_> = by_kind.into_iter().collect();
    kinds.sort_by_key(|(_, v)| std::cmp::Reverse(v.1));
    let total: u64 = kinds.iter().map(|(_, v)| v.1).sum();
    tracing::info!(
        "GPU memory made since the start by kind (VICTORY_MEM_CENSUS=1; an upper bound of what is held): {:.0} MB in all; {}",
        mb(total),
        kinds.iter().map(|(k, (n, b))| format!("{k} {n} ({:.0} MB)", mb(*b))).collect::<Vec<_>>().join(", ")
    );
    tracing::info!(
        "GPU memory made by site, top 12 (made in all / since the last report): {}",
        rows.iter()
            .take(12)
            .map(|((kind, file, line), (n, b, recent))| {
                format!("{kind} {}:{line} {n} ({:.0} MB / {:.0} MB)", file.rsplit('/').next().unwrap_or(file), mb(*b), mb(*recent))
            })
            .collect::<Vec<_>>()
            .join("; ")
    );
    #[cfg(windows)]
    {
        let live = crate::shadow::census_live();
        tracing::info!(
            "GPU memory held by registries no other line reports (VICTORY_MEM_CENSUS=1): {}",
            live.iter().map(|(k, n, b)| format!("{k} {n} ({:.0} MB)", mb(*b))).collect::<Vec<_>>().join(", ")
        );
    }
}
