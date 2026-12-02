// 模型选择现有平台连接，单独编辑上游名称、类型和生成参数。

import { useState, type FormEvent, type ReactNode } from 'react';
import type { ModelCreate, ModelEntry, ModelKind, ModelPlatform, ModelProviderOption, ModelUpdate } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import { DialogContent } from '@/shared/components/ui/Dialog';  // 引入 @/shared/components/ui/Dialog 提供的能力。
import { Input } from '@/shared/components/ui/Input';  // 引入 @/shared/components/ui/Input 提供的能力。
import { modelKindLabel } from './labels';  // 引入 ./labels 提供的能力。

interface ModelEditorProps {  // 定义 ModelEditorProps 所使用的字段或可选类型。
  entry?: ModelEntry;  // 提供 entry 的值或类型约束。
  providers: ModelProviderOption[];  // 提供 providers 的值或类型约束。
  platforms: ModelPlatform[];  // 提供 platforms 的值或类型约束。
  pending: boolean;  // 提供 pending 的值或类型约束。
  error?: string;  // 提供 error 的值或类型约束。
  errorAction?: ReactNode;
  onCancel: () => void;  // 将 onCancel 交给此控件处理交互。
  onCreate: (body: ModelCreate) => void;  // 将 onCreate 交给此控件处理交互。
  onUpdate: (body: ModelUpdate) => void;  // 将 onUpdate 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

const selectClass = 'h-9 w-full rounded-lg border border-zinc-200 bg-white px-2 text-sm';  // 计算或保存 selectClass。
const fieldClass = 'grid min-w-0 gap-1.5 text-sm font-medium text-zinc-700';  // 计算或保存 fieldClass。
const upstreamExamples: Partial<Record<ModelKind, string>> = {
  asr: 'paraformer-realtime-v2',
  tts: 'cosyvoice-v3.5-flash',
};

export function ModelEditor({ entry, providers, platforms, pending, error, errorAction, onCancel, onCreate, onUpdate }: ModelEditorProps) {
  // 字符串草稿允许用户清空数字或地址，提交时再转换为协议值。
  const [platformId, setPlatformId] = useState(entry?.platform_id ?? platforms[0]?.id ?? '');  // 从 Hook 取得并跟踪 platformId。
  const [kind, setKind] = useState<ModelKind>(entry?.kind ?? 'chat');  // 从 Hook 取得并跟踪载荷类型标识。
  const [upstreamName, setUpstreamName] = useState(entry?.upstream_name ?? '');  // 从 Hook 取得并跟踪 upstreamName。
  const [name, setName] = useState(entry?.display_name ?? '');  // 从 Hook 取得并跟踪 name。
  const [enabled, setEnabled] = useState(entry?.enabled ?? true);  // 从 Hook 取得并跟踪是否启用这项能力。
  const [temperature, setTemperature] = useState(entry?.temperature?.toString() ?? '');  // 从 Hook 取得并跟踪 temperature。
  const [maxTokens, setMaxTokens] = useState(entry?.max_tokens?.toString() ?? '');  // 从 Hook 取得并跟踪 maxTokens。
  const [disableThinking, setDisableThinking] = useState(entry?.disable_thinking ?? false);  // 从 Hook 取得并跟踪 disableThinking。
  const [dimensions, setDimensions] = useState(entry?.dimensions?.toString() ?? '');  // 从 Hook 取得并跟踪 dimensions。
  const platform = platforms.find((item) => item.id === platformId);  // 计算或保存 platform。
  const providerOption = providers.find((option) => option.name === platform?.provider);  // 计算或保存 providerOption。

  function updatePlatform(next: string) {  // 声明 updatePlatform 的调用入口及其输入约定。
    setPlatformId(next);  // 执行 setPlatformId，更新或消费当前数据。
    // 更换平台后只允许目标协议支持的模型类型。
    const nextPlatform = platforms.find((item) => item.id === next);  // 计算或保存 nextPlatform。
    const nextProvider = providers.find((option) => option.name === nextPlatform?.provider);  // 计算或保存 nextProvider。
    if (nextProvider && !nextProvider.kinds.includes(kind)) setKind(nextProvider.kinds[0]);  // 仅在当前条件满足时执行后续逻辑。
  }  // 结束或衔接当前声明、表达式或组件参数。

  function submit(event: FormEvent<HTMLFormElement>) {  // 声明 submit 的调用入口及其输入约定。
    // 模型请求只提交平台 ID。地址与凭证由所属平台解析。
    event.preventDefault();  // 执行 event.preventDefault，更新或消费当前数据。
    const body: ModelCreate = {  // 计算或保存HTTP 请求正文。
      upstream_name: upstreamName.trim(),  // 提供 upstream_name 的值或类型约束。
      display_name: name.trim() || upstreamName.trim(),  // 记录界面显示名称。
      platform_id: platformId,  // 提供 platform_id 的值或类型约束。
      kind,  // 补全当前数据结构或表达式的这一项。
      enabled,  // 补全当前数据结构或表达式的这一项。
      temperature: kind === 'chat' && temperature !== '' ? Number(temperature) : null,  // 提供 temperature 的值或类型约束。
      max_tokens: kind === 'chat' && maxTokens !== '' ? Number(maxTokens) : null,  // 提供 max_tokens 的值或类型约束。
      disable_thinking: kind === 'chat' && disableThinking,  // 提供 disable_thinking 的值或类型约束。
      dimensions: kind === 'embedding' ? Number(dimensions) : null,  // 提供 dimensions 的值或类型约束。
    };  // 结束或衔接当前声明、表达式或组件参数。
    if (entry) {  // 仅在当前条件满足时执行后续逻辑。
      onUpdate({ ...body, id: entry.id });  // 执行 onUpdate，更新或消费当前数据。
    } else {  // 前面的条件未满足时处理替代路径。
      onCreate(body);  // 执行 onCreate，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <DialogContent title={entry ? '编辑模型' : '新增模型'} className="w-[calc(100vw-2rem)] max-w-xl max-h-[90dvh] overflow-auto">{/* 渲染 DialogContent 组件或元素。 */}
      <form className="grid gap-4" onSubmit={submit}>{/* 建立用户输入和提交的表单。 */}
        <div className="grid gap-3 sm:grid-cols-2">{/* 用容器组织本组内容和布局。 */}
          <label className={fieldClass}>{/* 标注输入项并关联控件。 */}
            显示名称{/* 呈现当前控件的可见文本或子项。 */}
            <Input value={name} maxLength={120} placeholder="留空使用上游模型名称" onChange={(event) => setName(event.target.value)} />{/* 渲染 Input 组件或元素。 */}
          </label>{/* 结束 label 对应的界面区域。 */}
          <label className={fieldClass}>{/* 标注输入项并关联控件。 */}
            上游模型名称{/* 呈现当前控件的可见文本或子项。 */}
            <Input value={upstreamName} required maxLength={180} placeholder={`例如 ${upstreamExamples[kind] ?? 'qwen3.5:4b'}`} onChange={(event) => setUpstreamName(event.target.value)} />
          </label>{/* 结束 label 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
        <div className="grid grid-cols-2 gap-3">{/* 用容器组织本组内容和布局。 */}
          <label className={fieldClass}>{/* 标注输入项并关联控件。 */}
            所属平台{/* 呈现当前控件的可见文本或子项。 */}
            <select className={selectClass} value={platformId} required onChange={(event) => updatePlatform(event.target.value)}>{/* 渲染 select 组件或元素。 */}
              {platforms.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}{/* 将表达式计算的值放入当前界面区域。 */}
            </select>{/* 结束 select 对应的界面区域。 */}
          </label>{/* 结束 label 对应的界面区域。 */}
          <label className={fieldClass}>{/* 标注输入项并关联控件。 */}
            类型{/* 呈现当前控件的可见文本或子项。 */}
            <select className={selectClass} value={kind} onChange={(event) => setKind(event.target.value as ModelKind)}>{/* 渲染 select 组件或元素。 */}
              {providerOption?.kinds.map((option) => <option key={option} value={option}>{modelKindLabel[option]}</option>)}{/* 将表达式计算的值放入当前界面区域。 */}
            </select>{/* 结束 select 对应的界面区域。 */}
          </label>{/* 结束 label 对应的界面区域。 */}
        </div>{/* 结束 div 对应的界面区域。 */}

        {kind === 'embedding' && (  // 补全当前数据结构或表达式的这一项。
          <label className={fieldClass}>{/* 标注输入项并关联控件。 */}
            向量维度{/* 呈现当前控件的可见文本或子项。 */}
            <Input type="number" min={1} max={65536} required value={dimensions} onChange={(event) => setDimensions(event.target.value)} />{/* 渲染 Input 组件或元素。 */}
            {entry && <span className="text-xs font-normal text-zinc-500">修改向量维度或上游连接后，相关已入库文档会重新排队建立索引。</span>}{/* 仅在相应状态成立时显示这部分内容。 */}
          </label>  // 结束 label 对应的界面区域。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        {kind === 'chat' && (  // 补全当前数据结构或表达式的这一项。
          <>{/* 将一组 JSX 子项合并，避免额外的 DOM 容器。 */}
            <div className="grid grid-cols-2 gap-3">{/* 用容器组织本组内容和布局。 */}
              <label className={fieldClass}>{/* 标注输入项并关联控件。 */}
                温度{/* 呈现当前控件的可见文本或子项。 */}
                <Input type="number" min={0} max={2} step="any" value={temperature} placeholder="上游默认值" onChange={(event) => setTemperature(event.target.value)} />{/* 渲染 Input 组件或元素。 */}
              </label>{/* 结束 label 对应的界面区域。 */}
              <label className={fieldClass}>{/* 标注输入项并关联控件。 */}
                最大输出 Token{/* 呈现当前控件的可见文本或子项。 */}
                <Input type="number" min={1} max={1000000} value={maxTokens} placeholder="上游默认值" onChange={(event) => setMaxTokens(event.target.value)} />{/* 渲染 Input 组件或元素。 */}
              </label>{/* 结束 label 对应的界面区域。 */}
            </div>{/* 结束 div 对应的界面区域。 */}
            <label className="flex items-center gap-2 text-sm text-zinc-700">{/* 标注输入项并关联控件。 */}
              <input type="checkbox" checked={disableThinking} onChange={(event) => setDisableThinking(event.target.checked)} />{/* 渲染 input 组件或元素。 */}
              禁用思考{/* 呈现当前控件的可见文本或子项。 */}
            </label>{/* 结束 label 对应的界面区域。 */}
          </>  // 结束当前 JSX 片段。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        <label className="flex items-center gap-2 text-sm text-zinc-700">{/* 标注输入项并关联控件。 */}
          <input type="checkbox" checked={enabled} onChange={(event) => setEnabled(event.target.checked)} />{/* 渲染 input 组件或元素。 */}
          启用模型{/* 呈现当前控件的可见文本或子项。 */}
        </label>{/* 结束 label 对应的界面区域。 */}
        {error && <p role="alert" className="text-sm text-red-700">{error}</p>}{/* 仅在相应状态成立时显示这部分内容。 */}
        {errorAction}
        <div className="flex justify-end gap-2 border-t border-zinc-100 pt-4">{/* 用容器组织本组内容和布局。 */}
          <Button type="button" variant="outline" onClick={onCancel} disabled={pending}>取消</Button>{/* 渲染 Button 组件或元素。 */}
          <Button type="submit" disabled={pending || !upstreamName.trim() || !platformId}>{pending ? '正在保存…' : '保存模型'}</Button>{/* 渲染 Button 组件或元素。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
      </form>{/* 结束 form 对应的界面区域。 */}
    </DialogContent>  // 结束 DialogContent 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
