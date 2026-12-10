import { useEffect, useState } from 'react';
import {
  Check,
  Code2,
  Copy,
  ExternalLink,
  Eye,
  EyeOff,
  FileText,
  Trash2,
} from 'lucide-react';
import { ApiError } from '@/shared/api/http';
import { decryptTransportSecret, isTransportSecret } from '@/shared/lib/secretTransport';
import { useKnowledgeSettings, useUpdateKnowledgeSettings } from './api';

const MINERU_FORMATS = ['.pdf', '.docx', '.pptx', '.png', '.jpg'] as const;
const TEXT_FORMATS = ['.md', '.markdown', '.txt'] as const;

export function KnowledgeSettings() {
  const query = useKnowledgeSettings();
  const update = useUpdateKnowledgeSettings();
  const data = query.data;
  const rawToken = data?.mineru_token ?? null;

  const [prevRawToken, setPrevRawToken] = useState<string | null>(null);
  const [savedToken, setSavedToken] = useState('');
  const [decrypting, setDecrypting] = useState(false);
  const [decryptError, setDecryptError] = useState<string | null>(null);
  const [draft, setDraft] = useState<string | null>(null);
  const [reveal, setReveal] = useState(false);
  const [copied, setCopied] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  if (rawToken !== prevRawToken) {
    setPrevRawToken(rawToken);
    const needsDecrypt = Boolean(rawToken && isTransportSecret(rawToken));
    setSavedToken(rawToken && !needsDecrypt ? rawToken : '');
    setDecrypting(needsDecrypt);
    setDecryptError(null);
    setDraft(null);
  }

  useEffect(() => {
    if (!rawToken || !isTransportSecret(rawToken)) {
      return undefined;
    }
    let cancelled = false;
    void decryptTransportSecret(rawToken).then((result) => {
      if (cancelled) return;
      if (result.ok) {
        setSavedToken(result.value ?? '');
        setDecryptError(null);
      } else {
        setSavedToken('');
        setDecryptError(result.reason);
      }
      setDecrypting(false);
    });
    return () => {
      cancelled = true;
    };
  }, [rawToken]);

  const secretBlocked = decrypting || Boolean(decryptError);
  const token = draft ?? savedToken;
  const trimmed = token.trim();
  const hasChanges = !secretBlocked && trimmed !== savedToken;
  const configured = Boolean(data?.has_mineru_token);

  function handleSave() {
    if (secretBlocked) return;
    setNotice(null);
    update.mutate(
      { mineru_token: trimmed },
      {
        onSuccess: (next) => {
          setDraft(null);
          setNotice(next.has_mineru_token ? '已加密保存个人 MinerU Token' : '已清除个人 MinerU Token');
        },
      },
    );
  }

  function handleClear() {
    if (secretBlocked) return;
    setNotice(null);
    update.mutate(
      { mineru_token: '' },
      {
        onSuccess: () => {
          setDraft(null);
          setReveal(false);
          setNotice('已清除个人 MinerU Token');
        },
      },
    );
  }

  async function handleCopy() {
    if (!trimmed || secretBlocked) return;
    try {
      await navigator.clipboard.writeText(trimmed);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      // 忽略剪贴板权限受限。
    }
  }

  const errorMessage = decryptError
    ?? (update.error instanceof ApiError
      ? update.error.message
      : query.error instanceof ApiError
        ? query.error.message
        : update.isError
          ? '保存 MinerU Token 失败，请稍后重试'
          : query.isError
            ? '加载知识库设置失败'
            : null);

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col gap-4 rounded-xl border border-[#E2E8F0] bg-white p-6">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 className="font-headline text-[15px] font-semibold text-[#0F172A]">
            MinerU 开放平台 Token
          </h2>
          <a
            href="https://mineru.net/apiManage/token"
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center gap-1 text-xs font-medium text-[#1D4ED8] hover:underline"
          >
            <span>前往 MinerU 获取 Token</span>
            <ExternalLink className="size-3.5" />
          </a>
        </div>

        <div className="flex flex-col gap-1.5">
          <div className="relative flex items-center">
            <input
              id="mineru-token-input"
              type={reveal ? 'text' : 'password'}
              value={token}
              onChange={(e) => {
                setDraft(e.target.value);
                setNotice(null);
              }}
              placeholder={decrypting ? '正在解密已保存的 MinerU Token…' : '请输入你的 MinerU API Token'}
              autoComplete="off"
              spellCheck={false}
              disabled={query.isPending || update.isPending || secretBlocked}
              className="h-10 w-full rounded-lg border border-[#E2E8F0] bg-white pr-20 pl-3 font-mono text-xs text-[#0F172A] placeholder:font-sans placeholder:text-[#64748B] focus:border-[#1D4ED8] focus:outline-none focus:ring-2 focus:ring-[#1D4ED8]/20 disabled:bg-[#F1F5F9]"
            />
            <div className="absolute right-2 flex items-center gap-1">
              <button
                type="button"
                onClick={() => setReveal((v) => !v)}
                disabled={!token || secretBlocked}
                aria-label={reveal ? '隐藏 Token' : '显示 Token'}
                title={reveal ? '隐藏 Token' : '显示 Token'}
                className="inline-flex size-7 cursor-pointer items-center justify-center rounded-full text-[#475569] hover:bg-[#F1F5F9] disabled:cursor-not-allowed disabled:opacity-40"
              >
                {reveal ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
              </button>
              <button
                type="button"
                onClick={() => void handleCopy()}
                disabled={!trimmed || secretBlocked}
                aria-label="复制 Token"
                title="复制 Token"
                className="inline-flex size-7 cursor-pointer items-center justify-center rounded-full text-[#475569] hover:bg-[#F1F5F9] disabled:cursor-not-allowed disabled:opacity-40"
              >
                {copied ? <Check className="size-4 text-[#0F766E]" /> : <Copy className="size-4" />}
              </button>
            </div>
          </div>

          {notice && (
            <p role="status" className="text-xs font-medium text-[#0F766E]">
              {notice}
            </p>
          )}
          {errorMessage && (
            <p role="alert" className="text-xs font-medium text-[#DC2626]">
              {errorMessage}
            </p>
          )}
        </div>

        <div className="flex flex-wrap items-center justify-end gap-2 border-t border-[#E2E8F0] pt-3">
          {configured && (
            <button
              type="button"
              onClick={handleClear}
              disabled={update.isPending || secretBlocked}
              className="inline-flex h-9 cursor-pointer items-center gap-1.5 rounded-full border border-[#E2E8F0] bg-white px-3.5 text-xs font-medium text-[#0F172A] transition-colors hover:bg-[#F1F5F9] disabled:opacity-50"
            >
              <Trash2 className="size-3.5" />
              <span>清除 Token</span>
            </button>
          )}
          <button
            type="button"
            onClick={handleSave}
            disabled={query.isPending || update.isPending || secretBlocked || !hasChanges}
            className="inline-flex h-9 cursor-pointer items-center rounded-full bg-[#1D4ED8] px-4 text-xs font-medium text-white transition-colors hover:bg-[#2563EB] disabled:cursor-not-allowed disabled:bg-slate-200 disabled:text-slate-400"
          >
            {update.isPending ? '保存中…' : '保存配置'}
          </button>
        </div>
      </div>

      <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
        <section className="flex flex-col gap-3 rounded-xl border border-[#E2E8F0] bg-white p-6">
          <div className="flex items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2">
              <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-[#DBEAFE] text-[#1D4ED8]">
                <FileText className="size-4" />
              </span>
              <h3 className="font-headline text-[15px] font-semibold text-[#0F172A]">
                富格式高精度解析（MinerU）
              </h3>
            </div>
            <span className="shrink-0 whitespace-nowrap rounded-full bg-[#DBEAFE] px-2.5 py-0.5 text-[11px] font-medium text-[#1D4ED8]">
              需 Token
            </span>
          </div>
          <p className="text-[13px] text-[#475569]">
            独立 Worker 异步调用 MinerU 提取结构化 Markdown，支持复杂版面、表格与公式还原
          </p>
          <ul className="flex flex-col gap-1 text-[13px] text-[#475569]">
            <li>• 超长 PDF（超过 200 页或 200 MB）自动按章节书签分批 OCR</li>
            <li>• 内置解析检查点，中断或重启后从已完成批次继续</li>
            <li>• 解析完成后自动进行标题层级整理与父子分块入库</li>
          </ul>
          <div className="flex flex-wrap gap-1.5 pt-1">
            {MINERU_FORMATS.map((ext) => (
              <span
                key={ext}
                className="rounded bg-[#F1F5F9] px-2 py-0.5 font-mono text-[11px] text-[#475569]"
              >
                {ext}
              </span>
            ))}
          </div>
        </section>

        <section className="flex flex-col gap-3 rounded-xl border border-[#E2E8F0] bg-white p-6">
          <div className="flex items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-2">
              <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-[#CCFBF1] text-[#115E59]">
                <Code2 className="size-4" />
              </span>
              <h3 className="font-headline text-[15px] font-semibold text-[#0F172A]">
                纯文本本地直读
              </h3>
            </div>
            <span className="shrink-0 whitespace-nowrap rounded-full bg-[#CCFBF1] px-2.5 py-0.5 text-[11px] font-medium text-[#115E59]">
              免 Token
            </span>
          </div>
          <p className="text-[13px] text-[#475569]">
            Markdown 与纯文本文件由后端直接读取 UTF-8 正文，无需依赖任何外部解析服务
          </p>
          <ul className="flex flex-col gap-1 text-[13px] text-[#475569]">
            <li>• 上传并确认分块参数后立即进入向量索引流程</li>
            <li>• 保留原有 Markdown 章节结构用于父块上下文回溯</li>
            <li>• 适合接口文档、笔记、规范手册等结构化文本</li>
          </ul>
          <div className="flex flex-wrap gap-1.5 pt-1">
            {TEXT_FORMATS.map((ext) => (
              <span
                key={ext}
                className="rounded bg-[#CCFBF1] px-2 py-0.5 font-mono text-[11px] text-[#115E59]"
              >
                {ext}
              </span>
            ))}
          </div>
        </section>
      </div>
    </div>
  );
}
