//! RFCOMM HFP 1.7 SLC session loop and BlueZ D-Bus property helpers for [`BluezHfpDriver`].

use std::collections::HashMap;
use std::os::fd::OwnedFd as StdOwnedFd;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::Connection;

use crate::driver::bluez_hfp::{ActiveRfcommSession, SharedBtState};
use crate::driver::hfp_at::{parse_bcs_codec, HfpCallTracker};
use crate::driver::{DriverEvent, HFP_CODEC_CVSD, HFP_CODEC_MSBC};

pub(crate) fn spawn_rfcomm_slc_session(
    state: Arc<Mutex<SharedBtState>>,
    device_path: String,
    device_address: String,
    device_name: String,
    std_fd: StdOwnedFd,
) {
    let std_file = unsafe {
        use std::os::fd::{FromRawFd, IntoRawFd};
        let raw = std_fd.into_raw_fd();
        let flags = libc::fcntl(raw, libc::F_GETFL);
        if flags >= 0 {
            libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
        std::fs::File::from_raw_fd(raw)
    };
    let Ok(afd) = AsyncFd::new(std_file) else {
        eprintln!("[pstn-bridge] failed to register RFCOMM fd with tokio AsyncFd");
        return;
    };

    let (at_cmd_tx, mut at_cmd_rx) = mpsc::channel::<String>(32);
    let negotiated_codec = Arc::new(AtomicU8::new(HFP_CODEC_CVSD));
    {
        let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
        g.rfcomm = Some(ActiveRfcommSession {
            device_path: device_path.clone(),
            device_address: device_address.clone(),
            device_name: device_name.clone(),
            slc_ready: false,
            negotiated_codec: negotiated_codec.clone(),
            at_cmd_tx,
        });
    }

    tokio::spawn(async move {
        let mut tracker = HfpCallTracker::default();
        let mut line_buf = Vec::<u8>::with_capacity(256);

        // AT+BRSF=671 enables:
        // - Bits 0..4 (31): baseline HF features
        // - Bit 7 (128): Codec Negotiation
        // - Bit 9 (512): eSCO S4 (and T2) Settings Supported (required by Android AG for 16kHz mSBC)
        // AT+BAC=1,2 advertises CVSD (1) + Wideband mSBC (2) to Android AG.
        let init_cmds = [
            "AT+BRSF=671\r",
            "AT+BAC=1,2\r",
            "AT+CIND=?\r",
            "AT+CIND?\r",
            "AT+CMER=3,0,0,1\r",
            "AT+CHLD=?\r",
            "AT+CMEE=1\r",
            "AT+CLIP=1\r",
            "AT+NREC=0\r",
        ];

        for cmd in init_cmds.iter() {
            if rfcomm_write_all(&afd, cmd.as_bytes()).await.is_err() {
                break;
            }
            let ok = read_until_ok_or_timeout(&afd, &mut line_buf, &mut tracker, &negotiated_codec, 1800).await;
            if *cmd == "AT+BAC=1,2\r" {
                eprintln!(
                    "[pstn-bridge] HFP AT+BAC=1,2 (CVSD+mSBC) -> {}",
                    if ok { "OK" } else { "FAILED_OR_TIMEOUT" }
                );
            }
            if *cmd == "AT+CMER=3,0,0,1\r" {
                if let Ok(mut g) = state.lock() {
                    if let Some(ref mut rf) = g.rfcomm {
                        if rf.device_path == device_path {
                            rf.slc_ready = true;
                        }
                    }
                    g.pair_deadline = None;
                }
                eprintln!(
                    "[pstn-bridge] HFP 1.7 SLC READY (CVSD+mSBC) with {} ({}) map={:?}",
                    device_name, device_address, tracker.map
                );
            }
        }

        let mut read_tmp = [0u8; 256];
        loop {
            tokio::select! {
                maybe_cmd = at_cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else { break; };
                    eprintln!("[pstn-bridge][hfp-at] TX ({}) -> {}", device_address, cmd.trim());
                    if rfcomm_write_all(&afd, cmd.as_bytes()).await.is_err() {
                        break;
                    }
                }
                res = rfcomm_read(&afd, &mut read_tmp) => {
                    let Ok(n) = res else { break; };
                    if n == 0 { break; }
                    for &b in &read_tmp[..n] {
                        if b == b'\r' || b == b'\n' {
                            if !line_buf.is_empty() {
                                let line = String::from_utf8_lossy(&line_buf).trim().to_string();
                                line_buf.clear();
                                if !line.is_empty() {
                                    if let Some(codec) = parse_bcs_codec(&line) {
                                        negotiated_codec.store(codec, Ordering::Relaxed);
                                        let label = if codec == HFP_CODEC_MSBC { "mSBC-16kHz" } else { "CVSD-8kHz" };
                                        eprintln!("[pstn-bridge] HFP codec selected by phone: +BCS:{} ({})", codec, label);
                                        let reply = format!("AT+BCS={}\r", codec);
                                        if rfcomm_write_all(&afd, reply.as_bytes()).await.is_err() {
                                            break;
                                        }
                                        continue;
                                    }
                                    eprintln!("[pstn-bridge][hfp-at] RX ({}) <- {}", device_address, line);
                                    handle_unsolicited_at_line(&state, &mut tracker, &line).await;
                                }
                            }
                        } else if line_buf.len() < 512 {
                            line_buf.push(b);
                        }
                    }
                }
            }
        }

        eprintln!("[pstn-bridge] RFCOMM session closed for {}", device_address);
        let ended_tx = {
            let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
            if g.rfcomm.as_ref().is_some_and(|r| r.device_path == device_path) {
                g.rfcomm = None;
            }
            g.active_call.take().map(|c| {
                c.sco_cancel.cancel();
                c.event_tx
            })
        };
        if let Some(tx) = ended_tx {
            let _ = tx
                .send(DriverEvent::Ended {
                    reason: "rfcomm_closed".to_string(),
                })
                .await;
        }
    });
}

async fn rfcomm_read(afd: &AsyncFd<std::fs::File>, buf: &mut [u8]) -> std::io::Result<usize> {
    use std::os::fd::AsRawFd;
    loop {
        let mut guard = afd.readable().await?;
        match guard.try_io(|inner| {
            let n = unsafe {
                libc::read(
                    inner.get_ref().as_raw_fd(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                )
            };
            if n < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(n as usize)
            }
        }) {
            Ok(res) => return res,
            Err(_would_block) => continue,
        }
    }
}

async fn rfcomm_write_all(afd: &AsyncFd<std::fs::File>, mut data: &[u8]) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    while !data.is_empty() {
        let mut guard = afd.writable().await?;
        match guard.try_io(|inner| {
            let n = unsafe {
                libc::write(
                    inner.get_ref().as_raw_fd(),
                    data.as_ptr().cast(),
                    data.len(),
                )
            };
            if n < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(n as usize)
            }
        }) {
            Ok(Ok(0)) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "RFCOMM write returned 0",
                ));
            }
            Ok(Ok(n)) => data = &data[n..],
            Ok(Err(e)) => return Err(e),
            Err(_would_block) => continue,
        }
    }
    Ok(())
}

async fn read_until_ok_or_timeout(
    afd: &AsyncFd<std::fs::File>,
    line_buf: &mut Vec<u8>,
    tracker: &mut HfpCallTracker,
    negotiated_codec: &Arc<AtomicU8>,
    timeout_ms: u64,
) -> bool {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut buf = [0u8; 128];
    while Instant::now() < deadline {
        let rem = deadline.saturating_duration_since(Instant::now());
        let Ok(Ok(n)) = tokio::time::timeout(rem, rfcomm_read(afd, &mut buf)).await else {
            return false;
        };
        if n == 0 {
            return false;
        }
        for &b in &buf[..n] {
            if b == b'\r' || b == b'\n' {
                if !line_buf.is_empty() {
                    let line = String::from_utf8_lossy(line_buf).trim().to_string();
                    line_buf.clear();
                    if line.starts_with("+BRSF:") {
                        eprintln!("[pstn-bridge] HFP AG features: {}", line);
                    } else if line.starts_with("+CIND:") {
                        tracker.apply_cind_test(&line);
                        tracker.apply_cind_read(&line);
                    } else if let Some(codec) = parse_bcs_codec(&line) {
                        negotiated_codec.store(codec, Ordering::Relaxed);
                        let label = if codec == HFP_CODEC_MSBC { "mSBC-16kHz" } else { "CVSD-8kHz" };
                        eprintln!("[pstn-bridge] HFP codec selected by phone (init): +BCS:{} ({})", codec, label);
                        let reply = format!("AT+BCS={}\r", codec);
                        let _ = rfcomm_write_all(afd, reply.as_bytes()).await;
                    }
                    if line == "OK" || line.starts_with("ERROR") || line.starts_with("+CME ERROR") {
                        return line == "OK";
                    }
                }
            } else if line_buf.len() < 512 {
                line_buf.push(b);
            }
        }
    }
    false
}

async fn handle_unsolicited_at_line(
    state: &Arc<Mutex<SharedBtState>>,
    tracker: &mut HfpCallTracker,
    line: &str,
) {
    let Some(ev) = tracker.apply_ciev(line) else {
        return;
    };
    eprintln!(
        "[pstn-bridge][hfp-at] event={:?} call_active={} callsetup={} callheld={}",
        ev, tracker.call_active, tracker.callsetup, tracker.callheld
    );
    let tx_opt = {
        let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
        match &ev {
            DriverEvent::Dialing => {
                if let Some(ref mut c) = g.active_call {
                    c.state = "dialing".to_string();
                    Some(c.event_tx.clone())
                } else {
                    None
                }
            }
            DriverEvent::Ringing => {
                if let Some(ref mut c) = g.active_call {
                    c.state = "ringing".to_string();
                    Some(c.event_tx.clone())
                } else {
                    None
                }
            }
            DriverEvent::Active => {
                if let Some(ref mut c) = g.active_call {
                    c.state = "active".to_string();
                    c.call_active_flag.store(true, Ordering::Relaxed);
                    Some(c.event_tx.clone())
                } else {
                    None
                }
            }
            DriverEvent::Ended { .. } | DriverEvent::Failed { .. } => {
                g.active_call.take().map(|c| {
                    c.sco_cancel.cancel();
                    c.event_tx
                })
            }
        }
    };
    if let Some(tx) = tx_opt {
        let _ = tx.send(ev).await;
    }
}

pub(crate) type ManagedObjects =
    HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

pub(crate) async fn list_bluez_objects(conn: &Connection) -> Result<ManagedObjects, String> {
    let reply = conn
        .call_method(
            Some("org.bluez"),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await
        .map_err(|e| format!("GetManagedObjects failed: {}", e))?;
    reply
        .body()
        .deserialize::<ManagedObjects>()
        .map_err(|e| format!("deserialize ManagedObjects failed: {}", e))
}

pub(crate) async fn set_dbus_property(
    conn: &Connection,
    path: &str,
    iface: &str,
    prop: &str,
    val: Value<'_>,
) -> Result<(), String> {
    conn.call_method(
        Some("org.bluez"),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &(iface, prop, val),
    )
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

pub(crate) async fn get_dbus_string_prop(
    conn: &Connection,
    path: &str,
    iface: &str,
    prop: &str,
) -> Option<String> {
    let reply = conn
        .call_method(
            Some("org.bluez"),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(iface, prop),
        )
        .await
        .ok()?;
    let val: OwnedValue = reply.body().deserialize().ok()?;
    String::try_from(val).ok()
}

pub(crate) async fn get_dbus_bool_prop(
    conn: &Connection,
    path: &str,
    iface: &str,
    prop: &str,
) -> Option<bool> {
    let reply = conn
        .call_method(
            Some("org.bluez"),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(iface, prop),
        )
        .await
        .ok()?;
    let val: OwnedValue = reply.body().deserialize().ok()?;
    bool::try_from(val).ok()
}

pub(crate) async fn query_device_identity(conn: &Connection, path: &str) -> Option<(String, String)> {
    let addr = get_dbus_string_prop(conn, path, "org.bluez.Device1", "Address").await?;
    let name = get_dbus_string_prop(conn, path, "org.bluez.Device1", "Name")
        .await
        .or(get_dbus_string_prop(conn, path, "org.bluez.Device1", "Alias").await)
        .unwrap_or_else(|| addr.clone());
    Some((addr, name))
}

pub(crate) fn prop_bool(map: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    map.get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| bool::try_from(v).ok())
}

pub(crate) fn prop_str(map: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| String::try_from(v).ok())
}

pub(crate) fn extract_mac_from_path(path: &str) -> String {
    path.rsplit("dev_")
        .next()
        .unwrap_or("")
        .replace('_', ":")
}
