use core::mem::size_of;
use dummygpu_shared::{
    DummyGpuEscapePacket, ESCAPE_MAGIC, ESCAPE_OP_GET_INFO, ESCAPE_OP_PING,
    ESCAPE_OP_RESET_TELEMETRY, ESCAPE_OP_SET_TELEMETRY, ESCAPE_PROTOCOL_VERSION,
};

use crate::adapter::DummyAdapterState;

/// Processes a `D3DKMT_ESCAPE_DRIVERPRIVATE` buffer in-place.
/// Returns `0` on success or a negative error code on invalid packets.
pub fn process_escape(adapter: &mut DummyAdapterState, buf: &mut [u8]) -> i32 {
    if buf.len() < size_of::<DummyGpuEscapePacket>() {
        return -2; // STATUS_BUFFER_TOO_SMALL
    }

    // Safely read an unaligned copy so arbitrary caller alignment cannot cause UB.
    let mut pkt: DummyGpuEscapePacket =
        unsafe { core::ptr::read_unaligned(buf.as_ptr() as *const DummyGpuEscapePacket) };

    if pkt.magic != ESCAPE_MAGIC || pkt.version != ESCAPE_PROTOCOL_VERSION {
        return -3; // STATUS_INVALID_PARAMETER
    }

    match pkt.opcode {
        ESCAPE_OP_PING => {
            pkt.status = 0;
        }
        ESCAPE_OP_GET_INFO => {
            fill_info(adapter, &mut pkt);
            pkt.status = 0;
        }
        ESCAPE_OP_SET_TELEMETRY => {
            adapter.set_telemetry(pkt.telemetry);
            fill_info(adapter, &mut pkt);
            pkt.status = 0;
        }
        ESCAPE_OP_RESET_TELEMETRY => {
            adapter.reset_telemetry();
            fill_info(adapter, &mut pkt);
            pkt.status = 0;
        }
        _ => {
            pkt.status = 1;
            unsafe {
                core::ptr::write_unaligned(buf.as_mut_ptr() as *mut DummyGpuEscapePacket, pkt);
            }
            return -4; // STATUS_NOT_SUPPORTED
        }
    }

    unsafe {
        core::ptr::write_unaligned(buf.as_mut_ptr() as *mut DummyGpuEscapePacket, pkt);
    }
    0
}

fn fill_info(adapter: &DummyAdapterState, pkt: &mut DummyGpuEscapePacket) {
    let cfg = adapter.config();
    pkt.vram_bytes = adapter.vram_bytes();
    pkt.shared_bytes = adapter.shared_bytes();
    pkt.vendor_id = cfg.vendor_id;
    pkt.device_id = cfg.device_id;
    pkt.engine_mask = adapter.engine_mask();
    pkt.engine_count = adapter.engine_count();
    pkt.adapter_name = cfg.adapter_name;
    pkt.telemetry = adapter.telemetry();
}

#[cfg(test)]
mod tests {
    use super::*;
    use dummygpu_shared::{decode_utf16_nul, encode_utf16_trunc, DummyGpuConfigRaw};

    fn as_bytes_mut(pkt: &mut DummyGpuEscapePacket) -> &mut [u8] {
        unsafe {
            core::slice::from_raw_parts_mut(
                pkt as *mut DummyGpuEscapePacket as *mut u8,
                size_of::<DummyGpuEscapePacket>(),
            )
        }
    }

    #[test]
    fn escape_get_set_reset_telemetry_roundtrip() {
        let mut cfg = DummyGpuConfigRaw::default();
        encode_utf16_trunc("RTX 9090 Dummy Edition", &mut cfg.adapter_name);
        cfg.vram_mb = 24576;
        let mut adapter = DummyAdapterState::from_config(cfg);

        // GET_INFO
        let mut pkt = DummyGpuEscapePacket::new(ESCAPE_OP_GET_INFO);
        assert_eq!(process_escape(&mut adapter, as_bytes_mut(&mut pkt)), 0);
        assert_eq!(decode_utf16_nul(&pkt.adapter_name), "RTX 9090 Dummy Edition");
        assert_eq!(pkt.vram_bytes, 24576u64 * 1024 * 1024);
        assert_eq!(pkt.telemetry.temperature_deci_c, 380);

        // SET_TELEMETRY
        let mut set_pkt = DummyGpuEscapePacket::new(ESCAPE_OP_SET_TELEMETRY);
        set_pkt.telemetry.temperature_deci_c = 725; // 72.5 C
        set_pkt.telemetry.fan_rpm = 2400;
        set_pkt.telemetry.power_tenth_pct = 850;
        assert_eq!(process_escape(&mut adapter, as_bytes_mut(&mut set_pkt)), 0);
        assert_eq!(adapter.telemetry().temperature_deci_c, 725);
        assert_eq!(adapter.telemetry().fan_rpm, 2400);

        // RESET_TELEMETRY
        let mut rst_pkt = DummyGpuEscapePacket::new(ESCAPE_OP_RESET_TELEMETRY);
        assert_eq!(process_escape(&mut adapter, as_bytes_mut(&mut rst_pkt)), 0);
        assert_eq!(rst_pkt.telemetry.temperature_deci_c, 380);
    }

    #[test]
    fn escape_rejects_bad_magic() {
        let mut adapter = DummyAdapterState::from_config(DummyGpuConfigRaw::default());
        let mut pkt = DummyGpuEscapePacket::new(ESCAPE_OP_PING);
        pkt.magic = 0xDEADBEEF;
        assert_ne!(process_escape(&mut adapter, as_bytes_mut(&mut pkt)), 0);
    }
}
