# 模型池从完整配置快照建立提供商与各模态客户端。

from __future__ import annotations  # 引入 annotations，供下文使用。

from collections.abc import Mapping, Sequence  # 引入供本文件共用的 Mapping、Sequence。
from hashlib import sha256  # 引入 sha256，供下文使用。
from typing import Any  # 引入 Any，供下文使用。

from langchain_core.embeddings import Embeddings  # 引入 Embeddings，供下文使用。
from langchain_core.language_models import BaseChatModel  # 引入 BaseChatModel，供下文使用。
from langchain_core.runnables import Runnable  # 引入 Runnable，供下文使用。

from app.core.config import load_merged_env  # 引入 load_merged_env，供下文使用。
from app.core.exceptions import NotFoundError  # 引入 NotFoundError，供下文使用。
from app.core.logging import get_logger  # 获取结构化日志器。

# 引入供本文件共用的 EmbeddingSpec、ModelFactory、ModelSpec、ProviderSpec。
from .factory import EmbeddingSpec, ModelFactory, ModelSpec, ProviderSpec, RerankSpec
from .rerank import DashScopeReranker  # 引入 DashScopeReranker，供下文使用。

logger = get_logger(__name__)  # 获取结构化日志器，结果存入结构化日志器。


class ModelNotFoundError(NotFoundError):  # 定义 ModelNotFoundError 的数据结构与行为。
    """请求的模型名或内部职能绑定的模型未在 ModelRegistry 中注册（HTTP 404）"""

    code = "MODEL_NOT_FOUND"  # 设置code。
    message = "指定的模型不存在或尚未配置对应厂商密钥"  # 设置消息正文。


class ModelRegistry:  # 从目录快照解析并缓存模型客户端。
    """模型注册表：统一管理 Chat / Embedding / Reranker 实例缓存与内部职能（role）映射"""

    def __init__(  # 初始化实例持有的依赖与内部状态。
        self,  # 由 Python 传入当前实例。
        *,  # 后续参数只能按名称传入。
        factory: ModelFactory | None = None,  # 接收参数 factory，类型由签名约束。
        env: Mapping[str, str] | None = None,  # 接收参数 env，类型由签名约束。
    ) -> None:  # 使用固定值明确本项参数。
        # 运行时复用提供商适配，测试可以注入轻量替身而不访问上游。
        self._factory = factory or ModelFactory()  # 设置self._factory。
        # 每份快照读取独立服务端环境，工厂以变量名解析凭证。
        self._env: Mapping[str, str] = env if env is not None else load_merged_env()  # 设置self._env并声明其类型。
        # 先读取提供商能力再构造各模态模型，关联键使用提供商 ID。
        self._providers: dict[str, ProviderSpec] = {}  # 设置self._providers并声明其类型。
        # 聊天配置和聊天 SDK 客户端拆开，允许按需实例化。
        self._specs: dict[str, ModelSpec] = {}  # 设置self._specs并声明其类型。
        self._models: dict[str, BaseChatModel] = {}  # 设置self._models并声明其类型。
        # 向量规格额外保存维度与索引身份，逻辑模型和物理集合能稳定关联。
        self._embedding_specs: dict[str, EmbeddingSpec] = {}  # 设置self._embedding_specs并声明其类型。
        self._embeddings: dict[str, Embeddings] = {}  # 设置self._embeddings并声明其类型。
        # 重排模型按原问题与文本候选打分，使用独立于聊天的客户端类型。
        self._rerank_specs: dict[str, RerankSpec] = {}  # 设置self._rerank_specs并声明其类型。
        self._rerankers: dict[str, DashScopeReranker] = {}  # 设置self._rerankers并声明其类型。
        # 职责绑定只引用稳定模型名称，调用方可按需覆盖。
        self._roles: dict[str, str] = {}  # 设置self._roles并声明其类型。
        # 仅在完整目录装配完成后标记已初始化。
        self._initialized: bool = False  # 设置self._initialized并声明其类型。

    @property  # 由 property 为下方定义注册运行行为。
    def is_initialized(self) -> bool:  # 声明 is_initialized 入口，具体输入和返回值由签名约束。
        return self._initialized  # 返回当前实例的 _initialized。

    # 配置声明需要密钥但当前环境缺失时，跳过依赖该密钥的模型。
    def _has_required_key(self, provider_spec: ProviderSpec, target_name: str) -> bool:  # 配置声明需要密钥但当前环境缺失时，跳过依赖该密钥的模型。
        # 仅当条件成立时执行：provider_spec的 api_key_env且未满足上游访问密钥或清理边缘的字符。
        if provider_spec.api_key_env and not (provider_spec.api_key or self._env.get(provider_spec.api_key_env, "").strip()):
            logger.info(  # 记录关键运行进展。
                "跳过未配置密钥的模型",  # 提供当前调用所需的文本或标识。
                model_name=target_name,  # 提供模型名称。
                provider=provider_spec.name,  # 提供上游适配器标识。
                missing_env=provider_spec.api_key_env,  # 为调用传入 missing_env。
            )  # 结束参数声明，进入函数体。
            return False  # 返回假。
        return True  # 返回真。

    # 模型声明必须引用存在的提供商，加载时暴露配置拼写问题。
    def _require_provider(self, model_name: str, provider_name: str) -> ProviderSpec:  # 模型声明必须引用存在的提供商，加载时暴露配置拼写问题。
        provider_spec = self._providers.get(provider_name)  # 查找指定键并允许按默认值处理缺失，结果存入provider_spec。
        if provider_spec is None:  # 仅当条件成立时执行：provider_spec指向空值。
            raise ValueError(f"模型 '{model_name}' 引用了未定义的 provider '{provider_name}'")  # 抛出创建 ValueError 实例，交由上层处理。
        return provider_spec  # 返回provider_spec。

    # 数据库目录和独立实验共享同一适配逻辑。调用者交付完整快照。
    def load_config(self, raw: Mapping[str, Any], *, eager: bool = False) -> ModelRegistry:  # 数据库目录和独立实验共享同一适配逻辑。调用者交付完整快照。
        # load_config 只对新建快照调用。清空映射也支持测试重复装配。
        self._providers.clear()  # 执行 clear 步骤。
        self._specs.clear()  # 执行 clear 步骤。
        self._models.clear()  # 执行 clear 步骤。
        self._embedding_specs.clear()  # 执行 clear 步骤。
        self._embeddings.clear()  # 执行 clear 步骤。
        self._rerank_specs.clear()  # 执行 clear 步骤。
        self._rerankers.clear()  # 执行 clear 步骤。
        self._roles.clear()  # 执行 clear 步骤。

        # 提供商定义先于模型解析，避免读取尚未注册的适配器。
        for provider_name, cfg in (raw.get("providers") or {}).items():  # 逐项处理items 的结果中的 有序元组。
            self.register_provider(  # 调用 register_provider 处理当前值。
                ProviderSpec(  # 使用ProviderSpec作为当前表达式的输入。
                    name=str(provider_name),  # 为调用传入 name。
                    model_provider=str(cfg["model_provider"]),  # 为调用传入 model_provider。
                    api_key_env=str(cfg.get("api_key_env") or ""),  # 为调用传入 api_key_env。
                    base_url_env=str(cfg.get("base_url_env") or ""),  # 为调用传入 base_url_env。
                    default_base_url=str(cfg.get("default_base_url") or ""),  # 为调用传入 default_base_url。
                    base_url=str(cfg.get("base_url") or ""),  # 提供上游请求地址。
                    api_key=str(cfg.get("api_key") or ""),  # 提供上游访问密钥。
                )  # 结束 ProviderSpec 的参数列表。
            )  # 结束参数声明，进入函数体。

        # 记录缺少凭证的条目。目录库仍保留这些行，登录后可以继续管理。
        skipped_models: list[str] = []  # 设置skipped_models并声明其类型。
        for model_name, cfg in (raw.get("models") or {}).items():  # 逐项处理items 的结果中的 有序元组。
            provider_spec = self._require_provider(str(model_name), str(cfg["provider"]))  # _require_provider 的结果，结果存入provider_spec。
            if not self._has_required_key(provider_spec, str(model_name)):  # 仅当条件成立时执行：未满足_has_required_key 的结果。
                skipped_models.append(str(model_name))  # 把当前项追加到末尾。
                continue  # 结束当前项的处理并检查下一项。
            self.register_spec(  # 调用 register_spec 处理当前值。
                ModelSpec(  # 使用ModelSpec作为当前表达式的输入。
                    name=str(model_name),  # 为调用传入 name。
                    provider=provider_spec.name,  # 提供上游适配器标识。
                    temperature=float(cfg["temperature"]) if cfg.get("temperature") is not None else None,  # 提供模型采样温度。
                    max_tokens=int(cfg["max_tokens"]) if cfg.get("max_tokens") is not None else None,  # 提供生成长度的 Token 上限。
                    disable_thinking=bool(cfg.get("disable_thinking", False)),  # 提供是否关闭上游思考模式。
                    fallback_model=str(cfg["fallback_model"]) if cfg.get("fallback_model") else None,  # 为调用传入 fallback_model。
                    extra_kwargs=dict(cfg.get("extra_kwargs") or {}),  # 为调用传入 extra_kwargs。
                    upstream_name=str(cfg.get("upstream_name") or ""),  # 为调用传入 upstream_name。
                )  # 结束 ModelSpec 的参数列表。
            )  # 结束参数声明，进入函数体。

        # 构造向量规格，供 Milvus 接入时读取维度与索引分代。
        for emb_name, cfg in (raw.get("embeddings") or {}).items():  # 逐项处理items 的结果中的 有序元组。
            provider_spec = self._require_provider(str(emb_name), str(cfg["provider"]))  # _require_provider 的结果，结果存入provider_spec。
            if not self._has_required_key(provider_spec, str(emb_name)):  # 仅当条件成立时执行：未满足_has_required_key 的结果。
                skipped_models.append(str(emb_name))  # 把当前项追加到末尾。
                continue  # 结束当前项的处理并检查下一项。
            self._embedding_specs[str(emb_name)] = EmbeddingSpec(  # 创建 EmbeddingSpec 实例，结果存入self._embedding_specs[str(emb_name)]。
                name=str(emb_name),  # 为调用传入 name。
                provider=provider_spec.name,  # 提供上游适配器标识。
                dimensions=int(cfg.get("dimensions", 1024)),  # 提供向量维数。
                index_key=str(cfg.get("index_key") or emb_name),  # 提供向量索引代际键。
                upstream_name=str(cfg.get("upstream_name") or ""),  # 为调用传入 upstream_name。
            )  # 结束 EmbeddingSpec 的参数列表。

        # 重排规格登记稳定的上游标识，实际客户端可延迟创建。
        for rk_name, cfg in (raw.get("rerankers") or {}).items():  # 逐项处理items 的结果中的 有序元组。
            provider_spec = self._require_provider(str(rk_name), str(cfg["provider"]))  # _require_provider 的结果，结果存入provider_spec。
            if not self._has_required_key(provider_spec, str(rk_name)):  # 仅当条件成立时执行：未满足_has_required_key 的结果。
                skipped_models.append(str(rk_name))  # 把当前项追加到末尾。
                continue  # 结束当前项的处理并检查下一项。
            self._rerank_specs[str(rk_name)] = RerankSpec(  # 创建 RerankSpec 实例，结果存入self._rerank_specs[str(rk_name)]。
                name=str(rk_name),  # 为调用传入 name。
                provider=provider_spec.name,  # 提供上游适配器标识。
                upstream_name=str(cfg.get("upstream_name") or ""),  # 为调用传入 upstream_name。
            )  # 结束 RerankSpec 的参数列表。

        # 保留已保存的默认绑定。缺凭证时客户端调用仍会报告不可用。
        for role_name, model_name in (raw.get("roles") or {}).items():  # 逐项处理items 的结果中的 有序元组。
            if model_name:  # 仅当条件成立时执行：模型名称。
                self.bind_role(str(role_name), str(model_name))  # 调用 bind_role 处理当前值。

        # 启动预热供日志和基础诊断使用，控制台更新使用惰性构建。
        if eager:  # 仅当条件成立时执行：启动时是否预建客户端。
            self.warm_up()  # 执行 warm_up 步骤。

        self._initialized = True  # 设置self._initialized。
        logger.info(  # 记录关键运行进展。
            "LLM 模型注册表加载完成",  # 提供当前调用所需的文本或标识。
            eager=eager,  # 提供启动时是否预建客户端。
            providers=list(self._providers.keys()),  # 为调用传入 providers。
            loaded_models=self.list_models(),  # 为调用传入 loaded_models。
            loaded_embeddings=self.list_embeddings(),  # 为调用传入 loaded_embeddings。
            loaded_rerankers=self.list_rerankers(),  # 为调用传入 loaded_rerankers。
            instantiated_models=list(self._models.keys()),  # 为调用传入 instantiated_models。
            skipped_models=skipped_models,  # 为调用传入 skipped_models。
            roles=dict(self._roles),  # 为调用传入 roles。
        )  # 结束参数声明，进入函数体。
        return self  # 返回当前实例。

    # 预创建已注册客户端以提前暴露配置错误；实际模型请求仍由调用方发起。
    def warm_up(self) -> list[str]:  # 预创建已注册客户端以提前暴露配置错误；实际模型请求仍由调用方发起。
        """预实例化所有已注册规格的模型实例（Chat + Embedding + Reranker），并输出启动日志"""
        loaded: list[str] = []  # 设置loaded并声明其类型。
        for model_name, spec in self._specs.items():  # 逐项处理items 的结果中的 有序元组。
            provider_spec = self._providers[spec.provider]  # 设置provider_spec。
            self._get_or_create(model_name)  # 调用 _get_or_create 处理当前值。
            loaded.append(model_name)  # 把当前项追加到末尾。
            logger.info(  # 记录关键运行进展。
                "已实例化对话模型",  # 提供当前调用所需的文本或标识。
                model_name=model_name,  # 提供模型名称。
                provider=spec.provider,  # 提供上游适配器标识。
                sdk_provider=provider_spec.model_provider,  # 为调用传入 sdk_provider。
                temperature=spec.temperature,  # 提供模型采样温度。
                max_tokens=spec.max_tokens,  # 提供生成长度的 Token 上限。
                disable_thinking=spec.disable_thinking,  # 提供是否关闭上游思考模式。
                fallback_model=spec.fallback_model,  # 为调用传入 fallback_model。
            )  # 结束参数声明，进入函数体。

        for emb_name, emb_spec in self._embedding_specs.items():  # 逐项处理items 的结果中的 有序元组。
            self.get_embedding(emb_name)  # 读取 embedding。
            logger.info(  # 记录关键运行进展。
                "已实例化向量模型",  # 提供当前调用所需的文本或标识。
                model_name=emb_name,  # 提供模型名称。
                provider=emb_spec.provider,  # 提供上游适配器标识。
                dimensions=emb_spec.dimensions,  # 提供向量维数。
            )  # 结束参数声明，进入函数体。

        for rk_name, rk_spec in self._rerank_specs.items():  # 逐项处理items 的结果中的 有序元组。
            self.get_reranker(rk_name)  # 读取 reranker。
            logger.info(  # 记录关键运行进展。
                "已实例化重排模型",  # 提供当前调用所需的文本或标识。
                model_name=rk_name,  # 提供模型名称。
                provider=rk_spec.provider,  # 提供上游适配器标识。
            )  # 结束参数声明，进入函数体。

        return loaded  # 返回loaded。

    # 提交新的提供商规格供模型构造时解析地址和凭证。
    def register_provider(self, provider: ProviderSpec) -> None:  # 提交新的提供商规格供模型构造时解析地址和凭证。
        self._providers[provider.name] = provider  # 设置self._providers[provider.name]。

    # 登记可按需构造的聊天模型配置。
    def register_spec(self, spec: ModelSpec) -> None:  # 登记可按需构造的聊天模型配置。
        self._specs[spec.name] = spec  # 设置self._specs[spec.name]。
        self._models.pop(spec.name, None)  # 取出并从容器移除指定项。

    # 直接注册已创建客户端，适用于单测或独立实验。
    def register_model(self, model_name: str, model: BaseChatModel) -> None:  # 直接注册已创建客户端，适用于单测或独立实验。
        self._models[model_name] = model  # 设置self._models[model_name]。

    # 将应用职责关联到稳定模型 ID，角色与具体 SDK 解耦。
    def bind_role(self, role: str, model_name: str) -> None:  # 将应用职责关联到稳定模型 ID，角色与具体 SDK 解耦。
        self._roles[role] = model_name  # 设置self._roles[role]。

    # 调用时必须显式请求某一职责，缺失绑定即报告配置错误。
    def resolve_role(self, role: str) -> str:  # 调用时必须显式请求某一职责，缺失绑定即报告配置错误。
        if not role or not role.strip():  # 仅当条件成立时执行：未满足模型职责或未满足清理边缘的字符。
            raise ValueError("调用 resolve_role 时必须显式传入非空 role 名称")  # 抛出创建 ValueError 实例，交由上层处理。
        model_name = self._roles.get(role)  # 查找指定键并允许按默认值处理缺失，结果存入模型名称。
        if not model_name:  # 仅当条件成立时执行：未满足模型名称。
            raise ModelNotFoundError(f"内部职能 '{role}' 尚未配置默认模型")  # 抛出创建 ModelNotFoundError 实例，交由上层处理。
        return model_name  # 返回模型名称。

    # 确认候选模型可通过规格或缓存访问。
    def ensure_exists(self, model_name: str) -> None:  # 确认候选模型可通过规格或缓存访问。
        # 仅当条件成立时执行：未满足模型名称或模型名称不在当前实例的 _models且模型名称不在当前实例的 _specs。
        if not model_name or (model_name not in self._models and model_name not in self._specs):
            raise ModelNotFoundError(f"模型 '{model_name}' 未注册或未配置对应 API Key")  # 抛出创建 ModelNotFoundError 实例，交由上层处理。

    # 公开已注册聊天模型 ID，用于生成目录。
    def list_models(self) -> list[str]:  # 公开已注册聊天模型 ID，用于生成目录。
        return list(dict.fromkeys([*self._specs.keys(), *self._models.keys()]))  # 返回展开为列表。

    # 列出可作为向量配置的模型 ID。
    def list_embeddings(self) -> list[str]:  # 列出可作为向量配置的模型 ID。
        return list(dict.fromkeys([*self._embedding_specs.keys(), *self._embeddings.keys()]))  # 返回展开为列表。

    # 列出已注册的排序模型 ID。
    def list_rerankers(self) -> list[str]:  # 列出已注册的排序模型 ID。
        return list(dict.fromkeys([*self._rerank_specs.keys(), *self._rerankers.keys()]))  # 返回展开为列表。

    # 返回角色绑定的副本，目录调用不应修改内部状态。
    def list_roles(self) -> dict[str, str]:  # 返回角色绑定的副本，目录调用不应修改内部状态。
        return dict(self._roles)  # 返回构造键值映射。

    # 优先复用已有聊天客户端。第一次访问时由工厂创建并缓存。
    def _get_or_create(self, model_name: str) -> BaseChatModel:  # 优先复用已有聊天客户端。第一次访问时由工厂创建并缓存。
        if not model_name or not model_name.strip():  # 仅当条件成立时执行：未满足模型名称或未满足清理边缘的字符。
            raise ValueError("必须显式传入非空 model_name")  # 抛出创建 ValueError 实例，交由上层处理。

        # 重复使用同一模型 SDK，避免每个节点重新打开连接池。
        cached = self._models.get(model_name)  # 查找指定键并允许按默认值处理缺失，结果存入cached。
        if cached is not None:  # 仅当条件成立时执行：cached不指向空值。
            return cached  # 返回cached。

        spec = self._specs.get(model_name)  # 查找指定键并允许按默认值处理缺失，结果存入spec。
        if spec is None:  # 仅当条件成立时执行：spec指向空值。
            raise ModelNotFoundError(f"模型 '{model_name}' 未注册或未配置对应 API Key")  # 抛出创建 ModelNotFoundError 实例，交由上层处理。
        provider_spec = self._providers.get(spec.provider)  # 查找指定键并允许按默认值处理缺失，结果存入provider_spec。
        if provider_spec is None:  # 仅当条件成立时执行：provider_spec指向空值。
            raise ModelNotFoundError(f"模型 '{model_name}' 对应的厂商 '{spec.provider}' 未定义")  # 抛出创建 ModelNotFoundError 实例，交由上层处理。

        model = self._factory.create(spec, provider_spec, self._env)  # create 的结果，结果存入模型客户端。
        self._models[model_name] = model  # 设置self._models[model_name]。
        return model  # 返回模型客户端。

    # 在缓存客户端基础上为本次调用添加工具、模型回退和流式控制。
    def get(  # 在缓存客户端基础上为本次调用添加工具、模型回退和流式控制。
        self,  # 由 Python 传入当前实例。
        model_name: str,  # 传入模型名称。
        *,  # 后续参数只能按名称传入。
        tools: Sequence[Any] | None = None,  # 传入可绑定的工具集合。
        disable_streaming: bool = False,  # 接收参数 disable_streaming，类型由签名约束。
        with_fallback: bool = True,  # 接收参数 with_fallback，类型由签名约束。
    ) -> BaseChatModel | Runnable[Any, Any]:  # 使用Any作为当前表达式的输入。
        if not model_name or not model_name.strip():  # 仅当条件成立时执行：未满足模型名称或未满足清理边缘的字符。
            raise ValueError("调用 ModelRegistry.get 时必须显式传入非空 model_name")  # 抛出创建 ValueError 实例，交由上层处理。

        base_model = self._get_or_create(model_name)  # _get_or_create 的结果，结果存入base_model。
        if disable_streaming and hasattr(base_model, "disable_streaming") and callable(getattr(base_model, "model_copy", None)):
            # 真正关闭底层 SDK 流式传输，避免结构化判定在空首包上触发流式 JSON 解析异常。
            base_model = base_model.model_copy(update={"disable_streaming": True})
        result: BaseChatModel | Runnable[Any, Any] = (  # 设置result并声明其类型。
            base_model.bind_tools(list(tools)) if tools else base_model  # 使用list作为当前表达式的输入。
        )  # 结束参数声明，进入函数体。

        spec = self._specs.get(model_name)  # 查找指定键并允许按默认值处理缺失，结果存入spec。
        if (  # 仅当条件成立时执行：with_fallback且spec不指向空值且spec的 fallback_model且spec的 fallback_model不同于模型名…。
            with_fallback  # 使用with_fallback作为当前表达式的输入。
            and spec is not None  # 本条件也必须满足才能进入该分支。
            and spec.fallback_model  # 本条件也必须满足才能进入该分支。
            and spec.fallback_model != model_name  # 本条件也必须满足才能进入该分支。
            and (spec.fallback_model in self._specs or spec.fallback_model in self._models)  # 本条件也必须满足才能进入该分支。
        ):  # 结束参数声明，进入函数体。
            # 回退也绑定同一组工具，避免切到备用模型后丢失工具能力。
            backup_base = self._get_or_create(spec.fallback_model)  # _get_or_create 的结果，结果存入backup_base。
            backup_runnable: BaseChatModel | Runnable[Any, Any] = (  # 设置backup_runnable并声明其类型。
                backup_base.bind_tools(list(tools)) if tools else backup_base  # 使用list作为当前表达式的输入。
            )  # 结束参数声明，进入函数体。
            result = result.with_fallbacks([backup_runnable])  # with_fallbacks 的结果，结果存入result。

        if disable_streaming:  # 仅当条件成立时执行：disable_streaming。
            # LangGraph SSE 翻译器读此标签来屏蔽结构化内部输出。
            result = result.with_config({"tags": ["nostream"]})  # with_config 的结果，结果存入result。

        return result  # 返回result。

    # 先解析职责绑定，再使用与具体模型相同的获取流程。
    def get_by_role(  # 先解析职责绑定，再使用与具体模型相同的获取流程。
        self,  # 由 Python 传入当前实例。
        role: str,  # 传入模型职责。
        *,  # 后续参数只能按名称传入。
        tools: Sequence[Any] | None = None,  # 传入可绑定的工具集合。
        disable_streaming: bool = False,  # 接收参数 disable_streaming，类型由签名约束。
        with_fallback: bool = True,  # 接收参数 with_fallback，类型由签名约束。
    ) -> BaseChatModel | Runnable[Any, Any]:  # 使用Any作为当前表达式的输入。
        model_name = self.resolve_role(role)  # resolve_role 的结果，结果存入模型名称。
        return self.get(  # 返回查找指定键并允许按默认值处理缺失。
            model_name,  # 为返回值组装当前分项。
            tools=tools,  # 提供可绑定的工具集合。
            disable_streaming=disable_streaming,  # 控制内部模型结果是否跳过流式输出。
            with_fallback=with_fallback,  # 控制模型请求失败时是否允许改用备用模型。
        )  # 结束 self.get 的参数列表。

    def embedding_index_key(self, model_name: str) -> str:  # 声明 embedding_index_key 入口，具体输入和返回值由签名约束。
        # 用模型行身份隔离同名的新旧索引。它与客户端来自同一注册表快照。
        spec = self._embedding_specs.get(model_name)  # 查找指定键并允许按默认值处理缺失，结果存入spec。
        if spec is None:  # 仅当条件成立时执行：spec指向空值。
            raise ModelNotFoundError(f"向量模型 '{model_name}' 不可用")  # 抛出创建 ModelNotFoundError 实例，交由上层处理。
        return spec.index_key  # 返回向量索引代际键。

    def embedding_connection_key(self, model_name: str) -> bytes:  # 声明 embedding_connection_key 入口，具体输入和返回值由签名约束。
        # 密钥轮换需要换客户端，物理索引空间可以继续使用。摘要仅作进程内缓存键。
        provider = self._providers[self._embedding_specs[model_name].provider]  # 设置上游适配器标识。
        key, url = self._factory.resolve_auth(provider, self._env)
        return sha256(f"{url}\0{key}".encode()).digest()  # 返回digest 的结果。

    # 从向量规格和提供商配置创建并缓存 Embeddings。
    def get_embedding(self, model_name: str) -> Embeddings:  # 从向量规格和提供商配置创建并缓存 Embeddings。
        """按显式模型名获取向量模型实例"""
        if not model_name or not model_name.strip():  # 仅当条件成立时执行：未满足模型名称或未满足清理边缘的字符。
            raise ValueError("调用 get_embedding 时必须显式传入 model_name")  # 抛出创建 ValueError 实例，交由上层处理。
        # 固定向量模型客户端，避免重复构造同一个向量空间的 SDK。
        cached = self._embeddings.get(model_name)  # 查找指定键并允许按默认值处理缺失，结果存入cached。
        if cached is not None:  # 仅当条件成立时执行：cached不指向空值。
            return cached  # 返回cached。

        spec = self._embedding_specs.get(model_name)  # 查找指定键并允许按默认值处理缺失，结果存入spec。
        if spec is None:  # 仅当条件成立时执行：spec指向空值。
            raise ModelNotFoundError(f"向量模型 '{model_name}' 未注册或未配置对应 API Key")  # 抛出创建 ModelNotFoundError 实例，交由上层处理。
        provider_spec = self._providers[spec.provider]  # 设置provider_spec。
        embedding = self._factory.create_embedding(spec, provider_spec, self._env)  # 组装 embedding，结果存入embedding。
        self._embeddings[model_name] = embedding  # 设置self._embeddings[model_name]。
        return embedding  # 返回embedding。

    # 固定在解析后的模型 ID 上取得向量客户端。
    def get_embedding_by_role(self, role: str) -> Embeddings:  # 固定在解析后的模型 ID 上取得向量客户端。
        return self.get_embedding(self.resolve_role(role))  # 返回读取 embedding。

    # 从重排规格创建可复用的提供商排序客户端。
    def get_reranker(self, model_name: str) -> DashScopeReranker:  # 从重排规格创建可复用的提供商排序客户端。
        """按显式模型名获取重排模型客户端"""
        if not model_name or not model_name.strip():  # 仅当条件成立时执行：未满足模型名称或未满足清理边缘的字符。
            raise ValueError("调用 get_reranker 时必须显式传入 model_name")  # 抛出创建 ValueError 实例，交由上层处理。
        # 重排适配器拥有可复用的异步连接池，应用关闭时统一释放。
        cached = self._rerankers.get(model_name)  # 查找指定键并允许按默认值处理缺失，结果存入cached。
        if cached is not None:  # 仅当条件成立时执行：cached不指向空值。
            return cached  # 返回cached。

        spec = self._rerank_specs.get(model_name)  # 查找指定键并允许按默认值处理缺失，结果存入spec。
        if spec is None:  # 仅当条件成立时执行：spec指向空值。
            raise ModelNotFoundError(f"重排模型 '{model_name}' 未注册或未配置对应 API Key")  # 抛出创建 ModelNotFoundError 实例，交由上层处理。
        provider_spec = self._providers[spec.provider]  # 设置provider_spec。
        reranker = self._factory.create_reranker(spec, provider_spec, self._env)  # 组装 reranker，结果存入reranker。
        self._rerankers[model_name] = reranker  # 设置self._rerankers[model_name]。
        return reranker  # 返回reranker。

    # 通过角色绑定取得排序客户端。
    def get_reranker_by_role(self, role: str) -> DashScopeReranker:  # 通过角色绑定取得排序客户端。
        return self.get_reranker(self.resolve_role(role))  # 返回读取 reranker。

    # 释放注册表管理的重排 HTTP 客户端。
    async def aclose(self) -> None:  # 释放注册表管理的重排 HTTP 客户端。
        """应用关闭时释放重排客户端的 HTTP 长连接池"""
        for reranker in self._rerankers.values():  # 逐项处理values 的结果中的 reranker。
            await reranker.aclose()  # 等待关闭异步资源完成。
