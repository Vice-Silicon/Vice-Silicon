//! Native tests of the tiles call (unix call 11), through Wine's call table
//! as the DLL reaches it: heaps and sparse buffers are made with addresses,
//! pages map in any order and onto several heaps, the CPU and the GPU see
//! each other's writes through the heap's CPU address and the sparse
//! buffer, and mappings are ordered against our queue's work both ways
//! (committed by the call, and by the caller's own command buffers, held
//! until after the mapping was asked for).
//!
//! Run natively and as the Wine process runs (x86_64 under Rosetta):
//! `cargo test -p victorymsc-unix` and
//! `cargo test -p victorymsc-unix --target x86_64-apple-darwin`.
//! Without a Metal device, MTL4 queues or placement sparse buffers they are
//! skipped, unless `VICTORY_TEST_NO_SKIP=1`. Unmapped pages are never read:
//! a GPU fault restarts the GPU, which makes the whole display flicker.

use std::ffi::{CStr, c_char, c_void};
use std::time::Instant;

use crate::objc::{Id, objc_autoreleasePoolPop, objc_autoreleasePoolPush, objc_getClass};
use crate::residency::ResidencyParams;
use crate::tiles::*;

const PAGE: u64 = 65_536;
const WORDS: usize = (PAGE / 4) as usize;

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> Id;
}

const KERNEL: &CStr = cr#"
#include <metal_stdlib>
using namespace metal;
struct Args {
    device uint* dst;
    device const uint* src;
    uint count;
    uint value;
    uint spin;
    uint mask;
};
// dst[i] = src[i] (or value + i without src), after `spin` steps whose
// result the write depends on (mask is 0), so it lands at the end.
kernel void work(constant Args& a [[buffer(0)]], uint i [[thread_position_in_grid]]) {
    if (i >= a.count) return;
    uint acc = i;
    for (uint k = 0; k < a.spin; k++) {
        acc = acc * 1664525u + 1013904223u;
    }
    uint v = a.src != nullptr ? a.src[i] : a.value + i;
    a.dst[i] = v + (acc & a.mask);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Args {
    dst: u64,
    src: u64,
    count: u32,
    value: u32,
    spin: u32,
    mask: u32,
}

#[repr(C)]
struct Size {
    w: u64,
    h: u64,
    d: u64,
}

fn no_skip() -> bool {
    std::env::var("VICTORY_TEST_NO_SKIP").is_ok_and(|v| v == "1")
}

fn skip(why: &str) {
    assert!(!no_skip(), "VICTORY_TEST_NO_SKIP=1 but {why}");
    eprintln!("{why}: skipped");
}

/// Unix call 11 as Wine makes it.
fn call(p: &mut TilesParams) -> Result<(), String> {
    let f = crate::__wine_unix_call_funcs[crate::TILES_CALL];
    // SAFETY: the tests pass live objects and arrays.
    if unsafe { f((&raw mut *p).cast()) } == 0 {
        return Ok(());
    }
    let end = p.error.iter().position(|&b| b == 0).unwrap_or(256);
    Err(String::from_utf8_lossy(&p.error[..end]).into_owned())
}

fn params(op: u32) -> TilesParams {
    TilesParams {
        op,
        page: 0,
        device: 0,
        size: 0,
        heap: 0,
        buffer: 0,
        gpu: 0,
        cpu: 0,
        queue: 0,
        cmdbuf: 0,
        event: 0,
        after: 0,
        value: 0,
        timeout_ms: 0,
        ops: std::ptr::null(),
        op_count: 0,
        unmaps: std::ptr::null(),
        unmap_count: 0,
        error: [0; 256],
    }
}

struct Heap {
    heap: u64,
    buffer: u64,
    cpu: *mut u32,
    gpu: u64,
    size: u64,
}

impl Heap {
    /// Word `w` of page `page`.
    fn at(&self, page: u64, w: usize) -> *mut u32 {
        assert!(page * PAGE < self.size && w < WORDS);
        // SAFETY: inside the heap, as checked.
        unsafe { self.cpu.add(page as usize * WORDS + w) }
    }
}

struct Sparse {
    buffer: u64,
    gpu: u64,
}

/// A device, one queue of ours with a residency set, and the test kernel.
struct Gpu {
    device: Id,
    queue: Id,
    pso: Id,
    set: u64,
}

impl Gpu {
    fn get() -> Option<Gpu> {
        // SAFETY: Metal calls with their methods' signatures; the objects
        // made live for the test.
        unsafe {
            let device = MTLCreateSystemDefaultDevice();
            if device.is_null() {
                skip("no Metal device");
                return None;
            }
            let pool = objc_autoreleasePoolPush();
            let source = send!(
                objc_getClass(c"NSString".as_ptr()),
                c"stringWithUTF8String:",
                KERNEL.as_ptr() => *const c_char;
                -> Id
            );
            let mut error: Id = std::ptr::null_mut();
            let library = send!(
                device,
                c"newLibraryWithSource:options:error:",
                source => Id,
                std::ptr::null_mut::<c_void>() => Id,
                &raw mut error => *mut Id;
                -> Id
            );
            assert!(!library.is_null(), "the test kernel compiles");
            let name = send!(
                objc_getClass(c"NSString".as_ptr()),
                c"stringWithUTF8String:",
                c"work".as_ptr() => *const c_char;
                -> Id
            );
            let function = send!(library, c"newFunctionWithName:", name => Id; -> Id);
            let pso = send!(
                device,
                c"newComputePipelineStateWithFunction:error:",
                function => Id,
                &raw mut error => *mut Id;
                -> Id
            );
            assert!(!pso.is_null(), "the test kernel's pipeline");
            objc_autoreleasePoolPop(pool);
            let queue = send!(device, c"newCommandQueue"; -> Id);
            let gpu = Gpu {
                device,
                queue,
                pso,
                set: 0,
            };
            // Placement sparse buffers and MTL4 queues, or skip.
            let mut p = params(BUFFER_CREATE);
            p.device = device as u64;
            p.page = PAGE as u32;
            p.size = PAGE;
            if let Err(why) = call(&mut p) {
                skip(&format!("no placement sparse buffers ({why})"));
                return None;
            }
            send!(p.buffer as Id, c"release"; -> ());
            let mut p = params(EVENT);
            p.queue = queue as u64;
            if let Err(why) = call(&mut p) {
                skip(&format!("no MTL4 queue ({why})"));
                return None;
            }
            Some(gpu)
        }
    }

    /// Adds allocations to the queue's residency set, as our D3D12 does.
    fn resident(&mut self, add: &[u64]) {
        let mut p = ResidencyParams {
            device: self.device as u64,
            queue: self.queue as u64,
            set: self.set,
            add: add.as_ptr(),
            adds: add.len() as u64,
            remove: std::ptr::null(),
            removes: 0,
            error: [0; 256],
        };
        // SAFETY: live objects and arrays.
        unsafe { crate::residency::apply(&mut p) }.expect("residency");
        self.set = p.set;
    }

    fn heap(&mut self, size: u64) -> Heap {
        let mut p = params(HEAP_CREATE);
        p.device = self.device as u64;
        p.page = PAGE as u32;
        p.size = size;
        call(&mut p).expect("a placement heap");
        assert!(p.heap != 0 && p.buffer != 0 && p.cpu != 0 && p.gpu != 0);
        self.resident(&[p.heap]);
        Heap {
            heap: p.heap,
            buffer: p.buffer,
            cpu: p.cpu as *mut u32,
            gpu: p.gpu,
            size: p.size,
        }
    }

    fn sparse(&mut self, len: u64) -> Sparse {
        let mut p = params(BUFFER_CREATE);
        p.device = self.device as u64;
        p.page = PAGE as u32;
        p.size = len;
        call(&mut p).expect("a sparse buffer");
        assert!(p.buffer != 0 && p.gpu != 0);
        self.resident(&[p.buffer]);
        Sparse {
            buffer: p.buffer,
            gpu: p.gpu,
        }
    }

    /// A plain shared buffer of `words`, its CPU and GPU addresses.
    fn plain(&mut self, words: usize) -> (Id, *mut u32, u64) {
        // SAFETY: Metal calls with their methods' signatures.
        unsafe {
            let b = send!(
                self.device,
                c"newBufferWithLength:options:",
                (words * 4) as u64 => u64,
                0x100u64 => u64;
                -> Id
            );
            assert!(!b.is_null());
            self.resident(&[b as u64]);
            (
                b,
                send!(b, c"contents"; -> *mut c_void).cast(),
                send!(b, c"gpuAddress"; -> u64),
            )
        }
    }

    /// A command buffer of our queue, retained (released by [`Gpu::done`]).
    fn cmdbuf(&self) -> Id {
        // SAFETY: Metal calls with their methods' signatures.
        unsafe {
            let c = send!(self.queue, c"commandBufferWithUnretainedReferences"; -> Id);
            send!(c, c"retain"; -> Id)
        }
    }

    /// Encodes one dispatch of the test kernel into `cmdbuf`.
    fn dispatch(&self, cmdbuf: Id, args: Args) {
        // SAFETY: Metal calls with their methods' signatures; the bytes are
        // copied by `setBytes`.
        unsafe {
            let e = send!(cmdbuf, c"computeCommandEncoder"; -> Id);
            send!(e, c"setComputePipelineState:", self.pso => Id; -> ());
            send!(
                e,
                c"setBytes:length:atIndex:",
                (&raw const args).cast::<c_void>() => *const c_void,
                size_of::<Args>() as u64 => u64,
                0u64 => u64;
                -> ()
            );
            send!(
                e,
                c"dispatchThreads:threadsPerThreadgroup:",
                Size { w: u64::from(args.count), h: 1, d: 1 } => Size,
                Size { w: 64, h: 1, d: 1 } => Size;
                -> ()
            );
            send!(e, c"endEncoding"; -> ());
        }
    }

    fn commit(&self, cmdbuf: Id) {
        // SAFETY: a command buffer of ours.
        unsafe { send!(cmdbuf, c"commit"; -> ()) };
    }

    /// Waits for `cmdbuf`, checks it completed, and releases it.
    fn done(&self, cmdbuf: Id) {
        // SAFETY: a committed command buffer of ours.
        unsafe {
            send!(cmdbuf, c"waitUntilCompleted"; -> ());
            let status = send!(cmdbuf, c"status"; -> u64);
            assert_eq!(status, 4, "the command buffer completed");
            send!(cmdbuf, c"release"; -> ());
        }
    }

    /// One dispatch in a command buffer of its own, waited for.
    fn run(&self, args: Args) {
        let c = self.cmdbuf();
        self.dispatch(c, args);
        self.commit(c);
        self.done(c);
    }

    fn map(&self, sparse: &Sparse, ops: &[TileOp], unmaps: &[TileUnmap]) -> u64 {
        let mut p = params(MAP);
        p.queue = self.queue as u64;
        p.buffer = sparse.buffer;
        p.ops = ops.as_ptr();
        p.op_count = ops.len() as u64;
        p.unmaps = unmaps.as_ptr();
        p.unmap_count = unmaps.len() as u64;
        call(&mut p).expect("a mapping");
        p.value
    }

    fn map_ordered(
        &self,
        sparse: &Sparse,
        ops: &[TileOp],
        unmaps: &[TileUnmap],
        after: u64,
        signal: u64,
    ) {
        let mut p = params(MAP_ORDERED);
        p.queue = self.queue as u64;
        p.buffer = sparse.buffer;
        p.ops = ops.as_ptr();
        p.op_count = ops.len() as u64;
        p.unmaps = unmaps.as_ptr();
        p.unmap_count = unmaps.len() as u64;
        p.after = after;
        p.value = signal;
        call(&mut p).expect("an ordered mapping");
    }

    fn encode(&self, op: u32, cmdbuf: Id, value: u64) {
        let mut p = params(op);
        p.cmdbuf = cmdbuf as u64;
        p.value = value;
        call(&mut p).expect("a signal or wait in our command buffer");
    }

    fn wait(&self, value: u64, timeout_ms: u64) -> Result<(), String> {
        let mut p = params(WAIT);
        p.queue = self.queue as u64;
        p.value = value;
        p.timeout_ms = timeout_ms;
        call(&mut p)
    }

    fn event(&self) -> (u64, u64) {
        let mut p = params(EVENT);
        p.queue = self.queue as u64;
        call(&mut p).expect("the queue's event");
        (p.event, p.value)
    }

    fn release_heap(&self, h: Heap) {
        let mut p = params(HEAP_RELEASE);
        p.heap = h.heap;
        p.buffer = h.buffer;
        call(&mut p).expect("heap released");
    }

    fn release_sparse(&self, s: Sparse) {
        let mut p = params(BUFFER_RELEASE);
        p.buffer = s.buffer;
        call(&mut p).expect("buffer released");
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        let mut p = params(QUEUE_RELEASE);
        p.queue = self.queue as u64;
        let _ = call(&mut p);
    }
}

fn op(buffer_page: u64, heap: &Heap, heap_page: u64, count: u64) -> TileOp {
    TileOp {
        buffer_page,
        heap: heap.heap,
        heap_page,
        count,
    }
}

/// The word the CPU puts at word `w` of heap page `page` (`tag` tells heaps apart).
fn pattern(tag: u32, page: u64, w: usize) -> u32 {
    (tag << 28) | ((page as u32) << 20) | w as u32
}

fn read(p: *mut u32) -> u32 {
    // SAFETY: the tests read words of their own live buffers.
    unsafe { p.read_volatile() }
}

fn write(p: *mut u32, v: u32) {
    // SAFETY: the tests write words of their own live buffers.
    unsafe { p.write_volatile(v) }
}

#[test]
fn heaps_and_sparse_buffers_are_made_with_addresses() {
    let Some(mut gpu) = Gpu::get() else { return };
    let h = gpu.heap(PAGE * 16 + 1);
    assert_eq!(h.size, PAGE * 17, "rounded up to the page");
    assert_eq!(h.gpu % PAGE, 0, "the heap's buffer starts on a page");
    for page in 0..17 {
        write(h.at(page, 7), pattern(1, page, 7));
    }
    for page in 0..17 {
        assert_eq!(read(h.at(page, 7)), pattern(1, page, 7));
    }
    let s = gpu.sparse(1 << 30);
    assert_eq!(s.gpu % PAGE, 0, "the sparse buffer starts on a page");
    // SAFETY: a live buffer.
    let len = unsafe { send!(s.buffer as Id, c"length"; -> u64) };
    assert_eq!(len, 1 << 30);
    // Sizes the D3D12 side and the arena would ask for (reported only).
    for gib in [4u64, 64, 128] {
        let mut p = params(BUFFER_CREATE);
        p.device = gpu.device as u64;
        p.page = PAGE as u32;
        p.size = gib << 30;
        match call(&mut p) {
            Ok(()) => {
                eprintln!("a sparse buffer of {gib} GiB: made");
                gpu.release_sparse(Sparse {
                    buffer: p.buffer,
                    gpu: p.gpu,
                });
            }
            Err(why) => eprintln!("a sparse buffer of {gib} GiB: {why}"),
        }
    }
    // Refusals say why.
    let mut p = params(HEAP_CREATE);
    p.device = gpu.device as u64;
    p.page = 4096;
    p.size = PAGE;
    assert!(call(&mut p).unwrap_err().contains("sparse page"));
    let mut p = params(MAP_ORDERED);
    p.queue = gpu.queue as u64;
    p.buffer = s.buffer;
    p.after = 5;
    p.value = 5;
    assert!(call(&mut p).is_err(), "a signal not above its wait");
    gpu.release_sparse(s);
    gpu.release_heap(h);
}

#[test]
fn the_gpu_reads_cpu_writes_through_pages_mapped_in_any_order() {
    let Some(mut gpu) = Gpu::get() else { return };
    let h = gpu.heap(PAGE * 4);
    let s = gpu.sparse(PAGE * 8);
    for page in 0..4 {
        for w in 0..WORDS {
            write(h.at(page, w), pattern(1, page, w));
        }
    }
    // Buffer pages 2..6 onto heap pages 3, 1, 2, 0.
    let order = [3u64, 1, 2, 0];
    let ops: Vec<TileOp> = order
        .iter()
        .enumerate()
        .map(|(i, &hp)| op(2 + i as u64, &h, hp, 1))
        .collect();
    let v = gpu.map(&s, &ops, &[]);
    assert!(v > 0);
    let (_, out, out_gpu) = gpu.plain(WORDS * 4);
    gpu.run(Args {
        dst: out_gpu,
        src: s.gpu + 2 * PAGE,
        count: (WORDS * 4) as u32,
        ..Args::default()
    });
    for (i, &hp) in order.iter().enumerate() {
        for w in (0..WORDS).step_by(97).chain([WORDS - 1]) {
            // SAFETY: inside `out`.
            let got = read(unsafe { out.add(i * WORDS + w) });
            assert_eq!(got, pattern(1, hp, w), "buffer page {} word {w}", 2 + i);
        }
    }
    // The CPU writes again, between submissions: the GPU sees it, no copy.
    write(h.at(1, 5), 0xdead_beef);
    gpu.run(Args {
        dst: out_gpu,
        src: s.gpu + 3 * PAGE,
        count: WORDS as u32,
        ..Args::default()
    });
    // SAFETY: inside `out`.
    assert_eq!(read(unsafe { out.add(5) }), 0xdead_beef);
    gpu.release_sparse(s);
    gpu.release_heap(h);
}

#[test]
fn the_cpu_reads_gpu_writes_at_the_heap_address() {
    let Some(mut gpu) = Gpu::get() else { return };
    let h = gpu.heap(PAGE * 4);
    let s = gpu.sparse(PAGE * 4);
    for page in 0..4 {
        for w in 0..WORDS {
            write(h.at(page, w), 0);
        }
    }
    // Buffer pages 0..4 onto heap pages 2, 0, 3, 1, in two runs.
    gpu.map(&s, &[op(0, &h, 2, 1), op(1, &h, 0, 1)], &[]);
    gpu.map(&s, &[op(2, &h, 3, 1), op(3, &h, 1, 1)], &[]);
    gpu.run(Args {
        dst: s.gpu,
        count: (WORDS * 4) as u32,
        value: 1000,
        ..Args::default()
    });
    for (bp, hp) in [(0usize, 2u64), (1, 0), (2, 3), (3, 1)] {
        for w in (0..WORDS).step_by(101).chain([WORDS - 1]) {
            assert_eq!(
                read(h.at(hp, w)),
                1000 + (bp * WORDS + w) as u32,
                "heap page {hp} word {w}"
            );
        }
    }
    // Through the heap's own buffer too: the GPU address of the heap.
    let (_, out, out_gpu) = gpu.plain(WORDS);
    gpu.run(Args {
        dst: out_gpu,
        src: h.gpu + 2 * PAGE,
        count: WORDS as u32,
        ..Args::default()
    });
    // SAFETY: inside `out`.
    let got = read(unsafe { out.add(9) });
    assert_eq!(got, 1009, "heap page 2 = buffer page 0");
    gpu.release_sparse(s);
    gpu.release_heap(h);
}

#[test]
fn unmaps_come_before_maps_and_remaps_reach_the_next_work() {
    let Some(mut gpu) = Gpu::get() else { return };
    let a = gpu.heap(PAGE * 2);
    let b = gpu.heap(PAGE * 2);
    let s = gpu.sparse(PAGE * 4);
    for page in 0..2 {
        for w in 0..WORDS {
            write(a.at(page, w), pattern(1, page, w));
            write(b.at(page, w), pattern(2, page, w));
        }
    }
    let (_, out, out_gpu) = gpu.plain(WORDS * 2);
    let read_pages = |at: u64, pages: u32| {
        gpu.run(Args {
            dst: out_gpu,
            src: s.gpu + at * PAGE,
            count: pages * WORDS as u32,
            ..Args::default()
        });
    };
    gpu.map(&s, &[op(0, &a, 0, 2)], &[]);
    read_pages(0, 2);
    // SAFETY: inside `out`.
    assert_eq!(read(unsafe { out.add(WORDS + 3) }), pattern(1, 1, 3));
    // Unmap both, then map page 1 onto b's page 0 in the same call: the
    // unmap comes first, so the map stands.
    gpu.map(
        &s,
        &[op(1, &b, 0, 1)],
        &[TileUnmap {
            buffer_page: 0,
            count: 2,
        }],
    );
    read_pages(1, 1);
    // SAFETY: inside `out`.
    assert_eq!(read(unsafe { out.add(3) }), pattern(2, 0, 3));
    // A run of pages mapped by one op: buffer pages 2..4 onto b's 0..2.
    gpu.map(&s, &[op(2, &b, 0, 2)], &[]);
    read_pages(2, 2);
    // SAFETY: inside `out`.
    unsafe {
        assert_eq!(read(out.add(4)), pattern(2, 0, 4));
        assert_eq!(read(out.add(WORDS + 4)), pattern(2, 1, 4));
    }
    gpu.release_sparse(s);
    gpu.release_heap(a);
    gpu.release_heap(b);
}

#[test]
fn one_call_maps_pages_of_several_heaps() {
    let Some(mut gpu) = Gpu::get() else { return };
    let a = gpu.heap(PAGE * 2);
    let b = gpu.heap(PAGE * 2);
    let s = gpu.sparse(PAGE * 4);
    for page in 0..2 {
        for w in 0..WORDS {
            write(a.at(page, w), pattern(1, page, w));
            write(b.at(page, w), pattern(2, page, w));
        }
    }
    // a, a, b, a: three runs by heap in one call.
    let plan = [(1u32, 1u64), (1, 0), (2, 1), (1, 1)];
    let ops: Vec<TileOp> = plan
        .iter()
        .enumerate()
        .map(|(i, &(tag, hp))| op(i as u64, if tag == 1 { &a } else { &b }, hp, 1))
        .collect();
    gpu.map(&s, &ops, &[]);
    let (_, out, out_gpu) = gpu.plain(WORDS * 4);
    gpu.run(Args {
        dst: out_gpu,
        src: s.gpu,
        count: (WORDS * 4) as u32,
        ..Args::default()
    });
    for (i, &(tag, hp)) in plan.iter().enumerate() {
        for w in [0, 1234, WORDS - 1] {
            // SAFETY: inside `out`.
            let got = read(unsafe { out.add(i * WORDS + w) });
            assert_eq!(got, pattern(tag, hp, w), "buffer page {i} word {w}");
        }
    }
    gpu.release_sparse(s);
    gpu.release_heap(a);
    gpu.release_heap(b);
}

/// Steps of the test kernel's loop that make a dispatch take tens of
/// milliseconds, so work and mappings would overlap if they were not
/// ordered.
const SPIN: u32 = 8_000_000;

/// What heap pages hold where no round wrote.
const SENTINEL: u32 = 0x05e4_71e1;

/// Words a spinning dispatch writes (each iteration its own word).
const SLOW_WORDS: u32 = 256;

/// After the work, heap page `k % 2` holds iteration k's words and the
/// other page still holds its sentinel there.
fn check_alternation(h: &Heap, rounds: u32) {
    for k in 0..rounds {
        let base = (k * SLOW_WORDS) as usize;
        let page = u64::from(k % 2);
        for w in [0, SLOW_WORDS as usize - 1] {
            assert_eq!(
                read(h.at(page, base + w)),
                k * 1000 + w as u32,
                "round {k}: its write reached the page mapped when it ran"
            );
            assert_eq!(
                read(h.at(1 - page, base + w)),
                SENTINEL,
                "round {k}: nothing reached the page mapped before or after it"
            );
        }
    }
}

#[test]
fn a_mapping_waits_for_the_work_before_it_and_the_work_after_waits_for_it() {
    let Some(mut gpu) = Gpu::get() else { return };
    let h = gpu.heap(PAGE * 2);
    let s = gpu.sparse(PAGE);
    for page in 0..2 {
        for w in 0..WORDS {
            write(h.at(page, w), SENTINEL);
        }
    }
    let scratch = gpu.plain(SLOW_WORDS as usize).2;
    let start = Instant::now();
    gpu.run(Args {
        dst: scratch,
        count: SLOW_WORDS,
        spin: SPIN,
        ..Args::default()
    });
    eprintln!("one spinning dispatch: {:?}", start.elapsed());
    gpu.map(&s, &[op(0, &h, 0, 1)], &[]);
    // Round k writes through buffer page 0 while it is mapped onto heap
    // page k % 2; the remap after it is asked for at once, with no wait on
    // the CPU, and the next round is committed right behind it.
    let rounds = 8;
    let mut cmdbufs = Vec::new();
    let mut last = 0;
    for k in 0..rounds {
        let c = gpu.cmdbuf();
        gpu.dispatch(
            c,
            Args {
                dst: s.gpu + u64::from(k * SLOW_WORDS) * 4,
                count: SLOW_WORDS,
                value: k * 1000,
                spin: SPIN,
                ..Args::default()
            },
        );
        gpu.commit(c);
        cmdbufs.push(c);
        last = gpu.map(&s, &[op(0, &h, u64::from((k + 1) % 2), 1)], &[]);
    }
    for c in cmdbufs {
        gpu.done(c);
    }
    gpu.wait(last, 5000).expect("the last mapping");
    check_alternation(&h, rounds);
    gpu.release_sparse(s);
    gpu.release_heap(h);
}

/// As above, with the order made by our own command buffers' signals and
/// waits ([`MAP_ORDERED`], [`CMDBUF_SIGNAL`], [`CMDBUF_WAIT`]); with
/// `held`, every command buffer is committed only after all the mappings
/// were asked for (held launches).
fn ordered_by_our_command_buffers(held: bool) {
    let Some(mut gpu) = Gpu::get() else { return };
    let h = gpu.heap(PAGE * 2);
    let s = gpu.sparse(PAGE);
    for page in 0..2 {
        for w in 0..WORDS {
            write(h.at(page, w), SENTINEL);
        }
    }
    // Values continue from wherever the queue's event is.
    let (_, base) = gpu.event();
    let first = base + 1;
    gpu.map_ordered(&s, &[op(0, &h, 0, 1)], &[], 0, first);
    let rounds = 8u64;
    let after = |k: u64| first + 1 + 2 * k;
    let signal = |k: u64| first + 2 + 2 * k;
    let mut cmdbufs = Vec::new();
    for k in 0..rounds {
        let c = gpu.cmdbuf();
        gpu.encode(CMDBUF_WAIT, c, if k == 0 { first } else { signal(k - 1) });
        gpu.dispatch(
            c,
            Args {
                dst: s.gpu + k * u64::from(SLOW_WORDS) * 4,
                count: SLOW_WORDS,
                value: k as u32 * 1000,
                spin: SPIN,
                ..Args::default()
            },
        );
        gpu.encode(CMDBUF_SIGNAL, c, after(k));
        if !held {
            gpu.commit(c);
        }
        cmdbufs.push(c);
        gpu.map_ordered(&s, &[op(0, &h, (k + 1) % 2, 1)], &[], after(k), signal(k));
    }
    if held {
        for &c in &cmdbufs {
            gpu.commit(c);
        }
    }
    for c in cmdbufs {
        gpu.done(c);
    }
    gpu.wait(signal(rounds - 1), 5000)
        .expect("the last mapping");
    assert_eq!(gpu.event().1, signal(rounds - 1));
    check_alternation(&h, rounds as u32);
    gpu.release_sparse(s);
    gpu.release_heap(h);
}

#[test]
fn ordered_mappings_follow_our_command_buffers() {
    ordered_by_our_command_buffers(false);
}

#[test]
fn ordered_mappings_follow_held_command_buffers() {
    ordered_by_our_command_buffers(true);
}

#[test]
fn waits_time_out_and_mappings_keep_what_they_name() {
    let Some(mut gpu) = Gpu::get() else { return };
    let (event, at) = gpu.event();
    assert_ne!(event, 0);
    let start = Instant::now();
    assert!(gpu.wait(at + 1000, 20).is_err(), "a value nobody signals");
    assert!(start.elapsed().as_millis() < 2000);
    // The caller lets go of the heap and the buffer right after asking for
    // the mapping; the mapping keeps them until it is done.
    let h = gpu.heap(PAGE);
    let s = gpu.sparse(PAGE);
    let (heap, buffer) = (h.heap, s.buffer);
    // SAFETY: live objects; retain counts only compared, never relied on.
    let before = unsafe { send!(heap as Id, c"retainCount"; -> u64) };
    let v = gpu.map(&s, &[op(0, &h, 0, 1)], &[]);
    // SAFETY: as above.
    let during = unsafe { send!(heap as Id, c"retainCount"; -> u64) };
    assert!(during > before, "the mapping keeps the heap");
    gpu.wait(v, 5000).expect("the mapping");
    // SAFETY: as above.
    let after = unsafe { send!(heap as Id, c"retainCount"; -> u64) };
    assert!(after < during, "and lets go once it is done");
    let v = gpu.map(&s, &[op(0, &h, 0, 1)], &[]);
    gpu.release_sparse(s);
    gpu.release_heap(h);
    let _ = (heap, buffer);
    gpu.wait(v, 5000).expect("the mapping of released objects");
    // The queue's state goes with what it kept (Drop).
}

#[test]
fn unmapped_pages_read_zero_and_never_reach_their_old_heap_page() {
    let Some(mut gpu) = Gpu::get() else { return };
    let h = gpu.heap(PAGE * 2);
    let s = gpu.sparse(PAGE * 20);
    for page in 0..2 {
        for w in 0..WORDS {
            write(h.at(page, w), pattern(1, page, w));
        }
    }
    let (_, out, out_gpu) = gpu.plain(WORDS * 18);
    let read_pages = |at: u64, pages: u32| {
        gpu.run(Args {
            dst: out_gpu,
            src: s.gpu + at * PAGE,
            count: pages * WORDS as u32,
            ..Args::default()
        });
    };
    gpu.map(&s, &[op(0, &h, 0, 1), op(1, &h, 1, 1)], &[]);
    read_pages(0, 2);
    // SAFETY: inside `out`.
    assert_eq!(read(unsafe { out.add(WORDS + 8) }), pattern(1, 1, 8));
    gpu.map(
        &s,
        &[],
        &[TileUnmap {
            buffer_page: 0,
            count: 1,
        }],
    );
    // Later command buffers, some well after the unmap, read zero where
    // the old heap page now holds other data.
    for round in 0..5u32 {
        for w in 0..WORDS {
            write(h.at(0, w), 0x7700_0000 | round << 16 | w as u32);
        }
        read_pages(0, 2);
        for w in [0, 77, WORDS - 1] {
            // SAFETY: inside `out`.
            assert_eq!(read(unsafe { out.add(w) }), 0, "round {round} word {w}");
            // SAFETY: inside `out`.
            assert_eq!(read(unsafe { out.add(WORDS + w) }), pattern(1, 1, w));
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // A run longer than the zero heap: pages 1..19 (with 1 mapped before).
    gpu.map(
        &s,
        &[],
        &[TileUnmap {
            buffer_page: 1,
            count: 18,
        }],
    );
    for w in 0..WORDS {
        write(h.at(1, w), 0x6600_0000 | w as u32);
    }
    read_pages(1, 18);
    // SAFETY: inside `out`.
    let all = unsafe { std::slice::from_raw_parts(out, WORDS * 18) };
    assert!(all.iter().all(|&v| v == 0), "18 unmapped pages read zero");
    // The zero pages stay zero: mapped again, the heap page reads as the CPU wrote it.
    gpu.map(&s, &[op(1, &h, 1, 1)], &[]);
    read_pages(1, 1);
    // SAFETY: inside `out`.
    assert_eq!(read(unsafe { out.add(5) }), 0x6600_0005);
    gpu.release_sparse(s);
    gpu.release_heap(h);
}

/// Words each pipelined read copies.
const READ_WORDS: usize = 1024;

/// Page 0 of a sparse buffer cycles through heap page 0, heap page 1 and
/// unmapped, remapped after every read with no wait on the CPU; every read
/// must see exactly the page mapped when it was committed. `ordered` takes
/// [`MAP_ORDERED`] with the signal at the end of each read's command
/// buffer and the wait at the start of the next; else [`MAP`].
fn remaps_between_pipelined_reads(ordered: bool) {
    let Some(mut gpu) = Gpu::get() else { return };
    let h = gpu.heap(PAGE * 2);
    let s = gpu.sparse(PAGE);
    for page in 0..2 {
        for w in 0..WORDS {
            write(h.at(page, w), 0xA000_0000 | (page as u32) << 24 | w as u32);
        }
    }
    let expect = |k: usize, w: usize| match k % 3 {
        0 => 0xA000_0000 | w as u32,
        1 => 0xA100_0000 | w as u32,
        _ => 0,
    };
    let rounds = 300usize;
    let (_, out, out_gpu) = gpu.plain(READ_WORDS * rounds);
    let (_, base) = gpu.event();
    let mut value = base;
    let mut next = || {
        value += 1;
        value
    };
    let first = next();
    gpu.map_ordered(&s, &[op(0, &h, 0, 1)], &[], 0, first);
    let mut waited = first;
    let mut cmdbufs = Vec::new();
    let mut last = first;
    let start = Instant::now();
    for k in 0..rounds {
        let c = gpu.cmdbuf();
        if ordered {
            gpu.encode(CMDBUF_WAIT, c, waited);
        }
        gpu.dispatch(
            c,
            Args {
                dst: out_gpu + (k * READ_WORDS * 4) as u64,
                src: s.gpu,
                count: READ_WORDS as u32,
                // Every seventh read lingers, so reads and remaps overlap at
                // different points.
                spin: if k % 7 == 3 { 200_000 } else { 0 },
                ..Args::default()
            },
        );
        let (ops, unmaps): (Vec<TileOp>, Vec<TileUnmap>) = match (k + 1) % 3 {
            0 => (vec![op(0, &h, 0, 1)], vec![]),
            1 => (vec![op(0, &h, 1, 1)], vec![]),
            _ => (
                vec![],
                vec![TileUnmap {
                    buffer_page: 0,
                    count: 1,
                }],
            ),
        };
        if ordered {
            let after = next();
            gpu.encode(CMDBUF_SIGNAL, c, after);
            gpu.commit(c);
            let signal = next();
            gpu.map_ordered(&s, &ops, &unmaps, after, signal);
            waited = signal;
            last = signal;
        } else {
            gpu.commit(c);
            last = gpu.map(&s, &ops, &unmaps);
        }
        cmdbufs.push(c);
    }
    for c in cmdbufs {
        gpu.done(c);
    }
    gpu.wait(last, 5000).expect("the last mapping");
    eprintln!(
        "{rounds} reads with a remap after each ({}): {:?}",
        if ordered { "ordered" } else { "self-ordered" },
        start.elapsed()
    );
    // SAFETY: inside `out`.
    let all = unsafe { std::slice::from_raw_parts(out, READ_WORDS * rounds) };
    let stale = (0..rounds)
        .flat_map(|k| (0..READ_WORDS).map(move |w| (k, w)))
        .filter(|&(k, w)| all[k * READ_WORDS + w] != expect(k, w))
        .count();
    assert_eq!(stale, 0, "stale words of {}", rounds * READ_WORDS);
    gpu.release_sparse(s);
    gpu.release_heap(h);
}

#[test]
fn remaps_between_pipelined_reads_are_never_stale() {
    remaps_between_pipelined_reads(false);
}

#[test]
fn ordered_remaps_between_pipelined_reads_are_never_stale() {
    remaps_between_pipelined_reads(true);
}

/// D3D12's `D3D12_TILE_RANGE_FLAG_REUSE_SINGLE_TILE`: many buffer pages onto
/// one heap page, sent as one op of count 1 per buffer page (Metal's map
/// mode always walks the heap in step with the buffer, so a repeat is split
/// into such ops in any case; they are cheap). Reads only: GPU writes to
/// one heap page through two buffer pages are not coherent (spike B4).
#[test]
fn many_buffer_pages_read_one_heap_page() {
    let Some(mut gpu) = Gpu::get() else { return };
    let h = gpu.heap(PAGE * 2);
    let pages = 4096u64;
    let s = gpu.sparse(PAGE * pages);
    for w in 0..WORDS {
        write(h.at(1, w), pattern(3, 1, w));
    }
    let ops: Vec<TileOp> = (0..pages).map(|bp| op(bp, &h, 1, 1)).collect();
    let start = Instant::now();
    let v = gpu.map(&s, &ops, &[]);
    let asked = start.elapsed();
    gpu.wait(v, 5000).expect("the mapping");
    eprintln!(
        "{pages} one-page ops onto one heap page: {asked:?} to ask, {:?} until done",
        start.elapsed()
    );
    let (_, out, out_gpu) = gpu.plain(WORDS * 8);
    for at in [0, 1, 2, 777, pages - 8] {
        gpu.run(Args {
            dst: out_gpu,
            src: s.gpu + at * PAGE,
            count: (WORDS * 8) as u32,
            ..Args::default()
        });
        for i in 0..8 {
            for w in [0, 4321, WORDS - 1] {
                // SAFETY: inside `out`.
                let got = read(unsafe { out.add(i * WORDS + w) });
                assert_eq!(
                    got,
                    pattern(3, 1, w),
                    "buffer page {} word {w}",
                    at as usize + i
                );
            }
        }
    }
    gpu.release_sparse(s);
    gpu.release_heap(h);
}
