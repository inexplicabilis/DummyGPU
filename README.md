# DummyGPU

A Rust CLI tool and WDDM 2.4 Render-Only virtual graphics driver stack that lets you initialize, name, configure, and live-simulate **artificial dummy GPUs** that appear natively in **Windows Task Manager -> Performance** and **Device Manager**.

## Architecture

Windows Task Manager only displays GPUs backed by a **WDDM 2.0+** graphics driver registered with `dxgkrnl.sys` (with `RenderSupported = 1` and `SoftwareDevice = 0`). DummyGPU implements the full stack across four Rust crates plus a minimal WDK ABI bridge:

| Component | Path | Role |
|---|---|---|
| **CLI App** (`dummygpu.exe`) | `crates/dummygpu` | Root-enumerated PnP device creation/removal (SetupAPI + CfgMgr32), per-GPU registry config, live `dxgkrnl.sys` inspection (`D3DKMT`), live telemetry updates (`D3DKMTEscape`), and driver build/sign/install automation. |
| **Shared Protocol** (`dummygpu-shared`) | `crates/dummygpu-shared` | `#![no_std]` C-ABI structs, registry value schema, engine node definitions (`3D`, `Copy`, `Compute`, `Video Decode`, `Video Encode`), and `D3DKMTEscape` packet format. |
| **Kernel-Mode Driver Core** (`dummygpu-kmd`) | `crates/dummygpu-kmd` | `#![no_std]` pure-Rust WDDM 2.4 Render-Only core logic compiled as `dummygpu_kmd.lib` (`--profile kernel --no-default-features --features kernel`). Manages per-adapter VRAM/shared segments, engine topology, and live `DXGKQAITYPE_ADAPTERPERFDATA` telemetry. |
| **WDK ABI Shim** (`wddm_abi.c`) | `driver/kmd_shim/wddm_abi.c` | Thin C glue compiled against official Microsoft WDK headers (`<ntddk.h>`, `<dispmprt.h>`, `<d3dkmddi.h>`) and linked with `dummygpu_kmd.lib` into `dummygpu_kmd.sys` so `DRIVER_INITIALIZATION_DATA` and WDDM structs are guaranteed bit-exact. |
| **User-Mode Driver** (`dummygpu_umd.dll`) | `crates/dummygpu-umd` | Minimal pure-Rust WDDM User-Mode Display Driver exporting `OpenAdapter10_2` and `OpenAdapter10` for clean DXGI/Task Manager enumeration. |
| **Driver INF Template** | `driver/inf/dummygpu.inf.tmpl` | Display-class WDDM Render-Only INF (`FeatureScore = F6`, `RenderOnly = 1`) matching `ROOT\DummyGpu`. |

Each initialized dummy GPU gets its own root-enumerated PnP device instance (`ROOT\DUMMYGPU\0000`, `\0001`, ...) with independent `Device Parameters` registry settings. During `DxgkDdiStartDevice`, `dummygpu_kmd.sys` reads that device's custom name, VRAM, shared memory, PCI IDs, engine mask, and initial telemetry, and populates `HardwareInformation.AdapterString` so every dummy GPU shows up under your chosen name in Task Manager.

---

## Prerequisites for Live Task Manager GPUs

1. **Rust toolchain** (`x86_64-pc-windows-msvc`) + **Visual Studio 2022** C++ workload + **Windows 11 SDK**.
2. **Windows Driver Kit (WDK)** matching your installed Windows SDK (required once to link `dummygpu_kmd.sys` against `dispmprt.h`, `d3dkmddi.h`, and `dxgkrnl.lib`):
   - Download from Microsoft Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/download-the-wdk
3. **Windows Test Signing Mode** (required by 64-bit Windows to load any self-signed kernel-mode `.sys` driver):
   - Disable Secure Boot in UEFI/BIOS, then in an **elevated** terminal run:
     ```powershell
     bcdedit /set testsigning on
     ```
   - Reboot Windows.

Check your system readiness at any time with:

```powershell
dummygpu doctor
```

---

## Quick Start

### 1. Build the CLI and UMD

```powershell
cargo build --release --workspace
```

### 2. Build, Test-Sign, and Install the WDDM 2.4 Driver Package

Run from an **elevated** PowerShell inside the repo (after installing the WDK):

```powershell
.\target\release\dummygpu.exe driver build
.\target\release\dummygpu.exe driver install
```

### 3. Initialize Named Artificial Dummy GPUs

```powershell
# Custom named GPU with explicit VRAM, shared memory, engines, and temperature
.\target\release\dummygpu.exe init "RTX 9090 Ti Quantum" --vram 32768 --shared-vram 32768 --temp 42.5

# Quick hardware preset (rtx4090 | rx7900xtx | h100 | arc | minimal)
.\target\release\dummygpu.exe init "My Fake H100 Compute Node" --preset h100

# Preview configuration without modifying Windows
.\target\release\dummygpu.exe init "Preview GPU" --vram 16384 --dry-run
```

### 4. Inspect, Rename, Reconfigure, Simulate Telemetry, and Remove

```powershell
# List managed dummy GPUs + every live WDDM GPU Task Manager sees
.\target\release\dummygpu.exe list --all

# Inspect a specific dummy GPU (PnP state + live dxgkrnl telemetry)
.\target\release\dummygpu.exe inspect dgpu-00

# Rename a dummy GPU live (updates registry & restarts devnode for Task Manager)
.\target\release\dummygpu.exe rename dgpu-00 "GeForce RTX 10090 Founders"

# Update VRAM or engine layout
.\target\release\dummygpu.exe config dgpu-00 --vram 65536 --engines 3d,copy,compute

# Push live temperature / fan / power / clock updates via D3DKMTEscape
.\target\release\dummygpu.exe simulate dgpu-00 --temp 78.5 --fan 2800 --power 92.0 --mem-clock 2600
.\target\release\dummygpu.exe simulate dgpu-00 --reset

# Remove one or all artificial dummy GPUs
.\target\release\dummygpu.exe remove dgpu-00
.\target\release\dummygpu.exe remove --all
```

---

## Testing

```powershell
cargo test --workspace
cargo build --profile kernel -p dummygpu-kmd --no-default-features --features kernel
```
