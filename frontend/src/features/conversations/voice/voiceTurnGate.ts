// 实时语音轮次门控（与 Android 端 VoiceTurnGate 同构）：
// - onTurnStart 解锁新轮次；
// - interrupt / hardCancel 屏蔽已打断轮次的在途残帧（assistant_token / soft_pause / resume_playback / turn_done）；
// - onDone 释放当前轮次；
// - 永不拦截 vad_state、transcript_final 等用户侧或会话级信令。

import type { VoiceDataChannelEvent } from '@/protocol/voice';

const NEVER_BLOCKED_EVENTS: ReadonlySet<VoiceDataChannelEvent['type']> = new Set([
  'vad_state',
  'transcript_partial',
  'transcript_final',
  'session_ready',
  'turn_start',
  'error',
  'call_state',
  'dtmf_sent',
]);

export interface TurnDoneResult {
  accepted: boolean;
  completedTurnId?: string;
}

export class VoiceTurnGate {
  private activeTurnId: string | undefined = undefined;
  private blockedTurnId: string | undefined = undefined;
  private interrupted = false;

  getCurrentTurnId(): string | undefined {
    return this.activeTurnId;
  }

  isInterrupted(): boolean {
    return this.interrupted;
  }

  /** 新轮次开始：解锁门控并绑定当前 turnId。 */
  onTurnStart(turnId?: string): string | undefined {
    const normalized = turnId?.trim() || undefined;
    this.interrupted = false;
    if (normalized && normalized === this.blockedTurnId) {
      this.blockedTurnId = undefined;
    }
    this.activeTurnId = normalized;
    return normalized;
  }

  /** 本地主动打断：记录被屏蔽轮次并在下次 onTurnStart 前拦截残帧。 */
  interrupt(turnId?: string): void {
    const normalized = turnId?.trim() || undefined;
    this.blockedTurnId = normalized ?? this.activeTurnId ?? this.blockedTurnId;
    this.activeTurnId = undefined;
    this.interrupted = true;
  }

  /** 服务端下发 hard_cancel：仅对当前有效轮次生效，返回是否需要执行打断清理。 */
  hardCancel(turnId?: string): boolean {
    const normalized = turnId?.trim() || undefined;
    if (normalized && this.activeTurnId && normalized !== this.activeTurnId) {
      return false;
    }
    if (this.interrupted && (!normalized || normalized === this.blockedTurnId)) {
      return false;
    }
    this.blockedTurnId = normalized ?? this.activeTurnId ?? this.blockedTurnId;
    this.activeTurnId = undefined;
    this.interrupted = true;
    return true;
  }

  /** 判断指定信令是否允许通过当前轮次门控。 */
  shouldAccept(eventType: VoiceDataChannelEvent['type'], turnId?: string): boolean {
    if (NEVER_BLOCKED_EVENTS.has(eventType)) {
      return true;
    }
    const normalized = turnId?.trim() || undefined;
    if (normalized && this.blockedTurnId && normalized === this.blockedTurnId) {
      return false;
    }
    if (this.interrupted) {
      return false;
    }
    if (normalized && this.activeTurnId && normalized !== this.activeTurnId) {
      return false;
    }
    return true;
  }

  /** 轮次结束：校验合法性后释放当前轮次。 */
  onDone(turnId?: string): TurnDoneResult {
    const normalized = turnId?.trim() || undefined;
    if (!this.shouldAccept('turn_done', normalized)) {
      return { accepted: false };
    }
    const completedTurnId = normalized ?? this.activeTurnId;
    this.activeTurnId = undefined;
    return { accepted: true, completedTurnId };
  }

  /** 会话断开或重连时彻底重置门控状态。 */
  reset(): void {
    this.activeTurnId = undefined;
    this.blockedTurnId = undefined;
    this.interrupted = false;
  }
}
