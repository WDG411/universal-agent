//! Linux kernel `AF_BLUETOOTH / BTPROTO_SCO` CVSD 16-bit 8kHz synchronous audio pump.
//!
//! Hardware-verified against Linux 6.12 (`SockAddrSco` 8-byte layout + `BT_VOICE_CVSD_16BIT`).
//! Clock-locks outbound TX packets to inbound RX packets at the controller's exact SCO `mtu`
//! so USB HCI isochronous queues never overflow or return `EMSGSIZE`.

use std::collections::VecDeque;
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const AF_BLUETOOTH_C: libc::c_int = 31;
const BTPROTO_SCO_C: libc::c_int = 2;
const SOL_BLUETOOTH_C: libc::c_int = 274;
const BT_VOICE_C: libc::c_int = 11;
const BT_VOICE_CVSD_16BIT: u16 = 0x0060;
const SOL_SCO_C: libc::c_int = 17;
const SCO_OPTIONS_C: libc::c_int = 1;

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
        let voice: u16 = BT_VOICE_CVSD_16BIT;
        let _ = libc::setsockopt(
            fd,
            SOL_BLUETOOTH_C,
            BT_VOICE_C,
            (&voice as *const u16).cast(),
            std::mem::size_of::<u16>() as libc::socklen_t,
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

fn try_connect_sco(local_bdaddr: [u8; 6], remote_bdaddr: [u8; 6]) -> Option<RawFd> {
    unsafe {
        let fd = libc::socket(
            AF_BLUETOOTH_C,
            libc::SOCK_SEQPACKET | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            BTPROTO_SCO_C,
        );
        if fd < 0 {
            return None;
        }
        let voice: u16 = BT_VOICE_CVSD_16BIT;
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

fn query_sco_mtu_bytes(fd: RawFd) -> usize {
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
            48
        }
    }
}

/// Spawns the per-call SCO duplex audio pump thread.
pub fn spawn_sco_call_pump(
    local_bdaddr: [u8; 6],
    remote_bdaddr: [u8; 6],
    call_active_flag: Arc<AtomicBool>,
    takeover_released: Arc<AtomicBool>,
    rx_to_bridge_8k: mpsc::Sender<Vec<i16>>,
    mut tx_from_bridge_8k: mpsc::Receiver<Vec<i16>>,
    cancel: CancellationToken,
) -> Result<(), String> {
    let listen_fd = create_sco_listen_socket(local_bdaddr)?;

    std::thread::Builder::new()
        .name("pstn-sco-pump".to_string())
        .spawn(move || {
            let mut conn_fd: Option<RawFd> = None;
            let mut sco_mtu: usize = 48;
            let mut tx_ring_bytes: VecDeque<u8> = VecDeque::with_capacity(6400);
            let mut rx_accum_8k: Vec<i16> = Vec::with_capacity(160);
            let mut last_connect_attempt = Instant::now() - Duration::from_secs(2);
            let mut last_silence_tick = Instant::now();
            let mut read_buf = [0u8; 512];

            while !cancel.is_cancelled() {
                // Drain outgoing 8kHz PCM frames arriving from LiveKit downlink mixer.
                while let Ok(samples) = tx_from_bridge_8k.try_recv() {
                    if takeover_released.load(Ordering::Relaxed) {
                        tx_ring_bytes.clear();
                        continue;
                    }
                    // Bound ring buffer to ~200ms (3200 bytes @ 8kHz s16le) to prevent latency buildup.
                    if tx_ring_bytes.len() > 3200 {
                        let drop_n = (tx_ring_bytes.len() - 1600) & !1usize;
                        tx_ring_bytes.drain(..drop_n);
                    }
                    for s in samples {
                        let b = s.to_le_bytes();
                        tx_ring_bytes.push_back(b[0]);
                        tx_ring_bytes.push_back(b[1]);
                    }
                }

                // If user tapped "我来接管" on the phone, immediately release SCO back to handset!
                if takeover_released.load(Ordering::Relaxed) {
                    if let Some(fd) = conn_fd.take() {
                        eprintln!("[pstn-bridge] releasing Bluetooth SCO to Android handset (human takeover)");
                        unsafe {
                            libc::close(fd);
                        }
                    }
                    tx_ring_bytes.clear();
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }

                // Accept incoming SCO connection initiated by Android AG, or connect proactively when call is active.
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
                            sco_mtu = query_sco_mtu_bytes(afd);
                            eprintln!("[pstn-bridge] accepted Bluetooth SCO audio link (mtu={}B)", sco_mtu);
                            conn_fd = Some(afd);
                        }
                    }
                    if conn_fd.is_none()
                        && call_active_flag.load(Ordering::Relaxed)
                        && last_connect_attempt.elapsed() >= Duration::from_millis(900)
                    {
                        last_connect_attempt = Instant::now();
                        if let Some(cfd) = try_connect_sco(local_bdaddr, remote_bdaddr) {
                            sco_mtu = query_sco_mtu_bytes(cfd);
                            eprintln!("[pstn-bridge] connected outbound Bluetooth SCO audio link (mtu={}B)", sco_mtu);
                            conn_fd = Some(cfd);
                        }
                    }
                    if conn_fd.is_none() {
                        if last_silence_tick.elapsed() >= Duration::from_millis(20) {
                            last_silence_tick = Instant::now();
                            let _ = rx_to_bridge_8k.try_send(vec![0i16; 160]);
                        }
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                }

                let fd = conn_fd.unwrap();
                let mut pfd = libc::pollfd {
                    fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let prc = unsafe { libc::poll(&mut pfd, 1, 15) };
                if prc < 0 {
                    continue;
                }
                if prc == 0 {
                    continue;
                }
                if (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                    eprintln!("[pstn-bridge] Bluetooth SCO link closed by remote handset");
                    unsafe {
                        libc::close(fd);
                    }
                    conn_fd = None;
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

                let n_even = (n as usize) & !1usize;
                for chunk in read_buf[..n_even].chunks_exact(2) {
                    rx_accum_8k.push(i16::from_le_bytes([chunk[0], chunk[1]]));
                }
                while rx_accum_8k.len() >= 160 {
                    let frame: Vec<i16> = rx_accum_8k.drain(..160).collect();
                    let _ = rx_to_bridge_8k.try_send(frame);
                }

                // Clock-locked TX: write back `tx_len` bytes (<= sco_mtu) per received packet.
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
}
