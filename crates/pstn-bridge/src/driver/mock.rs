//! Deterministic mock PSTN driver for CI self-check and hardware-free integration tests.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::driver::{
    normalize_phone_number, CallMediaChannels, DriverEvent, DriverStatus, PairedBtDevice,
    PstnDriver,
};

struct MockInner {
    pairable: bool,
    active_state: Option<String>,
    call_cancel: Option<CancellationToken>,
}

#[derive(Clone)]
pub struct MockPstnDriver {
    inner: Arc<Mutex<MockInner>>,
}

impl Default for MockPstnDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl MockPstnDriver {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(MockInner {
                pairable: false,
                active_state: None,
                call_cancel: None,
            })),
        }
    }
}

#[async_trait]
impl PstnDriver for MockPstnDriver {
    fn driver_kind(&self) -> &'static str {
        "mock"
    }

    async fn status(&self) -> DriverStatus {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        DriverStatus {
            driver: "mock".to_string(),
            ready: true,
            adapter_powered: true,
            pairable: guard.pairable,
            pairable_remaining_secs: if guard.pairable { 60 } else { 0 },
            adapter_alias: "Universal-Agent-Mock".to_string(),
            connected_device_name: Some("Mock Android Handset".to_string()),
            connected_device_address: Some("AA:BB:CC:11:22:33".to_string()),
            paired_devices: vec![PairedBtDevice {
                address: "AA:BB:CC:11:22:33".to_string(),
                name: "Mock Android Handset".to_string(),
                connected: true,
                hfp_slc_ready: true,
            }],
            active_call_state: guard.active_state.clone(),
            detail: "模拟电话驱动已就绪".to_string(),
        }
    }

    async fn set_pairable(&self, enabled: bool, _duration_secs: u32) -> Result<DriverStatus, String> {
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.pairable = enabled;
        }
        Ok(self.status().await)
    }

    async fn dial(
        &self,
        phone_number: &str,
        event_tx: mpsc::Sender<DriverEvent>,
    ) -> Result<CallMediaChannels, String> {
        let _clean = normalize_phone_number(phone_number)?;
        let cancel = CancellationToken::new();
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if guard.active_state.is_some() {
                return Err("当前已有进行中的通话".to_string());
            }
            guard.active_state = Some("dialing".to_string());
            guard.call_cancel = Some(cancel.clone());
        }

        let (rx_tx, rx_from_phone_16k) = mpsc::channel::<Vec<i16>>(128);
        let (tx_to_phone_16k, mut tx_rx) = mpsc::channel::<Vec<i16>>(128);
        let inner_ref = self.inner.clone();

        tokio::spawn(async move {
            let _ = event_tx.send(DriverEvent::Dialing).await;
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(Duration::from_millis(250)) => {}
            }
            if let Ok(mut g) = inner_ref.lock() {
                g.active_state = Some("ringing".to_string());
            }
            let _ = event_tx.send(DriverEvent::Ringing).await;
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(Duration::from_millis(450)) => {}
            }
            if let Ok(mut g) = inner_ref.lock() {
                g.active_state = Some("active".to_string());
            }
            let _ = event_tx.send(DriverEvent::Active).await;

            let mut ticker = tokio::time::interval(Duration::from_millis(20));
            loop {
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tx_rx.recv() => {}
                    _ = ticker.tick() => {
                        // Feed 20ms of comfort silence (320 samples @ 16kHz).
                        if rx_tx.try_send(vec![0i16; 320]).is_err() {
                            break;
                        }
                    }
                }
            }
        });

        Ok(CallMediaChannels {
            rx_from_phone_16k,
            tx_to_phone_16k,
        })
    }

    async fn send_dtmf(&self, digit: char) -> Result<(), String> {
        if !(digit.is_ascii_digit() || digit == '*' || digit == '#') {
            return Err(format!("非法 DTMF 按键: {}", digit));
        }
        Ok(())
    }

    async fn set_audio_takeover(&self, _release_to_handset: bool) -> Result<(), String> {
        Ok(())
    }

    async fn hangup(&self) -> Result<(), String> {
        let tok = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.active_state = None;
            guard.call_cancel.take()
        };
        if let Some(t) = tok {
            t.cancel();
        }
        Ok(())
    }
}
