import { useState } from 'react';
import { motion } from 'motion/react';
import { Captions, CaptionsOff, Mic, MicOff, PhoneOff, Settings2, Square } from 'lucide-react';
import type { VoiceCallPhaseState, VoiceCallState } from './voiceCallReducer';

type ActiveVoiceVisualState = Exclude<VoiceCallPhaseState, 'off'>;

interface VoiceCallOverlayProps {
  state: VoiceCallState;
  voiceLabel: string;
  transportLabel?: string;
  speed: number;
  kbCount: number;
  onToggleMute: () => void;
  onManualInterrupt: () => void;
  onOpenSettings: () => void;
  onHangUp: () => void;
}

const STATE_META: Record<
  ActiveVoiceVisualState,
  { label: string; sublabel: string; orbClass: string; ringClass: string }
> = {
  connecting: {
    label: '正在连接麦克风…',
    sublabel: '请允许浏览器麦克风权限',
    orbClass: 'from-slate-500 via-slate-600 to-slate-700',
    ringClass: 'border-slate-400/30',
  },
  reconnecting: {
    label: '正在重连…',
    sublabel: '网络波动，正在恢复实时语音通话',
    orbClass: 'from-amber-500 via-orange-500 to-amber-600',
    ringClass: 'border-amber-300/45',
  },
  muted: {
    label: '麦克风已静音',
    sublabel: '点击下方麦克风按钮恢复对话',
    orbClass: 'from-slate-600 via-slate-700 to-slate-800',
    ringClass: 'border-slate-500/20',
  },
  checking_barge_in: {
    label: '正在听你插话…',
    sublabel: '语义识别中，若为附和将继续播报',
    orbClass: 'from-amber-400 via-sky-500 to-indigo-600',
    ringClass: 'border-amber-300/45',
  },
  speaking: {
    label: '正在回答',
    sublabel: '可直接开口提问打断，随口附和不会中断',
    orbClass: 'from-cyan-400 via-blue-500 to-indigo-600',
    ringClass: 'border-cyan-300/45',
  },
  thinking: {
    label: '思考中…',
    sublabel: '正在组织口语回复',
    orbClass: 'from-indigo-400 via-violet-500 to-purple-600',
    ringClass: 'border-violet-300/45',
  },
  listening_active: {
    label: '正在聆听…',
    sublabel: '说完停顿片刻即可自动发送',
    orbClass: 'from-emerald-400 via-teal-500 to-cyan-600',
    ringClass: 'border-emerald-300/50',
  },
  listening_idle: {
    label: '请说话',
    sublabel: '实时语音通话中，退出后记录自动保留',
    orbClass: 'from-sky-400 via-blue-500 to-indigo-500',
    ringClass: 'border-sky-300/35',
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
  onOpenSettings,
  onHangUp,
}: VoiceCallOverlayProps) {
  const [showCaptions, setShowCaptions] = useState(true);
  const visualState: ActiveVoiceVisualState =
    state.phase === 'off' ? 'listening_idle' : state.phase;
  const meta = STATE_META[visualState];
  const canInterrupt =
    visualState === 'speaking' ||
    visualState === 'thinking' ||
    visualState === 'checking_barge_in';

  const orbScale =
    visualState === 'listening_active'
      ? [1, 1.14, 1.04, 1.12, 1]
      : visualState === 'speaking'
        ? [1, 1.09, 0.98, 1.07, 1]
        : visualState === 'thinking' || visualState === 'checking_barge_in'
          ? [1, 1.06, 1]
          : visualState === 'reconnecting'
            ? [1, 1.05, 1]
            : visualState === 'listening_idle'
              ? [1, 1.03, 1]
              : 1;

  const orbDuration =
    visualState === 'listening_active'
      ? 1.4
      : visualState === 'speaking'
        ? 1.8
        : visualState === 'thinking' || visualState === 'checking_barge_in'
          ? 1.5
          : visualState === 'reconnecting'
            ? 1.6
            : 3.2;

  const showPulseRings =
    visualState === 'listening_active' ||
    visualState === 'speaking' ||
    visualState === 'checking_barge_in' ||
    visualState === 'reconnecting';

  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      exit={{ opacity: 0 }}
      transition={{ duration: 0.2 }}
      role="dialog"
      aria-modal="true"
      aria-label="实时语音通话"
      className="fixed inset-0 z-50 flex flex-col justify-between bg-gradient-to-b from-slate-950 via-slate-900 to-indigo-950 text-white backdrop-blur-xl"
    >
      {/* 顶部信息栏 */}
      <header className="flex items-center justify-between px-4 py-4 sm:px-8">
        <div className="flex flex-wrap items-center gap-2">
          <span className="inline-flex items-center gap-2 rounded-full border border-white/15 bg-white/10 px-3 py-1 text-xs font-medium text-slate-100">
            <span
              className={`size-2 rounded-full ${
                visualState === 'reconnecting' ? 'animate-pulse bg-amber-400' : 'bg-emerald-400'
              }`}
            />
            {voiceLabel}
          </span>
          <span className="rounded-full border border-white/10 bg-white/5 px-2.5 py-1 text-xs text-slate-300">
            {speed.toFixed(1)}x
          </span>
          {transportLabel && (
            <span className="rounded-full border border-emerald-400/25 bg-emerald-400/10 px-2.5 py-1 text-xs text-emerald-200">
              {transportLabel}
            </span>
          )}
          {kbCount > 0 && (
            <span className="rounded-full border border-sky-400/25 bg-sky-400/10 px-2.5 py-1 text-xs text-sky-200">
              已挂载 {kbCount} 个知识库
            </span>
          )}
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            onClick={() => setShowCaptions((prev) => !prev)}
            title={showCaptions ? '隐藏实时字幕' : '显示实时字幕'}
            aria-label={showCaptions ? '隐藏实时字幕' : '显示实时字幕'}
            className="inline-flex size-9 items-center justify-center rounded-full border border-white/15 bg-white/10 text-slate-200 transition hover:bg-white/20"
          >
            {showCaptions ? <Captions className="size-4" /> : <CaptionsOff className="size-4" />}
          </button>
          <button
            type="button"
            onClick={onOpenSettings}
            title="语音与音色设置"
            aria-label="语音与音色设置"
            className="inline-flex size-9 items-center justify-center rounded-full border border-white/15 bg-white/10 text-slate-200 transition hover:bg-white/20"
          >
            <Settings2 className="size-4" />
          </button>
        </div>
      </header>

      {/* 居中声波状态球 + 实时字幕 */}
      <main className="mx-auto flex w-full max-w-2xl flex-1 flex-col items-center justify-center gap-8 px-6">
        <div className="relative flex size-52 items-center justify-center sm:size-60">
          {/* 外圈扩散波纹 */}
          {showPulseRings && (
            <>
              <motion.span
                className={`absolute inset-0 rounded-full border ${meta.ringClass}`}
                animate={{ scale: [0.95, 1.28], opacity: [0.65, 0] }}
                transition={{ duration: 1.8, repeat: Infinity, ease: 'easeOut' }}
              />
              <motion.span
                className={`absolute inset-3 rounded-full border ${meta.ringClass}`}
                animate={{ scale: [0.95, 1.2], opacity: [0.5, 0] }}
                transition={{ duration: 1.8, delay: 0.6, repeat: Infinity, ease: 'easeOut' }}
              />
            </>
          )}

          {/* 核心呼吸光球 */}
          <motion.div
            animate={{ scale: orbScale }}
            transition={{ duration: orbDuration, repeat: visualState === 'muted' ? 0 : Infinity, ease: 'easeInOut' }}
            className={`relative flex size-36 items-center justify-center rounded-full bg-gradient-to-br ${meta.orbClass} shadow-[0_0_80px_rgba(56,189,248,0.35)] sm:size-44`}
          >
            <div className="size-24 rounded-full bg-white/15 blur-xl sm:size-28" />
          </motion.div>
        </div>

        <div className="flex flex-col items-center gap-1.5 text-center">
          <p className="text-xl font-semibold tracking-wide text-white">{meta.label}</p>
          <p className="text-xs text-slate-300/80 sm:text-sm">{meta.sublabel}</p>
          {state.bargeInHint && (
            <span className="mt-1 rounded-full border border-white/15 bg-white/10 px-3 py-1 text-xs text-sky-200">
              {state.bargeInHint}
            </span>
          )}
          {state.error && (
            <span
              role="alert"
              className="mt-2 max-w-md rounded-xl border border-rose-400/30 bg-rose-500/15 px-3.5 py-2 text-xs text-rose-200"
            >
              {state.error}
            </span>
          )}
        </div>

        {/* 实时字幕区域 */}
        {showCaptions && (state.lastTranscript || state.assistantCaption) && (
          <div className="w-full max-w-xl space-y-2.5 rounded-2xl border border-white/10 bg-white/5 px-5 py-4 backdrop-blur-md">
            {state.lastTranscript && (
              <p className="text-xs leading-relaxed text-slate-300 sm:text-sm">
                <span className="mr-2 font-medium text-sky-300">你</span>
                {state.lastTranscript}
              </p>
            )}
            {state.assistantCaption && (
              <p className="max-h-28 overflow-y-auto text-sm leading-relaxed text-white sm:text-base">
                <span className="mr-2 font-medium text-emerald-300">助手</span>
                {state.assistantCaption}
              </p>
            )}
          </div>
        )}
      </main>

      {/* 底部通话控制栏 */}
      <footer className="flex items-center justify-center gap-7 px-6 pb-[max(2rem,env(safe-area-inset-bottom))] pt-4">
        <div className="flex flex-col items-center gap-2">
          <button
            type="button"
            onClick={onToggleMute}
            aria-label={state.muted ? '取消静音' : '静音'}
            className={`inline-flex size-14 items-center justify-center rounded-full border transition ${
              state.muted
                ? 'border-amber-400/40 bg-amber-500/20 text-amber-200 hover:bg-amber-500/30'
                : 'border-white/15 bg-white/10 text-white hover:bg-white/20'
            }`}
          >
            {state.muted ? <MicOff className="size-6" /> : <Mic className="size-6" />}
          </button>
          <span className="text-xs text-slate-300">{state.muted ? '已静音' : '静音'}</span>
        </div>

        <div className="flex flex-col items-center gap-2">
          <button
            type="button"
            onClick={onHangUp}
            aria-label="挂断通话"
            className="inline-flex size-16 items-center justify-center rounded-full bg-rose-500 text-white shadow-lg shadow-rose-500/35 transition hover:bg-rose-400 active:scale-95"
          >
            <PhoneOff className="size-6" />
          </button>
          <span className="text-xs text-slate-300">挂断</span>
        </div>

        <div className="flex flex-col items-center gap-2">
          <button
            type="button"
            disabled={!canInterrupt}
            onClick={onManualInterrupt}
            aria-label="打断当前播报"
            className={`inline-flex size-14 items-center justify-center rounded-full border transition ${
              canInterrupt
                ? 'border-white/20 bg-white/15 text-white hover:bg-white/25'
                : 'cursor-not-allowed border-white/10 bg-white/5 text-slate-500'
            }`}
          >
            <Square className="size-5" />
          </button>
          <span className="text-xs text-slate-300">打断</span>
        </div>
      </footer>
    </motion.div>
  );
}
