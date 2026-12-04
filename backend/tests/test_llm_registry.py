# 验证模型配置到实际客户端的装配过程。测试注入替身工厂和内存配置，避免请求外部模型。

from typing import Any  # 引入 Any，供下文使用。
from unittest.mock import MagicMock, patch  # 在测试范围内替换外部依赖。

from langchain_core.runnables import RunnableLambda  # 引入 RunnableLambda，供下文使用。
import pytest  # 声明测试用例、断言辅助和 fixtures。

from app.infra.llm import (  # 从 app.infra.llm 引入下面这组依赖。
    ModelFactory,  # 补全当前多行表达式的组成项。
    ModelNotFoundError,  # 补全当前多行表达式的组成项。
    ModelRegistry,  # 补全当前多行表达式的组成项。
    ModelSpec,  # 补全当前多行表达式的组成项。
    ProviderSpec,  # 补全当前多行表达式的组成项。
    get_chat_model,  # 补全当前多行表达式的组成项。
    get_role_model,  # 补全当前多行表达式的组成项。
)  # 结束本组导入项。


# 读取配置时解析环境变量引用。缺少必需凭证的提供商模型应被过滤。
def test_registry_loads_configuration_with_env_secrets_and_skips_unconfigured_keys():  # 读取配置时解析环境变量引用。缺少必需凭证的提供商模型应被过滤。
    """验证模型配置与服务端环境协作：有 Key 的厂商自动激活，无 Key 的厂商自动跳过"""
    configuration = {'providers': {'ollama': {'model_provider': 'ollama', 'base_url_env': 'OLLAMA_BASE_URL'},  # 设置configuration。
                   'deepseek': {'model_provider': 'deepseek', 'api_key_env': 'DEEPSEEK_API_KEY'},  # 将deepseek加入当前映射。
                   'dashscope': {'model_provider': 'openai',  # 将dashscope加入当前映射。
                                 'api_key_env': 'DASHSCOPE_API_KEY',  # 将api_key_env加入当前映射。
                                 'base_url_env': 'DASHSCOPE_BASE_URL'}},  # 将base_url_env加入当前映射。
     'models': {'qwen3.5:4b': {'provider': 'ollama'},  # 将models加入当前映射。
                'deepseek-chat': {'provider': 'deepseek'},  # 将deepseek-chat加入当前映射。
                'qwen-plus': {'provider': 'dashscope'}},  # 将qwen-plus加入当前映射。
     'roles': {'normal': 'qwen3.5:4b', 'router': 'qwen3.5:4b'}}  # 将roles加入当前映射。

    env_only_ollama = {  # 设置env_only_ollama。
        "OLLAMA_BASE_URL": "http://127.0.0.1:11434",  # 将OLLAMA_BASE_URL加入当前映射。
        "DEEPSEEK_API_KEY": "",  # 将DEEPSEEK_API_KEY加入当前映射。
        "DASHSCOPE_API_KEY": "",  # 将DASHSCOPE_API_KEY加入当前映射。
    }  # 结束当前键值映射。
    reg_local = ModelRegistry(env=env_only_ollama).load_config(configuration)  # load_config 的结果，结果存入reg_local。
    assert reg_local.list_models() == ["qwen3.5:4b"]  # 验证list_models 的结果等于有序列表。
    assert reg_local.resolve_role("normal") == "qwen3.5:4b"  # 验证resolve_role 的结果等于「qwen3.5:4b」。
    assert reg_local.resolve_role("router") == "qwen3.5:4b"  # 验证resolve_role 的结果等于「qwen3.5:4b」。

    # 一旦 .env 补齐了 DEEPSEEK_API_KEY 与 DASHSCOPE_API_KEY，对应模型自动激活进 Map
    env_all = {  # 设置env_all。
        "OLLAMA_BASE_URL": "http://127.0.0.1:11434",  # 将OLLAMA_BASE_URL加入当前映射。
        "DEEPSEEK_API_KEY": "sk-deepseek-demo",  # 将DEEPSEEK_API_KEY加入当前映射。
        "DASHSCOPE_API_KEY": "sk-dashscope-demo",  # 将DASHSCOPE_API_KEY加入当前映射。
        "DASHSCOPE_BASE_URL": "https://dashscope.aliyuncs.com/compatible-mode/v1",  # 将DASHSCOPE_BASE_URL加入当前映射。
    }  # 结束当前键值映射。
    reg_all = ModelRegistry(env=env_all).load_config(configuration)  # load_config 的结果，结果存入reg_all。
    assert set(reg_all.list_models()) == {"qwen3.5:4b", "deepseek-chat", "qwen-plus"}  # 验证设置标志或创建去重集合等于去重集合。


# 检查同一声明在不同 SDK 的参数名称和嵌套位置都正确。
def test_factory_strategy_adapts_thinking_and_max_tokens_per_provider():  # 检查同一声明在不同 SDK 的参数名称和嵌套位置都正确。
    """验证 ModelFactory 的厂商策略：Ollama 映射 reasoning/num_predict，DeepSeek 映射 extra_body/max_tokens"""
    captured: list[dict[str, Any]] = []  # 设置captured并声明其类型。

    def fake_init_chat_model(**kwargs: Any):  # 声明 fake_init_chat_model 入口，具体输入和返回值由签名约束。
        captured.append(kwargs)  # 把当前项追加到末尾。
        return MagicMock()  # 返回创建 MagicMock 实例。

    with patch("app.infra.llm.factory.init_chat_model", side_effect=fake_init_chat_model):  # 在受控上下文中patch 的结果，退出时自动清理。
        ModelFactory.create(  # 调用 create 处理当前值。
            ModelSpec(name="qwen3.5:4b", provider="ollama", max_tokens=512, disable_thinking=True),  # 提供生成长度的 Token 上限。
            ProviderSpec(name="ollama", model_provider="ollama", base_url_env="OLLAMA_BASE_URL"),  # 为调用传入 name。
            {"OLLAMA_BASE_URL": "http://127.0.0.1:11434"},  # 提供当前调用所需的文本或标识。
        )  # 上下文全部进入后执行下面的步骤。
        ModelFactory.create(  # 调用 create 处理当前值。
            ModelSpec(name="deepseek-chat", provider="deepseek", max_tokens=1024, disable_thinking=True),  # 提供生成长度的 Token 上限。
            ProviderSpec(name="deepseek", model_provider="deepseek", api_key_env="DEEPSEEK_API_KEY"),  # 为调用传入 name。
            {"DEEPSEEK_API_KEY": "sk-ds"},  # 提供当前调用所需的文本或标识。
        )  # 上下文全部进入后执行下面的步骤。

    assert captured[0]["model_provider"] == "ollama"  # 验证captured中指定的项中指定的项等于「ollama」。
    assert captured[0]["num_predict"] == 512  # 验证captured中指定的项中指定的项等于512。
    assert captured[0]["reasoning"] is False  # 验证captured中指定的项中指定的项指向假。
    assert "temperature" not in captured[0]  # 验证「temperature」不在captured中指定的项。
    assert "extra_body" not in captured[0]  # 验证「extra_body」不在captured中指定的项。

    assert captured[1]["model_provider"] == "deepseek"  # 验证captured中指定的项中指定的项等于「deepseek」。
    assert captured[1]["max_tokens"] == 1024  # 验证captured中指定的项中指定的项等于1024。
    assert captured[1]["extra_body"] == {"thinking": {"type": "disabled"}}  # 验证captured中指定的项中指定的项等于键值映射。
    assert "temperature" not in captured[1]  # 验证「temperature」不在captured中指定的项。
    assert captured[1]["api_key"] == "sk-ds"  # 验证captured中指定的项中指定的项等于「sk-ds」。


# 未知模型报稳定错误，避免退回不透明的默认值。
def test_registry_unknown_model_raises_404():  # 未知模型报稳定错误，避免退回不透明的默认值。
    reg = ModelRegistry(env={})  # 创建 ModelRegistry 实例，结果存入reg。
    with pytest.raises(ModelNotFoundError) as exc_info:  # 在受控上下文中raises 的结果，退出时自动清理。
        reg.ensure_exists("ghost-model")  # 调用 ensure_exists 处理当前值。
    assert exc_info.value.status_code == 404  # 验证HTTP 状态码等于404。
    assert exc_info.value.code == "MODEL_NOT_FOUND"  # 验证exc_info的 value的 code等于「MODEL_NOT_FOUND」。


# 覆盖按模型名复用客户端、职责解析与可选回退组合。
def test_registry_caches_by_model_name_and_resolves_roles_with_fallback_and_nostream():  # 覆盖按模型名复用客户端、职责解析与可选回退组合。
    """验证 Map 以模型名为 key 缓存实例，职能查询走同一张 Map，且 tools 在 with_fallbacks 前绑定"""
    configuration = {'providers': {'ollama': {'model_provider': 'ollama', 'base_url_env': 'OLLAMA_BASE_URL'}},  # 设置configuration。
     'models': {'primary-model': {'provider': 'ollama', 'fallback_model': 'backup-model'},  # 将models加入当前映射。
                'backup-model': {'provider': 'ollama'}},  # 将backup-model加入当前映射。
     'roles': {'normal': 'primary-model', 'router': 'backup-model'}}  # 将roles加入当前映射。

    reg = ModelRegistry(env={"OLLAMA_BASE_URL": "http://127.0.0.1:11434"}).load_config(configuration)  # load_config 的结果，结果存入reg。
    bound_calls: list[str] = []  # 设置bound_calls并声明其类型。

    def fake_init_chat_model(**kwargs: Any):  # 声明 fake_init_chat_model 入口，具体输入和返回值由签名约束。
        model_name = kwargs["model"]  # 设置模型名称。
        runnable = RunnableLambda(lambda x: f"{model_name}:{x}")  # 创建 RunnableLambda 实例，结果存入runnable。
        mock_model = MagicMock()
        mock_model.model_copy.return_value = mock_model
        mock_model.bind_tools.side_effect = lambda tools: (bound_calls.append(model_name), runnable)[1]  # 设置mock_model.bind_tools.side_effect。
        return mock_model  # 返回mock_model。

    with patch("app.infra.llm.factory.init_chat_model", side_effect=fake_init_chat_model) as mock_init:  # 在受控上下文中patch 的结果，退出时自动清理。
        first = reg.get_by_role("normal", tools=[object()], disable_streaming=True)  # 读取 by_role，结果存入first。
        # 再次按模型名直接取，应命中 Map 缓存不重复构造
        reg.get("primary-model", tools=[object()])  # 查找指定键并允许按默认值处理缺失。
        # 按 router 职能取 backup-model，也复用同一份缓存实例
        reg.get_by_role("router")  # 读取 by_role。

    assert mock_init.call_count == 2  # 验证mock_init的 call_count等于2。
    assert bound_calls == ["primary-model", "backup-model", "primary-model", "backup-model"]  # 验证bound_calls等于有序列表。
    assert "nostream" in (first.config.get("tags") or [])  # 验证「nostream」属于查找指定键并允许按默认值处理缺失或有序列表。


# 对齐启动预热语义，业务运行必须明确调用角色或模型。
def test_eager_warmup_instantiates_all_models_and_forbids_implicit_default():  # 对齐启动预热语义，业务运行必须明确调用角色或模型。
    """验证启动期 eager=True 立即实例化所有可用模型，且禁止空参调用 get_chat_model / get_role_model"""
    configuration = {'providers': {'ollama': {'model_provider': 'ollama', 'base_url_env': 'OLLAMA_BASE_URL'}},  # 设置configuration。
     'models': {'m1': {'provider': 'ollama'}, 'm2': {'provider': 'ollama'}},  # 将models加入当前映射。
     'roles': {'normal': 'm1', 'router': 'm2'}}  # 将roles加入当前映射。

    instantiated: list[str] = []  # 设置instantiated并声明其类型。

    def fake_init_chat_model(**kwargs: Any):  # 声明 fake_init_chat_model 入口，具体输入和返回值由签名约束。
        instantiated.append(kwargs["model"])  # 把当前项追加到末尾。
        return MagicMock()  # 返回创建 MagicMock 实例。

    with patch("app.infra.llm.factory.init_chat_model", side_effect=fake_init_chat_model):  # 在受控上下文中patch 的结果，退出时自动清理。
        reg = ModelRegistry(env={"OLLAMA_BASE_URL": "http://127.0.0.1:11434"}).load_config(  # load_config 的结果，结果存入reg。
            configuration, eager=True,  # 提供启动时是否预建客户端。
        )  # 结束 ModelRegistry(env={'OLLAMA_BASE_URL': 'http://127.0.0.1:11434'}).load_config 的…。

    assert instantiated == ["m1", "m2"]  # 验证instantiated等于有序列表。
    assert reg.list_roles() == {"normal": "m1", "router": "m2"}  # 验证list_roles 的结果等于键值映射。

    with pytest.raises(TypeError):  # 在受控上下文中raises 的结果，退出时自动清理。
        get_chat_model()  # type: ignore[call-arg]
    with pytest.raises(ValueError):  # 在受控上下文中raises 的结果，退出时自动清理。
        get_chat_model("   ", user_id=1)  # 按内部名称解析显式指定的模型。
    with pytest.raises(ValueError):  # 在受控上下文中raises 的结果，退出时自动清理。
        get_role_model("", user_id=1)  # 解析职责绑定的对话模型。

