//! `HostDescriptors` implementation for the D3D12 [`Host`].

use super::Host;
use crate::backend::{DescriptorHeapKind, HostDescriptors};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_TYPELESS;

fn d3d_heap_kind(kind: DescriptorHeapKind) -> D3D12_DESCRIPTOR_HEAP_TYPE {
    match kind {
        DescriptorHeapKind::Resource => D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        DescriptorHeapKind::Sampler => D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
    }
}

impl HostDescriptors for Host {
    type Buffer = ID3D12Resource;
    type DescriptorHeap = ID3D12DescriptorHeap;
    type CpuDescriptor = D3D12_CPU_DESCRIPTOR_HANDLE;
    type DescriptorError = windows::core::Error;

    fn create_descriptor_heap(
        &self,
        kind: DescriptorHeapKind,
        count: u32,
        shader_visible: bool,
    ) -> windows::core::Result<ID3D12DescriptorHeap> {
        // SAFETY: plain D3D12 descriptor heap creation.
        unsafe {
            self.device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: d3d_heap_kind(kind),
                    NumDescriptors: count,
                    Flags: if shader_visible {
                        D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE
                    } else {
                        D3D12_DESCRIPTOR_HEAP_FLAG_NONE
                    },
                    NodeMask: 0,
                })
        }
    }

    fn descriptor_increment(&self, kind: DescriptorHeapKind) -> u32 {
        // SAFETY: plain device query.
        unsafe {
            self.device
                .GetDescriptorHandleIncrementSize(d3d_heap_kind(kind))
        }
    }

    fn copy_descriptors(
        &self,
        kind: DescriptorHeapKind,
        dsts: &[D3D12_CPU_DESCRIPTOR_HANDLE],
        srcs: &[D3D12_CPU_DESCRIPTOR_HANDLE],
    ) {
        if dsts.is_empty() {
            return;
        }
        debug_assert_eq!(dsts.len(), srcs.len());
        let count = dsts.len().min(srcs.len()) as u32;
        // SAFETY: callers provide valid CPU descriptor handles for matching heap types.
        unsafe {
            self.device.CopyDescriptors(
                count,
                dsts.as_ptr(),
                None,
                count,
                srcs.as_ptr(),
                None,
                d3d_heap_kind(kind),
            );
        }
    }

    fn copy_descriptors_simple(
        &self,
        kind: DescriptorHeapKind,
        count: u32,
        dst_start: D3D12_CPU_DESCRIPTOR_HANDLE,
        src_start: D3D12_CPU_DESCRIPTOR_HANDLE,
    ) {
        if count == 0 {
            return;
        }
        // SAFETY: callers provide contiguous CPU descriptor ranges in live heaps.
        unsafe {
            self.device
                .CopyDescriptorsSimple(count, dst_start, src_start, d3d_heap_kind(kind));
        }
    }

    fn create_null_sampler(&self, at: D3D12_CPU_DESCRIPTOR_HANDLE) {
        let desc = D3D12_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_POINT,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            ..Default::default()
        };
        // SAFETY: `at` names a valid slot in a sampler heap.
        unsafe { self.device.CreateSampler(&desc, at) };
    }

    fn create_raw_buffer_view(
        &self,
        buffer: Option<&ID3D12Resource>,
        first_dword: u64,
        dwords: u32,
        uav: bool,
        at: D3D12_CPU_DESCRIPTOR_HANDLE,
    ) {
        // SAFETY: `at` names a slot in a CBV/SRV/UAV heap; `buffer` is live or `None` (null view).
        unsafe {
            if uav {
                let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_TYPELESS,
                    ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_UAV {
                            FirstElement: first_dword,
                            NumElements: dwords,
                            Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                            ..Default::default()
                        },
                    },
                };
                self.device
                    .CreateUnorderedAccessView(buffer, None, Some(&desc), at);
            } else {
                let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                    Format: DXGI_FORMAT_R32_TYPELESS,
                    ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                    Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                    Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                        Buffer: D3D12_BUFFER_SRV {
                            FirstElement: first_dword,
                            NumElements: dwords,
                            StructureByteStride: 0,
                            Flags: D3D12_BUFFER_SRV_FLAG_RAW,
                        },
                    },
                };
                self.device
                    .CreateShaderResourceView(buffer, Some(&desc), at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::{DescriptorHeapKind, HostDescriptors, HostMemory};
    use windows::Win32::Graphics::Direct3D12::D3D12_CPU_DESCRIPTOR_HANDLE;

    #[test]
    fn host_descriptors_heap_copy_and_raw_view_roundtrip() {
        let Some(host) = super::super::host() else {
            return;
        };
        let _mode = super::super::ModeGuard::new(false, false);

        let res_step = host.descriptor_increment(DescriptorHeapKind::Resource);
        assert!(res_step > 0);
        let staging = host
            .create_descriptor_heap(DescriptorHeapKind::Resource, 4, false)
            .expect("staging resource heap");
        let visible = host
            .create_descriptor_heap(DescriptorHeapKind::Resource, 4, true)
            .expect("visible resource heap");
        let sampler_cpu = host
            .create_descriptor_heap(DescriptorHeapKind::Sampler, 2, false)
            .expect("staging sampler heap");
        let sampler_gpu = host
            .create_descriptor_heap(DescriptorHeapKind::Sampler, 2, true)
            .expect("visible sampler heap");

        // SAFETY: live heaps created with the requested capacities above.
        let (st_start, vis_start, sc_start, sg_start) = unsafe {
            (
                staging.GetCPUDescriptorHandleForHeapStart(),
                visible.GetCPUDescriptorHandleForHeapStart(),
                sampler_cpu.GetCPUDescriptorHandleForHeapStart(),
                sampler_gpu.GetCPUDescriptorHandleForHeapStart(),
            )
        };
        let slot = |base: D3D12_CPU_DESCRIPTOR_HANDLE, step: u32, i: u32| D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: base.ptr + (step * i) as usize,
        };

        let buf = host.default_buffer(256).expect("default buffer");
        host.create_raw_buffer_view(Some(&buf), 0, 16, false, slot(st_start, res_step, 0));
        host.create_raw_buffer_view(None, 0, 1, true, slot(st_start, res_step, 1));
        host.copy_descriptors(
            DescriptorHeapKind::Resource,
            &[slot(vis_start, res_step, 0), slot(vis_start, res_step, 1)],
            &[slot(st_start, res_step, 0), slot(st_start, res_step, 1)],
        );

        host.create_null_sampler(sc_start);
        host.copy_descriptors_simple(DescriptorHeapKind::Sampler, 1, sg_start, sc_start);
        // SAFETY: plain device health query.
        assert!(unsafe { host.device.GetDeviceRemovedReason() }.is_ok());
    }
}
