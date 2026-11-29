//! Metal for VIctory's Windows code under Wine, through DXMT's `winemetal`
//! (issue #221, `docs/backend.md`).
//!
//! VIctory runs on a Mac as a Windows program under Wine, so it cannot call
//! Metal directly. DXMT (3Shain/dxmt) solved that for its D3D11 layer with
//! `winemetal`: a Wine builtin DLL (`winemetal.dll`) whose exports forward
//! through a Wine unix call to a Mach-O library (`winemetal.so`) that drives
//! Metal. This crate loads that DLL at run time and calls it; nothing links
//! against it, so a build or a host without it is unaffected.
//!
//! The ABI here is `winemetal.h` of DXMT v0.80 (MIT), the release
//! `tools/macos/install-winemetal.sh` installs. Every struct below mirrors
//! one of that header, with its size checked at compile time; a newer DXMT
//! changes nothing until the pin moves.
//!
//! What it is for: a Metal host (`HostGpu`, `HostMemory`, `HostCommands` in
//! `victory-gpu`) whose buffers are the title's own memory, wrapped with
//! `newBufferWithBytesNoCopy` (`MTLDevice_newBuffer` with a memory pointer),
//! instead of host copies of it. This first part is the bridge and a test
//! that proves the wrapping under Wine and Rosetta.

use std::ffi::{c_char, c_void};

/// A Metal object as `winemetal` names it (`obj_handle_t`; 0 is none).
pub type Handle = u64;

/// `WMTMemoryPointer` (x86-64: just the pointer).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MemoryPointer {
    pub ptr: *mut c_void,
}

/// `WMTConstMemoryPointer`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ConstMemoryPointer {
    pub ptr: *const c_void,
}

/// `WMTResourceOptions`: CPU and GPU share the memory.
pub const STORAGE_SHARED: u32 = 0;
/// `WMTResourceOptions`: hazards not tracked by Metal (we place barriers).
pub const HAZARD_UNTRACKED: u32 = 256;

/// `WMTBufferInfo`: with `memory.ptr` set, the buffer is made over that
/// memory without a copy (`newBufferWithBytesNoCopy`); its GPU address comes
/// back in `gpu_address`.
#[repr(C)]
#[derive(Debug)]
pub struct BufferInfo {
    pub length: u64,
    pub options: u32,
    pub memory: MemoryPointer,
    pub gpu_address: u64,
}

/// `WMTSize`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Size {
    pub width: u64,
    pub height: u64,
    pub depth: u64,
}

/// `WMTComputePipelineInfo`.
#[repr(C)]
#[derive(Debug)]
pub struct ComputePipelineInfo {
    pub compute_function: Handle,
    pub binary_archives_for_lookup: ConstMemoryPointer,
    pub binary_archive_for_serialization: Handle,
    pub num_binary_archives_for_lookup: u8,
    pub fail_on_binary_archive_miss: bool,
    pub padding: u8,
    pub tgsize_is_multiple_of_sgwidth: bool,
    pub immutable_buffers: u32,
}

/// `WMTComputeCommandType` values used here.
pub mod compute {
    pub const DISPATCH: u16 = 1;
    pub const SET_PSO: u16 = 3;
    pub const SET_BUFFER: u16 = 4;
    pub const MEMORY_BARRIER: u16 = 12;
}

/// `wmtcmd_base`: every command starts so; `next` chains them.
#[repr(C)]
#[derive(Debug)]
pub struct CmdBase {
    pub kind: u16,
    pub reserved: [u16; 3],
    pub next: ConstMemoryPointer,
}

/// `wmtcmd_compute_setpso`.
#[repr(C)]
#[derive(Debug)]
pub struct CmdSetPso {
    pub base: CmdBase,
    pub pso: Handle,
    pub threadgroup_size: Size,
}

/// `wmtcmd_compute_setbuffer`.
#[repr(C)]
#[derive(Debug)]
pub struct CmdSetBuffer {
    pub base: CmdBase,
    pub buffer: Handle,
    pub offset: u64,
    pub index: u8,
}

/// `wmtcmd_compute_dispatch` (threadgroups).
#[repr(C)]
#[derive(Debug)]
pub struct CmdDispatch {
    pub base: CmdBase,
    pub size: Size,
}

const _: () = {
    assert!(size_of::<BufferInfo>() == 32);
    assert!(size_of::<ComputePipelineInfo>() == 32);
    assert!(size_of::<CmdBase>() == 16);
    assert!(size_of::<CmdSetPso>() == 48);
    assert!(size_of::<CmdSetBuffer>() == 40);
    assert!(size_of::<CmdDispatch>() == 40);
};

impl CmdBase {
    /// A command of `kind` followed by nothing.
    pub const fn new(kind: u16) -> Self {
        CmdBase {
            kind,
            reserved: [0; 3],
            next: ConstMemoryPointer {
                ptr: std::ptr::null(),
            },
        }
    }
}

/// `WMTCommandBufferStatus`.
#[repr(u64)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandBufferStatus {
    NotEnqueued = 0,
    Enqueued = 1,
    Committed = 2,
    Scheduled = 3,
    Completed = 4,
    Error = 5,
}

/// The `winemetal` exports used so far, loaded once.
#[allow(non_snake_case)]
pub struct Winemetal {
    pub WMTCopyAllDevices: unsafe extern "C" fn() -> Handle,
    pub NSArray_object: unsafe extern "C" fn(Handle, u64) -> Handle,
    pub NSObject_retain: unsafe extern "C" fn(Handle),
    pub NSObject_release: unsafe extern "C" fn(Handle),
    pub NSAutoreleasePool_alloc_init: unsafe extern "C" fn() -> Handle,
    pub MTLDevice_newCommandQueue: unsafe extern "C" fn(Handle, u64) -> Handle,
    pub MTLDevice_newBuffer: unsafe extern "C" fn(Handle, *mut BufferInfo) -> Handle,
    pub DispatchData_alloc_init: unsafe extern "C" fn(u64, u64) -> Handle,
    pub MTLDevice_newLibrary: unsafe extern "C" fn(Handle, Handle, *mut Handle) -> Handle,
    pub MTLLibrary_newFunction: unsafe extern "C" fn(Handle, *const c_char) -> Handle,
    pub MTLDevice_newComputePipelineState:
        unsafe extern "C" fn(Handle, *const ComputePipelineInfo, *mut Handle) -> Handle,
    pub MTLCommandQueue_commandBuffer: unsafe extern "C" fn(Handle) -> Handle,
    pub MTLCommandBuffer_computeCommandEncoder: unsafe extern "C" fn(Handle, bool) -> Handle,
    pub MTLComputeCommandEncoder_encodeCommands: unsafe extern "C" fn(Handle, *const CmdBase),
    pub MTLCommandEncoder_endEncoding: unsafe extern "C" fn(Handle),
    pub MTLCommandBuffer_commit: unsafe extern "C" fn(Handle),
    pub MTLCommandBuffer_waitUntilCompleted: unsafe extern "C" fn(Handle),
    pub MTLCommandBuffer_status: unsafe extern "C" fn(Handle) -> CommandBufferStatus,
}

#[cfg(windows)]
impl Winemetal {
    /// `winemetal.dll`'s exports, or `None` where it is not installed (on
    /// Windows, or a Wine without it): the Metal host is then unavailable.
    pub fn get() -> Option<&'static Winemetal> {
        static LOADED: std::sync::OnceLock<Option<Winemetal>> = std::sync::OnceLock::new();
        LOADED.get_or_init(Self::load).as_ref()
    }

    // Each `export!` transmutes to the type of the field it fills, which
    // states the export's C signature; spelling it twice would only let the
    // two drift apart.
    #[allow(clippy::missing_transmute_annotations)]
    fn load() -> Option<Winemetal> {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
        // SAFETY: a NUL-terminated name; loading a DLL runs its DllMain,
        // which for winemetal only connects its unix library.
        let module = unsafe { LoadLibraryA(c"winemetal.dll".as_ptr().cast()) };
        if module.is_null() {
            return None;
        }
        macro_rules! export {
            ($name:ident) => {{
                let name = concat!(stringify!($name), "\0").as_ptr();
                // SAFETY: a module we loaded and a NUL-terminated name.
                let f = unsafe { GetProcAddress(module, name) }?;
                // SAFETY: the export of that name has the C signature of
                // winemetal.h (v0.80) that the field declares.
                unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, _>(f) }
            }};
        }
        Some(Winemetal {
            WMTCopyAllDevices: export!(WMTCopyAllDevices),
            NSArray_object: export!(NSArray_object),
            NSObject_retain: export!(NSObject_retain),
            NSObject_release: export!(NSObject_release),
            NSAutoreleasePool_alloc_init: export!(NSAutoreleasePool_alloc_init),
            MTLDevice_newCommandQueue: export!(MTLDevice_newCommandQueue),
            MTLDevice_newBuffer: export!(MTLDevice_newBuffer),
            DispatchData_alloc_init: export!(DispatchData_alloc_init),
            MTLDevice_newLibrary: export!(MTLDevice_newLibrary),
            MTLLibrary_newFunction: export!(MTLLibrary_newFunction),
            MTLDevice_newComputePipelineState: export!(MTLDevice_newComputePipelineState),
            MTLCommandQueue_commandBuffer: export!(MTLCommandQueue_commandBuffer),
            MTLCommandBuffer_computeCommandEncoder: export!(MTLCommandBuffer_computeCommandEncoder),
            MTLComputeCommandEncoder_encodeCommands: export!(
                MTLComputeCommandEncoder_encodeCommands
            ),
            MTLCommandEncoder_endEncoding: export!(MTLCommandEncoder_endEncoding),
            MTLCommandBuffer_commit: export!(MTLCommandBuffer_commit),
            MTLCommandBuffer_waitUntilCompleted: export!(MTLCommandBuffer_waitUntilCompleted),
            MTLCommandBuffer_status: export!(MTLCommandBuffer_status),
        })
    }

    /// The first Metal device (an Apple Silicon Mac has one), retained.
    pub fn default_device(&self) -> Option<Handle> {
        // SAFETY: winemetal calls; the array is ours to release, the device
        // is retained before it goes.
        unsafe {
            let all = (self.WMTCopyAllDevices)();
            if all == 0 {
                return None;
            }
            let device = (self.NSArray_object)(all, 0);
            if device != 0 {
                (self.NSObject_retain)(device);
            }
            (self.NSObject_release)(all);
            (device != 0).then_some(device)
        }
    }

    /// A buffer over `len` bytes of our memory at `ptr`, shared with the
    /// GPU without a copy, and its GPU address.
    ///
    /// # Safety
    /// `ptr..ptr + len` stays mapped and is not freed while the buffer lives.
    pub unsafe fn buffer_over(
        &self,
        device: Handle,
        ptr: *mut c_void,
        len: u64,
    ) -> Option<(Handle, u64)> {
        let mut info = BufferInfo {
            length: len,
            options: STORAGE_SHARED,
            memory: MemoryPointer { ptr },
            gpu_address: 0,
        };
        // SAFETY: by the caller; `info` outlives the call.
        let buffer = unsafe { (self.MTLDevice_newBuffer)(device, &mut info) };
        (buffer != 0 && info.memory.ptr == ptr).then_some((buffer, info.gpu_address))
    }

    /// A compute pipeline for `function` of the metallib `bytes`.
    pub fn compute_pipeline(
        &self,
        device: Handle,
        bytes: &[u8],
        function: &std::ffi::CStr,
    ) -> Result<Handle, &'static str> {
        // SAFETY: winemetal calls; `bytes` and `function` outlive them.
        unsafe {
            let data = (self.DispatchData_alloc_init)(bytes.as_ptr() as u64, bytes.len() as u64);
            let mut error = 0;
            let library = (self.MTLDevice_newLibrary)(device, data, &mut error);
            (self.NSObject_release)(data);
            if library == 0 {
                return Err("the metallib was refused");
            }
            let f = (self.MTLLibrary_newFunction)(library, function.as_ptr());
            if f == 0 {
                (self.NSObject_release)(library);
                return Err("no such function in the metallib");
            }
            let info = ComputePipelineInfo {
                compute_function: f,
                binary_archives_for_lookup: ConstMemoryPointer {
                    ptr: std::ptr::null(),
                },
                binary_archive_for_serialization: 0,
                num_binary_archives_for_lookup: 0,
                fail_on_binary_archive_miss: false,
                padding: 0,
                tgsize_is_multiple_of_sgwidth: false,
                immutable_buffers: 0,
            };
            let mut error = 0;
            let pso = (self.MTLDevice_newComputePipelineState)(device, &info, &mut error);
            (self.NSObject_release)(f);
            (self.NSObject_release)(library);
            if pso == 0 {
                Err("the compute pipeline was refused")
            } else {
                Ok(pso)
            }
        }
    }

    /// Runs `groups` threadgroups of `threads` threads of `pso` with
    /// `buffer` at index 0, on a command buffer of `queue`, and waits for
    /// it. Its status at the end.
    pub fn dispatch_and_wait(
        &self,
        queue: Handle,
        pso: Handle,
        buffer: Handle,
        threads: u64,
        groups: u64,
    ) -> CommandBufferStatus {
        let dispatch = CmdDispatch {
            base: CmdBase::new(compute::DISPATCH),
            size: Size {
                width: groups,
                height: 1,
                depth: 1,
            },
        };
        let mut set_buffer = CmdSetBuffer {
            base: CmdBase::new(compute::SET_BUFFER),
            buffer,
            offset: 0,
            index: 0,
        };
        set_buffer.base.next.ptr = (&raw const dispatch).cast();
        let mut set_pso = CmdSetPso {
            base: CmdBase::new(compute::SET_PSO),
            pso,
            threadgroup_size: Size {
                width: threads,
                height: 1,
                depth: 1,
            },
        };
        set_pso.base.next.ptr = (&raw const set_buffer).cast();
        // SAFETY: winemetal calls on objects of ours; the command chain lives
        // on this stack until `encodeCommands` returns. The command buffer
        // and its encoder come back autoreleased: a pool of this thread's
        // holds them until the status is read (unix calls run on the
        // calling thread, so the pool spans them).
        unsafe {
            let pool = (self.NSAutoreleasePool_alloc_init)();
            let cmdbuf = (self.MTLCommandQueue_commandBuffer)(queue);
            let encoder = (self.MTLCommandBuffer_computeCommandEncoder)(cmdbuf, false);
            (self.MTLComputeCommandEncoder_encodeCommands)(encoder, &set_pso.base);
            (self.MTLCommandEncoder_endEncoding)(encoder);
            (self.MTLCommandBuffer_commit)(cmdbuf);
            (self.MTLCommandBuffer_waitUntilCompleted)(cmdbuf);
            let status = (self.MTLCommandBuffer_status)(cmdbuf);
            (self.NSObject_release)(pool);
            status
        }
    }
}
