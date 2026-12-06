# 将应用配置集中映射为类型化设置。仓库内环境模板说明需要的字段，真实值由 backend/.env 和进程环境提供。

import os  # 引入 os，供下文使用。
from pathlib import Path  # 以结构化路径访问本地存储。

from dotenv import dotenv_values  # 引入 dotenv_values，供下文使用。
from pydantic import Field, PostgresDsn, computed_field  # 声明模型字段的校验和默认值。
from pydantic_settings import BaseSettings, SettingsConfigDict  # 引入供本文件共用的 BaseSettings、SettingsConfigDict。

APP_ROOT = Path(__file__).resolve().parents[2]  # 设置APP_ROOT。
ENV_FILE_PATH = APP_ROOT / ".env"  # 设置ENV_FILE_PATH。


# 以模块所在目录定位 .env，避免从 IDE 或其他目录启动时读取错误配置；同名进程环境变量拥有优先级。
def load_merged_env() -> dict[str, str]:  # 以模块所在目录定位 .env，避免从 IDE 或其他目录启动时读取错误配置；同名进程环境变量拥有优先级。
    """加载 .env 与系统环境变量的合并字典（系统环境变量优先级高于 .env）"""
    file_values = dotenv_values(ENV_FILE_PATH) if ENV_FILE_PATH.exists() else {}  # 按当前条件为file_values选择对应值。
    merged: dict[str, str] = {k: v for k, v in file_values.items() if v is not None}  # 设置merged并声明其类型。
    merged.update(os.environ)  # 调用 update 处理当前值。
    return merged  # 返回merged。


class EnvSettings(BaseSettings):  # 定义 EnvSettings 的数据结构与行为。
    """公共环境变量配置基类：统一指定 .env 文件路径与 UTF-8 编码"""

    model_config = SettingsConfigDict(  # 创建 SettingsConfigDict 实例，结果存入Pydantic 的模型行为配置。
        env_file=(ENV_FILE_PATH,),  # 为调用传入 env_file。
        env_file_encoding="utf-8",  # 为调用传入 env_file_encoding。
        extra="ignore",  # 为调用传入 extra。
    )  # 结束 SettingsConfigDict 的参数列表。


class AppSettings(EnvSettings):  # 定义 AppSettings 的数据结构与行为。
    """Web 应用基础运行配置"""

    name: str = Field(alias="APP_NAME")  # 为name声明字段约束、默认值或环境别名。
    host: str = Field(alias="APP_HOST")  # 为host声明字段约束、默认值或环境别名。
    port: int = Field(alias="APP_PORT")  # 为port声明字段约束、默认值或环境别名。
    debug: bool = Field(alias="APP_DEBUG")  # 为debug声明字段约束、默认值或环境别名。
    cors_origins_raw: str = Field(  # 为cors_origins_raw声明字段约束、默认值或环境别名。
        alias="CORS_ORIGINS",  # 为调用传入 alias。
        default="http://localhost:5173,http://127.0.0.1:5173",  # 提供字段的默认值。
    )  # 结束 Field 的参数列表。

    # 将配置中的逗号分隔来源标准化，供 FastAPI 跨域中间件使用。
    @computed_field  # 由 computed_field 为下方定义注册运行行为。
    @property  # 由 property 为下方定义注册运行行为。
    def cors_origins(self) -> list[str]:  # 声明 cors_origins 入口，具体输入和返回值由签名约束。
        return [origin.strip() for origin in self.cors_origins_raw.split(",") if origin.strip()]  # 返回逐项生成的列表。


class DatabaseSettings(EnvSettings):  # 定义 DatabaseSettings 的数据结构与行为。
    """PostgreSQL 数据库与连接池配置"""

    host: str = Field(alias="DB_HOST")  # 为host声明字段约束、默认值或环境别名。
    port: int = Field(alias="DB_PORT")  # 为port声明字段约束、默认值或环境别名。
    name: str = Field(alias="DB_NAME")  # 为name声明字段约束、默认值或环境别名。
    user: str = Field(alias="DB_USER")  # 为user声明字段约束、默认值或环境别名。
    password: str = Field(alias="DB_PASSWORD")  # 为password声明字段约束、默认值或环境别名。
    echo: bool = Field(alias="DB_ECHO", default=False)  # 为echo声明字段约束、默认值或环境别名。
    pool_size: int = Field(alias="DB_POOL_SIZE", default=5)  # 为pool_size声明字段约束、默认值或环境别名。
    max_overflow: int = Field(alias="DB_MAX_OVERFLOW", default=10)  # 为max_overflow声明字段约束、默认值或环境别名。
    pool_timeout: int = Field(alias="DB_POOL_TIMEOUT", default=30)  # 为pool_timeout声明字段约束、默认值或环境别名。
    pool_recycle: int = Field(alias="DB_POOL_RECYCLE", default=1800)  # 为pool_recycle声明字段约束、默认值或环境别名。

    # 以结构化字段组装数据库连接，交给驱动处理账号和密码的编码细节。
    def build_url(self, scheme: str) -> str:  # 以结构化字段组装数据库连接，交给驱动处理账号和密码的编码细节。
        return PostgresDsn.build(  # 返回encoded_string 的结果。
            scheme=scheme,  # 为调用传入 scheme。
            username=self.user,  # 为调用传入 username。
            password=self.password,  # 为调用传入 password。
            host=self.host,  # 为调用传入 host。
            port=self.port,  # 为调用传入 port。
            path=self.name,  # 为调用传入 path。
        ).encoded_string()  # 为返回值组装当前分项。

    # SQLAlchemy 业务连接池使用 asyncpg 驱动，表所属 Schema 由模型声明。
    @computed_field  # 由 computed_field 为下方定义注册运行行为。
    @property  # 由 property 为下方定义注册运行行为。
    def url(self) -> str:  # 声明 url 入口，具体输入和返回值由签名约束。
        """业务数据库 SQLAlchemy 异步连接串（asyncpg 驱动）"""
        return self.build_url("postgresql+asyncpg")  # 返回组装 url。

    # psycopg 用于图检查点和通知连接，使用独立的连接生命周期。
    @computed_field  # 由 computed_field 为下方定义注册运行行为。
    @property  # 由 property 为下方定义注册运行行为。
    def checkpoint_url(self) -> str:  # 声明 checkpoint_url 入口，具体输入和返回值由签名约束。
        """LangGraph Checkpointer 连接串（psycopg 驱动）"""
        return self.build_url("postgresql")  # 返回组装 url。


class JWTSettings(EnvSettings):  # 定义 JWTSettings 的数据结构与行为。
    """JWT 令牌签发与校验配置"""

    secret_key: str = Field(alias="JWT_SECRET_KEY")  # 为secret_key声明字段约束、默认值或环境别名。
    algorithm: str = Field(alias="JWT_ALGORITHM")  # 为algorithm声明字段约束、默认值或环境别名。
    expire_minutes: int = Field(alias="JWT_ACCESS_EXPIRE_MINUTES", default=15, ge=1, le=60)  # 限定 JWT 访问有效期。
    refresh_days: int = Field(alias="AUTH_REFRESH_DAYS", default=30, ge=1, le=90)  # 刷新家族的绝对有效期。
    secure_cookie: bool | None = Field(alias="AUTH_COOKIE_SECURE", default=None)  # 默认按后端是否启用本地调试决定。


class RedisSettings(EnvSettings):  # 配置认证缓存与分布式限流。
    url: str = Field(alias="REDIS_URL", default="redis://127.0.0.1:6379/0")  # 使用 Compose 的回环 Redis。
    key_prefix: str = Field(alias="REDIS_KEY_PREFIX", default="agent-react")  # 不同环境可分别使用键空间。
    login_per_minute: int = Field(alias="LOGIN_ATTEMPTS_PER_MINUTE", default=10, ge=1)  # 同一来源和账号的登录次数。
    runs_per_minute: int = Field(alias="CHAT_RUNS_PER_MINUTE", default=30, ge=1)  # 对话启动与恢复共用账户额度。
    uploads_per_minute: int = Field(alias="KNOWLEDGE_UPLOADS_PER_MINUTE", default=20, ge=1)  # 知识库文档每分钟上传次数。


class ModelCredentialsSettings(EnvSettings):  # 定义 ModelCredentialsSettings 的数据结构与行为。
    """数据库模型密钥的部署侧加密材料。"""

    secret: str = Field(alias="MODEL_API_KEY_ENCRYPTION_SECRET", default="")  # 为secret声明字段约束、默认值或环境别名。


class LoggingSettings(EnvSettings):  # 定义 LoggingSettings 的数据结构与行为。
    """日志级别配置"""

    level: str = Field(alias="LOGGING_LEVEL", default="INFO")  # 为level声明字段约束、默认值或环境别名。


class ReviewSettings(EnvSettings):  # 定义 ReviewSettings 的数据结构与行为。
    """输出合规审核规则目录配置（留空时默认读取引擎内置 policies/ 目录）"""

    policy_dir: str = Field(alias="REVIEW_POLICY_DIR", default="")  # 为policy_dir声明字段约束、默认值或环境别名。

    @property  # 由 property 为下方定义注册运行行为。
    def policy_path(self) -> Path | None:  # 声明 policy_path 入口，具体输入和返回值由签名约束。
        raw = self.policy_dir.strip()  # 清理首尾空白。
        if not raw:  # 留空时由审核提示词模块回落到内置 policies/ 目录。
            return None  # 返回空值。
        path = Path(raw)  # 创建 Path 实例，结果存入path。
        return path if path.is_absolute() else (APP_ROOT / path)  # 相对路径按 backend 根目录解析。


class RAGSettings(EnvSettings):  # 定义 RAGSettings 的数据结构与行为。
    """RAG 知识库与 Milvus 向量库配置（MinerU Token 由各账号在控制台自行配置）"""

    milvus_host: str = Field(alias="MILVUS_HOST", default="127.0.0.1")  # 为milvus_host声明字段约束、默认值或环境别名。
    milvus_port: int = Field(alias="MILVUS_PORT", default=19530)  # 为milvus_port声明字段约束、默认值或环境别名。
    milvus_collection: str = Field(alias="MILVUS_COLLECTION", default="agent_react_chunks")  # 向量集合前缀。
    ingestion_concurrency: int = Field(alias="INGESTION_CONCURRENCY", default=2, ge=1, le=16)  # 限制每个独立 Worker 的并行文档数。
    storage_dir: str = Field(alias="KNOWLEDGE_STORAGE_DIR", default="data/knowledge")  # 为storage_dir声明字段约束、默认值或环境别名。
    # 为max_upload_size_bytes声明字段约束、默认值或环境别名。
    max_upload_size_bytes: int = Field(alias="MAX_UPLOAD_SIZE_BYTES", default=100 * 1024 * 1024, ge=1024)

    # 统一向量服务地址生成方式，避免健康检查和索引客户端选用不同端口。
    @computed_field  # 由 computed_field 为下方定义注册运行行为。
    @property  # 由 property 为下方定义注册运行行为。
    def milvus_uri(self) -> str:  # 声明 milvus_uri 入口，具体输入和返回值由签名约束。
        return f"http://{self.milvus_host}:{self.milvus_port}"  # 返回带运行值的文本。

    # 相对存储目录以 backend 根目录解析，避免启动工作目录变化导致原文件与检查点错位。
    @property  # 由 property 为下方定义注册运行行为。
    def storage_path(self) -> Path:  # 声明 storage_path 入口，具体输入和返回值由签名约束。
        path = Path(self.storage_dir)  # 创建 Path 实例，结果存入path。
        return path if path.is_absolute() else (APP_ROOT / path)  # 返回按条件选取的结果。


class Settings(BaseSettings):  # 合并环境变量与本地配置并验证配置类型。
    """聚合应用基础配置的顶层对象，模型清单由数据库维护"""

    app: AppSettings = Field(default_factory=AppSettings)  # 为FastAPI 应用声明字段约束、默认值或环境别名。
    db: DatabaseSettings = Field(default_factory=DatabaseSettings)  # 为db声明字段约束、默认值或环境别名。
    redis: RedisSettings = Field(default_factory=RedisSettings)  # 管理短生命周期认证缓存和限流计数。
    jwt: JWTSettings = Field(default_factory=JWTSettings)  # 为jwt声明字段约束、默认值或环境别名。
    model_credentials: ModelCredentialsSettings = Field(default_factory=ModelCredentialsSettings)  # 为model_credentials声明字段约束、默认值或环境别名。
    logging: LoggingSettings = Field(default_factory=LoggingSettings)  # 为logging声明字段约束、默认值或环境别名。
    review: ReviewSettings = Field(default_factory=ReviewSettings)  # 为合规审核规则目录声明字段约束。
    rag: RAGSettings = Field(default_factory=RAGSettings)  # 为rag声明字段约束、默认值或环境别名。


settings = Settings()  # 创建 Settings 实例，结果存入应用配置。
