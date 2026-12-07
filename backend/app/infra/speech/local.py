"""本地免费语音能力兼容聚合层：统一导出归档管理、ONNX 音色包、edge-tts 与 sherpa-onnx 适配器。"""

from __future__ import annotations

from .archive_manager import (
    _ModelArchiveManager,
    _offline_tts_manager,
    _sensevoice_manager,
    ensure_offline_tts_model_downloaded,
    ensure_sensevoice_model_downloaded,
    is_offline_tts_ready,
    is_sensevoice_ready,
    warmup_offline_tts_model,
    warmup_sensevoice_model,
)
from .onnx_package import (
    MAX_ONNX_ARCHIVE_FILES,
    MAX_ONNX_SINGLE_FILE_BYTES,
    MAX_ONNX_UNCOMPRESSED_BYTES,
    extract_onnx_voice_zip,
    find_onnx_voice_assets,
    pack_onnx_voice_zip,
    validate_onnx_voice_zip,
)
from .providers.edge_tts import (
    BUILTIN_EDGE_VOICES,
    BuiltinEdgeVoice,
    EdgeTtsAdapter,
    get_builtin_edge_voice,
    synthesize_edge_tts,
)
from .providers.sherpa_onnx import (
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
    "LOCAL_ASR_SENSEVOICE_ID",
    "LOCAL_ASR_SENSEVOICE_LABEL",
    "LOCAL_OFFLINE_TTS_HUAYAN_ID",
    "LOCAL_OFFLINE_TTS_HUAYAN_LABEL",
    "LOCAL_OFFLINE_TTS_PREVIEW",
    "LOCAL_ONNX_TTS_MODEL_ID",
    "MAX_ONNX_ARCHIVE_FILES",
    "MAX_ONNX_SINGLE_FILE_BYTES",
    "MAX_ONNX_UNCOMPRESSED_BYTES",
    "SherpaOnnxTtsAdapter",
    "_ModelArchiveManager",
    "_offline_tts_manager",
    "_sensevoice_manager",
    "ensure_offline_tts_model_downloaded",
    "ensure_sensevoice_model_downloaded",
    "extract_onnx_voice_zip",
    "find_onnx_voice_assets",
    "get_builtin_edge_voice",
    "is_local_onnx_voice",
    "is_offline_tts_ready",
    "is_sensevoice_ready",
    "pack_onnx_voice_zip",
    "remove_onnx_voice_dir",
    "synthesize_edge_tts",
    "synthesize_local_onnx_wav",
    "transcribe_local_sensevoice",
    "validate_onnx_voice_zip",
    "warmup_offline_tts_model",
    "warmup_sensevoice_model",
]
