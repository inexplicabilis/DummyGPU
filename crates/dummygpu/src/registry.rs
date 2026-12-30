//! Per-device registry configuration helpers and GPU preset profiles.

use anyhow::{anyhow, Result};
use dummygpu_shared::{
    parse_engine_list, validate_gpu_name, DEFAULT_DEVICE_ID, DEFAULT_REVISION, DEFAULT_SHARED_MB,
    DEFAULT_SUBSYS_ID, DEFAULT_VENDOR_ID, DEFAULT_VRAM_MB, ENGINE_3D, ENGINE_COMPUTE, ENGINE_COPY,
    ENGINE_MASK_FULL, MAX_SHARED_MB, MAX_VRAM_MB, MIN_SHARED_MB, MIN_VRAM_MB, REG_VAL_ADAPTER_NAME,
    REG_VAL_BIOS_STRING, REG_VAL_CHIP_TYPE, REG_VAL_DAC_TYPE, REG_VAL_DEVICE_ID,
    REG_VAL_ENGINE_MASK, REG_VAL_FAN_RPM, REG_VAL_GPU_ID, REG_VAL_MAX_MEM_FREQ_MHZ,
    REG_VAL_MEM_FREQ_MHZ, REG_VAL_POWER_TENTH_PCT, REG_VAL_REVISION, REG_VAL_SHARED_MB,
    REG_VAL_SUBSYS_ID, REG_VAL_TEMP_DECI_C, REG_VAL_VENDOR_ID, REG_VAL_VRAM_MB,
};
use serde::{Deserialize, Serialize};
use std::ptr;

#[cfg(windows)]
use windows_sys::Win32::System::Registry::{
    RegQueryValueExW, RegSetValueExW, HKEY, REG_DWORD, REG_SZ,
};

use crate::cli::{GpuPreset, InitArgs};

/// User-facing specification for an artificial dummy GPU stored in its PnP Hardware key.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DummyGpuSpec {
    pub id: String,
    pub name: String,
    pub vram_mb: u32,
    pub shared_mb: u32,
    pub vendor_id: u32,
    pub device_id: u32,
    pub subsys_id: u32,
    pub revision: u32,
    pub engine_mask: u32,
    pub chip_type: String,
    pub bios_string: String,
    pub dac_type: String,
    pub temp_deci_c: u32,
    pub fan_rpm: u32,
    pub power_tenth_pct: u32,
    pub mem_freq_mhz: u32,
    pub max_mem_freq_mhz: u32,
}

impl Default for DummyGpuSpec {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: "DummyGPU Artificial Display Adapter".to_string(),
            vram_mb: DEFAULT_VRAM_MB,
            shared_mb: DEFAULT_SHARED_MB,
            vendor_id: DEFAULT_VENDOR_ID,
            device_id: DEFAULT_DEVICE_ID,
            subsys_id: DEFAULT_SUBSYS_ID,
            revision: DEFAULT_REVISION,
            engine_mask: ENGINE_MASK_FULL,
            chip_type: "DummyGPU WDDM 2.4 Core".to_string(),
            bios_string: "DummyGPU vBIOS 1.0".to_string(),
            dac_type: "Internal Virtual RAMDAC".to_string(),
            temp_deci_c: 380,
            fan_rpm: 1200,
            power_tenth_pct: 150,
            mem_freq_mhz: 1800,
            max_mem_freq_mhz: 2400,
        }
    }
}

impl DummyGpuSpec {
    pub fn from_init_args(args: &InitArgs, generated_id: String) -> Result<Self> {
        validate_gpu_name(&args.name).map_err(|e| anyhow!(e))?;

        let mut spec = match args.preset {
            Some(GpuPreset::Rtx4090) => Self {
                vram_mb: 24576,
                shared_mb: 32768,
                vendor_id: 0x10DE,
                device_id: 0x2684,
                subsys_id: 0x16B0_10DE,
                engine_mask: ENGINE_MASK_FULL,
                chip_type: "AD102-300 (Dummy)".to_string(),
                bios_string: "95.02.3C.00.D0".to_string(),
                temp_deci_c: 410,
                fan_rpm: 1350,
                mem_freq_mhz: 2625,
                max_mem_freq_mhz: 2800,
                ..Default::default()
            },
            Some(GpuPreset::Rx7900xtx) => Self {
                vram_mb: 24576,
                shared_mb: 32768,
                vendor_id: 0x1002,
                device_id: 0x744C,
                subsys_id: 0x0E3A_1002,
                engine_mask: ENGINE_MASK_FULL,
                chip_type: "Navi 31 XTX (Dummy)".to_string(),
                bios_string: "113-D7020100-102".to_string(),
                temp_deci_c: 440,
                fan_rpm: 1400,
                mem_freq_mhz: 2500,
                max_mem_freq_mhz: 2700,
                ..Default::default()
            },
            Some(GpuPreset::H100) => Self {
                vram_mb: 81920,
                shared_mb: 65536,
                vendor_id: 0x10DE,
                device_id: 0x2330,
                subsys_id: 0x16C1_10DE,
                engine_mask: ENGINE_3D | ENGINE_COPY | ENGINE_COMPUTE,
                chip_type: "GH100 Hopper (Dummy)".to_string(),
                bios_string: "96.00.61.00.01".to_string(),
                temp_deci_c: 360,
                fan_rpm: 0,
                mem_freq_mhz: 2619,
                max_mem_freq_mhz: 2619,
                ..Default::default()
            },
            Some(GpuPreset::Arc) => Self {
                vram_mb: 16384,
                shared_mb: 16384,
                vendor_id: 0x8086,
                device_id: 0x56A0,
                subsys_id: 0x1029_8086,
                engine_mask: ENGINE_MASK_FULL,
                chip_type: "DG2-512 Alchemist (Dummy)".to_string(),
                bios_string: "20.0.1053".to_string(),
                temp_deci_c: 430,
                fan_rpm: 1100,
                mem_freq_mhz: 2187,
                max_mem_freq_mhz: 2400,
                ..Default::default()
            },
            Some(GpuPreset::Minimal) => Self {
                vram_mb: 1024,
                shared_mb: 4096,
                engine_mask: ENGINE_3D | ENGINE_COPY,
                temp_deci_c: 320,
                fan_rpm: 800,
                mem_freq_mhz: 1200,
                max_mem_freq_mhz: 1500,
                ..Default::default()
            },
            None => Self::default(),
        };

        spec.id = generated_id;
        spec.name = args.name.trim().to_string();

        if let Some(vram) = args.vram {
            if !(MIN_VRAM_MB..=MAX_VRAM_MB).contains(&vram) {
                return Err(anyhow!(
                    "--vram must be between {MIN_VRAM_MB} and {MAX_VRAM_MB} MiB"
                ));
            }
            spec.vram_mb = vram;
        }
        if let Some(shared) = args.shared_vram {
            if !(MIN_SHARED_MB..=MAX_SHARED_MB).contains(&shared) {
                return Err(anyhow!(
                    "--shared-vram must be between {MIN_SHARED_MB} and {MAX_SHARED_MB} MiB"
                ));
            }
            spec.shared_mb = shared;
        }
        if let Some(vid) = args.vendor_id {
            spec.vendor_id = vid;
        }
        if let Some(did) = args.device_id {
            spec.device_id = did;
        }
        if let Some(ref eng) = args.engines {
            spec.engine_mask = parse_engine_list(eng).map_err(|e| anyhow!(e))?;
        }
        if let Some(ref chip) = args.chip {
            spec.chip_type = chip.trim().to_string();
        }
        if let Some(ref bios) = args.bios {
            spec.bios_string = bios.trim().to_string();
        }
        if let Some(temp) = args.temp {
            if !(0.0..=125.0).contains(&temp) {
                return Err(anyhow!("--temp must be between 0.0 and 125.0 C"));
            }
            spec.temp_deci_c = (temp * 10.0).round() as u32;
        }
        if let Some(fan) = args.fan {
            spec.fan_rpm = fan.min(10_000);
        }
        if let Some(mhz) = args.mem_clock {
            spec.mem_freq_mhz = mhz;
            if spec.max_mem_freq_mhz < mhz {
                spec.max_mem_freq_mhz = mhz + 200;
            }
        }

        Ok(spec)
    }
}

pub fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn to_multi_sz(items: &[&str]) -> Vec<u16> {
    let mut out = Vec::new();
    for item in items {
        out.extend(item.encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}

#[cfg(windows)]
pub unsafe fn write_spec_to_hkey(hkey: HKEY, spec: &DummyGpuSpec) -> Result<()> {
    set_reg_sz(hkey, REG_VAL_GPU_ID, &spec.id)?;
    set_reg_sz(hkey, REG_VAL_ADAPTER_NAME, &spec.name)?;
    set_reg_sz(hkey, REG_VAL_CHIP_TYPE, &spec.chip_type)?;
    set_reg_sz(hkey, REG_VAL_BIOS_STRING, &spec.bios_string)?;
    set_reg_sz(hkey, REG_VAL_DAC_TYPE, &spec.dac_type)?;

    set_reg_dword(hkey, REG_VAL_VRAM_MB, spec.vram_mb)?;
    set_reg_dword(hkey, REG_VAL_SHARED_MB, spec.shared_mb)?;
    set_reg_dword(hkey, REG_VAL_VENDOR_ID, spec.vendor_id)?;
    set_reg_dword(hkey, REG_VAL_DEVICE_ID, spec.device_id)?;
    set_reg_dword(hkey, REG_VAL_SUBSYS_ID, spec.subsys_id)?;
    set_reg_dword(hkey, REG_VAL_REVISION, spec.revision)?;
    set_reg_dword(hkey, REG_VAL_ENGINE_MASK, spec.engine_mask)?;
    set_reg_dword(hkey, REG_VAL_TEMP_DECI_C, spec.temp_deci_c)?;
    set_reg_dword(hkey, REG_VAL_FAN_RPM, spec.fan_rpm)?;
    set_reg_dword(hkey, REG_VAL_POWER_TENTH_PCT, spec.power_tenth_pct)?;
    set_reg_dword(hkey, REG_VAL_MEM_FREQ_MHZ, spec.mem_freq_mhz)?;
    set_reg_dword(hkey, REG_VAL_MAX_MEM_FREQ_MHZ, spec.max_mem_freq_mhz)?;
    Ok(())
}

#[cfg(windows)]
pub unsafe fn read_spec_from_hkey(hkey: HKEY) -> DummyGpuSpec {
    let mut spec = DummyGpuSpec::default();
    if let Some(v) = get_reg_sz(hkey, REG_VAL_GPU_ID) {
        spec.id = v;
    }
    if let Some(v) = get_reg_sz(hkey, REG_VAL_ADAPTER_NAME) {
        spec.name = v;
    }
    if let Some(v) = get_reg_sz(hkey, REG_VAL_CHIP_TYPE) {
        spec.chip_type = v;
    }
    if let Some(v) = get_reg_sz(hkey, REG_VAL_BIOS_STRING) {
        spec.bios_string = v;
    }
    if let Some(v) = get_reg_sz(hkey, REG_VAL_DAC_TYPE) {
        spec.dac_type = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_VRAM_MB) {
        spec.vram_mb = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_SHARED_MB) {
        spec.shared_mb = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_VENDOR_ID) {
        spec.vendor_id = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_DEVICE_ID) {
        spec.device_id = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_SUBSYS_ID) {
        spec.subsys_id = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_REVISION) {
        spec.revision = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_ENGINE_MASK) {
        spec.engine_mask = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_TEMP_DECI_C) {
        spec.temp_deci_c = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_FAN_RPM) {
        spec.fan_rpm = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_POWER_TENTH_PCT) {
        spec.power_tenth_pct = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_MEM_FREQ_MHZ) {
        spec.mem_freq_mhz = v;
    }
    if let Some(v) = get_reg_dword(hkey, REG_VAL_MAX_MEM_FREQ_MHZ) {
        spec.max_mem_freq_mhz = v;
    }
    spec
}

#[cfg(windows)]
pub unsafe fn set_reg_sz(hkey: HKEY, name: &str, value: &str) -> Result<()> {
    let wname = to_wide_nul(name);
    let wval = to_wide_nul(value);
    let status = RegSetValueExW(
        hkey,
        wname.as_ptr(),
        0,
        REG_SZ,
        wval.as_ptr() as *const u8,
        (wval.len() * 2) as u32,
    );
    if status != 0 {
        return Err(anyhow!("RegSetValueExW({name}) failed with Win32 error {status}"));
    }
    Ok(())
}

#[cfg(windows)]
pub unsafe fn set_reg_dword(hkey: HKEY, name: &str, value: u32) -> Result<()> {
    let wname = to_wide_nul(name);
    let status = RegSetValueExW(
        hkey,
        wname.as_ptr(),
        0,
        REG_DWORD,
        &value as *const u32 as *const u8,
        4,
    );
    if status != 0 {
        return Err(anyhow!("RegSetValueExW({name}) failed with Win32 error {status}"));
    }
    Ok(())
}

#[cfg(windows)]
pub unsafe fn get_reg_sz(hkey: HKEY, name: &str) -> Option<String> {
    let wname = to_wide_nul(name);
    let mut reg_type = 0u32;
    let mut byte_len = 0u32;
    let st = RegQueryValueExW(
        hkey,
        wname.as_ptr(),
        ptr::null_mut(),
        &mut reg_type,
        ptr::null_mut(),
        &mut byte_len,
    );
    if st != 0 || reg_type != REG_SZ || byte_len < 2 {
        return None;
    }
    let mut buf = vec![0u16; (byte_len as usize + 1) / 2];
    let st2 = RegQueryValueExW(
        hkey,
        wname.as_ptr(),
        ptr::null_mut(),
        &mut reg_type,
        buf.as_mut_ptr() as *mut u8,
        &mut byte_len,
    );
    if st2 != 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

#[cfg(windows)]
pub unsafe fn get_reg_dword(hkey: HKEY, name: &str) -> Option<u32> {
    let wname = to_wide_nul(name);
    let mut reg_type = 0u32;
    let mut val = 0u32;
    let mut byte_len = 4u32;
    let st = RegQueryValueExW(
        hkey,
        wname.as_ptr(),
        ptr::null_mut(),
        &mut reg_type,
        &mut val as *mut u32 as *mut u8,
        &mut byte_len,
    );
    if st == 0 && reg_type == REG_DWORD && byte_len == 4 {
        Some(val)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_and_override_resolution() {
        let args = InitArgs {
            name: "NVIDIA RTX 9090 Dummy".to_string(),
            preset: Some(GpuPreset::Rtx4090),
            vram: Some(32768),
            shared_vram: None,
            vendor_id: None,
            device_id: None,
            engines: Some("3d,compute".to_string()),
            chip: None,
            bios: None,
            temp: Some(55.5),
            fan: Some(1800),
            mem_clock: None,
            inf: None,
            dry_run: true,
            json: false,
        };
        let spec = DummyGpuSpec::from_init_args(&args, "gpu-01".to_string()).unwrap();
        assert_eq!(spec.vram_mb, 32768);
        assert_eq!(spec.shared_mb, 32768);
        assert_eq!(spec.vendor_id, 0x10DE);
        assert_eq!(spec.engine_mask, ENGINE_3D | ENGINE_COMPUTE);
        assert_eq!(spec.temp_deci_c, 555);
        assert_eq!(spec.fan_rpm, 1800);
    }
}
