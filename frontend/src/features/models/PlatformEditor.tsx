// 平台是 Base URL 和 API Key 的唯一编辑入口。所有关联模型会共享保存后的连接。

import { useEffect, useState, type FormEvent, type ReactNode } from 'react';
import { Check, Copy, Eye, EyeOff } from 'lucide-react';
import type { ModelPlatform, ModelProvider, ModelProviderOption, PlatformCreate, PlatformUpdate } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { DialogContent } from '@/shared/components/ui/Dialog';
import { Input } from '@/shared/components/ui/Input';
import { Select } from '@/shared/components/ui/Select';
import { decryptTransportSecret, isTransportSecret } from '@/shared/lib/secretTransport';

interface PlatformEditorProps {
  platform?: ModelPlatform;
  providers: ModelProviderOption[];
  pending: boolean;
  error?: string;
  errorAction?: ReactNode;
  onCancel: () => void;
  onCreate: (body: PlatformCreate) => void;
  onUpdate: (body: PlatformUpdate) => void;
}

const fieldClass = 'grid gap-1.5 text-sm font-medium text-zinc-700';

export function PlatformEditor({ platform, providers, pending, error, errorAction, onCancel, onCreate, onUpdate }: PlatformEditorProps) {
  const [name, setName] = useState(platform?.name ?? '');
  const [provider, setProvider] = useState<ModelProvider>(platform?.provider ?? providers[0].name);
  const [url, setUrl] = useState(platform?.base_url ?? '');
  const rawApiKey = platform?.api_key ?? null;
  const initialPlainKey = rawApiKey && !isTransportSecret(rawApiKey) ? rawApiKey : '';
  const [savedKey, setSavedKey] = useState(initialPlainKey);
  const [apiKey, setApiKey] = useState(initialPlainKey);
  const [decrypting, setDecrypting] = useState(Boolean(rawApiKey && isTransportSecret(rawApiKey)));
  const [decryptError, setDecryptError] = useState<string | null>(null);
  const [showKey, setShowKey] = useState(false);
  const [copied, setCopied] = useState(false);
  const [removeKey, setRemoveKey] = useState(false);

  useEffect(() => {
    if (!rawApiKey || !isTransportSecret(rawApiKey)) {
      return undefined;
    }
    let cancelled = false;
    void decryptTransportSecret(rawApiKey).then((result) => {
      if (cancelled) return;
      if (result.ok) {
        const plain = result.value ?? '';
        setSavedKey(plain);
        setApiKey(plain);
        setDecryptError(null);
      } else {
        setSavedKey('');
        setApiKey('');
        setDecryptError(result.reason);
      }
      setDecrypting(false);
    });
    return () => {
      cancelled = true;
    };
  }, [rawApiKey]);

  const option = providers.find((item) => item.name === provider);
  const endpointChanged = platform && (
    platform.provider !== provider || (platform.base_url ?? '').replace(/\/$/, '') !== url.trim().replace(/\/$/, '')
  );

  const requiresKey = option?.requires_api_key === true;
  const canReuseKey = platform?.has_api_key && !endpointChanged;
  const needsKey = requiresKey && !canReuseKey;
  const secretBlocked = decrypting || Boolean(decryptError);

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (secretBlocked) return;
    // 空白的密钥字段不发送。用户勾选清除时才提交 null，避免误删正在使用的 Key。
    const trimmedKey = apiKey.trim();
    const keyChanged = !platform || trimmedKey !== savedKey || Boolean(endpointChanged);
    const body: PlatformCreate = {
      name: name.trim(), provider, base_url: url.trim() || null,
      ...(removeKey ? { api_key: null } : keyChanged && trimmedKey ? { api_key: trimmedKey } : {}),
    };
    if (platform) {
      onUpdate({ ...body, id: platform.id });
    } else {
      onCreate(body);
    }
  }

  return (
    <DialogContent title={platform ? '编辑平台' : '新增平台'} className="w-[calc(100vw-2rem)] max-w-lg max-h-[90dvh] overflow-auto">
      <form className="grid gap-4" onSubmit={submit}>
        <label className={fieldClass}>
          平台名称
          <Input required value={name} maxLength={120} placeholder="例如阿里云百炼" onChange={(event) => setName(event.target.value)} />
        </label>
        <div className={fieldClass}>
          <span>平台厂商</span>
          <Select
            ariaLabel="平台厂商"
            value={provider}
            options={providers.map((item) => ({ value: item.name, label: item.label }))}
            onValueChange={(value) => { setProvider(value as ModelProvider); setRemoveKey(false); }}
          />
        </div>
        <label className={fieldClass}>
          Base URL（选填）
          <Input
            type="text"
            inputMode="url"
            value={url}
            maxLength={2083}
            placeholder={option?.default_base_url ? `默认：${option.default_base_url}` : '留空使用官方默认地址'}
            onChange={(event) => setUrl(event.target.value)}
          />
        </label>
        <label className={fieldClass}>
          API Key
          <div className="flex items-center gap-1.5">
            <Input
              type={showKey ? 'text' : 'password'}
              value={apiKey}
              required={needsKey}
              disabled={removeKey || secretBlocked}
              autoComplete="new-password"
              maxLength={4096}
              className="font-mono"
              placeholder={decrypting ? '正在解密已保存的 API Key…' : requiresKey ? '填写平台 API Key' : '选填'}
              onChange={(event) => setApiKey(event.target.value)}
            />
            <Button
              type="button"
              variant="outline"
              size="icon"
              aria-label={showKey ? '隐藏 API Key' : '显示 API Key'}
              disabled={!apiKey || removeKey || secretBlocked}
              onClick={() => setShowKey((prev) => !prev)}
            >
              {showKey ? <EyeOff aria-hidden="true" className="size-4" /> : <Eye aria-hidden="true" className="size-4" />}
            </Button>
            <Button
              type="button"
              variant="outline"
              size="icon"
              aria-label="复制 API Key"
              disabled={!apiKey || removeKey || secretBlocked}
              onClick={() => {
                void navigator.clipboard?.writeText(apiKey);
                setCopied(true);
                window.setTimeout(() => setCopied(false), 1500);
              }}
            >
              {copied ? <Check aria-hidden="true" className="size-4 text-emerald-600" /> : <Copy aria-hidden="true" className="size-4" />}
            </Button>
          </div>
          {decryptError && <p role="alert" className="text-xs font-normal text-red-700">{decryptError}</p>}
        </label>
        {platform?.has_api_key && !requiresKey && (
          <label className="flex items-center gap-2 text-sm text-zinc-700">
            <input type="checkbox" checked={removeKey} disabled={secretBlocked} onChange={(event) => setRemoveKey(event.target.checked)} />
            清除已保存的 API Key
          </label>
        )}
        {error && <p role="alert" className="text-sm text-red-700">{error}</p>}
        {errorAction}
        <div className="flex justify-end gap-2 border-t border-zinc-100 pt-4">
          <Button type="button" variant="outline" onClick={onCancel} disabled={pending}>取消</Button>
          <Button type="submit" disabled={pending || secretBlocked || !name.trim() || (needsKey && !apiKey.trim())}>{pending ? '正在保存…' : '保存平台'}</Button>
        </div>
      </form>
    </DialogContent>
  );
}
