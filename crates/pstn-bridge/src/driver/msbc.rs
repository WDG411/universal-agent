//! Bluetooth HFP 1.7 Wideband Speech (16kHz mSBC) H2 framing + BlueZ `libsbc` + `spandsp` PLC.
//!
//! Frame geometry per Bluetooth HFP 1.7 Section 5.7.2:
//! - 120 samples @ 16kHz mono (7.5ms) <-> 57-byte mSBC frame (syncword `0xAD`)
//! - Wrapped in a 60-byte H2 packet: `[0x01, H2_SN, <57-byte mSBC>, 0x00]`
//! - `H2_SN` cycles through `[0x08, 0x38, 0xC8, 0xF8]`
//!
//! On lost/corrupted eSCO packets or H2 sequence gaps, invokes `spandsp` ITU-T G.711 App I PLC
//! (`plc_fillin`) to synthesize smooth waveform-extrapolated concealment instead of hard silence.

use std::ffi::c_void;

pub const MSBC_SAMPLE_RATE_HZ: u32 = 16_000;
pub const MSBC_FRAME_SAMPLES: usize = 120; // 7.5ms @ 16kHz mono
pub const MSBC_ENCODED_BYTES: usize = 57;
pub const MSBC_H2_PACKET_BYTES: usize = 60;
pub const MSBC_SYNC_BYTE: u8 = 0xAD;
pub const H2_SYNC_BYTE: u8 = 0x01;
pub const H2_SEQ_TABLE: [u8; 4] = [0x08, 0x38, 0xC8, 0xF8];

#[cfg(target_os = "linux")]
extern "C" {
    fn pstn_msbc_create() -> *mut c_void;
    fn pstn_msbc_destroy(handle: *mut c_void);
    fn pstn_msbc_reset(handle: *mut c_void) -> libc::c_int;
    fn pstn_msbc_encode(
        handle: *mut c_void,
        pcm120: *const i16,
        out57: *mut u8,
    ) -> libc::c_int;
    fn pstn_msbc_decode(
        handle: *mut c_void,
        in57: *const u8,
        in_len: libc::c_int,
        pcm120: *mut i16,
    ) -> libc::c_int;
    fn pstn_msbc_plc_fillin(handle: *mut c_void, pcm120: *mut i16) -> libc::c_int;
}

/// Safe RAII wrapper around `libsbc` mSBC encoder/decoder + `spandsp` PLC state.
pub struct MsbcCodec {
    #[cfg(target_os = "linux")]
    handle: *mut c_void,
    tx_seq_idx: usize,
    rx_expected_seq: Option<usize>,
    rx_buf: Vec<u8>,
    pub decoded_frames: u64,
    pub plc_frames: u64,
}

// `MsbcCodec` owns an exclusive C handle with no shared global mutable state.
unsafe impl Send for MsbcCodec {}

impl MsbcCodec {
    pub fn new() -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        {
            let handle = unsafe { pstn_msbc_create() };
            if handle.is_null() {
                return Err("pstn_msbc_create() returned NULL (libsbc/spandsp init failed)".to_string());
            }
            Ok(Self {
                handle,
                tx_seq_idx: 0,
                rx_expected_seq: None,
                rx_buf: Vec::with_capacity(MSBC_H2_PACKET_BYTES * 4),
                decoded_frames: 0,
                plc_frames: 0,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err("mSBC codec is only supported on Linux".to_string())
        }
    }

    pub fn reset(&mut self) {
        #[cfg(target_os = "linux")]
        unsafe {
            let _ = pstn_msbc_reset(self.handle);
        }
        self.tx_seq_idx = 0;
        self.rx_expected_seq = None;
        self.rx_buf.clear();
    }

    /// Encodes 120 samples (7.5ms @ 16kHz) into a 60-byte H2-framed mSBC packet.
    pub fn encode_h2_packet(&mut self, pcm120: &[i16]) -> Result<[u8; MSBC_H2_PACKET_BYTES], String> {
        if pcm120.len() != MSBC_FRAME_SAMPLES {
            return Err(format!(
                "mSBC encode expects {MSBC_FRAME_SAMPLES} samples, got {}",
                pcm120.len()
            ));
        }
        let mut pkt = [0u8; MSBC_H2_PACKET_BYTES];
        pkt[0] = H2_SYNC_BYTE;
        pkt[1] = H2_SEQ_TABLE[self.tx_seq_idx & 3];
        self.tx_seq_idx = (self.tx_seq_idx + 1) & 3;
        pkt[MSBC_H2_PACKET_BYTES - 1] = 0x00;

        #[cfg(target_os = "linux")]
        {
            let rc = unsafe {
                pstn_msbc_encode(self.handle, pcm120.as_ptr(), pkt[2..2 + MSBC_ENCODED_BYTES].as_mut_ptr())
            };
            if rc != MSBC_ENCODED_BYTES as libc::c_int {
                return Err(format!("pstn_msbc_encode failed (rc={rc})"));
            }
            Ok(pkt)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err("mSBC encode is only supported on Linux".to_string())
        }
    }

    /// Synthesizes 120 samples (7.5ms @ 16kHz) using `spandsp` PLC when an eSCO frame is lost.
    pub fn conceal_lost_frame(&mut self, out_pcm_16k: &mut Vec<i16>) {
        let mut frame = [0i16; MSBC_FRAME_SAMPLES];
        #[cfg(target_os = "linux")]
        unsafe {
            let _ = pstn_msbc_plc_fillin(self.handle, frame.as_mut_ptr());
        }
        self.plc_frames = self.plc_frames.saturating_add(1);
        out_pcm_16k.extend_from_slice(&frame);
    }

    /// Feeds raw bytes received from a `BT_VOICE_TRANSPARENT` SCO socket and appends decoded
    /// 16kHz mono PCM frames (or `spandsp` PLC concealment frames on loss/corruption) into `out`.
    pub fn push_rx_bytes(&mut self, raw: &[u8], out_pcm_16k: &mut Vec<i16>) {
        if raw.is_empty() {
            return;
        }
        // Linux HCI delivers an all-zero payload when an eSCO packet was lost over the air.
        if raw.len() == MSBC_H2_PACKET_BYTES && raw.iter().all(|&b| b == 0) {
            if let Some(exp) = self.rx_expected_seq {
                self.rx_expected_seq = Some((exp + 1) & 3);
            }
            self.conceal_lost_frame(out_pcm_16k);
            return;
        }

        self.rx_buf.extend_from_slice(raw);
        if self.rx_buf.len() > MSBC_H2_PACKET_BYTES * 8 {
            let drop_n = self.rx_buf.len() - MSBC_H2_PACKET_BYTES * 2;
            self.rx_buf.drain(..drop_n);
        }

        loop {
            if self.rx_buf.len() < MSBC_H2_PACKET_BYTES {
                break;
            }
            let Some(sync_pos) = find_h2_sync(&self.rx_buf) else {
                // Keep last 2 bytes in case a header spans the chunk boundary.
                let keep = self.rx_buf.len().saturating_sub(2);
                if keep > 0 {
                    self.rx_buf.drain(..keep);
                }
                break;
            };
            if sync_pos > 0 {
                self.rx_buf.drain(..sync_pos);
            }
            if self.rx_buf.len() < MSBC_H2_PACKET_BYTES {
                break;
            }

            let seq_idx = h2_seq_index(self.rx_buf[1]).unwrap_or(0);
            if let Some(expected) = self.rx_expected_seq {
                let missed = (seq_idx + 4 - expected) & 3;
                if missed > 0 && missed <= 2 {
                    for _ in 0..missed {
                        self.conceal_lost_frame(out_pcm_16k);
                    }
                }
            }
            self.rx_expected_seq = Some((seq_idx + 1) & 3);

            let mut frame_bytes = [0u8; MSBC_ENCODED_BYTES];
            frame_bytes.copy_from_slice(&self.rx_buf[2..2 + MSBC_ENCODED_BYTES]);
            self.rx_buf.drain(..MSBC_H2_PACKET_BYTES);

            let mut decoded = [0i16; MSBC_FRAME_SAMPLES];
            let ok = self.decode_frame_inner(&frame_bytes, &mut decoded);

            if ok {
                self.decoded_frames = self.decoded_frames.saturating_add(1);
                out_pcm_16k.extend_from_slice(&decoded);
            } else {
                self.conceal_lost_frame(out_pcm_16k);
            }
        }
    }

    fn decode_frame_inner(&mut self, in57: &[u8], out120: &mut [i16; MSBC_FRAME_SAMPLES]) -> bool {
        #[cfg(target_os = "linux")]
        {
            let rc = unsafe {
                pstn_msbc_decode(
                    self.handle,
                    in57.as_ptr(),
                    in57.len() as libc::c_int,
                    out120.as_mut_ptr(),
                )
            };
            rc == MSBC_FRAME_SAMPLES as libc::c_int
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (in57, out120);
            false
        }
    }
}

impl Drop for MsbcCodec {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        if !self.handle.is_null() {
            unsafe {
                pstn_msbc_destroy(self.handle);
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

pub fn h2_seq_index(byte: u8) -> Option<usize> {
    match byte {
        0x08 => Some(0),
        0x38 => Some(1),
        0xC8 => Some(2),
        0xF8 => Some(3),
        _ => None,
    }
}

fn find_h2_sync(buf: &[u8]) -> Option<usize> {
    if buf.len() < 3 {
        return None;
    }
    for i in 0..=buf.len() - 3 {
        if buf[i] == H2_SYNC_BYTE && h2_seq_index(buf[i + 1]).is_some() && buf[i + 2] == MSBC_SYNC_BYTE
        {
            return Some(i);
        }
    }
    None
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn sine_wave_16k(freq_hz: f32, total_samples: usize) -> Vec<i16> {
        (0..total_samples)
            .map(|i| {
                let t = i as f32 / MSBC_SAMPLE_RATE_HZ as f32;
                ((2.0 * std::f32::consts::PI * freq_hz * t).sin() * 12_000.0) as i16
            })
            .collect()
    }

    #[test]
    fn msbc_roundtrip_and_spandsp_plc_concealment() {
        let mut enc = MsbcCodec::new().expect("create encoder");
        let mut dec = MsbcCodec::new().expect("create decoder");

        let input = sine_wave_16k(440.0, MSBC_FRAME_SAMPLES * 10);
        let mut rx_pcm = Vec::new();
        let mut encoded_pkts = Vec::new();

        for chunk in input.chunks_exact(MSBC_FRAME_SAMPLES) {
            let pkt = enc.encode_h2_packet(chunk).expect("encode mSBC frame");
            assert_eq!(pkt[0], H2_SYNC_BYTE);
            assert!(h2_seq_index(pkt[1]).is_some());
            assert_eq!(pkt[2], MSBC_SYNC_BYTE);
            encoded_pkts.push(pkt);
        }

        // Feed frames 0..4 normally, drop frame 5 (simulate air loss), feed frames 6..9
        // split across odd chunk boundaries (48B + 12B) to verify H2 stream reassembly.
        for (idx, pkt) in encoded_pkts.iter().enumerate() {
            if idx == 5 {
                continue; // dropped over the air -> should trigger 1 PLC frame on frame 6
            }
            if idx >= 6 {
                dec.push_rx_bytes(&pkt[..48], &mut rx_pcm);
                dec.push_rx_bytes(&pkt[48..], &mut rx_pcm);
            } else {
                dec.push_rx_bytes(pkt, &mut rx_pcm);
            }
        }

        assert_eq!(dec.decoded_frames, 9);
        assert_eq!(dec.plc_frames, 1);
        assert_eq!(rx_pcm.len(), MSBC_FRAME_SAMPLES * 10);

        // Verify the concealed frame (idx 5) has real non-zero waveform energy from spandsp PLC.
        let plc_slice = &rx_pcm[5 * MSBC_FRAME_SAMPLES..6 * MSBC_FRAME_SAMPLES];
        let plc_peak = plc_slice.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        assert!(
            plc_peak > 500,
            "expected spandsp PLC to extrapolate non-zero waveform, got peak={plc_peak}"
        );

        // Verify all-zero 60B eSCO lost packet also triggers PLC cleanly.
        let prev_plc = dec.plc_frames;
        let mut zero_out = Vec::new();
        dec.push_rx_bytes(&[0u8; MSBC_H2_PACKET_BYTES], &mut zero_out);
        assert_eq!(dec.plc_frames, prev_plc + 1);
        assert_eq!(zero_out.len(), MSBC_FRAME_SAMPLES);
    }
}
