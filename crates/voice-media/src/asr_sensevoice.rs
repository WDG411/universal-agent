//! Interface-driven Offline SenseVoiceSmall ASR engine via `SherpaRuntime`.
//!
//! Provides high-accuracy utterance transcription with automatic punctuation,
//! ITN, language detection, emotion, and acoustic event tags.

use std::ffi::{CStr, CString};
use std::os::raw::{c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;

use crate::sherpa_ffi::{
    SherpaOnnxFeatureConfig, SherpaOnnxOfflineModelConfig, SherpaOnnxOfflineRecognizerConfig,
    SherpaOnnxOfflineSenseVoiceModelConfig, SherpaRuntime,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OfflineAsrResult {
    pub text: String,
    pub lang: String,
    pub emotion: String,
    pub event: String,
}

/// Thread-safe offline utterance ASR interface (SenseVoiceSmall, Whisper, etc.).
pub trait OfflineAsrEngine: Send + Sync {
    fn name(&self) -> &'static str;
    fn transcribe_pcm_16k(&self, pcm_16k: &[i16]) -> Result<OfflineAsrResult, String>;
}

/// Concrete SenseVoiceSmall (int8 ONNX) offline recognizer.
pub struct SenseVoiceOfflineAsr {
    runtime: Arc<SherpaRuntime>,
    recognizer: *const c_void,
    model_dir: PathBuf,
}

unsafe impl Send for SenseVoiceOfflineAsr {}
unsafe impl Sync for SenseVoiceOfflineAsr {}

impl Drop for SenseVoiceOfflineAsr {
    fn drop(&mut self) {
        if !self.recognizer.is_null() {
            unsafe { (self.runtime.destroy_offline_recognizer)(self.recognizer) };
        }
    }
}

impl SenseVoiceOfflineAsr {
    pub fn load(
        runtime: Arc<SherpaRuntime>,
        model_dir: &Path,
        num_threads: i32,
        language: &str,
        use_itn: bool,
    ) -> Result<Arc<Self>, String> {
        let model = model_dir.join("model.int8.onnx");
        let model = if model.is_file() {
            model
        } else {
            let fp32 = model_dir.join("model.onnx");
            if fp32.is_file() {
                fp32
            } else {
                return Err(format!(
                    "model.int8.onnx / model.onnx not found in {}",
                    model_dir.display()
                ));
            }
        };
        let tokens = model_dir.join("tokens.txt");
        if !tokens.is_file() {
            return Err(format!("tokens.txt not found in {}", model_dir.display()));
        }

        let model_c = CString::new(model.to_string_lossy().as_bytes())
            .map_err(|_| "invalid sensevoice model path")?;
        let tokens_c = CString::new(tokens.to_string_lossy().as_bytes())
            .map_err(|_| "invalid sensevoice tokens path")?;
        let lang_c = CString::new(if language.trim().is_empty() {
            "auto"
        } else {
            language.trim()
        })
        .map_err(|_| "invalid sensevoice language")?;
        let provider_c = CString::new("cpu").map_err(|_| "invalid provider")?;
        let method_c = CString::new("greedy_search").map_err(|_| "invalid decoding method")?;
        let empty_c = CString::new("").map_err(|_| "invalid empty cstring")?;

        let cfg = SherpaOnnxOfflineRecognizerConfig {
            feat_config: SherpaOnnxFeatureConfig {
                sample_rate: 16_000,
                feature_dim: 80,
            },
            model_config: SherpaOnnxOfflineModelConfig {
                _prefix: [0u8; 96],
                tokens: tokens_c.as_ptr(),
                num_threads: num_threads.max(1) as c_int,
                debug: 0,
                provider: provider_c.as_ptr(),
                model_type: empty_c.as_ptr(),
                modeling_unit: empty_c.as_ptr(),
                bpe_vocab: empty_c.as_ptr(),
                telespeech_ctc: ptr::null(),
                sense_voice: SherpaOnnxOfflineSenseVoiceModelConfig {
                    model: model_c.as_ptr(),
                    language: lang_c.as_ptr(),
                    use_itn: if use_itn { 1 } else { 0 },
                    _pad: 0,
                },
                _suffix: [0u8; 328],
            },
            _lm_config: [0u8; 16],
            decoding_method: method_c.as_ptr(),
            max_active_paths: 4,
            _pad_after_paths: 0,
            _tail: [0u8; 64],
        };

        let recognizer = unsafe { (runtime.create_offline_recognizer)(&cfg) };
        if recognizer.is_null() {
            return Err("SherpaOnnxCreateOfflineRecognizer (SenseVoice) returned NULL".to_string());
        }

        Ok(Arc::new(Self {
            runtime,
            recognizer,
            model_dir: model_dir.to_path_buf(),
        }))
    }

    pub fn model_dir(&self) -> &Path {
        &self.model_dir
    }
}

const INV_I16_SCALE: f32 = 1.0 / 32768.0;

impl OfflineAsrEngine for SenseVoiceOfflineAsr {
    fn name(&self) -> &'static str {
        "sensevoice-small"
    }

    fn transcribe_pcm_16k(&self, pcm_16k: &[i16]) -> Result<OfflineAsrResult, String> {
        if pcm_16k.len() < 1600 {
            // Ignore ultra-short (<100ms) glitches.
            return Ok(OfflineAsrResult::default());
        }
        let mut samples = Vec::with_capacity(pcm_16k.len());
        samples.extend(pcm_16k.iter().map(|&s| (s as f32) * INV_I16_SCALE));

        let stream = unsafe { (self.runtime.create_offline_stream)(self.recognizer) };
        if stream.is_null() {
            return Err("SherpaOnnxCreateOfflineStream returned NULL".to_string());
        }

        let res = unsafe {
            (self.runtime.accept_waveform_offline)(
                stream,
                16_000,
                samples.as_ptr(),
                samples.len() as c_int,
            );
            (self.runtime.decode_offline_stream)(self.recognizer, stream);
            let r = (self.runtime.get_offline_result)(stream);
            let out = if r.is_null() {
                OfflineAsrResult::default()
            } else {
                OfflineAsrResult {
                    text: cstr_opt((*r).text),
                    lang: cstr_opt((*r).lang),
                    emotion: cstr_opt((*r).emotion),
                    event: cstr_opt((*r).event),
                }
            };
            if !r.is_null() {
                (self.runtime.destroy_offline_result)(r);
            }
            (self.runtime.destroy_offline_stream)(stream);
            out
        };

        Ok(res)
    }
}

unsafe fn cstr_opt(ptr: *const std::os::raw::c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .trim()
            .to_string()
    }
}
