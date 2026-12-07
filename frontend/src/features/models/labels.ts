// 展示标签集中在这里，模型支持的类型由后端目录提供。
import type { ModelKind, ModelRoleGroup } from '@/protocol/api';  // 复用前后端互通的数据契约。

export const modelKindLabel: Record<ModelKind, string> = {  // 补全当前数据结构或表达式的这一项。
  chat: '对话', embedding: '向量', rerank: '重排',  // 提供 chat 的值或类型约束。
  asr: '语音识别', tts: '语音合成', vision: '视觉',
};  // 结束或衔接当前声明、表达式或组件参数。

// 职责和模型来自 API。这里定义两个区域的顺序和标题。
export const modelRoleGroups: ReadonlyArray<{ id: ModelRoleGroup; label: string }> = [  // 补全当前数据结构或表达式的这一项。
  { id: 'graph', label: '对话流程' },  // 补全当前数据结构或表达式的这一项。
  { id: 'knowledge', label: '知识库' },  // 补全当前数据结构或表达式的这一项。
];  // 结束或衔接当前声明、表达式或组件参数。
