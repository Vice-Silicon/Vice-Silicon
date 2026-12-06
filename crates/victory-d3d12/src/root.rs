//! Root signatures in a format of our own: what
//! `D3D12SerializeVersionedRootSignature` hands out and only our
//! `CreateRootSignature` reads. Little-endian words: `VRS1`, flags, the
//! parameter count, the static sampler count; per parameter its type and
//! visibility, then a table's range count and ranges (type, count, base
//! register, space, flags, offset), a constants' register, space and count,
//! or a root view's register, space and flags; then each static sampler's 13
//! words as D3D12 lays them out. Version 1.0 descriptions become 1.1 ones.

use windows::Win32::Graphics::Direct3D12::*;

const MAGIC: u32 = u32::from_le_bytes(*b"VRS1");

/// A description to hand to the converter, and the storage it points into.
pub struct Parsed {
    pub flags: D3D12_ROOT_SIGNATURE_FLAGS,
    pub params: Vec<D3D12_ROOT_PARAMETER1>,
    /// The tables' ranges, which `params` points into: kept, never read.
    #[allow(dead_code)]
    ranges: Vec<Vec<D3D12_DESCRIPTOR_RANGE1>>,
    pub samplers: Vec<D3D12_STATIC_SAMPLER_DESC>,
    /// The serialised description it was made from, which names it (`cache`).
    pub bytes: Vec<u8>,
}

impl Parsed {
    /// Where each root parameter sits in the top-level argument buffer, in
    /// parameter order: (byte offset, size). The converter lays a root
    /// signature out in order, constants 4-byte aligned and addresses (root
    /// views, tables) 8-byte aligned (its user manual, "The top-level
    /// Argument Buffer").
    pub fn layout(&self) -> Vec<(u64, u64)> {
        let mut at = 0u64;
        self.params
            .iter()
            .map(|p| {
                let (align, size) = if p.ParameterType == D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS
                {
                    // SAFETY: the union member the type names.
                    (
                        4,
                        4 * u64::from(unsafe { p.Anonymous.Constants.Num32BitValues }),
                    )
                } else {
                    (8, 8)
                };
                at = at.next_multiple_of(align);
                let here = at;
                at += size;
                (here, size)
            })
            .collect()
    }

    /// Where the top-level argument buffer points to the table of the static
    /// samplers, or `None` without any: the converter appends that pointer
    /// after the last root parameter, 8-byte aligned, and reflects it as a
    /// `Table` with slot and space 0xffffffff. The table holds one entry per
    /// static sampler in the description's order, whatever their visibility
    /// (a shader's `s<n>` is the entry of the sampler at that position).
    pub fn static_sampler_table(&self) -> Option<u64> {
        if self.samplers.is_empty() {
            return None;
        }
        let end = self.layout().last().map_or(0, |&(at, size)| at + size);
        Some(end.next_multiple_of(8))
    }

    /// The version 1.1 description over this storage, valid while `self` is.
    pub fn desc(&self) -> D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
            Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
            Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
                Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                    NumParameters: self.params.len() as u32,
                    pParameters: self.params.as_ptr().cast_mut(),
                    NumStaticSamplers: self.samplers.len() as u32,
                    pStaticSamplers: self.samplers.as_ptr().cast_mut(),
                    Flags: self.flags,
                },
            },
        }
    }
}

/// Owned storage for the version 1.0 description exposed through the GPU API.
#[windows_core::implement(ID3D12RootSignatureDeserializer)]
pub(crate) struct Deserializer {
    desc: D3D12_ROOT_SIGNATURE_DESC,
    _parameters: Vec<D3D12_ROOT_PARAMETER>,
    _tables: Vec<Vec<D3D12_DESCRIPTOR_RANGE>>,
    _samplers: Vec<D3D12_STATIC_SAMPLER_DESC>,
}

impl Deserializer {
    pub(crate) fn new(
        Parsed {
            flags,
            params,
            ranges,
            samplers,
            ..
        }: Parsed,
    ) -> Self {
        let mut tables = Vec::with_capacity(ranges.len());
        let mut source_tables = ranges.iter();
        let mut parameters = Vec::with_capacity(params.len());
        for parameter in params {
            // SAFETY: `parse` initializes the union member named by ParameterType.
            let data = unsafe {
                match parameter.ParameterType {
                    D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => {
                        let source = source_tables.next().expect("one range list per table");
                        let table: Vec<_> = source
                            .iter()
                            .map(|range| D3D12_DESCRIPTOR_RANGE {
                                RangeType: range.RangeType,
                                NumDescriptors: range.NumDescriptors,
                                BaseShaderRegister: range.BaseShaderRegister,
                                RegisterSpace: range.RegisterSpace,
                                OffsetInDescriptorsFromTableStart: range
                                    .OffsetInDescriptorsFromTableStart,
                            })
                            .collect();
                        let desc = D3D12_ROOT_DESCRIPTOR_TABLE {
                            NumDescriptorRanges: table.len() as u32,
                            pDescriptorRanges: table.as_ptr(),
                        };
                        tables.push(table);
                        D3D12_ROOT_PARAMETER_0 {
                            DescriptorTable: desc,
                        }
                    }
                    D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => D3D12_ROOT_PARAMETER_0 {
                        Constants: parameter.Anonymous.Constants,
                    },
                    _ => {
                        let view = parameter.Anonymous.Descriptor;
                        D3D12_ROOT_PARAMETER_0 {
                            Descriptor: D3D12_ROOT_DESCRIPTOR {
                                ShaderRegister: view.ShaderRegister,
                                RegisterSpace: view.RegisterSpace,
                            },
                        }
                    }
                }
            };
            parameters.push(D3D12_ROOT_PARAMETER {
                ParameterType: parameter.ParameterType,
                Anonymous: data,
                ShaderVisibility: parameter.ShaderVisibility,
            });
        }
        Self {
            desc: D3D12_ROOT_SIGNATURE_DESC {
                NumParameters: parameters.len() as u32,
                pParameters: parameters.as_ptr(),
                NumStaticSamplers: samplers.len() as u32,
                pStaticSamplers: samplers.as_ptr(),
                Flags: flags,
            },
            _parameters: parameters,
            _tables: tables,
            _samplers: samplers,
        }
    }
}

impl ID3D12RootSignatureDeserializer_Impl for Deserializer_Impl {
    fn GetRootSignatureDesc(&self) -> *mut D3D12_ROOT_SIGNATURE_DESC {
        std::ptr::from_ref(&self.desc).cast_mut()
    }
}

/// `desc` in our format, or `None` for a version we do not know.
///
/// # Safety
/// `desc` and every array it points to are valid.
pub unsafe fn serialize(desc: &D3D12_VERSIONED_ROOT_SIGNATURE_DESC) -> Option<Vec<u8>> {
    let mut w: Vec<u32> = vec![MAGIC];
    // SAFETY: the union member the version names, by the caller.
    unsafe {
        match desc.Version {
            D3D_ROOT_SIGNATURE_VERSION_1_0 => {
                let d = &desc.Anonymous.Desc_1_0;
                w.extend([d.Flags.0 as u32, d.NumParameters, d.NumStaticSamplers]);
                for p in slice(d.pParameters, d.NumParameters) {
                    w.extend([p.ParameterType.0 as u32, p.ShaderVisibility.0 as u32]);
                    match p.ParameterType {
                        D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => {
                            let t = &p.Anonymous.DescriptorTable;
                            w.push(t.NumDescriptorRanges);
                            for r in slice(t.pDescriptorRanges, t.NumDescriptorRanges) {
                                w.extend([
                                    r.RangeType.0 as u32,
                                    r.NumDescriptors,
                                    r.BaseShaderRegister,
                                    r.RegisterSpace,
                                    0,
                                    r.OffsetInDescriptorsFromTableStart,
                                ]);
                            }
                        }
                        D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => {
                            let c = &p.Anonymous.Constants;
                            w.extend([c.ShaderRegister, c.RegisterSpace, c.Num32BitValues]);
                        }
                        _ => {
                            let v = &p.Anonymous.Descriptor;
                            w.extend([v.ShaderRegister, v.RegisterSpace, 0]);
                        }
                    }
                }
                samplers(&mut w, d.pStaticSamplers, d.NumStaticSamplers);
            }
            D3D_ROOT_SIGNATURE_VERSION_1_1 | D3D_ROOT_SIGNATURE_VERSION_1_2 => {
                let d = &desc.Anonymous.Desc_1_1;
                w.extend([d.Flags.0 as u32, d.NumParameters, d.NumStaticSamplers]);
                for p in slice(d.pParameters, d.NumParameters) {
                    w.extend([p.ParameterType.0 as u32, p.ShaderVisibility.0 as u32]);
                    match p.ParameterType {
                        D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => {
                            let t = &p.Anonymous.DescriptorTable;
                            w.push(t.NumDescriptorRanges);
                            for r in slice(t.pDescriptorRanges, t.NumDescriptorRanges) {
                                w.extend([
                                    r.RangeType.0 as u32,
                                    r.NumDescriptors,
                                    r.BaseShaderRegister,
                                    r.RegisterSpace,
                                    r.Flags.0 as u32,
                                    r.OffsetInDescriptorsFromTableStart,
                                ]);
                            }
                        }
                        D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => {
                            let c = &p.Anonymous.Constants;
                            w.extend([c.ShaderRegister, c.RegisterSpace, c.Num32BitValues]);
                        }
                        _ => {
                            let v = &p.Anonymous.Descriptor;
                            w.extend([v.ShaderRegister, v.RegisterSpace, v.Flags.0 as u32]);
                        }
                    }
                }
                samplers(&mut w, d.pStaticSamplers, d.NumStaticSamplers);
            }
            _ => return None,
        }
    }
    Some(w.iter().flat_map(|x| x.to_le_bytes()).collect())
}

/// # Safety
/// `p` points to `n` items (or `n` is 0).
pub(crate) unsafe fn slice<'a, T>(p: *const T, n: u32) -> &'a [T] {
    if n == 0 || p.is_null() {
        &[]
    } else {
        // SAFETY: by the caller.
        unsafe { std::slice::from_raw_parts(p, n as usize) }
    }
}

/// # Safety
/// `p` points to `n` sampler descriptions.
unsafe fn samplers(w: &mut Vec<u32>, p: *const D3D12_STATIC_SAMPLER_DESC, n: u32) {
    // SAFETY: by the caller; a sampler description is 13 plain words.
    for s in unsafe { slice(p, n) } {
        // SAFETY: a sampler description is 13 plain words.
        let words: [u32; 13] = unsafe { std::mem::transmute_copy(s) };
        w.extend(words);
    }
}

/// A root signature as D3D12 itself serializes it (a DXBC container with
/// an `RTS0` part, or the part alone: versions 1.0 to 1.2) in our format's
/// words, or `None` if it is not one. Other implementations hand such blobs
/// out (a frame recorded on D3DMetal holds them), and a shader may carry
/// one.
fn standard(bytes: &[u8]) -> Option<Vec<u32>> {
    let word = |b: &[u8], at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            b.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let part: &[u8] = if bytes.starts_with(b"DXBC") {
        let parts = word(bytes, 28)? as usize;
        (0..parts.min(64)).find_map(|i| {
            let at = word(bytes, 32 + 4 * i)? as usize;
            if bytes.get(at..at + 4)? != b"RTS0" {
                return None;
            }
            let size = word(bytes, at + 4)? as usize;
            bytes.get(at + 8..at + 8 + size)
        })?
    } else {
        bytes
    };
    let r = |at: usize| word(part, at);
    let version = r(0)?;
    if !(1..=3).contains(&version) {
        return None;
    }
    let (count, params_at, samplers, samplers_at, flags) = (r(4)?, r(8)?, r(12)?, r(16)?, r(20)?);
    let mut w = vec![MAGIC, flags, count, samplers];
    for i in 0..count as usize {
        let at = params_at as usize + 12 * i;
        let (kind, visibility, payload) = (r(at)?, r(at + 4)?, r(at + 8)? as usize);
        w.extend([kind, visibility]);
        match D3D12_ROOT_PARAMETER_TYPE(kind as i32) {
            D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => {
                let (n, ranges) = (r(payload)?, r(payload + 4)? as usize);
                w.push(n);
                for k in 0..n as usize {
                    if version == 1 {
                        let at = ranges + 20 * k;
                        w.extend([r(at)?, r(at + 4)?, r(at + 8)?, r(at + 12)?, 0, r(at + 16)?]);
                    } else {
                        let at = ranges + 24 * k;
                        w.extend([
                            r(at)?,
                            r(at + 4)?,
                            r(at + 8)?,
                            r(at + 12)?,
                            r(at + 16)?,
                            r(at + 20)?,
                        ]);
                    }
                }
            }
            D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => {
                w.extend([r(payload)?, r(payload + 4)?, r(payload + 8)?]);
            }
            _ => w.extend([
                r(payload)?,
                r(payload + 4)?,
                if version == 1 { 0 } else { r(payload + 8)? },
            ]),
        }
    }
    // Version 1.2's static samplers have a 14th word, their flags.
    let size = if version == 3 { 56 } else { 52 };
    for i in 0..samplers as usize {
        let at = samplers_at as usize + size * i;
        for k in 0..13 {
            w.push(r(at + 4 * k)?);
        }
    }
    Some(w)
}

/// Our format, or D3D12's own ([`standard`]), into a description; `None`
/// if it is neither.
pub fn parse(bytes: &[u8]) -> Option<Parsed> {
    let mut words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect();
    if words.first() != Some(&MAGIC) {
        words = standard(bytes)?;
    }
    let mut it = words.into_iter();
    if it.next()? != MAGIC {
        return None;
    }
    let flags = D3D12_ROOT_SIGNATURE_FLAGS(it.next()? as i32);
    let (nparams, nsamplers) = (it.next()?, it.next()?);
    if nparams as usize > it.len() / 2 || nsamplers as usize > it.len() / 13 {
        return None;
    }
    let mut params = Vec::with_capacity(nparams as usize);
    let mut ranges: Vec<Vec<D3D12_DESCRIPTOR_RANGE1>> = Vec::new();
    for _ in 0..nparams {
        let kind = D3D12_ROOT_PARAMETER_TYPE(it.next()? as i32);
        let vis = D3D12_SHADER_VISIBILITY(it.next()? as i32);
        let anon = match kind {
            D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => {
                let n = it.next()?;
                if n as usize > it.len() / 6 {
                    return None;
                }
                let mut table = Vec::with_capacity(n as usize);
                for _ in 0..n {
                    table.push(D3D12_DESCRIPTOR_RANGE1 {
                        RangeType: D3D12_DESCRIPTOR_RANGE_TYPE(it.next()? as i32),
                        NumDescriptors: it.next()?,
                        BaseShaderRegister: it.next()?,
                        RegisterSpace: it.next()?,
                        Flags: D3D12_DESCRIPTOR_RANGE_FLAGS(it.next()? as i32),
                        OffsetInDescriptorsFromTableStart: it.next()?,
                    });
                }
                let a = D3D12_ROOT_PARAMETER1_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 {
                        NumDescriptorRanges: n,
                        pDescriptorRanges: table.as_ptr().cast_mut(),
                    },
                };
                ranges.push(table);
                a
            }
            D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => D3D12_ROOT_PARAMETER1_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: it.next()?,
                    RegisterSpace: it.next()?,
                    Num32BitValues: it.next()?,
                },
            },
            _ => D3D12_ROOT_PARAMETER1_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                    ShaderRegister: it.next()?,
                    RegisterSpace: it.next()?,
                    Flags: D3D12_ROOT_DESCRIPTOR_FLAGS(it.next()? as i32),
                },
            },
        };
        params.push(D3D12_ROOT_PARAMETER1 {
            ParameterType: kind,
            Anonymous: anon,
            ShaderVisibility: vis,
        });
    }
    let mut samplers = Vec::with_capacity(nsamplers as usize);
    for _ in 0..nsamplers {
        let mut words = [0u32; 13];
        for w in &mut words {
            *w = it.next()?;
        }
        // SAFETY: a sampler description is 13 plain words.
        samplers
            .push(unsafe { std::mem::transmute::<[u32; 13], D3D12_STATIC_SAMPLER_DESC>(words) });
    }
    Some(Parsed {
        flags,
        params,
        ranges,
        samplers,
        bytes: bytes.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A version 1.1 `RTS0` part in a DXBC container, as D3D12 serializes
    /// one: a table of four SRVs from t2 in space 1, eight constants at b0,
    /// a root CBV at b1, and one static sampler.
    fn container() -> Vec<u8> {
        let mut rts: Vec<u32> = vec![2, 3, 24, 1, 0, 0x1];
        // Parameters at 24; their payloads after them, at 60.
        let params_end = 24 + 3 * 12;
        let (table, ranges, constants, view) = (
            params_end,
            params_end + 8,
            params_end + 8 + 24,
            params_end + 8 + 24 + 12,
        );
        let samplers = view + 12;
        rts[4] = samplers;
        rts.extend([0, 0, table]);
        rts.extend([1, 0, constants]);
        rts.extend([2, 5, view]);
        rts.extend([1, ranges]);
        rts.extend([0, 4, 2, 1, 0x4, 0]);
        rts.extend([0, 0, 8]);
        rts.extend([1, 0, 0x2]);
        rts.extend([0x15, 3, 3, 1, 0, 16, 4, 0, 0, 0x7f7f_ffff, 3, 0, 1]);
        let part: Vec<u8> = rts.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut out = b"DXBC".to_vec();
        out.extend([0; 16]);
        out.extend(1u16.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        let total = 32 + 4 + 8 + part.len();
        out.extend((total as u32).to_le_bytes());
        out.extend(1u32.to_le_bytes());
        out.extend(36u32.to_le_bytes());
        out.extend(b"RTS0");
        out.extend((part.len() as u32).to_le_bytes());
        out.extend(part);
        out
    }

    #[test]
    fn deserializer_exposes_version_one_parameters_for_both_formats() {
        use windows_core::Interface;

        let standard = container();
        let parsed = parse(&standard).unwrap();
        // SAFETY: parsed keeps the description's arrays alive.
        let private = unsafe { serialize(&parsed.desc()) }.unwrap();
        for mut bytes in [standard, private] {
            let mut out = std::ptr::null_mut();
            // SAFETY: the bytes, interface ID and output pointer are valid.
            let result = unsafe {
                crate::D3D12CreateRootSignatureDeserializer(
                    bytes.as_ptr(),
                    bytes.len(),
                    &ID3D12RootSignatureDeserializer::IID,
                    &mut out,
                )
            };
            assert_eq!(result, crate::S_OK);
            bytes.fill(0);
            drop(bytes);
            // SAFETY: the export returned an owned deserializer interface.
            let reader = unsafe { ID3D12RootSignatureDeserializer::from_raw(out) };
            // SAFETY: the reader owns the description and its arrays.
            unsafe {
                let desc = &*reader.GetRootSignatureDesc();
                assert_eq!(desc.NumParameters, 3);
                assert_eq!(desc.NumStaticSamplers, 1);
                let table = (*desc.pParameters).Anonymous.DescriptorTable;
                assert_eq!(table.NumDescriptorRanges, 1);
                let range = &*table.pDescriptorRanges;
                assert_eq!(
                    (
                        range.NumDescriptors,
                        range.BaseShaderRegister,
                        range.RegisterSpace
                    ),
                    (4, 2, 1)
                );
                assert_eq!(
                    (*desc.pParameters.add(1))
                        .Anonymous
                        .Constants
                        .Num32BitValues,
                    8
                );
                assert_eq!(
                    (*desc.pParameters.add(2))
                        .Anonymous
                        .Descriptor
                        .ShaderRegister,
                    1
                );
            }
        }
    }

    #[test]
    fn a_root_signature_d3d12_serialized_is_read() {
        let p = parse(&container()).expect("a standard root signature");
        assert_eq!(p.flags.0, 1);
        assert_eq!(p.params.len(), 3);
        assert_eq!(
            p.params[0].ParameterType,
            D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE
        );
        // SAFETY: the union members the types name.
        unsafe {
            let t = p.params[0].Anonymous.DescriptorTable;
            assert_eq!(t.NumDescriptorRanges, 1);
            let r = *t.pDescriptorRanges;
            assert_eq!(
                (
                    r.RangeType.0,
                    r.NumDescriptors,
                    r.BaseShaderRegister,
                    r.RegisterSpace,
                    r.Flags.0
                ),
                (0, 4, 2, 1, 0x4)
            );
            let c = p.params[1].Anonymous.Constants;
            assert_eq!(
                (c.ShaderRegister, c.RegisterSpace, c.Num32BitValues),
                (0, 0, 8)
            );
            let v = p.params[2].Anonymous.Descriptor;
            assert_eq!((v.ShaderRegister, v.Flags.0), (1, 0x2));
        }
        assert_eq!(p.params[2].ShaderVisibility.0, 5);
        assert_eq!(p.samplers.len(), 1);
        assert_eq!(p.samplers[0].Filter.0, 0x15);
        assert_eq!(p.samplers[0].ShaderRegister, 3);
        assert_eq!(p.samplers[0].ShaderVisibility.0, 1);
        // Not a root signature at all.
        assert!(parse(b"DXBC").is_none());
        assert!(parse(&[0; 24]).is_none());
    }
}
