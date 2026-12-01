//! Metal host GPU backend for Apple Silicon unified memory (Route A.5, issue #221, `docs/backend.md`).
//!
//! Under Wine on macOS, talks to Metal via `winemetal` (DXMT's builtin DLL),
//! enabling zero-copy title buffers (`newBufferWithBytesNoCopy`) on Apple Silicon unified memory.

use std::sync::{Mutex, OnceLock};
use victory_metal::render::{
    self as rm, Chain, ColorAttachment, DepthAttachment, RenderPassInfo, StencilAttachment,
};
use victory_metal::{
    CmdBase, CmdCopyBuffer, CmdCopyBufferToTexture, CmdCopyTextureToBuffer,
    CmdCopyTextureToTexture, CmdFillBuffer, CmdMemoryBarrier, CommandBufferStatus, DescriptorEntry,
    Handle, Origin, STORAGE_PRIVATE, STORAGE_SHARED, SamplerInfo, Size, TextureInfo, Winemetal,
    blit, compute, scope, texture_type, texture_usage,
};
use crate::backend::{
    BackendKind, BufferState, ClearRect, DescriptorHeapKind, HostBackend, HostCommands,
    HostDescriptors, HostExecution, HostGpu, HostMemory, HostRenderTargets, HostTextures,
    SamplerDesc, SrvDesc, SrvView, TextureBox, TextureCopyLocation, TextureFootprint,
    TextureState, TitleBuffer, UavDesc, UavView,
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
    CopyBufferToTexture {
        src: Handle,
        src_offset: u64,
        bytes_per_row: u32,
        bytes_per_image: u32,
        size: Size,
        dst: Handle,
        slice: u32,
        level: u32,
        origin: Origin,
    },
    CopyTextureToBuffer {
        src: Handle,
        slice: u32,
        level: u32,
        origin: Origin,
        size: Size,
        dst: Handle,
        offset: u64,
        bytes_per_row: u32,
        bytes_per_image: u32,
    },
    CopyTextureToTexture {
        src: Handle,
        src_slice: u32,
        src_level: u32,
        src_origin: Origin,
        src_size: Size,
        dst: Handle,
        dst_slice: u32,
        dst_level: u32,
        dst_origin: Origin,
    },
    FillBuffer {
        buffer: Handle,
        offset: u64,
        length: u64,
        value: u8,
    },
    RenderPassClear {
        target: Handle,
        info: Box<RenderPassInfo>,
    },
    MemoryBarrier {
        scope: u8,
    },
}

impl MetalOp {
    fn retained_handles(&self) -> (Handle, Handle) {
        match self {
            Self::CopyBuffer { src, dst, .. }
            | Self::CopyBufferToTexture { src, dst, .. }
            | Self::CopyTextureToBuffer { src, dst, .. }
            | Self::CopyTextureToTexture { src, dst, .. } => (*src, *dst),
            Self::FillBuffer { buffer, .. } => (*buffer, 0),
            Self::RenderPassClear { target, .. } => (*target, 0),
            Self::MemoryBarrier { .. } => (0, 0),
        }
    }
}

#[derive(Default)]
struct MetalListState {
    closed: bool,
    ops: Vec<MetalOp>,
    rtvs: Vec<MetalRenderTargetView>,
    dsv: Option<MetalDepthStencilView>,
    resource_heap: Handle,
    sampler_heap: Handle,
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

    fn release(&self, handle: Handle) {
        if handle != 0 {
            // SAFETY: handle was previously retained on this list.
            unsafe { (self.wm.NSObject_release)(handle) };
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

    fn push_retained(&self, handle: Handle, make_op: impl FnOnce() -> MetalOp) {
        if handle == 0 {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            return;
        }
        self.retain(handle);
        state.ops.push(make_op());
    }

    fn record_pair(&self, src: Handle, dst: Handle, make_op: impl FnOnce() -> MetalOp) {
        if src == 0 || dst == 0 {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            return;
        }
        self.retain(src);
        self.retain(dst);
        state.ops.push(make_op());
    }
}

impl Drop for MetalList {
    fn drop(&mut self) {
        let (ops, rtvs, dsv, res_heap, samp_heap) = {
            let state = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
            (
                std::mem::take(&mut state.ops),
                std::mem::take(&mut state.rtvs),
                state.dsv.take(),
                std::mem::take(&mut state.resource_heap),
                std::mem::take(&mut state.sampler_heap),
            )
        };
        for op in ops {
            let (h0, h1) = op.retained_handles();
            self.release(h0);
            self.release(h1);
        }
        for rtv in rtvs {
            self.release(rtv.texture);
        }
        if let Some(dsv) = dsv {
            self.release(dsv.texture);
        }
        self.release(res_heap);
        self.release(samp_heap);
    }
}

/// Command kind encoded by an indirect signature.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MetalIndirectKind {
    Draw,
    DrawIndexed,
    Dispatch,
    DispatchMesh,
}

/// Indirect command signature for [`HostExecution::execute_indirect`].
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MetalCommandSignature {
    pub(crate) kind: MetalIndirectKind,
    pub(crate) byte_stride: u32,
}

/// A render-target view pointing at a [`MetalTexture`] subresource.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MetalRenderTargetView {
    pub(crate) texture: Handle,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) level: u16,
    pub(crate) slice: u16,
    pub(crate) depth_plane: u32,
}

/// A depth-stencil view pointing at a [`MetalTexture`] subresource.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MetalDepthStencilView {
    pub(crate) texture: Handle,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) level: u16,
    pub(crate) slice: u16,
    pub(crate) depth_plane: u32,
    pub(crate) has_stencil: bool,
}

/// A shader-visible GPU descriptor location in a Metal descriptor heap.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MetalGpuDescriptor {
    pub(crate) gpu_va: u64,
    pub(crate) size: u64,
}

/// A host Metal texture wrapping an `MTLTexture` handle.
#[allow(dead_code)]
pub(crate) struct MetalTexture {
    wm: &'static Winemetal,
    pub(crate) handle: Handle,
    pub(crate) gpu_resource_id: u64,
    pub(crate) pixel_format: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) depth: u32,
    pub(crate) mip_levels: u32,
    pub(crate) array_length: u32,
}

impl std::fmt::Debug for MetalTexture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MetalTexture")
            .field("handle", &self.handle)
            .field("gpu_resource_id", &self.gpu_resource_id)
            .field("pixel_format", &self.pixel_format)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("depth", &self.depth)
            .field("mip_levels", &self.mip_levels)
            .field("array_length", &self.array_length)
            .finish()
    }
}

impl Drop for MetalTexture {
    fn drop(&mut self) {
        if self.handle != 0 {
            // SAFETY: releasing our winemetal texture handle.
            unsafe { (self.wm.NSObject_release)(self.handle) };
        }
    }
}

// SAFETY: winemetal texture handles are safe to send between threads.
unsafe impl Send for MetalTexture {}
// SAFETY: winemetal texture handles are safe to share between threads.
unsafe impl Sync for MetalTexture {}

impl MetalTexture {
    fn subresource(&self, index: u32) -> (u32, u32) {
        let mips = self.mip_levels.max(1);
        (index % mips, index / mips)
    }

    fn mip_size(&self, level: u32) -> Size {
        Size {
            width: u64::from((self.width >> level).max(1)),
            height: u64::from((self.height >> level).max(1)),
            depth: u64::from((self.depth >> level).max(1)),
        }
    }

    /// Creates a [`MetalRenderTargetView`] for subresource `index`.
    #[allow(dead_code)]
    pub(crate) fn rtv(&self, index: u32) -> MetalRenderTargetView {
        let (level, slice) = self.subresource(index);
        MetalRenderTargetView {
            texture: self.handle,
            width: (self.width >> level).max(1),
            height: (self.height >> level).max(1),
            level: level as u16,
            slice: slice as u16,
            depth_plane: 0,
        }
    }

    /// Creates a [`MetalDepthStencilView`] for subresource `index`.
    #[allow(dead_code)]
    pub(crate) fn dsv(&self, index: u32) -> MetalDepthStencilView {
        let (level, slice) = self.subresource(index);
        let has_stencil = matches!(self.pixel_format, 255 | 260);
        MetalDepthStencilView {
            texture: self.handle,
            width: (self.width >> level).max(1),
            height: (self.height >> level).max(1),
            level: level as u16,
            slice: slice as u16,
            depth_plane: 0,
            has_stencil,
        }
    }
}

/// A host resource usable by [`HostTextures`] (buffer footprint or Metal texture).
#[allow(dead_code)]
#[derive(Debug)]
pub(crate) enum MetalResource {
    Buffer(MetalBuffer),
    Texture(MetalTexture),
}

impl From<MetalBuffer> for MetalResource {
    fn from(buffer: MetalBuffer) -> Self {
        Self::Buffer(buffer)
    }
}

impl From<MetalTexture> for MetalResource {
    fn from(texture: MetalTexture) -> Self {
        Self::Texture(texture)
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

    /// Creates a GPU-private 2D Metal texture for `dxgi_format` with `usage`.
    #[allow(dead_code)]
    fn create_texture_2d(
        &self,
        dxgi_format: u32,
        width: u32,
        height: u32,
        mip_levels: u32,
        array_length: u32,
        usage: u32,
    ) -> Option<MetalTexture> {
        let pixel_format = metal_pixel_format(dxgi_format)?;
        let width = width.max(1);
        let height = height.max(1);
        let mip_levels = mip_levels.max(1);
        let array_length = array_length.max(1);
        let kind = if array_length > 1 {
            texture_type::D2_ARRAY
        } else {
            texture_type::D2
        };
        let mut info = TextureInfo {
            pixel_format,
            width,
            height,
            depth: 1,
            array_length,
            bits: TextureInfo::bits(kind, mip_levels, 1, usage),
            options: STORAGE_PRIVATE,
            ..Default::default()
        };
        // SAFETY: `info` is stack-pinned for the synchronous winemetal call.
        let handle = unsafe { (self.wm.MTLDevice_newTexture)(self.device, &mut info) };
        (handle != 0).then_some(MetalTexture {
            wm: self.wm,
            handle,
            gpu_resource_id: info.gpu_resource_id,
            pixel_format,
            width,
            height,
            depth: 1,
            mip_levels,
            array_length,
        })
    }

    /// Creates a GPU-private 2D Metal texture for `dxgi_format`.
    #[allow(dead_code)]
    pub(crate) fn texture_2d(
        &self,
        dxgi_format: u32,
        width: u32,
        height: u32,
        mip_levels: u32,
        array_length: u32,
    ) -> Option<MetalTexture> {
        self.create_texture_2d(
            dxgi_format,
            width,
            height,
            mip_levels,
            array_length,
            texture_usage::SHADER_READ | texture_usage::SHADER_WRITE,
        )
    }

    /// Creates a GPU-private 2D render-target / depth-stencil Metal texture.
    #[allow(dead_code)]
    pub(crate) fn render_target_2d(
        &self,
        dxgi_format: u32,
        width: u32,
        height: u32,
    ) -> Option<MetalTexture> {
        self.create_texture_2d(
            dxgi_format,
            width,
            height,
            1,
            1,
            texture_usage::RENDER_TARGET | texture_usage::SHADER_READ,
        )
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
                        MetalOp::CopyBufferToTexture {
                            src,
                            src_offset,
                            bytes_per_row,
                            bytes_per_image,
                            size,
                            dst,
                            slice,
                            level,
                            origin,
                        } => {
                            blit_chain.push(CmdCopyBufferToTexture {
                                base: CmdBase::new(blit::COPY_BUFFER_TO_TEXTURE),
                                src,
                                src_offset,
                                bytes_per_row,
                                bytes_per_image,
                                size,
                                dst,
                                slice,
                                level,
                                origin,
                            });
                        }
                        MetalOp::CopyTextureToBuffer {
                            src,
                            slice,
                            level,
                            origin,
                            size,
                            dst,
                            offset,
                            bytes_per_row,
                            bytes_per_image,
                        } => {
                            blit_chain.push(CmdCopyTextureToBuffer {
                                base: CmdBase::new(blit::COPY_TEXTURE_TO_BUFFER),
                                src,
                                slice,
                                level,
                                origin,
                                size,
                                dst,
                                offset,
                                bytes_per_row,
                                bytes_per_image,
                            });
                        }
                        MetalOp::CopyTextureToTexture {
                            src,
                            src_slice,
                            src_level,
                            src_origin,
                            src_size,
                            dst,
                            dst_slice,
                            dst_level,
                            dst_origin,
                        } => {
                            blit_chain.push(CmdCopyTextureToTexture {
                                base: CmdBase::new(blit::COPY_TEXTURE_TO_TEXTURE),
                                src,
                                src_slice,
                                src_level,
                                src_origin,
                                src_size,
                                dst,
                                dst_slice,
                                dst_level,
                                dst_origin,
                            });
                        }
                        MetalOp::FillBuffer {
                            buffer,
                            offset,
                            length,
                            value,
                        } => {
                            blit_chain.push(CmdFillBuffer {
                                base: CmdBase::new(blit::FILL_BUFFER),
                                buffer,
                                offset,
                                length,
                                value,
                            });
                        }
                        MetalOp::RenderPassClear { mut info, .. } => {
                            flush_blit(&mut blit_chain);
                            let enc =
                                (self.wm.MTLCommandBuffer_renderCommandEncoder)(cmdbuf, info.as_mut());
                            if enc != 0 {
                                (self.wm.MTLCommandEncoder_endEncoding)(enc);
                            }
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
        if bytes == 0 {
            return;
        }
        self.record_pair(src.handle, dst.handle, || MetalOp::CopyBuffer {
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

fn metal_pixel_format(dxgi_format: u32) -> Option<u32> {
    Some(match dxgi_format {
        2 | 4 => 125,          // R32G32B32A32_FLOAT / TYPELESS
        10..=15 => 115,        // R16G16B16A16_FLOAT / UNORM / UINT / SNORM / SINT
        20 => 260,             // D32_FLOAT_S8X24_UINT
        24 | 25 => 90,         // R10G10B10A2_UNORM
        26 => 92,              // R11G11B10_FLOAT
        27 | 28 => 70,         // R8G8B8A8_TYPELESS / UNORM
        29 => 71,              // R8G8B8A8_UNORM_SRGB
        39 | 41 => 55,         // R32_TYPELESS / R32_FLOAT
        40 => 252,             // D32_FLOAT
        45 => 255,             // D24_UNORM_S8_UINT
        48 | 49 => 30,         // R8G8_TYPELESS / UNORM
        53..=55 => 25,         // R16_FLOAT / TYPELESS / UNORM
        60 | 61 => 10,         // R8_TYPELESS / UNORM
        65 => 1,               // A8_UNORM
        87 | 90 => 80,         // B8G8R8A8_UNORM / TYPELESS
        91 => 81,              // B8G8R8A8_UNORM_SRGB
        _ => return None,
    })
}

fn box_origin_and_size(src_box: Option<&TextureBox>, default_size: Size) -> (Origin, Size) {
    match src_box {
        Some(b) => (
            Origin {
                x: u64::from(b.left),
                y: u64::from(b.top),
                z: u64::from(b.front),
            },
            Size {
                width: u64::from(b.right.saturating_sub(b.left)).max(1),
                height: u64::from(b.bottom.saturating_sub(b.top)).max(1),
                depth: u64::from(b.back.saturating_sub(b.front)).max(1),
            },
        ),
        None => (Origin::default(), default_size),
    }
}

fn footprint_metrics(footprint: TextureFootprint, src_box: Option<&TextureBox>) -> (u64, u32, Size) {
    let (elem_bytes, side) = crate::resource::element(footprint.format).unwrap_or((4, 1));
    let rows_in_plane = footprint.height.max(1).div_ceil(side as u32);
    let bytes_per_image = footprint.row_pitch.saturating_mul(rows_in_plane);
    match src_box {
        Some(b) => {
            let size = Size {
                width: u64::from(b.right.saturating_sub(b.left)).max(1),
                height: u64::from(b.bottom.saturating_sub(b.top)).max(1),
                depth: u64::from(b.back.saturating_sub(b.front)).max(1),
            };
            let offset = footprint.offset
                + u64::from(b.front) * u64::from(bytes_per_image)
                + (u64::from(b.top) / side) * u64::from(footprint.row_pitch)
                + (u64::from(b.left) / side) * elem_bytes;
            (offset, bytes_per_image, size)
        }
        None => (
            footprint.offset,
            bytes_per_image,
            Size {
                width: u64::from(footprint.width).max(1),
                height: u64::from(footprint.height).max(1),
                depth: u64::from(footprint.depth).max(1),
            },
        ),
    }
}

impl HostTextures for MetalList {
    type Resource = MetalResource;

    fn texture_barriers(&self, transitions: &[(&Self::Resource, TextureState, TextureState)]) {
        if transitions.iter().any(|(_, before, after)| before != after) {
            self.push_barrier(scope::BUFFERS | scope::TEXTURES);
        }
    }

    fn copy_texture_region(
        &self,
        dst: &TextureCopyLocation<'_, Self::Resource>,
        x: u32,
        y: u32,
        z: u32,
        src: &TextureCopyLocation<'_, Self::Resource>,
        src_box: Option<&TextureBox>,
    ) {
        match (dst, src) {
            (
                TextureCopyLocation::Subresource {
                    resource: MetalResource::Texture(dst_tex),
                    index: dst_idx,
                },
                TextureCopyLocation::PlacedFootprint {
                    resource: MetalResource::Buffer(src_buf),
                    footprint,
                },
            ) => {
                let (level, slice) = dst_tex.subresource(*dst_idx);
                let (src_offset, bytes_per_image, size) = footprint_metrics(*footprint, src_box);
                let origin = Origin {
                    x: u64::from(x),
                    y: u64::from(y),
                    z: u64::from(z),
                };
                self.record_pair(src_buf.handle, dst_tex.handle, || MetalOp::CopyBufferToTexture {
                    src: src_buf.handle,
                    src_offset,
                    bytes_per_row: footprint.row_pitch,
                    bytes_per_image,
                    size,
                    dst: dst_tex.handle,
                    slice,
                    level,
                    origin,
                });
            }
            (
                TextureCopyLocation::PlacedFootprint {
                    resource: MetalResource::Buffer(dst_buf),
                    footprint,
                },
                TextureCopyLocation::Subresource {
                    resource: MetalResource::Texture(src_tex),
                    index: src_idx,
                },
            ) => {
                let (level, slice) = src_tex.subresource(*src_idx);
                let rows_in_plane = footprint.height.max(1);
                let bytes_per_image = footprint.row_pitch.saturating_mul(rows_in_plane);
                let (origin, size) = box_origin_and_size(
                    src_box,
                    Size {
                        width: u64::from(footprint.width).max(1),
                        height: u64::from(footprint.height).max(1),
                        depth: u64::from(footprint.depth).max(1),
                    },
                );
                self.record_pair(src_tex.handle, dst_buf.handle, || MetalOp::CopyTextureToBuffer {
                    src: src_tex.handle,
                    slice,
                    level,
                    origin,
                    size,
                    dst: dst_buf.handle,
                    offset: footprint.offset,
                    bytes_per_row: footprint.row_pitch,
                    bytes_per_image,
                });
            }
            (
                TextureCopyLocation::Subresource {
                    resource: MetalResource::Texture(dst_tex),
                    index: dst_idx,
                },
                TextureCopyLocation::Subresource {
                    resource: MetalResource::Texture(src_tex),
                    index: src_idx,
                },
            ) => {
                let (src_level, src_slice) = src_tex.subresource(*src_idx);
                let (dst_level, dst_slice) = dst_tex.subresource(*dst_idx);
                let (src_origin, src_size) = box_origin_and_size(src_box, src_tex.mip_size(src_level));
                let dst_origin = Origin {
                    x: u64::from(x),
                    y: u64::from(y),
                    z: u64::from(z),
                };
                self.record_pair(src_tex.handle, dst_tex.handle, || MetalOp::CopyTextureToTexture {
                    src: src_tex.handle,
                    src_slice,
                    src_level,
                    src_origin,
                    src_size,
                    dst: dst_tex.handle,
                    dst_slice,
                    dst_level,
                    dst_origin,
                });
            }
            _ => {}
        }
    }

    fn copy_texture_resource(&self, dst: &Self::Resource, src: &Self::Resource) {
        match (dst, src) {
            (MetalResource::Buffer(dst_buf), MetalResource::Buffer(src_buf)) => {
                self.copy_whole_buffer(dst_buf, src_buf);
            }
            (MetalResource::Texture(dst_tex), MetalResource::Texture(src_tex)) => {
                let slices = dst_tex.array_length.min(src_tex.array_length).max(1);
                let mips = dst_tex.mip_levels.min(src_tex.mip_levels).max(1);
                for slice in 0..slices {
                    for level in 0..mips {
                        let size = src_tex.mip_size(level);
                        self.record_pair(src_tex.handle, dst_tex.handle, || {
                            MetalOp::CopyTextureToTexture {
                                src: src_tex.handle,
                                src_slice: slice,
                                src_level: level,
                                src_origin: Origin::default(),
                                src_size: size,
                                dst: dst_tex.handle,
                                dst_slice: slice,
                                dst_level: level,
                                dst_origin: Origin::default(),
                            }
                        });
                    }
                }
            }
            _ => {}
        }
    }
}

fn uniform_clear_byte(values: [u32; 4]) -> Option<u8> {
    let first = values[0].to_ne_bytes()[0];
    values
        .into_iter()
        .all(|w| w.to_ne_bytes() == [first; 4])
        .then_some(first)
}

impl MetalList {
    fn clear_buffer_uav_bytes(&self, resource: &MetalResource, value: u8) {
        if let MetalResource::Buffer(buf) = resource
            && buf.size > 0
        {
            self.push_retained(buf.handle, || MetalOp::FillBuffer {
                buffer: buf.handle,
                offset: 0,
                length: buf.size,
                value,
            });
        }
    }
}

impl HostRenderTargets for MetalList {
    type Resource = MetalResource;
    type RenderTargetView = MetalRenderTargetView;
    type DepthStencilView = MetalDepthStencilView;
    type CpuView = MetalCpuDescriptor;
    type GpuView = MetalGpuDescriptor;

    fn set_render_targets(
        &self,
        rtvs: &[Self::RenderTargetView],
        dsv: Option<&Self::DepthStencilView>,
    ) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            return;
        }
        let old_rtvs = std::mem::take(&mut state.rtvs);
        let old_dsv = state.dsv.take();
        for rtv in rtvs.iter().take(8) {
            self.retain(rtv.texture);
            state.rtvs.push(*rtv);
        }
        if let Some(&dsv) = dsv {
            self.retain(dsv.texture);
            state.dsv = Some(dsv);
        }
        drop(state);

        // SAFETY: releasing previously bound target handles after dropping list lock.
        unsafe {
            for rtv in old_rtvs {
                if rtv.texture != 0 {
                    (self.wm.NSObject_release)(rtv.texture);
                }
            }
            if let Some(dsv) = old_dsv
                && dsv.texture != 0
            {
                (self.wm.NSObject_release)(dsv.texture);
            }
        }
    }

    fn clear_render_target_view(
        &self,
        rtv: &Self::RenderTargetView,
        color: [f32; 4],
        _rects: &[ClearRect],
    ) {
        let mut info = RenderPassInfo {
            default_raster_sample_count: 1,
            render_target_array_length: 1,
            render_target_width: rtv.width.max(1),
            render_target_height: rtv.height.max(1),
            ..Default::default()
        };
        info.colors[0] = ColorAttachment {
            texture: rtv.texture,
            load_action: rm::LOAD_CLEAR,
            store_action: rm::STORE,
            level: rtv.level,
            slice: rtv.slice,
            depth_plane: rtv.depth_plane,
            clear_color: rm::ClearColor {
                r: f64::from(color[0]),
                g: f64::from(color[1]),
                b: f64::from(color[2]),
                a: f64::from(color[3]),
            },
            ..Default::default()
        };
        self.push_retained(rtv.texture, || MetalOp::RenderPassClear {
            target: rtv.texture,
            info: Box::new(info),
        });
    }

    fn clear_depth_stencil_view(
        &self,
        dsv: &Self::DepthStencilView,
        clear_flags: u32,
        depth: f32,
        stencil: u8,
        _rects: &[ClearRect],
    ) {
        let clear_depth = clear_flags & 1 != 0;
        let clear_stencil = dsv.has_stencil && (clear_flags & 2 != 0);
        if !clear_depth && !clear_stencil {
            return;
        }
        let mut info = RenderPassInfo {
            default_raster_sample_count: 1,
            render_target_array_length: 1,
            render_target_width: dsv.width.max(1),
            render_target_height: dsv.height.max(1),
            ..Default::default()
        };
        info.depth = DepthAttachment {
            texture: dsv.texture,
            load_action: if clear_depth { rm::LOAD_CLEAR } else { rm::LOAD },
            store_action: rm::STORE,
            level: dsv.level,
            slice: dsv.slice,
            depth_plane: dsv.depth_plane,
            clear_depth: depth,
        };
        if clear_stencil {
            info.stencil = StencilAttachment {
                texture: dsv.texture,
                load_action: rm::LOAD_CLEAR,
                store_action: rm::STORE,
                level: dsv.level,
                slice: dsv.slice,
                depth_plane: dsv.depth_plane,
                clear_stencil: stencil,
            };
        }
        self.push_retained(dsv.texture, || MetalOp::RenderPassClear {
            target: dsv.texture,
            info: Box::new(info),
        });
    }

    fn clear_unordered_access_view_float(
        &self,
        _gpu: &Self::GpuView,
        _cpu: &Self::CpuView,
        resource: &Self::Resource,
        values: [f32; 4],
        _rects: &[ClearRect],
    ) {
        if let Some(byte) = uniform_clear_byte(values.map(f32::to_bits)) {
            self.clear_buffer_uav_bytes(resource, byte);
        }
    }

    fn clear_unordered_access_view_uint(
        &self,
        _gpu: &Self::GpuView,
        _cpu: &Self::CpuView,
        resource: &Self::Resource,
        values: [u32; 4],
        _rects: &[ClearRect],
    ) {
        if let Some(byte) = uniform_clear_byte(values) {
            self.clear_buffer_uav_bytes(resource, byte);
        }
    }
}

impl HostExecution for MetalList {
    type Buffer = MetalBuffer;
    type Texture = MetalTexture;
    type DescriptorHeap = MetalDescriptorHeap;
    type CommandSignature = MetalCommandSignature;

    fn set_descriptor_heaps(&self, heaps: &[&Self::DescriptorHeap]) {
        let (old_res, old_samp) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.closed {
                return;
            }
            let old_res = std::mem::take(&mut state.resource_heap);
            let old_samp = std::mem::take(&mut state.sampler_heap);
            for heap in heaps {
                self.retain(heap.buffer.handle);
                match heap.kind {
                    DescriptorHeapKind::Resource => state.resource_heap = heap.buffer.handle,
                    DescriptorHeapKind::Sampler => state.sampler_heap = heap.buffer.handle,
                }
            }
            (old_res, old_samp)
        };
        self.release(old_res);
        self.release(old_samp);
    }

    fn execute_indirect(
        &self,
        _signature: &Self::CommandSignature,
        _max_count: u32,
        _args: &Self::Buffer,
        _args_offset: u64,
        _count: Option<(&Self::Buffer, u64)>,
    ) {
        // Indirect draw/dispatch encoding activates once PSO & root bindings are bound.
    }

    fn resolve_subresource(
        &self,
        dst: &Self::Texture,
        dst_subresource: u32,
        src: &Self::Texture,
        src_subresource: u32,
        _format: u32,
        clip_region: Option<(u32, u32)>,
    ) {
        let (src_level, src_slice) = src.subresource(src_subresource);
        let (dst_level, dst_slice) = dst.subresource(dst_subresource);
        let mut src_size = src.mip_size(src_level);
        let dst_size = dst.mip_size(dst_level);
        if let Some((w, h)) = clip_region {
            src_size.width = src_size.width.min(u64::from(w)).min(dst_size.width).max(1);
            src_size.height = src_size.height.min(u64::from(h)).min(dst_size.height).max(1);
        }
        self.record_pair(src.handle, dst.handle, || MetalOp::CopyTextureToTexture {
            src: src.handle,
            src_slice,
            src_level,
            src_origin: Origin::default(),
            src_size,
            dst: dst.handle,
            dst_slice,
            dst_level,
            dst_origin: Origin::default(),
        });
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

    #[test]
    fn metal_textures_copy_and_barrier_roundtrip() {
        let Some(metal) = metal_host() else {
            eprintln!("winemetal is unavailable in this environment: test skipped");
            return;
        };

        const W: u32 = 4;
        const H: u32 = 4;
        const ROW_PITCH: u32 = 256;
        const BUF_BYTES: u64 = (ROW_PITCH * H) as u64;
        const DXGI_RGBA8: u32 = 28;

        let (upload_buf, upload_ptr) = metal.upload_buffer(BUF_BYTES).expect("upload buffer");
        let (readback_buf, readback_ptr) =
            metal.readback_buffer(BUF_BYTES).expect("readback buffer");
        let tex_a: MetalResource = metal
            .texture_2d(DXGI_RGBA8, W, H, 1, 1)
            .expect("Metal texture A")
            .into();
        let tex_b: MetalResource = metal
            .texture_2d(DXGI_RGBA8, W, H, 1, 1)
            .expect("Metal texture B")
            .into();
        let upload: MetalResource = upload_buf.into();
        let readback: MetalResource = readback_buf.into();

        for y in 0..H {
            for x in 0..W {
                let px = 0xFF00_0000 | ((y * 16 + x) << 8) | (x * 17);
                let byte_off = (y * ROW_PITCH + x * 4) as usize;
                // SAFETY: `upload_ptr` spans at least `BUF_BYTES`.
                unsafe { upload_ptr.add(byte_off).cast::<u32>().write_volatile(px) };
                // SAFETY: `readback_ptr` spans at least `BUF_BYTES`.
                unsafe { readback_ptr.add(byte_off).cast::<u32>().write_volatile(0) };
            }
        }

        let footprint = TextureFootprint {
            offset: 0,
            format: DXGI_RGBA8,
            width: W,
            height: H,
            depth: 1,
            row_pitch: ROW_PITCH,
        };

        let list = metal.new_list().expect("MetalList");
        list.copy_texture_region(
            &TextureCopyLocation::Subresource {
                resource: &tex_a,
                index: 0,
            },
            0,
            0,
            0,
            &TextureCopyLocation::PlacedFootprint {
                resource: &upload,
                footprint,
            },
            None,
        );
        list.texture_barriers(&[(
            &tex_a,
            TextureState::COPY_DEST,
            TextureState::COPY_SOURCE,
        )]);
        list.copy_texture_resource(&tex_b, &tex_a);
        list.texture_barriers(&[(
            &tex_b,
            TextureState::COPY_DEST,
            TextureState::COPY_SOURCE,
        )]);
        list.copy_texture_region(
            &TextureCopyLocation::PlacedFootprint {
                resource: &readback,
                footprint,
            },
            0,
            0,
            0,
            &TextureCopyLocation::Subresource {
                resource: &tex_b,
                index: 0,
            },
            None,
        );
        list.close();
        metal.execute(&[&list]);

        for y in 0..H {
            for x in 0..W {
                let expected = 0xFF00_0000 | ((y * 16 + x) << 8) | (x * 17);
                let byte_off = (y * ROW_PITCH + x * 4) as usize;
                // SAFETY: `readback_ptr` completed GPU write and spans `BUF_BYTES`.
                let got = unsafe { readback_ptr.add(byte_off).cast::<u32>().read_volatile() };
                assert_eq!(got, expected, "texel mismatch at ({x}, {y})");
            }
        }
    }

    #[test]
    fn metal_render_targets_clear_and_uav_fill_roundtrip() {
        let Some(metal) = metal_host() else {
            eprintln!("winemetal is unavailable in this environment: test skipped");
            return;
        };

        const W: u32 = 4;
        const H: u32 = 4;
        const ROW_PITCH: u32 = 256;
        const TEX_BUF_BYTES: u64 = (ROW_PITCH * H) as u64;
        const DXGI_RGBA8: u32 = 28;
        const DXGI_D32_FLOAT: u32 = 40;

        let rt_tex = metal
            .render_target_2d(DXGI_RGBA8, W, H)
            .expect("Metal render-target texture");
        let ds_tex = metal
            .render_target_2d(DXGI_D32_FLOAT, W, H)
            .expect("Metal depth texture");
        let rtv = rt_tex.rtv(0);
        let dsv = ds_tex.dsv(0);
        let rt_res: MetalResource = rt_tex.into();

        let (tex_rb_buf, tex_rb_ptr) = metal
            .readback_buffer(TEX_BUF_BYTES)
            .expect("texture readback buffer");
        let tex_rb_res: MetalResource = tex_rb_buf.into();

        let priv_uav: MetalResource = metal.default_buffer(4096).expect("UAV GPU buffer").into();
        let (buf_rb, buf_rb_ptr) = metal
            .readback_buffer(4096)
            .expect("UAV buffer readback");
        let buf_rb_res: MetalResource = buf_rb.into();

        let list = metal.new_list().expect("MetalList");
        list.set_render_targets(&[rtv], Some(&dsv));
        list.clear_render_target_view(&rtv, [0.2, 0.4, 0.6, 1.0], &[]);
        list.clear_depth_stencil_view(&dsv, 1, 1.0, 0, &[]);
        list.clear_unordered_access_view_uint(
            &MetalGpuDescriptor::default(),
            &MetalCpuDescriptor::default(),
            &priv_uav,
            [0xABAB_ABAB; 4],
            &[],
        );
        list.texture_barriers(&[(
            &rt_res,
            TextureState::COPY_DEST,
            TextureState::COPY_SOURCE,
        )]);
        list.copy_texture_region(
            &TextureCopyLocation::PlacedFootprint {
                resource: &tex_rb_res,
                footprint: TextureFootprint {
                    offset: 0,
                    format: DXGI_RGBA8,
                    width: W,
                    height: H,
                    depth: 1,
                    row_pitch: ROW_PITCH,
                },
            },
            0,
            0,
            0,
            &TextureCopyLocation::Subresource {
                resource: &rt_res,
                index: 0,
            },
            None,
        );
        list.uav_barrier();
        list.copy_texture_resource(&buf_rb_res, &priv_uav);
        list.close();
        metal.execute(&[&list]);

        // Verify hardware Metal render-target clear ([0.2, 0.4, 0.6, 1.0] -> [51, 102, 153, 255]).
        for y in 0..H {
            for x in 0..W {
                let off = (y * ROW_PITCH + x * 4) as usize;
                // SAFETY: `tex_rb_ptr` spans `TEX_BUF_BYTES` after completed GPU execution.
                let px = unsafe { std::slice::from_raw_parts(tex_rb_ptr.add(off), 4) };
                assert_eq!(px, &[51, 102, 153, 255], "clear mismatch at ({x}, {y})");
            }
        }

        // Verify UAV buffer fill (0xABAB_ABAB) copied back cleanly.
        let rb_words = buf_rb_ptr.cast::<u32>();
        for i in 0..1024 {
            // SAFETY: `buf_rb_ptr` spans 4096 bytes after completed GPU execution.
            let word = unsafe { rb_words.add(i).read_volatile() };
            assert_eq!(word, 0xABAB_ABAB, "UAV fill mismatch at word {i}");
        }
    }

    #[test]
    fn metal_execution_heaps_and_resolve_roundtrip() {
        let Some(metal) = metal_host() else {
            eprintln!("winemetal is unavailable in this environment: test skipped");
            return;
        };

        const SRC_W: u32 = 8;
        const SRC_H: u32 = 8;
        const DST_W: u32 = 4;
        const DST_H: u32 = 4;
        const ROW_PITCH: u32 = 256;
        const DXGI_RGBA8: u32 = 28;

        let res_heap = metal
            .create_descriptor_heap(DescriptorHeapKind::Resource, 4, true)
            .expect("resource heap");
        let samp_heap = metal
            .create_descriptor_heap(DescriptorHeapKind::Sampler, 4, true)
            .expect("sampler heap");

        let src_tex = metal
            .render_target_2d(DXGI_RGBA8, SRC_W, SRC_H)
            .expect("source texture");
        let dst_tex = metal
            .texture_2d(DXGI_RGBA8, DST_W, DST_H, 1, 1)
            .expect("dest texture");
        let rtv = src_tex.rtv(0);

        let (rb_buf, rb_ptr) = metal
            .readback_buffer(u64::from(ROW_PITCH * DST_H))
            .expect("readback buffer");
        let rb_res: MetalResource = rb_buf.into();

        let indirect_buf = metal.default_buffer(64).expect("indirect args buffer");
        let sig = MetalCommandSignature {
            kind: MetalIndirectKind::Dispatch,
            byte_stride: 12,
        };

        let list = metal.new_list().expect("MetalList");
        list.set_descriptor_heaps(&[&res_heap, &samp_heap]);
        {
            let state = list.state.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(state.resource_heap, res_heap.buffer.handle);
            assert_eq!(state.sampler_heap, samp_heap.buffer.handle);
        }

        // Clear source to coral [1.0, 0.5, 0.25, 1.0], then clipped resolve into 4x4 dst.
        list.clear_render_target_view(&rtv, [1.0, 0.5, 0.25, 1.0], &[]);
        list.resolve_subresource(&dst_tex, 0, &src_tex, 0, DXGI_RGBA8, Some((DST_W, DST_H)));
        list.execute_indirect(&sig, 0, &indirect_buf, 0, None);

        let dst_res: MetalResource = dst_tex.into();
        list.texture_barriers(&[(
            &dst_res,
            TextureState::COPY_DEST,
            TextureState::COPY_SOURCE,
        )]);
        list.copy_texture_region(
            &TextureCopyLocation::PlacedFootprint {
                resource: &rb_res,
                footprint: TextureFootprint {
                    offset: 0,
                    format: DXGI_RGBA8,
                    width: DST_W,
                    height: DST_H,
                    depth: 1,
                    row_pitch: ROW_PITCH,
                },
            },
            0,
            0,
            0,
            &TextureCopyLocation::Subresource {
                resource: &dst_res,
                index: 0,
            },
            None,
        );
        list.close();
        metal.execute(&[&list]);

        for y in 0..DST_H {
            for x in 0..DST_W {
                let off = (y * ROW_PITCH + x * 4) as usize;
                // SAFETY: `rb_ptr` spans readback allocation after Metal completion.
                let px = unsafe { std::slice::from_raw_parts(rb_ptr.add(off), 4) };
                assert_eq!(px, &[255, 128, 64, 255], "resolved pixel mismatch at ({x}, {y})");
            }
        }
    }
}
