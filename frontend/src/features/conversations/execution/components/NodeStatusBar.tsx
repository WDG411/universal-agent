// 将执行节点和等待状态转换为靠近输入框的可读提示。

import { AlertCircle, Loader2, PauseCircle } from 'lucide-react';

interface NodeStatusBarProps {
  activeNode: string | null;
  status: 'idle' | 'streaming' | 'interrupted' | 'error';
}

function progressLabel(node: string | null) {
  if (node === 'review_node') return '正在进行合规审核';
  if (node?.endsWith('.tools')) return '正在获取所需信息';
  if (node && node !== 'route_node') return '正在准备回答';
  return '正在理解你的请求';
}

export function NodeStatusBar({ activeNode, status }: NodeStatusBarProps) {
  if (status === 'idle') return null;

  const Icon = status === 'streaming' ? Loader2 : status === 'interrupted' ? PauseCircle : AlertCircle;
  const label = status === 'streaming' ? progressLabel(activeNode)
    : status === 'interrupted' ? '等待你的回复' : '本次回复未能完成';

  return (
    <div
      role="status"
      className="mx-auto mb-2 flex max-w-3xl items-center gap-2 px-1 text-xs text-on-surface-variant"
    >
      <Icon
        aria-hidden="true"
        className={
          status === 'streaming'
            ? 'h-3.5 w-3.5 animate-spin text-primary'
            : status === 'error'
              ? 'h-3.5 w-3.5 text-error'
              : 'h-3.5 w-3.5 text-warning'
        }
      />
      <span>{label}</span>
    </div>
  );
}
