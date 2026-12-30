use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "dummygpu",
    version,
    about = "Initialize, name, configure, and manage artificial WDDM 2.4 dummy GPUs visible in Windows Task Manager",
    long_about = "DummyGPU creates root-enumerated WDDM 2.4 Render-Only artificial GPU devices \
backed by the DummyGPU kernel/user-mode driver stack so each named GPU appears with its own \
VRAM, shared memory, engines, and live telemetry in Windows Task Manager."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Initialize a new artificial dummy GPU with a custom name and hardware specs
    Init(InitArgs),

    /// List managed dummy GPUs (or all WDDM GPUs visible to Task Manager with --all)
    List(ListArgs),

    /// Inspect detailed configuration, PnP status, and live D3DKMT telemetry of a GPU
    Inspect(InspectArgs),

    /// Rename an existing artificial dummy GPU and refresh it in Task Manager
    Rename(RenameArgs),

    /// Update hardware specs (VRAM, shared memory, engines, IDs) of an existing dummy GPU
    Config(ConfigArgs),

    /// Push live simulated telemetry (temperature, fan RPM, power, clocks) to a running dummy GPU
    Simulate(SimulateArgs),

    /// Remove one or all artificial dummy GPU devices from Windows
    Remove(RemoveArgs),

    /// Build, test-sign, install, or inspect the DummyGPU WDDM 2.4 driver package
    Driver {
        #[command(subcommand)]
        action: DriverAction,
    },

    /// Check system readiness (Admin, Test Signing, Secure Boot, WDK, Driver Store, Task Manager GPUs)
    Doctor(DoctorArgs),
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum GpuPreset {
    /// 24 GiB VRAM, 32 GiB Shared, full 5-engine discrete profile
    Rtx4090,
    /// 24 GiB VRAM, 32 GiB Shared, AMD-style discrete profile
    Rx7900xtx,
    /// 80 GiB VRAM, 64 GiB Shared, datacenter compute/3D profile
    H100,
    /// 16 GiB VRAM, 16 GiB Shared, Intel Arc-style discrete profile
    Arc,
    /// 1 GiB VRAM, 4 GiB Shared, lightweight 3D + Copy profile
    Minimal,
}

#[derive(Args, Debug)]
pub struct InitArgs {
    /// Display name shown in Windows Task Manager and Device Manager (e.g. "RTX 9090 Ti Ultra")
    pub name: String,

    /// Apply a hardware preset before applying explicit flag overrides
    #[arg(long, value_enum)]
    pub preset: Option<GpuPreset>,

    /// Dedicated virtual VRAM size in MiB (default: 8192)
    #[arg(long)]
    pub vram: Option<u32>,

    /// Shared system GPU memory aperture in MiB (default: 16384)
    #[arg(long)]
    pub shared_vram: Option<u32>,

    /// PCI-style Vendor ID in hex (e.g. 0x10DE, 0x1002, 0x1D6B)
    #[arg(long, value_parser = parse_hex_u32)]
    pub vendor_id: Option<u32>,

    /// PCI-style Device ID in hex (e.g. 0x2684, 0xD001)
    #[arg(long, value_parser = parse_hex_u32)]
    pub device_id: Option<u32>,

    /// Comma-separated engines: 3d,copy,compute,decode,encode or all (default: all)
    #[arg(long)]
    pub engines: Option<String>,

    /// Chip type label reported to Windows display properties
    #[arg(long)]
    pub chip: Option<String>,

    /// vBIOS version string
    #[arg(long)]
    pub bios: Option<String>,

    /// Initial GPU temperature in Celsius (e.g. 42.5)
    #[arg(long)]
    pub temp: Option<f32>,

    /// Initial fan speed in RPM
    #[arg(long)]
    pub fan: Option<u32>,

    /// Initial memory clock in MHz
    #[arg(long)]
    pub mem_clock: Option<u32>,

    /// Explicit path to dummygpu.inf (auto-detected if omitted)
    #[arg(long)]
    pub inf: Option<PathBuf>,

    /// Validate parameters and show what would be created without modifying Windows
    #[arg(long)]
    pub dry_run: bool,

    /// Output JSON instead of a human-readable summary
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct ListArgs {
    /// Also list all live WDDM GPUs queried directly from dxgkrnl (exact Task Manager list)
    #[arg(short, long)]
    pub all: bool,

    /// Output JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct InspectArgs {
    /// Dummy GPU ID, display name, or PnP device instance ID
    pub target: String,

    /// Output JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct RenameArgs {
    /// Dummy GPU ID, current name, or PnP device instance ID
    pub target: String,

    /// New name to display in Task Manager and Device Manager
    pub new_name: String,

    /// Skip restarting the PnP device node after updating registry values
    #[arg(long)]
    pub no_restart: bool,
}

#[derive(Args, Debug)]
pub struct ConfigArgs {
    /// Dummy GPU ID, name, or PnP device instance ID
    pub target: String,

    /// Dedicated VRAM in MiB
    #[arg(long)]
    pub vram: Option<u32>,

    /// Shared GPU memory in MiB
    #[arg(long)]
    pub shared_vram: Option<u32>,

    /// Comma-separated engines: 3d,copy,compute,decode,encode or all
    #[arg(long)]
    pub engines: Option<String>,

    /// Vendor ID in hex
    #[arg(long, value_parser = parse_hex_u32)]
    pub vendor_id: Option<u32>,

    /// Device ID in hex
    #[arg(long, value_parser = parse_hex_u32)]
    pub device_id: Option<u32>,

    /// Chip type label
    #[arg(long)]
    pub chip: Option<String>,

    /// vBIOS string
    #[arg(long)]
    pub bios: Option<String>,

    /// Default startup temperature in Celsius
    #[arg(long)]
    pub temp: Option<f32>,

    /// Skip restarting the device node
    #[arg(long)]
    pub no_restart: bool,
}

#[derive(Args, Debug)]
pub struct SimulateArgs {
    /// Dummy GPU ID, name, or LUID (e.g. 0x0:0x12345)
    pub target: String,

    /// Simulated GPU temperature in Celsius (0.0 .. 125.0)
    #[arg(long)]
    pub temp: Option<f32>,

    /// Simulated fan speed in RPM (0 .. 10000)
    #[arg(long)]
    pub fan: Option<u32>,

    /// Simulated power draw as percent of TDP (0.0 .. 250.0)
    #[arg(long)]
    pub power: Option<f32>,

    /// Simulated memory clock in MHz
    #[arg(long)]
    pub mem_clock: Option<u32>,

    /// Reset telemetry back to startup defaults
    #[arg(long)]
    pub reset: bool,
}

#[derive(Args, Debug)]
pub struct RemoveArgs {
    /// Dummy GPU ID, name, or PnP device instance ID (omit when using --all)
    pub target: Option<String>,

    /// Remove every artificial dummy GPU device on this system
    #[arg(long)]
    pub all: bool,
}

#[derive(Subcommand, Debug)]
pub enum DriverAction {
    /// Compile dummygpu_kmd.sys (Rust core + WDK shim), dummygpu_umd.dll, .inf, .cat, and test-sign
    Build(DriverBuildArgs),

    /// Trust the test certificate and stage the DummyGPU driver package into the Windows Driver Store
    Install(DriverInstallArgs),

    /// Remove the staged DummyGPU OEM driver package(s) from the Windows Driver Store
    Uninstall,

    /// Display driver package artifacts, certificate trust, and Driver Store status
    Status,
}

#[derive(Args, Debug)]
pub struct DriverBuildArgs {
    /// Output directory for the packaged driver (default: ./target/driver_pkg)
    #[arg(long)]
    pub out: Option<PathBuf>,

    /// Skip generating a test certificate and Authenticode signing
    #[arg(long)]
    pub skip_sign: bool,
}

#[derive(Args, Debug)]
pub struct DriverInstallArgs {
    /// Directory containing built dummygpu.inf, dummygpu_kmd.sys, dummygpu_umd.dll
    #[arg(long)]
    pub pkg_dir: Option<PathBuf>,

    /// Skip importing the self-signed test certificate into LocalMachine Root & TrustedPublisher
    #[arg(long)]
    pub no_cert_trust: bool,
}

#[derive(Args, Debug)]
pub struct DoctorArgs {
    /// Output JSON
    #[arg(long)]
    pub json: bool,
}

pub fn parse_hex_u32(s: &str) -> Result<u32, String> {
    let trimmed = s.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).map_err(|e| format!("Invalid hex integer '{s}': {e}"))
    } else {
        trimmed
            .parse::<u32>()
            .or_else(|_| u32::from_str_radix(trimmed, 16))
            .map_err(|e| format!("Invalid integer '{s}': {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_and_decimal_ids() {
        assert_eq!(parse_hex_u32("0x10DE").unwrap(), 0x10DE);
        assert_eq!(parse_hex_u32("0X1002").unwrap(), 0x1002);
        assert_eq!(parse_hex_u32("7531").unwrap(), 7531);
        assert_eq!(parse_hex_u32("D001").unwrap(), 0xD001);
        assert!(parse_hex_u32("not-a-num").is_err());
    }
}
