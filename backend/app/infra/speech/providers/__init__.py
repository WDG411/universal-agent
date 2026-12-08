"""语音推理 Provider 策略与责任链降级子包。"""

from .base import TtsAdapter, TtsFallbackChain, TtsRequest, TtsStreamResult
from .edge_tts import BUILTIN_EDGE_VOICES, BuiltinEdgeVoice, EdgeTtsAdapter, get_builtin_edge_voice, synthesize_edge_tts
from .gptsovits import GptSovitsTtsAdapter, reset_gptsovits_endpoint_state
from .sherpa_onnx import (
    LOCAL_ASR_SENSEVOICE_ID,
    LOCAL_ASR_SENSEVOICE_LABEL,
    LOCAL_OFFLINE_TTS_HUAYAN_ID,
    LOCAL_OFFLINE_TTS_HUAYAN_LABEL,
    LOCAL_OFFLINE_TTS_PREVIEW,
    LOCAL_ONNX_TTS_MODEL_ID,
    SherpaOnnxTtsAdapter,
    is_local_onnx_voice,
    remove_onnx_voice_dir,
    synthesize_local_onnx_wav,
    transcribe_local_sensevoice,
)

__all__ = [
    "BUILTIN_EDGE_VOICES",
    "BuiltinEdgeVoice",
    "EdgeTtsAdapter",
    "GptSovitsTtsAdapter",
    "LOCAL_ASR_SENSEVOICE_ID",
    "LOCAL_ASR_SENSEVOICE_LABEL",
    "LOCAL_OFFLINE_TTS_HUAYAN_ID",
    "LOCAL_OFFLINE_TTS_HUAYAN_LABEL",
    "LOCAL_OFFLINE_TTS_PREVIEW",
    "LOCAL_ONNX_TTS_MODEL_ID",
    "SherpaOnnxTtsAdapter",
    "TtsAdapter",
    "TtsFallbackChain",
    "TtsRequest",
    "TtsStreamResult",
    "get_builtin_edge_voice",
    "is_local_onnx_voice",
    "remove_onnx_voice_dir",
    "reset_gptsovits_endpoint_state",
    "synthesize_edge_tts",
    "synthesize_local_onnx_wav",
    "transcribe_local_sensevoice",
]
