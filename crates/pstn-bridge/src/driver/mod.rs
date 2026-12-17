//! Unified `PstnDriver` hardware abstraction covering `BluezHfpDriver` (Scheme B),
//! `UsbModemDriver` (Scheme A), and `MockPstnDriver` (CI & self-check).

pub mod hfp_at;
pub mod mock;

#[cfg(target_os = "linux")]
pub mod bluez_hfp;
#[cfg(target_os = "linux")]
pub mod bluez_rfcomm;
#[cfg(target_os = "linux")]
pub mod bluez_sco;
#[cfg(target_os = "linux")]
pub mod msbc;

pub const HFP_CODEC_CVSD: u8 = 1;
pub const HFP_CODEC_MSBC: u8 = 2;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

/// Call lifecycle event emitted by the underlying hardware driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverEvent {
    Dialing,
    Ringing,
    Active,
    Ended { reason: String },
    Failed { reason: String },
}

/// Snapshot of PSTN hardware readiness and Bluetooth pairing state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DriverStatus {
    pub driver: String,
    pub ready: bool,
    pub adapter_powered: bool,
    pub pairable: bool,
    pub pairable_remaining_secs: u32,
    pub adapter_alias: String,
    pub connected_device_name: Option<String>,
    pub connected_device_address: Option<String>,
    pub paired_devices: Vec<PairedBtDevice>,
    pub active_call_state: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairedBtDevice {
    pub address: String,
    pub name: String,
    pub connected: bool,
    pub hfp_slc_ready: bool,
}

/// Bidirectional 16kHz mono `s16le` PCM stream handle for an active PSTN call.
///
/// Drivers negotiate native wideband audio (e.g. 16kHz mSBC over Bluetooth HFP 1.7) whenever
/// supported and transparently resample narrowband fallback paths (e.g. 8kHz CVSD) to/from 16kHz.
pub struct CallMediaChannels {
    /// Delivers 16kHz mono PCM chunks captured from the remote callee.
    pub rx_from_phone_16k: mpsc::Receiver<Vec<i16>>,
    /// Accepts 16kHz mono PCM chunks (e.g. 20ms = 320 samples) to send to the remote callee.
    pub tx_to_phone_16k: mpsc::Sender<Vec<i16>>,
}

#[async_trait]
pub trait PstnDriver: Send + Sync {
    fn driver_kind(&self) -> &'static str;
    async fn status(&self) -> DriverStatus;
    async fn set_pairable(&self, enabled: bool, duration_secs: u32) -> Result<DriverStatus, String>;
    async fn dial(
        &self,
        phone_number: &str,
        event_tx: mpsc::Sender<DriverEvent>,
    ) -> Result<CallMediaChannels, String>;
    async fn send_dtmf(&self, digit: char) -> Result<(), String>;
    async fn set_audio_takeover(&self, release_to_handset: bool) -> Result<(), String>;
    async fn hangup(&self) -> Result<(), String>;
}

/// Sanitizes and validates a dialable phone number (`+`, `0-9`, length 3..=20).
pub fn normalize_phone_number(raw: &str) -> Result<String, String> {
    let mut out = String::new();
    for (idx, ch) in raw.trim().chars().enumerate() {
        if ch.is_ascii_digit() {
            out.push(ch);
        } else if ch == '+' && idx == 0 {
            out.push(ch);
        } else if matches!(ch, ' ' | '-' | '(' | ')') {
            continue;
        } else {
            return Err(format!("号码包含非法字符: '{}'", ch));
        }
    }
    let digit_count = out.chars().filter(|c| c.is_ascii_digit()).count();
    if !(3..=20).contains(&digit_count) {
        return Err("号码长度不合法（需为 3–20 位数字）".to_string());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_valid_numbers_and_rejects_injection() {
        assert_eq!(
            normalize_phone_number(" +86 138-0013-8000 ").unwrap(),
            "+8613800138000"
        );
        assert_eq!(normalize_phone_number("10086").unwrap(), "10086");
        assert!(normalize_phone_number("138;ATH").is_err());
        assert!(normalize_phone_number("12").is_err());
    }
}
