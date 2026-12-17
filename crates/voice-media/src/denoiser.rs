//! Streaming 16kHz online speech denoiser (GTCRN) via `SherpaRuntime`.
//!
//! Supports A/B-configurable routing via `DenoiserScope`:
//! - `Off`: bypasses denoising (zero overhead, raw PCM to VAD + ASR)
//! - `VadOnly`: feeds denoised audio ONLY to VAD while preserving raw audio for
//!   SenseVoice acoustic event tags (`BGM`/`Cough`/`Noise`) and Smart Turn prosody
//! - `VadAndAsr`: feeds denoised audio to VAD, pre-roll, streaming ASR, and SenseVoice

use std::ffi::CString;
use std::os::raw::{c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;

use crate::sherpa_ffi::{
    OnlineDenoiserSymbols, SherpaOnnxOfflineSpeechDenoiserDpdfNetModelConfig,
    SherpaOnnxOfflineSpeechDenoiserGtcrnModelConfig, SherpaOnnxOfflineSpeechDenoiserModelConfig,
    SherpaOnnxOnlineSpeechDenoiserConfig, SherpaRuntime,
};

const INV_I16_SCALE: f32 = 1.0 / 32768.0;

/// Controls which downstream consumers receive GTCRN-denoised 16kHz audio.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DenoiserScope {
    #[default]
    Off,
    /// Denoised PCM feeds VAD only; raw PCM continues to feed streaming/offline ASR and Smart Turn.
    VadOnly,
    /// Denoised PCM feeds VAD and all ASR / turn-detector audio buffers.
    VadAndAsr,
}

impl DenoiserScope {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "vad_only" | "vad-only" | "vad" => Self::VadOnly,
            "vad_and_asr" | "vad-and-asr" | "all" | "full" => Self::VadAndAsr,
            _ => Self::Off,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::VadOnly => "vad_only",
            Self::VadAndAsr => "vad_and_asr",
        }
    }
}

/// Abstract streaming 16kHz mono PCM denoiser (testable with mock implementations).
pub trait OnlineAudioDenoiser: Send {
    fn name(&self) -> &'static str;
    /// Processes a 16kHz mono PCM chunk and returns enhanced 16kHz mono PCM.
    fn denoise_pcm_16k(&mut self, pcm_16k: &[i16]) -> Vec<i16>;
    fn reset(&mut self);
}

/// Configuration for `sherpa-onnx` online GTCRN speech enhancement (`gtcrn_simple.onnx`).
#[derive(Debug, Clone)]
pub struct GtcrnDenoiserConfig {
    pub model_path: PathBuf,
    pub num_threads: i32,
}

impl GtcrnDenoiserConfig {
    pub fn new(model_path: PathBuf) -> Self {
        Self {
            model_path,
            num_threads: 1,
        }
    }
}

/// Factory creating isolated per-session `GtcrnOnlineDenoiser` instances.
pub struct GtcrnDenoiserFactory {
    runtime: Arc<SherpaRuntime>,
    syms: OnlineDenoiserSymbols,
    cfg: GtcrnDenoiserConfig,
    sample_rate: i32,
    frame_shift: usize,
}

impl GtcrnDenoiserFactory {
    pub fn new(runtime: Arc<SherpaRuntime>, cfg: GtcrnDenoiserConfig) -> Result<Self, String> {
        if !cfg.model_path.is_file() {
            return Err(format!(
                "GTCRN denoiser model not found: {}",
                cfg.model_path.display()
            ));
        }
        let syms = runtime.online_denoiser.ok_or_else(|| {
            "libsherpa-onnx-c-api.so does not export SherpaOnnxOnlineSpeechDenoiser symbols"
                .to_string()
        })?;
        let probe_handle = create_gtcrn_handle(&syms, &cfg)?;
        let sample_rate = unsafe { (syms.get_sample_rate)(probe_handle) };
        let frame_shift = unsafe { (syms.get_frame_shift)(probe_handle) }.max(1) as usize;
        unsafe { (syms.destroy)(probe_handle) };

        if sample_rate != 16_000 {
            return Err(format!(
                "GTCRN denoiser sample rate {}Hz unsupported (expected 16000Hz)",
                sample_rate
            ));
        }

        Ok(Self {
            runtime,
            syms,
            cfg,
            sample_rate,
            frame_shift,
        })
    }

    pub fn model_path(&self) -> &Path {
        &self.cfg.model_path
    }

    pub fn sample_rate(&self) -> i32 {
        self.sample_rate
    }

    pub fn frame_shift(&self) -> usize {
        self.frame_shift
    }

    pub fn create_session(&self) -> Result<GtcrnOnlineDenoiser, String> {
        let handle = create_gtcrn_handle(&self.syms, &self.cfg)?;
        Ok(GtcrnOnlineDenoiser {
            _runtime: self.runtime.clone(),
            syms: self.syms,
            handle,
            sample_rate: self.sample_rate,
            frame_shift: self.frame_shift,
            f32_buf: Vec::with_capacity(self.frame_shift * 4),
        })
    }
}

fn create_gtcrn_handle(
    syms: &OnlineDenoiserSymbols,
    cfg: &GtcrnDenoiserConfig,
) -> Result<*const c_void, String> {
    let model_c = CString::new(cfg.model_path.to_string_lossy().as_bytes())
        .map_err(|_| "invalid GTCRN model path")?;
    let provider_c = CString::new("cpu").map_err(|_| "invalid provider")?;

    let c_cfg = SherpaOnnxOnlineSpeechDenoiserConfig {
        model: SherpaOnnxOfflineSpeechDenoiserModelConfig {
            gtcrn: SherpaOnnxOfflineSpeechDenoiserGtcrnModelConfig {
                model: model_c.as_ptr(),
            },
            num_threads: cfg.num_threads as c_int,
            debug: 0,
            provider: provider_c.as_ptr(),
            dpdfnet: SherpaOnnxOfflineSpeechDenoiserDpdfNetModelConfig {
                model: ptr::null(),
                attenuation_limit_db: 0.0,
                _pad: 0,
            },
        },
    };

    let handle = unsafe { (syms.create)(&c_cfg) };
    if handle.is_null() {
        return Err(format!(
            "SherpaOnnxCreateOnlineSpeechDenoiser returned NULL for {}",
            cfg.model_path.display()
        ));
    }
    Ok(handle)
}

/// Stateful per-session 16kHz online GTCRN speech denoiser.
pub struct GtcrnOnlineDenoiser {
    _runtime: Arc<SherpaRuntime>,
    syms: OnlineDenoiserSymbols,
    handle: *const c_void,
    sample_rate: i32,
    frame_shift: usize,
    f32_buf: Vec<f32>,
}

unsafe impl Send for GtcrnOnlineDenoiser {}

impl Drop for GtcrnOnlineDenoiser {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { (self.syms.destroy)(self.handle) };
        }
    }
}

impl OnlineAudioDenoiser for GtcrnOnlineDenoiser {
    fn name(&self) -> &'static str {
        "gtcrn-online"
    }

    fn denoise_pcm_16k(&mut self, pcm_16k: &[i16]) -> Vec<i16> {
        if pcm_16k.is_empty() {
            return Vec::new();
        }
        self.f32_buf.clear();
        self.f32_buf
            .extend(pcm_16k.iter().map(|&s| (s as f32) * INV_I16_SCALE));

        let mut out = Vec::with_capacity(pcm_16k.len());
        let step = self.frame_shift.max(1);
        let mut offset = 0usize;
        while offset < self.f32_buf.len() {
            let end = (offset + step).min(self.f32_buf.len());
            let chunk = &self.f32_buf[offset..end];
            unsafe {
                let res = (self.syms.run)(
                    self.handle,
                    chunk.as_ptr(),
                    chunk.len() as c_int,
                    self.sample_rate as c_int,
                );
                if !res.is_null() {
                    let audio = &*res;
                    if !audio.samples.is_null() && audio.n > 0 {
                        let slice = std::slice::from_raw_parts(audio.samples, audio.n as usize);
                        out.extend(slice.iter().map(|&v| {
                            (v * 32768.0)
                                .round()
                                .clamp(i16::MIN as f32, i16::MAX as f32)
                                as i16
                        }));
                    }
                    (self.syms.destroy_audio)(res);
                }
            }
            offset = end;
        }

        // During initial STFT warmup frames when the denoiser hasn't emitted samples yet,
        // fall back to zeros of matching length so frame timing stays strictly aligned.
        if out.is_empty() {
            vec![0i16; pcm_16k.len()]
        } else {
            out
        }
    }

    fn reset(&mut self) {
        self.f32_buf.clear();
        unsafe {
            (self.syms.reset)(self.handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denoiser_scope_parses_all_variants_and_defaults_to_off() {
        assert_eq!(DenoiserScope::parse("off"), DenoiserScope::Off);
        assert_eq!(DenoiserScope::parse(""), DenoiserScope::Off);
        assert_eq!(DenoiserScope::parse("vad_only"), DenoiserScope::VadOnly);
        assert_eq!(DenoiserScope::parse("vad-only"), DenoiserScope::VadOnly);
        assert_eq!(DenoiserScope::parse("vad_and_asr"), DenoiserScope::VadAndAsr);
        assert_eq!(DenoiserScope::parse("all"), DenoiserScope::VadAndAsr);
        assert_eq!(DenoiserScope::VadOnly.as_str(), "vad_only");
        assert_eq!(DenoiserScope::VadAndAsr.as_str(), "vad_and_asr");
    }
}
