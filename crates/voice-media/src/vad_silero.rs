//! Silero VAD v5 implementation of `AcousticVad` via `SherpaRuntime`.

use std::ffi::CString;
use std::os::raw::{c_float, c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;

use crate::sherpa_ffi::{
    SherpaOnnxSileroVadModelConfig, SherpaOnnxTenVadModelConfig, SherpaOnnxVadModelConfig,
    SherpaRuntime,
};
use crate::vad::AcousticVad;

const INV_I16_SCALE: f32 = 1.0 / 32768.0;

#[derive(Debug, Clone)]
pub struct SileroVadConfig {
    pub model_path: PathBuf,
    pub threshold: f32,
    pub min_silence_duration: f32,
    pub min_speech_duration: f32,
    pub max_speech_duration: f32,
    pub window_size: i32,
    pub sample_rate: i32,
    pub num_threads: i32,
}

impl SileroVadConfig {
    pub fn new(model_path: PathBuf) -> Self {
        Self {
            model_path,
            threshold: 0.45,
            min_silence_duration: 0.10,
            min_speech_duration: 0.12,
            max_speech_duration: 20.0,
            window_size: 512,
            sample_rate: 16_000,
            num_threads: 1,
        }
    }
}

/// Factory creating isolated per-session `SileroVadV5` instances (each owns its LSTM state).
pub struct SileroVadFactory {
    runtime: Arc<SherpaRuntime>,
    cfg: SileroVadConfig,
}

impl SileroVadFactory {
    pub fn new(runtime: Arc<SherpaRuntime>, cfg: SileroVadConfig) -> Result<Self, String> {
        if !cfg.model_path.is_file() {
            return Err(format!(
                "Silero VAD model not found: {}",
                cfg.model_path.display()
            ));
        }
        let factory = Self { runtime, cfg };
        // Eagerly validate that ONNX Runtime can load the model at startup.
        let _probe = factory.create_session()?;
        Ok(factory)
    }

    pub fn model_path(&self) -> &Path {
        &self.cfg.model_path
    }

    pub fn create_session(&self) -> Result<SileroVadV5, String> {
        let model_c = CString::new(self.cfg.model_path.to_string_lossy().as_bytes())
            .map_err(|_| "invalid silero model path")?;
        let provider_c = CString::new("cpu").map_err(|_| "invalid provider")?;

        let vad_cfg = SherpaOnnxVadModelConfig {
            silero_vad: SherpaOnnxSileroVadModelConfig {
                model: model_c.as_ptr(),
                threshold: self.cfg.threshold as c_float,
                min_silence_duration: self.cfg.min_silence_duration as c_float,
                min_speech_duration: self.cfg.min_speech_duration as c_float,
                window_size: self.cfg.window_size as c_int,
                max_speech_duration: self.cfg.max_speech_duration as c_float,
                _pad: 0,
            },
            sample_rate: self.cfg.sample_rate as c_int,
            num_threads: self.cfg.num_threads as c_int,
            provider: provider_c.as_ptr(),
            debug: 0,
            _pad: 0,
            ten_vad: SherpaOnnxTenVadModelConfig {
                model: ptr::null(),
                threshold: 0.0,
                min_silence_duration: 0.0,
                min_speech_duration: 0.0,
                window_size: 0,
                max_speech_duration: 0.0,
                _pad: 0,
            },
        };

        let ptr = unsafe { (self.runtime.create_vad)(&vad_cfg, 30.0) };
        if ptr.is_null() {
            return Err(format!(
                "SherpaOnnxCreateVoiceActivityDetector returned NULL for {}",
                self.cfg.model_path.display()
            ));
        }

        let window_size = self.cfg.window_size.max(512) as usize;
        Ok(SileroVadV5 {
            runtime: self.runtime.clone(),
            handle: ptr,
            window_size,
            pending: Vec::with_capacity(window_size * 4),
            pending_offset: 0,
            last_detected: false,
        })
    }
}

/// Stateful per-session Silero VAD v5 detector implementing `AcousticVad`.
pub struct SileroVadV5 {
    runtime: Arc<SherpaRuntime>,
    handle: *const c_void,
    window_size: usize,
    pending: Vec<f32>,
    pending_offset: usize,
    last_detected: bool,
}

unsafe impl Send for SileroVadV5 {}

impl Drop for SileroVadV5 {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { (self.runtime.destroy_vad)(self.handle) };
        }
    }
}

impl AcousticVad for SileroVadV5 {
    fn speech_probability(&mut self, pcm_16k: &[i16]) -> f32 {
        if pcm_16k.is_empty() {
            return if self.last_detected { 1.0 } else { 0.0 };
        }
        self.pending
            .extend(pcm_16k.iter().map(|&s| (s as f32) * INV_I16_SCALE));

        while self.pending.len() - self.pending_offset >= self.window_size {
            let chunk = &self.pending[self.pending_offset..self.pending_offset + self.window_size];
            unsafe {
                (self.runtime.vad_accept_waveform)(
                    self.handle,
                    chunk.as_ptr(),
                    chunk.len() as c_int,
                );
                self.last_detected = (self.runtime.vad_detected)(self.handle) != 0;
                // Drain internal speech segments so Sherpa's internal queue stays bounded;
                // utterance PCM buffering is managed cleanly by `TurnAsrPipeline`.
                while (self.runtime.vad_empty)(self.handle) == 0 {
                    (self.runtime.vad_pop)(self.handle);
                }
            }
            self.pending_offset += self.window_size;
        }

        if self.pending_offset == self.pending.len() {
            self.pending.clear();
            self.pending_offset = 0;
        } else if self.pending_offset >= self.window_size * 4 {
            self.pending.drain(..self.pending_offset);
            self.pending_offset = 0;
        }

        if self.last_detected { 1.0 } else { 0.0 }
    }

    fn reset(&mut self) {
        self.pending.clear();
        self.pending_offset = 0;
        self.last_detected = false;
        unsafe {
            (self.runtime.vad_clear)(self.handle);
            (self.runtime.vad_reset)(self.handle);
        }
    }
}
