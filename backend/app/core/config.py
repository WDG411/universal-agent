# 将应用配置集中映射为类型化设置。仓库内环境模板说明需要的字段，真实值由 backend/.env 和进程环境提供。

import os
from pathlib import Path
import threading
from typing import Literal
from urllib.parse import quote_plus

from dotenv import dotenv_values
from pydantic import Field, PostgresDsn, computed_field, model_validator
from pydantic_settings import BaseSettings, SettingsConfigDict

APP_ROOT = Path(__file__).resolve().parents[2]
ENV_FILE_PATH = APP_ROOT / ".env"

_ENV_CACHE_LOCK = threading.Lock()
_ENV_FILE_CACHE: tuple[Path, int, int, dict[str, str]] | None = None


def clear_merged_env_cache() -> None:
    """清空 .env 解析缓存（供测试或热更新钩子调用）。"""
    global _ENV_FILE_CACHE
    with _ENV_CACHE_LOCK:
        _ENV_FILE_CACHE = None


def _load_dotenv_cached(env_path: Path) -> dict[str, str]:
    global _ENV_FILE_CACHE
    try:
        st = env_path.stat()
    except OSError:
        return {}
    mtime_ns = st.st_mtime_ns
    size = st.st_size
    with _ENV_CACHE_LOCK:
        if (
            _ENV_FILE_CACHE is not None
            and _ENV_FILE_CACHE[0] == env_path
            and _ENV_FILE_CACHE[1] == mtime_ns
            and _ENV_FILE_CACHE[2] == size
        ):
            return dict(_ENV_FILE_CACHE[3])

    file_values = dotenv_values(env_path)
    parsed = {k: v for k, v in file_values.items() if v is not None}
    with _ENV_CACHE_LOCK:
        _ENV_FILE_CACHE = (env_path, mtime_ns, size, parsed)
    return dict(parsed)


# 以模块所在目录定位 .env，避免从 IDE 或其他目录启动时读取错误配置；同名进程环境变量拥有优先级。
def load_merged_env() -> dict[str, str]:
    """加载 .env 与系统环境变量的合并字典（基于 mtime_ns 缓存 .env 文件，进程环境变量始终优先）"""
    merged = _load_dotenv_cached(ENV_FILE_PATH)
    merged.update(os.environ)
    return merged


class EnvSettings(BaseSettings):
    """公共环境变量配置基类：统一指定 .env 文件路径与 UTF-8 编码"""

    model_config = SettingsConfigDict(
        env_file=(ENV_FILE_PATH,),
        env_file_encoding="utf-8",
        extra="ignore",
    )


class InfraSettings(EnvSettings):
    """基础设施统一账号与密码（PostgreSQL / MinIO / Redis 共享同一组凭证）"""

    user: str = Field(alias="INFRA_USER", default="agent")
    password: str = Field(alias="INFRA_PASSWORD", default="agent_dev_pass")


class AppSettings(EnvSettings):
    """Web 应用基础运行配置"""

    name: str = Field(alias="APP_NAME")
    host: str = Field(alias="APP_HOST")
    port: int = Field(alias="APP_PORT")
    debug: bool = Field(alias="APP_DEBUG")
    deploy_secret: str = Field(alias="DEPLOY_SECRET", default="")
    cors_origins_raw: str = Field(
        alias="CORS_ORIGINS",
        default="http://localhost:5173,http://127.0.0.1:5173",
    )

    @computed_field
    @property
    def cors_origins(self) -> list[str]:
        return [origin.strip() for origin in self.cors_origins_raw.split(",") if origin.strip()]


class DatabaseSettings(EnvSettings):
    """PostgreSQL 数据库与连接池配置"""

    host: str = Field(alias="DB_HOST")
    port: int = Field(alias="DB_PORT")
    name: str = Field(alias="DB_NAME")
    user: str = Field(alias="INFRA_USER", default="agent")
    password: str = Field(alias="INFRA_PASSWORD", default="agent_dev_pass")
    echo: bool = Field(alias="DB_ECHO", default=False)
    pool_size: int = Field(alias="DB_POOL_SIZE", default=5)
    max_overflow: int = Field(alias="DB_MAX_OVERFLOW", default=10)
    pool_timeout: int = Field(alias="DB_POOL_TIMEOUT", default=30)
    pool_recycle: int = Field(alias="DB_POOL_RECYCLE", default=1800)
    checkpoint_pool_max_size: int = Field(alias="DB_CHECKPOINT_POOL_MAX_SIZE", default=10, ge=1)

    def build_url(self, scheme: str) -> str:
        return PostgresDsn.build(
            scheme=scheme,
            username=self.user,
            password=self.password,
            host=self.host,
            port=self.port,
            path=self.name,
        ).encoded_string()

    @computed_field
    @property
    def url(self) -> str:
        """业务数据库 SQLAlchemy 异步连接串（asyncpg 驱动）"""
        return self.build_url("postgresql+asyncpg")

    @computed_field
    @property
    def checkpoint_url(self) -> str:
        """LangGraph Checkpointer 连接串（psycopg 驱动）"""
        return self.build_url("postgresql")


class JWTSettings(EnvSettings):
    """统一应用密钥与令牌有效期配置"""

    secret_key: str = Field(alias="APP_SECRET_KEY")
    algorithm: Literal["HS256", "HS384", "HS512"] = Field(alias="JWT_ALGORITHM", default="HS256")
    expire_minutes: int = Field(alias="JWT_ACCESS_EXPIRE_MINUTES", default=15, ge=1, le=60)
    refresh_days: int = Field(alias="AUTH_REFRESH_DAYS", default=30, ge=1, le=90)
    secure_cookie: bool | None = Field(alias="AUTH_COOKIE_SECURE", default=None)


class RedisSettings(EnvSettings):
    """Redis 缓存与分布式限流配置（复用统一 INFRA_PASSWORD）"""

    host: str = Field(alias="REDIS_HOST", default="127.0.0.1")
    port: int = Field(alias="REDIS_PORT", default=6379)
    db: int = Field(alias="REDIS_DB", default=0)
    password: str = Field(alias="INFRA_PASSWORD", default="agent_dev_pass")
    key_prefix: str = Field(alias="REDIS_KEY_PREFIX", default="agent-react")
    login_per_minute: int = Field(alias="LOGIN_ATTEMPTS_PER_MINUTE", default=10, ge=1)
    runs_per_minute: int = Field(alias="CHAT_RUNS_PER_MINUTE", default=30, ge=1)
    uploads_per_minute: int = Field(alias="KNOWLEDGE_UPLOADS_PER_MINUTE", default=20, ge=1)

    @computed_field
    @property
    def url(self) -> str:
        if self.password:
            return f"redis://:{quote_plus(self.password)}@{self.host}:{self.port}/{self.db}"
        return f"redis://{self.host}:{self.port}/{self.db}"


class RabbitMQSettings(EnvSettings):
    """RabbitMQ 异步消息总线与 Outbox 中继配置（复用统一 INFRA_USER / INFRA_PASSWORD）"""

    enabled: bool = Field(alias="RABBITMQ_ENABLED", default=False)
    use_tls: bool = Field(alias="RABBITMQ_USE_TLS", default=False)
    host: str = Field(alias="RABBITMQ_HOST", default="127.0.0.1")
    port: int = Field(alias="RABBITMQ_PORT", default=5672)
    vhost: str = Field(alias="RABBITMQ_VHOST", default="/")
    user: str = Field(alias="INFRA_USER", default="agent")
    password: str = Field(alias="INFRA_PASSWORD", default="agent_dev_pass")
    prefetch_count: int = Field(alias="RABBITMQ_PREFETCH_COUNT", default=4, ge=1)
    max_retries: int = Field(alias="RABBITMQ_MAX_RETRIES", default=3, ge=0)
    heartbeat: int = Field(alias="RABBITMQ_HEARTBEAT", default=60, ge=0)
    connect_timeout: float = Field(alias="RABBITMQ_CONNECT_TIMEOUT", default=15.0, gt=0)
    shutdown_drain_timeout: float = Field(alias="RABBITMQ_SHUTDOWN_DRAIN_TIMEOUT", default=30.0, gt=0)
    max_publish_attempts: int = Field(alias="RABBITMQ_MAX_PUBLISH_ATTEMPTS", default=10, ge=1)
    outbox_poll_interval: float = Field(alias="RABBITMQ_OUTBOX_POLL_INTERVAL", default=1.0, gt=0)
    outbox_batch_size: int = Field(alias="RABBITMQ_OUTBOX_BATCH_SIZE", default=32, ge=1)

    @computed_field
    @property
    def url(self) -> str:
        """AMQP / AMQPS 连接串（对用户名、密码与自定义 vhost 做 URL 编码）"""
        scheme = "amqps" if self.use_tls else "amqp"
        encoded_user = quote_plus(self.user)
        encoded_pass = quote_plus(self.password)
        raw_vhost = self.vhost.strip()
        if not raw_vhost or raw_vhost == "/":
            encoded_vhost = ""
        else:
            encoded_vhost = quote_plus(raw_vhost.lstrip("/"))
        return f"{scheme}://{encoded_user}:{encoded_pass}@{self.host}:{self.port}/{encoded_vhost}"


class LoggingSettings(EnvSettings):
    """日志级别配置"""

    level: str = Field(alias="LOGGING_LEVEL", default="INFO")


class ReviewSettings(EnvSettings):
    """输出合规审核规则目录与调度策略配置（留空时默认读取引擎内置 policies/ 目录）"""

    policy_dir: str = Field(alias="REVIEW_POLICY_DIR", default="")
    voice_enabled: bool = Field(alias="REVIEW_VOICE_ENABLED", default=False)
    skip_when_no_rules: bool = Field(alias="REVIEW_SKIP_WHEN_NO_RULES", default=True)

    @property
    def policy_path(self) -> Path | None:
        raw = self.policy_dir.strip()
        if not raw:
            return None
        path = Path(raw)
        return path if path.is_absolute() else (APP_ROOT / path)


class MinioSettings(EnvSettings):
    """MinIO 对象存储配置（与 deploy/docker-compose.yml 共用实例，知识库与语音模型包分别使用独立业务桶）。"""

    endpoint: str = Field(alias="MINIO_ENDPOINT", default="127.0.0.1:9000")
    access_key: str = Field(alias="INFRA_USER", default="agent")
    secret_key: str = Field(alias="INFRA_PASSWORD", default="agent_dev_pass")
    secure: bool = Field(alias="MINIO_SECURE", default=False)
    knowledge_bucket: str = Field(alias="MINIO_KNOWLEDGE_BUCKET", default="knowledge-documents")
    voice_bucket: str = Field(alias="MINIO_VOICE_BUCKET", default="voice-models")


class RAGSettings(EnvSettings):
    """RAG 知识库与 Milvus 向量库配置（MinerU Token 由各账号在控制台自行配置）"""

    milvus_host: str = Field(alias="MILVUS_HOST", default="127.0.0.1")
    milvus_port: int = Field(alias="MILVUS_PORT", default=19530)
    milvus_collection: str = Field(alias="MILVUS_COLLECTION", default="agent_react_chunks")
    ingestion_concurrency: int = Field(alias="INGESTION_CONCURRENCY", default=2, ge=1, le=16)
    max_upload_size_bytes: int = Field(alias="MAX_UPLOAD_SIZE_BYTES", default=100 * 1024 * 1024, ge=1024)

    @computed_field
    @property
    def milvus_uri(self) -> str:
        return f"http://{self.milvus_host}:{self.milvus_port}"


def _default_xdg_cache_dir(subdir: str) -> Path:
    """遵循 XDG Base Directory 规范返回可随时重建的运行期缓存目录，避免落入版本化发布目录。"""
    xdg = os.environ.get("XDG_CACHE_HOME", "").strip()
    base = Path(xdg) if xdg else (Path.home() / ".cache")
    return base / "agent-react" / subdir


class VoiceSettings(EnvSettings):
    """本地语音模型、自有音色包可重建缓存及独立 GPU ASR / TTS / GPT-SoVITS 推理端点配置（权威资产均持久化存 MinIO）。"""

    storage_dir: str = Field(alias="VOICE_STORAGE_DIR", default="")
    sensevoice_model_dir: str = Field(alias="VOICE_SENSEVOICE_MODEL_DIR", default="")
    streaming_asr_model_dir: str = Field(alias="VOICE_STREAMING_ASR_MODEL_DIR", default="")
    vad_model_dir: str = Field(alias="VOICE_VAD_MODEL_DIR", default="")
    max_onnx_zip_bytes: int = Field(alias="VOICE_MAX_ONNX_ZIP_BYTES", default=1024 * 1024 * 1024, ge=1024)
    cache_max_bytes: int = Field(alias="VOICE_CACHE_MAX_BYTES", default=2 * 1024 * 1024 * 1024, ge=64 * 1024 * 1024)
    num_threads: int = Field(alias="VOICE_CPU_THREADS", default=2, ge=1, le=16)
    auto_download_sensevoice: bool = Field(alias="VOICE_AUTO_DOWNLOAD_SENSEVOICE", default=True)
    # 独立本地 GPU Qwen3-ASR 服务地址（未配置时节点自动隐藏 GPU ASR 选项，不产生额外依赖或开销）
    local_asr_url: str = Field(alias="LOCAL_ASR_URL", default="")
    local_asr_connect_timeout: float = Field(alias="LOCAL_ASR_CONNECT_TIMEOUT", default=3.0, gt=0)
    local_asr_read_timeout: float = Field(alias="LOCAL_ASR_READ_TIMEOUT", default=30.0, gt=0)
    # 独立本地 GPU Qwen3-TTS 服务地址（未配置时节点自动隐藏 GPU 音色，不产生额外依赖或开销）
    local_tts_url: str = Field(alias="LOCAL_TTS_URL", default="")
    local_tts_connect_timeout: float = Field(alias="LOCAL_TTS_CONNECT_TIMEOUT", default=3.0, gt=0)
    local_tts_read_timeout: float = Field(alias="LOCAL_TTS_READ_TIMEOUT", default=60.0, gt=0)
    # 逗号分隔的多端点优先级列表（例如：本机 RTX 3060 GPU 端点在前，Debian 本地 CPU 端点在后）
    gptsovits_endpoints_raw: str = Field(alias="VOICE_GPTSOVITS_ENDPOINTS", default="http://127.0.0.1:9880")
    gptsovits_connect_timeout: float = Field(alias="VOICE_GPTSOVITS_CONNECT_TIMEOUT", default=3.0, gt=0)
    gptsovits_read_timeout: float = Field(alias="VOICE_GPTSOVITS_READ_TIMEOUT", default=180.0, gt=0)
    gptsovits_streaming_mode: int = Field(alias="VOICE_GPTSOVITS_STREAMING_MODE", default=2, ge=0, le=3)
    livekit_enabled: bool = Field(alias="LIVEKIT_ENABLED", default=False)
    livekit_url: str = Field(alias="LIVEKIT_URL", default="http://127.0.0.1:7880")
    livekit_public_url: str = Field(alias="LIVEKIT_PUBLIC_URL", default="")
    livekit_api_key: str = Field(alias="LIVEKIT_API_KEY", default="agent-react")

    @property
    def normalized_local_asr_url(self) -> str:
        return self.local_asr_url.strip().rstrip("/")

    @property
    def normalized_local_tts_url(self) -> str:
        return self.local_tts_url.strip().rstrip("/")

    @property
    def gptsovits_endpoints(self) -> list[str]:
        return [ep.strip().rstrip("/") for ep in self.gptsovits_endpoints_raw.split(",") if ep.strip()]

    @property
    def storage_path(self) -> Path:
        raw = self.storage_dir.strip()
        if not raw:
            return _default_xdg_cache_dir("voice")
        path = Path(raw)
        return path if path.is_absolute() else (APP_ROOT / path)

    @property
    def tmp_path(self) -> Path:
        """大文件语音包拉取与导出使用的磁盘临时目录，避免占满 /tmp tmpfs 内存盘。"""
        return self.storage_path / "tmp"

    @property
    def sensevoice_path(self) -> Path:
        raw = self.sensevoice_model_dir.strip()
        if raw:
            path = Path(raw)
            return path if path.is_absolute() else (APP_ROOT / path)
        return self.storage_path / "models" / "sensevoice-small"

    @property
    def streaming_asr_path(self) -> Path:
        raw = self.streaming_asr_model_dir.strip()
        if raw:
            path = Path(raw)
            return path if path.is_absolute() else (APP_ROOT / path)
        return self.storage_path / "models" / "streaming-zipformer-zh-en"

    @property
    def silero_vad_path(self) -> Path:
        raw = self.vad_model_dir.strip()
        if raw:
            path = Path(raw)
            return path if path.is_absolute() else (APP_ROOT / path)
        return self.storage_path / "models" / "silero-vad"


class Settings(BaseSettings):
    """聚合应用基础配置的顶层对象，模型清单由数据库维护"""

    infra: InfraSettings = Field(default_factory=InfraSettings)
    app: AppSettings = Field(default_factory=AppSettings)
    db: DatabaseSettings = Field(default_factory=DatabaseSettings)
    redis: RedisSettings = Field(default_factory=RedisSettings)
    rabbitmq: RabbitMQSettings = Field(default_factory=RabbitMQSettings)
    jwt: JWTSettings = Field(default_factory=JWTSettings)
    logging: LoggingSettings = Field(default_factory=LoggingSettings)
    review: ReviewSettings = Field(default_factory=ReviewSettings)
    minio: MinioSettings = Field(default_factory=MinioSettings)
    rag: RAGSettings = Field(default_factory=RAGSettings)
    voice: VoiceSettings = Field(default_factory=VoiceSettings)

    @model_validator(mode="after")
    def _validate_production_secrets(self) -> "Settings":
        if not self.app.debug:
            secret = self.app_secret
            if len(secret) < 32:
                raise ValueError("生产环境 APP_SECRET_KEY 长度不得少于 32 字符")
            lowered = secret.lower()
            for placeholder in ("dev-only", "change-me", "replace-me", "placeholder", "example"):
                if placeholder in lowered:
                    raise ValueError(f"生产环境禁止使用占位符密钥 APP_SECRET_KEY（命中 {placeholder}）")
        return self

    @property
    def app_secret(self) -> str:
        """应用级统一主密钥（用于令牌签名、用户密码加密、凭据存库加密及内部服务鉴权）。"""
        return self.jwt.secret_key.strip()

    @property
    def deploy_secret(self) -> str:
        """发版与 Webhook 统一密钥（用于 GitHub Actions / Gitee 等发布回调鉴权）。"""
        return self.app.deploy_secret.strip()


settings = Settings()
