//! Minimal Pure-Rust WDDM User-Mode Display Driver (`dummygpu_umd.dll`).
//!
//! Exports `OpenAdapter10_2` and `OpenAdapter10` so DXGI, D3D11, and Windows
//! Task Manager cleanly enumerate and display every artificial dummy GPU
//! backed by `dummygpu_kmd.sys`.

use core::ffi::c_void;
use core::ptr;
use dummygpu_shared::DummyGpuConfigRaw;

type HResult = i32;
const S_OK: HResult = 0;
const E_INVALIDARG: HResult = 0x8007_0057u32 as i32;
const E_NOTIMPL: HResult = 0x8000_4001u32 as i32;
const HRESULT_INSUFFICIENT_BUFFER: HResult = 0x8007_007Au32 as i32;

/// D3D11.0 DDI supported version token (matches `D3D11_0_DDI_SUPPORTED`).
const D3D11_0_DDI_INTERFACE_VERSION: u64 = 0x000B_0000;
const D3D11_0_DDI_BUILD_VERSION: u64 = 0x0001;
const D3D11_0_DDI_SUPPORTED: u64 =
    (D3D11_0_DDI_INTERFACE_VERSION << 32) | (D3D11_0_DDI_BUILD_VERSION << 16);

/// D3D10.1 DDI supported version token.
const D3D10_1_DDI_INTERFACE_VERSION: u64 = 0x000A_0001;
const D3D10_1_DDI_SUPPORTED: u64 =
    (D3D10_1_DDI_INTERFACE_VERSION << 32) | (D3D11_0_DDI_BUILD_VERSION << 16);

const D3D11DDICAPS_3DPIPELINESUPPORT: u32 = 1;
const D3D11DDI_ENCODE_3DPIPELINESUPPORT_CAP: u32 = 0x01; // D3D11_0_PIPELINE_LEVEL

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3d10DdiHAdapter {
    pub p_drv_private: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3d10DdiHRtAdapter {
    pub handle: *mut c_void,
}

#[repr(C)]
pub struct D3d10_2DdiArgGetCaps {
    pub cap_type: u32,
    pub p_info: *mut c_void,
    pub p_data: *mut c_void,
    pub data_size: u32,
}

#[repr(C)]
pub struct D3d10DdiAdapterFuncs {
    pub pfn_calc_private_device_size:
        Option<unsafe extern "system" fn(D3d10DdiHAdapter, *const c_void) -> usize>,
    pub pfn_create_device:
        Option<unsafe extern "system" fn(D3d10DdiHAdapter, *mut c_void) -> HResult>,
    pub pfn_close_adapter: Option<unsafe extern "system" fn(D3d10DdiHAdapter) -> HResult>,
}

#[repr(C)]
pub struct D3d10_2DdiAdapterFuncs {
    pub pfn_calc_private_device_size:
        Option<unsafe extern "system" fn(D3d10DdiHAdapter, *const c_void) -> usize>,
    pub pfn_create_device:
        Option<unsafe extern "system" fn(D3d10DdiHAdapter, *mut c_void) -> HResult>,
    pub pfn_close_adapter: Option<unsafe extern "system" fn(D3d10DdiHAdapter) -> HResult>,
    pub pfn_get_supported_versions:
        Option<unsafe extern "system" fn(D3d10DdiHAdapter, *mut u32, *mut u64) -> HResult>,
    pub pfn_get_caps:
        Option<unsafe extern "system" fn(D3d10DdiHAdapter, *const D3d10_2DdiArgGetCaps) -> HResult>,
}

#[repr(C)]
pub union AdapterFuncsUnion {
    pub p_adapter_funcs: *mut D3d10DdiAdapterFuncs,
    pub p_adapter_funcs_2: *mut D3d10_2DdiAdapterFuncs,
}

#[repr(C)]
pub struct D3d10DdiArgOpenAdapter {
    pub h_rt_adapter: D3d10DdiHRtAdapter,
    pub h_adapter: D3d10DdiHAdapter,
    pub interface: u32,
    pub version: u32,
    pub p_adapter_callbacks: *const c_void,
    pub funcs: AdapterFuncsUnion,
}

/// Private per-adapter state allocated during `OpenAdapter10_2` / `OpenAdapter10`.
struct UmdAdapterContext {
    _rt_handle: *mut c_void,
    _interface: u32,
    _version: u32,
    _config: DummyGpuConfigRaw,
}

unsafe extern "system" fn calc_private_device_size(
    _h_adapter: D3d10DdiHAdapter,
    _p_args: *const c_void,
) -> usize {
    256
}

unsafe extern "system" fn create_device(
    _h_adapter: D3d10DdiHAdapter,
    _p_args: *mut c_void,
) -> HResult {
    // Artificial dummy GPUs expose full WDDM telemetry & enumeration to DXGI and
    // Task Manager without pretending to execute real hardware D3D11 draw calls.
    E_NOTIMPL
}

unsafe extern "system" fn close_adapter(h_adapter: D3d10DdiHAdapter) -> HResult {
    if !h_adapter.p_drv_private.is_null() {
        let _ = Box::from_raw(h_adapter.p_drv_private as *mut UmdAdapterContext);
    }
    S_OK
}

unsafe extern "system" fn get_supported_versions(
    _h_adapter: D3d10DdiHAdapter,
    pu_entries: *mut u32,
    p_supported_versions: *mut u64,
) -> HResult {
    if pu_entries.is_null() {
        return E_INVALIDARG;
    }

    const VERSIONS: [u64; 2] = [D3D11_0_DDI_SUPPORTED, D3D10_1_DDI_SUPPORTED];

    if p_supported_versions.is_null() {
        *pu_entries = VERSIONS.len() as u32;
        return S_OK;
    }

    if (*pu_entries as usize) < VERSIONS.len() {
        *pu_entries = VERSIONS.len() as u32;
        return HRESULT_INSUFFICIENT_BUFFER;
    }

    ptr::copy_nonoverlapping(VERSIONS.as_ptr(), p_supported_versions, VERSIONS.len());
    *pu_entries = VERSIONS.len() as u32;
    S_OK
}

unsafe extern "system" fn get_caps(
    _h_adapter: D3d10DdiHAdapter,
    p_get_caps: *const D3d10_2DdiArgGetCaps,
) -> HResult {
    if p_get_caps.is_null() {
        return E_INVALIDARG;
    }
    let req = &*p_get_caps;
    if !req.p_data.is_null() && req.data_size > 0 {
        ptr::write_bytes(req.p_data as *mut u8, 0, req.data_size as usize);
        if req.cap_type == D3D11DDICAPS_3DPIPELINESUPPORT && req.data_size >= 4 {
            *(req.p_data as *mut u32) = D3D11DDI_ENCODE_3DPIPELINESUPPORT_CAP;
        }
    }
    S_OK
}

/// Primary WDDM D3D10.2 / D3D11 User-Mode Display Driver entry point.
#[no_mangle]
pub unsafe extern "system" fn OpenAdapter10_2(p_open_data: *mut D3d10DdiArgOpenAdapter) -> HResult {
    if p_open_data.is_null() {
        return E_INVALIDARG;
    }
    let open = &mut *p_open_data;
    if open.funcs.p_adapter_funcs_2.is_null() {
        return E_INVALIDARG;
    }

    let ctx = Box::new(UmdAdapterContext {
        _rt_handle: open.h_rt_adapter.handle,
        _interface: open.interface,
        _version: open.version,
        _config: DummyGpuConfigRaw::default(),
    });
    open.h_adapter = D3d10DdiHAdapter {
        p_drv_private: Box::into_raw(ctx) as *mut c_void,
    };

    let funcs = &mut *open.funcs.p_adapter_funcs_2;
    funcs.pfn_calc_private_device_size = Some(calc_private_device_size);
    funcs.pfn_create_device = Some(create_device);
    funcs.pfn_close_adapter = Some(close_adapter);
    funcs.pfn_get_supported_versions = Some(get_supported_versions);
    funcs.pfn_get_caps = Some(get_caps);

    S_OK
}

/// Legacy D3D10 entry point for maximum compatibility with older DXGI queries.
#[no_mangle]
pub unsafe extern "system" fn OpenAdapter10(p_open_data: *mut D3d10DdiArgOpenAdapter) -> HResult {
    if p_open_data.is_null() {
        return E_INVALIDARG;
    }
    let open = &mut *p_open_data;
    if open.funcs.p_adapter_funcs.is_null() {
        return E_INVALIDARG;
    }

    let ctx = Box::new(UmdAdapterContext {
        _rt_handle: open.h_rt_adapter.handle,
        _interface: open.interface,
        _version: open.version,
        _config: DummyGpuConfigRaw::default(),
    });
    open.h_adapter = D3d10DdiHAdapter {
        p_drv_private: Box::into_raw(ctx) as *mut c_void,
    };

    let funcs = &mut *open.funcs.p_adapter_funcs;
    funcs.pfn_calc_private_device_size = Some(calc_private_device_size);
    funcs.pfn_create_device = Some(create_device);
    funcs.pfn_close_adapter = Some(close_adapter);

    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_query_and_close_adapter_10_2() {
        let mut funcs = D3d10_2DdiAdapterFuncs {
            pfn_calc_private_device_size: None,
            pfn_create_device: None,
            pfn_close_adapter: None,
            pfn_get_supported_versions: None,
            pfn_get_caps: None,
        };
        let mut open = D3d10DdiArgOpenAdapter {
            h_rt_adapter: D3d10DdiHRtAdapter {
                handle: ptr::null_mut(),
            },
            h_adapter: D3d10DdiHAdapter {
                p_drv_private: ptr::null_mut(),
            },
            interface: 11,
            version: 0,
            p_adapter_callbacks: ptr::null(),
            funcs: AdapterFuncsUnion {
                p_adapter_funcs_2: &mut funcs,
            },
        };

        unsafe {
            assert_eq!(OpenAdapter10_2(&mut open), S_OK);
            assert!(!open.h_adapter.p_drv_private.is_null());

            let get_vers = funcs.pfn_get_supported_versions.unwrap();
            let mut count = 0u32;
            assert_eq!(get_vers(open.h_adapter, &mut count, ptr::null_mut()), S_OK);
            assert_eq!(count, 2);

            let mut versions = [0u64; 2];
            assert_eq!(
                get_vers(open.h_adapter, &mut count, versions.as_mut_ptr()),
                S_OK
            );
            assert_eq!(versions[0], D3D11_0_DDI_SUPPORTED);

            let close = funcs.pfn_close_adapter.unwrap();
            assert_eq!(close(open.h_adapter), S_OK);
        }
    }
}
