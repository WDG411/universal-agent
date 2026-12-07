// 模型自动选型排序器：按模型所属领域（对话 / 向量 / 重排 / 语音）过滤专用或异步子类型后，
// 再按「剩余额度最大 → 过期/刷新最快 → 名称排序」挑选默认候选，不修改目录本身。

export interface AutoSelectableModel {
  id: string;
  kind?: string;
  display_name?: string;
  upstream_name?: string;
  label?: string;
  quota_total?: number | null;
  quota_used?: number;
  quota_remaining?: number | null;
  quota_reset_policy?: string | null;
  quota_expires_at?: string | null;
  quota_exhausted?: boolean;
}

const SPECIALIZED_CHAT_PATTERN = /^(?:decision-model|gui-|tongyi-intent-detect)|-(?:ocr|mt|realtime|character)(?:-|$)/i;
const SPECIALIZED_EMBEDDING_PATTERN = /-(?:async|vision|vl)(?:-|$)/i;
const SPECIALIZED_RERANK_PATTERN = /-vl(?:-|$)/i;

function domainSuitabilityTier(model: AutoSelectableModel): number {
  const target = (model.upstream_name ?? model.display_name ?? model.label ?? '').trim().toLowerCase();
  if (!target) return 0;

  // 0: 领域内通用同步模型优先；1: 专用/异步/视觉变体降权垫底（仍保留在目录中供手动选用）。
  if (model.kind === 'chat') {
    return SPECIALIZED_CHAT_PATTERN.test(target) ? 1 : 0;
  }
  if (model.kind === 'embedding') {
    return SPECIALIZED_EMBEDDING_PATTERN.test(target) ? 1 : 0;
  }
  if (model.kind === 'rerank') {
    return SPECIALIZED_RERANK_PATTERN.test(target) ? 1 : 0;
  }
  if (/-async(?:-|$)/i.test(target)) {
    return 1;
  }
  return 0;
}

function resolveRemainingQuota(model: AutoSelectableModel): number | null {
  if (model.quota_exhausted) return 0;
  if (typeof model.quota_remaining === 'number' && Number.isFinite(model.quota_remaining)) {
    return Math.max(0, model.quota_remaining);
  }
  if (typeof model.quota_total === 'number' && Number.isFinite(model.quota_total)) {
    return Math.max(0, model.quota_total - Math.max(0, model.quota_used ?? 0));
  }
  return null;
}

function resolveNextDeadlineMs(model: AutoSelectableModel, nowMs: number): number {
  if (model.quota_expires_at) {
    const parsed = Date.parse(model.quota_expires_at);
    if (Number.isFinite(parsed)) return parsed;
  }
  const policy = (model.quota_reset_policy ?? '').trim().toLowerCase();
  if (!policy) return Number.POSITIVE_INFINITY;

  const now = new Date(nowMs);
  if (policy.includes('daily') || policy.includes('每日') || policy.includes('每天')) {
    return new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1).getTime();
  }
  if (policy.includes('weekly') || policy.includes('每周')) {
    const daysUntilMonday = ((8 - now.getDay()) % 7) || 7;
    return new Date(now.getFullYear(), now.getMonth(), now.getDate() + daysUntilMonday).getTime();
  }
  if (policy.includes('monthly') || policy.includes('month') || policy.includes('每月')) {
    return new Date(now.getFullYear(), now.getMonth() + 1, 1).getTime();
  }
  return Number.POSITIVE_INFINITY;
}

function quotaTier(remaining: number | null): number {
  // 0: 有剩余额度优先；1: 无额度信息居中；2: 已耗尽垫底。
  if (remaining !== null && remaining > 0) return 0;
  if (remaining === null) return 1;
  return 2;
}

export function compareAutoSelectableModels(
  left: AutoSelectableModel,
  right: AutoSelectableModel,
  nowMs: number = Date.now(),
): number {
  const domainDiff = domainSuitabilityTier(left) - domainSuitabilityTier(right);
  if (domainDiff !== 0) return domainDiff;

  const leftRemaining = resolveRemainingQuota(left);
  const rightRemaining = resolveRemainingQuota(right);
  const tierDiff = quotaTier(leftRemaining) - quotaTier(rightRemaining);
  if (tierDiff !== 0) return tierDiff;

  if (leftRemaining !== null && rightRemaining !== null && leftRemaining !== rightRemaining) {
    return rightRemaining - leftRemaining;
  }

  const deadlineDiff = resolveNextDeadlineMs(left, nowMs) - resolveNextDeadlineMs(right, nowMs);
  if (deadlineDiff !== 0) return deadlineDiff;

  const leftName = (left.display_name ?? left.label ?? left.id).trim();
  const rightName = (right.display_name ?? right.label ?? right.id).trim();
  const byName = leftName.localeCompare(rightName, 'zh-CN', { numeric: true, sensitivity: 'base' });
  if (byName !== 0) return byName;

  return left.id.localeCompare(right.id);
}

export function pickBestModel<T extends AutoSelectableModel>(
  candidates: readonly T[],
  nowMs: number = Date.now(),
): T | undefined {
  if (!candidates.length) return undefined;
  let best = candidates[0];
  for (let index = 1; index < candidates.length; index += 1) {
    const candidate = candidates[index];
    if (compareAutoSelectableModels(candidate, best, nowMs) < 0) {
      best = candidate;
    }
  }
  return best;
}
