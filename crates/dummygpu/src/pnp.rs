//! Windows Plug-and-Play (SetupAPI / CfgMgr32 / NewDev) root-enumerated
//! artificial dummy GPU device manager.

use anyhow::{anyhow, Context, Result};
use dummygpu_shared::{DUMMY_GPU_COMPAT_ID, DUMMY_GPU_HARDWARE_ID};
use serde::Serialize;
use std::mem::size_of;
use std::path::Path;
use std::ptr;

#[cfg(windows)]
use windows_sys::core::GUID;
#[cfg(windows)]
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Disable_DevNode, CM_Enable_DevNode, CM_Get_DevNode_Status, SetupDiCallClassInstaller,
    SetupDiCreateDevRegKeyW, SetupDiCreateDeviceInfoList, SetupDiCreateDeviceInfoW,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDeviceInstanceIdW, SetupDiGetDeviceRegistryPropertyW, SetupDiOpenDevRegKey,
    SetupDiSetDeviceRegistryPropertyW, UpdateDriverForPlugAndPlayDevicesW, CR_SUCCESS,
    DICD_GENERATE_ID, DICS_FLAG_GLOBAL, DIF_REGISTERDEVICE, DIF_REMOVE, DIGCF_ALLCLASSES,
    DIREG_DEV, DN_DISABLEABLE, DN_HAS_PROBLEM, DN_STARTED, HDEVINFO, INSTALLFLAG_FORCE,
    SPDRP_COMPATIBLEIDS, SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME, SPDRP_HARDWAREID, SP_DEVINFO_DATA,
};
#[cfg(windows)]
use windows_sys::Win32::Foundation::{GetLastError, INVALID_HANDLE_VALUE};
#[cfg(windows)]
use windows_sys::Win32::System::Registry::{RegCloseKey, KEY_READ, KEY_WRITE};

use crate::registry::{
    read_spec_from_hkey, to_multi_sz, to_wide_nul, write_spec_to_hkey, DummyGpuSpec,
};

/// Standard Windows Display Adapter setup class GUID `{4d36e968-e325-11ce-bfc1-08002be10318}`.
#[cfg(windows)]
pub const GUID_DEVCLASS_DISPLAY: GUID = GUID {
    data1: 0x4d36_e968,
    data2: 0xe325,
    data3: 0x11ce,
    data4: [0xbf, 0xc1, 0x08, 0x00, 0x2b, 0xe1, 0x03, 0x18],
};

/// Summary of an installed root-enumerated DummyGPU PnP device node.
#[derive(Clone, Debug, Serialize)]
pub struct ManagedDummyGpu {
    pub instance_id: String,
    pub spec: DummyGpuSpec,
    pub started: bool,
    pub has_problem: bool,
    pub problem_code: u32,
    pub status_text: String,
}

pub fn describe_cm_problem(code: u32) -> &'static str {
    match code {
        0 => "OK",
        1 => "Not configured (Code 1)",
        10 => "Failed to start (Code 10)",
        14 => "Reboot required (Code 14)",
        22 => "Disabled (Code 22)",
        28 => "Driver not installed (Code 28)",
        31 => "Driver failed to load (Code 31)",
        39 => "Driver corrupted or missing (Code 39)",
        43 => "Device reported failure (Code 43)",
        52 => "Unsigned driver blocked — enable Test Signing (Code 52)",
        _ => "PnP problem",
    }
}

/// Lists all root-enumerated `ROOT\DummyGpu` devices registered on this Windows machine.
#[cfg(windows)]
pub fn list_dummy_gpus() -> Result<Vec<ManagedDummyGpu>> {
    unsafe {
        let hdev = SetupDiGetClassDevsW(
            &GUID_DEVCLASS_DISPLAY,
            ptr::null(),
            ptr::null_mut(),
            DIGCF_ALLCLASSES,
        );
        if hdev == INVALID_HANDLE_VALUE as isize {
            return Err(anyhow!(
                "SetupDiGetClassDevsW failed (Win32 error {})",
                GetLastError()
            ));
        }

        let mut list = Vec::new();
        let mut index = 0u32;

        loop {
            let mut dev_info = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ClassGuid: GUID_DEVCLASS_DISPLAY,
                DevInst: 0,
                Reserved: 0,
            };

            if SetupDiEnumDeviceInfo(hdev, index, &mut dev_info) == 0 {
                break;
            }
            index += 1;

            let hw_ids = get_multi_sz_property(hdev, &dev_info, SPDRP_HARDWAREID);
            let is_dummy = hw_ids.iter().any(|id| {
                id.eq_ignore_ascii_case(DUMMY_GPU_HARDWARE_ID)
                    || id.eq_ignore_ascii_case(DUMMY_GPU_COMPAT_ID)
            });
            if !is_dummy {
                continue;
            }

            let instance_id = get_instance_id(hdev, &dev_info).unwrap_or_default();

            let mut spec = {
                let hkey = SetupDiOpenDevRegKey(
                    hdev,
                    &dev_info,
                    DICS_FLAG_GLOBAL,
                    0,
                    DIREG_DEV,
                    KEY_READ,
                );
                if hkey != INVALID_HANDLE_VALUE && !hkey.is_null() {
                    let s = read_spec_from_hkey(hkey);
                    RegCloseKey(hkey);
                    s
                } else {
                    DummyGpuSpec::default()
                }
            };

            if spec.id.is_empty() {
                spec.id = short_id_from_instance(&instance_id);
            }
            if spec.name == DummyGpuSpec::default().name {
                if let Some(friendly) = get_string_property(hdev, &dev_info, SPDRP_FRIENDLYNAME)
                    .or_else(|| get_string_property(hdev, &dev_info, SPDRP_DEVICEDESC))
                {
                    if !friendly.is_empty() {
                        spec.name = friendly;
                    }
                }
            }

            let mut status_flags = 0u32;
            let mut problem = 0u32;
            let cr = CM_Get_DevNode_Status(&mut status_flags, &mut problem, dev_info.DevInst, 0);
            let (started, has_problem, status_text) = if cr == CR_SUCCESS {
                let started = (status_flags & DN_STARTED) != 0;
                let has_problem = (status_flags & DN_HAS_PROBLEM) != 0;
                let text = if has_problem {
                    format!("Error: {}", describe_cm_problem(problem))
                } else if started {
                    "Running".to_string()
                } else {
                    "Stopped".to_string()
                };
                (started, has_problem, text)
            } else {
                (false, true, format!("Unknown (CM error 0x{cr:X})"))
            };

            list.push(ManagedDummyGpu {
                instance_id,
                spec,
                started,
                has_problem,
                problem_code: problem,
                status_text,
            });
        }

        SetupDiDestroyDeviceInfoList(hdev);
        Ok(list)
    }
}

/// Creates a new root-enumerated artificial dummy GPU device, writes its per-device
/// registry configuration, and binds it to `dummygpu.inf` (if supplied).
#[cfg(windows)]
pub fn create_dummy_gpu(spec: &DummyGpuSpec, inf_path: Option<&Path>) -> Result<ManagedDummyGpu> {
    unsafe {
        let hdev = SetupDiCreateDeviceInfoList(&GUID_DEVCLASS_DISPLAY, ptr::null_mut());
        if hdev == INVALID_HANDLE_VALUE as isize {
            return Err(anyhow!(
                "SetupDiCreateDeviceInfoList failed (Win32 error {})",
                GetLastError()
            ));
        }

        let dev_class_name = to_wide_nul("DummyGpu");
        let desc_wide = to_wide_nul(&spec.name);
        let mut dev_info = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ClassGuid: GUID_DEVCLASS_DISPLAY,
            DevInst: 0,
            Reserved: 0,
        };

        if SetupDiCreateDeviceInfoW(
            hdev,
            dev_class_name.as_ptr(),
            &GUID_DEVCLASS_DISPLAY,
            desc_wide.as_ptr(),
            ptr::null_mut(),
            DICD_GENERATE_ID,
            &mut dev_info,
        ) == 0
        {
            let err = GetLastError();
            SetupDiDestroyDeviceInfoList(hdev);
            return Err(anyhow!(
                "SetupDiCreateDeviceInfoW failed (Win32 error {err}). Are you running as Administrator?"
            ));
        }

        // Assign Hardware ID (`ROOT\DummyGpu`) and Compatible ID (`DummyGpu\RenderOnlyWddm24`).
        let hw_ids = to_multi_sz(&[DUMMY_GPU_HARDWARE_ID]);
        if SetupDiSetDeviceRegistryPropertyW(
            hdev,
            &mut dev_info,
            SPDRP_HARDWAREID,
            hw_ids.as_ptr() as *const u8,
            (hw_ids.len() * 2) as u32,
        ) == 0
        {
            let err = GetLastError();
            SetupDiDestroyDeviceInfoList(hdev);
            return Err(anyhow!(
                "SetupDiSetDeviceRegistryPropertyW(HARDWAREID) failed (Win32 error {err})"
            ));
        }

        let compat_ids = to_multi_sz(&[DUMMY_GPU_COMPAT_ID]);
        let _ = SetupDiSetDeviceRegistryPropertyW(
            hdev,
            &mut dev_info,
            SPDRP_COMPATIBLEIDS,
            compat_ids.as_ptr() as *const u8,
            (compat_ids.len() * 2) as u32,
        );

        let _ = SetupDiSetDeviceRegistryPropertyW(
            hdev,
            &mut dev_info,
            SPDRP_DEVICEDESC,
            desc_wide.as_ptr() as *const u8,
            (desc_wide.len() * 2) as u32,
        );
        let _ = SetupDiSetDeviceRegistryPropertyW(
            hdev,
            &mut dev_info,
            SPDRP_FRIENDLYNAME,
            desc_wide.as_ptr() as *const u8,
            (desc_wide.len() * 2) as u32,
        );

        // Register the PnP device node with Windows.
        if SetupDiCallClassInstaller(DIF_REGISTERDEVICE, hdev, &dev_info) == 0 {
            let err = GetLastError();
            SetupDiDestroyDeviceInfoList(hdev);
            return Err(anyhow!(
                "SetupDiCallClassInstaller(DIF_REGISTERDEVICE) failed (Win32 error {err})"
            ));
        }

        // Write per-GPU parameters to the device's Hardware key (`Device Parameters`)
        // BEFORE binding the driver so `DxgkDdiStartDevice` immediately sees the custom
        // GPU name, VRAM, shared VRAM, engines, and telemetry!
        let hkey = SetupDiCreateDevRegKeyW(
            hdev,
            &dev_info,
            DICS_FLAG_GLOBAL,
            0,
            DIREG_DEV,
            ptr::null(),
            ptr::null(),
        );
        if hkey == INVALID_HANDLE_VALUE || hkey.is_null() {
            let err = GetLastError();
            let _ = SetupDiCallClassInstaller(DIF_REMOVE, hdev, &dev_info);
            SetupDiDestroyDeviceInfoList(hdev);
            return Err(anyhow!(
                "SetupDiCreateDevRegKeyW failed (Win32 error {err})"
            ));
        }

        let reg_res = write_spec_to_hkey(hkey, spec);
        RegCloseKey(hkey);
        if let Err(e) = reg_res {
            let _ = SetupDiCallClassInstaller(DIF_REMOVE, hdev, &dev_info);
            SetupDiDestroyDeviceInfoList(hdev);
            return Err(e);
        }

        let instance_id = get_instance_id(hdev, &dev_info).unwrap_or_default();
        SetupDiDestroyDeviceInfoList(hdev);

        // Bind the WDDM 2.4 driver package (`dummygpu.inf`) to `ROOT\DummyGpu`.
        if let Some(inf) = inf_path {
            let full_inf = inf
                .canonicalize()
                .with_context(|| format!("INF path not found: {}", inf.display()))?;
            let inf_str = strip_extended_prefix(&full_inf);
            let hw_w = to_wide_nul(DUMMY_GPU_HARDWARE_ID);
            let inf_w = to_wide_nul(&inf_str);
            let mut reboot_required = 0i32;

            if UpdateDriverForPlugAndPlayDevicesW(
                ptr::null_mut(),
                hw_w.as_ptr(),
                inf_w.as_ptr(),
                INSTALLFLAG_FORCE,
                &mut reboot_required,
            ) == 0
            {
                let err = GetLastError();
                return Err(anyhow!(
                    "Device node '{instance_id}' was created, but UpdateDriverForPlugAndPlayDevicesW failed \
(Win32 error {err}). Ensure the driver is built, test-signed, and Test Signing mode is enabled \
(`dummygpu doctor`)."
                ));
            }
        }

        // Re-query the newly created device node for its live PnP status.
        let all = list_dummy_gpus()?;
        all.into_iter()
            .find(|g| g.instance_id.eq_ignore_ascii_case(&instance_id))
            .ok_or_else(|| anyhow!("Created device '{instance_id}' not found on re-enumeration"))
    }
}

/// Updates the registry configuration and PnP display name of an existing dummy GPU,
/// optionally restarting the PnP devnode so `dxgkrnl.sys` and Task Manager refresh immediately.
#[cfg(windows)]
pub fn update_dummy_gpu(
    instance_id: &str,
    new_spec: &DummyGpuSpec,
    restart: bool,
) -> Result<ManagedDummyGpu> {
    unsafe {
        with_dummy_devinfo(instance_id, |hdev, dev_info| {
            let desc_wide = to_wide_nul(&new_spec.name);
            let _ = SetupDiSetDeviceRegistryPropertyW(
                hdev,
                dev_info,
                SPDRP_DEVICEDESC,
                desc_wide.as_ptr() as *const u8,
                (desc_wide.len() * 2) as u32,
            );
            let _ = SetupDiSetDeviceRegistryPropertyW(
                hdev,
                dev_info,
                SPDRP_FRIENDLYNAME,
                desc_wide.as_ptr() as *const u8,
                (desc_wide.len() * 2) as u32,
            );

            let hkey = SetupDiOpenDevRegKey(
                hdev,
                dev_info,
                DICS_FLAG_GLOBAL,
                0,
                DIREG_DEV,
                KEY_WRITE,
            );
            if hkey == INVALID_HANDLE_VALUE || hkey.is_null() {
                return Err(anyhow!(
                    "Failed to open device Hardware key for writing (Win32 error {}). Run as Administrator.",
                    GetLastError()
                ));
            }
            let res = write_spec_to_hkey(hkey, new_spec);
            RegCloseKey(hkey);
            res?;

            if restart {
                let mut status = 0u32;
                let mut prob = 0u32;
                if CM_Get_DevNode_Status(&mut status, &mut prob, dev_info.DevInst, 0) == CR_SUCCESS
                    && (status & DN_DISABLEABLE) != 0
                {
                    let _ = CM_Disable_DevNode(dev_info.DevInst, 0);
                    let _ = CM_Enable_DevNode(dev_info.DevInst, 0);
                }
            }
            Ok(())
        })?;

        let all = list_dummy_gpus()?;
        all.into_iter()
            .find(|g| g.instance_id.eq_ignore_ascii_case(instance_id))
            .ok_or_else(|| anyhow!("Device '{instance_id}' disappeared after update"))
    }
}

/// Removes a root-enumerated DummyGPU device node cleanly via SetupAPI `DIF_REMOVE`.
#[cfg(windows)]
pub fn remove_dummy_gpu(instance_id: &str) -> Result<()> {
    unsafe {
        with_dummy_devinfo(instance_id, |hdev, dev_info| {
            if SetupDiCallClassInstaller(DIF_REMOVE, hdev, dev_info) == 0 {
                let err = GetLastError();
                return Err(anyhow!(
                    "SetupDiCallClassInstaller(DIF_REMOVE) failed for '{instance_id}' (Win32 error {err})"
                ));
            }
            Ok(())
        })
    }
}

/// Resolves a user selector (`id`, exact name, case-insensitive substring, or PnP instance ID)
/// to a single managed DummyGPU.
pub fn resolve_target<'a>(
    gpus: &'a [ManagedDummyGpu],
    selector: &str,
) -> Result<&'a ManagedDummyGpu> {
    let q = selector.trim();
    if let Some(g) = gpus.iter().find(|g| {
        g.spec.id.eq_ignore_ascii_case(q)
            || g.instance_id.eq_ignore_ascii_case(q)
            || g.spec.name.eq_ignore_ascii_case(q)
    }) {
        return Ok(g);
    }

    let partial: Vec<&ManagedDummyGpu> = gpus
        .iter()
        .filter(|g| {
            g.spec.name.to_ascii_lowercase().contains(&q.to_ascii_lowercase())
                || g.instance_id
                    .to_ascii_lowercase()
                    .contains(&q.to_ascii_lowercase())
        })
        .collect();

    match partial.len() {
        1 => Ok(partial[0]),
        0 => Err(anyhow!(
            "No artificial dummy GPU matched '{selector}'. Run `dummygpu list` to see installed devices."
        )),
        _ => {
            let names: Vec<&str> = partial.iter().map(|g| g.spec.name.as_str()).collect();
            Err(anyhow!(
                "Ambiguous GPU selector '{selector}' matched multiple devices: {}. Use the GPU ID or full name.",
                names.join(", ")
            ))
        }
    }
}

pub fn generate_short_id(existing: &[ManagedDummyGpu]) -> String {
    for n in 0..1000u32 {
        let candidate = format!("dgpu-{n:02}");
        if !existing
            .iter()
            .any(|g| g.spec.id.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
    }
    "dgpu-999".to_string()
}

fn short_id_from_instance(instance_id: &str) -> String {
    instance_id
        .rsplit('\\')
        .next()
        .map(|tail| format!("dgpu-{}", tail.to_ascii_lowercase()))
        .unwrap_or_else(|| "dgpu-00".to_string())
}

fn strip_extended_prefix(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

#[cfg(windows)]
unsafe fn with_dummy_devinfo<F>(instance_id: &str, f: F) -> Result<()>
where
    F: FnOnce(HDEVINFO, &mut SP_DEVINFO_DATA) -> Result<()>,
{
    let hdev = SetupDiGetClassDevsW(
        &GUID_DEVCLASS_DISPLAY,
        ptr::null(),
        ptr::null_mut(),
        DIGCF_ALLCLASSES,
    );
    if hdev == INVALID_HANDLE_VALUE as isize {
        return Err(anyhow!(
            "SetupDiGetClassDevsW failed (Win32 error {})",
            GetLastError()
        ));
    }

    let mut index = 0u32;
    let mut found = None;
    loop {
        let mut dev_info = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
            ClassGuid: GUID_DEVCLASS_DISPLAY,
            DevInst: 0,
            Reserved: 0,
        };
        if SetupDiEnumDeviceInfo(hdev, index, &mut dev_info) == 0 {
            break;
        }
        index += 1;
        if let Some(id) = get_instance_id(hdev, &dev_info) {
            if id.eq_ignore_ascii_case(instance_id) {
                found = Some(dev_info);
                break;
            }
        }
    }

    let res = match found {
        Some(mut di) => f(hdev, &mut di),
        None => Err(anyhow!("PnP device '{instance_id}' not found")),
    };
    SetupDiDestroyDeviceInfoList(hdev);
    res
}

#[cfg(windows)]
unsafe fn get_instance_id(hdev: HDEVINFO, dev_info: &SP_DEVINFO_DATA) -> Option<String> {
    let mut needed = 0u32;
    SetupDiGetDeviceInstanceIdW(hdev, dev_info, ptr::null_mut(), 0, &mut needed);
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u16; needed as usize];
    if SetupDiGetDeviceInstanceIdW(hdev, dev_info, buf.as_mut_ptr(), needed, &mut needed) == 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

#[cfg(windows)]
unsafe fn get_string_property(
    hdev: HDEVINFO,
    dev_info: &SP_DEVINFO_DATA,
    prop: u32,
) -> Option<String> {
    let mut reg_type = 0u32;
    let mut bytes = 0u32;
    SetupDiGetDeviceRegistryPropertyW(
        hdev,
        dev_info,
        prop,
        &mut reg_type,
        ptr::null_mut(),
        0,
        &mut bytes,
    );
    if bytes < 2 {
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize + 1) / 2];
    if SetupDiGetDeviceRegistryPropertyW(
        hdev,
        dev_info,
        prop,
        &mut reg_type,
        buf.as_mut_ptr() as *mut u8,
        bytes,
        &mut bytes,
    ) == 0
    {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

#[cfg(windows)]
unsafe fn get_multi_sz_property(
    hdev: HDEVINFO,
    dev_info: &SP_DEVINFO_DATA,
    prop: u32,
) -> Vec<String> {
    let mut reg_type = 0u32;
    let mut bytes = 0u32;
    SetupDiGetDeviceRegistryPropertyW(
        hdev,
        dev_info,
        prop,
        &mut reg_type,
        ptr::null_mut(),
        0,
        &mut bytes,
    );
    if bytes < 2 {
        return Vec::new();
    }
    let mut buf = vec![0u16; (bytes as usize + 1) / 2];
    if SetupDiGetDeviceRegistryPropertyW(
        hdev,
        dev_info,
        prop,
        &mut reg_type,
        buf.as_mut_ptr() as *mut u8,
        bytes,
        &mut bytes,
    ) == 0
    {
        return Vec::new();
    }
    buf.split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}
