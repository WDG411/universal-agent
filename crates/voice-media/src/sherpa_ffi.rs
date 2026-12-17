//! Shared dynamic FFI runtime for `libsherpa-onnx-c-api.so` (v1.13.x).
//!
//! Isolates all raw `#[repr(C)]` ABI structures and `dlopen` handle lifetimes in
//! one module so VAD (`vad_silero`), Streaming ASR (`asr_streaming`), and
//! Offline ASR (`asr_sensevoice`) share a single loaded runtime with zero coupling.

use std::os::raw::{c_char, c_float, c_int, c_void};
use std::path::Path;
use std::sync::Arc;

use libloading::Library;

// ---------------------------------------------------------------------------
// Common feature & online (streaming) C-API structs (sherpa-onnx v1.13.8)
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxFeatureConfig {
    pub sample_rate: c_int,
    pub feature_dim: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOnlineTransducerModelConfig {
    pub encoder: *const c_char,
    pub decoder: *const c_char,
    pub joiner: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOnlineParaformerModelConfig {
    pub encoder: *const c_char,
    pub decoder: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOnlineZipformer2CtcModelConfig {
    pub model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOnlineNemoCtcModelConfig {
    pub model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOnlineToneCtcModelConfig {
    pub model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOnlineModelConfig {
    pub transducer: SherpaOnnxOnlineTransducerModelConfig,
    pub paraformer: SherpaOnnxOnlineParaformerModelConfig,
    pub zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig,
    pub tokens: *const c_char,
    pub num_threads: c_int,
    pub provider: *const c_char,
    pub debug: c_int,
    pub model_type: *const c_char,
    pub modeling_unit: *const c_char,
    pub bpe_vocab: *const c_char,
    pub tokens_buf: *const c_char,
    pub tokens_buf_size: c_int,
    pub nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig,
    pub t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOnlineCtcFstDecoderConfig {
    pub graph: *const c_char,
    pub max_active: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxHomophoneReplacerConfig {
    pub dict_dir: *const c_char,
    pub lexicon: *const c_char,
    pub rule_fsts: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOnlineRecognizerConfig {
    pub feat_config: SherpaOnnxFeatureConfig,
    pub model_config: SherpaOnnxOnlineModelConfig,
    pub decoding_method: *const c_char,
    pub max_active_paths: c_int,
    pub enable_endpoint: c_int,
    pub rule1_min_trailing_silence: c_float,
    pub rule2_min_trailing_silence: c_float,
    pub rule3_min_utterance_length: c_float,
    pub hotwords_file: *const c_char,
    pub hotwords_score: c_float,
    pub ctc_fst_decoder_config: SherpaOnnxOnlineCtcFstDecoderConfig,
    pub rule_fsts: *const c_char,
    pub rule_fars: *const c_char,
    pub blank_penalty: c_float,
    pub hotwords_buf: *const c_char,
    pub hotwords_buf_size: c_int,
    pub hr: SherpaOnnxHomophoneReplacerConfig,
}

#[repr(C)]
pub struct SherpaOnnxOnlineRecognizerResult {
    pub text: *const c_char,
    pub tokens: *const c_char,
    pub tokens_arr: *const *const c_char,
    pub timestamps: *const c_float,
    pub count: c_int,
    pub json: *const c_char,
}

// ---------------------------------------------------------------------------
// Offline (SenseVoiceSmall) C-API structs — ABI-verified against c-api.h v1.13.8
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOfflineSenseVoiceModelConfig {
    pub model: *const c_char,
    pub language: *const c_char,
    pub use_itn: c_int,
    pub _pad: c_int,
}

/// ABI-exact layout of `SherpaOnnxOfflineModelConfig` (504 bytes on x86_64 Linux):
/// - [0..96):   transducer, paraformer, nemo_ctc, whisper, tdnn (zeroed for SenseVoice)
/// - [96..104): tokens (*const c_char)
/// - [104..108): num_threads (i32)
/// - [108..112): debug (i32)
/// - [112..120): provider (*const c_char)
/// - [120..128): model_type (*const c_char)
/// - [128..152): modeling_unit, bpe_vocab, telespeech_ctc
/// - [152..176): sense_voice (24 bytes)
/// - [176..504): moonshine .. cohere_transcribe (zeroed for SenseVoice)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOfflineModelConfig {
    pub _prefix: [u8; 96],
    pub tokens: *const c_char,
    pub num_threads: c_int,
    pub debug: c_int,
    pub provider: *const c_char,
    pub model_type: *const c_char,
    pub modeling_unit: *const c_char,
    pub bpe_vocab: *const c_char,
    pub telespeech_ctc: *const c_char,
    pub sense_voice: SherpaOnnxOfflineSenseVoiceModelConfig,
    pub _suffix: [u8; 328],
}

/// ABI-exact layout of `SherpaOnnxOfflineRecognizerConfig` (608 bytes on x86_64 Linux):
/// - [0..8):     feat_config (8 bytes)
/// - [8..512):   model_config (504 bytes)
/// - [512..528): lm_config (16 bytes)
/// - [528..536): decoding_method (*const c_char)
/// - [536..540): max_active_paths (i32)
/// - [540..608): hotwords / rule_fsts / blank_penalty / hr (zeroed)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOfflineRecognizerConfig {
    pub feat_config: SherpaOnnxFeatureConfig,
    pub model_config: SherpaOnnxOfflineModelConfig,
    pub _lm_config: [u8; 16],
    pub decoding_method: *const c_char,
    pub max_active_paths: c_int,
    pub _pad_after_paths: c_int,
    pub _tail: [u8; 64],
}

#[repr(C)]
pub struct SherpaOnnxOfflineRecognizerResult {
    pub text: *const c_char,
    pub timestamps: *mut c_float,
    pub count: c_int,
    pub _pad0: c_int,
    pub tokens: *const c_char,
    pub tokens_arr: *const *const c_char,
    pub json: *const c_char,
    pub lang: *const c_char,
    pub emotion: *const c_char,
    pub event: *const c_char,
    pub _tail: [u8; 56],
}

// ---------------------------------------------------------------------------
// Voice Activity Detector (Silero VAD v5) C-API structs (v1.13.8)
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxSileroVadModelConfig {
    pub model: *const c_char,
    pub threshold: c_float,
    pub min_silence_duration: c_float,
    pub min_speech_duration: c_float,
    pub window_size: c_int,
    pub max_speech_duration: c_float,
    pub _pad: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxTenVadModelConfig {
    pub model: *const c_char,
    pub threshold: c_float,
    pub min_silence_duration: c_float,
    pub min_speech_duration: c_float,
    pub window_size: c_int,
    pub max_speech_duration: c_float,
    pub _pad: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxVadModelConfig {
    pub silero_vad: SherpaOnnxSileroVadModelConfig,
    pub sample_rate: c_int,
    pub num_threads: c_int,
    pub provider: *const c_char,
    pub debug: c_int,
    pub _pad: c_int,
    pub ten_vad: SherpaOnnxTenVadModelConfig,
}

#[repr(C)]
pub struct SherpaOnnxSpeechSegment {
    pub start: c_int,
    pub _pad0: c_int,
    pub samples: *mut c_float,
    pub n: c_int,
    pub _pad1: c_int,
}

// ---------------------------------------------------------------------------
// Online Speech Denoiser (GTCRN) C-API structs — ABI-verified against c-api.h v1.13.8
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOfflineSpeechDenoiserGtcrnModelConfig {
    pub model: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOfflineSpeechDenoiserDpdfNetModelConfig {
    pub model: *const c_char,
    pub attenuation_limit_db: c_float,
    pub _pad: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOfflineSpeechDenoiserModelConfig {
    pub gtcrn: SherpaOnnxOfflineSpeechDenoiserGtcrnModelConfig,
    pub num_threads: c_int,
    pub debug: c_int,
    pub provider: *const c_char,
    pub dpdfnet: SherpaOnnxOfflineSpeechDenoiserDpdfNetModelConfig,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SherpaOnnxOnlineSpeechDenoiserConfig {
    pub model: SherpaOnnxOfflineSpeechDenoiserModelConfig,
}

#[repr(C)]
pub struct SherpaOnnxDenoisedAudio {
    pub samples: *const c_float,
    pub n: c_int,
    pub sample_rate: c_int,
}

// Compile-time ABI size guards (x86_64 Linux)
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::size_of::<SherpaOnnxOfflineSenseVoiceModelConfig>() == 24);
    assert!(std::mem::size_of::<SherpaOnnxOfflineModelConfig>() == 504);
    assert!(std::mem::size_of::<SherpaOnnxOfflineRecognizerConfig>() == 608);
    assert!(std::mem::size_of::<SherpaOnnxOfflineRecognizerResult>() == 128);
    assert!(std::mem::size_of::<SherpaOnnxSileroVadModelConfig>() == 32);
    assert!(std::mem::size_of::<SherpaOnnxVadModelConfig>() == 88);
    assert!(std::mem::size_of::<SherpaOnnxSpeechSegment>() == 24);
    assert!(std::mem::size_of::<SherpaOnnxOfflineSpeechDenoiserGtcrnModelConfig>() == 8);
    assert!(std::mem::size_of::<SherpaOnnxOfflineSpeechDenoiserDpdfNetModelConfig>() == 16);
    assert!(std::mem::size_of::<SherpaOnnxOfflineSpeechDenoiserModelConfig>() == 40);
    assert!(std::mem::size_of::<SherpaOnnxOnlineSpeechDenoiserConfig>() == 40);
    assert!(std::mem::size_of::<SherpaOnnxDenoisedAudio>() == 16);
};

// ---------------------------------------------------------------------------
// Function pointer types
// ---------------------------------------------------------------------------

pub type FnCreateOnlineRecognizer =
    unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizerConfig) -> *const c_void;
pub type FnDestroyOnlineRecognizer = unsafe extern "C" fn(*const c_void);
pub type FnCreateOnlineStream = unsafe extern "C" fn(*const c_void) -> *const c_void;
pub type FnDestroyOnlineStream = unsafe extern "C" fn(*const c_void);
pub type FnOnlineStreamAcceptWaveform =
    unsafe extern "C" fn(*const c_void, c_int, *const c_float, c_int);
pub type FnIsOnlineStreamReady = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
pub type FnDecodeOnlineStream = unsafe extern "C" fn(*const c_void, *const c_void);
pub type FnGetOnlineStreamResult =
    unsafe extern "C" fn(*const c_void, *const c_void) -> *const SherpaOnnxOnlineRecognizerResult;
pub type FnDestroyOnlineRecognizerResult =
    unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizerResult);
pub type FnOnlineStreamIsEndpoint = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
pub type FnOnlineStreamReset = unsafe extern "C" fn(*const c_void, *const c_void);
pub type FnOnlineStreamInputFinished = unsafe extern "C" fn(*const c_void);

pub type FnCreateOfflineRecognizer =
    unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerConfig) -> *const c_void;
pub type FnDestroyOfflineRecognizer = unsafe extern "C" fn(*const c_void);
pub type FnCreateOfflineStream = unsafe extern "C" fn(*const c_void) -> *const c_void;
pub type FnDestroyOfflineStream = unsafe extern "C" fn(*const c_void);
pub type FnAcceptWaveformOffline =
    unsafe extern "C" fn(*const c_void, c_int, *const c_float, c_int);
pub type FnDecodeOfflineStream = unsafe extern "C" fn(*const c_void, *const c_void);
pub type FnGetOfflineStreamResult =
    unsafe extern "C" fn(*const c_void) -> *const SherpaOnnxOfflineRecognizerResult;
pub type FnDestroyOfflineRecognizerResult =
    unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerResult);

pub type FnCreateVad =
    unsafe extern "C" fn(*const SherpaOnnxVadModelConfig, c_float) -> *const c_void;
pub type FnDestroyVad = unsafe extern "C" fn(*const c_void);
pub type FnVadAcceptWaveform = unsafe extern "C" fn(*const c_void, *const c_float, c_int);
pub type FnVadEmpty = unsafe extern "C" fn(*const c_void) -> c_int;
pub type FnVadDetected = unsafe extern "C" fn(*const c_void) -> c_int;
pub type FnVadPop = unsafe extern "C" fn(*const c_void);
pub type FnVadClear = unsafe extern "C" fn(*const c_void);
pub type FnVadReset = unsafe extern "C" fn(*const c_void);
pub type FnVadFlush = unsafe extern "C" fn(*const c_void);
pub type FnVadFront = unsafe extern "C" fn(*const c_void) -> *const SherpaOnnxSpeechSegment;
pub type FnDestroySpeechSegment = unsafe extern "C" fn(*const SherpaOnnxSpeechSegment);

pub type FnCreateOnlineDenoiser =
    unsafe extern "C" fn(*const SherpaOnnxOnlineSpeechDenoiserConfig) -> *const c_void;
pub type FnDestroyOnlineDenoiser = unsafe extern "C" fn(*const c_void);
pub type FnOnlineDenoiserGetSampleRate = unsafe extern "C" fn(*const c_void) -> c_int;
pub type FnOnlineDenoiserGetFrameShift = unsafe extern "C" fn(*const c_void) -> c_int;
pub type FnOnlineDenoiserRun =
    unsafe extern "C" fn(*const c_void, *const c_float, c_int, c_int) -> *const SherpaOnnxDenoisedAudio;
pub type FnOnlineDenoiserFlush =
    unsafe extern "C" fn(*const c_void) -> *const SherpaOnnxDenoisedAudio;
pub type FnOnlineDenoiserReset = unsafe extern "C" fn(*const c_void);
pub type FnDestroyDenoisedAudio = unsafe extern "C" fn(*const SherpaOnnxDenoisedAudio);

/// Optional online speech denoiser function table loaded from `libsherpa-onnx-c-api.so`.
#[derive(Clone, Copy)]
pub struct OnlineDenoiserSymbols {
    pub create: FnCreateOnlineDenoiser,
    pub destroy: FnDestroyOnlineDenoiser,
    pub get_sample_rate: FnOnlineDenoiserGetSampleRate,
    pub get_frame_shift: FnOnlineDenoiserGetFrameShift,
    pub run: FnOnlineDenoiserRun,
    pub flush: FnOnlineDenoiserFlush,
    pub reset: FnOnlineDenoiserReset,
    pub destroy_audio: FnDestroyDenoisedAudio,
}

/// Shared dynamically loaded `sherpa-onnx` C-API runtime.
pub struct SherpaRuntime {
    _ort_lib: Option<Library>,
    _capi_lib: Library,

    // Online (streaming) symbols
    pub create_online_recognizer: FnCreateOnlineRecognizer,
    pub destroy_online_recognizer: FnDestroyOnlineRecognizer,
    pub create_online_stream: FnCreateOnlineStream,
    pub destroy_online_stream: FnDestroyOnlineStream,
    pub online_accept_waveform: FnOnlineStreamAcceptWaveform,
    pub is_online_ready: FnIsOnlineStreamReady,
    pub decode_online_stream: FnDecodeOnlineStream,
    pub get_online_result: FnGetOnlineStreamResult,
    pub destroy_online_result: FnDestroyOnlineRecognizerResult,
    pub is_online_endpoint: FnOnlineStreamIsEndpoint,
    pub reset_online_stream: FnOnlineStreamReset,
    pub online_input_finished: FnOnlineStreamInputFinished,

    // Offline (SenseVoice) symbols
    pub create_offline_recognizer: FnCreateOfflineRecognizer,
    pub destroy_offline_recognizer: FnDestroyOfflineRecognizer,
    pub create_offline_stream: FnCreateOfflineStream,
    pub destroy_offline_stream: FnDestroyOfflineStream,
    pub accept_waveform_offline: FnAcceptWaveformOffline,
    pub decode_offline_stream: FnDecodeOfflineStream,
    pub get_offline_result: FnGetOfflineStreamResult,
    pub destroy_offline_result: FnDestroyOfflineRecognizerResult,

    // VAD (Silero v5) symbols
    pub create_vad: FnCreateVad,
    pub destroy_vad: FnDestroyVad,
    pub vad_accept_waveform: FnVadAcceptWaveform,
    pub vad_empty: FnVadEmpty,
    pub vad_detected: FnVadDetected,
    pub vad_pop: FnVadPop,
    pub vad_clear: FnVadClear,
    pub vad_reset: FnVadReset,
    pub vad_flush: FnVadFlush,
    pub vad_front: FnVadFront,
    pub destroy_speech_segment: FnDestroySpeechSegment,

    // Optional online speech denoiser (GTCRN) symbols (v1.13+)
    pub online_denoiser: Option<OnlineDenoiserSymbols>,
}

unsafe impl Send for SherpaRuntime {}
unsafe impl Sync for SherpaRuntime {}

impl SherpaRuntime {
    /// Loads `libonnxruntime.so` (if present) and `libsherpa-onnx-c-api.so` once.
    pub fn load(lib_dir: &Path) -> Result<Arc<Self>, String> {
        let ort_path = lib_dir.join("libonnxruntime.so");
        let capi_path = lib_dir.join("libsherpa-onnx-c-api.so");
        if !capi_path.is_file() {
            return Err(format!("missing {}", capi_path.display()));
        }

        let ort_lib = if ort_path.is_file() {
            unsafe {
                Some(
                    Library::new(&ort_path)
                        .map_err(|e| format!("dlopen {} failed: {}", ort_path.display(), e))?,
                )
            }
        } else {
            None
        };

        let capi_lib = unsafe {
            Library::new(&capi_path)
                .map_err(|e| format!("dlopen {} failed: {}", capi_path.display(), e))?
        };

        macro_rules! load_sym {
            ($name:literal, $ty:ty) => {
                unsafe {
                    *capi_lib
                        .get::<$ty>($name)
                        .map_err(|e| format!("dlsym {:?} failed: {}", $name, e))?
                }
            };
        }

        macro_rules! load_opt_sym {
            ($name:literal, $ty:ty) => {
                unsafe { capi_lib.get::<$ty>($name).ok().map(|s| *s) }
            };
        }

        let online_denoiser = (|| -> Option<OnlineDenoiserSymbols> {
            Some(OnlineDenoiserSymbols {
                create: load_opt_sym!(
                    b"SherpaOnnxCreateOnlineSpeechDenoiser\0",
                    FnCreateOnlineDenoiser
                )?,
                destroy: load_opt_sym!(
                    b"SherpaOnnxDestroyOnlineSpeechDenoiser\0",
                    FnDestroyOnlineDenoiser
                )?,
                get_sample_rate: load_opt_sym!(
                    b"SherpaOnnxOnlineSpeechDenoiserGetSampleRate\0",
                    FnOnlineDenoiserGetSampleRate
                )?,
                get_frame_shift: load_opt_sym!(
                    b"SherpaOnnxOnlineSpeechDenoiserGetFrameShiftInSamples\0",
                    FnOnlineDenoiserGetFrameShift
                )?,
                run: load_opt_sym!(
                    b"SherpaOnnxOnlineSpeechDenoiserRun\0",
                    FnOnlineDenoiserRun
                )?,
                flush: load_opt_sym!(
                    b"SherpaOnnxOnlineSpeechDenoiserFlush\0",
                    FnOnlineDenoiserFlush
                )?,
                reset: load_opt_sym!(
                    b"SherpaOnnxOnlineSpeechDenoiserReset\0",
                    FnOnlineDenoiserReset
                )?,
                destroy_audio: load_opt_sym!(
                    b"SherpaOnnxDestroyDenoisedAudio\0",
                    FnDestroyDenoisedAudio
                )?,
            })
        })();

        let rt = Self {
            create_online_recognizer: load_sym!(
                b"SherpaOnnxCreateOnlineRecognizer\0",
                FnCreateOnlineRecognizer
            ),
            destroy_online_recognizer: load_sym!(
                b"SherpaOnnxDestroyOnlineRecognizer\0",
                FnDestroyOnlineRecognizer
            ),
            create_online_stream: load_sym!(b"SherpaOnnxCreateOnlineStream\0", FnCreateOnlineStream),
            destroy_online_stream: load_sym!(
                b"SherpaOnnxDestroyOnlineStream\0",
                FnDestroyOnlineStream
            ),
            online_accept_waveform: load_sym!(
                b"SherpaOnnxOnlineStreamAcceptWaveform\0",
                FnOnlineStreamAcceptWaveform
            ),
            is_online_ready: load_sym!(b"SherpaOnnxIsOnlineStreamReady\0", FnIsOnlineStreamReady),
            decode_online_stream: load_sym!(b"SherpaOnnxDecodeOnlineStream\0", FnDecodeOnlineStream),
            get_online_result: load_sym!(b"SherpaOnnxGetOnlineStreamResult\0", FnGetOnlineStreamResult),
            destroy_online_result: load_sym!(
                b"SherpaOnnxDestroyOnlineRecognizerResult\0",
                FnDestroyOnlineRecognizerResult
            ),
            is_online_endpoint: load_sym!(
                b"SherpaOnnxOnlineStreamIsEndpoint\0",
                FnOnlineStreamIsEndpoint
            ),
            reset_online_stream: load_sym!(b"SherpaOnnxOnlineStreamReset\0", FnOnlineStreamReset),
            online_input_finished: load_sym!(
                b"SherpaOnnxOnlineStreamInputFinished\0",
                FnOnlineStreamInputFinished
            ),

            create_offline_recognizer: load_sym!(
                b"SherpaOnnxCreateOfflineRecognizer\0",
                FnCreateOfflineRecognizer
            ),
            destroy_offline_recognizer: load_sym!(
                b"SherpaOnnxDestroyOfflineRecognizer\0",
                FnDestroyOfflineRecognizer
            ),
            create_offline_stream: load_sym!(
                b"SherpaOnnxCreateOfflineStream\0",
                FnCreateOfflineStream
            ),
            destroy_offline_stream: load_sym!(
                b"SherpaOnnxDestroyOfflineStream\0",
                FnDestroyOfflineStream
            ),
            accept_waveform_offline: load_sym!(
                b"SherpaOnnxAcceptWaveformOffline\0",
                FnAcceptWaveformOffline
            ),
            decode_offline_stream: load_sym!(
                b"SherpaOnnxDecodeOfflineStream\0",
                FnDecodeOfflineStream
            ),
            get_offline_result: load_sym!(
                b"SherpaOnnxGetOfflineStreamResult\0",
                FnGetOfflineStreamResult
            ),
            destroy_offline_result: load_sym!(
                b"SherpaOnnxDestroyOfflineRecognizerResult\0",
                FnDestroyOfflineRecognizerResult
            ),

            create_vad: load_sym!(b"SherpaOnnxCreateVoiceActivityDetector\0", FnCreateVad),
            destroy_vad: load_sym!(b"SherpaOnnxDestroyVoiceActivityDetector\0", FnDestroyVad),
            vad_accept_waveform: load_sym!(
                b"SherpaOnnxVoiceActivityDetectorAcceptWaveform\0",
                FnVadAcceptWaveform
            ),
            vad_empty: load_sym!(b"SherpaOnnxVoiceActivityDetectorEmpty\0", FnVadEmpty),
            vad_detected: load_sym!(b"SherpaOnnxVoiceActivityDetectorDetected\0", FnVadDetected),
            vad_pop: load_sym!(b"SherpaOnnxVoiceActivityDetectorPop\0", FnVadPop),
            vad_clear: load_sym!(b"SherpaOnnxVoiceActivityDetectorClear\0", FnVadClear),
            vad_reset: load_sym!(b"SherpaOnnxVoiceActivityDetectorReset\0", FnVadReset),
            vad_flush: load_sym!(b"SherpaOnnxVoiceActivityDetectorFlush\0", FnVadFlush),
            vad_front: load_sym!(b"SherpaOnnxVoiceActivityDetectorFront\0", FnVadFront),
            destroy_speech_segment: load_sym!(
                b"SherpaOnnxDestroySpeechSegment\0",
                FnDestroySpeechSegment
            ),
            online_denoiser,

            _ort_lib: ort_lib,
            _capi_lib: capi_lib,
        };

        Ok(Arc::new(rt))
    }
}
