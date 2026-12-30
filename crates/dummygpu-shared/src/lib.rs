#![cfg_attr(not(feature = "std"), no_std)]

//! Shared C-ABI structures, registry schema, and D3DKMTEscape protocol
//! shared between `dummygpu` (CLI), `dummygpu-kmd` (WDDM 2.4 Render-Only KMD),
//! and `dummygpu-umd` (minimal WDDM User-Mode Driver).

/// Root-enumerated PnP Hardware ID bound by `dummygpu.inf`.
pub const DUMMY_GPU_HARDWARE_ID: &str = "ROOT\\DummyGpu";

/// Secondary compatible ID for device identification.
pub const DUMMY_GPU_COMPAT_ID: &str = "DummyGpu\\RenderOnlyWddm24";

/// Standard Windows Display adapter setup class GUID:
/// `{4d36e968-e325-11ce-bfc1-08002be10318}`
pub const DISPLAY_CLASS_GUID_STR: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";

/// Kernel driver service name registered in `dummygpu.inf`.
pub const DUMMY_GPU_SERVICE_NAME: &str = "DummyGpuKmd";

/// Driver file names.
pub const DUMMY_GPU_INF_NAME: &str = "dummygpu.inf";
pub const DUMMY_GPU_CAT_NAME: &str = "dummygpu.cat";
pub const DUMMY_GPU_KMD_FILENAME: &str = "dummygpu_kmd.sys";
pub const DUMMY_GPU_UMD_FILENAME: &str = "dummygpu_umd.dll";

/// Escape packet magic (`"DGPU"` in ASCII, little-endian).
pub const ESCAPE_MAGIC: u32 = 0x5550_4744;
pub const ESCAPE_PROTOCOL_VERSION: u32 = 1;

/// Escape opcodes handled by `dummygpu_kmd.sys` via `DxgkDdiEscape`.
pub const ESCAPE_OP_GET_INFO: u32 = 1;
pub const ESCAPE_OP_SET_TELEMETRY: u32 = 2;
pub const ESCAPE_OP_RESET_TELEMETRY: u32 = 3;
pub const ESCAPE_OP_PING: u32 = 4;

/// Maximum UTF-16 code units (including NUL terminator) for adapter strings.
pub const MAX_ADAPTER_NAME_CHARS: usize = 128;
pub const MAX_SHORT_STR_CHARS: usize = 64;

/// Engine bitmask constants exposed via `DXGKQAITYPE_NODEMETADATA`.
pub const ENGINE_3D: u32 = 1 << 0;
pub const ENGINE_COPY: u32 = 1 << 1;
pub const ENGINE_COMPUTE: u32 = 1 << 2;
pub const ENGINE_VIDEO_DECODE: u32 = 1 << 3;
pub const ENGINE_VIDEO_ENCODE: u32 = 1 << 4;

/// Default engine set matching a full discrete GPU in Task Manager.
pub const ENGINE_MASK_FULL: u32 =
    ENGINE_3D | ENGINE_COPY | ENGINE_COMPUTE | ENGINE_VIDEO_DECODE | ENGINE_VIDEO_ENCODE;

/// Maximum number of virtual GPU engines supported per dummy adapter.
pub const MAX_ENGINES: usize = 5;

/// Engine type identifiers matching `DXGK_ENGINE_TYPE` from `d3dkmdt.h`.
pub const DXGK_ENGINE_TYPE_OTHER: u32 = 0;
pub const DXGK_ENGINE_TYPE_3D: u32 = 1;
pub const DXGK_ENGINE_TYPE_VIDEO_DECODE: u32 = 2;
pub const DXGK_ENGINE_TYPE_VIDEO_ENCODE: u32 = 3;
pub const DXGK_ENGINE_TYPE_VIDEO_PROCESSING: u32 = 4;
pub const DXGK_ENGINE_TYPE_SCENE_ASSEMBLY: u32 = 5;
pub const DXGK_ENGINE_TYPE_COPY: u32 = 6;
pub const DXGK_ENGINE_TYPE_OVERLAY: u32 = 7;
pub const DXGK_ENGINE_TYPE_CRYPTO: u32 = 8;

/// Per-device registry value names written under the PnP Hardware key
/// (`HKLM\SYSTEM\CurrentControlSet\Enum\ROOT\...\Device Parameters`).
pub const REG_VAL_GPU_ID: &str = "DummyGpuId";
pub const REG_VAL_ADAPTER_NAME: &str = "DummyGpuName";
pub const REG_VAL_VRAM_MB: &str = "DummyGpuVramMB";
pub const REG_VAL_SHARED_MB: &str = "DummyGpuSharedMB";
pub const REG_VAL_VENDOR_ID: &str = "DummyGpuVendorId";
pub const REG_VAL_DEVICE_ID: &str = "DummyGpuDeviceId";
pub const REG_VAL_SUBSYS_ID: &str = "DummyGpuSubSysId";
pub const REG_VAL_REVISION: &str = "DummyGpuRevision";
pub const REG_VAL_ENGINE_MASK: &str = "DummyGpuEngineMask";
pub const REG_VAL_BIOS_STRING: &str = "DummyGpuBiosString";
pub const REG_VAL_CHIP_TYPE: &str = "DummyGpuChipType";
pub const REG_VAL_DAC_TYPE: &str = "DummyGpuDacType";
pub const REG_VAL_TEMP_DECI_C: &str = "DummyGpuTempDeciC";
pub const REG_VAL_FAN_RPM: &str = "DummyGpuFanRpm";
pub const REG_VAL_POWER_TENTH_PCT: &str = "DummyGpuPowerTenthPct";
pub const REG_VAL_MEM_FREQ_MHZ: &str = "DummyGpuMemFreqMHz";
pub const REG_VAL_MAX_MEM_FREQ_MHZ: &str = "DummyGpuMaxMemFreqMHz";

/// Default artificial vendor/device IDs (non-colliding experimental range).
pub const DEFAULT_VENDOR_ID: u32 = 0x1D6B;
pub const DEFAULT_DEVICE_ID: u32 = 0xD001;
pub const DEFAULT_SUBSYS_ID: u32 = 0x0001_1D6B;
pub const DEFAULT_REVISION: u32 = 0x01;

/// Default memory sizes (8 GiB dedicated VRAM, 16 GiB shared system memory).
pub const DEFAULT_VRAM_MB: u32 = 8192;
pub const DEFAULT_SHARED_MB: u32 = 16384;

/// Minimum / maximum VRAM and shared memory limits in MiB.
pub const MIN_VRAM_MB: u32 = 64;
pub const MAX_VRAM_MB: u32 = 1_048_576; // 1 TiB
pub const MIN_SHARED_MB: u32 = 256;
pub const MAX_SHARED_MB: u32 = 1_048_576;

/// Live performance telemetry reported to Windows Task Manager via
/// `DXGKQAITYPE_ADAPTERPERFDATA` (WDDM 2.4+) and controlled via `D3DKMTEscape`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DummyGpuTelemetry {
    /// Current memory clock in Hz (e.g. 2_250_000_000 for 2250 MHz).
    pub memory_frequency_hz: u64,
    /// Maximum rated memory clock in Hz.
    pub max_memory_frequency_hz: u64,
    /// Maximum overclocked memory clock in Hz.
    pub max_memory_frequency_oc_hz: u64,
    /// Memory bandwidth counter in bytes.
    pub memory_bandwidth_bytes: u64,
    /// PCIe bandwidth counter in bytes.
    pub pcie_bandwidth_bytes: u64,
    /// Fan speed in RPM.
    pub fan_rpm: u32,
    /// Power draw in tenths of a percent of TDP (e.g., 425 = 42.5%).
    pub power_tenth_pct: u32,
    /// GPU temperature in deci-Celsius (e.g., 450 = 45.0 C).
    pub temperature_deci_c: u32,
    /// Simulated utilization percentage (0..=100) for each of the 5 engines.
    pub engine_utilization_pct: [u32; MAX_ENGINES],
    /// Reserved for future fields / alignment.
    pub reserved: u32,
}

impl Default for DummyGpuTelemetry {
    fn default() -> Self {
        Self {
            memory_frequency_hz: 1_800_000_000,
            max_memory_frequency_hz: 2_400_000_000,
            max_memory_frequency_oc_hz: 2_600_000_000,
            memory_bandwidth_bytes: 0,
            pcie_bandwidth_bytes: 0,
            fan_rpm: 1200,
            power_tenth_pct: 150,
            temperature_deci_c: 380, // 38.0 C
            engine_utilization_pct: [0; MAX_ENGINES],
            reserved: 0,
        }
    }
}

/// C-ABI per-adapter configuration read by `dummygpu_kmd.sys` from the PnP device
/// registry key during `DxgkDdiStartDevice`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DummyGpuConfigRaw {
    pub adapter_name: [u16; MAX_ADAPTER_NAME_CHARS],
    pub chip_type: [u16; MAX_SHORT_STR_CHARS],
    pub bios_string: [u16; MAX_SHORT_STR_CHARS],
    pub dac_type: [u16; MAX_SHORT_STR_CHARS],
    pub vram_mb: u32,
    pub shared_mb: u32,
    pub vendor_id: u32,
    pub device_id: u32,
    pub subsys_id: u32,
    pub revision: u32,
    pub engine_mask: u32,
    pub reserved: u32,
    pub initial_telemetry: DummyGpuTelemetry,
}

impl Default for DummyGpuConfigRaw {
    fn default() -> Self {
        let mut cfg = Self {
            adapter_name: [0u16; MAX_ADAPTER_NAME_CHARS],
            chip_type: [0u16; MAX_SHORT_STR_CHARS],
            bios_string: [0u16; MAX_SHORT_STR_CHARS],
            dac_type: [0u16; MAX_SHORT_STR_CHARS],
            vram_mb: DEFAULT_VRAM_MB,
            shared_mb: DEFAULT_SHARED_MB,
            vendor_id: DEFAULT_VENDOR_ID,
            device_id: DEFAULT_DEVICE_ID,
            subsys_id: DEFAULT_SUBSYS_ID,
            revision: DEFAULT_REVISION,
            engine_mask: ENGINE_MASK_FULL,
            reserved: 0,
            initial_telemetry: DummyGpuTelemetry::default(),
        };
        encode_utf16_trunc("DummyGPU Virtual Adapter", &mut cfg.adapter_name);
        encode_utf16_trunc("DummyGPU WDDM 2.4 Core", &mut cfg.chip_type);
        encode_utf16_trunc("DummyGPU vBIOS 1.0", &mut cfg.bios_string);
        encode_utf16_trunc("Internal Virtual RAMDAC", &mut cfg.dac_type);
        cfg
    }
}

/// C-ABI payload exchanged between `dummygpu.exe` and `dummygpu_kmd.sys` via
/// `D3DKMTEscape` (`D3DKMT_ESCAPE_DRIVERPRIVATE`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DummyGpuEscapePacket {
    pub magic: u32,
    pub version: u32,
    pub opcode: u32,
    pub status: u32,
    pub vram_bytes: u64,
    pub shared_bytes: u64,
    pub vendor_id: u32,
    pub device_id: u32,
    pub engine_mask: u32,
    pub engine_count: u32,
    pub adapter_name: [u16; MAX_ADAPTER_NAME_CHARS],
    pub telemetry: DummyGpuTelemetry,
}

impl DummyGpuEscapePacket {
    pub fn new(opcode: u32) -> Self {
        Self {
            magic: ESCAPE_MAGIC,
            version: ESCAPE_PROTOCOL_VERSION,
            opcode,
            status: 0,
            vram_bytes: 0,
            shared_bytes: 0,
            vendor_id: 0,
            device_id: 0,
            engine_mask: 0,
            engine_count: 0,
            adapter_name: [0u16; MAX_ADAPTER_NAME_CHARS],
            telemetry: DummyGpuTelemetry::default(),
        }
    }
}

/// Descriptor for a single virtual GPU engine node returned to `dxgkrnl.sys`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DummyEngineNodeDesc {
    pub engine_type: u32,
    pub friendly_name: [u16; 32],
    pub is_compute_only: u8,
    pub reserved: [u8; 3],
}

impl Default for DummyEngineNodeDesc {
    fn default() -> Self {
        Self {
            engine_type: DXGK_ENGINE_TYPE_3D,
            friendly_name: [0u16; 32],
            is_compute_only: 0,
            reserved: [0u8; 3],
        }
    }
}

/// Encodes a Rust `&str` into a NUL-terminated fixed UTF-16LE buffer, truncating safely.
pub fn encode_utf16_trunc(src: &str, dst: &mut [u16]) {
    if dst.is_empty() {
        return;
    }
    let max_units = dst.len() - 1;
    let mut idx = 0usize;
    for unit in src.encode_utf16() {
        if idx >= max_units {
            break;
        }
        dst[idx] = unit;
        idx += 1;
    }
    for slot in &mut dst[idx..] {
        *slot = 0;
    }
}

/// Counts active engines in an `engine_mask`, clamping to at least 1 (`ENGINE_3D`).
pub fn normalized_engine_mask(mask: u32) -> u32 {
    let valid = mask & ENGINE_MASK_FULL;
    if valid == 0 {
        ENGINE_3D
    } else {
        valid
    }
}

/// Expands an `engine_mask` into an ordered list of `DummyEngineNodeDesc` entries
/// matching Task Manager's GPU engine graphs (3D, Copy, Compute, Video Decode, Video Encode).
pub fn build_engine_nodes(mask: u32, out: &mut [DummyEngineNodeDesc; MAX_ENGINES]) -> u32 {
    let m = normalized_engine_mask(mask);
    let mut count = 0usize;

    let specs: [(u32, u32, &str, u8); MAX_ENGINES] = [
        (ENGINE_3D, DXGK_ENGINE_TYPE_3D, "3D", 0),
        (ENGINE_COPY, DXGK_ENGINE_TYPE_COPY, "Copy", 0),
        (ENGINE_COMPUTE, DXGK_ENGINE_TYPE_OTHER, "Compute_0", 1),
        (ENGINE_VIDEO_DECODE, DXGK_ENGINE_TYPE_VIDEO_DECODE, "Video Decode", 0),
        (ENGINE_VIDEO_ENCODE, DXGK_ENGINE_TYPE_VIDEO_ENCODE, "Video Encode", 0),
    ];

    for (bit, engine_type, label, is_compute) in specs {
        if (m & bit) != 0 {
            let mut desc = DummyEngineNodeDesc {
                engine_type,
                friendly_name: [0u16; 32],
                is_compute_only: is_compute,
                reserved: [0u8; 3],
            };
            encode_utf16_trunc(label, &mut desc.friendly_name);
            out[count] = desc;
            count += 1;
        }
    }

    count as u32
}

/// Clamps VRAM (in MiB) to a safe range and converts to bytes.
pub fn clamp_vram_bytes(vram_mb: u32) -> u64 {
    let mb = vram_mb.clamp(MIN_VRAM_MB, MAX_VRAM_MB) as u64;
    mb * 1024 * 1024
}

/// Clamps shared system memory (in MiB) to a safe range and converts to bytes.
pub fn clamp_shared_bytes(shared_mb: u32) -> u64 {
    let mb = shared_mb.clamp(MIN_SHARED_MB, MAX_SHARED_MB) as u64;
    mb * 1024 * 1024
}

/// Validates a user-chosen artificial GPU name.
pub fn validate_gpu_name(name: &str) -> Result<(), &'static str> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("GPU name cannot be empty");
    }
    if trimmed.encode_utf16().count() >= MAX_ADAPTER_NAME_CHARS {
        return Err("GPU name exceeds maximum length of 127 UTF-16 characters");
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("GPU name cannot contain control characters");
    }
    Ok(())
}

#[cfg(feature = "std")]
pub fn decode_utf16_nul(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

#[cfg(feature = "std")]
pub fn parse_engine_list(spec: &str) -> Result<u32, String> {
    let mut mask = 0u32;
    for raw in spec.split(',') {
        let token = raw.trim().to_ascii_lowercase();
        if token.is_empty() {
            continue;
        }
        match token.as_str() {
            "all" | "full" => mask |= ENGINE_MASK_FULL,
            "3d" | "graphics" => mask |= ENGINE_3D,
            "copy" | "dma" => mask |= ENGINE_COPY,
            "compute" | "cuda" | "ml" => mask |= ENGINE_COMPUTE,
            "decode" | "video-decode" | "vdec" => mask |= ENGINE_VIDEO_DECODE,
            "encode" | "video-encode" | "venc" => mask |= ENGINE_VIDEO_ENCODE,
            other => {
                return Err(format!(
                    "Unknown engine '{other}'. Expected: 3d, copy, compute, decode, encode, all"
                ))
            }
        }
    }
    if mask == 0 {
        return Err("At least one GPU engine must be enabled".to_string());
    }
    Ok(mask)
}

#[cfg(feature = "std")]
pub fn format_engine_mask(mask: u32) -> Vec<&'static str> {
    let m = normalized_engine_mask(mask);
    let mut list = Vec::new();
    if (m & ENGINE_3D) != 0 {
        list.push("3D");
    }
    if (m & ENGINE_COPY) != 0 {
        list.push("Copy");
    }
    if (m & ENGINE_COMPUTE) != 0 {
        list.push("Compute");
    }
    if (m & ENGINE_VIDEO_DECODE) != 0 {
        list.push("Video Decode");
    }
    if (m & ENGINE_VIDEO_ENCODE) != 0 {
        list.push("Video Encode");
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_roundtrip_and_truncation() {
        let mut buf = [0u16; 10];
        encode_utf16_trunc("RTX 9090 Ti", &mut buf);
        assert_eq!(buf[9], 0);
        assert_eq!(decode_utf16_nul(&buf), "RTX 9090 ");

        let mut big = [0u16; MAX_ADAPTER_NAME_CHARS];
        encode_utf16_trunc("NVIDIA GeForce RTX 9090 Ti (Dummy)", &mut big);
        assert_eq!(decode_utf16_nul(&big), "NVIDIA GeForce RTX 9090 Ti (Dummy)");
    }

    #[test]
    fn engine_node_expansion_matches_mask() {
        let mut nodes = [DummyEngineNodeDesc::default(); MAX_ENGINES];
        let count = build_engine_nodes(ENGINE_3D | ENGINE_COMPUTE | ENGINE_VIDEO_ENCODE, &mut nodes);
        assert_eq!(count, 3);
        assert_eq!(nodes[0].engine_type, DXGK_ENGINE_TYPE_3D);
        assert_eq!(decode_utf16_nul(&nodes[0].friendly_name), "3D");
        assert_eq!(nodes[1].engine_type, DXGK_ENGINE_TYPE_OTHER);
        assert_eq!(nodes[1].is_compute_only, 1);
        assert_eq!(nodes[2].engine_type, DXGK_ENGINE_TYPE_VIDEO_ENCODE);
    }

    #[test]
    fn engine_list_parser_works() {
        assert_eq!(parse_engine_list("3d,copy,compute").unwrap(), ENGINE_3D | ENGINE_COPY | ENGINE_COMPUTE);
        assert_eq!(parse_engine_list("all").unwrap(), ENGINE_MASK_FULL);
        assert!(parse_engine_list("invalid").is_err());
    }

    #[test]
    fn validate_name_checks_constraints() {
        assert!(validate_gpu_name("My Artificial GPU 9000").is_ok());
        assert!(validate_gpu_name("   ").is_err());
        assert!(validate_gpu_name("Bad\nName").is_err());
    }
}
