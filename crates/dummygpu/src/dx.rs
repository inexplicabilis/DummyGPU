//! Live Windows Graphics Kernel (`dxgkrnl.sys`) enumeration and `D3DKMTEscape`
//! communication via `gdi32.dll`.
//!
//! Struct layouts match Windows 11 SDK `10.0.26100.0\shared\d3dkmthk.h` verbatim,
//! returning the exact same GPU list, names, VRAM/shared memory, WDDM versions,
//! and temperatures that Windows Task Manager reads.

use anyhow::{anyhow, Result};
use dummygpu_shared::{
    decode_utf16_nul, DummyGpuEscapePacket, DummyGpuTelemetry, ESCAPE_OP_GET_INFO,
    ESCAPE_OP_RESET_TELEMETRY, ESCAPE_OP_SET_TELEMETRY,
};
use serde::Serialize;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

#[cfg(windows)]
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};

type NtStatus = i32;
type D3dKmtHandle = u32;

const MAX_PATH_W: usize = 260;

const KMTQAITYPE_GETSEGMENTSIZE: u32 = 3;
const KMTQAITYPE_ADAPTERREGISTRYINFO: u32 = 8;
const KMTQAITYPE_DRIVERVERSION: u32 = 13;
const KMTQAITYPE_ADAPTERTYPE: u32 = 15;
const KMTQAITYPE_PHYSICALADAPTERDEVICEIDS: u32 = 31;
const KMTQAITYPE_ADAPTERPERFDATA: u32 = 62;
const KMTQAITYPE_DRIVER_DESCRIPTION: u32 = 65;

const D3DKMT_ESCAPE_DRIVERPRIVATE: u32 = 0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct AdapterLuid {
    pub low_part: u32,
    pub high_part: i32,
}

impl AdapterLuid {
    pub fn format_hex(&self) -> String {
        format!("0x{:x}:0x{:x}", self.high_part as u32, self.low_part)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct D3dKmtAdapterInfo {
    h_adapter: D3dKmtHandle,
    adapter_luid: AdapterLuid,
    num_of_sources: u32,
    b_precise_present_regions_preferred: i32,
}

#[repr(C)]
struct D3dKmtEnumAdapters2 {
    num_adapters: u32,
    p_adapters: *mut D3dKmtAdapterInfo,
}

#[repr(C)]
struct D3dKmtEnumAdapters3 {
    filter: u64,
    num_adapters: u32,
    p_adapters: *mut D3dKmtAdapterInfo,
}

#[repr(C)]
struct D3dKmtCloseAdapter {
    h_adapter: D3dKmtHandle,
}

#[repr(C)]
struct D3dKmtOpenAdapterFromLuid {
    adapter_luid: AdapterLuid,
    h_adapter: D3dKmtHandle,
}

#[repr(C)]
struct D3dKmtQueryAdapterInfo {
    h_adapter: D3dKmtHandle,
    query_type: u32,
    p_private_driver_data: *mut c_void,
    private_driver_data_size: u32,
}

#[repr(C)]
#[derive(Default)]
struct D3dKmtSegmentSizeInfo {
    dedicated_video_memory_size: u64,
    dedicated_system_memory_size: u64,
    shared_system_memory_size: u64,
}

#[repr(C)]
struct D3dKmtAdapterRegistryInfo {
    adapter_string: [u16; MAX_PATH_W],
    bios_string: [u16; MAX_PATH_W],
    dac_type: [u16; MAX_PATH_W],
    chip_type: [u16; MAX_PATH_W],
}

impl Default for D3dKmtAdapterRegistryInfo {
    fn default() -> Self {
        Self {
            adapter_string: [0; MAX_PATH_W],
            bios_string: [0; MAX_PATH_W],
            dac_type: [0; MAX_PATH_W],
            chip_type: [0; MAX_PATH_W],
        }
    }
}

#[repr(C)]
#[derive(Default)]
struct D3dKmtPhysicalAdapterDeviceIds {
    physical_adapter_index: u32,
    vendor_id: u32,
    device_id: u32,
    sub_vendor_id: u32,
    sub_system_id: u32,
    revision_id: u32,
    bus_type: u32,
}

#[repr(C)]
#[derive(Default)]
struct D3dKmtAdapterPerfData {
    physical_adapter_index: u32,
    _pad: u32,
    memory_frequency: u64,
    max_memory_frequency: u64,
    max_memory_frequency_oc: u64,
    memory_bandwidth: u64,
    pcie_bandwidth: u64,
    fan_rpm: u32,
    power: u32,
    temperature: u32,
    power_state_override: u8,
    _pad2: [u8; 3],
}

#[repr(C)]
struct D3dKmtEscape {
    h_adapter: D3dKmtHandle,
    h_device: D3dKmtHandle,
    escape_type: u32,
    flags: u32,
    p_private_driver_data: *mut c_void,
    private_driver_data_size: u32,
    h_context: D3dKmtHandle,
}

type FnEnumAdapters2 = unsafe extern "system" fn(*mut D3dKmtEnumAdapters2) -> NtStatus;
type FnEnumAdapters3 = unsafe extern "system" fn(*mut D3dKmtEnumAdapters3) -> NtStatus;
type FnQueryAdapterInfo = unsafe extern "system" fn(*mut D3dKmtQueryAdapterInfo) -> NtStatus;
type FnCloseAdapter = unsafe extern "system" fn(*const D3dKmtCloseAdapter) -> NtStatus;
type FnOpenAdapterFromLuid = unsafe extern "system" fn(*mut D3dKmtOpenAdapterFromLuid) -> NtStatus;
type FnEscape = unsafe extern "system" fn(*mut D3dKmtEscape) -> NtStatus;

struct GdiD3dKmt {
    enum_adapters2: Option<FnEnumAdapters2>,
    enum_adapters3: Option<FnEnumAdapters3>,
    query_adapter_info: FnQueryAdapterInfo,
    close_adapter: FnCloseAdapter,
    open_adapter_from_luid: FnOpenAdapterFromLuid,
    escape: FnEscape,
}

impl GdiD3dKmt {
    #[cfg(windows)]
    fn load() -> Result<Self> {
        unsafe {
            let wide: Vec<u16> = "gdi32.dll\0".encode_utf16().collect();
            let mut hmod = GetModuleHandleW(wide.as_ptr());
            if hmod.is_null() {
                hmod = LoadLibraryW(wide.as_ptr());
            }
            if hmod.is_null() {
                return Err(anyhow!("Failed to load gdi32.dll"));
            }

            macro_rules! proc {
                ($name:literal, $ty:ty) => {{
                    let p = GetProcAddress(hmod, concat!($name, "\0").as_ptr());
                    p.map(|f| std::mem::transmute::<_, $ty>(f))
                }};
            }

            Ok(Self {
                enum_adapters2: proc!("D3DKMTEnumAdapters2", FnEnumAdapters2),
                enum_adapters3: proc!("D3DKMTEnumAdapters3", FnEnumAdapters3),
                query_adapter_info: proc!("D3DKMTQueryAdapterInfo", FnQueryAdapterInfo)
                    .ok_or_else(|| anyhow!("D3DKMTQueryAdapterInfo unavailable"))?,
                close_adapter: proc!("D3DKMTCloseAdapter", FnCloseAdapter)
                    .ok_or_else(|| anyhow!("D3DKMTCloseAdapter unavailable"))?,
                open_adapter_from_luid: proc!("D3DKMTOpenAdapterFromLuid", FnOpenAdapterFromLuid)
                    .ok_or_else(|| anyhow!("D3DKMTOpenAdapterFromLuid unavailable"))?,
                escape: proc!("D3DKMTEscape", FnEscape)
                    .ok_or_else(|| anyhow!("D3DKMTEscape unavailable"))?,
            })
        }
    }

    #[cfg(not(windows))]
    fn load() -> Result<Self> {
        Err(anyhow!("D3DKMT is only available on Windows"))
    }
}

/// Live WDDM GPU adapter information queried directly from `dxgkrnl.sys`.
#[derive(Clone, Debug, Serialize)]
pub struct LiveWddmAdapter {
    pub luid: AdapterLuid,
    pub luid_hex: String,
    pub name: String,
    pub bios_string: String,
    pub chip_type: String,
    pub dac_type: String,
    pub dedicated_vram_bytes: u64,
    pub dedicated_system_bytes: u64,
    pub shared_system_bytes: u64,
    pub wddm_version: u32,
    pub render_supported: bool,
    pub display_supported: bool,
    pub software_device: bool,
    pub compute_only: bool,
    pub vendor_id: u32,
    pub device_id: u32,
    pub temperature_c: Option<f32>,
    pub fan_rpm: Option<u32>,
    pub power_pct: Option<f32>,
    pub memory_freq_mhz: Option<u64>,
    pub is_dummygpu: bool,
    pub task_manager_visible: bool,
}

/// Enumerates all live WDDM adapters from `dxgkrnl.sys` (the same source Task Manager uses).
pub fn enumerate_live_adapters() -> Result<Vec<LiveWddmAdapter>> {
    let api = GdiD3dKmt::load()?;
    let raw_adapters = unsafe { enum_raw_adapters(&api)? };

    let mut result = Vec::with_capacity(raw_adapters.len());
    for info in raw_adapters {
        let h = info.h_adapter;
        let reg = unsafe {
            query_typed::<D3dKmtAdapterRegistryInfo>(&api, h, KMTQAITYPE_ADAPTERREGISTRYINFO)
                .unwrap_or_default()
        };
        let seg = unsafe {
            query_typed::<D3dKmtSegmentSizeInfo>(&api, h, KMTQAITYPE_GETSEGMENTSIZE)
                .unwrap_or_default()
        };
        let wddm_version =
            unsafe { query_typed::<u32>(&api, h, KMTQAITYPE_DRIVERVERSION).unwrap_or(0) };
        let adapter_type =
            unsafe { query_typed::<u32>(&api, h, KMTQAITYPE_ADAPTERTYPE).unwrap_or(0) };
        let ids = unsafe {
            query_typed::<D3dKmtPhysicalAdapterDeviceIds>(
                &api,
                h,
                KMTQAITYPE_PHYSICALADAPTERDEVICEIDS,
            )
            .unwrap_or_default()
        };

        let mut perf_in = D3dKmtAdapterPerfData::default();
        let perf_ok = unsafe {
            query_inout(&api, h, KMTQAITYPE_ADAPTERPERFDATA, &mut perf_in).is_ok()
        };

        // Check if this adapter responds to our DummyGPU D3DKMTEscape protocol.
        let mut ping = DummyGpuEscapePacket::new(ESCAPE_OP_GET_INFO);
        let is_dummygpu = unsafe { send_escape_handle(&api, h, &mut ping).is_ok() };

        unsafe {
            let close = D3dKmtCloseAdapter { h_adapter: h };
            (api.close_adapter)(&close);
        }

        let render_supported = (adapter_type & (1 << 0)) != 0;
        let display_supported = (adapter_type & (1 << 1)) != 0;
        let software_device = (adapter_type & (1 << 2)) != 0;
        let compute_only = (adapter_type & (1 << 11)) != 0;

        let mut name = decode_utf16_nul(&reg.adapter_string);
        if name.is_empty() {
            let mut desc_buf = vec![0u16; 4096];
            let mut req = D3dKmtQueryAdapterInfo {
                h_adapter: h,
                query_type: KMTQAITYPE_DRIVER_DESCRIPTION,
                p_private_driver_data: desc_buf.as_mut_ptr() as *mut c_void,
                private_driver_data_size: (desc_buf.len() * 2) as u32,
            };
            if unsafe { (api.query_adapter_info)(&mut req) } >= 0 {
                name = decode_utf16_nul(&desc_buf);
            }
        }
        if name.is_empty() && is_dummygpu {
            name = decode_utf16_nul(&ping.adapter_name);
        }
        if name.is_empty() {
            name = format!("Unknown WDDM Adapter ({})", info.adapter_luid.format_hex());
        }

        let task_manager_visible = wddm_version >= 2000 && render_supported && !software_device;

        result.push(LiveWddmAdapter {
            luid: info.adapter_luid,
            luid_hex: info.adapter_luid.format_hex(),
            name,
            bios_string: decode_utf16_nul(&reg.bios_string),
            chip_type: decode_utf16_nul(&reg.chip_type),
            dac_type: decode_utf16_nul(&reg.dac_type),
            dedicated_vram_bytes: seg.dedicated_video_memory_size,
            dedicated_system_bytes: seg.dedicated_system_memory_size,
            shared_system_bytes: seg.shared_system_memory_size,
            wddm_version,
            render_supported,
            display_supported,
            software_device,
            compute_only,
            vendor_id: ids.vendor_id,
            device_id: ids.device_id,
            temperature_c: if perf_ok && perf_in.temperature > 0 {
                Some(perf_in.temperature as f32 / 10.0)
            } else {
                None
            },
            fan_rpm: if perf_ok && perf_in.fan_rpm > 0 {
                Some(perf_in.fan_rpm)
            } else {
                None
            },
            power_pct: if perf_ok && perf_in.power > 0 {
                Some(perf_in.power as f32 / 10.0)
            } else {
                None
            },
            memory_freq_mhz: if perf_ok && perf_in.memory_frequency > 0 {
                Some(perf_in.memory_frequency / 1_000_000)
            } else {
                None
            },
            is_dummygpu,
            task_manager_visible,
        });
    }

    Ok(result)
}

/// Sends a live `D3DKMTEscape` telemetry update or reset to a DummyGPU adapter identified by LUID.
pub fn send_telemetry_escape(
    luid: AdapterLuid,
    telemetry: Option<DummyGpuTelemetry>,
    reset: bool,
) -> Result<DummyGpuEscapePacket> {
    let api = GdiD3dKmt::load()?;
    unsafe {
        let mut open = D3dKmtOpenAdapterFromLuid {
            adapter_luid: luid,
            h_adapter: 0,
        };
        let status = (api.open_adapter_from_luid)(&mut open);
        if status < 0 || open.h_adapter == 0 {
            return Err(anyhow!(
                "D3DKMTOpenAdapterFromLuid failed for {} (NTSTATUS 0x{:08X})",
                luid.format_hex(),
                status as u32
            ));
        }

        let opcode = if reset {
            ESCAPE_OP_RESET_TELEMETRY
        } else if telemetry.is_some() {
            ESCAPE_OP_SET_TELEMETRY
        } else {
            ESCAPE_OP_GET_INFO
        };

        let mut pkt = DummyGpuEscapePacket::new(opcode);
        if let Some(t) = telemetry {
            pkt.telemetry = t;
        }

        let res = send_escape_handle(&api, open.h_adapter, &mut pkt);

        let close = D3dKmtCloseAdapter {
            h_adapter: open.h_adapter,
        };
        (api.close_adapter)(&close);

        res?;
        Ok(pkt)
    }
}

unsafe fn enum_raw_adapters(api: &GdiD3dKmt) -> Result<Vec<D3dKmtAdapterInfo>> {
    if let Some(enum3) = api.enum_adapters3 {
        let mut req = D3dKmtEnumAdapters3 {
            filter: 0x7, // IncludeComputeOnly | IncludeDisplayOnly | IncludeVirtualGpuOnly
            num_adapters: 0,
            p_adapters: ptr::null_mut(),
        };
        let st = enum3(&mut req);
        if st >= 0 {
            if req.num_adapters == 0 {
                return Ok(Vec::new());
            }
            let mut buf = vec![D3dKmtAdapterInfo::default(); req.num_adapters as usize];
            req.p_adapters = buf.as_mut_ptr();
            let st2 = enum3(&mut req);
            if st2 >= 0 {
                buf.truncate(req.num_adapters as usize);
                return Ok(buf);
            }
        }
    }

    if let Some(enum2) = api.enum_adapters2 {
        let mut req = D3dKmtEnumAdapters2 {
            num_adapters: 0,
            p_adapters: ptr::null_mut(),
        };
        let st = enum2(&mut req);
        if st < 0 {
            return Err(anyhow!(
                "D3DKMTEnumAdapters2 count query failed (NTSTATUS 0x{:08X})",
                st as u32
            ));
        }
        if req.num_adapters == 0 {
            return Ok(Vec::new());
        }
        let mut buf = vec![D3dKmtAdapterInfo::default(); req.num_adapters as usize];
        req.p_adapters = buf.as_mut_ptr();
        let st2 = enum2(&mut req);
        if st2 < 0 {
            return Err(anyhow!(
                "D3DKMTEnumAdapters2 failed (NTSTATUS 0x{:08X})",
                st2 as u32
            ));
        }
        buf.truncate(req.num_adapters as usize);
        return Ok(buf);
    }

    Err(anyhow!(
        "Neither D3DKMTEnumAdapters3 nor D3DKMTEnumAdapters2 is available in gdi32.dll"
    ))
}

unsafe fn query_typed<T: Default>(
    api: &GdiD3dKmt,
    h_adapter: D3dKmtHandle,
    qtype: u32,
) -> Result<T> {
    let mut val = T::default();
    query_inout(api, h_adapter, qtype, &mut val)?;
    Ok(val)
}

unsafe fn query_inout<T>(
    api: &GdiD3dKmt,
    h_adapter: D3dKmtHandle,
    qtype: u32,
    val: &mut T,
) -> Result<()> {
    let mut req = D3dKmtQueryAdapterInfo {
        h_adapter,
        query_type: qtype,
        p_private_driver_data: val as *mut T as *mut c_void,
        private_driver_data_size: size_of::<T>() as u32,
    };
    let st = (api.query_adapter_info)(&mut req);
    if st < 0 {
        return Err(anyhow!("D3DKMTQueryAdapterInfo({qtype}) -> 0x{:08X}", st as u32));
    }
    Ok(())
}

unsafe fn send_escape_handle(
    api: &GdiD3dKmt,
    h_adapter: D3dKmtHandle,
    pkt: &mut DummyGpuEscapePacket,
) -> Result<()> {
    let mut esc = D3dKmtEscape {
        h_adapter,
        h_device: 0,
        escape_type: D3DKMT_ESCAPE_DRIVERPRIVATE,
        flags: 0,
        p_private_driver_data: pkt as *mut DummyGpuEscapePacket as *mut c_void,
        private_driver_data_size: size_of::<DummyGpuEscapePacket>() as u32,
        h_context: 0,
    };
    let st = (api.escape)(&mut esc);
    if st < 0 || pkt.status != 0 {
        return Err(anyhow!(
            "D3DKMTEscape rejected (NTSTATUS 0x{:08X}, status {})",
            st as u32,
            pkt.status
        ));
    }
    Ok(())
}
