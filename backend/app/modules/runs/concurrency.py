# 为一次发送、恢复或删除操作预留会话执行权。该注册表随应用实例存在，作用范围为当前进程。

from collections.abc import Iterator  # 引入 Iterator，供下文使用。
from contextlib import contextmanager  # 引入 contextmanager，供下文使用。
from uuid import UUID  # 使用贯穿 API、数据库和检查点的标准标识类型。

from .exceptions import ThreadBusyError  # 引入 ThreadBusyError，供下文使用。


class RunGate:  # 限制一个会话同时只能运行一条操作。
    """同一应用进程内的会话执行权，在开流前获取并持有到响应结束。"""

    def __init__(self) -> None:  # 初始化实例持有的依赖与内部状态。
        self._active_threads: set[UUID] = set()  # 为self._active_threads设置标志或创建去重集合。

    # 占用检查和写入之间没有异步切换点。通过 finally 释放，覆盖正常结束、异常和请求取消。
    @contextmanager  # 由 contextmanager 为下方定义注册运行行为。
    def reserve(self, thread_id: UUID) -> Iterator[None]:  # 声明 reserve 入口，具体输入和返回值由签名约束。
        if thread_id in self._active_threads:  # 仅当条件成立时执行：会话 ID属于当前实例的 _active_threads。
            raise ThreadBusyError()  # 抛出创建 ThreadBusyError 实例，交由上层处理。
        self._active_threads.add(thread_id)  # 把当前对象纳入会话或集合。
        try:  # 在受保护的作用域执行下列步骤，退出时进入对应处理。
            yield  # 将运行控制权交给调用方，返回后开始释放资源。
        finally:  # 无论任务成功、异常或取消，都执行资源收尾。
            self._active_threads.discard(thread_id)  # 调用 discard 处理当前值。
