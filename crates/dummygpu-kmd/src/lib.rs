#![cfg_attr(not(feature = "std"), no_std)]

//! Pure-Rust WDDM 2.4 Render-Only Kernel-Mode Driver core logic.
//!
//! When built with `--no-default-features --features kernel`, this crate compiles
//! as a `#![no_std]` static library (`dummygpu_kmd.lib`) linked directly with
//! `driver/kmd_shim/wddm_abi.c` and the Microsoft WDK into `dummygpu_kmd.sys`.
//!
//! When built with default features (`std`), the exact same adapter state machine,
//! segment geometry, node metadata, and `D3DKMTEscape` protocol can be unit-tested
//! directly with `cargo test`.

pub mod adapter;
pub mod escape;

use adapter::DummyAdapterState;
use dummygpu_shared::{DummyEngineNodeDesc, DummyGpuConfigRaw, DummyGpuTelemetry};

/// Kernel panic handler when compiling for `no_std` staticlib linking into `.sys`.
#[cfg(all(not(feature = "std"), feature = "kernel"))]
#[panic_handler]
fn kernel_panic(_info: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

/// Returns the required byte size of `DummyAdapterState` so `wddm_abi.c`
/// allocates the exact right pool buffer in `DxgkDdiAddDevice`.
#[no_mangle]
pub extern "C" fn dummygpu_adapter_size() -> usize {
    core::mem::size_of::<DummyAdapterState>()
}

/// Initializes a freshly allocated `DummyAdapterState` from registry configuration.
#[no_mangle]
pub unsafe extern "C" fn dummygpu_adapter_init(
    state: *mut DummyAdapterState,
    cfg: *const DummyGpuConfigRaw,
) {
    if state.is_null() {
        return;
    }
    let config = if cfg.is_null() {
        DummyGpuConfigRaw::default()
    } else {
        *cfg
    };
    state.write(DummyAdapterState::from_config(config));
}

/// Retrieves the clamped dedicated VRAM and shared system memory sizes in bytes.
#[no_mangle]
pub unsafe extern "C" fn dummygpu_adapter_get_segment_info(
    state: *const DummyAdapterState,
    out_vram_bytes: *mut u64,
    out_shared_bytes: *mut u64,
) {
    if state.is_null() {
        return;
    }
    let adapter = &*state;
    if !out_vram_bytes.is_null() {
        *out_vram_bytes = adapter.vram_bytes();
    }
    if !out_shared_bytes.is_null() {
        *out_shared_bytes = adapter.shared_bytes();
    }
}

/// Returns the number of configured asymmetric GPU engine nodes (1..=5).
#[no_mangle]
pub unsafe extern "C" fn dummygpu_adapter_get_engine_count(
    state: *const DummyAdapterState,
) -> u32 {
    if state.is_null() {
        return 1;
    }
    (*state).engine_count()
}

/// Copies the `DummyEngineNodeDesc` for `node_ordinal`.
/// Returns 0 on success, -1 if out of bounds.
#[no_mangle]
pub unsafe extern "C" fn dummygpu_adapter_get_node_meta(
    state: *const DummyAdapterState,
    node_ordinal: u32,
    out_desc: *mut DummyEngineNodeDesc,
) -> i32 {
    if state.is_null() || out_desc.is_null() {
        return -1;
    }
    match (*state).engine_node(node_ordinal) {
        Some(node) => {
            *out_desc = *node;
            0
        }
        None => -1,
    }
}

/// Copies the live `DummyGpuTelemetry` snapshot for `DXGKQAITYPE_ADAPTERPERFDATA`.
#[no_mangle]
pub unsafe extern "C" fn dummygpu_adapter_get_perf_data(
    state: *const DummyAdapterState,
    out_telemetry: *mut DummyGpuTelemetry,
) {
    if state.is_null() || out_telemetry.is_null() {
        return;
    }
    *out_telemetry = (*state).telemetry();
}

/// Copies the adapter's `DummyGpuConfigRaw` block (for `DXGKQAITYPE_UMDRIVERPRIVATE`
/// and PCI ID queries).
#[no_mangle]
pub unsafe extern "C" fn dummygpu_adapter_get_config(
    state: *const DummyAdapterState,
    out_cfg: *mut DummyGpuConfigRaw,
) {
    if state.is_null() || out_cfg.is_null() {
        return;
    }
    *out_cfg = *(*state).config();
}

/// Advances and returns the monotonic virtual command fence ID.
#[no_mangle]
pub unsafe extern "C" fn dummygpu_adapter_next_fence(state: *mut DummyAdapterState) -> u64 {
    if state.is_null() {
        return 0;
    }
    (*state).advance_fence()
}

/// Handles a `DxgkDdiEscape` private payload from `dummygpu.exe`.
/// Returns 0 (`STATUS_SUCCESS`) on success or a negative error code.
#[no_mangle]
pub unsafe extern "C" fn dummygpu_adapter_handle_escape(
    state: *mut DummyAdapterState,
    buffer: *mut u8,
    buffer_size: u32,
) -> i32 {
    if state.is_null() || buffer.is_null() {
        return -1;
    }
    let slice = core::slice::from_raw_parts_mut(buffer, buffer_size as usize);
    escape::process_escape(&mut *state, slice)
}
