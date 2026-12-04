import { useEffect, useState } from 'react';
import { Link } from 'react-router-dom';
import {
  ArrowUpRight,
  Check,
  CheckCircle2,
  Copy,
  ExternalLink,
  Eye,
  EyeOff,
  FileCode2,
  FileText,
  KeyRound,
  ShieldCheck,
  Trash2,
} from 'lucide-react';
import { ApiError } from '@/shared/api/http';
import { Button } from '@/shared/components/ui/Button';
import { Input } from '@/shared/components/ui/Input';
import { cn } from '@/shared/lib/cn';
import { useKnowledgeSettings, useUpdateKnowledgeSettings } from './api';

const MINERU_FORMATS = ['.pdf', '.doc', '.docx', '.ppt', '.pptx', '.png', '.jpg', '.jpeg'] as const;
const TEXT_FORMATS = ['.md', '.markdown', '.txt'] as const;

function formatUpdatedAt(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return null;
  return date.toLocaleString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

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
  const configured = Boolean(data?.has_mineru_token);
  const updatedText = formatUpdatedAt(data?.updated_at);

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
      {/* 顶部状态总览条 */}
      <section className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-slate-200/90 bg-white px-6 py-4 shadow-[0_1px_3px_rgba(15,23,42,0.03)]">
        <div className="flex items-center gap-3.5">
          <span
            aria-hidden="true"
            className={cn(
              'grid size-9 shrink-0 place-items-center rounded-xl border',
              configured
                ? 'border-[#CCFBF1] bg-[#CCFBF1] text-[#0F766E]'
                : 'border-slate-200 bg-slate-50 text-slate-500',
            )}
          >
            {configured ? <CheckCircle2 className="size-4.5" /> : <KeyRound className="size-4.5" />}
          </span>
          <div>
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-sm font-semibold text-slate-900">
                {configured ? '富格式文档解析已就绪' : '尚未配置个人 MinerU Token'}
              </span>
              <span
                className={cn(
                  'rounded-full px-2 py-0.5 text-[11px] font-medium ring-1',
                  configured
                    ? 'bg-[#CCFBF1] text-[#115E59] ring-[#CCFBF1]'
                    : 'bg-slate-100 text-slate-600 ring-slate-200/80',
                )}
              >
                {configured ? '已配置' : '待配置'}
              </span>
            </div>
            <p className="mt-0.5 text-xs text-slate-500">
              {configured
                ? (updatedText ? `最近更新于 ${updatedText}，解析 PDF / Office / 图片时将使用你的个人配额。` : '解析 PDF / Office / 图片时将使用你的个人配额。')
                : '纯文本（MD / TXT）可直接入库；解析 PDF、Word、PPT 与图片需先配置你自己的 MinerU Token。'}
            </p>
          </div>
        </div>
        <Link
          to="/knowledge"
          className="inline-flex shrink-0 items-center gap-1 rounded-full border border-[#E2E8F0] bg-white px-3.5 py-1.5 text-xs font-medium text-slate-700 transition-colors hover:border-slate-300 hover:bg-slate-50 hover:text-slate-950"
        >
          前往知识库
          <ArrowUpRight className="size-3.5 text-slate-400" />
        </Link>
      </section>

      {/* MinerU Token 主配置卡片 */}
      <section className="overflow-hidden rounded-2xl border border-slate-200/90 bg-white shadow-[0_1px_3px_rgba(15,23,42,0.03)]">
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-slate-100 px-6 py-4">
          <div className="flex items-center gap-2.5">
            <h2 className="text-sm font-semibold text-slate-900">MinerU 开放平台 Token</h2>
            <span className="inline-flex items-center gap-1 rounded-md bg-slate-100 px-2 py-0.5 text-[11px] font-medium text-slate-600">
              <ShieldCheck className="size-3 text-slate-500" />
              独立密钥加密 · 账号隔离
            </span>
          </div>
          <a
            href="https://mineru.net/apiManage/token"
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center gap-1 text-xs font-medium text-blue-600 transition-colors hover:text-blue-700"
          >
            前往 MinerU 获取 Token
            <ExternalLink className="size-3" />
          </a>
        </div>

        <div className="space-y-3 px-6 py-5">
          <div>
            <label htmlFor="mineru-token-input" className="block text-xs font-medium text-slate-700">
              API Token
            </label>
            <p className="mt-0.5 text-xs text-slate-500">
              粘贴你在 MinerU 开放平台申请的个人 Token。保存后会自动回显，可随时点击右侧眼睛图标查看明文或复制。
            </p>
          </div>

          <div className="relative flex max-w-2xl items-center">
            <Input
              id="mineru-token-input"
              type={reveal ? 'text' : 'password'}
              value={token}
              onChange={(e) => {
                setToken(e.target.value);
                setDirty(true);
                setNotice(null);
              }}
              placeholder="请输入你的 MinerU API Token"
              autoComplete="off"
              spellCheck={false}
              disabled={query.isPending || update.isPending}
              className="h-10 pr-20 font-mono text-xs"
            />
            <div className="absolute right-1.5 flex items-center gap-0.5">
              <button
                type="button"
                onClick={() => setReveal((v) => !v)}
                disabled={!token}
                aria-label={reveal ? '隐藏 Token' : '显示 Token'}
                title={reveal ? '隐藏 Token' : '显示 Token'}
                className="cursor-pointer rounded-md p-1.5 text-slate-400 transition-colors hover:bg-slate-100 hover:text-slate-700 disabled:cursor-not-allowed disabled:opacity-40"
              >
                {reveal ? <EyeOff className="size-4" /> : <Eye className="size-4" />}
              </button>
              <button
                type="button"
                onClick={() => void handleCopy()}
                disabled={!trimmed}
                aria-label="复制 Token"
                title="复制 Token"
                className="cursor-pointer rounded-md p-1.5 text-slate-400 transition-colors hover:bg-slate-100 hover:text-slate-700 disabled:cursor-not-allowed disabled:opacity-40"
              >
                {copied ? <Check className="size-4 text-emerald-600" /> : <Copy className="size-4" />}
              </button>
            </div>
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

        <div className="flex flex-wrap items-center justify-between gap-3 border-t border-slate-100 bg-slate-50/70 px-6 py-3.5">
          <p className="text-xs text-slate-500">
            服务端不提供公共模型 API 或解析 Token，仅使用当前账号自行配置的凭证。
          </p>
          <div className="flex items-center gap-2">
            {configured && (
              <Button
                type="button"
                size="sm"
                variant="secondary"
                onClick={handleClear}
                disabled={update.isPending}
              >
                <Trash2 className="mr-1 size-3.5" />
                清除 Token
              </Button>
            )}
            <Button
              type="button"
              size="sm"
              onClick={handleSave}
              disabled={query.isPending || update.isPending || !hasChanges}
            >
              {update.isPending ? '保存中…' : '保存配置'}
            </Button>
          </div>
        </div>
      </section>

      {/* 双栏解析管道说明 */}
      <div className="grid gap-5 md:grid-cols-2">
        <section className="flex flex-col justify-between rounded-2xl border border-slate-200/90 bg-white p-6 shadow-[0_1px_3px_rgba(15,23,42,0.03)]">
          <div>
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2.5">
                <span className="grid size-8 place-items-center rounded-lg border border-[#DBEAFE] bg-[#DBEAFE] text-[#1D4ED8]">
                  <FileText className="size-4" />
                </span>
                <h3 className="text-sm font-semibold text-slate-900">富格式高精度解析（MinerU）</h3>
              </div>
              <span className="rounded-md rounded-full bg-[#DBEAFE] px-2.5 py-0.5 text-[11px] font-medium text-[#1D4ED8]">
                需个人 Token
              </span>
            </div>
            <p className="mt-3 text-xs leading-relaxed text-slate-500">
              独立 Worker 异步调用 MinerU 提取结构化 Markdown，支持复杂版面、表格与公式还原。
            </p>
            <ul className="mt-3.5 space-y-1.5 text-xs text-slate-600">
              <li className="flex items-center gap-2">
                <span className="size-1.5 rounded-full bg-blue-500" />
                超长 PDF（超过 200 页或 200 MB）自动按章节书签分批 OCR
              </li>
              <li className="flex items-center gap-2">
                <span className="size-1.5 rounded-full bg-blue-500" />
                内置解析检查点，中断或重启后从已完成批次继续
              </li>
              <li className="flex items-center gap-2">
                <span className="size-1.5 rounded-full bg-blue-500" />
                解析完成后自动进行标题层级整理与父子分块入库
              </li>
            </ul>
          </div>

          <div className="mt-5 flex flex-wrap gap-1.5 border-t border-slate-100 pt-4">
            {MINERU_FORMATS.map((ext) => (
              <span
                key={ext}
                className="rounded-md border border-slate-200 bg-slate-50 px-2 py-0.5 font-mono text-[11px] text-slate-700"
              >
                {ext}
              </span>
            ))}
          </div>
        </section>

        <section className="flex flex-col justify-between rounded-2xl border border-slate-200/90 bg-white p-6 shadow-[0_1px_3px_rgba(15,23,42,0.03)]">
          <div>
            <div className="flex items-center justify-between gap-2">
              <div className="flex items-center gap-2.5">
                <span className="grid size-8 place-items-center rounded-lg border border-emerald-200/80 bg-emerald-50/80 text-emerald-600">
                  <FileCode2 className="size-4" />
                </span>
                <h3 className="text-sm font-semibold text-slate-900">纯文本本地直读</h3>
              </div>
              <span className="rounded-md rounded-full bg-[#CCFBF1] px-2.5 py-0.5 text-[11px] font-medium text-[#115E59]">
                免 Token
              </span>
            </div>
            <p className="mt-3 text-xs leading-relaxed text-slate-500">
              Markdown 与纯文本文件由后端直接读取 UTF-8 正文，无需依赖任何外部解析服务。
            </p>
            <ul className="mt-3.5 space-y-1.5 text-xs text-slate-600">
              <li className="flex items-center gap-2">
                <span className="size-1.5 rounded-full bg-emerald-500" />
                上传并确认分块参数后立即进入向量索引流程
              </li>
              <li className="flex items-center gap-2">
                <span className="size-1.5 rounded-full bg-emerald-500" />
                保留原有 Markdown 章节结构用于父块上下文回溯
              </li>
              <li className="flex items-center gap-2">
                <span className="size-1.5 rounded-full bg-emerald-500" />
                适合接口文档、笔记、规范手册等结构化文本
              </li>
            </ul>
          </div>

          <div className="mt-5 flex flex-wrap gap-1.5 border-t border-slate-100 pt-4">
            {TEXT_FORMATS.map((ext) => (
              <span
                key={ext}
                className="rounded-md border border-[#CCFBF1] bg-[#CCFBF1] px-2 py-0.5 font-mono text-[11px] text-[#115E59]"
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
