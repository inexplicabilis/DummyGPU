//! Driver build, INF/CAT packaging, self-signed test certificate signing,
//! and Windows Driver Store staging (`dummygpu driver ...`).

use anyhow::{anyhow, Context, Result};
use dummygpu_shared::{DUMMY_GPU_CAT_NAME, DUMMY_GPU_INF_NAME, DUMMY_GPU_KMD_FILENAME, DUMMY_GPU_UMD_FILENAME};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::cli::{DriverBuildArgs, DriverInstallArgs};
use crate::doctor::{detect_toolchain, find_driver_pkg_dir, find_staged_driver_store_infs};

const TEST_CERT_SUBJECT: &str = "CN=DummyGPU Test Signing Certificate";

pub fn build_driver_package(args: &DriverBuildArgs) -> Result<PathBuf> {
    let root = find_workspace_root()?;
    let out_dir = args
        .out
        .clone()
        .unwrap_or_else(|| root.join("target").join("driver_pkg"));
    fs::create_dir_all(&out_dir)
        .with_context(|| format!("Failed to create output dir {}", out_dir.display()))?;

    let tc = detect_toolchain();
    let cl = tc.msvc_cl.ok_or_else(|| {
        anyhow!("MSVC cl.exe not found. Install Visual Studio 2022 C++ Desktop Workload.")
    })?;
    let link = tc.msvc_link.ok_or_else(|| {
        anyhow!("MSVC link.exe not found. Install Visual Studio 2022 C++ Desktop Workload.")
    })?;
    let wdk_inc = tc.wdk_km_include.ok_or_else(|| {
        anyhow!(
            "Windows Driver Kit (WDK) kernel headers (`km\\dispmprt.h` + `shared\\d3dkmddi.h`) not found.\n\
             Install the WDK matching your Windows SDK ({}) from:\n\
             https://learn.microsoft.com/en-us/windows-hardware/drivers/download-the-wdk\n\
             (Or set `WDK_DIR` to your Windows Kits\\10 root directory.)\n\
             Then re-run `dummygpu driver build`.",
            tc.sdk_version.as_deref().unwrap_or("10.0.26100.0")
        )
    })?;
    let wdk_lib = tc.wdk_km_lib.ok_or_else(|| {
        anyhow!("Windows Driver Kit (WDK) x64 kernel libs (`displib.lib`, `ntoskrnl.lib`) not found.")
    })?;

    let msvc_bin_dir = cl.parent().map(Path::to_path_buf);
    let build_path_env = msvc_bin_dir.as_ref().map(|bin| {
        let cur = std::env::var("PATH").unwrap_or_default();
        format!("{};{cur}", bin.display())
    });

    println!("[1/6] Building pure-Rust WDDM 2.4 KMD core staticlib (`dummygpu_kmd.lib`)...");
    let mut kmd_cmd = Command::new("cargo");
    kmd_cmd.current_dir(&root).args([
        "build",
        "--profile",
        "kernel",
        "-p",
        "dummygpu-kmd",
        "--no-default-features",
        "--features",
        "kernel",
    ]);
    if let Some(ref p) = build_path_env {
        kmd_cmd.env("PATH", p);
    }
    run_checked(&mut kmd_cmd, "cargo build dummygpu-kmd")?;

    println!("[2/6] Building pure-Rust WDDM User-Mode Display Driver (`dummygpu_umd.dll`)...");
    let mut umd_cmd = Command::new("cargo");
    umd_cmd
        .current_dir(&root)
        .args(["build", "--release", "-p", "dummygpu-umd"]);
    if let Some(ref p) = build_path_env {
        umd_cmd.env("PATH", p);
    }
    run_checked(&mut umd_cmd, "cargo build dummygpu-umd")?;

    let kmd_rust_lib = root
        .join("target")
        .join("kernel")
        .join("dummygpu_kmd.lib");
    let umd_dll_src = root
        .join("target")
        .join("release")
        .join("dummygpu_umd.dll");
    let shim_c = root.join("driver").join("kmd_shim").join("wddm_abi.c");
    let shim_obj = out_dir.join("wddm_abi.obj");
    let kmd_sys_out = out_dir.join(DUMMY_GPU_KMD_FILENAME);
    let umd_dll_out = out_dir.join(DUMMY_GPU_UMD_FILENAME);

    let shared_inc = tc
        .wdk_shared_include
        .or_else(|| wdk_inc.parent().map(|p| p.join("shared")))
        .unwrap_or_else(|| wdk_inc.clone());

    println!("[3/6] Compiling WDK WDDM 2.4 ABI shim (`wddm_abi.c`)...");
    let mut cl_args = vec![
        "/nologo".to_string(),
        "/c".to_string(),
        "/kernel".to_string(),
        "/GS-".to_string(),
        "/O2".to_string(),
        "/W3".to_string(),
        "/D_AMD64_".to_string(),
        "/DAMD64".to_string(),
        "/D_WIN64".to_string(),
        format!("/I{}", wdk_inc.display()),
        format!("/I{}", shared_inc.display()),
    ];
    if let Some(ref crt_inc) = tc.wdk_km_crt_include {
        cl_args.push(format!("/I{}", crt_inc.display()));
    }
    cl_args.push(format!("/Fo{}", shim_obj.display()));
    cl_args.push(shim_c.to_string_lossy().to_string());

    run_checked(Command::new(&cl).args(&cl_args), "cl.exe wddm_abi.c")?;

    println!("[4/6] Linking `dummygpu_kmd.sys` (Rust core + WDK shim)...");
    run_checked(
        Command::new(&link).args([
            "/NOLOGO",
            "/DRIVER",
            "/SUBSYSTEM:NATIVE",
            "/ENTRY:DriverEntry",
            "/NODEFAULTLIB",
            "/INTEGRITYCHECK",
            "/MACHINE:X64",
            &format!("/LIBPATH:{}", wdk_lib.display()),
            &format!("/OUT:{}", kmd_sys_out.display()),
            &shim_obj.to_string_lossy(),
            &kmd_rust_lib.to_string_lossy(),
            "displib.lib",
            "ntoskrnl.lib",
            "hal.lib",
        ]),
        "link.exe dummygpu_kmd.sys",
    )?;

    fs::copy(&umd_dll_src, &umd_dll_out).with_context(|| {
        format!(
            "Failed to copy {} -> {}",
            umd_dll_src.display(),
            umd_dll_out.display()
        )
    })?;
    let _ = fs::remove_file(&shim_obj);

    println!("[5/6] Generating `dummygpu.inf` and catalog (`dummygpu.cat`)...");
    let inf_tmpl_path = root.join("driver").join("inf").join("dummygpu.inf.tmpl");
    let inf_tmpl = fs::read_to_string(&inf_tmpl_path)
        .with_context(|| format!("Missing INF template: {}", inf_tmpl_path.display()))?;
    let inf_rendered = inf_tmpl
        .replace("{{DRIVER_DATE}}", "12/30/2026")
        .replace("{{DRIVER_VERSION}}", "1.0.0.0");
    let inf_out = out_dir.join(DUMMY_GPU_INF_NAME);
    fs::write(&inf_out, inf_rendered)?;

    if let Some(inf2cat) = tc.inf2cat {
        run_checked(
            Command::new(&inf2cat).args([
                &format!("/driver:{}", out_dir.display()),
                "/os:10_X64",
            ]),
            "inf2cat.exe",
        )?;
    } else {
        println!(
            "  [warn] inf2cat.exe not found; skipping catalog generation ({DUMMY_GPU_CAT_NAME})."
        );
    }

    if !args.skip_sign {
        println!("[6/6] Test-signing driver binaries with self-signed certificate...");
        let signtool = tc.signtool.ok_or_else(|| {
            anyhow!("signtool.exe not found in Windows SDK; pass --skip-sign or install Windows SDK.")
        })?;
        let pfx = ensure_test_certificate(&out_dir)?;
        for file in [
            kmd_sys_out.clone(),
            umd_dll_out.clone(),
            out_dir.join(DUMMY_GPU_CAT_NAME),
        ] {
            if file.exists() {
                run_checked(
                    Command::new(&signtool).args([
                        "sign",
                        "/fd",
                        "SHA256",
                        "/f",
                        &pfx.to_string_lossy(),
                        "/p",
                        "dummygpu",
                        &file.to_string_lossy(),
                    ]),
                    &format!("signtool.exe {}", file.display()),
                )?;
            }
        }
    } else {
        println!("[6/6] Skipping Authenticode signing (--skip-sign).");
    }

    println!("\nDriver package built successfully at: {}", out_dir.display());
    Ok(out_dir)
}

pub fn install_driver_package(args: &DriverInstallArgs) -> Result<()> {
    let pkg_dir = args
        .pkg_dir
        .clone()
        .or_else(find_driver_pkg_dir)
        .ok_or_else(|| {
            anyhow!(
                "Could not find built driver package (`dummygpu.inf`). \
                 Run `dummygpu driver build` first or pass `--pkg-dir <path>`."
            )
        })?;

    let inf_path = pkg_dir.join(DUMMY_GPU_INF_NAME);
    if !inf_path.exists() {
        return Err(anyhow!("Missing {}", inf_path.display()));
    }

    if !args.no_cert_trust {
        let cer_path = pkg_dir.join("dummygpu_test.cer");
        if cer_path.exists() {
            println!("Installing test certificate into LocalMachine\\Root and TrustedPublisher...");
            let ps = format!(
                "Import-Certificate -FilePath '{}' -CertStoreLocation Cert:\\LocalMachine\\Root | Out-Null; \
                 Import-Certificate -FilePath '{}' -CertStoreLocation Cert:\\LocalMachine\\TrustedPublisher | Out-Null",
                cer_path.display(),
                cer_path.display()
            );
            run_checked(
                Command::new("powershell.exe").args(["-NoProfile", "-Command", &ps]),
                "Import-Certificate",
            )?;
        }
    }

    println!("Staging {} into Windows Driver Store...", inf_path.display());
    run_checked(
        Command::new("pnputil.exe").args(["/add-driver", &inf_path.to_string_lossy()]),
        "pnputil /add-driver",
    )?;

    println!("DummyGPU WDDM 2.4 driver package installed into the Windows Driver Store.");
    Ok(())
}

pub fn uninstall_driver_package() -> Result<()> {
    let staged = find_staged_driver_store_infs();
    if staged.is_empty() {
        println!("No DummyGPU driver packages are currently staged in the Windows Driver Store.");
        return Ok(());
    }
    for oem in staged {
        println!("Removing {oem} from Windows Driver Store...");
        run_checked(
            Command::new("pnputil.exe").args(["/delete-driver", &oem, "/uninstall", "/force"]),
            &format!("pnputil /delete-driver {oem}"),
        )?;
    }
    println!("Removed all staged DummyGPU driver packages.");
    Ok(())
}

pub fn print_driver_status() {
    let tc = detect_toolchain();
    let pkg = find_driver_pkg_dir();
    let staged = find_staged_driver_store_infs();

    println!("DummyGPU Driver Package Status");
    println!("------------------------------");
    match pkg {
        Some(dir) => {
            println!("Package Directory : {}", dir.display());
            for name in [
                DUMMY_GPU_INF_NAME,
                DUMMY_GPU_KMD_FILENAME,
                DUMMY_GPU_UMD_FILENAME,
                DUMMY_GPU_CAT_NAME,
                "dummygpu_test.cer",
            ] {
                let present = dir.join(name).exists();
                println!(
                    "  {:<20}: {}",
                    name,
                    if present { "present" } else { "missing" }
                );
            }
        }
        None => {
            println!("Package Directory : not built yet (run `dummygpu driver build`)");
        }
    }
    println!(
        "Driver Store OEM  : {}",
        if staged.is_empty() {
            "none staged".to_string()
        } else {
            staged.join(", ")
        }
    );
    println!(
        "WDK Kernel Headers: {}",
        tc.wdk_km_include
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "not installed".to_string())
    );
}

fn ensure_test_certificate(out_dir: &Path) -> Result<PathBuf> {
    let pfx = out_dir.join("dummygpu_test.pfx");
    let cer = out_dir.join("dummygpu_test.cer");
    if pfx.exists() && cer.exists() {
        return Ok(pfx);
    }

    let script = format!(
        "$cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject '{TEST_CERT_SUBJECT}' \
         -CertStoreLocation Cert:\\CurrentUser\\My -NotAfter (Get-Date).AddYears(5); \
         $pwd = ConvertTo-SecureString -String 'dummygpu' -Force -AsPlainText; \
         Export-PfxCertificate -Cert $cert -FilePath '{}' -Password $pwd | Out-Null; \
         Export-Certificate -Cert $cert -FilePath '{}' | Out-Null",
        pfx.display(),
        cer.display()
    );
    run_checked(
        Command::new("powershell.exe").args(["-NoProfile", "-Command", &script]),
        "New-SelfSignedCertificate",
    )?;
    Ok(pfx)
}

fn find_workspace_root() -> Result<PathBuf> {
    let mut cur = std::env::current_dir()?;
    loop {
        if cur.join("Cargo.toml").exists() && cur.join("driver").join("kmd_shim").exists() {
            return Ok(cur);
        }
        if !cur.pop() {
            return Err(anyhow!(
                "Could not locate DummyGPU workspace root containing driver/kmd_shim/wddm_abi.c. \
                 Run `dummygpu driver build` from inside the DummyGPU repository."
            ));
        }
    }
}

fn run_checked(cmd: &mut Command, label: &str) -> Result<()> {
    let out = cmd
        .output()
        .with_context(|| format!("Failed to launch {label}"))?;
    if !out.status.success() {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(anyhow!(
            "{label} failed (exit {:?}):\n{stdout}\n{stderr}",
            out.status.code()
        ));
    }
    Ok(())
}
