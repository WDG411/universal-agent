//! In-process streaming Zipformer ASR via `libsherpa-onnx-c-api.so` C-FFI.
//!
//! ABI-matched to `sherpa-onnx` v1.13.x `c-api.h`. Loaded dynamically at runtime
//! so unit tests and environments without the shared library still build cleanly.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_float, c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;

use libloading::Library;

#[repr(C)]
struct SherpaOnnxOnlineTransducerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineParaformerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineZipformer2CtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineNemoCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineToneCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineModelConfig {
    transducer: SherpaOnnxOnlineTransducerModelConfig,
    paraformer: SherpaOnnxOnlineParaformerModelConfig,
    zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig,
    tokens: *const c_char,
    num_threads: i32,
    provider: *const c_char,
    debug: i32,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    tokens_buf: *const c_char,
    tokens_buf_size: i32,
    nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig,
    t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig,
}

#[repr(C)]
struct SherpaOnnxFeatureConfig {
    sample_rate: i32,
    feature_dim: i32,
}

#[repr(C)]
struct SherpaOnnxOnlineCtcFstDecoderConfig {
    graph: *const c_char,
    max_active: i32,
}

#[repr(C)]
struct SherpaOnnxHomophoneReplacerConfig {
    dict_dir: *const c_char,
    lexicon: *const c_char,
    rule_fsts: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineRecognizerConfig {
    feat_config: SherpaOnnxFeatureConfig,
    model_config: SherpaOnnxOnlineModelConfig,
    decoding_method: *const c_char,
    max_active_paths: i32,
    enable_endpoint: i32,
    rule1_min_trailing_silence: c_float,
    rule2_min_trailing_silence: c_float,
    rule3_min_utterance_length: c_float,
    hotwords_file: *const c_char,
    hotwords_score: c_float,
    ctc_fst_decoder_config: SherpaOnnxOnlineCtcFstDecoderConfig,
    rule_fsts: *const c_char,
    rule_fars: *const c_char,
    blank_penalty: c_float,
    hotwords_buf: *const c_char,
    hotwords_buf_size: i32,
    hr: SherpaOnnxHomophoneReplacerConfig,
}

#[repr(C)]
struct SherpaOnnxOnlineRecognizerResult {
    text: *const c_char,
    tokens: *const c_char,
    tokens_arr: *const *const c_char,
    timestamps: *mut c_float,
    count: i32,
    json: *const c_char,
}

type FnCreateRecognizer =
    unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizerConfig) -> *const c_void;
type FnDestroyRecognizer = unsafe extern "C" fn(*const c_void);
type FnCreateStream = unsafe extern "C" fn(*const c_void) -> *const c_void;
type FnDestroyStream = unsafe extern "C" fn(*const c_void);
type FnAcceptWaveform = unsafe extern "C" fn(*const c_void, i32, *const c_float, i32);
type FnIsReady = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
type FnDecode = unsafe extern "C" fn(*const c_void, *const c_void);
type FnGetResult =
    unsafe extern "C" fn(*const c_void, *const c_void) -> *const SherpaOnnxOnlineRecognizerResult;
type FnDestroyResult = unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizerResult);
type FnIsEndpoint = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
type FnReset = unsafe extern "C" fn(*const c_void, *const c_void);

struct SherpaVtable {
    _ort_lib: Option<Library>,
    _c_api_lib: Library,
    destroy_recognizer: FnDestroyRecognizer,
    create_stream: FnCreateStream,
    destroy_stream: FnDestroyStream,
    accept_waveform: FnAcceptWaveform,
    is_ready: FnIsReady,
    decode: FnDecode,
    get_result: FnGetResult,
    destroy_result: FnDestroyResult,
    is_endpoint: FnIsEndpoint,
    reset: FnReset,
}

/// Thread-safe shared Sherpa-ONNX streaming Zipformer recognizer.
pub struct SherpaRecognizer {
    vtable: SherpaVtable,
    raw: *const c_void,
}

// SherpaOnnxOnlineRecognizer is immutable after construction and safe to share
// across threads when each thread owns its own SherpaOnnxOnlineStream.
unsafe impl Send for SherpaRecognizer {}
unsafe impl Sync for SherpaRecognizer {}

impl Drop for SherpaRecognizer {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { (self.vtable.destroy_recognizer)(self.raw) };
        }
    }
}

fn pick_model_file(dir: &Path, candidates: &[&str]) -> Result<PathBuf, String> {
    for name in candidates {
        let p = dir.join(name);
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(format!(
        "none of {:?} found in {}",
        candidates,
        dir.display()
    ))
}

impl SherpaRecognizer {
    /// Load `libsherpa-onnx-c-api.so` and initialize the streaming Zipformer model.
    pub fn load(lib_dir: &Path, model_dir: &Path, num_threads: i32) -> Result<Arc<Self>, String> {
        let ort_path = lib_dir.join("libonnxruntime.so");
        let capi_path = lib_dir.join("libsherpa-onnx-c-api.so");
        if !capi_path.is_file() {
            return Err(format!("missing {}", capi_path.display()));
        }

        let encoder = pick_model_file(
            model_dir,
            &[
                "encoder-epoch-99-avg-1.int8.onnx",
                "encoder-epoch-99-avg-1.onnx",
                "encoder.int8.onnx",
                "encoder.onnx",
            ],
        )?;
        let decoder = pick_model_file(
            model_dir,
            &[
                "decoder-epoch-99-avg-1.int8.onnx",
                "decoder-epoch-99-avg-1.onnx",
                "decoder.int8.onnx",
                "decoder.onnx",
            ],
        )?;
        let joiner = pick_model_file(
            model_dir,
            &[
                "joiner-epoch-99-avg-1.int8.onnx",
                "joiner-epoch-99-avg-1.onnx",
                "joiner.int8.onnx",
                "joiner.onnx",
            ],
        )?;
        let tokens = pick_model_file(model_dir, &["tokens.txt"])?;

        let c_encoder = CString::new(encoder.to_string_lossy().as_ref()).map_err(|e| e.to_string())?;
        let c_decoder = CString::new(decoder.to_string_lossy().as_ref()).map_err(|e| e.to_string())?;
        let c_joiner = CString::new(joiner.to_string_lossy().as_ref()).map_err(|e| e.to_string())?;
        let c_tokens = CString::new(tokens.to_string_lossy().as_ref()).map_err(|e| e.to_string())?;
        let c_provider = CString::new("cpu").unwrap();
        let c_decoding = CString::new("greedy_search").unwrap();
        let c_empty = CString::new("").unwrap();

        unsafe {
            let ort_lib = if ort_path.is_file() {
                Library::new(&ort_path).ok()
            } else {
                None
            };
            let c_api_lib = Library::new(&capi_path)
                .map_err(|e| format!("dlopen {} failed: {}", capi_path.display(), e))?;

            let create_recognizer: FnCreateRecognizer =
                *c_api_lib
                    .get::<FnCreateRecognizer>(b"SherpaOnnxCreateOnlineRecognizer\0")
                    .map_err(|e| e.to_string())?;
            let destroy_recognizer: FnDestroyRecognizer =
                *c_api_lib
                    .get::<FnDestroyRecognizer>(b"SherpaOnnxDestroyOnlineRecognizer\0")
                    .map_err(|e| e.to_string())?;
            let create_stream: FnCreateStream =
                *c_api_lib
                    .get::<FnCreateStream>(b"SherpaOnnxCreateOnlineStream\0")
                    .map_err(|e| e.to_string())?;
            let destroy_stream: FnDestroyStream =
                *c_api_lib
                    .get::<FnDestroyStream>(b"SherpaOnnxDestroyOnlineStream\0")
                    .map_err(|e| e.to_string())?;
            let accept_waveform: FnAcceptWaveform =
                *c_api_lib
                    .get::<FnAcceptWaveform>(b"SherpaOnnxOnlineStreamAcceptWaveform\0")
                    .map_err(|e| e.to_string())?;
            let is_ready: FnIsReady = *c_api_lib
                .get::<FnIsReady>(b"SherpaOnnxIsOnlineStreamReady\0")
                .map_err(|e| e.to_string())?;
            let decode: FnDecode = *c_api_lib
                .get::<FnDecode>(b"SherpaOnnxDecodeOnlineStream\0")
                .map_err(|e| e.to_string())?;
            let get_result: FnGetResult = *c_api_lib
                .get::<FnGetResult>(b"SherpaOnnxGetOnlineStreamResult\0")
                .map_err(|e| e.to_string())?;
            let destroy_result: FnDestroyResult =
                *c_api_lib
                    .get::<FnDestroyResult>(b"SherpaOnnxDestroyOnlineRecognizerResult\0")
                    .map_err(|e| e.to_string())?;
            let is_endpoint: FnIsEndpoint = *c_api_lib
                .get::<FnIsEndpoint>(b"SherpaOnnxOnlineStreamIsEndpoint\0")
                .map_err(|e| e.to_string())?;
            let reset: FnReset = *c_api_lib
                .get::<FnReset>(b"SherpaOnnxOnlineStreamReset\0")
                .map_err(|e| e.to_string())?;

            let cfg = SherpaOnnxOnlineRecognizerConfig {
                feat_config: SherpaOnnxFeatureConfig {
                    sample_rate: 16_000,
                    feature_dim: 80,
                },
                model_config: SherpaOnnxOnlineModelConfig {
                    transducer: SherpaOnnxOnlineTransducerModelConfig {
                        encoder: c_encoder.as_ptr(),
                        decoder: c_decoder.as_ptr(),
                        joiner: c_joiner.as_ptr(),
                    },
                    paraformer: SherpaOnnxOnlineParaformerModelConfig {
                        encoder: ptr::null(),
                        decoder: ptr::null(),
                    },
                    zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig { model: ptr::null() },
                    tokens: c_tokens.as_ptr(),
                    num_threads: num_threads.clamp(1, 8),
                    provider: c_provider.as_ptr(),
                    debug: 0,
                    model_type: c_empty.as_ptr(),
                    modeling_unit: c_empty.as_ptr(),
                    bpe_vocab: c_empty.as_ptr(),
                    tokens_buf: ptr::null(),
                    tokens_buf_size: 0,
                    nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig { model: ptr::null() },
                    t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig { model: ptr::null() },
                },
                decoding_method: c_decoding.as_ptr(),
                max_active_paths: 4,
                enable_endpoint: 1,
                rule1_min_trailing_silence: 2.0,
                rule2_min_trailing_silence: 0.85,
                rule3_min_utterance_length: 20.0,
                hotwords_file: c_empty.as_ptr(),
                hotwords_score: 1.5,
                ctc_fst_decoder_config: SherpaOnnxOnlineCtcFstDecoderConfig {
                    graph: ptr::null(),
                    max_active: 3000,
                },
                rule_fsts: c_empty.as_ptr(),
                rule_fars: c_empty.as_ptr(),
                blank_penalty: 0.0,
                hotwords_buf: ptr::null(),
                hotwords_buf_size: 0,
                hr: SherpaOnnxHomophoneReplacerConfig {
                    dict_dir: ptr::null(),
                    lexicon: ptr::null(),
                    rule_fsts: ptr::null(),
                },
            };

            let raw = create_recognizer(&cfg);
            if raw.is_null() {
                return Err(format!(
                    "SherpaOnnxCreateOnlineRecognizer returned NULL for {}",
                    model_dir.display()
                ));
            }

            Ok(Arc::new(Self {
                vtable: SherpaVtable {
                    _ort_lib: ort_lib,
                    _c_api_lib: c_api_lib,
                    destroy_recognizer,
                    create_stream,
                    destroy_stream,
                    accept_waveform,
                    is_ready,
                    decode,
                    get_result,
                    destroy_result,
                    is_endpoint,
                    reset,
                },
                raw,
            }))
        }
    }

    pub fn new_stream(self: &Arc<Self>) -> Result<SherpaStream, String> {
        let stream = unsafe { (self.vtable.create_stream)(self.raw) };
        if stream.is_null() {
            return Err("SherpaOnnxCreateOnlineStream returned NULL".to_string());
        }
        Ok(SherpaStream {
            rec: Arc::clone(self),
            stream,
            scratch_f32: Vec::with_capacity(640),
            last_text: String::new(),
        })
    }
}

/// Per-session streaming Zipformer ASR state.
pub struct SherpaStream {
    rec: Arc<SherpaRecognizer>,
    stream: *const c_void,
    scratch_f32: Vec<f32>,
    last_text: String,
}

unsafe impl Send for SherpaStream {}

impl Drop for SherpaStream {
    fn drop(&mut self) {
        if !self.stream.is_null() {
            unsafe { (self.rec.vtable.destroy_stream)(self.stream) };
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SherpaStep {
    None,
    Partial(String),
    Final(String),
}

impl SherpaStream {
    /// Feed a 16kHz mono PCM16 frame, run incremental decoding, and detect endpoint.
    pub fn accept_pcm16(&mut self, pcm_16k: &[i16]) -> SherpaStep {
        if pcm_16k.is_empty() {
            return SherpaStep::None;
        }
        self.scratch_f32.clear();
        self.scratch_f32
            .extend(pcm_16k.iter().map(|&s| (s as f32) / 32768.0));

        unsafe {
            (self.rec.vtable.accept_waveform)(
                self.stream,
                16_000,
                self.scratch_f32.as_ptr(),
                self.scratch_f32.len() as i32,
            );
            while (self.rec.vtable.is_ready)(self.rec.raw, self.stream) != 0 {
                (self.rec.vtable.decode)(self.rec.raw, self.stream);
            }
            let res_ptr = (self.rec.vtable.get_result)(self.rec.raw, self.stream);
            let text = if !res_ptr.is_null() && !(*res_ptr).text.is_null() {
                CStr::from_ptr((*res_ptr).text)
                    .to_string_lossy()
                    .trim()
                    .to_string()
            } else {
                String::new()
            };
            if !res_ptr.is_null() {
                (self.rec.vtable.destroy_result)(res_ptr);
            }
            let endpoint = (self.rec.vtable.is_endpoint)(self.rec.raw, self.stream) != 0;
            if endpoint {
                (self.rec.vtable.reset)(self.rec.raw, self.stream);
                self.last_text.clear();
                if !text.is_empty() {
                    return SherpaStep::Final(text);
                }
                return SherpaStep::None;
            }
            if !text.is_empty() && text != self.last_text {
                self.last_text = text.clone();
                return SherpaStep::Partial(text);
            }
            SherpaStep::None
        }
    }

    /// Force flush current partial text (e.g. on client `speech_end`) and reset.
    pub fn flush_final(&mut self) -> Option<String> {
        unsafe {
            let tail = [0.0f32; 4800]; // 300ms tail padding
            (self.rec.vtable.accept_waveform)(
                self.stream,
                16_000,
                tail.as_ptr(),
                tail.len() as i32,
            );
            while (self.rec.vtable.is_ready)(self.rec.raw, self.stream) != 0 {
                (self.rec.vtable.decode)(self.rec.raw, self.stream);
            }
            let res_ptr = (self.rec.vtable.get_result)(self.rec.raw, self.stream);
            let text = if !res_ptr.is_null() && !(*res_ptr).text.is_null() {
                CStr::from_ptr((*res_ptr).text)
                    .to_string_lossy()
                    .trim()
                    .to_string()
            } else {
                String::new()
            };
            if !res_ptr.is_null() {
                (self.rec.vtable.destroy_result)(res_ptr);
            }
            (self.rec.vtable.reset)(self.rec.raw, self.stream);
            self.last_text.clear();
            if text.is_empty() {
                None
            } else {
                Some(text)
            }
        }
    }

    pub fn reset(&mut self) {
        unsafe { (self.rec.vtable.reset)(self.rec.raw, self.stream) };
        self.last_text.clear();
    }
}
