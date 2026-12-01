# 提供商适配规则由服务端控制。提供商定义协议和默认连接，管理员可为单个模型覆盖连接。

from dataclasses import dataclass  # 引入 dataclass，供下文使用。

from .factory import ProviderSpec  # 引入 ProviderSpec，供下文使用。
from .roles import ModelKind  # 引入 ModelKind，供下文使用。


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class ProviderAdapter:  # 定义 ProviderAdapter 的数据结构与行为。
    spec: ProviderSpec  # 声明spec的类型约束。
    label: str  # 声明label的类型约束。
    kinds: tuple[ModelKind, ...]  # 声明kinds的类型约束。


# 角色和控制台共享这份能力约束，避免用户选择上游 SDK 无法处理的模态。
PROVIDERS = {  # 设置PROVIDERS。
    # 为调用传入 base_url_env。
    "ollama": ProviderAdapter(ProviderSpec("ollama", "ollama", base_url_env="OLLAMA_BASE_URL", default_base_url="http://127.0.0.1:11434"), "Ollama", ("chat", "embedding")),
    "dashscope": ProviderAdapter(  # 将dashscope加入当前映射。
        ProviderSpec(  # 使用ProviderSpec作为当前表达式的输入。
            "dashscope", "openai", "DASHSCOPE_API_KEY", "DASHSCOPE_BASE_URL",  # 附加这行文字到当前模板或固定值。
            "https://dashscope.aliyuncs.com/compatible-mode/v1",  # 附加这行文字到当前模板或固定值。
        ),  # 结束 ProviderSpec 的参数列表。
        "DashScope",  # 附加这行文字到当前模板或固定值。
        ("chat", "embedding", "rerank"),  # 附加这行文字到当前模板或固定值。
    ),  # 结束 ProviderAdapter 的参数列表。
    "openai": ProviderAdapter(  # 将openai加入当前映射。
        # 附加这行文字到当前模板或固定值。
        ProviderSpec("openai", "openai", "OPENAI_API_KEY", "OPENAI_BASE_URL", "https://api.openai.com/v1"), "OpenAI", ("chat", "embedding"),
    ),  # 结束 ProviderAdapter 的参数列表。
    "deepseek": ProviderAdapter(  # 将deepseek加入当前映射。
        ProviderSpec("deepseek", "openai", "DEEPSEEK_API_KEY", "DEEPSEEK_BASE_URL", "https://api.deepseek.com"),  # 附加这行文字到当前模板或固定值。
        "DeepSeek", ("chat",),  # 附加这行文字到当前模板或固定值。
    ),  # 结束 ProviderAdapter 的参数列表。
}  # 结束当前键值映射。
