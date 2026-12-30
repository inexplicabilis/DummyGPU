//! System diagnostics (`dummygpu doctor`) verifying everything required for
//! artificial WDDM 2.4 dummy GPUs to load and appear in Windows Task Manager.

use anyhow::Result;
use serde::Serialize;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;

#[cfg(windows)]
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
#[cfg(windows)]
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
#[cfg(windows)]
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
#[cfg(windows)]
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, HKEY_LOCAL_MACHINE, KEY_READ,
};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::dx::{enumerate_live_adapters, LiveWddmAdapter};
use crate::registry::{get_reg_dword, to_wide_nul};

#[derive(Clone, Debug, Serialize)]
pub struct ToolchainPaths {
    pub msvc_cl: Option<PathBuf>,
    pub msvc_link: Option<PathBuf>,
    pub sdk_version: Option<String>,
    pub signtool: Option<PathBuf>,
    pub wdk_km_include: Option<PathBuf>,
    pub wdk_shared_include: Option<PathBuf>,
    pub wdk_km_crt_include: Option<PathBuf>,
    pub wdk_km_lib: Option<PathBuf>,
    pub inf2cat: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DoctorReport {
    pub is_admin: bool,
    pub test_signing_enabled: Option<bool>,
    pub secure_boot_enabled: Option<bool>,
    pub toolchain: ToolchainPaths,
    pub driver_pkg_dir: Option<PathBuf>,
    pub driver_pkg_complete: bool,
    pub driver_store_oem_infs: Vec<String>,
    pub live_wddm_adapters: Vec<LiveWddmAdapter>,
}

pub fn run_doctor() -> Result<DoctorReport> {
    let is_admin = check_is_admin();
    let test_signing_enabled = check_test_signing();
    let secure_boot_enabled = check_secure_boot();
    let toolchain = detect_toolchain();
    let driver_pkg_dir = find_driver_pkg_dir();
    let driver_pkg_complete = driver_pkg_dir
        .as_ref()
        .map(|d| {
            d.join("dummygpu.inf").exists()
                && d.join("dummygpu_kmd.sys").exists()
                && d.join("dummygpu_umd.dll").exists()
        })
        .unwrap_or(false);
    let driver_store_oem_infs = find_staged_driver_store_infs();
    let live_wddm_adapters = enumerate_live_adapters().unwrap_or_default();

    Ok(DoctorReport {
        is_admin,
        test_signing_enabled,
        secure_boot_enabled,
        toolchain,
        driver_pkg_dir,
        driver_pkg_complete,
        driver_store_oem_infs,
        live_wddm_adapters,
    })
}

pub fn check_is_admin() -> bool {
    #[cfg(windows)]
    unsafe {
        let mut token: HANDLE = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elev as *mut TOKEN_ELEVATION as *mut c_void,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        );
        CloseHandle(token);
        ok != 0 && elev.TokenIsElevated != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Checks Windows kernel Test Signing state via `NtQuerySystemInformation(SystemCodeIntegrityInformation)`.
pub fn check_test_signing() -> Option<bool> {
    #[cfg(windows)]
    unsafe {
        #[repr(C)]
        struct SystemCodeIntegrityInformation {
            length: u32,
            code_integrity_options: u32,
        }
        const SYSTEM_CODEINTEGRITY_INFORMATION: u32 = 103;
        const CODEINTEGRITY_OPTION_TESTSIGN: u32 = 0x02;

        type FnNtQuerySystemInformation =
            unsafe extern "system" fn(u32, *mut c_void, u32, *mut u32) -> i32;

        let ntdll = to_wide_nul("ntdll.dll");
        let hmod = GetModuleHandleW(ntdll.as_ptr());
        if hmod.is_null() {
            return None;
        }
        let proc = GetProcAddress(hmod, b"NtQuerySystemInformation\0".as_ptr())?;
        let query: FnNtQuerySystemInformation = std::mem::transmute(proc);

        let mut info = SystemCodeIntegrityInformation {
            length: std::mem::size_of::<SystemCodeIntegrityInformation>() as u32,
            code_integrity_options: 0,
        };
        let mut ret_len = 0u32;
        let st = query(
            SYSTEM_CODEINTEGRITY_INFORMATION,
            &mut info as *mut _ as *mut c_void,
            info.length,
            &mut ret_len,
        );
        if st >= 0 {
            Some((info.code_integrity_options & CODEINTEGRITY_OPTION_TESTSIGN) != 0)
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn check_secure_boot() -> Option<bool> {
    #[cfg(windows)]
    unsafe {
        let subkey = to_wide_nul(r"SYSTEM\CurrentControlSet\Control\SecureBoot\State");
        let mut hkey = ptr::null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return None;
        }
        let val = get_reg_dword(hkey, "UEFISecureBootEnabled");
        RegCloseKey(hkey);
        val.map(|v| v != 0)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub fn detect_toolchain() -> ToolchainPaths {
    let (msvc_cl, msvc_link) = detect_msvc();
    let (
        sdk_version,
        signtool,
        wdk_km_include,
        wdk_shared_include,
        wdk_km_crt_include,
        wdk_km_lib,
        inf2cat,
    ) = detect_windows_kits();

    ToolchainPaths {
        msvc_cl,
        msvc_link,
        sdk_version,
        signtool,
        wdk_km_include,
        wdk_shared_include,
        wdk_km_crt_include,
        wdk_km_lib,
        inf2cat,
    }
}

fn detect_msvc() -> (Option<PathBuf>, Option<PathBuf>) {
    let editions = ["Enterprise", "Professional", "Community", "BuildTools"];
    let years = ["2022", "2025", "2019"];
    let bases = [
        r"C:\Program Files\Microsoft Visual Studio",
        r"C:\Program Files (x86)\Microsoft Visual Studio",
        r"D:\Program Files\Microsoft Visual Studio",
        r"D:\Program Files (x86)\Microsoft Visual Studio",
    ];

    for base in bases {
        for year in years {
            for edition in editions {
                let msvc_root = Path::new(base)
                    .join(year)
                    .join(edition)
                    .join("VC")
                    .join("Tools")
                    .join("MSVC");
                if let Ok(entries) = std::fs::read_dir(&msvc_root) {
                    let mut versions: Vec<PathBuf> = entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.is_dir())
                        .collect();
                    versions.sort();
                    versions.reverse();
                    for ver in versions {
                        let bin = ver.join("bin").join("Hostx64").join("x64");
                        let cl = bin.join("cl.exe");
                        let link = bin.join("link.exe");
                        if cl.exists() && link.exists() {
                            return (Some(cl), Some(link));
                        }
                    }
                }
            }
        }
    }

    // Fallback: check PATH (e.g. when running inside VS Developer Command Prompt or EWDK)
    if let (Some(cl), Some(link)) = (find_on_path("cl.exe"), find_on_path("link.exe")) {
        return (Some(cl), Some(link));
    }

    (None, None)
}

fn find_on_path(exe: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(exe);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

fn candidate_kits_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for env_key in ["WDK_DIR", "WindowsSdkDir", "WDKContentRoot"] {
        if let Ok(val) = std::env::var(env_key) {
            let p = PathBuf::from(val);
            if p.exists() && !roots.contains(&p) {
                roots.push(p);
            }
        }
    }

    #[cfg(windows)]
    unsafe {
        for subkey in [
            r"SOFTWARE\Microsoft\Windows Kits\Installed Roots",
            r"SOFTWARE\WOW6432Node\Microsoft\Windows Kits\Installed Roots",
        ] {
            let wsub = to_wide_nul(subkey);
            let mut hkey = ptr::null_mut();
            if RegOpenKeyExW(HKEY_LOCAL_MACHINE, wsub.as_ptr(), 0, KEY_READ, &mut hkey) == 0 {
                if let Some(root_str) = crate::registry::get_reg_sz(hkey, "KitsRoot10") {
                    let p = PathBuf::from(root_str);
                    if p.exists() && !roots.contains(&p) {
                        roots.push(p);
                    }
                }
                RegCloseKey(hkey);
            }
        }
    }

    for fallback in [
        r"C:\Program Files (x86)\Windows Kits\10",
        r"C:\Program Files\Windows Kits\10",
        r"D:\Program Files (x86)\Windows Kits\10",
        r"D:\Windows Kits\10",
    ] {
        let p = PathBuf::from(fallback);
        if p.exists() && !roots.contains(&p) {
            roots.push(p);
        }
    }

    roots
}

fn detect_windows_kits() -> (
    Option<String>,
    Option<PathBuf>,
    Option<PathBuf>,
    Option<PathBuf>,
    Option<PathBuf>,
    Option<PathBuf>,
    Option<PathBuf>,
) {
    let mut sdk_version = None;
    let mut signtool = None;
    let mut wdk_km_include = None;
    let mut wdk_shared_include = None;
    let mut wdk_km_crt_include = None;
    let mut wdk_km_lib = None;
    let mut inf2cat = None;

    for kits in candidate_kits_roots() {
        let inc_root = kits.join("Include");
        let lib_root = kits.join("Lib");
        let bin_root = kits.join("bin");

        let mut versions: Vec<String> = std::fs::read_dir(&inc_root)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.starts_with("10.0."))
            .collect();
        versions.sort();
        versions.reverse();

        if sdk_version.is_none() {
            sdk_version = versions.first().cloned();
        }

        for v in &versions {
            if signtool.is_none() {
                let st = bin_root.join(v).join("x64").join("signtool.exe");
                if st.exists() {
                    signtool = Some(st);
                }
            }
            if wdk_km_include.is_none() {
                // In Microsoft WDK 10/11:
                //   dispmprt.h -> Include\<ver>\km\dispmprt.h
                //   d3dkmddi.h -> Include\<ver>\shared\d3dkmddi.h
                let km_inc = inc_root.join(v).join("km");
                let shared_inc = inc_root.join(v).join("shared");
                if km_inc.join("dispmprt.h").exists()
                    && (shared_inc.join("d3dkmddi.h").exists() || km_inc.join("d3dkmddi.h").exists())
                {
                    let crt_inc = km_inc.join("crt");
                    wdk_km_include = Some(km_inc);
                    if shared_inc.exists() {
                        wdk_shared_include = Some(shared_inc);
                    }
                    if crt_inc.exists() {
                        wdk_km_crt_include = Some(crt_inc);
                    }
                }
            }
            if wdk_km_lib.is_none() {
                // DxgkInitialize is exported by `displib.lib` (and core kernel by `ntoskrnl.lib`).
                let km_lib = lib_root.join(v).join("km").join("x64");
                if km_lib.join("displib.lib").exists() && km_lib.join("ntoskrnl.lib").exists() {
                    wdk_km_lib = Some(km_lib);
                }
            }
        }

        if inf2cat.is_none() {
            for candidate in [
                kits.join("bin").join("x86").join("inf2cat.exe"),
                kits.join("bin").join("x64").join("inf2cat.exe"),
            ] {
                if candidate.exists() {
                    inf2cat = Some(candidate);
                    break;
                }
            }
        }
        if inf2cat.is_none() {
            for v in &versions {
                for arch in ["x86", "x64"] {
                    let c = bin_root.join(v).join(arch).join("inf2cat.exe");
                    if c.exists() {
                        inf2cat = Some(c);
                        break;
                    }
                }
                if inf2cat.is_some() {
                    break;
                }
            }
        }
    }

    (
        sdk_version,
        signtool,
        wdk_km_include,
        wdk_shared_include,
        wdk_km_crt_include,
        wdk_km_lib,
        inf2cat,
    )
}

pub fn find_driver_pkg_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("target").join("driver_pkg"));
        candidates.push(cwd.join("driver_pkg"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("driver_pkg"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("driver_pkg"));
            }
        }
    }
    candidates.into_iter().find(|p| p.join("dummygpu.inf").exists())
}

pub fn find_staged_driver_store_infs() -> Vec<String> {
    let output = Command::new("pnputil.exe")
        .args(["/enum-drivers"])
        .output();
    let Ok(out) = output else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut matches = Vec::new();
    let mut current_oem: Option<String> = None;

    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Published Name:") {
            current_oem = Some(rest.trim().to_string());
        } else if trimmed.to_ascii_lowercase().contains("dummygpu.inf") {
            if let Some(oem) = current_oem.clone() {
                if !matches.contains(&oem) {
                    matches.push(oem);
                }
            }
        } else if trimmed.is_empty() {
            current_oem = None;
        }
    }
    matches
}
