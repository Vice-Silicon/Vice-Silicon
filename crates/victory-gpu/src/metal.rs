//! Metal host GPU backend for Apple Silicon unified memory (Route A.5, issue #221, `docs/backend.md`).
//!
//! Under Wine on macOS, talks to Metal via `winemetal` (DXMT's builtin DLL),
//! enabling zero-copy title buffers (`newBufferWithBytesNoCopy`) on Apple Silicon unified memory.

use std::sync::{Mutex, OnceLock};
use victory_metal::render::Chain;
use victory_metal::{
    CmdBase, CmdCopyBuffer, CmdMemoryBarrier, CommandBufferStatus, DescriptorEntry, Handle,
    STORAGE_PRIVATE, STORAGE_SHARED, SamplerInfo, Winemetal, blit, compute, scope,
};
use crate::backend::{
    BackendKind, BufferState, DescriptorHeapKind, HostBackend, HostCommands, HostDescriptors,
    HostGpu, HostMemory, SamplerDesc, SrvDesc, SrvView, TitleBuffer, UavDesc, UavView,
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

/// A CPU-addressable descriptor slot inside a [`MetalDescriptorHeap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MetalCpuDescriptor {
    pub(crate) ptr: usize,
}

/// A Metal argument-buffer descriptor heap backing [`HostDescriptors`].
#[allow(dead_code)]
#[derive(Debug)]
pub(crate) struct MetalDescriptorHeap {
    pub(crate) kind: DescriptorHeapKind,
    pub(crate) count: u32,
    pub(crate) buffer: MetalBuffer,
}

#[allow(dead_code)]
impl MetalDescriptorHeap {
    /// CPU descriptor handle for `slot` (`None` ptr when out of bounds).
    pub(crate) fn cpu_handle(&self, slot: u32) -> MetalCpuDescriptor {
        if slot >= self.count || self.buffer.cpu_ptr.is_null() {
            return MetalCpuDescriptor { ptr: 0 };
        }
        MetalCpuDescriptor {
            ptr: self.buffer.cpu_ptr as usize + slot as usize * size_of::<DescriptorEntry>(),
        }
    }

    /// Reads the converter descriptor entry stored at `slot`.
    pub(crate) fn read_slot(&self, slot: u32) -> Option<DescriptorEntry> {
        let handle = self.cpu_handle(slot);
        (handle.ptr != 0).then(|| read_descriptor_entry(handle))
    }
}

/// The Metal host GPU backend.
pub(crate) struct MetalHost {
    pub(crate) wm: &'static Winemetal,
    pub(crate) device: Handle,
    pub(crate) queue: Handle,
    backend: BackendKind,
    samplers: Mutex<Vec<Handle>>,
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
            samplers: Mutex::new(Vec::new()),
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
        let samplers = std::mem::take(self.samplers.get_mut().unwrap_or_else(|e| e.into_inner()));
        // SAFETY: releasing retained sampler, queue, and device handles owned by this host.
        unsafe {
            for sampler in samplers {
                if sampler != 0 {
                    (self.wm.NSObject_release)(sampler);
                }
            }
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

fn read_descriptor_entry(at: MetalCpuDescriptor) -> DescriptorEntry {
    if at.ptr == 0 {
        return DescriptorEntry::default();
    }
    // SAFETY: caller passes a valid slot handle inside a live MetalDescriptorHeap.
    unsafe { std::ptr::read_unaligned(at.ptr as *const DescriptorEntry) }
}

fn write_descriptor_entry(at: MetalCpuDescriptor, entry: DescriptorEntry) {
    if at.ptr == 0 {
        return;
    }
    // SAFETY: caller passes a valid slot handle inside a live MetalDescriptorHeap.
    unsafe { std::ptr::write_unaligned(at.ptr as *mut DescriptorEntry, entry) };
}

fn write_buffer_descriptor(
    buffer: Option<&MetalBuffer>,
    byte_offset: u64,
    byte_size: u64,
    at: MetalCpuDescriptor,
) {
    let entry = match buffer {
        Some(buf) if buf.gpu_address != 0 && byte_offset <= buf.size => {
            let max_len = buf.size - byte_offset;
            let clamped = if byte_size == 0 {
                max_len
            } else {
                byte_size.min(max_len)
            };
            let gpu_va = buf.gpu_address.saturating_add(byte_offset);
            DescriptorEntry::buffer(gpu_va, clamped)
        }
        _ => DescriptorEntry::default(),
    };
    write_descriptor_entry(at, entry);
}

fn buffer_element_bytes(format: u32, structure_byte_stride: u32, raw: bool) -> Option<u64> {
    if raw {
        return Some(4);
    }
    if structure_byte_stride > 0 {
        return Some(u64::from(structure_byte_stride));
    }
    let (bytes, side) = crate::resource::element(format)?;
    (side == 1).then_some(bytes)
}

fn metal_address_mode(mode: i32) -> u8 {
    // D3D12_TEXTURE_ADDRESS_MODE: 1=WRAP, 2=MIRROR, 3=CLAMP, 4=BORDER, 5=MIRROR_ONCE.
    match mode {
        2 => 3,
        3 => 0,
        4 => 5,
        5 => 1,
        _ => 2,
    }
}

fn metal_sampler_info(desc: &SamplerDesc) -> SamplerInfo {
    let filter = desc.filter;
    let anisotropic = filter & 0x40 != 0;
    let border_color = match desc.border_color {
        [r, g, b, a] if a == 0.0 && r == 0.0 && g == 0.0 && b == 0.0 => 0,
        [r, g, b, _] if r == 0.0 && g == 0.0 && b == 0.0 => 1,
        _ => 2,
    };
    let compare_function = if filter & 0x80 != 0 {
        (desc.comparison_func - 1).clamp(0, 7) as u8
    } else {
        7
    };
    SamplerInfo {
        min_filter: u8::from(filter & 0x10 != 0 || anisotropic),
        mag_filter: u8::from(filter & 0x04 != 0 || anisotropic),
        mip_filter: if filter & 0x01 != 0 || anisotropic { 2 } else { 1 },
        r_address_mode: metal_address_mode(desc.address_w),
        s_address_mode: metal_address_mode(desc.address_u),
        t_address_mode: metal_address_mode(desc.address_v),
        border_color,
        compare_function,
        lod_min_clamp: desc.min_lod,
        lod_max_clamp: desc.max_lod,
        max_anisotropy: if anisotropic {
            desc.max_anisotropy.clamp(1, 16)
        } else {
            1
        },
        normalized_coords: true,
        lod_average: false,
        support_argument_buffers: true,
        gpu_resource_id: 0,
    }
}

fn write_typed_buffer_view(
    buf: &MetalBuffer,
    format: u32,
    first_element: u64,
    num_elements: u32,
    structure_byte_stride: u32,
    raw: bool,
    at: MetalCpuDescriptor,
) {
    let Some(stride) = buffer_element_bytes(format, structure_byte_stride, raw) else {
        write_descriptor_entry(at, DescriptorEntry::default());
        return;
    };
    write_buffer_descriptor(
        Some(buf),
        first_element.saturating_mul(stride),
        u64::from(num_elements).saturating_mul(stride),
        at,
    );
}

impl MetalHost {
    fn write_sampler(&self, desc: &SamplerDesc, at: MetalCpuDescriptor) {
        let mut info = metal_sampler_info(desc);
        // SAFETY: `info` outlives the winemetal sampler creation call.
        let handle = unsafe { (self.wm.MTLDevice_newSamplerState)(self.device, &mut info) };
        if handle == 0 {
            write_descriptor_entry(at, DescriptorEntry::default());
            return;
        }
        self.samplers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(handle);
        write_descriptor_entry(at, DescriptorEntry::sampler(info.gpu_resource_id, desc.mip_lod_bias));
    }
}

impl HostDescriptors for MetalHost {
    type Buffer = MetalBuffer;
    type DescriptorHeap = MetalDescriptorHeap;
    type CpuDescriptor = MetalCpuDescriptor;
    type DescriptorError = &'static str;

    fn create_descriptor_heap(
        &self,
        kind: DescriptorHeapKind,
        count: u32,
        _shader_visible: bool,
    ) -> Result<Self::DescriptorHeap, Self::DescriptorError> {
        let slots = count.max(1);
        let byte_len = u64::from(slots) * size_of::<DescriptorEntry>() as u64;
        let buffer = self
            .alloc_buffer(byte_len, STORAGE_SHARED)
            .ok_or("failed to allocate Metal descriptor heap")?;
        if buffer.cpu_ptr.is_null() {
            return Err("Metal descriptor heap has no CPU mapping");
        }
        // SAFETY: `buffer` holds at least `byte_len` writable bytes of shared memory.
        unsafe { std::ptr::write_bytes(buffer.cpu_ptr, 0, byte_len as usize) };
        Ok(MetalDescriptorHeap {
            kind,
            count: slots,
            buffer,
        })
    }

    fn descriptor_increment(&self, _kind: DescriptorHeapKind) -> u32 {
        size_of::<DescriptorEntry>() as u32
    }

    fn copy_descriptors(
        &self,
        _kind: DescriptorHeapKind,
        dsts: &[Self::CpuDescriptor],
        srcs: &[Self::CpuDescriptor],
    ) {
        for (&dst, &src) in dsts.iter().zip(srcs) {
            if dst.ptr != 0 && src.ptr != 0 {
                write_descriptor_entry(dst, read_descriptor_entry(src));
            }
        }
    }

    fn copy_descriptors_simple(
        &self,
        _kind: DescriptorHeapKind,
        count: u32,
        dst_start: Self::CpuDescriptor,
        src_start: Self::CpuDescriptor,
    ) {
        if count == 0 || dst_start.ptr == 0 || src_start.ptr == 0 {
            return;
        }
        let bytes = count as usize * size_of::<DescriptorEntry>();
        // SAFETY: caller guarantees `count` contiguous valid slots at `src_start` and `dst_start`.
        unsafe {
            std::ptr::copy(
                src_start.ptr as *const u8,
                dst_start.ptr as *mut u8,
                bytes,
            );
        }
    }

    fn create_null_sampler(&self, at: Self::CpuDescriptor) {
        let default = SamplerDesc {
            address_u: 3,
            address_v: 3,
            address_w: 3,
            comparison_func: 1,
            max_anisotropy: 1,
            max_lod: f32::MAX,
            ..SamplerDesc::default()
        };
        self.write_sampler(&default, at);
    }

    fn create_raw_buffer_view(
        &self,
        buffer: Option<&Self::Buffer>,
        first_dword: u64,
        dwords: u32,
        _uav: bool,
        at: Self::CpuDescriptor,
    ) {
        let offset = first_dword.saturating_mul(4);
        let size = u64::from(dwords).saturating_mul(4);
        write_buffer_descriptor(buffer, offset, size, at);
    }

    fn create_sampler(&self, desc: &SamplerDesc, at: Self::CpuDescriptor) {
        self.write_sampler(desc, at);
    }

    fn create_srv(
        &self,
        resource: Option<&Self::Buffer>,
        desc: Option<&SrvDesc>,
        at: Self::CpuDescriptor,
    ) {
        match (resource, desc) {
            (None, _) => write_descriptor_entry(at, DescriptorEntry::default()),
            (Some(buf), None) => write_buffer_descriptor(Some(buf), 0, buf.size, at),
            (
                Some(buf),
                Some(SrvDesc {
                    format,
                    view:
                        SrvView::Buffer {
                            first_element,
                            num_elements,
                            structure_byte_stride,
                            raw,
                        },
                    ..
                }),
            ) => write_typed_buffer_view(
                buf,
                *format,
                *first_element,
                *num_elements,
                *structure_byte_stride,
                *raw,
                at,
            ),
            (Some(_), Some(_)) => write_descriptor_entry(at, DescriptorEntry::default()),
        }
    }

    fn create_uav(
        &self,
        resource: Option<&Self::Buffer>,
        desc: Option<&UavDesc>,
        at: Self::CpuDescriptor,
    ) {
        match (resource, desc) {
            (None, _) => write_descriptor_entry(at, DescriptorEntry::default()),
            (Some(buf), None) => write_buffer_descriptor(Some(buf), 0, buf.size, at),
            (
                Some(buf),
                Some(UavDesc {
                    format,
                    view:
                        UavView::Buffer {
                            first_element,
                            num_elements,
                            structure_byte_stride,
                            raw,
                            ..
                        },
                }),
            ) => write_typed_buffer_view(
                buf,
                *format,
                *first_element,
                *num_elements,
                *structure_byte_stride,
                *raw,
                at,
            ),
            (Some(_), Some(_)) => write_descriptor_entry(at, DescriptorEntry::default()),
        }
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

    #[test]
    fn metal_descriptors_heap_samplers_and_buffer_views_roundtrip() {
        let Some(metal) = metal_host() else {
            eprintln!("winemetal is unavailable in this environment: test skipped");
            return;
        };

        assert_eq!(
            metal.descriptor_increment(DescriptorHeapKind::Resource),
            size_of::<DescriptorEntry>() as u32
        );
        assert_eq!(
            metal.descriptor_increment(DescriptorHeapKind::Sampler),
            size_of::<DescriptorEntry>() as u32
        );

        let src_heap = metal
            .create_descriptor_heap(DescriptorHeapKind::Resource, 8, false)
            .expect("source resource heap");
        let dst_heap = metal
            .create_descriptor_heap(DescriptorHeapKind::Resource, 8, true)
            .expect("shader-visible resource heap");
        let samp_heap = metal
            .create_descriptor_heap(DescriptorHeapKind::Sampler, 4, true)
            .expect("sampler heap");

        let buf = metal.default_buffer(4096).expect("default Metal buffer");
        assert!(src_heap.cpu_handle(8).ptr == 0);

        // Slot 0: raw buffer SRV (dwords 4..10 => offset 16, size 24).
        metal.create_raw_buffer_view(Some(&buf), 4, 6, false, src_heap.cpu_handle(0));
        assert_eq!(
            src_heap.read_slot(0),
            Some(DescriptorEntry::buffer(buf.gpu_address + 16, 24))
        );

        // Slot 1: structured SRV (stride 32, elements 2..6 => offset 64, size 128).
        metal.create_srv(
            Some(&buf),
            Some(&SrvDesc {
                format: 0,
                shader_4_component_mapping: 0,
                view: SrvView::Buffer {
                    first_element: 2,
                    num_elements: 4,
                    structure_byte_stride: 32,
                    raw: false,
                },
            }),
            src_heap.cpu_handle(1),
        );
        assert_eq!(
            src_heap.read_slot(1),
            Some(DescriptorEntry::buffer(buf.gpu_address + 64, 128))
        );

        // Slot 2: typed R32_FLOAT (DXGI format 41 -> 4 bytes/elem) UAV.
        metal.create_uav(
            Some(&buf),
            Some(&UavDesc {
                format: 41,
                view: UavView::Buffer {
                    first_element: 10,
                    num_elements: 16,
                    structure_byte_stride: 0,
                    counter_offset_in_bytes: 0,
                    raw: false,
                },
            }),
            src_heap.cpu_handle(2),
        );
        assert_eq!(
            src_heap.read_slot(2),
            Some(DescriptorEntry::buffer(buf.gpu_address + 40, 64))
        );

        // Slot 3: null view writes zeroed DescriptorEntry.
        metal.create_srv(None, None, src_heap.cpu_handle(3));
        assert_eq!(src_heap.read_slot(3), Some(DescriptorEntry::default()));

        // Copy descriptors individually and via contiguous simple copy into dst_heap.
        metal.copy_descriptors_simple(
            DescriptorHeapKind::Resource,
            3,
            dst_heap.cpu_handle(0),
            src_heap.cpu_handle(0),
        );
        metal.copy_descriptors(
            DescriptorHeapKind::Resource,
            &[dst_heap.cpu_handle(5), dst_heap.cpu_handle(6)],
            &[src_heap.cpu_handle(2), src_heap.cpu_handle(0)],
        );
        assert_eq!(dst_heap.read_slot(0), src_heap.read_slot(0));
        assert_eq!(dst_heap.read_slot(1), src_heap.read_slot(1));
        assert_eq!(dst_heap.read_slot(2), src_heap.read_slot(2));
        assert_eq!(dst_heap.read_slot(5), src_heap.read_slot(2));
        assert_eq!(dst_heap.read_slot(6), src_heap.read_slot(0));

        // Samplers: null default + explicit linear wrap sampler.
        metal.create_null_sampler(samp_heap.cpu_handle(0));
        let null_samp = samp_heap.read_slot(0).expect("null sampler slot");
        assert_ne!(null_samp.gpu_va, 0, "Metal sampler should have gpuResourceID");

        let custom_desc = SamplerDesc {
            filter: 0x15, // MIN_MAG_MIP_LINEAR
            address_u: 1, // WRAP
            address_v: 1,
            address_w: 1,
            mip_lod_bias: 0.5,
            max_anisotropy: 1,
            comparison_func: 1,
            border_color: [0.0; 4],
            min_lod: 0.0,
            max_lod: 8.0,
        };
        metal.create_sampler(&custom_desc, samp_heap.cpu_handle(1));
        let linear_samp = samp_heap.read_slot(1).expect("linear sampler slot");
        assert_ne!(linear_samp.gpu_va, 0, "Metal sampler should have gpuResourceID");
        assert_eq!(linear_samp.metadata, u64::from(0.5_f32.to_bits()));
    }
}
