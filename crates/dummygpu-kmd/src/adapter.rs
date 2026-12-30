use core::sync::atomic::{AtomicU64, Ordering};
use dummygpu_shared::{
    build_engine_nodes, clamp_shared_bytes, clamp_vram_bytes, normalized_engine_mask,
    DummyEngineNodeDesc, DummyGpuConfigRaw, DummyGpuTelemetry, MAX_ENGINES,
};

/// Per-instance virtual GPU state maintained by `dummygpu_kmd.sys`.
#[repr(C)]
pub struct DummyAdapterState {
    config: DummyGpuConfigRaw,
    vram_bytes: u64,
    shared_bytes: u64,
    engine_count: u32,
    engine_mask: u32,
    engines: [DummyEngineNodeDesc; MAX_ENGINES],
    telemetry: DummyGpuTelemetry,
    last_completed_fence: AtomicU64,
}

impl DummyAdapterState {
    pub fn from_config(mut config: DummyGpuConfigRaw) -> Self {
        let engine_mask = normalized_engine_mask(config.engine_mask);
        config.engine_mask = engine_mask;

        let mut engines = [DummyEngineNodeDesc::default(); MAX_ENGINES];
        let engine_count = build_engine_nodes(engine_mask, &mut engines);

        let vram_bytes = clamp_vram_bytes(config.vram_mb);
        let shared_bytes = clamp_shared_bytes(config.shared_mb);

        let mut telemetry = config.initial_telemetry;
        sanitize_telemetry(&mut telemetry);

        Self {
            config,
            vram_bytes,
            shared_bytes,
            engine_count,
            engine_mask,
            engines,
            telemetry,
            last_completed_fence: AtomicU64::new(0),
        }
    }

    pub fn config(&self) -> &DummyGpuConfigRaw {
        &self.config
    }

    pub fn vram_bytes(&self) -> u64 {
        self.vram_bytes
    }

    pub fn shared_bytes(&self) -> u64 {
        self.shared_bytes
    }

    pub fn engine_mask(&self) -> u32 {
        self.engine_mask
    }

    pub fn engine_count(&self) -> u32 {
        self.engine_count
    }

    pub fn engine_node(&self, ordinal: u32) -> Option<&DummyEngineNodeDesc> {
        if ordinal < self.engine_count {
            Some(&self.engines[ordinal as usize])
        } else {
            None
        }
    }

    pub fn telemetry(&self) -> DummyGpuTelemetry {
        self.telemetry
    }

    pub fn set_telemetry(&mut self, mut next: DummyGpuTelemetry) {
        sanitize_telemetry(&mut next);
        self.telemetry = next;
    }

    pub fn reset_telemetry(&mut self) {
        self.telemetry = self.config.initial_telemetry;
        sanitize_telemetry(&mut self.telemetry);
    }

    pub fn advance_fence(&self) -> u64 {
        self.last_completed_fence.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn current_fence(&self) -> u64 {
        self.last_completed_fence.load(Ordering::Acquire)
    }
}

fn sanitize_telemetry(t: &mut DummyGpuTelemetry) {
    // Keep temperature in a realistic range: 0.0 C .. 125.0 C (0 .. 1250 deci-C).
    t.temperature_deci_c = t.temperature_deci_c.min(1250);
    // Keep power draw within 0.0% .. 250.0% TDP (0 .. 2500 tenths of a percent).
    t.power_tenth_pct = t.power_tenth_pct.min(2500);
    // Keep fan RPM within 0 .. 10000 RPM.
    t.fan_rpm = t.fan_rpm.min(10_000);
    // Ensure max frequencies are >= current frequency.
    if t.max_memory_frequency_hz < t.memory_frequency_hz {
        t.max_memory_frequency_hz = t.memory_frequency_hz;
    }
    if t.max_memory_frequency_oc_hz < t.max_memory_frequency_hz {
        t.max_memory_frequency_oc_hz = t.max_memory_frequency_hz;
    }
    for util in &mut t.engine_utilization_pct {
        *util = (*util).min(100);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dummygpu_shared::{
        encode_utf16_trunc, ENGINE_3D, ENGINE_COMPUTE, ENGINE_COPY, MIN_VRAM_MB,
    };

    #[test]
    fn adapter_clamps_memory_and_builds_nodes() {
        let mut cfg = DummyGpuConfigRaw::default();
        encode_utf16_trunc("Quantum Forge X1", &mut cfg.adapter_name);
        cfg.vram_mb = 1; // below MIN_VRAM_MB -> should clamp
        cfg.shared_mb = 32768;
        cfg.engine_mask = ENGINE_3D | ENGINE_COPY | ENGINE_COMPUTE;

        let adapter = DummyAdapterState::from_config(cfg);
        assert_eq!(adapter.vram_bytes(), (MIN_VRAM_MB as u64) * 1024 * 1024);
        assert_eq!(adapter.shared_bytes(), 32768u64 * 1024 * 1024);
        assert_eq!(adapter.engine_count(), 3);
        assert!(adapter.engine_node(0).is_some());
        assert!(adapter.engine_node(2).is_some());
        assert!(adapter.engine_node(3).is_none());
    }

    #[test]
    fn fence_increments_monotonically() {
        let adapter = DummyAdapterState::from_config(DummyGpuConfigRaw::default());
        assert_eq!(adapter.current_fence(), 0);
        assert_eq!(adapter.advance_fence(), 1);
        assert_eq!(adapter.advance_fence(), 2);
        assert_eq!(adapter.current_fence(), 2);
    }
}
