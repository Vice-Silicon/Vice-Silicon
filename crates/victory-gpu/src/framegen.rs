//! MetalFX Frame Generation presenter state (`VICTORY_FRAMEGEN=1`) on the
//! native Metal host (`--host metal`).
//!
//! Takes packed depth + motion snapshots handed off by `fidelityfx::ffxDispatch`
//! (`crate::external::take_latest_framegen_snapshot`), splits them into
//! `MTLFXFrameInterpolator` inputs via `victory_metal::framegen::encode_split`,
//! generates an in-between frame via `victoryfx` (`interpolator::Client::encode`),
//! composites crisp UI pixels over it (`framegen::encode_ui_over`), and paces
//! presentation with `VictoryPresentPace`.

use std::ffi::c_void;
use std::sync::Arc;
use std::time::Instant;

use victory_metal::framegen::{self, Args as FgArgs, DEPTH_INVERTED, Kernels, Owned, Scratch, format};
use victory_metal::interpolator::{Client, Create, Encode};
use victory_metal::{Handle, Winemetal, texture_usage};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};

use crate::external::{self, FrameGenSnapshot};

/// RAII wrapper for a `victoryfx` `MTLFXFrameInterpolator` handle.
struct OwnedInterpolator {
    client: &'static Client,
    handle: Handle,
}

impl Drop for OwnedInterpolator {
    fn drop(&mut self) {
        if self.handle != 0 {
            self.client.release(self.handle);
        }
    }
}

// SAFETY: MetalFX interpolator handles are Objective-C objects usable across threads.
unsafe impl Send for OwnedInterpolator {}
// SAFETY: as above.
unsafe impl Sync for OwnedInterpolator {}

/// Cached `MTLFXFrameInterpolator` + scratch textures for one `(render, out, format)`.
struct Pipeline {
    render: [u32; 2],
    out_size: [u32; 2],
    color_fmt: u32,
    interpolator: Arc<OwnedInterpolator>,
    scratch: Arc<Scratch>,
    made: Arc<Owned>,
    primed: bool,
}

/// Per-presenter MetalFX Frame Generation state held by `host::Presenter`.
pub(crate) struct FrameGenPresenter {
    client: &'static Client,
    kernels: &'static Kernels,
    wm: &'static Winemetal,
    device: Handle,
    /// Copy of the last real presented frame (`COPY_DEST` between frames).
    prev_picture: Option<(ID3D12Resource, u32, u32, DXGI_FORMAT)>,
    /// D3D12 UAV texture that `encode_ui_over` writes (`UNORDERED_ACCESS` between frames).
    interp_out: Option<(ID3D12Resource, u32, u32, DXGI_FORMAT)>,
    pipeline: Option<Pipeline>,
    has_prev_valid: bool,
    last_real_present: Option<Instant>,
    smooth_dt: f64,
}

impl FrameGenPresenter {
    /// Initializes MetalFX Frame Generation for `device` (`MTLDevice` handle),
    /// logging the reason if `victoryfx` or MetalFX frame interpolation is
    /// unavailable.
    pub(crate) fn new(device: Handle) -> Result<Self, String> {
        let wm = Winemetal::get().ok_or("winemetal.dll unavailable")?;
        let client = Client::get()?;
        if !client.supported(device) {
            return Err("MTLFXFrameInterpolator not supported on this GPU/macOS".into());
        }
        let kernels = Kernels::get(wm, device)?;
        tracing::info!("MetalFX Frame Generation ready (victoryfx + MTLFXFrameInterpolator)");
        Ok(Self {
            client,
            kernels,
            wm,
            device,
            prev_picture: None,
            interp_out: None,
            pipeline: None,
            has_prev_valid: false,
            last_real_present: None,
            smooth_dt: 1.0 / 30.0,
        })
    }

    /// Ensures `prev_picture` (in `COPY_DEST`) and `interp_out` (in
    /// `UNORDERED_ACCESS`) match `(width, height, format)`.
    pub(crate) fn ensure_surfaces(
        &mut self,
        device: &ID3D12Device,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
    ) -> Option<(ID3D12Resource, ID3D12Resource)> {
        let prev_ok = self
            .prev_picture
            .as_ref()
            .is_some_and(|&(_, w, h, f)| (w, h, f) == (width, height, format));
        if !prev_ok {
            let tex = create_texture(
                device,
                width,
                height,
                format,
                D3D12_RESOURCE_FLAG_NONE,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )
            .ok()?;
            self.prev_picture = Some((tex, width, height, format));
            self.has_prev_valid = false;
            if let Some(p) = &mut self.pipeline {
                p.primed = false;
            }
        }
        let out_ok = self
            .interp_out
            .as_ref()
            .is_some_and(|&(_, w, h, f)| (w, h, f) == (width, height, format));
        if !out_ok {
            let tex = create_texture(
                device,
                width,
                height,
                format,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            )
            .ok()?;
            self.interp_out = Some((tex, width, height, format));
        }
        Some((
            self.prev_picture.as_ref()?.0.clone(),
            self.interp_out.as_ref()?.0.clone(),
        ))
    }

    /// Whether a previous valid frame is stored in `prev_picture`.
    pub(crate) fn has_prev(&self) -> bool {
        self.has_prev_valid
    }

    /// Marks `prev_picture` as populated and updates the smoothed inter-frame
    /// pacing interval, returning the half-frame pacing duration in seconds.
    pub(crate) fn mark_real_presented(&mut self) -> f64 {
        self.has_prev_valid = true;
        let now = Instant::now();
        if let Some(prev) = self.last_real_present {
            let dt = now.duration_since(prev).as_secs_f64();
            if dt.is_finite() && (0.004..=2.0).contains(&dt) {
                self.smooth_dt = self.smooth_dt * 0.7 + dt * 0.3;
            }
        }
        self.last_real_present = Some(now);
        (self.smooth_dt * 0.5).clamp(0.004, 0.25)
    }

    /// Returns the half-frame pacing duration to use before presenting the
    /// interpolated frame.
    pub(crate) fn half_frame_pace_secs(&self) -> f64 {
        (self.smooth_dt * 0.5).clamp(0.004, 0.25)
    }

    /// Records `encode_split` -> `MTLFXFrameInterpolator` -> `encode_ui_over`
    /// into `list` via `VictoryMetalRecord`. Returns `true` if recorded.
    pub(crate) fn record_interpolate(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        current: &ID3D12Resource,
        previous: &ID3D12Resource,
        interp_out: &ID3D12Resource,
        out_size: [u32; 2],
        snap: FrameGenSnapshot,
    ) -> bool {
        let (Some(curr_mt), Some(prev_mt), Some(out_mt)) = (
            external::metal_texture(current),
            external::metal_texture(previous),
            external::metal_texture(interp_out),
        ) else {
            return false;
        };
        let color_fmt = match curr_mt.pixel_format {
            71 => 70, // RGBA8_UNORM_SRGB -> RGBA8_UNORM
            81 => 80, // BGRA8_UNORM_SRGB -> BGRA8_UNORM
            f => f,
        };
        let render = snap.render;

        let need_rebuild = !self.pipeline.as_ref().is_some_and(|p| {
            p.render == render && p.out_size == out_size && p.color_fmt == color_fmt
        });
        if need_rebuild {
            let Some(scratch) = Scratch::new(self.wm, self.device, render, out_size) else {
                tracing::warn!(?render, ?out_size, "FrameGen: failed to allocate scratch textures");
                return false;
            };
            let rw_rt = texture_usage::SHADER_READ
                | texture_usage::SHADER_WRITE
                | texture_usage::RENDER_TARGET;
            let Some(made) = framegen::new_texture(self.wm, self.device, color_fmt, out_size, rw_rt)
            else {
                tracing::warn!(?out_size, color_fmt, "FrameGen: failed to allocate made texture");
                return false;
            };
            let mut create = Create {
                device: self.device,
                color_format: color_fmt,
                output_format: color_fmt,
                depth_format: format::R32_FLOAT,
                motion_format: format::RG16_FLOAT,
                input: render,
                output: out_size,
                ..Default::default()
            };
            let handle = match self.client.create(&mut create) {
                Ok(h) => h,
                Err(why) => {
                    tracing::warn!(
                        ?render,
                        ?out_size,
                        color_fmt,
                        %why,
                        "FrameGen: MTLFXFrameInterpolator creation failed"
                    );
                    return false;
                }
            };
            tracing::info!(
                ?render,
                ?out_size,
                color_fmt,
                "FrameGen: MTLFXFrameInterpolator created"
            );
            self.pipeline = Some(Pipeline {
                render,
                out_size,
                color_fmt,
                interpolator: Arc::new(OwnedInterpolator {
                    client: self.client,
                    handle,
                }),
                scratch: Arc::new(scratch),
                made: Arc::new(made),
                primed: false,
            });
        }

        let Some(pipe) = &mut self.pipeline else {
            return false;
        };
        let reset = snap.reset || !pipe.primed;
        pipe.primed = true;

        let delta_time = if snap.frame_ms.is_finite() && snap.frame_ms > 0.1 {
            (snap.frame_ms / 1000.0).clamp(1.0 / 240.0, 0.5)
        } else {
            self.smooth_dt.clamp(1.0 / 240.0, 0.5) as f32
        };
        let (near, far) = if snap.near.is_finite()
            && snap.far.is_finite()
            && snap.near > 0.0
            && snap.far > 0.0
        {
            (snap.near.min(snap.far), snap.near.max(snap.far))
        } else {
            (0.1, 1000.0)
        };
        let fov_degrees = if snap.fov_radians.is_finite() && snap.fov_radians > 0.05 {
            snap.fov_radians.to_degrees().clamp(15.0, 150.0)
        } else {
            60.0
        };

        let mut args = FgArgs::new(render, out_size);
        args.flags = if snap.depth_reversed { DEPTH_INVERTED } else { 0 };

        let work_box = Box::new(FrameGenWork {
            wm: self.wm,
            kernels: self.kernels,
            client: self.client,
            interpolator: pipe.interpolator.clone(),
            scratch: pipe.scratch.clone(),
            made: pipe.made.clone(),
            snapshot: snap.snapshot,
            _keep: [current.clone(), previous.clone(), interp_out.clone()],
            curr_mtl: curr_mt.texture,
            prev_mtl: prev_mt.texture,
            out_mtl: out_mt.texture,
            args,
            jitter: snap.jitter,
            delta_time,
            near,
            far,
            fov_degrees,
            aspect: out_size[0] as f32 / out_size[1].max(1) as f32,
            reset: u32::from(reset),
            depth_reversed: u32::from(snap.depth_reversed),
        });
        let work = victory_metal::external::Work {
            run: run_framegen,
            release: release_framegen,
            ctx: Box::into_raw(work_box).cast::<c_void>(),
            label: c"MetalFX FrameGen".as_ptr(),
        };
        external::metal_record(list, &work)
    }
}

struct FrameGenWork {
    wm: &'static Winemetal,
    kernels: &'static Kernels,
    client: &'static Client,
    interpolator: Arc<OwnedInterpolator>,
    scratch: Arc<Scratch>,
    made: Arc<Owned>,
    snapshot: Arc<Owned>,
    _keep: [ID3D12Resource; 3],
    curr_mtl: Handle,
    prev_mtl: Handle,
    out_mtl: Handle,
    args: FgArgs,
    jitter: [f32; 2],
    delta_time: f32,
    near: f32,
    far: f32,
    fov_degrees: f32,
    aspect: f32,
    reset: u32,
    depth_reversed: u32,
}

unsafe extern "system" fn run_framegen(ctx: *mut c_void, cmdbuf: Handle, fence: Handle) {
    // SAFETY: live `Box<FrameGenWork>` until `release_framegen`.
    let w = unsafe { &*ctx.cast::<FrameGenWork>() };
    // SAFETY: `cmdbuf` has no open encoder, `fence` orders encoders, and
    // `_keep` / `Arc`s keep all textures and the interpolator alive.
    unsafe {
        framegen::encode_split(
            w.wm,
            w.kernels,
            cmdbuf,
            fence,
            w.snapshot.0,
            &w.scratch,
            &w.args,
        );
        let mut enc = Encode {
            interpolator: w.interpolator.handle,
            command_buffer: cmdbuf,
            fence,
            color: w.curr_mtl,
            previous: w.prev_mtl,
            depth: w.scratch.interpolator_depth.0,
            motion: w.scratch.interpolator_motion.0,
            ui: 0,
            output: w.made.0,
            motion_scale: [1.0, 1.0],
            jitter: w.jitter,
            delta_time: w.delta_time,
            near: w.near,
            far: w.far,
            fov_degrees: w.fov_degrees,
            aspect: w.aspect,
            reset: w.reset,
            depth_reversed: w.depth_reversed,
            ui_composited: 0,
        };
        let status = w.client.encode(&mut enc);
        if status != 0 {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| {
                tracing::warn!(status = format_args!("{status:#x}"), "FrameGen: interpolator encode failed");
            });
            external::encode_blit_copy(w.wm, cmdbuf, fence, w.curr_mtl, w.out_mtl, w.args.out_size);
            return;
        }
        framegen::encode_ui_over(
            w.wm,
            w.kernels,
            cmdbuf,
            fence,
            w.curr_mtl,
            w.prev_mtl,
            w.snapshot.0,
            &w.scratch,
            w.made.0,
            w.out_mtl,
            &w.args,
        );
    }
}

unsafe extern "system" fn release_framegen(ctx: *mut c_void) {
    if !ctx.is_null() {
        // SAFETY: matches `Box::into_raw` in `record_interpolate`.
        drop(unsafe { Box::from_raw(ctx.cast::<FrameGenWork>()) });
    }
}

fn create_texture(
    device: &ID3D12Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: D3D12_RESOURCE_FLAGS,
    initial: D3D12_RESOURCE_STATES,
) -> windows::core::Result<ID3D12Resource> {
    let mut texture: Option<ID3D12Resource> = None;
    // SAFETY: plain committed 2D texture creation.
    unsafe {
        device.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                ..Default::default()
            },
            D3D12_HEAP_FLAG_NONE,
            &D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(width),
                Height: height,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Flags: flags,
                ..Default::default()
            },
            initial,
            None,
            &mut texture,
        )?;
    }
    texture.ok_or_else(windows::core::Error::empty)
}
