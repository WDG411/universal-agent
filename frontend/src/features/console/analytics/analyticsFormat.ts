// 数据大屏纯函数格式化工具与图表元数据常量（暖陶土/暖青铜/暖琥珀/暖石色板，全站零绿色）。

import type { DailyMetricPoint } from '../analyticsApi';

export type SeriesPoint = DailyMetricPoint & { shortDate: string };

export const MODEL_KIND_META: Record<string, { label: string; color: string }> = {
  chat: { label: '对话 Chat', color: 'var(--color-primary)' },
  embedding: { label: '向量 Embed', color: 'var(--color-success)' },
  rerank: { label: '精排 Rerank', color: 'var(--color-warning)' },
  asr: { label: '语音识别 ASR', color: '#C47B3E' },
  tts: { label: '语音合成 TTS', color: 'var(--color-outline)' },
};

export const PROVIDER_LABELS: Record<string, string> = {
  dashscope: '阿里百炼',
  openai: 'OpenAI',
  deepseek: 'DeepSeek',
  ollama: 'Ollama',
};

export function formatBytes(bytes: number): string {
  if (bytes <= 0) return '0 B';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

export function formatDuration(ms: number): string {
  if (ms <= 0) return '—';
  if (ms < 1000) return `${ms} ms`;
  return `${(ms / 1000).toFixed(2)} s`;
}

export function computeDeltaPercent(current: number, previous: number): number | null {
  if (previous <= 0 && current <= 0) return 0;
  if (previous <= 0) return null;
  return Math.round(((current - previous) / previous) * 100);
}
