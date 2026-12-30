mod cli;
mod doctor;
mod driver_pkg;
mod dx;
mod output;
mod pnp;
mod registry;

use anyhow::{anyhow, Result};
use clap::Parser;
use dummygpu_shared::{format_engine_mask, parse_engine_list, validate_gpu_name, DummyGpuTelemetry};

use crate::cli::{
    Cli, Commands, ConfigArgs, DoctorArgs, DriverAction, InitArgs, InspectArgs, ListArgs,
    RemoveArgs, RenameArgs, SimulateArgs,
};
use crate::doctor::{check_is_admin, find_driver_pkg_dir, run_doctor};
use crate::dx::{enumerate_live_adapters, send_telemetry_escape, AdapterLuid};
use crate::output::{format_bytes, format_wddm_version, print_table};
use crate::pnp::{
    create_dummy_gpu, generate_short_id, list_dummy_gpus, remove_dummy_gpu, resolve_target,
    update_dummy_gpu,
};
use crate::registry::DummyGpuSpec;

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Init(args) => cmd_init(args),
        Commands::List(args) => cmd_list(args),
        Commands::Inspect(args) => cmd_inspect(args),
        Commands::Rename(args) => cmd_rename(args),
        Commands::Config(args) => cmd_config(args),
        Commands::Simulate(args) => cmd_simulate(args),
        Commands::Remove(args) => cmd_remove(args),
        Commands::Driver { action } => match action {
            DriverAction::Build(a) => {
                driver_pkg::build_driver_package(&a)?;
                Ok(())
            }
            DriverAction::Install(a) => driver_pkg::install_driver_package(&a),
            DriverAction::Uninstall => driver_pkg::uninstall_driver_package(),
            DriverAction::Status => {
                driver_pkg::print_driver_status();
                Ok(())
            }
        },
        Commands::Doctor(args) => cmd_doctor(args),
    }
}

fn cmd_init(args: InitArgs) -> Result<()> {
    let existing = list_dummy_gpus().unwrap_or_default();
    let id = generate_short_id(&existing);
    let spec = DummyGpuSpec::from_init_args(&args, id)?;

    let inf_path = args
        .inf
        .clone()
        .or_else(|| find_driver_pkg_dir().map(|d| d.join("dummygpu.inf")));

    if args.dry_run {
        if args.json {
            println!("{}", serde_json::to_string_pretty(&spec)?);
        } else {
            println!("Dry-run: Artificial Dummy GPU Specification");
            println!("-------------------------------------------");
            print_spec_summary(&spec);
            println!(
                "Driver INF  : {}",
                inf_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "(not built yet — run `dummygpu driver build`)".to_string())
            );
        }
        return Ok(());
    }

    if !check_is_admin() {
        return Err(anyhow!(
            "Administrator privileges are required to initialize a root-enumerated GPU device. \
             Re-run this command from an elevated PowerShell/Terminal (or pass `--dry-run` to preview)."
        ));
    }

    let created = create_dummy_gpu(&spec, inf_path.as_deref())?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&created)?);
        return Ok(());
    }

    println!("Initialized artificial dummy GPU:");
    println!("  ID          : {}", created.spec.id);
    println!("  Name        : {}", created.spec.name);
    println!("  PnP Instance: {}", created.instance_id);
    println!(
        "  Memory      : {} VRAM / {} Shared",
        format_bytes(created.spec.vram_mb as u64 * 1024 * 1024),
        format_bytes(created.spec.shared_mb as u64 * 1024 * 1024),
    );
    println!(
        "  Engines     : {}",
        format_engine_mask(created.spec.engine_mask).join(", ")
    );
    println!("  Status      : {}", created.status_text);

    if inf_path.is_none() {
        println!();
        println!(
            "Note: `dummygpu.inf` was not found, so the PnP device was registered without a bound driver."
        );
        println!(
            "Build and install the WDDM 2.4 driver (`dummygpu driver build && dummygpu driver install`) \
             so this GPU starts and appears in Windows Task Manager."
        );
    } else if created.started {
        println!("\nOpen Windows Task Manager -> Performance to see '{}' live!", created.spec.name);
    } else if created.has_problem {
        println!(
            "\nDevice reported a PnP problem ({}). Run `dummygpu doctor` to diagnose Test Signing or driver status.",
            created.status_text
        );
    }

    Ok(())
}

fn cmd_list(args: ListArgs) -> Result<()> {
    let managed = list_dummy_gpus()?;
    let live = enumerate_live_adapters().unwrap_or_default();

    if args.json {
        let payload = if args.all {
            serde_json::json!({
                "dummy_gpus": managed,
                "live_wddm_adapters": live,
            })
        } else {
            serde_json::json!({
                "dummy_gpus": managed,
            })
        };
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }

    println!("Managed Artificial Dummy GPUs ({})", managed.len());
    if managed.is_empty() {
        println!("  (none) — create one with: dummygpu init \"RTX 9090 Dummy\" --vram 24576");
    } else {
        let rows: Vec<Vec<String>> = managed
            .iter()
            .map(|g| {
                let in_tm = live
                    .iter()
                    .any(|a| a.task_manager_visible && a.name.eq_ignore_ascii_case(&g.spec.name));
                vec![
                    g.spec.id.clone(),
                    g.spec.name.clone(),
                    format_bytes(g.spec.vram_mb as u64 * 1024 * 1024),
                    format_bytes(g.spec.shared_mb as u64 * 1024 * 1024),
                    format_engine_mask(g.spec.engine_mask).join(","),
                    g.status_text.clone(),
                    if in_tm { "Yes" } else { "No" }.to_string(),
                ]
            })
            .collect();
        print_table(
            &["ID", "NAME", "VRAM", "SHARED", "ENGINES", "PNP STATUS", "TASK MGR"],
            &rows,
        );
    }

    if args.all {
        println!();
        println!("Live WDDM GPUs from dxgkrnl ({})", live.len());
        let rows: Vec<Vec<String>> = live
            .iter()
            .map(|a| {
                vec![
                    a.luid_hex.clone(),
                    a.name.clone(),
                    format_wddm_version(a.wddm_version),
                    format_bytes(a.dedicated_vram_bytes),
                    format_bytes(a.shared_system_bytes),
                    a.temperature_c
                        .map(|t| format!("{t:.1} C"))
                        .unwrap_or_else(|| "-".to_string()),
                    if a.is_dummygpu { "DummyGPU" } else if a.software_device { "Software" } else { "Hardware" }.to_string(),
                    if a.task_manager_visible { "Yes" } else { "No" }.to_string(),
                ]
            })
            .collect();
        print_table(
            &["LUID", "NAME", "WDDM", "VRAM", "SHARED", "TEMP", "KIND", "TASK MGR"],
            &rows,
        );
    }

    Ok(())
}

fn cmd_inspect(args: InspectArgs) -> Result<()> {
    let managed = list_dummy_gpus()?;
    let target = resolve_target(&managed, &args.target)?;
    let live = enumerate_live_adapters().unwrap_or_default();
    let matched_live = live
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(&target.spec.name));

    if args.json {
        let payload = serde_json::json!({
            "pnp": target,
            "live_wddm": matched_live,
        });
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }

    println!("Artificial Dummy GPU Details");
    println!("----------------------------");
    println!("PnP Instance: {}", target.instance_id);
    println!("PnP Status  : {}", target.status_text);
    print_spec_summary(&target.spec);

    if let Some(a) = matched_live {
        println!();
        println!("Live dxgkrnl / Task Manager Telemetry");
        println!("-------------------------------------");
        println!("LUID        : {}", a.luid_hex);
        println!("WDDM Version: {}", format_wddm_version(a.wddm_version));
        println!("Task Mgr    : {}", if a.task_manager_visible { "Visible" } else { "Hidden" });
        println!("VRAM (live) : {}", format_bytes(a.dedicated_vram_bytes));
        println!("Shared(live): {}", format_bytes(a.shared_system_bytes));
        if let Some(t) = a.temperature_c {
            println!("Temperature : {t:.1} C");
        }
        if let Some(fan) = a.fan_rpm {
            println!("Fan Speed   : {fan} RPM");
        }
        if let Some(p) = a.power_pct {
            println!("Power Draw  : {p:.1}% TDP");
        }
        if let Some(clk) = a.memory_freq_mhz {
            println!("Memory Clock: {clk} MHz");
        }
    } else {
        println!("\nLive dxgkrnl: not currently active in dxgkrnl.sys");
    }

    Ok(())
}

fn cmd_rename(args: RenameArgs) -> Result<()> {
    validate_gpu_name(&args.new_name).map_err(|e| anyhow!(e))?;
    if !check_is_admin() {
        return Err(anyhow!("Administrator privileges are required to rename a GPU device."));
    }

    let managed = list_dummy_gpus()?;
    let target = resolve_target(&managed, &args.target)?;
    let old_name = target.spec.name.clone();
    let mut updated_spec = target.spec.clone();
    updated_spec.name = args.new_name.trim().to_string();

    let updated = update_dummy_gpu(&target.instance_id, &updated_spec, !args.no_restart)?;
    println!(
        "Renamed '{}' -> '{}' ({}, status: {})",
        old_name, updated.spec.name, updated.spec.id, updated.status_text
    );
    Ok(())
}

fn cmd_config(args: ConfigArgs) -> Result<()> {
    if !check_is_admin() {
        return Err(anyhow!("Administrator privileges are required to modify GPU specs."));
    }

    let managed = list_dummy_gpus()?;
    let target = resolve_target(&managed, &args.target)?;
    let mut spec = target.spec.clone();

    if let Some(vram) = args.vram {
        spec.vram_mb = vram;
    }
    if let Some(shared) = args.shared_vram {
        spec.shared_mb = shared;
    }
    if let Some(ref eng) = args.engines {
        spec.engine_mask = parse_engine_list(eng).map_err(|e| anyhow!(e))?;
    }
    if let Some(vid) = args.vendor_id {
        spec.vendor_id = vid;
    }
    if let Some(did) = args.device_id {
        spec.device_id = did;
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

    let updated = update_dummy_gpu(&target.instance_id, &spec, !args.no_restart)?;
    println!(
        "Updated '{}' ({}): {} VRAM / {} Shared, engines [{}], status: {}",
        updated.spec.name,
        updated.spec.id,
        format_bytes(updated.spec.vram_mb as u64 * 1024 * 1024),
        format_bytes(updated.spec.shared_mb as u64 * 1024 * 1024),
        format_engine_mask(updated.spec.engine_mask).join(", "),
        updated.status_text
    );
    Ok(())
}

fn cmd_simulate(args: SimulateArgs) -> Result<()> {
    let live = enumerate_live_adapters()?;
    let managed = list_dummy_gpus().unwrap_or_default();

    // Match either by direct LUID, live adapter name, or managed GPU ID -> name.
    let target_name = resolve_target(&managed, &args.target)
        .ok()
        .map(|g| g.spec.name.clone());

    let luid: AdapterLuid = live
        .iter()
        .find(|a| {
            a.luid_hex.eq_ignore_ascii_case(&args.target)
                || a.name.eq_ignore_ascii_case(&args.target)
                || target_name
                    .as_deref()
                    .map(|n| a.name.eq_ignore_ascii_case(n))
                    .unwrap_or(false)
        })
        .map(|a| a.luid)
        .ok_or_else(|| {
            anyhow!(
                "Could not find an active WDDM adapter matching '{}'. \
                 Run `dummygpu list --all` to verify it is running.",
                args.target
            )
        })?;

    if args.reset {
        let pkt = send_telemetry_escape(luid, None, true)?;
        println!(
            "Reset telemetry for {} -> Temp {:.1} C, Fan {} RPM, Power {:.1}%",
            luid.format_hex(),
            pkt.telemetry.temperature_deci_c as f32 / 10.0,
            pkt.telemetry.fan_rpm,
            pkt.telemetry.power_tenth_pct as f32 / 10.0
        );
        return Ok(());
    }

    // Fetch current telemetry first so unspecified fields remain unchanged.
    let current = send_telemetry_escape(luid, None, false)?;
    let mut next: DummyGpuTelemetry = current.telemetry;

    if let Some(temp) = args.temp {
        if !(0.0..=125.0).contains(&temp) {
            return Err(anyhow!("--temp must be between 0.0 and 125.0 C"));
        }
        next.temperature_deci_c = (temp * 10.0).round() as u32;
    }
    if let Some(fan) = args.fan {
        next.fan_rpm = fan.min(10_000);
    }
    if let Some(power) = args.power {
        if !(0.0..=250.0).contains(&power) {
            return Err(anyhow!("--power must be between 0.0 and 250.0%"));
        }
        next.power_tenth_pct = (power * 10.0).round() as u32;
    }
    if let Some(mhz) = args.mem_clock {
        next.memory_frequency_hz = mhz as u64 * 1_000_000;
        if next.max_memory_frequency_hz < next.memory_frequency_hz {
            next.max_memory_frequency_hz = next.memory_frequency_hz;
        }
    }

    let updated = send_telemetry_escape(luid, Some(next), false)?;
    println!(
        "Updated live telemetry for {} -> Temp {:.1} C | Fan {} RPM | Power {:.1}% | Mem {} MHz",
        luid.format_hex(),
        updated.telemetry.temperature_deci_c as f32 / 10.0,
        updated.telemetry.fan_rpm,
        updated.telemetry.power_tenth_pct as f32 / 10.0,
        updated.telemetry.memory_frequency_hz / 1_000_000,
    );
    Ok(())
}

fn cmd_remove(args: RemoveArgs) -> Result<()> {
    if !check_is_admin() {
        return Err(anyhow!("Administrator privileges are required to remove GPU devices."));
    }

    let managed = list_dummy_gpus()?;
    if args.all {
        if managed.is_empty() {
            println!("No artificial dummy GPUs found.");
            return Ok(());
        }
        for g in &managed {
            remove_dummy_gpu(&g.instance_id)?;
            println!("Removed '{}' ({})", g.spec.name, g.instance_id);
        }
        return Ok(());
    }

    let selector = args.target.as_deref().ok_or_else(|| {
        anyhow!("Specify a GPU ID/name to remove, or pass `--all` to remove all dummy GPUs.")
    })?;
    let target = resolve_target(&managed, selector)?;
    remove_dummy_gpu(&target.instance_id)?;
    println!("Removed '{}' ({})", target.spec.name, target.instance_id);
    Ok(())
}

fn cmd_doctor(args: DoctorArgs) -> Result<()> {
    let report = run_doctor()?;

    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    println!("DummyGPU System Doctor");
    println!("======================");
    println!(
        "Administrator       : {}",
        if report.is_admin { "YES" } else { "NO (elevated shell required for init/install/remove)" }
    );
    println!(
        "Test Signing Mode   : {}",
        match report.test_signing_enabled {
            Some(true) => "ENABLED (self-signed WDDM driver allowed)",
            Some(false) => "DISABLED (run `bcdedit /set testsigning on` as Admin + reboot)",
            None => "Unknown",
        }
    );
    println!(
        "UEFI Secure Boot    : {}",
        match report.secure_boot_enabled {
            Some(true) => "ENABLED (must be disabled in BIOS/UEFI to enable Test Signing)",
            Some(false) => "DISABLED",
            None => "Unknown / Legacy BIOS",
        }
    );
    println!(
        "MSVC Toolchain      : {}",
        report
            .toolchain
            .msvc_cl
            .as_ref()
            .map(|p| format!("OK ({})", p.display()))
            .unwrap_or_else(|| "MISSING".to_string())
    );
    println!(
        "Windows SDK         : {}",
        report
            .toolchain
            .sdk_version
            .as_deref()
            .unwrap_or("MISSING")
    );
    println!(
        "SignTool            : {}",
        report
            .toolchain
            .signtool
            .as_ref()
            .map(|p| format!("OK ({})", p.display()))
            .unwrap_or_else(|| "MISSING".to_string())
    );
    println!(
        "Windows WDK (KM)    : {}",
        report
            .toolchain
            .wdk_km_include
            .as_ref()
            .map(|p| format!("OK ({})", p.display()))
            .unwrap_or_else(|| {
                "MISSING (install Windows 11 WDK to compile dummygpu_kmd.sys)".to_string()
            })
    );
    println!(
        "Built Driver Pkg    : {}",
        if report.driver_pkg_complete {
            format!(
                "READY ({})",
                report.driver_pkg_dir.as_ref().unwrap().display()
            )
        } else {
            "NOT BUILT (run `dummygpu driver build`)".to_string()
        }
    );
    println!(
        "Driver Store OEM    : {}",
        if report.driver_store_oem_infs.is_empty() {
            "Not staged".to_string()
        } else {
            report.driver_store_oem_infs.join(", ")
        }
    );

    println!();
    println!(
        "Live WDDM Adapters Visible to dxgkrnl ({}):",
        report.live_wddm_adapters.len()
    );
    if !report.live_wddm_adapters.is_empty() {
        let rows: Vec<Vec<String>> = report
            .live_wddm_adapters
            .iter()
            .map(|a| {
                vec![
                    a.luid_hex.clone(),
                    a.name.clone(),
                    format_wddm_version(a.wddm_version),
                    format_bytes(a.dedicated_vram_bytes),
                    format_bytes(a.shared_system_bytes),
                    if a.task_manager_visible { "Yes" } else { "No" }.to_string(),
                ]
            })
            .collect();
        print_table(
            &["LUID", "ADAPTER NAME", "WDDM", "VRAM", "SHARED", "TASK MGR"],
            &rows,
        );
    }

    Ok(())
}

fn print_spec_summary(spec: &DummyGpuSpec) {
    println!("ID          : {}", spec.id);
    println!("Name        : {}", spec.name);
    println!(
        "Dedicated   : {} ({} MiB)",
        format_bytes(spec.vram_mb as u64 * 1024 * 1024),
        spec.vram_mb
    );
    println!(
        "Shared      : {} ({} MiB)",
        format_bytes(spec.shared_mb as u64 * 1024 * 1024),
        spec.shared_mb
    );
    println!(
        "PCI IDs     : VEN_{:04X}&DEV_{:04X}&SUBSYS_{:08X}&REV_{:02X}",
        spec.vendor_id, spec.device_id, spec.subsys_id, spec.revision
    );
    println!(
        "Engines     : {}",
        format_engine_mask(spec.engine_mask).join(", ")
    );
    println!("Chip Type   : {}", spec.chip_type);
    println!("vBIOS       : {}", spec.bios_string);
    println!(
        "Telemetry   : {:.1} C | {} RPM | {:.1}% TDP | {} MHz mem",
        spec.temp_deci_c as f32 / 10.0,
        spec.fan_rpm,
        spec.power_tenth_pct as f32 / 10.0,
        spec.mem_freq_mhz
    );
}
