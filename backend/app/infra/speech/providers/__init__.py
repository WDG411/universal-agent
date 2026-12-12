"""语音推理 Provider 策略与责任链降级子包。"""

from .base import SpeechEmptyAudioError, TtsAdapter, TtsFallbackChain, TtsRequest, TtsStreamResult
from .dashscope_tts import DashScopeTtsAdapter
from .edge_tts import BUILTIN_EDGE_VOICES, BuiltinEdgeVoice, EdgeTtsAdapter, get_builtin_edge_voice, synthesize_edge_tts
from .gptsovits import GptSovitsTtsAdapter, reset_gptsovits_endpoint_state
from .local_qwen_asr import (
    LOCAL_ASR_QWEN3_ID,
    LOCAL_ASR_QWEN3_LABEL,
    LocalQwenAsrAdapter,
    transcribe_local_qwen_asr,
)
from .local_qwen_tts import (
    BUILTIN_LOCAL_TTS_VOICES,
    BuiltinLocalTtsVoice,
    LocalQwenTtsAdapter,
    get_builtin_local_tts_voice,
)
from .sherpa_onnx import (
    LOCAL_ASR_SENSEVOICE_ID,
    LOCAL_ASR_SENSEVOICE_LABEL,
    LOCAL_ONNX_TTS_MODEL_ID,
    SherpaOnnxTtsAdapter,
    is_local_onnx_voice,
    remove_onnx_voice_dir,
    synthesize_local_onnx_wav,
    transcribe_local_sensevoice,
)

__all__ = [
    "BUILTIN_EDGE_VOICES",
    "BUILTIN_LOCAL_TTS_VOICES",
    "BuiltinEdgeVoice",
    "BuiltinLocalTtsVoice",
    "DashScopeTtsAdapter",
    "EdgeTtsAdapter",
    "GptSovitsTtsAdapter",
    "LOCAL_ASR_QWEN3_ID",
    "LOCAL_ASR_QWEN3_LABEL",
    "LOCAL_ASR_SENSEVOICE_ID",
    "LOCAL_ASR_SENSEVOICE_LABEL",
    "LOCAL_ONNX_TTS_MODEL_ID",
    "LocalQwenAsrAdapter",
    "LocalQwenTtsAdapter",
    "SherpaOnnxTtsAdapter",
    "SpeechEmptyAudioError",
    "TtsAdapter",
    "TtsFallbackChain",
    "TtsRequest",
    "TtsStreamResult",
    "get_builtin_edge_voice",
    "get_builtin_local_tts_voice",
    "is_local_onnx_voice",
    "remove_onnx_voice_dir",
    "reset_gptsovits_endpoint_state",
    "synthesize_edge_tts",
    "synthesize_local_onnx_wav",
    "transcribe_local_qwen_asr",
    "transcribe_local_sensevoice",
]
