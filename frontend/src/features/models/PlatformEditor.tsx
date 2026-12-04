// 平台是 Base URL 和 API Key 的唯一编辑入口。所有关联模型会共享保存后的连接。

import { useState, type FormEvent, type ReactNode } from 'react';
import { Check, Copy, Eye, EyeOff } from 'lucide-react';
import type { ModelPlatform, ModelProvider, ModelProviderOption, PlatformCreate, PlatformUpdate } from '@/protocol/api';  // 复用前后端互通的数据契约。
import { Button } from '@/shared/components/ui/Button';  // 引入 @/shared/components/ui/Button 提供的能力。
import { DialogContent } from '@/shared/components/ui/Dialog';  // 引入 @/shared/components/ui/Dialog 提供的能力。
import { Input } from '@/shared/components/ui/Input';  // 引入 @/shared/components/ui/Input 提供的能力。

interface PlatformEditorProps {  // 定义 PlatformEditorProps 所使用的字段或可选类型。
  platform?: ModelPlatform;  // 提供 platform 的值或类型约束。
  providers: ModelProviderOption[];  // 提供 providers 的值或类型约束。
  pending: boolean;  // 提供 pending 的值或类型约束。
  error?: string;  // 提供 error 的值或类型约束。
  errorAction?: ReactNode;
  onCancel: () => void;  // 将 onCancel 交给此控件处理交互。
  onCreate: (body: PlatformCreate) => void;  // 将 onCreate 交给此控件处理交互。
  onUpdate: (body: PlatformUpdate) => void;  // 将 onUpdate 交给此控件处理交互。
}  // 结束或衔接当前声明、表达式或组件参数。

const fieldClass = 'grid gap-1.5 text-sm font-medium text-zinc-700';  // 计算或保存 fieldClass。

export function PlatformEditor({ platform, providers, pending, error, errorAction, onCancel, onCreate, onUpdate }: PlatformEditorProps) {
  const [name, setName] = useState(platform?.name ?? '');  // 从 Hook 取得并跟踪 name。
  const [provider, setProvider] = useState<ModelProvider>(platform?.provider ?? providers[0].name);  // 从 Hook 取得并跟踪上游连接使用的模型提供商。
  const [url, setUrl] = useState(platform?.base_url ?? '');  // 从 Hook 取得并跟踪请求或引用的目标地址。
  const savedKey = platform?.api_key ?? '';
  const [apiKey, setApiKey] = useState(savedKey);
  const [showKey, setShowKey] = useState(false);
  const [copied, setCopied] = useState(false);
  const [removeKey, setRemoveKey] = useState(false);  // 从 Hook 取得并跟踪 removeKey。
  const option = providers.find((item) => item.name === provider);  // 计算或保存 option。
  const endpointChanged = platform && (  // 计算或保存 endpointChanged。
    platform.provider !== provider || (platform.base_url ?? '').replace(/\/$/, '') !== url.trim().replace(/\/$/, '')  // 补全当前数据结构或表达式的这一项。
  );  // 结束或衔接当前声明、表达式或组件参数。

  const requiresKey = option?.requires_api_key === true;
  const canReuseKey = platform?.has_api_key && !endpointChanged;
  const needsKey = requiresKey && !canReuseKey;

  function submit(event: FormEvent<HTMLFormElement>) {  // 声明 submit 的调用入口及其输入约定。
    event.preventDefault();  // 执行 event.preventDefault，更新或消费当前数据。
    // 空白的密钥字段不发送。用户勾选清除时才提交 null，避免误删正在使用的 Key。
    const trimmedKey = apiKey.trim();
    const keyChanged = !platform || trimmedKey !== savedKey || Boolean(endpointChanged);
    const body: PlatformCreate = {
      name: name.trim(), provider, base_url: url.trim() || null,
      ...(removeKey ? { api_key: null } : keyChanged && trimmedKey ? { api_key: trimmedKey } : {}),
    };
    if (platform) {  // 仅在当前条件满足时执行后续逻辑。
      onUpdate({ ...body, id: platform.id });  // 执行 onUpdate，更新或消费当前数据。
    } else {  // 前面的条件未满足时处理替代路径。
      onCreate(body);  // 执行 onCreate，更新或消费当前数据。
    }  // 结束或衔接当前声明、表达式或组件参数。
  }  // 结束或衔接当前声明、表达式或组件参数。

  return (  // 返回当前状态下的组件内容。
    <DialogContent title={platform ? '编辑平台' : '新增平台'} className="w-[calc(100vw-2rem)] max-w-lg max-h-[90dvh] overflow-auto">{/* 渲染 DialogContent 组件或元素。 */}
      <form className="grid gap-4" onSubmit={submit}>{/* 建立用户输入和提交的表单。 */}
        <label className={fieldClass}>{/* 标注输入项并关联控件。 */}
          平台名称{/* 呈现当前控件的可见文本或子项。 */}
          <Input required value={name} maxLength={120} placeholder="例如自建模型网关" onChange={(event) => setName(event.target.value)} />{/* 渲染 Input 组件或元素。 */}
        </label>{/* 结束 label 对应的界面区域。 */}
        <label className={fieldClass}>{/* 标注输入项并关联控件。 */}
          提供商协议{/* 呈现当前控件的可见文本或子项。 */}
          <select className="h-9 w-full rounded-lg border border-zinc-200 bg-white px-2 text-sm" value={provider} onChange={(event) => { setProvider(event.target.value as ModelProvider); setRemoveKey(false); }}>{/* 渲染 select 组件或元素。 */}
            {providers.map((item) => <option key={item.name} value={item.name}>{item.label}</option>)}{/* 将表达式计算的值放入当前界面区域。 */}
          </select>{/* 结束 select 对应的界面区域。 */}
        </label>{/* 结束 label 对应的界面区域。 */}
        <label className={fieldClass}>{/* 标注输入项并关联控件。 */}
          Base URL{/* 呈现当前控件的可见文本或子项。 */}
          <Input type="url" value={url} maxLength={2083} placeholder={option?.default_base_url || '留空使用默认地址'} onChange={(event) => setUrl(event.target.value)} />{/* 渲染 Input 组件或元素。 */}
        </label>{/* 结束 label 对应的界面区域。 */}
        <label className={fieldClass}>
          API Key
          <div className="flex items-center gap-1.5">
            <Input
              type={showKey ? 'text' : 'password'}
              value={apiKey}
              required={needsKey}
              disabled={removeKey}
              autoComplete="new-password"
              maxLength={4096}
              className="font-mono"
              placeholder={canReuseKey ? '留空沿用' : requiresKey ? '填写平台 API Key' : '选填'}
              onChange={(event) => setApiKey(event.target.value)}
            />
            <Button
              type="button"
              variant="outline"
              size="icon"
              aria-label={showKey ? '隐藏 API Key' : '显示 API Key'}
              disabled={!apiKey || removeKey}
              onClick={() => setShowKey((prev) => !prev)}
            >
              {showKey ? <EyeOff aria-hidden="true" className="size-4" /> : <Eye aria-hidden="true" className="size-4" />}
            </Button>
            <Button
              type="button"
              variant="outline"
              size="icon"
              aria-label="复制 API Key"
              disabled={!apiKey || removeKey}
              onClick={() => {
                void navigator.clipboard?.writeText(apiKey);
                setCopied(true);
                window.setTimeout(() => setCopied(false), 1500);
              }}
            >
              {copied ? <Check aria-hidden="true" className="size-4 text-emerald-600" /> : <Copy aria-hidden="true" className="size-4" />}
            </Button>
          </div>
        </label>
        {platform?.has_api_key && !requiresKey && (  // 补全当前数据结构或表达式的这一项。
          <label className="flex items-center gap-2 text-sm text-zinc-700">{/* 标注输入项并关联控件。 */}
            <input type="checkbox" checked={removeKey} onChange={(event) => setRemoveKey(event.target.checked)} />{/* 渲染 input 组件或元素。 */}
            清除已保存的 API Key{/* 呈现当前控件的可见文本或子项。 */}
          </label>  // 结束 label 对应的界面区域。
        )}{/* 结束或衔接当前声明、表达式或组件参数。 */}
        {endpointChanged && platform?.has_api_key && !requiresKey && <p className="text-xs text-zinc-600">更换连接时，请重新填写或清除 API Key</p>}{/* 仅在相应状态成立时显示这部分内容。 */}
        {platform && <p className="text-xs text-zinc-500">保存会更新该平台下的所有模型。向量连接变更会重新建立索引。</p>}{/* 仅在相应状态成立时显示这部分内容。 */}
        {error && <p role="alert" className="text-sm text-red-700">{error}</p>}{/* 仅在相应状态成立时显示这部分内容。 */}
        {errorAction}
        <div className="flex justify-end gap-2 border-t border-zinc-100 pt-4">{/* 用容器组织本组内容和布局。 */}
          <Button type="button" variant="outline" onClick={onCancel} disabled={pending}>取消</Button>{/* 渲染 Button 组件或元素。 */}
          <Button type="submit" disabled={pending || !name.trim() || (needsKey && !apiKey.trim())}>{pending ? '正在保存…' : '保存平台'}</Button>{/* 渲染 Button 组件或元素。 */}
        </div>{/* 结束 div 对应的界面区域。 */}
      </form>{/* 结束 form 对应的界面区域。 */}
    </DialogContent>  // 结束 DialogContent 对应的界面区域。
  );  // 结束或衔接当前声明、表达式或组件参数。
}  // 结束或衔接当前声明、表达式或组件参数。
