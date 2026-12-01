# 将应用配置集中映射为类型化设置。仓库内环境模板说明需要的字段，真实值由 backend/.env 和进程环境提供。

import os
from pathlib import Path

from dotenv import dotenv_values
from pydantic import Field, PostgresDsn, computed_field
from pydantic_settings import BaseSettings, SettingsConfigDict

APP_ROOT = Path(__file__).resolve().parents[2]
ENV_FILE_PATH = APP_ROOT / ".env"


# 以模块所在目录定位 .env，避免从 IDE 或其他目录启动时读取错误配置；同名进程环境变量拥有优先级。
def load_merged_env() -> dict[str, str]:
    """加载 .env 与系统环境变量的合并字典（系统环境变量优先级高于 .env）"""
    file_values = dotenv_values(ENV_FILE_PATH) if ENV_FILE_PATH.exists() else {}
    merged: dict[str, str] = {k: v for k, v in file_values.items() if v is not None}
    merged.update(os.environ)
    return merged


class EnvSettings(BaseSettings):
    """公共环境变量配置基类：统一指定 .env 文件路径与 UTF-8 编码"""

    model_config = SettingsConfigDict(
        env_file=(ENV_FILE_PATH,),
        env_file_encoding="utf-8",
        extra="ignore",
    )


class AppSettings(EnvSettings):
    """Web 应用基础运行配置"""

    name: str = Field(alias="APP_NAME")
    host: str = Field(alias="APP_HOST")
    port: int = Field(alias="APP_PORT")
    debug: bool = Field(alias="APP_DEBUG")
    cors_origins_raw: str = Field(
        alias="CORS_ORIGINS",
        default="http://localhost:5173,http://127.0.0.1:5173",
    )

    # 将配置中的逗号分隔来源标准化，供 FastAPI 跨域中间件使用。
    @computed_field
    @property
    def cors_origins(self) -> list[str]:
        return [origin.strip() for origin in self.cors_origins_raw.split(",") if origin.strip()]


class DatabaseSettings(EnvSettings):
    """PostgreSQL 数据库与连接池配置"""

    host: str = Field(alias="DB_HOST")
    port: int = Field(alias="DB_PORT")
    name: str = Field(alias="DB_NAME")
    user: str = Field(alias="DB_USER")
    password: str = Field(alias="DB_PASSWORD")
    biz_schema: str = Field(alias="DB_BIZ_SCHEMA")
    agent_schema: str = Field(alias="DB_AGENT_SCHEMA")
    echo: bool = Field(alias="DB_ECHO", default=False)
    pool_size: int = Field(alias="DB_POOL_SIZE", default=5)
    max_overflow: int = Field(alias="DB_MAX_OVERFLOW", default=10)
    pool_timeout: int = Field(alias="DB_POOL_TIMEOUT", default=30)
    pool_recycle: int = Field(alias="DB_POOL_RECYCLE", default=1800)

    # 以结构化字段组装数据库连接，交给驱动处理账号和密码的编码细节。
    def build_url(self, scheme: str) -> str:
        return PostgresDsn.build(
            scheme=scheme,
            username=self.user,
            password=self.password,
            host=self.host,
            port=self.port,
            path=self.name,
        ).encoded_string()

    # SQLAlchemy 业务连接池使用 asyncpg 驱动及业务 Schema。
    @computed_field
    @property
    def url(self) -> str:
        """业务数据库 SQLAlchemy 异步连接串（asyncpg 驱动）"""
        return self.build_url("postgresql+asyncpg")

    # psycopg 用于图检查点和通知连接，使用独立的连接生命周期。
    @computed_field
    @property
    def checkpoint_url(self) -> str:
        """LangGraph Checkpointer 连接串（psycopg 驱动）"""
        return self.build_url("postgresql")


class JWTSettings(EnvSettings):
    """JWT 令牌签发与校验配置"""

    secret_key: str = Field(alias="JWT_SECRET_KEY")
    algorithm: str = Field(alias="JWT_ALGORITHM")
    expire_minutes: int = Field(alias="JWT_EXPIRE_MINUTES")


class LoggingSettings(EnvSettings):
    """日志级别配置"""

    level: str = Field(alias="LOGGING_LEVEL", default="INFO")


class RAGSettings(EnvSettings):
    """RAG 知识库、Milvus 向量库与 MinerU 文档解析配置"""

    milvus_host: str = Field(alias="MILVUS_HOST", default="127.0.0.1")
    milvus_port: int = Field(alias="MILVUS_PORT", default=19530)
    milvus_collection: str = Field(alias="MILVUS_COLLECTION", default="learn_agent_child_chunks")
    mineru_token: str = Field(alias="MINERU_TOKEN", default="")
    storage_dir: str = Field(alias="KNOWLEDGE_STORAGE_DIR", default="data/knowledge")
    max_upload_size_bytes: int = Field(alias="MAX_UPLOAD_SIZE_BYTES", default=100 * 1024 * 1024, ge=1024)

    # 统一向量服务地址生成方式，避免健康检查和索引客户端选用不同端口。
    @computed_field
    @property
    def milvus_uri(self) -> str:
        return f"http://{self.milvus_host}:{self.milvus_port}"

    # 相对存储目录以 backend 根目录解析，避免启动工作目录变化导致原文件与检查点错位。
    @property
    def storage_path(self) -> Path:
        path = Path(self.storage_dir)
        return path if path.is_absolute() else (APP_ROOT / path)


class Settings(BaseSettings):
    """聚合应用基础配置的顶层对象（LLM/Embedding/Rerank 清单由 config/models.yaml 驱动）"""

    app: AppSettings = Field(default_factory=AppSettings)
    db: DatabaseSettings = Field(default_factory=DatabaseSettings)
    jwt: JWTSettings = Field(default_factory=JWTSettings)
    logging: LoggingSettings = Field(default_factory=LoggingSettings)
    rag: RAGSettings = Field(default_factory=RAGSettings)


settings = Settings()
