//! Static Bailian (DashScope) free-tier model presets and API root normalization.

#[derive(Debug, Clone, Copy)]
pub struct BailianModelPreset {
    pub upstream_name: &'static str,
    pub kind: &'static str,
    pub dimensions: Option<u32>,
}

const CHAT_MODELS: &[&str] = &[
    // 大语言模型（26）
    "gui-plus",
    "qwen4-max",
    "qwen-mt-lite",
    "qwen3.7-plus",
    "tongyi-intent-detect-v3",
    "qwen3-vl-plus",
    "qwen-mt-flash",
    "tongyi-xiaomi-analysis-flash",
    "glm-5.4",
    "kimi-k3.1-pro",
    "qwen-mt-plus",
    "deepseek-v4-pro-0813",
    "glm-5.3",
    "MiniMax-M2.5",
    "qwen-plus-character",
    "qwen-flash-character",
    "tongyi-xiaomi-analysis-pro",
    "qwen3.8-27b",
    "qwen3.5-35b-a3b",
    "deepseek-v4.1-flash",
    "qwen3.5-ocr",
    "qwen4-35b-a3b",
    "qwen3.8-flash",
    "qwen-vl-ocr",
    "qwen3.8-2.4t-a95b",
    "qwen3.8-max",
    // 多模态模型（5）
    "qwen-mt-uni",
    "qwen3.5-omni-plus-realtime",
    "qwen3.8-omni-flash",
    "qwen3.5-omni-plus",
    "qwen3.8-omni-flash-realtime",
];

const VISION_MODELS: &[&str] = &[
    "qwen-mt-image",
    "qwen-image-3.0",
    "happyhorse-1.0-video-edit",
    "happyhorse-1.1-r2v",
    "z-image-turbo",
    "video-style-transform",
    "happyhorse-1.1-t2v",
    "videoretalk",
    "qwen-image-3.0-pro",
    "qwen-mt-image-2.0",
    "happyhorse-1.1-i2v",
    "wanx-style-repaint-v1",
    "qwen-image-2.1-pro",
    "wanx-sketch-to-image-lite",
    "qwen-image-2.1-turbo",
    "wanx-poster-generation-v1",
    "wanx-virtualmodel",
    "wanx-x-painting",
];

const TTS_MODELS: &[&str] = &[
    // Sambert 系统音色（43）
    "sambert-zhide-v1",
    "sambert-zhida-v1",
    "sambert-zhishu-v1",
    "sambert-zhiyue-v1",
    "sambert-eva-v1",
    "sambert-beth-v1",
    "sambert-zhiye-v1",
    "sambert-zhiya-v1",
    "sambert-indah-v1",
    "sambert-cindy-v1",
    "sambert-zhiying-v1",
    "sambert-zhistella-v1",
    "sambert-perla-v1",
    "sambert-zhihao-v1",
    "sambert-zhilun-v1",
    "sambert-zhichu-v1",
    "sambert-zhimao-v1",
    "sambert-zhigui-v1",
    "sambert-zhinan-v1",
    "sambert-zhixiao-v1",
    "sambert-zhimo-v1",
    "sambert-zhiming-v1",
    "sambert-brian-v1",
    "sambert-betty-v1",
    "sambert-donna-v1",
    "sambert-zhiru-v1",
    "sambert-hanna-v1",
    "sambert-zhiqi-v1",
    "sambert-zhiting-v1",
    "sambert-zhiyuan-v1",
    "sambert-zhixiang-v1",
    "sambert-zhifei-v1",
    "sambert-zhijia-v1",
    "sambert-clara-v1",
    "sambert-waan-v1",
    "sambert-camila-v1",
    "sambert-zhiwei-v1",
    "sambert-zhijing-v1",
    "sambert-cally-v1",
    "sambert-zhimiao-emo-v1",
    "sambert-zhiqian-v1",
    "sambert-zhishuo-v1",
    "sambert-zhina-v1",
    // 其他 TTS / 声音复刻模型（8）
    "qwen3-tts-flash-realtime",
    "qwen-voice-enrollment",
    "qwen-audio-3.1-tts-plus",
    "qwen-audio-3.1-tts-next",
    "qwen3-tts-flash",
    "qwen-audio-3.1-tts-flash",
    "cosyvoice-v3.5-plus",
    "cosyvoice-v3.5-flash",
];

const ASR_MODELS: &[&str] = &[
    // Paraformer（4）
    "paraformer-v2",
    "paraformer-realtime-8k-v2",
    "paraformer-realtime-v2",
    "paraformer-8k-v2",
    // ASR / 实时语音（8）
    "qwen-audio-3.1-live",
    "fun-asr",
    "qwen3-asr-flash",
    "qwen3-asr-flash-realtime",
    "fun-asr-flash-8k-realtime",
    "fun-asr-realtime",
    "qwen3-asr-flash-filetrans",
    "fun-asr-flash-2026-06-15",
    // 语音识别 / 实时翻译 / 音频理解（9）
    "qwen-audio-3.1-realtime-flash",
    "qwen-audio-3.1-asr-flash-streaming",
    "qwen3.8-livetranslate-flash-realtime",
    "qwen-audio-3.1-asr-flash-filetrans",
    "qwen-audio-3.1-asr-flash-message",
    "qwen-audio-3.1-captioner",
    "qwen3-livetranslate-flash",
    "qwen-audio-3.1-asr-flash",
    "qwen-audio-3.1-realtime-plus",
];

const EMBEDDING_MODELS: &[&str] = &[
    "tongyi-embedding-vision-flash",
    "qwen3-vl-embedding",
    "qwen3.7-text-embedding-flash",
    "tongyi-embedding-vision-plus",
    "qwen3.7-text-embedding",
    "text-embedding-v4",
    "text-embedding-async-v2",
];

const RERANK_MODELS: &[&str] = &[
    "qwen3-rerank",
    "qwen3.7-text-rerank",
    "qwen3-vl-rerank",
];

pub fn build_bailian_presets(speech_only: bool) -> Vec<BailianModelPreset> {
    let mut out = Vec::new();
    if !speech_only {
        for name in CHAT_MODELS {
            out.push(BailianModelPreset {
                upstream_name: name,
                kind: "chat",
                dimensions: None,
            });
        }
        for name in VISION_MODELS {
            out.push(BailianModelPreset {
                upstream_name: name,
                kind: "vision",
                dimensions: None,
            });
        }
    }
    for name in TTS_MODELS {
        out.push(BailianModelPreset {
            upstream_name: name,
            kind: "tts",
            dimensions: None,
        });
    }
    for name in ASR_MODELS {
        out.push(BailianModelPreset {
            upstream_name: name,
            kind: "asr",
            dimensions: None,
        });
    }
    if !speech_only {
        for name in EMBEDDING_MODELS {
            out.push(BailianModelPreset {
                upstream_name: name,
                kind: "embedding",
                dimensions: Some(1024),
            });
        }
        for name in RERANK_MODELS {
            out.push(BailianModelPreset {
                upstream_name: name,
                kind: "rerank",
                dimensions: None,
            });
        }
    }
    out
}

pub fn bailian_api_root(base_url: Option<&str>) -> String {
    let raw = base_url
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("https://dashscope.aliyuncs.com");
    let trimmed = raw.trim_end_matches('/');
    if let Some(prefix) = trimmed.strip_suffix("/compatible-mode/v1") {
        prefix.trim_end_matches('/').to_string()
    } else if let Some(prefix) = trimmed.strip_suffix("/api/v1") {
        prefix.trim_end_matches('/').to_string()
    } else {
        trimmed.to_string()
    }
}

