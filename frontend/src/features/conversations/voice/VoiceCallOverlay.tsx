// 全双工实时语音通话浮层（对齐 Stitch WebVoiceCall.html：暖纸面/暖炭黑双主题、无边框柔光球与居中双语字幕流）。

import { useState } from 'react';
import { motion } from 'motion/react';
import { Captions, CaptionsOff, Mic, MicOff, PhoneOff, Settings2, Square, Volume2 } from 'lucide-react';
import { ThemeToggleButton } from '@/shared/components/ui/ThemeToggleButton';
import { cn } from '@/shared/lib/cn';
import type { VoiceCallPhaseState, VoiceCallState, VoiceConnectionQuality } from './voiceCallReducer';

type ActiveVoiceVisualState = Exclude<VoiceCallPhaseState, 'off'>;

const QUALITY_BADGE: Partial<
  Record<VoiceConnectionQuality, { label: string; className: string }>
> = {
  excellent: { label: '信号极佳', className: 'border-success/30 bg-success/12 text-success' },
  good: { label: '信号良好', className: 'border-outline-variant bg-surface-container-low text-on-surface-variant' },
  poor: { label: '网络较弱', className: 'border-warning/35 bg-warning/15 text-warning' },
  lost: { label: '连接中断', className: 'border-error/35 bg-error-container text-on-error-container' },
};

interface VoiceCallOverlayProps {
  state: VoiceCallState;
  voiceLabel: string;
  transportLabel?: string;
  speed: number;
  kbCount: number;
  onToggleMute: () => void;
  onManualInterrupt: () => void;
  onResumeAudioPlayback?: () => void;
  onOpenSettings: () => void;
  onHangUp: () => void;
}

const STATE_META: Record<
  ActiveVoiceVisualState,
  { label: string; sublabel: string; dotClass: string; orbBgClass: string }
> = {
  connecting: {
    label: '正在连接麦克风…',
    sublabel: '请允许浏览器麦克风权限',
    dotClass: 'bg-outline animate-pulse',
    orbBgClass: 'bg-surface-container-highest/70',
  },
  reconnecting: {
    label: '网络重连中…',
    sublabel: '网络波动，正在恢复实时语音通话',
    dotClass: 'bg-warning animate-pulse',
    orbBgClass: 'bg-warning/25',
  },
  muted: {
    label: '麦克风已静音',
    sublabel: '轻点下方麦克风按钮恢复对话',
    dotClass: 'bg-outline/60',
    orbBgClass: 'bg-surface-container-high/55',
  },
  checking_barge_in: {
    label: '已暂停播报',
    sublabel: '继续说话可打断，停顿后恢复回答',
    dotClass: 'bg-warning animate-pulse',
    orbBgClass: 'bg-warning/28',
  },
  speaking: {
    label: '正在播报…',
    sublabel: '直接开口即可打断，随口附和不会中断',
    dotClass: 'bg-primary',
    orbBgClass: 'bg-primary/28',
  },
  thinking: {
    label: '正在思考…',
    sublabel: '正在组织口语回复',
    dotClass: 'bg-primary/70 animate-pulse',
    orbBgClass: 'bg-primary/20',
  },
  listening_active: {
    label: '正在聆听…',
    sublabel: '说完停顿片刻即可自动发送',
    dotClass: 'bg-primary',
    orbBgClass: 'bg-primary/24',
  },
  listening_idle: {
    label: '请说话',
    sublabel: '实时语音通话中，退出后记录自动保留',
    dotClass: 'bg-success',
    orbBgClass: 'bg-primary/16',
  },
};

export function VoiceCallOverlay({
  state,
  voiceLabel,
  transportLabel,
  speed,
  kbCount,
  onToggleMute,
  onManualInterrupt,
  onResumeAudioPlayback,
  onOpenSettings,
  onHangUp,
}: VoiceCallOverlayProps) {
  const [showCaptions, setShowCaptions] = useState(true);
  const qualityBadge = state.connectionQuality ? QUALITY_BADGE[state.connectionQuality] : undefined;
  const visualState: ActiveVoiceVisualState =
    state.phase === 'off' ? 'listening_idle' : state.phase;
  const meta = STATE_META[visualState];
  const canInterrupt =
    visualState === 'speaking' ||
    visualState === 'thinking' ||
    visualState === 'checking_barge_in';

  const orbScale =
    visualState === 'listening_active'
      ? [1, 1.12, 1.03, 1.1, 1]
      : visualState === 'speaking'
        ? [1, 1.09, 0.99, 1.07, 1]
        : visualState === 'thinking' || visualState === 'checking_barge_in'
          ? [1, 1.06, 1]
          : visualState === 'reconnecting'
            ? [1, 1.05, 1]
            : visualState === 'listening_idle'
              ? [1, 1.04, 1]
              : 1;

  const orbDuration =
    visualState === 'listening_active'
      ? 1.6
      : visualState === 'speaking'
        ? 1.9
        : visualState === 'thinking' || visualState === 'checking_barge_in'
          ? 1.7
          : 2.4;

  const isWave =
    visualState === 'connecting' ||
    visualState === 'reconnecting' ||
    visualState === 'thinking' ||
    visualState === 'speaking';

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.2 }}
      role="dialog"
      aria-modal="true"
      aria-label="实时语音通话"
      className="fixed inset-0 z-50 flex h-dvh flex-col justify-between bg-background text-on-surface"
    >
      {/* 顶部信息栏 */}
      <header className="flex items-center justify-between gap-2 px-4 py-4 sm:px-8 sm:py-6">
        <div className="flex flex-wrap items-center gap-2">
          <span className="inline-flex items-center gap-2 rounded-full border border-outline-variant bg-surface-container-low px-3 py-1.5 text-xs font-medium text-on-surface">
            <span className={cn('size-2 rounded-full', meta.dotClass)} aria-hidden="true" />
            {voiceLabel}
          </span>
          <span className="rounded-full border border-outline-variant bg-surface-container-low px-2.5 py-1 font-mono text-[11px] tabular-nums text-on-surface-variant">
            {speed.toFixed(1)}x
          </span>
          {transportLabel && (
            <span className="rounded-full border border-success/30 bg-success/12 px-2.5 py-1 text-[11px] font-medium text-success">
              {transportLabel}
            </span>
          )}
          {qualityBadge && (
            <span className={cn('rounded-full border px-2.5 py-1 text-[11px] font-medium', qualityBadge.className)}>
              {qualityBadge.label}
            </span>
          )}
          {kbCount > 0 && (
            <span className="rounded-full border border-primary/25 bg-primary/10 px-2.5 py-1 text-[11px] font-medium text-primary">
              已挂载 {kbCount} 个知识库
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <button
            type="button"
            onClick={() => setShowCaptions((prev) => !prev)}
            title={showCaptions ? '隐藏实时字幕' : '显示实时字幕'}
            aria-label={showCaptions ? '隐藏实时字幕' : '显示实时字幕'}
            className="inline-flex size-9 cursor-pointer items-center justify-center rounded-full border border-outline-variant bg-surface-container-low text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-on-surface"
          >
            {showCaptions ? <Captions className="size-4" /> : <CaptionsOff className="size-4" />}
          </button>
          <ThemeToggleButton />
          <button
            type="button"
            onClick={onOpenSettings}
            title="语音与音色设置"
            aria-label="语音与音色设置"
            className="inline-flex size-9 cursor-pointer items-center justify-center rounded-full border border-outline-variant bg-surface-container-low text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-on-surface"
          >
            <Settings2 className="size-4" />
          </button>
        </div>
      </header>

      {/* 中央区：柔和无边框呼吸光球 + 居中实时字幕流 */}
      <main className="relative mx-auto flex min-h-0 w-full max-w-2xl flex-1 flex-col items-center justify-center gap-6 px-6">
        <div className="relative flex size-56 items-center justify-center sm:size-64">
          <motion.div
            animate={{ scale: orbScale }}
            transition={{ duration: orbDuration, repeat: visualState === 'muted' ? 0 : Infinity, ease: 'easeInOut' }}
            className={cn(
              'absolute inset-0 rounded-full transition-colors duration-300',
              meta.orbBgClass,
            )}
          />
          <motion.div
            animate={{ scale: visualState === 'muted' ? 1 : [1, 1.07, 1] }}
            transition={{ duration: orbDuration * 0.9, repeat: visualState === 'muted' ? 0 : Infinity, ease: 'easeInOut' }}
            className={cn(
              'relative size-40 rounded-full transition-colors duration-300 sm:size-44',
              visualState === 'muted' ? 'bg-surface-container-high/80' : 'bg-primary/32',
            )}
          />
        </div>

        {/* 居中无边框实时字幕流 */}
        {showCaptions && (state.lastTranscript || state.assistantCaption) && (
          <div className="w-full max-w-xl space-y-2.5 text-center">
            {state.lastTranscript && (
              <p className="text-sm leading-relaxed text-on-surface-variant sm:text-[15px]">
                {state.lastTranscript}
              </p>
            )}
            {state.assistantCaption && (
              <p className="max-h-32 overflow-y-auto text-base font-medium leading-relaxed text-on-surface sm:text-lg">
                {state.assistantCaption}
              </p>
            )}
          </div>
        )}
      </main>

      {/* 底部状态指示点 + 圆形控制坞 */}
      <footer className="flex flex-col items-center gap-5 px-6 pb-[max(2rem,env(safe-area-inset-bottom))] pt-4">
        <div className="flex flex-col items-center gap-1.5 text-center">
          {state.audioPlaybackBlocked && onResumeAudioPlayback && (
            <button
              type="button"
              onClick={onResumeAudioPlayback}
              className="mb-1 inline-flex cursor-pointer items-center gap-1.5 rounded-full border border-warning/40 bg-warning/18 px-3.5 py-1.5 text-xs font-medium text-on-surface transition-colors hover:bg-warning/28"
            >
              <Volume2 className="size-3.5" />
              浏览器已静音，点击恢复扬声器声音
            </button>
          )}
          {state.bargeInHint && (
            <span className="mb-1 inline-flex items-center gap-1.5 rounded-full border border-primary/25 bg-primary/10 px-3 py-1 text-xs font-medium text-primary">
              {state.bargeInHint}
            </span>
          )}
          {state.error && (
            <span
              role="alert"
              className="mb-1 max-w-md rounded-xl border border-error/25 bg-error-container px-3.5 py-2 text-xs text-on-error-container"
            >
              {state.error}
            </span>
          )}

          {/* 3 点状态动效指示 */}
          <div className="mb-1 flex items-center gap-2" aria-hidden="true">
            {[0, 1, 2].map((idx) => (
              <motion.span
                key={idx}
                animate={
                  visualState === 'muted'
                    ? { scale: 1, opacity: 0.35 }
                    : { scale: isWave ? [0.82, 1.28, 0.82] : [0.85, 1.08, 0.85], opacity: [0.55, 0.95, 0.55] }
                }
                transition={{
                  duration: visualState === 'thinking' ? 0.9 : 1.3,
                  delay: idx * 0.16,
                  repeat: visualState === 'muted' ? 0 : Infinity,
                  ease: 'easeInOut',
                }}
                className={cn(
                  'size-2.5 rounded-full',
                  visualState === 'speaking' || visualState === 'listening_active' ? 'bg-primary' : 'bg-outline',
                )}
              />
            ))}
          </div>

          <p className="font-headline text-lg font-semibold tracking-tight text-on-surface">{meta.label}</p>
          <p className="text-xs text-on-surface-variant sm:text-sm">{meta.sublabel}</p>
        </div>

        <div className="flex items-center justify-center gap-7">
          <div className="flex flex-col items-center gap-2">
            <button
              type="button"
              onClick={onToggleMute}
              aria-label={state.muted ? '取消静音' : '静音'}
              className={cn(
                'inline-flex size-14 cursor-pointer items-center justify-center rounded-full border transition-colors',
                state.muted
                  ? 'border-error/30 bg-error-container text-on-error-container hover:opacity-90'
                  : 'border-outline-variant bg-surface-container-low text-on-surface hover:bg-surface-container-high',
              )}
            >
              {state.muted ? <MicOff className="size-6" /> : <Mic className="size-6" />}
            </button>
            <span className="text-xs text-on-surface-variant">{state.muted ? '已静音' : '静音'}</span>
          </div>

          <div className="flex flex-col items-center gap-2">
            <button
              type="button"
              onClick={onHangUp}
              aria-label="挂断通话"
              className="inline-flex size-16 cursor-pointer items-center justify-center rounded-full bg-error text-on-error shadow-float transition-transform hover:opacity-90 active:scale-95"
            >
              <PhoneOff className="size-6" />
            </button>
            <span className="text-xs text-on-surface-variant">挂断</span>
          </div>

          <div className="flex flex-col items-center gap-2">
            <button
              type="button"
              disabled={!canInterrupt}
              onClick={onManualInterrupt}
              aria-label="打断当前播报"
              className={cn(
                'inline-flex size-14 items-center justify-center rounded-full border transition-colors',
                canInterrupt
                  ? 'cursor-pointer border-outline-variant bg-surface-container-high text-on-surface hover:bg-surface-container-highest'
                  : 'cursor-not-allowed border-outline-variant/60 bg-surface-container-low text-on-surface-variant/45',
              )}
            >
              <Square className="size-5" />
            </button>
            <span className="text-xs text-on-surface-variant">打断</span>
          </div>
        </div>
      </footer>
    </motion.div>
  );
}
