//! Linux kernel `AF_BLUETOOTH / BTPROTO_SCO` dual-mode audio pump:
//! - Primary: HFP 1.7 Wideband Speech (16kHz mSBC over `BT_VOICE_TRANSPARENT`) via BlueZ `libsbc`
//!   + `spandsp` ITU-T G.711 App I PLC, zero-resampling straight into 16kHz WebRTC APM.
//! - Fallback: Narrowband Speech (8kHz CVSD over `BT_VOICE_CVSD_16BIT`) transparently resampled
//!   to/from 16kHz via `WebRtcAudioResampler` for legacy handsets / 400 / landline calls.
//!
//! Uses `BT_DEFER_SETUP` on the listening SCO socket so incoming connections from the phone
//! adopt the exact `+BCS` negotiated voice setting (`mSBC` or `CVSD`) before sending HCI
//! `Accept_Synchronous_Connection_Request`.

use std::collections::VecDeque;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::audio_dsp::WebRtcAudioResampler;
use crate::driver::msbc::{MsbcCodec, MSBC_FRAME_SAMPLES, MSBC_H2_PACKET_BYTES};
use crate::driver::{HFP_CODEC_CVSD, HFP_CODEC_MSBC};

const AF_BLUETOOTH_C: libc::c_int = 31;
const BTPROTO_SCO_C: libc::c_int = 2;
const SOL_BLUETOOTH_C: libc::c_int = 274;
const BT_DEFER_SETUP_C: libc::c_int = 7;
const BT_VOICE_C: libc::c_int = 11;
const BT_VOICE_TRANSPARENT: u16 = 0x0003;
const BT_VOICE_CVSD_16BIT: u16 = 0x0060;
const SOL_SCO_C: libc::c_int = 17;
const SCO_OPTIONS_C: libc::c_int = 1;

const UPLINK_CHUNK_16K_SAMPLES: usize = 320; // 20ms @ 16kHz mono

#[repr(C)]
#[derive(Clone, Copy)]
struct SockAddrSco {
    sco_family: libc::sa_family_t,
    sco_bdaddr: [u8; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ScoOptions {
    mtu: u16,
}

/// Converts `"8C:B8:7E:16:81:30"` into Linux BlueZ little-endian `bdaddr_t` (`[0x30, 0x81, ...]`).
pub fn parse_bdaddr_le(mac: &str) -> Result<[u8; 6], String> {
    let parts: Vec<&str> = mac.trim().split(':').collect();
    if parts.len() != 6 {
        return Err(format!("invalid Bluetooth MAC address: {}", mac));
    }
    let mut out = [0u8; 6];
    for (i, hex_part) in parts.iter().enumerate() {
        let byte = u8::from_str_radix(hex_part, 16)
            .map_err(|_| format!("invalid hex octet in MAC: {}", mac))?;
        out[5 - i] = byte;
    }
    Ok(out)
}

fn voice_setting_for_codec(codec: u8) -> u16 {
    if codec == HFP_CODEC_MSBC {
        BT_VOICE_TRANSPARENT
    } else {
        BT_VOICE_CVSD_16BIT
    }
}

fn codec_label(codec: u8) -> &'static str {
    if codec == HFP_CODEC_MSBC {
        "mSBC-16kHz"
    } else {
        "CVSD-8kHz"
    }
}

fn create_sco_listen_socket(local_bdaddr: [u8; 6]) -> Result<RawFd, String> {
    unsafe {
        let fd = libc::socket(
            AF_BLUETOOTH_C,
            libc::SOCK_SEQPACKET | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            BTPROTO_SCO_C,
        );
        if fd < 0 {
            return Err(format!(
                "SCO listen socket() failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        // Enable BT_DEFER_SETUP so accepted SCO fds can select BT_VOICE_TRANSPARENT (mSBC) or
        // BT_VOICE_CVSD_16BIT dynamically based on the latest RFCOMM +BCS negotiation.
        let defer: u32 = 1;
        let _ = libc::setsockopt(
            fd,
            SOL_BLUETOOTH_C,
            BT_DEFER_SETUP_C,
            (&defer as *const u32).cast(),
            std::mem::size_of::<u32>() as libc::socklen_t,
        );
        let addr = SockAddrSco {
            sco_family: AF_BLUETOOTH_C as libc::sa_family_t,
            sco_bdaddr: local_bdaddr,
        };
        if libc::bind(
            fd,
            (&addr as *const SockAddrSco).cast(),
            std::mem::size_of::<SockAddrSco>() as libc::socklen_t,
        ) < 0
        {
            let err = std::io::Error::last_os_error();
            libc::close(fd);
            return Err(format!("SCO bind() failed: {}", err));
        }
        if libc::listen(fd, 2) < 0 {
            let err = std::io::Error::last_os_error();
            libc::close(fd);
            return Err(format!("SCO listen() failed: {}", err));
        }
        Ok(fd)
    }
}

fn finalize_deferred_accept(fd: RawFd, codec: u8) {
    unsafe {
        let voice = voice_setting_for_codec(codec);
        let _ = libc::setsockopt(
            fd,
            SOL_BLUETOOTH_C,
            BT_VOICE_C,
            (&voice as *const u16).cast(),
            std::mem::size_of::<u16>() as libc::socklen_t,
        );
        // Trigger kernel HCI Accept_Synchronous_Connection_Request for BT_DEFER_SETUP.
        let mut dummy = [0u8; 1];
        let _ = libc::recv(fd, dummy.as_mut_ptr().cast(), 1, libc::MSG_DONTWAIT);
    }
}

fn try_connect_sco(local_bdaddr: [u8; 6], remote_bdaddr: [u8; 6], codec: u8) -> Option<RawFd> {
    unsafe {
        let fd = libc::socket(
            AF_BLUETOOTH_C,
            libc::SOCK_SEQPACKET | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            BTPROTO_SCO_C,
        );
        if fd < 0 {
            return None;
        }
        let voice = voice_setting_for_codec(codec);
        let _ = libc::setsockopt(
            fd,
            SOL_BLUETOOTH_C,
            BT_VOICE_C,
            (&voice as *const u16).cast(),
            std::mem::size_of::<u16>() as libc::socklen_t,
        );
        let local = SockAddrSco {
            sco_family: AF_BLUETOOTH_C as libc::sa_family_t,
            sco_bdaddr: local_bdaddr,
        };
        if libc::bind(
            fd,
            (&local as *const SockAddrSco).cast(),
            std::mem::size_of::<SockAddrSco>() as libc::socklen_t,
        ) < 0
        {
            libc::close(fd);
            return None;
        }
        let remote = SockAddrSco {
            sco_family: AF_BLUETOOTH_C as libc::sa_family_t,
            sco_bdaddr: remote_bdaddr,
        };
        let rc = libc::connect(
            fd,
            (&remote as *const SockAddrSco).cast(),
            std::mem::size_of::<SockAddrSco>() as libc::socklen_t,
        );
        if rc == 0 {
            return Some(fd);
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINPROGRESS) {
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLOUT,
                revents: 0,
            };
            let prc = libc::poll(&mut pfd, 1, 900);
            if prc > 0 && (pfd.revents & (libc::POLLERR | libc::POLLHUP)) == 0 {
                let mut so_err: libc::c_int = 0;
                let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
                if libc::getsockopt(
                    fd,
                    libc::SOL_SOCKET,
                    libc::SO_ERROR,
                    (&mut so_err as *mut libc::c_int).cast(),
                    &mut len,
                ) == 0
                    && so_err == 0
                {
                    return Some(fd);
                }
            }
        }
        libc::close(fd);
        None
    }
}

fn query_sco_mtu_bytes(fd: RawFd, codec: u8) -> usize {
    let fallback = if codec == HFP_CODEC_MSBC {
        MSBC_H2_PACKET_BYTES
    } else {
        48
    };
    unsafe {
        let mut opt = ScoOptions::default();
        let mut len = std::mem::size_of::<ScoOptions>() as libc::socklen_t;
        if libc::getsockopt(
            fd,
            SOL_SCO_C,
            SCO_OPTIONS_C,
            (&mut opt as *mut ScoOptions).cast(),
            &mut len,
        ) == 0
            && opt.mtu >= 24
        {
            let even = (opt.mtu as usize) & !1usize;
            even.clamp(24, 240)
        } else {
            fallback
        }
    }
}

fn encode_pending_msbc_tx(
    msbc: &mut Option<MsbcCodec>,
    tx_pcm_16k: &mut VecDeque<i16>,
    tx_ring_bytes: &mut VecDeque<u8>,
) {
    let Some(codec) = msbc.as_mut() else {
        return;
    };
    let mut frame = [0i16; MSBC_FRAME_SAMPLES];
    while tx_pcm_16k.len() >= MSBC_FRAME_SAMPLES {
        for dst in frame.iter_mut() {
            *dst = tx_pcm_16k.pop_front().unwrap_or(0);
        }
        if let Ok(pkt) = codec.encode_h2_packet(&frame) {
            tx_ring_bytes.extend(pkt);
        }
    }
}

/// Spawns the per-call SCO duplex audio pump thread (16kHz PCM on the bridge side,
/// automatically speaking native 16kHz mSBC or 8kHz CVSD over Bluetooth SCO).
#[allow(clippy::too_many_arguments)]
pub fn spawn_sco_call_pump(
    local_bdaddr: [u8; 6],
    remote_bdaddr: [u8; 6],
    negotiated_codec: Arc<AtomicU8>,
    at_cmd_tx: mpsc::Sender<String>,
    call_active_flag: Arc<AtomicBool>,
    takeover_released: Arc<AtomicBool>,
    rx_to_bridge_16k: mpsc::Sender<Vec<i16>>,
    mut tx_from_bridge_16k: mpsc::Receiver<Vec<i16>>,
    cancel: CancellationToken,
) -> Result<(), String> {
    let listen_fd = create_sco_listen_socket(local_bdaddr)?;

    std::thread::Builder::new()
        .name("pstn-sco-pump".to_string())
        .spawn(move || {
            let mut msbc = match MsbcCodec::new() {
                Ok(c) => Some(c),
                Err(err) => {
                    eprintln!("[pstn-bridge] WARN: MsbcCodec init failed ({err}); CVSD only");
                    None
                }
            };
            let mut cvsd_rx_resampler = WebRtcAudioResampler::new();
            let mut cvsd_tx_resampler = WebRtcAudioResampler::new();
            let mut cvsd_rx_8k_tmp: Vec<i16> = Vec::with_capacity(160);
            let mut cvsd_rx_16k_tmp: Vec<i16> = Vec::with_capacity(320);
            let mut cvsd_tx_8k_tmp: Vec<i16> = Vec::with_capacity(160);

            let mut conn_fd: Option<RawFd> = None;
            let mut active_codec: u8 = HFP_CODEC_CVSD;
            let mut sco_mtu: usize = 48;
            let mut tx_pcm_16k: VecDeque<i16> = VecDeque::with_capacity(9600);
            let mut tx_ring_bytes: VecDeque<u8> = VecDeque::with_capacity(9600);
            let mut rx_accum_16k: Vec<i16> = Vec::with_capacity(640);
            let mut last_bcc_attempt = Instant::now() - Duration::from_secs(5);
            let mut bcc_attempts: u8 = 0;
            let mut was_takeover = false;
            let mut last_silence_tick = Instant::now();
            let mut read_buf = [0u8; 512];

            while !cancel.is_cancelled() {
                // Drain outgoing 16kHz PCM frames arriving from LiveKit downlink mixer.
                while let Ok(samples_16k) = tx_from_bridge_16k.try_recv() {
                    if takeover_released.load(Ordering::Relaxed) {
                        tx_pcm_16k.clear();
                        tx_ring_bytes.clear();
                        continue;
                    }
                    if active_codec == HFP_CODEC_MSBC && msbc.is_some() {
                        // Bound queued 16kHz audio to ~600ms (9600 samples) so initial TTS bursts
                        // are never head-truncated while keeping runaway latency capped.
                        if tx_pcm_16k.len() > 9600 {
                            let drop_n = tx_pcm_16k.len() - 4800;
                            tx_pcm_16k.drain(..drop_n);
                        }
                        tx_pcm_16k.extend(samples_16k);
                        encode_pending_msbc_tx(&mut msbc, &mut tx_pcm_16k, &mut tx_ring_bytes);
                        if tx_ring_bytes.len() > MSBC_H2_PACKET_BYTES * 80 {
                            let drop_pkts = (tx_ring_bytes.len() / MSBC_H2_PACKET_BYTES) - 40;
                            tx_ring_bytes.drain(..drop_pkts * MSBC_H2_PACKET_BYTES);
                        }
                    } else {
                        // CVSD fallback: resample 16kHz -> 8kHz s16le bytes (~600ms cap = 9600B).
                        cvsd_tx_resampler.resample_mono(
                            &samples_16k,
                            16_000,
                            8_000,
                            &mut cvsd_tx_8k_tmp,
                        );
                        if tx_ring_bytes.len() > 9600 {
                            let drop_n = (tx_ring_bytes.len() - 4800) & !1usize;
                            tx_ring_bytes.drain(..drop_n);
                        }
                        for &s in &cvsd_tx_8k_tmp {
                            let b = s.to_le_bytes();
                            tx_ring_bytes.push_back(b[0]);
                            tx_ring_bytes.push_back(b[1]);
                        }
                    }
                }

                // If user tapped "我来接管" on the phone, immediately release SCO back to handset.
                if takeover_released.load(Ordering::Relaxed) {
                    if let Some(fd) = conn_fd.take() {
                        eprintln!(
                            "[pstn-bridge] releasing Bluetooth SCO ({}) to Android handset (human takeover)",
                            codec_label(active_codec)
                        );
                        unsafe {
                            libc::close(fd);
                        }
                    }
                    if let Some(ref mut c) = msbc {
                        c.reset();
                    }
                    tx_pcm_16k.clear();
                    tx_ring_bytes.clear();
                    rx_accum_16k.clear();
                    was_takeover = true;
                    bcc_attempts = 0;
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }

                // Accept incoming SCO connection initiated by Android AG, or request AG to
                // re-establish eSCO cleanly via AT+BCC when returning from human takeover.
                if conn_fd.is_none() {
                    unsafe {
                        let mut peer = SockAddrSco {
                            sco_family: 0,
                            sco_bdaddr: [0; 6],
                        };
                        let mut plen = std::mem::size_of::<SockAddrSco>() as libc::socklen_t;
                        let afd = libc::accept4(
                            listen_fd,
                            (&mut peer as *mut SockAddrSco).cast(),
                            &mut plen,
                            libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                        );
                        if afd >= 0 {
                            let desired = negotiated_codec.load(Ordering::Relaxed);
                            let use_codec = if desired == HFP_CODEC_MSBC && msbc.is_some() {
                                HFP_CODEC_MSBC
                            } else {
                                HFP_CODEC_CVSD
                            };
                            finalize_deferred_accept(afd, use_codec);
                            active_codec = use_codec;
                            sco_mtu = query_sco_mtu_bytes(afd, active_codec);
                            if let Some(ref mut c) = msbc {
                                c.reset();
                            }
                            tx_pcm_16k.clear();
                            tx_ring_bytes.clear();
                            rx_accum_16k.clear();
                            was_takeover = false;
                            bcc_attempts = 0;
                            eprintln!(
                                "[pstn-bridge] accepted Bluetooth SCO audio link (codec={} mtu={}B)",
                                codec_label(active_codec),
                                sco_mtu
                            );
                            conn_fd = Some(afd);
                        }
                    }
                    if conn_fd.is_none() && call_active_flag.load(Ordering::Relaxed) {
                        let should_request_bcc =
                            was_takeover || last_bcc_attempt.elapsed() >= Duration::from_millis(1500);
                        if should_request_bcc && bcc_attempts < 4 {
                            was_takeover = false;
                            last_bcc_attempt = Instant::now();
                            bcc_attempts = bcc_attempts.saturating_add(1);
                            // HFP 1.7 §4.11.3: HF MUST ask AG via AT+BCC so AG runs +BCS codec
                            // negotiation and initiates eSCO (accepted cleanly above via
                            // BT_DEFER_SETUP). Never HF-initiate mSBC SCO directly without +BCS
                            // or Android treats compressed mSBC frames as CVSD PCM (loud static).
                            eprintln!(
                                "[pstn-bridge] requesting AG to establish SCO via AT+BCC (attempt={})",
                                bcc_attempts
                            );
                            let _ = at_cmd_tx.try_send("AT+BCC\r".to_string());
                        } else if bcc_attempts >= 2
                            && last_bcc_attempt.elapsed() >= Duration::from_millis(1500)
                        {
                            // Last-resort outbound fallback ONLY for narrowband CVSD (never mSBC).
                            let desired = negotiated_codec.load(Ordering::Relaxed);
                            if desired == HFP_CODEC_CVSD {
                                last_bcc_attempt = Instant::now();
                                if let Some(cfd) =
                                    try_connect_sco(local_bdaddr, remote_bdaddr, HFP_CODEC_CVSD)
                                {
                                    active_codec = HFP_CODEC_CVSD;
                                    sco_mtu = query_sco_mtu_bytes(cfd, active_codec);
                                    tx_pcm_16k.clear();
                                    tx_ring_bytes.clear();
                                    rx_accum_16k.clear();
                                    bcc_attempts = 0;
                                    eprintln!(
                                        "[pstn-bridge] connected outbound Bluetooth SCO fallback (codec=CVSD-8kHz mtu={}B)",
                                        sco_mtu
                                    );
                                    conn_fd = Some(cfd);
                                }
                            }
                        }
                    }
                    if conn_fd.is_none() {
                        if last_silence_tick.elapsed() >= Duration::from_millis(20) {
                            last_silence_tick = Instant::now();
                            let _ = rx_to_bridge_16k.try_send(vec![0i16; UPLINK_CHUNK_16K_SAMPLES]);
                        }
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                }

                let Some(fd) = conn_fd else {
                    continue;
                };
                let mut pfd = libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let prc = unsafe { libc::poll(&mut pfd, 1, 15) };
                if prc <= 0 {
                    continue;
                }
                if (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                    if active_codec == HFP_CODEC_MSBC {
                        if let Some(ref c) = msbc {
                            eprintln!(
                                "[pstn-bridge] Bluetooth SCO ({}) closed (decoded={} plc={})",
                                codec_label(active_codec),
                                c.decoded_frames,
                                c.plc_frames
                            );
                        }
                    } else {
                        eprintln!(
                            "[pstn-bridge] Bluetooth SCO ({}) closed by remote handset",
                            codec_label(active_codec)
                        );
                    }
                    unsafe {
                        libc::close(fd);
                    }
                    conn_fd = None;
                    last_bcc_attempt = Instant::now();
                    continue;
                }

                let n = unsafe { libc::recv(fd, read_buf.as_mut_ptr().cast(), read_buf.len(), 0) };
                if n <= 0 {
                    let err = std::io::Error::last_os_error();
                    if err.raw_os_error() != Some(libc::EAGAIN) {
                        unsafe {
                            libc::close(fd);
                        }
                        conn_fd = None;
                    }
                    continue;
                }

                let n_bytes = n as usize;
                if active_codec == HFP_CODEC_MSBC {
                    if let Some(ref mut codec) = msbc {
                        codec.push_rx_bytes(&read_buf[..n_bytes], &mut rx_accum_16k);
                    }
                    // Ensure at least one encoded silence H2 packet is ready if downlink is idle.
                    let tx_len = n_bytes.min(sco_mtu).max(24);
                    if tx_ring_bytes.len() < tx_len {
                        let silence = [0i16; MSBC_FRAME_SAMPLES];
                        if let Some(ref mut codec) = msbc {
                            if let Ok(pkt) = codec.encode_h2_packet(&silence) {
                                tx_ring_bytes.extend(pkt);
                            }
                        }
                    }
                    let mut out_pkt = vec![0u8; tx_len];
                    for dst in out_pkt.iter_mut() {
                        *dst = tx_ring_bytes.pop_front().unwrap_or(0);
                    }
                    unsafe {
                        let _ = libc::send(
                            fd,
                            out_pkt.as_ptr().cast(),
                            out_pkt.len(),
                            libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                        );
                    }
                } else {
                    let n_even = n_bytes & !1usize;
                    cvsd_rx_8k_tmp.clear();
                    for chunk in read_buf[..n_even].chunks_exact(2) {
                        cvsd_rx_8k_tmp.push(i16::from_le_bytes([chunk[0], chunk[1]]));
                    }
                    cvsd_rx_resampler.resample_mono(
                        &cvsd_rx_8k_tmp,
                        8_000,
                        16_000,
                        &mut cvsd_rx_16k_tmp,
                    );
                    rx_accum_16k.extend_from_slice(&cvsd_rx_16k_tmp);

                    // Clock-locked CVSD TX.
                    let tx_len = n_even.min(sco_mtu).max(24) & !1usize;
                    let mut out_pkt = vec![0u8; tx_len];
                    for dst in out_pkt.iter_mut() {
                        *dst = tx_ring_bytes.pop_front().unwrap_or(0);
                    }
                    unsafe {
                        let _ = libc::send(
                            fd,
                            out_pkt.as_ptr().cast(),
                            out_pkt.len(),
                            libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                        );
                    }
                }

                while rx_accum_16k.len() >= UPLINK_CHUNK_16K_SAMPLES {
                    let frame: Vec<i16> = rx_accum_16k.drain(..UPLINK_CHUNK_16K_SAMPLES).collect();
                    let _ = rx_to_bridge_16k.try_send(frame);
                }
            }

            if let Some(fd) = conn_fd.take() {
                unsafe {
                    libc::close(fd);
                }
            }
            unsafe {
                libc::close(listen_fd);
            }
        })
        .map_err(|e| format!("failed to spawn pstn-sco-pump thread: {}", e))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bdaddr_in_bluez_little_endian_order() {
        assert_eq!(
            parse_bdaddr_le("8C:B8:7E:16:81:30").unwrap(),
            [0x30, 0x81, 0x16, 0x7E, 0xB8, 0x8C]
        );
        assert!(parse_bdaddr_le("bad-mac").is_err());
    }

    #[test]
    fn maps_hfp_codecs_to_bluez_voice_settings() {
        assert_eq!(voice_setting_for_codec(HFP_CODEC_MSBC), BT_VOICE_TRANSPARENT);
        assert_eq!(voice_setting_for_codec(HFP_CODEC_CVSD), BT_VOICE_CVSD_16BIT);
    }
}
