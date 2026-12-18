//! Linux BlueZ 5 D-Bus `Profile1` (HFP-HF `0000111e-...`) + `Agent1` + `BTPROTO_SCO` driver.
//!
//! Enables zero-SSH phone pairing (60-second auto-confirm pairing window), advertises native
//! Hands-Free Unit capability (with HFP 1.7 Wide Band Speech SDP feature bit) so Android enables
//! "通话音频 (Phone calls)" with 16kHz mSBC, runs HFP 1.7 SLC negotiation over the BlueZ-delivered
//! RFCOMM file descriptor, and pumps bidirectional 16kHz mSBC (or 8kHz CVSD fallback) PCM over
//! `BTPROTO_SCO`.

use std::collections::HashMap;
use std::os::fd::OwnedFd as StdOwnedFd;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use zbus::zvariant::{ObjectPath, OwnedFd, OwnedValue, Value};
use zbus::{connection, interface, Connection};

use crate::driver::bluez_rfcomm::{
    extract_mac_from_path, get_dbus_bool_prop, get_dbus_string_prop, list_bluez_objects, prop_bool,
    prop_str, query_device_identity, set_dbus_property, spawn_rfcomm_slc_session,
};
use crate::driver::bluez_sco::{parse_bdaddr_le, spawn_sco_call_pump};
use crate::driver::{
    normalize_phone_number, CallMediaChannels, DriverEvent, DriverStatus, PairedBtDevice,
    PstnDriver,
};

const HFP_HF_UUID: &str = "0000111e-0000-1000-8000-00805f9b34fb";
const HFP_AG_UUID: &str = "0000111f-0000-1000-8000-00805f9b34fb";
const PROFILE_PATH: &str = "/com/agentreact/pstn/hfp_hf";
const AGENT_PATH: &str = "/com/agentreact/pstn/agent";
const ADAPTER_PATH: &str = "/org/bluez/hci0";

fn validate_dbus_object_path<'a>(raw: &'a str, label: &str) -> Result<ObjectPath<'a>, String> {
    ObjectPath::try_from(raw)
        .map_err(|e| format!("invalid BlueZ {} path {}: {}", label, raw, e))
}

pub(crate) struct ActiveRfcommSession {
    pub device_path: String,
    pub device_address: String,
    pub device_name: String,
    pub slc_ready: bool,
    pub negotiated_codec: Arc<AtomicU8>,
    pub at_cmd_tx: mpsc::Sender<String>,
}

pub(crate) struct ActiveCallContext {
    pub state: String,
    pub event_tx: mpsc::Sender<DriverEvent>,
    pub call_active_flag: Arc<AtomicBool>,
    pub takeover_released: Arc<AtomicBool>,
    pub sco_cancel: CancellationToken,
}

pub(crate) struct SharedBtState {
    pub adapter_address: String,
    pub adapter_alias: String,
    pub pair_deadline: Option<Instant>,
    pub rfcomm: Option<ActiveRfcommSession>,
    pub active_call: Option<ActiveCallContext>,
}

#[derive(Clone)]
pub struct BluezHfpDriver {
    conn: Connection,
    state: Arc<Mutex<SharedBtState>>,
}

struct HfpProfileServer {
    conn: Connection,
    state: Arc<Mutex<SharedBtState>>,
}

#[interface(name = "org.bluez.Profile1")]
impl HfpProfileServer {
    async fn release(&mut self) {
        eprintln!("[pstn-bridge] BlueZ Profile1 released");
    }

    async fn new_connection(
        &mut self,
        device: ObjectPath<'_>,
        fd: OwnedFd,
        _fd_properties: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<()> {
        let dev_path = device.as_str().to_string();
        let std_fd: StdOwnedFd = fd.into();
        let (addr, name) = query_device_identity(&self.conn, &dev_path)
            .await
            .unwrap_or_else(|| (extract_mac_from_path(&dev_path), "Android Phone".to_string()));
        eprintln!(
            "[pstn-bridge] BlueZ HFP-HF NewConnection from {} ({}) path={}",
            name, addr, dev_path
        );
        spawn_rfcomm_slc_session(self.state.clone(), dev_path, addr, name, std_fd);
        Ok(())
    }

    async fn request_disconnection(&mut self, device: ObjectPath<'_>) -> zbus::fdo::Result<()> {
        let dev_path = device.as_str();
        eprintln!("[pstn-bridge] BlueZ HFP-HF RequestDisconnection: {}", dev_path);
        let ended_tx = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard
                .rfcomm
                .as_ref()
                .is_some_and(|r| r.device_path == dev_path)
            {
                guard.rfcomm = None;
            }
            guard.active_call.take().map(|c| {
                c.sco_cancel.cancel();
                c.event_tx
            })
        };
        if let Some(tx) = ended_tx {
            let _ = tx
                .send(DriverEvent::Ended {
                    reason: "bluetooth_disconnected".to_string(),
                })
                .await;
        }
        Ok(())
    }
}

struct AutoPairAgent {
    conn: Connection,
    state: Arc<Mutex<SharedBtState>>,
}

impl AutoPairAgent {
    fn is_pair_window_open(&self) -> bool {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .pair_deadline
            .is_some_and(|deadline| Instant::now() < deadline)
    }
}

#[interface(name = "org.bluez.Agent1")]
impl AutoPairAgent {
    async fn release(&mut self) {}

    async fn request_confirmation(
        &mut self,
        device: ObjectPath<'_>,
        passkey: u32,
    ) -> zbus::fdo::Result<()> {
        if !self.is_pair_window_open() {
            return Err(zbus::fdo::Error::Failed(
                "蓝牙配对窗口未开启，请先在客户端点击开启配对".to_string(),
            ));
        }
        eprintln!(
            "[pstn-bridge] auto-confirming SSP passkey {:06} for {}",
            passkey, device
        );
        let _ = set_dbus_property(&self.conn, device.as_str(), "org.bluez.Device1", "Trusted", Value::from(true)).await;
        Ok(())
    }

    async fn request_authorization(&mut self, device: ObjectPath<'_>) -> zbus::fdo::Result<()> {
        if !self.is_pair_window_open() {
            return Err(zbus::fdo::Error::Failed("蓝牙配对窗口未开启".to_string()));
        }
        let _ = set_dbus_property(&self.conn, device.as_str(), "org.bluez.Device1", "Trusted", Value::from(true)).await;
        Ok(())
    }

    async fn authorize_service(
        &mut self,
        device: ObjectPath<'_>,
        uuid: &str,
    ) -> zbus::fdo::Result<()> {
        eprintln!("[pstn-bridge] authorizing service uuid={} for {}", uuid, device);
        Ok(())
    }

    async fn cancel(&mut self) {}
}

impl BluezHfpDriver {
    pub async fn init(adapter_alias: &str) -> Result<Self, String> {
        let base_conn = Connection::system()
            .await
            .map_err(|e| format!("D-Bus system connection failed: {}", e))?;

        let state = Arc::new(Mutex::new(SharedBtState {
            adapter_address: String::new(),
            adapter_alias: adapter_alias.to_string(),
            pair_deadline: None,
            rfcomm: None,
            active_call: None,
        }));

        let profile = HfpProfileServer {
            conn: base_conn.clone(),
            state: state.clone(),
        };
        let agent = AutoPairAgent {
            conn: base_conn.clone(),
            state: state.clone(),
        };

        let conn = connection::Builder::system()
            .map_err(|e| format!("zbus Builder::system failed: {}", e))?
            .serve_at(PROFILE_PATH, profile)
            .map_err(|e| format!("serve_at Profile1 failed: {}", e))?
            .serve_at(AGENT_PATH, agent)
            .map_err(|e| format!("serve_at Agent1 failed: {}", e))?
            .build()
            .await
            .map_err(|e| format!("zbus build failed: {}", e))?;

        let _ = set_dbus_property(&conn, ADAPTER_PATH, "org.bluez.Adapter1", "Powered", Value::from(true)).await;
        let _ = set_dbus_property(
            &conn,
            ADAPTER_PATH,
            "org.bluez.Adapter1",
            "Alias",
            Value::from(adapter_alias),
        )
        .await;

        if let Some(addr) = get_dbus_string_prop(&conn, ADAPTER_PATH, "org.bluez.Adapter1", "Address").await {
            if let Ok(mut g) = state.lock() {
                g.adapter_address = addr;
            }
        }

        // Register HFP-HF Profile1 WITHOUT forcing Role="client" so bluetoothd publishes the
        // 0x111E Hands-Free SDP record, listens for phone-initiated HFP connections, and sets the
        // Audio Class bit (required for Android to enable "通话音频 / Phone calls").
        let mut opts: HashMap<&str, Value<'_>> = HashMap::new();
        opts.insert("Name", Value::from("Universal Agent Hands-Free"));
        opts.insert("AutoConnect", Value::from(true));
        opts.insert("Version", Value::from(0x0107u16));
        // HFP 1.7 SDP SupportedFeatures (Table 5.2):
        // Bits 0..4 (0x001f) baseline HF features + Bit 5 (0x0020) Wide Band Speech (16kHz mSBC).
        opts.insert("Features", Value::from(0x003fu16));

        let profile_obj = validate_dbus_object_path(PROFILE_PATH, "profile")?;
        conn.call_method(
            Some("org.bluez"),
            "/org/bluez",
            Some("org.bluez.ProfileManager1"),
            "RegisterProfile",
            &(profile_obj, HFP_HF_UUID, opts),
        )
        .await
        .map_err(|e| format!("RegisterProfile(HFP-HF) failed: {}", e))?;

        let agent_obj = validate_dbus_object_path(AGENT_PATH, "agent")?;
        let _ = conn
            .call_method(
                Some("org.bluez"),
                "/org/bluez",
                Some("org.bluez.AgentManager1"),
                "RegisterAgent",
                &(agent_obj.clone(), "NoInputNoOutput"),
            )
            .await;
        let _ = conn
            .call_method(
                Some("org.bluez"),
                "/org/bluez",
                Some("org.bluez.AgentManager1"),
                "RequestDefaultAgent",
                &(agent_obj,),
            )
            .await;

        let drv = Self { conn, state };
        // Best-effort auto-reconnect to any already-paired phone on startup.
        let bg = drv.clone();
        tokio::spawn(async move {
            let _ = bg.try_connect_paired_phone().await;
        });

        Ok(drv)
    }

    async fn try_connect_paired_phone(&self) -> Result<(), String> {
        let already_ready = {
            let g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            g.rfcomm.as_ref().is_some_and(|r| r.slc_ready)
        };
        if already_ready {
            return Ok(());
        }
        let objects = list_bluez_objects(&self.conn).await?;
        for (path, ifaces) in objects {
            let Some(dev) = ifaces.get("org.bluez.Device1") else {
                continue;
            };
            let paired = prop_bool(dev, "Paired").unwrap_or(false);
            if !paired {
                continue;
            }
            let _ = self
                .conn
                .call_method(
                    Some("org.bluez"),
                    path.as_str(),
                    Some("org.bluez.Device1"),
                    "ConnectProfile",
                    &(HFP_AG_UUID,),
                )
                .await;
            for _ in 0..25 {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let ready = {
                    let g = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    g.rfcomm.as_ref().is_some_and(|r| r.slc_ready)
                };
                if ready {
                    return Ok(());
                }
            }
        }
        Err("未找到已连接 HFP 通话音频的配对手机，请先在手机蓝牙中连接 Universal-Agent-G15".to_string())
    }
}

#[async_trait]
impl PstnDriver for BluezHfpDriver {
    fn driver_kind(&self) -> &'static str {
        "bluez_hfp"
    }

    async fn status(&self) -> DriverStatus {
        let powered = get_dbus_bool_prop(&self.conn, ADAPTER_PATH, "org.bluez.Adapter1", "Powered")
            .await
            .unwrap_or(false);
        let (alias, rem_secs, rfcomm_info, active_state) = {
            let g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let rem = g
                .pair_deadline
                .and_then(|d| d.checked_duration_since(Instant::now()))
                .map(|d| d.as_secs() as u32)
                .unwrap_or(0);
            let rf = g.rfcomm.as_ref().map(|r| {
                (
                    r.device_address.clone(),
                    r.device_name.clone(),
                    r.slc_ready,
                )
            });
            let cs = g.active_call.as_ref().map(|c| c.state.clone());
            (g.adapter_alias.clone(), rem, rf, cs)
        };

        let mut paired_devices = Vec::new();
        if let Ok(objs) = list_bluez_objects(&self.conn).await {
            for (_path, ifaces) in objs {
                if let Some(dev) = ifaces.get("org.bluez.Device1") {
                    if prop_bool(dev, "Paired").unwrap_or(false) {
                        let addr = prop_str(dev, "Address").unwrap_or_default();
                        let name = prop_str(dev, "Name")
                            .or_else(|| prop_str(dev, "Alias"))
                            .unwrap_or_else(|| addr.clone());
                        let connected = prop_bool(dev, "Connected").unwrap_or(false);
                        let slc = rfcomm_info
                            .as_ref()
                            .is_some_and(|(a, _, r)| a == &addr && *r);
                        paired_devices.push(PairedBtDevice {
                            address: addr,
                            name,
                            connected,
                            hfp_slc_ready: slc,
                        });
                    }
                }
            }
        }

        let (conn_name, conn_addr, slc_ready) = match rfcomm_info {
            Some((addr, name, ready)) => (Some(name), Some(addr), ready),
            None => (None, None, false),
        };
        let detail = if slc_ready {
            format!(
                "蓝牙免提已就绪（{}）",
                conn_name.as_deref().unwrap_or("已连接手机")
            )
        } else if rem_secs > 0 {
            format!("配对窗口已开启（剩余 {}s），请在手机蓝牙搜索并点击 {}", rem_secs, alias)
        } else if !paired_devices.is_empty() {
            "已配对手机但未连接通话音频，外呼时将自动重连或在手机蓝牙点击连接".to_string()
        } else {
            "尚未配对手机，请点击「开启蓝牙配对」后在手机蓝牙中连接".to_string()
        };

        DriverStatus {
            driver: "bluez_hfp".to_string(),
            ready: powered && slc_ready,
            adapter_powered: powered,
            pairable: rem_secs > 0,
            pairable_remaining_secs: rem_secs,
            adapter_alias: alias,
            connected_device_name: conn_name,
            connected_device_address: conn_addr,
            paired_devices,
            active_call_state: active_state,
            detail,
        }
    }

    async fn set_pairable(&self, enabled: bool, duration_secs: u32) -> Result<DriverStatus, String> {
        let dur = duration_secs.clamp(15, 300);
        {
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            g.pair_deadline = if enabled {
                Some(Instant::now() + Duration::from_secs(dur as u64))
            } else {
                None
            };
        }
        let _ = set_dbus_property(&self.conn, ADAPTER_PATH, "org.bluez.Adapter1", "Powered", Value::from(true)).await;
        if enabled {
            let _ = set_dbus_property(&self.conn, ADAPTER_PATH, "org.bluez.Adapter1", "DiscoverableTimeout", Value::from(dur)).await;
            let _ = set_dbus_property(&self.conn, ADAPTER_PATH, "org.bluez.Adapter1", "PairableTimeout", Value::from(dur)).await;
        }
        let _ = set_dbus_property(&self.conn, ADAPTER_PATH, "org.bluez.Adapter1", "Pairable", Value::from(enabled)).await;
        let _ = set_dbus_property(&self.conn, ADAPTER_PATH, "org.bluez.Adapter1", "Discoverable", Value::from(enabled)).await;
        if enabled {
            let bg = self.clone();
            tokio::spawn(async move {
                let _ = bg.try_connect_paired_phone().await;
            });
        }
        Ok(self.status().await)
    }

    async fn dial(
        &self,
        phone_number: &str,
        event_tx: mpsc::Sender<DriverEvent>,
    ) -> Result<CallMediaChannels, String> {
        let clean_num = normalize_phone_number(phone_number)?;
        self.try_connect_paired_phone().await?;

        let (local_mac, remote_mac, negotiated_codec, at_tx) = {
            let g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if g.active_call.is_some() {
                return Err("当前已有进行中的蓝牙通话".to_string());
            }
            let Some(ref rf) = g.rfcomm else {
                return Err("手机蓝牙 HFP 未连接".to_string());
            };
            if !rf.slc_ready {
                return Err("蓝牙 HFP 握手尚未完成，请稍候重试".to_string());
            }
            (
                g.adapter_address.clone(),
                rf.device_address.clone(),
                rf.negotiated_codec.clone(),
                rf.at_cmd_tx.clone(),
            )
        };

        let local_bd = parse_bdaddr_le(&local_mac).unwrap_or([0u8; 6]);
        let remote_bd = parse_bdaddr_le(&remote_mac)?;
        let call_active_flag = Arc::new(AtomicBool::new(false));
        let takeover_released = Arc::new(AtomicBool::new(false));
        let sco_cancel = CancellationToken::new();

        let (rx_tx, rx_from_phone_16k) = mpsc::channel::<Vec<i16>>(128);
        let (tx_to_phone_16k, tx_rx) = mpsc::channel::<Vec<i16>>(128);

        spawn_sco_call_pump(
            local_bd,
            remote_bd,
            negotiated_codec,
            at_tx.clone(),
            call_active_flag.clone(),
            takeover_released.clone(),
            rx_tx,
            tx_rx,
            sco_cancel.clone(),
        )?;

        {
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            g.active_call = Some(ActiveCallContext {
                state: "dialing".to_string(),
                event_tx: event_tx.clone(),
                call_active_flag,
                takeover_released,
                sco_cancel: sco_cancel.clone(),
            });
        }

        if at_tx.send(format!("ATD{};\r", clean_num)).await.is_err() {
            sco_cancel.cancel();
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            g.active_call = None;
            return Err("蓝牙 RFCOMM 控制通道已断开".to_string());
        }
        let _ = event_tx.send(DriverEvent::Dialing).await;

        Ok(CallMediaChannels {
            rx_from_phone_16k,
            tx_to_phone_16k,
        })
    }

    async fn send_dtmf(&self, digit: char) -> Result<(), String> {
        if !(digit.is_ascii_digit() || digit == '*' || digit == '#') {
            return Err(format!("非法 DTMF 按键: {}", digit));
        }
        let tx = {
            let g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            g.rfcomm.as_ref().map(|r| r.at_cmd_tx.clone())
        }
        .ok_or_else(|| "蓝牙 HFP 未连接".to_string())?;
        tx.send(format!("AT+VTS={}\r", digit))
            .await
            .map_err(|_| "发送 DTMF 失败：RFCOMM 已断开".to_string())
    }

    async fn set_audio_takeover(&self, release_to_handset: bool) -> Result<(), String> {
        let g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref call) = g.active_call {
            call.takeover_released
                .store(release_to_handset, Ordering::Relaxed);
        }
        Ok(())
    }

    async fn hangup(&self) -> Result<(), String> {
        let (tx_opt, prev_call) = {
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let tx = g.rfcomm.as_ref().map(|r| r.at_cmd_tx.clone());
            let call = g.active_call.take();
            (tx, call)
        };
        if let Some(call) = prev_call {
            call.sco_cancel.cancel();
        }
        if let Some(tx) = tx_opt {
            let _ = tx.send("AT+CHUP\r".to_string()).await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_dbus_object_path_accepts_constants_and_rejects_malformed_paths() {
        let p = validate_dbus_object_path(PROFILE_PATH, "profile").expect("valid PROFILE_PATH");
        assert_eq!(p.as_str(), "/com/agentreact/pstn/hfp_hf");

        let a = validate_dbus_object_path(AGENT_PATH, "agent").expect("valid AGENT_PATH");
        assert_eq!(a.as_str(), "/com/agentreact/pstn/agent");

        let err_empty = validate_dbus_object_path("", "profile").unwrap_err();
        assert!(err_empty.contains("invalid BlueZ profile path"));

        let err_noslash = validate_dbus_object_path("org/bluez/hci0", "agent").unwrap_err();
        assert!(err_noslash.contains("invalid BlueZ agent path"));

        let err_trailing = validate_dbus_object_path("/com/agentreact/", "profile").unwrap_err();
        assert!(err_trailing.contains("invalid BlueZ profile path"));
    }
}
