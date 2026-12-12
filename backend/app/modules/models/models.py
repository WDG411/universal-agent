# 目录表保存每个模型的连接、运行参数与免费额度消耗状态。自定义密钥列只存密文。
# 全库遵循逻辑外键规范，不声明物理 ForeignKey / ForeignKeyConstraint。

from datetime import datetime
from uuid import UUID

from sqlalchemy import BigInteger, Boolean, DateTime, Float, Integer, LargeBinary, Text, func, text
from sqlalchemy.orm import Mapped, mapped_column

from app.common.models import Base


class ModelPlatform(Base):
    """一个平台对应一组 API 连接，可被多条模型记录引用。"""

    __tablename__ = "platforms"
    __table_args__ = {"schema": "model_catalog"}

    id: Mapped[UUID] = mapped_column(primary_key=True, server_default=func.gen_random_uuid())
    user_id: Mapped[int] = mapped_column(BigInteger, nullable=False)  # 逻辑外键 -> identity.users.id
    name: Mapped[str] = mapped_column(Text)
    # provider 决定请求协议和默认配置。相同 provider 可以有多套独立平台连接。
    provider: Mapped[str] = mapped_column(Text)
    base_url: Mapped[str | None] = mapped_column(Text)
    api_key_ciphertext: Mapped[bytes | None] = mapped_column(LargeBinary)
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), onupdate=func.now())


class ModelEntry(Base):
    __tablename__ = "models"
    __table_args__ = {"schema": "model_catalog"}

    user_id: Mapped[int] = mapped_column(BigInteger, nullable=False)  # 逻辑外键 -> identity.users.id
    # 内部稳定键，用 UUID 生成，供知识库和角色绑定引用。
    id: Mapped[str] = mapped_column(Text, primary_key=True, server_default=text("gen_random_uuid()::text"))
    # 删除后重新创建同名模型时，用这一独立身份隔离以前的向量空间。
    catalog_id: Mapped[UUID] = mapped_column(unique=True, server_default=func.gen_random_uuid())
    # 控制台名称可改动，选择器依然使用稳定的 ID。
    display_name: Mapped[str] = mapped_column(Text)
    # 上游请求里的 model 字段，可独立于展示名修改。
    upstream_name: Mapped[str] = mapped_column(Text)
    # 逻辑外键 -> model_catalog.platforms.id
    platform_id: Mapped[UUID] = mapped_column()
    # 对话、向量、重排、语音识别、语音合成或视觉模型。
    kind: Mapped[str] = mapped_column(Text)
    # 禁用后保留配置记录，并从候选列表中移除。
    enabled: Mapped[bool] = mapped_column(Boolean, default=True)
    # 为空时沿用上游的温度和输出长度默认值。
    temperature: Mapped[float | None] = mapped_column(Float)
    max_tokens: Mapped[int | None] = mapped_column(Integer)
    # 传给支持思考参数的对话适配器。
    disable_thinking: Mapped[bool] = mapped_column(Boolean, default=False)
    # 仅向量型有维度，修改后生成新索引身份并重新入库。
    dimensions: Mapped[int | None] = mapped_column(Integer)
    # 初始免费总额度、累计已用额度、计量单位、重置策略、到期时间与耗尽标记。
    quota_total: Mapped[int | None] = mapped_column(BigInteger, nullable=True, default=None)
    quota_used: Mapped[int] = mapped_column(BigInteger, nullable=False, default=0, server_default="0")
    quota_unit: Mapped[str | None] = mapped_column(Text, nullable=True, default=None)
    quota_reset_policy: Mapped[str | None] = mapped_column(Text, nullable=True, default=None)
    quota_expires_at: Mapped[datetime | None] = mapped_column(DateTime(timezone=True), nullable=True, default=None)
    quota_exhausted: Mapped[bool] = mapped_column(Boolean, nullable=False, default=False, server_default="false")
    created_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())
    # 交由 PostgreSQL trg_models_touch_updated_at 守卫触发器维护（仅更新 quota_used/quota_exhausted 时不刷新）。
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now())


class RoleBinding(Base):
    __tablename__ = "role_bindings"
    __table_args__ = {"schema": "model_catalog"}

    # 每个用户每项职责最多绑定一个默认模型。
    user_id: Mapped[int] = mapped_column(BigInteger, primary_key=True)  # 逻辑外键 -> identity.users.id
    role: Mapped[str] = mapped_column(Text, primary_key=True)
    model_id: Mapped[str] = mapped_column(Text)  # 逻辑外键 -> model_catalog.models.id
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), onupdate=func.now())


class CatalogRevision(Base):
    __tablename__ = "revision"
    __table_args__ = {"schema": "model_catalog"}

    # 各用户的版本行独立锁定，序列化同一目录的读写。
    user_id: Mapped[int] = mapped_column(BigInteger, primary_key=True)  # 逻辑外键 -> identity.users.id
    version: Mapped[int] = mapped_column(BigInteger, default=0, server_default="0")
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), onupdate=func.now())
