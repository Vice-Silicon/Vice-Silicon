//! The title's pool for its render targets, made larger when it renders
//! more pixels than the console does (`VICTORY_TARGET_POOL_MB`).
//!
//! Grand Theft Auto VI 1.0.2.1 (b99f876b...) sets up nine fixed-size pools
//! at start (+0x1e1cf60), their sizes copied per console from a table in
//! its read-only data (+0x1e1ced0; Series S at +0x6186250, Series X at
//! +0x61862a0, a total and nine sizes each). The third one (2,199 MiB on
//! Series X, 1,277 MiB on Series S) is committed with one `XMemVirtualAlloc`
//! and handed to an allocator (+0x71c2808) that the textures the title
//! creates itself are placed in: render targets, depth, the upscaler's
//! inputs. The sizes are the console's and do not follow the render size:
//! Series X ships rendering 2560x1440 for a 3840x2160 output. Rendering
//! 3840x2160 (`VICTORY_UPSCALER=7 VICTORY_FFX_SCALE=1.0`, or
//! `VICTORY_RENDER_SCALE=1.0`) makes every render-size target 2.25 times
//! as large, the pool runs out while the targets are made, and the title
//! stops at its allocators' out-of-memory breakpoint (+0x2219650; run
//! mt376: 33,423,360 bytes asked, a 3840x2176 target of four bytes a
//! pixel).
//!
//! Here the pool's size in that table grows with the pixels rendered,
//! before the title reads it. The allocator keeps offsets and sizes in 32
//! bits (its allocate, +0x1410ca6d0, returns `0xffffffff` for none), so a
//! pool stays below 4 GiB ([`LARGEST`]). The memory is the title's own
//! `XMemVirtualAlloc`, which VIctory does not budget; untouched pages cost
//! no memory on the host.
//!
//! Only offsets and the sizes compared are stored here
//! (docs/asset-policy.md).

use crate::resolution::Site;

const MIB: u64 = 1 << 20;

/// The largest size a pool is given: the title's allocator counts in 32
/// bits and keeps `0xffffffff` for "none".
pub const LARGEST: u64 = 4095 * MIB;

/// A console's pool: where its size is, the size, and the render size the
/// console ships with (what the size was made for).
pub struct Pool {
    pub site: Site,
    pub size: u64,
    pub renders: (u32, u32),
}

/// Series X: 2,199 MiB, rendering 2560x1440 (its own upscaler at 2/3 of
/// 3840x2160).
pub const SERIES_X: Pool = Pool {
    site: Site {
        at: 0x61862b8,
        what: "render targets' pool size (Series X)",
        bytes: &0x8970_0000u64.to_le_bytes(),
    },
    size: 0x8970_0000,
    renders: (2560, 1440),
};

/// Series S: 1,277 MiB, rendering 1280x720 (FidelityFX at 2/3 of
/// 1920x1080).
pub const SERIES_S: Pool = Pool {
    site: Site {
        at: 0x6186268,
        what: "render targets' pool size (Series S)",
        bytes: &0x4fd0_0000u64.to_le_bytes(),
    },
    size: 0x4fd0_0000,
    renders: (1280, 720),
};

/// What `VICTORY_TARGET_POOL_MB` asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// Unset: the pool grows with the pixels rendered ([`grown`]).
    Auto,
    /// `0`: the console's size, whatever is rendered.
    Console,
    /// This many bytes.
    Size(u64),
}

/// `VICTORY_TARGET_POOL_MB=<MiB>`: 1 to 4095, or `0` for the console's
/// size. `Err` says what is wrong with another value.
pub fn asked(value: Option<&str>) -> Result<Asked, &'static str> {
    let Some(value) = value else {
        return Ok(Asked::Auto);
    };
    match value.trim().parse::<u64>() {
        Ok(0) => Ok(Asked::Console),
        Ok(mb) if mb * MIB <= LARGEST => Ok(Asked::Size(mb * MIB)),
        _ => Err("expected MiB, 1 to 4095 (the title's allocator counts in 32 bits), or 0 for the console's size"),
    }
}

/// The size `pool` needs for rendering `render`: the console's size times
/// the pixels rendered over the pixels the console renders, to the next
/// MiB, at most [`LARGEST`]. `None` when that is not more than the console
/// renders: the pool stays as it is.
// shortcut: all of the pool is taken to grow with the render size; the part
// that follows the output size or neither is not known (count it in a run,
// the out-of-memory report names what is in use), so this asks for more
// than is needed, which costs address space only.
pub fn grown(pool: &Pool, render: (u32, u32)) -> Option<u64> {
    let pixels = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
    let (now, console) = (pixels(render), pixels(pool.renders));
    if now <= console {
        return None;
    }
    let size = (u128::from(pool.size) * u128::from(now)).div_ceil(u128::from(console));
    let size = u64::try_from(size).unwrap_or(u64::MAX).min(LARGEST);
    Some(size.next_multiple_of(MIB).min(LARGEST))
}

/// The size to write for `asked` when the title renders `render`, if any.
pub fn wanted(pool: &Pool, asked: Asked, render: (u32, u32)) -> Option<u64> {
    match asked {
        Asked::Auto => grown(pool, render),
        Asked::Console => None,
        Asked::Size(size) => (size != pool.size).then_some(size),
    }
}

/// Applies `VICTORY_TARGET_POOL_MB`, or the growth the render size asks
/// for, to the pool of the console the title is told it runs on; a line in
/// the log and on standard output when the size changes or could not.
///
/// # Safety
/// The image of `size` bytes at `base` stays mapped and no thread runs its
/// code yet.
#[cfg(windows)]
pub unsafe fn apply_asked(base: usize, size: usize, series_s: bool, render: (u32, u32)) {
    use crate::resolution::Patched;
    let spec = std::env::var("VICTORY_TARGET_POOL_MB").ok();
    let asked = asked(spec.as_deref()).unwrap_or_else(|why| {
        eprintln!(
            "VIctory: VICTORY_TARGET_POOL_MB={}: {why}",
            spec.as_deref().unwrap_or_default()
        );
        Asked::Auto
    });
    let pool = if series_s { &SERIES_S } else { &SERIES_X };
    let Some(bytes) = wanted(pool, asked, render) else {
        return;
    };
    // SAFETY: the caller's promise.
    let done = unsafe { crate::resolution::write(base, size, &pool.site, &bytes.to_le_bytes()) };
    let (mb, console_mb) = (bytes / MIB, pool.size / MIB);
    let (w, h) = render;
    let (cw, ch) = pool.renders;
    let why = match asked {
        Asked::Size(_) => "VICTORY_TARGET_POOL_MB".to_owned(),
        _ => format!("rendering {w}x{h}, the console {cw}x{ch}; VICTORY_TARGET_POOL_MB=<MiB> sets it, 0 leaves it"),
    };
    match done {
        Patched::Done => {
            tracing::info!(mb, console_mb, render = ?render, "target pool: the title's render target pool is made larger")
        }
        _ => {
            tracing::warn!(mb, console_mb, done = ?done, "target pool: not changed (another build?)")
        }
    }
    println!(
        "target pool    {mb} MiB for the console's {console_mb} ({why}) at title+{:#x}: {done:?}",
        pool.site.at
    );
}

/// The title's allocators' out-of-memory stop: +0x2219620 takes a lock,
/// calls the allocator's method at +0x30 and traps at [`OUT_OF_MEMORY`],
/// with the allocator in `rbx`, the bytes asked in `rdi` and their
/// alignment in `rsi`.
pub const OUT_OF_MEMORY: usize = 0x2219650;

/// The bytes that end at [`OUT_OF_MEMORY`]'s `int3`: `call [rax+30h] ; int3`.
pub const OUT_OF_MEMORY_BYTES: [u8; 4] = [0xff, 0x50, 0x30, 0xcc];

/// The virtual table of the pools' allocator class ([`SERIES_X`]'s is one):
/// bytes in use at +0x58 of the allocator, the pool's size at +0x60.
pub const POOL_ALLOCATOR_TABLE: usize = 0x61883a0;

/// The render targets' pool's allocator.
pub const TARGET_ALLOCATOR: usize = 0x71c2808;

/// What to say about a breakpoint at [`OUT_OF_MEMORY`]: the allocator (its
/// image offset), what was asked of it, and for a pool what it holds
/// (bytes in use, size).
pub fn out_of_memory_note(allocator: usize, asked: u64, alignment: u64, pool: Option<(u64, u64)>) -> String {
    let mut note = format!(
        "  the title's allocator at +{allocator:#x} is out of memory: {asked} bytes asked (aligned {alignment:#x})"
    );
    if let Some((used, size)) = pool {
        note.push_str(&format!(
            ", {} of its {} MiB in use",
            used / MIB,
            size / MIB
        ));
    }
    if allocator == TARGET_ALLOCATOR {
        note.push_str(
            "; this is the render targets' pool: render fewer pixels (VICTORY_FFX_SCALE, VICTORY_RENDER_SCALE, VICTORY_OUTPUT) or give it more (VICTORY_TARGET_POOL_MB=<MiB>, 4095 at most)",
        );
    }
    note
}

/// [`out_of_memory_note`] for a breakpoint at `at` in the title image at
/// `base..end`, with the trapping thread's `rbx`, `rdi` and `rsi`; `None`
/// if it is not that stop.
///
/// # Safety
/// `base..end` is a mapped title image.
pub unsafe fn describe_stop(at: usize, base: usize, end: usize, rbx: u64, rdi: u64, rsi: u64) -> Option<String> {
    if at != base + OUT_OF_MEMORY || at + 1 > end {
        return None;
    }
    // SAFETY: the image's code, mapped (the caller's promise).
    let code = unsafe { std::slice::from_raw_parts((at - 3) as *const u8, 4) };
    if code != OUT_OF_MEMORY_BYTES {
        return None;
    }
    let allocator = rbx as usize;
    // The title's allocators are objects in its image; one elsewhere is
    // named by its address and not read.
    let inside = allocator >= base && allocator.is_multiple_of(8) && allocator + 0x68 <= end;
    let pool = inside
        // SAFETY: inside the mapped image (checked), aligned.
        .then(|| unsafe {
            let fields = allocator as *const u64;
            (fields.read() as usize == base + POOL_ALLOCATOR_TABLE)
                .then(|| (fields.add(0x58 / 8).read(), fields.add(0x60 / 8).read()))
        })
        .flatten();
    let named = if inside { allocator - base } else { allocator };
    Some(out_of_memory_note(named, rdi, rsi, pool))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_takes_mebibytes_below_four_gib() {
        assert_eq!(asked(None), Ok(Asked::Auto));
        assert_eq!(asked(Some("0")), Ok(Asked::Console));
        assert_eq!(asked(Some(" 3072 ")), Ok(Asked::Size(3072 * MIB)));
        assert_eq!(asked(Some("4095")), Ok(Asked::Size(LARGEST)));
        assert!(asked(Some("4096")).is_err());
        assert!(asked(Some("-1")).is_err());
        assert!(asked(Some("4g")).is_err());
    }

    /// The table's values are the consoles' and fit the allocator's 32 bits,
    /// as does the largest size given.
    #[test]
    fn the_sizes_compared_are_the_consoles() {
        for pool in [&SERIES_X, &SERIES_S] {
            assert_eq!(u64::from_le_bytes(pool.site.bytes.try_into().unwrap()), pool.size);
            assert!(pool.size < LARGEST);
        }
        assert_eq!(SERIES_X.size / MIB, 2199);
        assert_eq!(SERIES_S.size / MIB, 1277);
        assert!(LARGEST < u64::from(u32::MAX));
        // Series S's row is 0x50 bytes before Series X's, the pool the
        // fourth of each row's ten values.
        assert_eq!(SERIES_X.site.at - SERIES_S.site.at, 0x50);
    }

    /// What the console renders, or less, leaves the pool alone: the runs
    /// at 1280x720 (mt370) and 2560x1440 (mt379) for a 3840x2160 output.
    #[test]
    fn the_pool_stays_for_what_the_console_renders() {
        assert_eq!(grown(&SERIES_X, (2560, 1440)), None);
        assert_eq!(grown(&SERIES_X, (1280, 720)), None);
        assert_eq!(grown(&SERIES_S, (1280, 720)), None);
        assert_eq!(wanted(&SERIES_X, Asked::Auto, (2560, 1440)), None);
    }

    /// More pixels grow it in proportion, to whole MiB, below 4 GiB:
    /// 3840x2160 on Series X would take 4,948 MiB and gets 4,095.
    #[test]
    fn the_pool_grows_with_the_pixels_rendered() {
        // 3072x1728 (scale 0.8): 1.44 times the pixels.
        assert_eq!(grown(&SERIES_X, (3072, 1728)), Some(3167 * MIB));
        assert_eq!(grown(&SERIES_X, (3840, 2160)), Some(LARGEST));
        // Series S at the Series X render size: 4 times, capped too.
        assert_eq!(grown(&SERIES_S, (1920, 1080)), Some(2874 * MIB));
        assert_eq!(grown(&SERIES_S, (2560, 1440)), Some(LARGEST));
        for size in [grown(&SERIES_X, (3072, 1728)), grown(&SERIES_X, (2562, 1440))] {
            let size = size.unwrap();
            assert!(size > SERIES_X.size && size.is_multiple_of(MIB));
        }
    }

    #[test]
    fn the_switch_overrides_the_growth() {
        let native = (3840, 2160);
        assert_eq!(wanted(&SERIES_X, Asked::Console, native), None);
        assert_eq!(wanted(&SERIES_X, Asked::Size(3000 * MIB), native), Some(3000 * MIB));
        assert_eq!(wanted(&SERIES_X, Asked::Size(3000 * MIB), (1280, 720)), Some(3000 * MIB));
        assert_eq!(wanted(&SERIES_X, Asked::Size(SERIES_X.size), native), None);
    }

    /// Run mt376's stop, as the report names it.
    #[test]
    fn the_stop_is_named_with_what_was_asked() {
        let note = out_of_memory_note(TARGET_ALLOCATOR, 0x1fe_0000, 0x1_0000, Some((2190 * MIB, 2199 * MIB)));
        assert!(note.contains("+0x71c2808 is out of memory: 33423360 bytes asked (aligned 0x10000)"));
        assert!(note.contains("2190 of its 2199 MiB in use"));
        assert!(note.contains("VICTORY_TARGET_POOL_MB"));
        let other = out_of_memory_note(0x71c1560, 64, 16, None);
        assert!(!other.contains("in use") && !other.contains("VICTORY_TARGET_POOL_MB"));
    }

    /// The stop is recognised by its place and bytes in an image, and the
    /// pool's use is read from the allocator only when it is of that class.
    #[test]
    fn the_stop_is_read_from_an_image() {
        let words = (TARGET_ALLOCATOR + 0x68).div_ceil(8);
        let mut image = vec![0u64; words];
        let base = image.as_mut_ptr() as usize;
        let end = base + words * 8;
        let at = base + OUT_OF_MEMORY;
        // SAFETY: inside `image`.
        unsafe {
            std::ptr::copy_nonoverlapping(OUT_OF_MEMORY_BYTES.as_ptr(), (at - 3) as *mut u8, 4);
        }
        let allocator = (base + TARGET_ALLOCATOR) as u64;
        // Not a pool allocator: named, nothing read from it.
        // SAFETY: `base..end` is `image`.
        let note = unsafe { describe_stop(at, base, end, allocator, 100, 16) }.unwrap();
        assert!(note.contains("+0x71c2808") && !note.contains("in use"));
        image[TARGET_ALLOCATOR / 8] = (base + POOL_ALLOCATOR_TABLE) as u64;
        image[(TARGET_ALLOCATOR + 0x58) / 8] = 2000 * MIB;
        image[(TARGET_ALLOCATOR + 0x60) / 8] = 2199 * MIB;
        // SAFETY: as above.
        let note = unsafe { describe_stop(at, base, end, allocator, 100, 16) }.unwrap();
        assert!(note.contains("2000 of its 2199 MiB in use"));
        // Another breakpoint, an allocator outside the image, other bytes.
        // SAFETY: as above.
        unsafe {
            assert_eq!(describe_stop(at + 1, base, end, allocator, 100, 16), None);
            let outside = describe_stop(at, base, end, 0x1000, 100, 16).unwrap();
            assert!(outside.contains("+0x1000 is out of memory") && !outside.contains("in use"));
            ((at - 3) as *mut u8).write(0x90);
            assert_eq!(describe_stop(at, base, end, allocator, 100, 16), None);
        }
    }
}
