//! Metal host GPU backend for Apple Silicon unified memory (Route A.5, issue #221, `docs/backend.md`).
//!
//! Under Wine on macOS, talks to Metal via `winemetal` (DXMT's builtin DLL),
//! enabling zero-copy title buffers (`newBufferWithBytesNoCopy`) on Apple Silicon unified memory.

use std::sync::{Mutex, OnceLock};
use victory_metal::render::Chain;
use victory_metal::{
    CmdBase, CmdCopyBuffer, CmdMemoryBarrier, CommandBufferStatus, Handle, STORAGE_PRIVATE,
    STORAGE_SHARED, Winemetal, blit, compute, scope,
};
use crate::backend::{
    BackendKind, BufferState, HostBackend, HostCommands, HostGpu, HostMemory, TitleBuffer,
};
use crate::host::MeshSupport;

/// A host buffer allocated or wrapped by Metal.
pub(crate) struct MetalBuffer {
    wm: &'static Winemetal,
    pub(crate) handle: Handle,
    pub(crate) gpu_address: u64,
    pub(crate) size: u64,
    pub(crate) cpu_ptr: *mut u8,
}

impl std::fmt::Debug for MetalBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MetalBuffer")
            .field("handle", &self.handle)
            .field("gpu_address", &self.gpu_address)
            .field("size", &self.size)
            .field("cpu_ptr", &self.cpu_ptr)
            .finish()
    }
}

impl Drop for MetalBuffer {
    fn drop(&mut self) {
        if self.handle != 0 {
            // SAFETY: releasing our winemetal buffer handle.
            unsafe { (self.wm.NSObject_release)(self.handle) };
        }
    }
}

// SAFETY: Metal buffer handles and CPU addresses can be sent across threads.
unsafe impl Send for MetalBuffer {}
// SAFETY: Metal buffer handles and CPU addresses can be shared across threads.
unsafe impl Sync for MetalBuffer {}

/// Keeps an in-place Metal title buffer resident on the GPU.
///
/// On Apple Silicon unified memory, buffers created via `newBufferWithBytesNoCopy`
/// reside directly in unified memory.
#[derive(Debug, Clone)]
pub(crate) struct MetalResidency {
    _resident: bool,
}

/// A quiet token holding off Metal submissions while active.
pub(crate) struct MetalQuiet<'a> {
    _host: &'a MetalHost,
}

#[derive(Debug, Clone)]
enum MetalOp {
    CopyBuffer {
        src: Handle,
        src_offset: u64,
        dst: Handle,
        dst_offset: u64,
        bytes: u64,
    },
    MemoryBarrier {
        scope: u8,
    },
}

#[derive(Default)]
struct MetalListState {
    closed: bool,
    ops: Vec<MetalOp>,
}

/// Command list recorded for Metal execution.
pub(crate) struct MetalList {
    wm: &'static Winemetal,
    state: Mutex<MetalListState>,
}

impl MetalList {
    fn new(wm: &'static Winemetal) -> Self {
        MetalList {
            wm,
            state: Mutex::new(MetalListState::default()),
        }
    }

    fn retain(&self, handle: Handle) {
        if handle != 0 {
            // SAFETY: handle is a live winemetal object borrowed for recording.
            unsafe { (self.wm.NSObject_retain)(handle) };
        }
    }

    fn push_barrier(&self, mask: u8) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            return;
        }
        if let Some(MetalOp::MemoryBarrier { scope: prev }) = state.ops.last_mut() {
            *prev |= mask;
            return;
        }
        state.ops.push(MetalOp::MemoryBarrier { scope: mask });
    }
}

impl Drop for MetalList {
    fn drop(&mut self) {
        let ops = std::mem::take(&mut self.state.get_mut().unwrap_or_else(|e| e.into_inner()).ops);
        for op in ops {
            if let MetalOp::CopyBuffer { src, dst, .. } = op {
                // SAFETY: releasing the handles retained when the copy was recorded.
                unsafe {
                    if src != 0 {
                        (self.wm.NSObject_release)(src);
                    }
                    if dst != 0 {
                        (self.wm.NSObject_release)(dst);
                    }
                }
            }
        }
    }
}

/// The Metal host GPU backend.
pub(crate) struct MetalHost {
    pub(crate) wm: &'static Winemetal,
    pub(crate) device: Handle,
    pub(crate) queue: Handle,
    backend: BackendKind,
}

impl MetalHost {
    /// Attempts to initialize the Metal host backend via `winemetal.dll`.
    /// Returns `None` if `winemetal` is unavailable (e.g. on Windows without Wine,
    /// or on Wine without DXMT winemetal).
    pub(crate) fn new() -> Option<Self> {
        let wm = Winemetal::get()?;
        let device = wm.default_device()?;
        // SAFETY: winemetal call creating a new command queue on our retained device.
        let queue = unsafe { (wm.MTLDevice_newCommandQueue)(device, 16) };
        if queue == 0 {
            // SAFETY: releasing device handle if queue creation failed.
            unsafe { (wm.NSObject_release)(device) };
            return None;
        }
        Some(MetalHost {
            wm,
            device,
            queue,
            backend: BackendKind::Metal,
        })
    }

    /// Allocates a host Metal buffer reusing [`Winemetal::new_buffer`].
    fn alloc_buffer(&self, size: u64, options: u64) -> Option<MetalBuffer> {
        let len = size.max(1);
        let (handle, gpu_address, cpu_ptr) = self.wm.new_buffer(self.device, len, options)?;
        Some(MetalBuffer {
            wm: self.wm,
            handle,
            gpu_address,
            size: len,
            cpu_ptr,
        })
    }
}

impl Drop for MetalHost {
    fn drop(&mut self) {
        // SAFETY: releasing device and command queue handles if allocated.
        unsafe {
            if self.queue != 0 {
                (self.wm.NSObject_release)(self.queue);
            }
            if self.device != 0 {
                (self.wm.NSObject_release)(self.device);
            }
        }
    }
}

// SAFETY: Metal device and queue handles in winemetal are safe to send between threads.
unsafe impl Send for MetalHost {}
// SAFETY: Metal device and queue handles in winemetal are safe to share between threads.
unsafe impl Sync for MetalHost {}

impl HostBackend for MetalHost {
    fn kind(&self) -> BackendKind {
        self.backend
    }
}

impl HostGpu for MetalHost {
    type List = MetalList;
    type Error = &'static str;
    type Quiet<'a> = MetalQuiet<'a> where Self: 'a;

    fn mesh_support(&self) -> MeshSupport {
        // Apple Silicon Metal 3 (Family 7+) supports mesh & object shaders
        // and full SM 6.6 equivalent through the Metal Shader Converter.
        MeshSupport {
            mesh_shaders: Some(true),
            shader_model_6_6: Some(true),
        }
    }

    fn wave32(&self) -> bool {
        // Apple Silicon GPUs execute in SIMDgroups of 32 threads.
        true
    }

    fn heap_atomics64(&self) -> bool {
        // Apple Silicon GPUs support 64-bit atomics in device memory.
        true
    }

    fn new_list(&self) -> Result<Self::List, Self::Error> {
        Ok(MetalList::new(self.wm))
    }

    fn quiet(&self) -> Option<Self::Quiet<'_>> {
        Some(MetalQuiet { _host: self })
    }

    fn execute(&self, runs: &[&Self::List]) {
        let mut all_ops = Vec::new();
        for run in runs {
            let state = run.state.lock().unwrap_or_else(|e| e.into_inner());
            if !state.ops.is_empty() {
                all_ops.extend(state.ops.iter().cloned());
            }
        }
        if all_ops.is_empty() {
            return;
        }

        // SAFETY: winemetal calls on our live queue and retained buffer handles; the
        // autorelease pool spans command buffer/encoder creation and status inspection.
        unsafe {
            let pool = (self.wm.NSAutoreleasePool_alloc_init)();
            let cmdbuf = (self.wm.MTLCommandQueue_commandBuffer)(self.queue);
            if cmdbuf != 0 {
                let flush_blit = |chain: &mut Chain| {
                    if let Some(first) = chain.link() {
                        let enc = (self.wm.MTLCommandBuffer_blitCommandEncoder)(cmdbuf);
                        if enc != 0 {
                            (self.wm.MTLBlitCommandEncoder_encodeCommands)(enc, first);
                            (self.wm.MTLCommandEncoder_endEncoding)(enc);
                        }
                    }
                    *chain = Chain::default();
                };

                let mut blit_chain = Chain::default();
                for op in all_ops {
                    match op {
                        MetalOp::CopyBuffer {
                            src,
                            src_offset,
                            dst,
                            dst_offset,
                            bytes,
                        } => {
                            blit_chain.push(CmdCopyBuffer {
                                base: CmdBase::new(blit::COPY_BUFFER_TO_BUFFER),
                                src,
                                src_offset,
                                dst,
                                dst_offset,
                                length: bytes,
                            });
                        }
                        MetalOp::MemoryBarrier { scope: mask } => {
                            flush_blit(&mut blit_chain);
                            let enc = (self.wm.MTLCommandBuffer_computeCommandEncoder)(cmdbuf, false);
                            if enc != 0 {
                                let barrier = CmdMemoryBarrier {
                                    base: CmdBase::new(compute::MEMORY_BARRIER),
                                    scope: mask,
                                };
                                (self.wm.MTLComputeCommandEncoder_encodeCommands)(enc, &barrier.base);
                                (self.wm.MTLCommandEncoder_endEncoding)(enc);
                            }
                        }
                    }
                }
                flush_blit(&mut blit_chain);

                (self.wm.MTLCommandBuffer_commit)(cmdbuf);
                (self.wm.MTLCommandBuffer_waitUntilCompleted)(cmdbuf);
                let status = (self.wm.MTLCommandBuffer_status)(cmdbuf);
                if status != CommandBufferStatus::Completed {
                    let detail = self.wm.command_buffer_error(cmdbuf);
                    tracing::warn!(?status, error = ?detail, "Metal command buffer did not complete");
                }
            }
            (self.wm.NSObject_release)(pool);
        }
    }
}

impl HostCommands for MetalList {
    type Buffer = MetalBuffer;

    fn copy_buffer(
        &self,
        dst: &Self::Buffer,
        dst_offset: u64,
        src: &Self::Buffer,
        src_offset: u64,
        bytes: u64,
    ) {
        if bytes == 0 || src.handle == 0 || dst.handle == 0 {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            return;
        }
        self.retain(src.handle);
        self.retain(dst.handle);
        state.ops.push(MetalOp::CopyBuffer {
            src: src.handle,
            src_offset,
            dst: dst.handle,
            dst_offset,
            bytes,
        });
    }

    fn copy_whole_buffer(&self, dst: &Self::Buffer, src: &Self::Buffer) {
        let bytes = dst.size.min(src.size);
        self.copy_buffer(dst, 0, src, 0, bytes);
    }

    fn uav_barrier(&self) {
        self.push_barrier(scope::BUFFERS | scope::TEXTURES);
    }

    fn buffer_barriers(
        &self,
        transitions: &[(&Self::Buffer, BufferState, BufferState)],
        with_uav: bool,
    ) {
        let needs_barrier = with_uav || transitions.iter().any(|(_, before, after)| before != after);
        if !needs_barrier {
            return;
        }
        let mask = if with_uav {
            scope::BUFFERS | scope::TEXTURES
        } else {
            scope::BUFFERS
        };
        self.push_barrier(mask);
    }

    fn close(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
    }
}

impl HostMemory for MetalHost {
    type Buffer = MetalBuffer;
    type Residency = MetalResidency;

    fn default_buffer(&self, size: u64) -> Option<Self::Buffer> {
        self.alloc_buffer(size, STORAGE_PRIVATE)
    }

    fn upload_buffer(&self, size: u64) -> Option<(Self::Buffer, *mut u8)> {
        self.shared_buffer(size)
    }

    fn readback_buffer(&self, size: u64) -> Option<(Self::Buffer, *mut u8)> {
        self.shared_buffer(size)
    }

    fn shared_buffer(&self, size: u64) -> Option<(Self::Buffer, *mut u8)> {
        let buffer = self.alloc_buffer(size, STORAGE_SHARED)?;
        let cpu = buffer.cpu_ptr;
        (!cpu.is_null()).then_some((buffer, cpu))
    }

    unsafe fn title_buffer(
        &self,
        address: usize,
        len: usize,
        _preserve_contents: bool,
    ) -> Option<TitleBuffer<Self::Buffer, Self::Residency>> {
        // Metal page size on Apple Silicon is 16 KiB (0x4000).
        const METAL_PAGE: usize = 16 * 1024;
        if address == 0
            || len < METAL_PAGE
            || !address.is_multiple_of(METAL_PAGE)
            || !len.is_multiple_of(METAL_PAGE)
            || address.checked_add(len).is_none()
        {
            return None;
        }

        // SAFETY: caller guarantees [address, address + len) is committed, page-aligned,
        // and owned by the caller.
        let (handle, gpu_address) = unsafe {
            self.wm.buffer_over(
                self.device,
                address as *mut std::ffi::c_void,
                len as u64,
            )
        }?;

        let buffer = MetalBuffer {
            wm: self.wm,
            handle,
            gpu_address,
            size: len as u64,
            cpu_ptr: address as *mut u8,
        };

        Some(TitleBuffer {
            buffer,
            cpu: address as *mut u8,
            offset: 0,
            gpu: gpu_address,
            residency: MetalResidency { _resident: true },
        })
    }

    fn make_title_memory_resident(&self) {
        // On Apple Silicon unified memory, buffers made over title memory are resident.
    }
}

/// The global Metal host instance, if available under Wine.
pub(crate) fn metal_host() -> Option<&'static MetalHost> {
    static METAL: OnceLock<Option<MetalHost>> = OnceLock::new();
    METAL.get_or_init(MetalHost::new).as_ref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metal_host_initializes_under_wine_or_skips_gracefully() {
        let Some(metal) = metal_host() else {
            eprintln!("winemetal is unavailable in this environment: test skipped");
            return;
        };
        assert_eq!(metal.kind(), BackendKind::Metal);
        assert_eq!(metal.name(), "metal");
        assert!(metal.wave32());
        assert!(metal.heap_atomics64());
        assert!(metal.mesh_support().supported());

        let default_buf = metal.default_buffer(4096).expect("default Metal buffer");
        assert_ne!(default_buf.gpu_address, 0);
        assert!(default_buf.cpu_ptr.is_null());

        let (shared_buf, shared_ptr) = metal.shared_buffer(4096).expect("shared Metal buffer");
        assert_ne!(shared_buf.gpu_address, 0);
        assert!(!shared_ptr.is_null());
        // SAFETY: shared_ptr points to at least 4096 bytes of committed shared Metal memory.
        unsafe {
            shared_ptr.cast::<u32>().write_volatile(0xCAFE_BABE);
            assert_eq!(shared_ptr.cast::<u32>().read_volatile(), 0xCAFE_BABE);
        }

        assert!(metal.upload_buffer(1024).is_some());
        assert!(metal.readback_buffer(1024).is_some());
    }

    #[test]
    #[cfg(windows)]
    fn metal_title_buffer_wraps_in_place_zero_copy() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
        };

        let Some(metal) = metal_host() else {
            eprintln!("winemetal is unavailable in this environment: test skipped");
            return;
        };

        const SIZE: usize = 64 * 1024;
        // SAFETY: allocating committed page-aligned test memory.
        let mem = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                SIZE,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_READWRITE,
            )
        }
        .cast::<u32>();
        assert!(!mem.is_null());

        // Fill memory with known test pattern.
        for i in 0..(SIZE / 4) {
            // SAFETY: writing within the committed test allocation.
            unsafe { mem.add(i).write_volatile(0xDEAD_0000 + i as u32) };
        }

        // SAFETY: mem points to an aligned committed 64 KiB buffer that outlives tb.
        let tb = unsafe { metal.title_buffer(mem as usize, SIZE, true) }
            .expect("title_buffer should wrap 64 KiB memory without copy");

        assert_eq!(tb.cpu, mem.cast::<u8>());
        assert_ne!(tb.gpu, 0, "GPU address should be non-zero");
        assert_eq!(tb.offset, 0);

        for i in 0..(SIZE / 4) {
            // SAFETY: reading within the committed test allocation.
            let val = unsafe { mem.add(i).read_volatile() };
            assert_eq!(val, 0xDEAD_0000 + i as u32);
        }

        drop(tb);
        // SAFETY: freeing test memory after TitleBuffer dropped.
        unsafe { VirtualFree(mem.cast(), 0, MEM_RELEASE) };
    }

    #[test]
    fn metal_title_buffer_rejects_unaligned() {
        let Some(metal) = metal_host() else {
            return;
        };
        // SAFETY: checking unaligned address rejection; address is invalid and length is valid.
        let unaligned = unsafe { metal.title_buffer(0x1008, 16 * 1024, true) };
        assert!(unaligned.is_none());

        // SAFETY: checking null address rejection.
        let zero = unsafe { metal.title_buffer(0, 16 * 1024, true) };
        assert!(zero.is_none());

        // SAFETY: checking sub-16KiB size rejection.
        let too_small = unsafe { metal.title_buffer(0x10000, 4 * 1024, true) };
        assert!(too_small.is_none());
    }

    #[test]
    fn metal_commands_empty_execute_is_noop() {
        let Some(metal) = metal_host() else {
            return;
        };
        let list = metal.new_list().expect("MetalList");
        list.close();
        metal.execute(&[]);
        metal.execute(&[&list]);
    }

    #[test]
    #[cfg(windows)]
    fn metal_commands_copy_and_barrier_roundtrip() {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
        };

        let Some(metal) = metal_host() else {
            eprintln!("winemetal is unavailable in this environment: test skipped");
            return;
        };

        const SIZE: usize = 64 * 1024;
        const WORDS: usize = SIZE / 4;
        // SAFETY: allocating committed page-aligned test memory for source and destination title buffers.
        let src_mem = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                SIZE,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_READWRITE,
            )
        }
        .cast::<u32>();
        // SAFETY: allocating destination page-aligned memory.
        let dst_mem = unsafe {
            VirtualAlloc(
                std::ptr::null(),
                SIZE,
                MEM_RESERVE | MEM_COMMIT,
                PAGE_READWRITE,
            )
        }
        .cast::<u32>();
        assert!(!src_mem.is_null() && !dst_mem.is_null());

        for i in 0..WORDS {
            // SAFETY: writing within committed allocations.
            unsafe {
                src_mem.add(i).write_volatile(0xA500_0000 + i as u32);
                dst_mem.add(i).write_volatile(0);
            }
        }

        // SAFETY: src_mem and dst_mem are 64 KiB page-aligned committed buffers that outlive tb_src and tb_dst.
        let tb_src = unsafe { metal.title_buffer(src_mem as usize, SIZE, true) }
            .expect("zero-copy source title_buffer");
        // SAFETY: dst_mem is 64 KiB page-aligned committed buffer that outlives tb_dst.
        let tb_dst = unsafe { metal.title_buffer(dst_mem as usize, SIZE, true) }
            .expect("zero-copy dest title_buffer");
        let gpu_buf = metal
            .default_buffer(SIZE as u64)
            .expect("private GPU buffer");
        let (readback_buf, readback_ptr) = metal
            .readback_buffer(SIZE as u64)
            .expect("readback Metal buffer");

        let list = metal.new_list().expect("MetalList");
        // Copy partial slice, then remainder: title_src -> GPU private -> readback + title_dst.
        let half = (SIZE / 2) as u64;
        list.copy_buffer(&gpu_buf, 0, &tb_src.buffer, 0, half);
        list.copy_buffer(&gpu_buf, half, &tb_src.buffer, half, half);
        list.buffer_barriers(
            &[(&gpu_buf, BufferState::CopyDest, BufferState::CopySource)],
            false,
        );
        list.uav_barrier();
        list.copy_whole_buffer(&readback_buf, &gpu_buf);
        list.copy_whole_buffer(&tb_dst.buffer, &gpu_buf);
        list.close();

        metal.execute(&[&list]);

        let rb_words = readback_ptr.cast::<u32>();
        for i in 0..WORDS {
            let expected = 0xA500_0000 + i as u32;
            // SAFETY: Metal command buffer completed and buffers span WORDS u32s.
            let rb = unsafe { rb_words.add(i).read_volatile() };
            // SAFETY: dst_mem is valid for WORDS u32s after Metal completion.
            let direct = unsafe { dst_mem.add(i).read_volatile() };
            assert_eq!(rb, expected, "readback mismatch at word {i}");
            assert_eq!(direct, expected, "zero-copy title dest mismatch at word {i}");
        }

        drop(list);
        drop(tb_src);
        drop(tb_dst);
        // SAFETY: freeing test allocations after buffers dropped.
        unsafe {
            VirtualFree(src_mem.cast(), 0, MEM_RELEASE);
            VirtualFree(dst_mem.cast(), 0, MEM_RELEASE);
        }
    }
}
