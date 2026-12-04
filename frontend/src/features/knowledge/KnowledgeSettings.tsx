import { useEffect, useState } from 'react';
import { Check, Copy, Eye, EyeOff, FileText, KeyRound, Trash2 } from 'lucide-react';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { Input } from '@/shared/components/ui/Input';
import { useKnowledgeSettings, useUpdateKnowledgeSettings } from './api';

const cardClass = 'overflow-hidden rounded-xl border border-slate-200/90 bg-white shadow-[0_1px_3px_rgba(15,23,42,0.03)]';
const cardHeaderClass = 'border-b border-slate-100 bg-slate-50/70 px-5 py-3 text-xs font-semibold tracking-wide text-slate-600';
const rowClass = 'grid min-w-0 gap-2.5 px-5 py-4 md:grid-cols-[minmax(0,1fr)_minmax(0,26rem)] md:items-start md:gap-x-6';
const titleClass = 'text-sm font-medium text-slate-900';
const helpClass = 'mt-0.5 text-xs leading-5 text-slate-500';

export function KnowledgeSettings() {
  const query = useKnowledgeSettings();
  const update = useUpdateKnowledgeSettings();
  const data = query.data;

  const [token, setToken] = useState('');
  const [dirty, setDirty] = useState(false);
  const [reveal, setReveal] = useState(false);
  const [copied, setCopied] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    if (data && !dirty) {
      setToken(data.mineru_token ?? '');
    }
  }, [data, dirty]);

  const trimmed = token.trim();
  const savedToken = data?.mineru_token ?? '';
  const hasChanges = trimmed !== savedToken;

  function handleSave() {
    setNotice(null);
    update.mutate(
      { mineru_token: trimmed },
      {
        onSuccess: (next) => {
          setToken(next.mineru_token ?? '');
          setDirty(false);
          setNotice(next.has_mineru_token ? '已加密保存个人 MinerU Token' : '已清除个人 MinerU Token');
        },
      },
    );
  }

  function handleClear() {
    setNotice(null);
    update.mutate(
      { mineru_token: '' },
      {
        onSuccess: () => {
          setToken('');
          setDirty(false);
          setReveal(false);
          setNotice('已清除个人 MinerU Token');
        },
      },
    );
  }

  async function handleCopy() {
    if (!trimmed) return;
    try {
      await navigator.clipboard.writeText(trimmed);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      // 忽略剪贴板权限受限。
    }
  }

  const errorMessage = update.error instanceof ApiError
    ? update.error.message
    : query.error instanceof ApiError
      ? query.error.message
      : update.isError
        ? '保存 MinerU Token 失败，请稍后重试'
        : query.isError
          ? '加载知识库设置失败'
          : null;

  return (
    <div className="space-y-6">
      <section className={cardClass}>
        <div className={cardHeaderClass}>文档解析凭证</div>
        <div className="divide-y divide-slate-100">
          <div className={rowClass}>
            <div>
              <div className="flex items-center gap-2">
                <KeyRound aria-hidden="true" className="size-4 text-slate-500" />
                <span className={titleClass}>MinerU Token</span>
                {data?.has_mineru_token ? (
                  <span className="rounded-full bg-emerald-50 px-2 py-0.5 text-[11px] font-medium text-emerald-700 ring-1 ring-emerald-200/80">
                    已配置个人 Token
                  </span>
                ) : data?.uses_server_fallback ? (
                  <span className="rounded-full bg-amber-50 px-2 py-0.5 text-[11px] font-medium text-amber-700 ring-1 ring-amber-200/80">
                    当前回退服务端默认
                  </span>
                ) : (
                  <span className="rounded-full bg-slate-100 px-2 py-0.5 text-[11px] font-medium text-slate-600 ring-1 ring-slate-200/80">
                    未配置
                  </span>
                )}
              </div>
              <p className={helpClass}>
                用于解析 PDF、Word、PPT 与图片等富格式文档。Token 仅归当前账号所有，服务端使用独立密钥加密存库，不会与其他账号共享。
              </p>
            </div>

            <div className="space-y-2.5">
              <div className="relative flex items-center">
                <Input
                  type={reveal ? 'text' : 'password'}
                  value={token}
                  onChange={(e) => {
                    setToken(e.target.value);
                    setDirty(true);
                    setNotice(null);
                  }}
                  placeholder="粘贴你的 MinerU API Token"
                  autoComplete="off"
                  spellCheck={false}
                  disabled={query.isPending || update.isPending}
                  className="pr-16 font-mono text-xs"
                />
                <div className="absolute right-1.5 flex items-center gap-0.5">
                  <button
                    type="button"
                    onClick={() => setReveal((v) => !v)}
                    disabled={!token}
                    aria-label={reveal ? '隐藏 Token' : '显示 Token'}
                    title={reveal ? '隐藏 Token' : '显示 Token'}
                    className="rounded-md p-1.5 text-slate-400 transition-colors hover:bg-slate-100 hover:text-slate-700 disabled:opacity-40"
                  >
                    {reveal ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
                  </button>
                  <button
                    type="button"
                    onClick={() => void handleCopy()}
                    disabled={!trimmed}
                    aria-label="复制 Token"
                    title="复制 Token"
                    className="rounded-md p-1.5 text-slate-400 transition-colors hover:bg-slate-100 hover:text-slate-700 disabled:opacity-40"
                  >
                    {copied ? <Check className="size-3.5 text-emerald-600" /> : <Copy className="size-3.5" />}
                  </button>
                </div>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="button"
                  size="sm"
                  onClick={handleSave}
                  disabled={query.isPending || update.isPending || !hasChanges}
                >
                  {update.isPending ? '保存中…' : '保存 Token'}
                </Button>
                {data?.has_mineru_token && (
                  <Button
                    type="button"
                    size="sm"
                    variant="secondary"
                    onClick={handleClear}
                    disabled={update.isPending}
                  >
                    <Trash2 className="mr-1 size-3.5" />
                    清除
                  </Button>
                )}
              </div>

              {notice && (
                <p role="status" className="text-xs font-medium text-emerald-700">
                  {notice}
                </p>
              )}
              {errorMessage && (
                <p role="alert" className="text-xs font-medium text-rose-600">
                  {errorMessage}
                </p>
              )}
            </div>
          </div>
        </div>
      </section>

      <section className={cardClass}>
        <div className={cardHeaderClass}>解析格式说明</div>
        <div className="divide-y divide-slate-100">
          <div className={rowClass}>
            <div>
              <div className="flex items-center gap-2">
                <FileText aria-hidden="true" className="size-4 text-slate-500" />
                <span className={titleClass}>需要 MinerU Token 的富格式文档</span>
              </div>
              <p className={helpClass}>
                包含版面分析、公式与表格还原以及超长 PDF 自动分批 OCR。
              </p>
            </div>
            <div className="flex flex-wrap gap-1.5 pt-0.5">
              {['PDF', 'DOC', 'DOCX', 'PPT', 'PPTX', 'PNG', 'JPG', 'JPEG'].map((ext) => (
                <span
                  key={ext}
                  className="rounded-md border border-slate-200 bg-slate-50 px-2 py-0.5 font-mono text-xs text-slate-700"
                >
                  .{ext.toLowerCase()}
                </span>
              ))}
            </div>
          </div>

          <div className={rowClass}>
            <div>
              <span className={titleClass}>直接本地读取的纯文本文档</span>
              <p className={helpClass}>
                无需配置 MinerU Token，上传并确认分块策略后即可直接入库。
              </p>
            </div>
            <div className="flex flex-wrap gap-1.5 pt-0.5">
              {['MD', 'MARKDOWN', 'TXT'].map((ext) => (
                <span
                  key={ext}
                  className="rounded-md border border-emerald-200/80 bg-emerald-50/70 px-2 py-0.5 font-mono text-xs text-emerald-700"
                >
                  .{ext.toLowerCase()}
                </span>
              ))}
            </div>
          </div>
        </div>
      </section>
    </div>
  );
}
