//! Metal host GPU backend for Apple Silicon unified memory (Route A.5, issue #221, `docs/backend.md`).
//!
//! Under Wine on macOS, talks to Metal via `winemetal` (DXMT's builtin DLL),
//! enabling zero-copy title buffers (`newBufferWithBytesNoCopy`) on Apple Silicon unified memory.

use std::sync::OnceLock;
use victory_metal::{Handle, STORAGE_PRIVATE, STORAGE_SHARED, Winemetal};
use crate::backend::{BackendKind, HostBackend, HostGpu, HostMemory, TitleBuffer};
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

/// Command list recorded for Metal execution.
pub(crate) struct MetalList {}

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
        Ok(MetalList {})
    }

    fn quiet(&self) -> Option<Self::Quiet<'_>> {
        Some(MetalQuiet { _host: self })
    }

    fn execute(&self, _runs: &[&Self::List]) {
        // Command list submission on Metal command queue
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

/// Dedicated opt-in env switch for the [`MetalHost`] trait-backend scaffold.
///
/// Kept separate from `VICTORY_HOST=metal` (which loads `victory-d3d12`'s
/// D3D12-on-Metal DLL via `tools/macos/victory.sh`) until `MetalHost`
/// executes command lists end-to-end.
pub(crate) const GPU_BACKEND_ENV: &str = "VICTORY_GPU_BACKEND";

/// Parses a [`GPU_BACKEND_ENV`] value (`"metal"` or `"mtl"`, case-insensitive).
pub(crate) fn metal_requested_from(value: Option<&str>) -> bool {
    matches!(
        value.map(str::trim),
        Some(v) if v.eq_ignore_ascii_case("metal") || v.eq_ignore_ascii_case("mtl")
    )
}

/// Returns `true` when `VICTORY_GPU_BACKEND=metal` (or `mtl`) is set.
pub(crate) fn requested() -> bool {
    let value = std::env::var_os(GPU_BACKEND_ENV);
    metal_requested_from(value.as_deref().and_then(|v| v.to_str()))
}

/// The global Metal host instance, if available under Wine.
pub(crate) fn metal_host() -> Option<&'static MetalHost> {
    static METAL: OnceLock<Option<MetalHost>> = OnceLock::new();
    METAL.get_or_init(MetalHost::new).as_ref()
}

/// Returns the global Metal host scaffold only when `VICTORY_GPU_BACKEND=metal`
/// is set and `winemetal` initializes under Wine.
pub(crate) fn selected_host() -> Option<&'static MetalHost> {
    requested().then(metal_host).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_backend_switch_parses_metal_only() {
        assert!(!metal_requested_from(None));
        assert!(!metal_requested_from(Some("")));
        assert!(!metal_requested_from(Some("d3d12")));
        assert!(!metal_requested_from(Some("vulkan")));
        assert!(metal_requested_from(Some("metal")));
        assert!(metal_requested_from(Some(" Metal ")));
        assert!(metal_requested_from(Some("mtl")));
        assert!(metal_requested_from(Some("MTL")));
    }

    #[test]
    fn selected_host_matches_gpu_backend_env() {
        if requested() {
            assert_eq!(selected_host().is_some(), metal_host().is_some());
        } else {
            assert!(selected_host().is_none());
        }
    }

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
}
