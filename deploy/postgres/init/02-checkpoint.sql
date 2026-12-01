-- 供 langgraph-checkpoint-postgres 3.2.1 直接读写的表结构。容器启动时一次性建表。
BEGIN;  -- 以单一事务开始准备这一组数据库对象。

CREATE SCHEMA checkpoint;  -- 隔离 LangGraph 原生持久化表。

-- 快照保存图状态、逻辑版本和父快照引用。thread_id 对应业务会话的 UUID 字符串。
CREATE TABLE checkpoint.checkpoints (  -- 记录每轮图状态快照和父快照关系。
    thread_id text NOT NULL,  -- 用会话 UUID 字符串关联同一个图的持久状态。
    checkpoint_ns text NOT NULL DEFAULT '',  -- 区分主图及各子图使用的检查点命名空间。
    checkpoint_id text NOT NULL,  -- 单个图状态快照的标识。
    parent_checkpoint_id text,  -- 关联上一步快照，供图检查点追踪历史。
    type text,  -- Saver 用于还原对应载荷的序列化类型。
    checkpoint jsonb NOT NULL,  -- 图状态主体和通道引用的 JSON 结构。
    metadata jsonb NOT NULL DEFAULT '{}',  -- Saver 记录的额外快照属性。
    PRIMARY KEY (thread_id, checkpoint_ns, checkpoint_id)  -- 组合字段唯一定位一条图状态或通道写入。
);  -- 结束本表定义并应用列和约束。

-- 将不能内联在 JSON 的通道值按版本保存，避免各快照重复存储同一对象。
CREATE TABLE checkpoint.checkpoint_blobs (  -- 独立保存需按通道版本读取的序列化数据。
    thread_id text NOT NULL,  -- 用会话 UUID 字符串关联同一个图的持久状态。
    checkpoint_ns text NOT NULL DEFAULT '',  -- 区分主图及各子图使用的检查点命名空间。
    channel text NOT NULL,  -- LangGraph 通道的名称。
    version text NOT NULL,  -- 保存目录版本或单条图通道的版本。
    type text NOT NULL,  -- Saver 用于还原对应载荷的序列化类型。
    blob bytea,  -- Saver 按类型解码的二进制内容。
    PRIMARY KEY (thread_id, checkpoint_ns, channel, version)  -- 组合字段唯一定位一条图状态或通道写入。
);  -- 结束本表定义并应用列和约束。

-- 节点待写值、人机中断及恢复信息通过任务和序号关联。
CREATE TABLE checkpoint.checkpoint_writes (  -- 记录节点产生且可恢复的通道写入。
    thread_id text NOT NULL,  -- 用会话 UUID 字符串关联同一个图的持久状态。
    checkpoint_ns text NOT NULL DEFAULT '',  -- 区分主图及各子图使用的检查点命名空间。
    checkpoint_id text NOT NULL,  -- 单个图状态快照的标识。
    task_id text NOT NULL,  -- 标识写入所属任务。
    idx integer NOT NULL,  -- 标识同一任务下的写入序号，参与唯一定位。
    channel text NOT NULL,  -- LangGraph 通道的名称。
    type text,  -- Saver 用于还原对应载荷的序列化类型。
    blob bytea NOT NULL,  -- Saver 按类型解码的二进制内容。
    task_path text NOT NULL DEFAULT '',  -- 记录写入的任务路径，供子图恢复使用。
    PRIMARY KEY (thread_id, checkpoint_ns, checkpoint_id, task_id, idx)  -- 组合字段唯一定位一条图状态或通道写入。
);  -- 结束本表定义并应用列和约束。

-- 与 Saver 按会话读取和删除所有快照的访问路径保持一致。
CREATE INDEX checkpoints_thread_id_idx ON checkpoint.checkpoints (thread_id);  -- 支持按会话批量读取或删除检查点关联记录。
CREATE INDEX checkpoint_blobs_thread_id_idx ON checkpoint.checkpoint_blobs (thread_id);  -- 支持按会话批量读取或删除检查点关联记录。
CREATE INDEX checkpoint_writes_thread_id_idx ON checkpoint.checkpoint_writes (thread_id);  -- 支持按会话批量读取或删除检查点关联记录。

COMMIT;  -- 确认当前脚本中的表、索引或初始数据。
