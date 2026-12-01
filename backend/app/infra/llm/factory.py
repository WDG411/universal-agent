# 负责创建各提供商的对话、向量和重排客户端。注册表提供声明规格，工厂负责 SDK 参数差异。

from __future__ import annotations  # 引入 annotations，供下文使用。

from collections.abc import Callable, Mapping  # 引入供本文件共用的 Callable、Mapping。
from dataclasses import dataclass, field  # 引入供本文件共用的 dataclass、field。
from typing import Any  # 引入 Any，供下文使用。

from langchain.chat_models import init_chat_model  # 引入 init_chat_model，供下文使用。
from langchain_core.embeddings import Embeddings  # 引入 Embeddings，供下文使用。
from langchain_core.language_models import BaseChatModel  # 引入 BaseChatModel，供下文使用。
from langchain_ollama import OllamaEmbeddings  # 引入 OllamaEmbeddings，供下文使用。
from langchain_openai import OpenAIEmbeddings  # 引入 OpenAIEmbeddings，供下文使用。

from .rerank import DashScopeReranker  # 引入 DashScopeReranker，供下文使用。


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class ProviderSpec:  # 定义 ProviderSpec 的数据结构与行为。
    """单个模型厂商的连接声明（由适配层声明）"""

    name: str  # 声明name的类型约束。
    model_provider: str  # 声明model_provider的类型约束。
    api_key_env: str = ""  # 设置api_key_env并声明其类型。
    base_url_env: str = ""  # 设置base_url_env并声明其类型。
    # 环境变量可覆盖官方端点。默认地址确保凭证交给正确的提供商。
    default_base_url: str = ""  # 设置default_base_url并声明其类型。
    # 自定义连接在目录刷新时解析。密钥不进入对象 repr 或结构化日志。
    base_url: str = ""  # 设置上游请求地址并声明其类型。
    api_key: str = field(default="", repr=False)  # 为上游访问密钥调用 field 处理当前值。


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class ModelSpec:  # 定义 ModelSpec 的数据结构与行为。
    """单个对话模型的声明式规格（来自模型目录）"""

    name: str  # 声明name的类型约束。
    provider: str  # 声明上游适配器标识的类型约束。
    temperature: float | None = None  # 设置模型采样温度并声明其类型。
    max_tokens: int | None = None  # 设置生成长度的 Token 上限并声明其类型。
    disable_thinking: bool = False  # 设置是否关闭上游思考模式并声明其类型。
    fallback_model: str | None = None  # 设置fallback_model并声明其类型。
    extra_kwargs: dict[str, Any] = field(default_factory=dict)  # 为extra_kwargs调用 field 处理当前值。
    upstream_name: str = ""  # 设置upstream_name并声明其类型。


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class EmbeddingSpec:  # 定义 EmbeddingSpec 的数据结构与行为。
    """向量模型声明式规格（来自模型目录）"""

    name: str  # 声明name的类型约束。
    provider: str  # 声明上游适配器标识的类型约束。
    dimensions: int = 1024  # 设置向量维数并声明其类型。
    # 模型行的独立身份参与物理向量集合的命名。
    index_key: str = ""  # 设置向量索引代际键并声明其类型。
    upstream_name: str = ""  # 设置upstream_name并声明其类型。


@dataclass(frozen=True, slots=True)  # 生成数据结构的初始化方法，并按声明约束实例。
class RerankSpec:  # 定义 RerankSpec 的数据结构与行为。
    """重排模型声明式规格（来自模型目录）"""

    name: str  # 声明name的类型约束。
    provider: str  # 声明上游适配器标识的类型约束。
    upstream_name: str = ""  # 设置upstream_name并声明其类型。


ProviderAdapter = Callable[[ModelSpec, dict[str, Any]], dict[str, Any]]  # 设置ProviderAdapter。


# 把通用配置转换为 Ollama 接受的思考与输出长度参数。
def _adapt_ollama_kwargs(spec: ModelSpec, kwargs: dict[str, Any]) -> dict[str, Any]:  # 把通用配置转换为 Ollama 接受的思考与输出长度参数。
    """Ollama 适配策略：映射 num_predict 与 reasoning 参数"""
    if spec.max_tokens is not None:  # 仅当条件成立时执行：生成长度的 Token 上限不指向空值。
        kwargs["num_predict"] = spec.max_tokens  # 设置kwargs['num_predict']。
    if spec.disable_thinking:  # 仅当条件成立时执行：是否关闭上游思考模式。
        kwargs["reasoning"] = False  # 设置kwargs['reasoning']。
    return kwargs  # 返回具名参数。


# 按 OpenAI 兼容客户端的参数形状保留配置及提供商扩展。
def _adapt_openai_compatible_kwargs(spec: ModelSpec, kwargs: dict[str, Any]) -> dict[str, Any]:  # 按 OpenAI 兼容客户端的参数形状保留配置及提供商扩展。
    """DeepSeek / OpenAI 兼容厂商适配策略：映射 max_tokens 与 extra_body"""
    if spec.max_tokens is not None:  # 仅当条件成立时执行：生成长度的 Token 上限不指向空值。
        kwargs["max_tokens"] = spec.max_tokens  # 设置kwargs['max_tokens']。
    if spec.disable_thinking:  # 仅当条件成立时执行：是否关闭上游思考模式。
        extra_body = dict(kwargs.get("extra_body") or {})  # 构造键值映射，结果存入extra_body。
        extra_body.setdefault("thinking", {"type": "disabled"})  # 用缺省值初始化映射键。
        kwargs["extra_body"] = extra_body  # 设置kwargs['extra_body']。
    return kwargs  # 返回具名参数。


_PROVIDER_ADAPTERS: dict[str, ProviderAdapter] = {  # 设置_PROVIDER_ADAPTERS并声明其类型。
    "ollama": _adapt_ollama_kwargs,  # 将ollama加入当前映射。
    "deepseek": _adapt_openai_compatible_kwargs,  # 将deepseek加入当前映射。
    "openai": _adapt_openai_compatible_kwargs,  # 将openai加入当前映射。
}  # 结束当前键值映射。


class ModelFactory:  # 定义 ModelFactory 的数据结构与行为。
    """无状态模型工厂：根据声明式规格 + 环境变量构造 Chat / Embedding / Reranker"""

    # 从合并环境中查找规格引用的地址和凭证，模型配置文件只存这些变量名。
    @staticmethod  # 由 staticmethod 为下方定义注册运行行为。
    def _resolve_auth(  # 声明 _resolve_auth 入口，具体输入和返回值由签名约束。
        provider_spec: ProviderSpec,  # 接收参数 provider_spec，类型由签名约束。
        env: Mapping[str, str],  # 接收参数 env，类型由签名约束。
    ) -> tuple[str, str]:  # 使用str作为当前表达式的输入。
        api_key = env.get(provider_spec.api_key_env, "").strip() if provider_spec.api_key_env else ""  # 按当前条件为上游访问密钥选择对应值。
        base_url = env.get(provider_spec.base_url_env, "").strip() if provider_spec.base_url_env else ""  # 按当前条件为上游请求地址选择对应值。
        return provider_spec.api_key or api_key, provider_spec.base_url or base_url or provider_spec.default_base_url  # 返回有序元组。

    # 将提供商默认值和模型覆盖组合成适当的聊天客户端。
    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    def create(  # 声明 create 入口，具体输入和返回值由签名约束。
        cls,  # 接收参数 cls，类型由签名约束。
        spec: ModelSpec,  # 接收参数 spec，类型由签名约束。
        provider_spec: ProviderSpec,  # 接收参数 provider_spec，类型由签名约束。
        env: Mapping[str, str],  # 接收参数 env，类型由签名约束。
    ) -> BaseChatModel:  # 使用BaseChatModel作为当前表达式的输入。
        kwargs: dict[str, Any] = {  # 设置具名参数并声明其类型。
            "model": spec.upstream_name or spec.name,  # 将模型客户端加入当前映射。
            "model_provider": provider_spec.model_provider,  # 将model_provider加入当前映射。
            **spec.extra_kwargs,  # 将附加键值展开到调用或映射中。
        }  # 结束当前键值映射。
        if spec.temperature is not None:  # 仅当条件成立时执行：模型采样温度不指向空值。
            kwargs["temperature"] = spec.temperature  # 设置kwargs['temperature']。

        api_key, base_url = cls._resolve_auth(provider_spec, env)  # _resolve_auth 的结果，结果存入(api_key, base_url)。
        if base_url:  # 仅当条件成立时执行：上游请求地址。
            kwargs["base_url"] = base_url  # 设置kwargs['base_url']。
        if api_key:  # 仅当条件成立时执行：上游访问密钥。
            if provider_spec.model_provider == "ollama":  # 仅当条件成立时执行：provider_spec的 model_provider等于「ollama」。
                kwargs["client_kwargs"] = {"headers": {"Authorization": f"Bearer {api_key}"}}  # 设置kwargs['client_kwargs']。
            else:  # 处理前述条件未命中的分支。
                kwargs["api_key"] = api_key  # 设置kwargs['api_key']。

        adapter = _PROVIDER_ADAPTERS.get(provider_spec.model_provider)  # 查找指定键并允许按默认值处理缺失，结果存入adapter。
        if adapter is not None:  # 仅当条件成立时执行：adapter不指向空值。
            kwargs = adapter(spec, kwargs)  # adapter 的结果，结果存入具名参数。
        elif spec.max_tokens is not None:  # 仅当条件成立时执行：生成长度的 Token 上限不指向空值。
            kwargs["max_tokens"] = spec.max_tokens  # 设置kwargs['max_tokens']。

        return init_chat_model(**kwargs)  # 返回init_chat_model 的结果。

    # 按提供商实现选择向量客户端并传递声明中的向量维度。
    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    def create_embedding(  # 声明 create_embedding 入口，具体输入和返回值由签名约束。
        cls,  # 接收参数 cls，类型由签名约束。
        spec: EmbeddingSpec,  # 接收参数 spec，类型由签名约束。
        provider_spec: ProviderSpec,  # 接收参数 provider_spec，类型由签名约束。
        env: Mapping[str, str],  # 接收参数 env，类型由签名约束。
    ) -> Embeddings:  # 使用Embeddings作为当前表达式的输入。
        api_key, base_url = cls._resolve_auth(provider_spec, env)  # _resolve_auth 的结果，结果存入(api_key, base_url)。
        if provider_spec.model_provider == "ollama":  # 仅当条件成立时执行：provider_spec的 model_provider等于「ollama」。
            kwargs: dict[str, Any] = {  # 设置具名参数并声明其类型。
                "model": spec.upstream_name or spec.name,  # 将模型客户端加入当前映射。
                "dimensions": spec.dimensions,  # 将向量维数加入当前映射。
            }  # 结束当前键值映射。
            if api_key:  # 仅当条件成立时执行：上游访问密钥。
                kwargs["client_kwargs"] = {"headers": {"Authorization": f"Bearer {api_key}"}}  # 设置kwargs['client_kwargs']。
            if base_url:  # 仅当条件成立时执行：上游请求地址。
                kwargs["base_url"] = base_url  # 设置kwargs['base_url']。
            return OllamaEmbeddings(**kwargs)  # 返回创建 OllamaEmbeddings 实例。

        if provider_spec.model_provider == "openai":  # 仅当条件成立时执行：provider_spec的 model_provider等于「openai」。
            kwargs = {  # 设置具名参数。
                "model": spec.upstream_name or spec.name,  # 将模型客户端加入当前映射。
                "dimensions": spec.dimensions,  # 将向量维数加入当前映射。
                # 必须关闭本地 tiktoken 预分词（百炼等 OpenAI 兼容 Embeddings 仅接受字符串数组）
                "check_embedding_ctx_length": False,  # 将check_embedding_ctx_length加入当前映射。
                "chunk_size": 10,  # 将分块长度加入当前映射。
            }  # 结束当前键值映射。
            if api_key:  # 仅当条件成立时执行：上游访问密钥。
                kwargs["api_key"] = api_key  # 设置kwargs['api_key']。
            if base_url:  # 仅当条件成立时执行：上游请求地址。
                kwargs["base_url"] = base_url  # 设置kwargs['base_url']。
            return OpenAIEmbeddings(**kwargs)  # 返回创建 OpenAIEmbeddings 实例。

        raise ValueError(f"暂不支持为厂商 '{provider_spec.model_provider}' 创建 Embedding 模型")  # 抛出创建 ValueError 实例，交由上层处理。

    # 创建需要单独 HTTP 调用的排序适配器。
    @classmethod  # 由 classmethod 为下方定义注册运行行为。
    def create_reranker(  # 声明 create_reranker 入口，具体输入和返回值由签名约束。
        cls,  # 接收参数 cls，类型由签名约束。
        spec: RerankSpec,  # 接收参数 spec，类型由签名约束。
        provider_spec: ProviderSpec,  # 接收参数 provider_spec，类型由签名约束。
        env: Mapping[str, str],  # 接收参数 env，类型由签名约束。
    ) -> DashScopeReranker:  # 使用DashScopeReranker作为当前表达式的输入。
        api_key, base_url = cls._resolve_auth(provider_spec, env)  # _resolve_auth 的结果，结果存入(api_key, base_url)。
        return DashScopeReranker(  # 返回创建 DashScopeReranker 实例。
            model_name=spec.upstream_name or spec.name,  # 提供模型名称。
            api_key=api_key,  # 提供上游访问密钥。
            base_url=base_url or "https://dashscope.aliyuncs.com/compatible-mode/v1",  # 提供上游请求地址。
        )  # 结束 DashScopeReranker 的参数列表。
