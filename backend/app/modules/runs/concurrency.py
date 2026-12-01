# 为一次发送、恢复或删除操作预留会话执行权。该注册表随应用实例存在，作用范围为当前进程。

from collections.abc import Iterator
from contextlib import contextmanager
from uuid import UUID

from .exceptions import ThreadBusyError


class RunGate:
    """同一应用进程内的会话执行权，在开流前获取并持有到响应结束。"""

    def __init__(self) -> None:
        self._active_threads: set[UUID] = set()

    # 占用检查和写入之间没有异步切换点。通过 finally 释放，覆盖正常结束、异常和请求取消。
    @contextmanager
    def reserve(self, thread_id: UUID) -> Iterator[None]:
        if thread_id in self._active_threads:
            raise ThreadBusyError()
        self._active_threads.add(thread_id)
        try:
            yield
        finally:
            self._active_threads.discard(thread_id)
