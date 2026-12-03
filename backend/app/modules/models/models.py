# 目录表保存每个模型的连接和运行参数。自定义密钥列只存密文。

from datetime import datetime  # 读取或表示带时间信息的业务值。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

# 引入供本文件共用的 BigInteger、Boolean、DateTime、Float。
from sqlalchemy import BigInteger, Boolean, DateTime, Float, ForeignKey, Integer, LargeBinary, Text, ForeignKeyConstraint, func
from sqlalchemy.orm import Mapped, mapped_column  # 映射 ORM 字段与数据库列。

from app.common.models import Base  # 引入 Base，供下文使用。


class ModelPlatform(Base):  # 定义 ModelPlatform 的数据结构与行为。
    """一个平台对应一组 API 连接，可被多条模型记录引用。"""

    __tablename__ = "platforms"  # 设置__tablename__。
    __table_args__ = {"schema": "model_catalog"}  # 设置__table_args__。

    id: Mapped[UUID] = mapped_column(primary_key=True, server_default=func.gen_random_uuid())  # 为id映射 ORM 字段与数据库列。
    user_id: Mapped[int] = mapped_column(ForeignKey("identity.users.id", ondelete="CASCADE"))
    name: Mapped[str] = mapped_column(Text)  # 为name映射 ORM 字段与数据库列。
    # provider 决定请求协议和默认配置。相同 provider 可以有多套独立平台连接。
    provider: Mapped[str] = mapped_column(Text)  # 为上游适配器标识映射 ORM 字段与数据库列。
    base_url: Mapped[str | None] = mapped_column(Text)  # 为上游请求地址映射 ORM 字段与数据库列。
    api_key_ciphertext: Mapped[bytes | None] = mapped_column(LargeBinary)  # 为api_key_ciphertext映射 ORM 字段与数据库列。
    # 为updated_at映射 ORM 字段与数据库列。
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), onupdate=func.now())


class ModelEntry(Base):  # 定义 ModelEntry 的数据结构与行为。
    __tablename__ = "models"  # 设置__tablename__。
    __table_args__ = (
        ForeignKeyConstraint(
            ("user_id", "platform_id"), ("model_catalog.platforms.user_id", "model_catalog.platforms.id"),
            ondelete="CASCADE",
        ),
        {"schema": "model_catalog"},
    )

    user_id: Mapped[int] = mapped_column(BigInteger)
    # 内部稳定键，用 UUID 生成，供知识库和角色绑定引用。
    id: Mapped[str] = mapped_column(Text, primary_key=True)  # 为id映射 ORM 字段与数据库列。
    # 删除后重新创建同名模型时，用这一独立身份隔离以前的向量空间。
    catalog_id: Mapped[UUID] = mapped_column(server_default=func.gen_random_uuid())  # 为catalog_id映射 ORM 字段与数据库列。
    # 控制台名称可改动，选择器依然使用稳定的 ID。
    display_name: Mapped[str] = mapped_column(Text)  # 为界面显示名映射 ORM 字段与数据库列。
    # 上游请求里的 model 字段，可独立于展示名修改。
    upstream_name: Mapped[str] = mapped_column(Text)  # 为upstream_name映射 ORM 字段与数据库列。
    # 平台是连接配置的所有者。模型仅保存平台外键与上游自身名称。
    platform_id: Mapped[UUID] = mapped_column()  # 为platform_id映射 ORM 字段与数据库列。
    # 对话、向量或重排。不同模态有不同的配置约束。
    kind: Mapped[str] = mapped_column(Text)  # 为类型标识映射 ORM 字段与数据库列。
    # 禁用后保留配置记录，并从候选列表中移除。
    enabled: Mapped[bool] = mapped_column(Boolean, default=True)  # 为是否启用映射 ORM 字段与数据库列。
    # 为空时沿用上游的温度和输出长度默认值。
    temperature: Mapped[float | None] = mapped_column(Float)  # 为模型采样温度映射 ORM 字段与数据库列。
    max_tokens: Mapped[int | None] = mapped_column(Integer)  # 为生成长度的 Token 上限映射 ORM 字段与数据库列。
    # 传给支持思考参数的对话适配器。
    disable_thinking: Mapped[bool] = mapped_column(Boolean, default=False)  # 为是否关闭上游思考模式映射 ORM 字段与数据库列。
    # 仅向量型有维度，修改后生成新索引身份并重新入库。
    dimensions: Mapped[int | None] = mapped_column(Integer)  # 为向量维数映射 ORM 字段与数据库列。
    # 记录最近改动时间，便于数据库追踪目录更新。
    # 为updated_at映射 ORM 字段与数据库列。
    updated_at: Mapped[datetime] = mapped_column(DateTime(timezone=True), server_default=func.now(), onupdate=func.now())


class RoleBinding(Base):  # 定义 RoleBinding 的数据结构与行为。
    __tablename__ = "role_bindings"  # 设置__tablename__。
    __table_args__ = {"schema": "model_catalog"}  # 设置__table_args__。

    # 每个用户每项职责最多绑定一个默认模型。
    user_id: Mapped[int] = mapped_column(BigInteger, primary_key=True)
    role: Mapped[str] = mapped_column(Text, primary_key=True)
    # 模态和模型 ID 由数据库复合外键一起验证。
    kind: Mapped[str] = mapped_column(Text)  # 为类型标识映射 ORM 字段与数据库列。
    model_id: Mapped[str] = mapped_column(Text)  # 为内部模型 ID映射 ORM 字段与数据库列。


class ChatModelPreference(Base):
    __tablename__ = "chat_model_preferences"
    __table_args__ = (
        ForeignKeyConstraint(
            ("user_id", "model_id"), ("model_catalog.models.user_id", "model_catalog.models.id"),
            ondelete="CASCADE",
        ),
        {"schema": "model_catalog"},
    )

    user_id: Mapped[int] = mapped_column(ForeignKey("identity.users.id", ondelete="CASCADE"), primary_key=True)
    role: Mapped[str] = mapped_column(Text, primary_key=True)
    model_id: Mapped[str] = mapped_column(Text)


class CatalogRevision(Base):  # 定义 CatalogRevision 的数据结构与行为。
    __tablename__ = "revision"  # 设置__tablename__。
    __table_args__ = {"schema": "model_catalog"}  # 设置__table_args__。

    # 各用户的版本行独立锁定，序列化同一目录的读写。
    user_id: Mapped[int] = mapped_column(BigInteger, primary_key=True)
    version: Mapped[int] = mapped_column(BigInteger)  # 为version映射 ORM 字段与数据库列。
