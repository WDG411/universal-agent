//! Interface-driven Streaming Zipformer ASR engine via `SherpaRuntime`.
//!
//! Preserves 100% of the streaming Zipformer transducer capability behind
//! `StreamingAsrEngine` / `StreamingAsrSession` traits so upper layers are
//! decoupled from any specific streaming model implementation.

use std::ffi::{CStr, CString};
use std::os::raw::{c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;

use crate::sherpa_ffi::{
    SherpaOnnxFeatureConfig, SherpaOnnxHomophoneReplacerConfig,
    SherpaOnnxOnlineCtcFstDecoderConfig, SherpaOnnxOnlineModelConfig,
    SherpaOnnxOnlineNemoCtcModelConfig, SherpaOnnxOnlineParaformerModelConfig,
    SherpaOnnxOnlineRecognizerConfig, SherpaOnnxOnlineToneCtcModelConfig,
    SherpaOnnxOnlineTransducerModelConfig, SherpaOnnxOnlineZipformer2CtcModelConfig,
    SherpaRuntime,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamingAsrStep {
    pub partial: Option<String>,
    pub final_text: Option<String>,
}

/// Per-session streaming ASR interface.
pub trait StreamingAsrSession: Send {
    fn accept_pcm_16k(&mut self, pcm_16k: &[i16]) -> StreamingAsrStep;
    fn flush_final(&mut self) -> Option<String>;
    fn reset(&mut self);
}

/// Thread-safe streaming ASR factory interface.
pub trait StreamingAsrEngine: Send + Sync {
    fn name(&self) -> &'static str;
    fn create_session(&self) -> Result<Box<dyn StreamingAsrSession>, String>;
}

/// Concrete Streaming Zipformer (int8 ONNX Transducer) engine.
pub struct ZipformerStreamingAsr {
    runtime: Arc<SherpaRuntime>,
    recognizer: *const c_void,
    model_dir: PathBuf,
}

unsafe impl Send for ZipformerStreamingAsr {}
unsafe impl Sync for ZipformerStreamingAsr {}

impl Drop for ZipformerStreamingAsr {
    fn drop(&mut self) {
        if !self.recognizer.is_null() {
            unsafe { (self.runtime.destroy_online_recognizer)(self.recognizer) };
        }
    }
}

impl ZipformerStreamingAsr {
    pub fn load(
        runtime: Arc<SherpaRuntime>,
        model_dir: &Path,
        num_threads: i32,
    ) -> Result<Arc<Self>, String> {
        let encoder = find_file(model_dir, "encoder", ".int8.onnx")
            .or_else(|| find_file(model_dir, "encoder", ".onnx"))
            .ok_or_else(|| format!("encoder*.onnx not found in {}", model_dir.display()))?;
        let decoder = find_file(model_dir, "decoder", ".int8.onnx")
            .or_else(|| find_file(model_dir, "decoder", ".onnx"))
            .ok_or_else(|| format!("decoder*.onnx not found in {}", model_dir.display()))?;
        let joiner = find_file(model_dir, "joiner", ".int8.onnx")
            .or_else(|| find_file(model_dir, "joiner", ".onnx"))
            .ok_or_else(|| format!("joiner*.onnx not found in {}", model_dir.display()))?;
        let tokens = model_dir.join("tokens.txt");
        if !tokens.is_file() {
            return Err(format!("tokens.txt not found in {}", model_dir.display()));
        }

        let enc_c = CString::new(encoder.to_string_lossy().as_bytes()).unwrap();
        let dec_c = CString::new(decoder.to_string_lossy().as_bytes()).unwrap();
        let joi_c = CString::new(joiner.to_string_lossy().as_bytes()).unwrap();
        let tok_c = CString::new(tokens.to_string_lossy().as_bytes()).unwrap();
        let prov_c = CString::new("cpu").unwrap();
        let method_c = CString::new("greedy_search").unwrap();
        let empty_c = CString::new("").unwrap();

        let cfg = SherpaOnnxOnlineRecognizerConfig {
            feat_config: SherpaOnnxFeatureConfig {
                sample_rate: 16_000,
                feature_dim: 80,
            },
            model_config: SherpaOnnxOnlineModelConfig {
                transducer: SherpaOnnxOnlineTransducerModelConfig {
                    encoder: enc_c.as_ptr(),
                    decoder: dec_c.as_ptr(),
                    joiner: joi_c.as_ptr(),
                },
                paraformer: SherpaOnnxOnlineParaformerModelConfig {
                    encoder: ptr::null(),
                    decoder: ptr::null(),
                },
                zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig { model: ptr::null() },
                tokens: tok_c.as_ptr(),
                num_threads: num_threads.max(1) as c_int,
                provider: prov_c.as_ptr(),
                debug: 0,
                model_type: empty_c.as_ptr(),
                modeling_unit: empty_c.as_ptr(),
                bpe_vocab: empty_c.as_ptr(),
                tokens_buf: ptr::null(),
                tokens_buf_size: 0,
                nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig { model: ptr::null() },
                t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig { model: ptr::null() },
            },
            decoding_method: method_c.as_ptr(),
            max_active_paths: 4,
            enable_endpoint: 1,
            rule1_min_trailing_silence: 2.0,
            rule2_min_trailing_silence: 0.65,
            rule3_min_utterance_length: 20.0,
            hotwords_file: empty_c.as_ptr(),
            hotwords_score: 1.5,
            ctc_fst_decoder_config: SherpaOnnxOnlineCtcFstDecoderConfig {
                graph: empty_c.as_ptr(),
                max_active: 3000,
            },
            rule_fsts: empty_c.as_ptr(),
            rule_fars: empty_c.as_ptr(),
            blank_penalty: 0.0,
            hotwords_buf: ptr::null(),
            hotwords_buf_size: 0,
            hr: SherpaOnnxHomophoneReplacerConfig {
                dict_dir: empty_c.as_ptr(),
                lexicon: empty_c.as_ptr(),
                rule_fsts: empty_c.as_ptr(),
            },
        };

        let recognizer = unsafe { (runtime.create_online_recognizer)(&cfg) };
        if recognizer.is_null() {
            return Err("SherpaOnnxCreateOnlineRecognizer returned NULL".to_string());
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

impl StreamingAsrEngine for ZipformerStreamingAsr {
    fn name(&self) -> &'static str {
        "zipformer-streaming"
    }

    fn create_session(&self) -> Result<Box<dyn StreamingAsrSession>, String> {
        let stream = unsafe { (self.runtime.create_online_stream)(self.recognizer) };
        if stream.is_null() {
            return Err("SherpaOnnxCreateOnlineStream returned NULL".to_string());
        }
        Ok(Box::new(ZipformerStreamSession {
            runtime: self.runtime.clone(),
            recognizer: self.recognizer,
            stream,
            last_partial: String::new(),
            scratch_f32: Vec::with_capacity(640),
        }))
    }
}

const INV_I16_SCALE: f32 = 1.0 / 32768.0;

struct ZipformerStreamSession {
    runtime: Arc<SherpaRuntime>,
    recognizer: *const c_void,
    stream: *const c_void,
    last_partial: String,
    scratch_f32: Vec<f32>,
}

unsafe impl Send for ZipformerStreamSession {}

impl Drop for ZipformerStreamSession {
    fn drop(&mut self) {
        if !self.stream.is_null() {
            unsafe { (self.runtime.destroy_online_stream)(self.stream) };
        }
    }
}

impl ZipformerStreamSession {
    fn read_text(&self) -> String {
        unsafe {
            let res = (self.runtime.get_online_result)(self.recognizer, self.stream);
            if res.is_null() {
                return String::new();
            }
            let text = if (*res).text.is_null() {
                String::new()
            } else {
                CStr::from_ptr((*res).text)
                    .to_string_lossy()
                    .trim()
                    .to_string()
            };
            (self.runtime.destroy_online_result)(res);
            text
        }
    }
}

impl StreamingAsrSession for ZipformerStreamSession {
    fn accept_pcm_16k(&mut self, pcm_16k: &[i16]) -> StreamingAsrStep {
        if pcm_16k.is_empty() {
            return StreamingAsrStep::default();
        }
        self.scratch_f32.clear();
        self.scratch_f32
            .extend(pcm_16k.iter().map(|&s| (s as f32) * INV_I16_SCALE));
        unsafe {
            (self.runtime.online_accept_waveform)(
                self.stream,
                16_000,
                self.scratch_f32.as_ptr(),
                self.scratch_f32.len() as c_int,
            );
            while (self.runtime.is_online_ready)(self.recognizer, self.stream) != 0 {
                (self.runtime.decode_online_stream)(self.recognizer, self.stream);
            }
        }

        let text = self.read_text();
        let is_ep = unsafe { (self.runtime.is_online_endpoint)(self.recognizer, self.stream) != 0 };

        if is_ep {
            unsafe { (self.runtime.reset_online_stream)(self.recognizer, self.stream) };
            self.last_partial.clear();
            if !text.is_empty() {
                return StreamingAsrStep {
                    partial: None,
                    final_text: Some(text),
                };
            }
            return StreamingAsrStep::default();
        }

        if !text.is_empty() && text != self.last_partial {
            self.last_partial = text.clone();
            return StreamingAsrStep {
                partial: Some(text),
                final_text: None,
            };
        }
        StreamingAsrStep::default()
    }

    fn flush_final(&mut self) -> Option<String> {
        let tail = [0.0f32; 4800];
        unsafe {
            (self.runtime.online_accept_waveform)(
                self.stream,
                16_000,
                tail.as_ptr(),
                tail.len() as c_int,
            );
            (self.runtime.online_input_finished)(self.stream);
            while (self.runtime.is_online_ready)(self.recognizer, self.stream) != 0 {
                (self.runtime.decode_online_stream)(self.recognizer, self.stream);
            }
        }
        let text = self.read_text();
        self.reset();
        if text.is_empty() { None } else { Some(text) }
    }

    fn reset(&mut self) {
        unsafe { (self.runtime.reset_online_stream)(self.recognizer, self.stream) };
        self.last_partial.clear();
    }
}

fn find_file(dir: &Path, prefix: &str, suffix: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(prefix) && name.ends_with(suffix) {
            return Some(entry.path());
        }
    }
    None
}
