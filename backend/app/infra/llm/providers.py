# 提供商适配规则由服务端控制。每个平台声明独立标识、默认地址与支持模态，底层构造委派给策略表。

from dataclasses import dataclass

from .factory import ProviderSpec
from .roles import ModelKind


@dataclass(frozen=True, slots=True)
class ProviderAdapter:
    spec: ProviderSpec
    label: str
    kinds: tuple[ModelKind, ...]


# 角色和控制台共享这份能力约束，避免用户选择平台不支持的模态。
PROVIDERS: dict[str, ProviderAdapter] = {
    "ollama": ProviderAdapter(
        ProviderSpec(
            "ollama",
            "ollama",
            base_url_env="OLLAMA_BASE_URL",
            default_base_url="http://127.0.0.1:11434",
        ),
        "Ollama",
        ("chat", "embedding"),
    ),
    "dashscope": ProviderAdapter(
        ProviderSpec(
            "dashscope",
            "dashscope",
            "DASHSCOPE_API_KEY",
            "DASHSCOPE_BASE_URL",
            "https://dashscope.aliyuncs.com/compatible-mode/v1",
        ),
        "DashScope",
        ("chat", "embedding", "rerank"),
    ),
    "openai": ProviderAdapter(
        ProviderSpec(
            "openai",
            "openai",
            "OPENAI_API_KEY",
            "OPENAI_BASE_URL",
            "https://api.openai.com/v1",
        ),
        "OpenAI",
        ("chat", "embedding"),
    ),
    "deepseek": ProviderAdapter(
        ProviderSpec(
            "deepseek",
            "deepseek",
            "DEEPSEEK_API_KEY",
            "DEEPSEEK_BASE_URL",
            "https://api.deepseek.com",
        ),
        "DeepSeek",
        ("chat",),
    ),
}
