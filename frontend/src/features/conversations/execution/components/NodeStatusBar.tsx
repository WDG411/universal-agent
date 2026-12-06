// 将执行节点和等待状态转换为靠近输入框的可读提示。

import { AlertCircle, Loader2, PauseCircle } from 'lucide-react';  // 使用轻量图标表达操作。

interface NodeStatusBarProps {  // 定义 NodeStatusBarProps 所使用的字段或可选类型。
  activeNode: string | null;  // 提供 activeNode 的值或类型约束。
  status: 'idle' | 'streaming' | 'interrupted' | 'error';  // 记录当前执行或资源状态。
}  // 结束或衔接当前声明、表达式或组件参数。

function progressLabel(node: string | null) {  // 声明 progressLabel 的调用入口及其输入约定。
  if (node === 'review_node') return '正在进行合规审核';  // 仅在当前条件满足时执行后续逻辑。
  if (node?.endsWith('.tools')) return '正在获取所需信息';  // 仅在当前条件满足时执行后续逻辑。
  if (node && node !== 'route_node') return '正在准备回答';  // 仅在当前条件满足时执行后续逻辑。
  return '正在理解你的请求';  // 以当前分支的结果结束本步骤。
}  // 结束或衔接当前声明、表达式或组件参数。

export function NodeStatusBar({ activeNode, status }: NodeStatusBarProps) {  // 声明 NodeStatusBar 的调用入口及其输入约定。
  if (status === 'idle') return null;  // 仅在当前条件满足时执行后续逻辑。

  const Icon = status === 'streaming' ? Loader2 : status === 'interrupted' ? PauseCircle : AlertCircle;  // 计算或保存 Icon。
  const label = status === 'streaming' ? progressLabel(activeNode)  // 计算或保存 label。
    : status === 'interrupted' ? '等待你的回复' : '本次回复未能完成';  // 补全当前数据结构或表达式的这一项。

  return (  // 返回当前状态下的组件内容。
    <div role="status" className="mx-auto mb-2 flex max-w-3xl items-center gap-2 px-1 text-xs text-zinc-600">{/* 用容器组织本组内容和布局。 */}
      <Icon aria-hidden="true" className={status === 'streaming' ? 'h-3.5 w-3.5 animate-spin' : 'h-3.5 w-3.5'} />{/* 渲染 Icon 组件或元素。 */}
      <span>{label}</span>{/* 渲染行内文字或图标。 */}
    </div>  // 结束 div 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
