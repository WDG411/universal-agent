import { useEffect, useReducer, useRef } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Room, RoomEvent, Track, type RemoteTrack } from 'livekit-client';
import {
  Activity,
  Mic,
  MicOff,
  PhoneCall,
  PhoneOff,
  Volume2,
  VolumeX,
  X,
} from 'lucide-react';
import { decodeVoiceSignalingEvent } from '@/protocol/voice';
import { PillBadge } from '@/shared/components/PillBadge';
import { createVoiceSessionToken, fetchVoiceCatalog } from './voiceApi';
import {
  initialVoiceCallState,
  voiceCallReducer,
  type VoiceCallPhase,
} from './voiceCallReducer';

interface VoiceCallOverlayProps {
  conversationId: string;
  modelId: string;
  onClose: () => void;
}

const PHASE_LABEL: Record<VoiceCallPhase, string> = {
  idle: '准备就绪',
  connecting: '正在建立语音通道',
  listening: '正在聆听',
  thinking: '正在思考',
  speaking: '正在回复',
  error: '通话异常',
};

function rampAudioVolume(
  elements: HTMLAudioElement[],
  targetVolume: number,
  durationMs: number,
): void {
  if (elements.length === 0) {
    return;
  }
  const safeDuration = Math.max(0, durationMs);
  if (safeDuration === 0) {
    for (const el of elements) {
      el.volume = targetVolume;
    }
    return;
  }
  const startVolumes = elements.map((el) => el.volume);
  const startedAt = performance.now();

  const step = (now: number) => {
    const progress = Math.min(1, (now - startedAt) / safeDuration);
    elements.forEach((el, idx) => {
      const from = startVolumes[idx] ?? 1;
      el.volume = Math.max(0, Math.min(1, from + (targetVolume - from) * progress));
    });
    if (progress < 1) {
      requestAnimationFrame(step);
    }
  };
  requestAnimationFrame(step);
}

export function VoiceCallOverlay({
  conversationId,
  modelId,
  onClose,
}: VoiceCallOverlayProps) {
  const [state, dispatch] = useReducer(voiceCallReducer, initialVoiceCallState);
  const roomRef = useRef<Room | null>(null);
  const audioContainerRef = useRef<HTMLDivElement | null>(null);
  const audioElementsRef = useRef<HTMLAudioElement[]>([]);

  const { data: voices = [] } = useQuery({
    queryKey: ['voice-catalog'],
    queryFn: fetchVoiceCatalog,
  });

  useEffect(() => {
    if (voices.length > 0 && !voices.some((v) => v.id === state.selectedVoiceId)) {
      dispatch({ type: 'SELECT_VOICE', voiceId: voices[0].id });
    }
  }, [voices, state.selectedVoiceId]);

  useEffect(() => {
    if (state.playbackStatus === 'soft_paused') {
      rampAudioVolume(audioElementsRef.current, 0.05, state.fadeOutMs);
    } else if (state.playbackStatus === 'playing') {
      rampAudioVolume(audioElementsRef.current, 1, 20);
    } else if (state.playbackStatus === 'stopped') {
      rampAudioVolume(audioElementsRef.current, 0, 15);
    }
  }, [state.playbackStatus, state.fadeOutMs]);

  useEffect(() => {
    return () => {
      const activeRoom = roomRef.current;
      roomRef.current = null;
      if (activeRoom) {
        void activeRoom.disconnect();
      }
      for (const el of audioElementsRef.current) {
        el.remove();
      }
      audioElementsRef.current = [];
    };
  }, []);

  async function handleStartCall() {
    if (roomRef.current) {
      await roomRef.current.disconnect();
      roomRef.current = null;
    }
    dispatch({ type: 'CONNECT_START', voiceId: state.selectedVoiceId });

    try {
      const session = await createVoiceSessionToken({
        conversation_id: conversationId,
        voice_id: state.selectedVoiceId,
        model_id: modelId,
      });

      const room = new Room({
        adaptiveStream: true,
        dynacast: true,
      });
      roomRef.current = room;

      room.on(RoomEvent.DataReceived, (payload: Uint8Array) => {
        try {
          const event = decodeVoiceSignalingEvent(payload);
          dispatch({ type: 'SIGNALING_EVENT', event });
        } catch (decodeErr) {
          dispatch({
            type: 'SET_ERROR',
            message:
              decodeErr instanceof Error ? decodeErr.message : '收到无法解析的语音信令',
          });
        }
      });

      room.on(RoomEvent.TrackSubscribed, (track: RemoteTrack) => {
        if (track.kind !== Track.Kind.Audio) {
          return;
        }
        const element = track.attach() as HTMLAudioElement;
        element.autoplay = true;
        element.volume = 1;
        audioContainerRef.current?.appendChild(element);
        audioElementsRef.current.push(element);
      });

      room.on(RoomEvent.TrackUnsubscribed, (track: RemoteTrack) => {
        if (track.kind !== Track.Kind.Audio) {
          return;
        }
        const detached = track.detach();
        for (const el of detached) {
          el.remove();
          audioElementsRef.current = audioElementsRef.current.filter((item) => item !== el);
        }
      });

      room.on(RoomEvent.Disconnected, () => {
        dispatch({ type: 'DISCONNECTED' });
      });

      await room.connect(session.livekit_url, session.token);
      await room.localParticipant.setMicrophoneEnabled(true);
    } catch (err) {
      dispatch({
        type: 'SET_ERROR',
        message: err instanceof Error ? err.message : '无法连接实时语音通道',
      });
    }
  }

  async function handleHangUp() {
    const activeRoom = roomRef.current;
    roomRef.current = null;
    if (activeRoom) {
      await activeRoom.disconnect();
    }
    dispatch({ type: 'DISCONNECTED' });
  }

  async function handleToggleMute() {
    const nextMuted = !state.muted;
    dispatch({ type: 'TOGGLE_MUTE' });
    if (roomRef.current) {
      await roomRef.current.localParticipant.setMicrophoneEnabled(!nextMuted);
    }
  }

  const isActive =
    state.phase === 'connecting' ||
    state.phase === 'listening' ||
    state.phase === 'thinking' ||
    state.phase === 'speaking';

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/60 p-4 backdrop-blur-xs"
      role="dialog"
      aria-modal="true"
      aria-label="实时语音通话"
    >
      <div className="flex max-h-[90vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-xl">
        <div className="flex items-center justify-between border-b border-slate-200 px-5 py-4">
          <div className="flex items-center gap-3">
            <span
              className={`h-2.5 w-2.5 rounded-full ${
                state.phase === 'error'
                  ? 'bg-rose-500'
                  : isActive
                    ? 'animate-pulse bg-emerald-500'
                    : 'bg-slate-300'
              }`}
            />
            <div>
              <h2 className="text-base font-semibold text-slate-900">实时语音通话</h2>
              <p className="text-xs text-slate-500">
                {PHASE_LABEL[state.phase]}
                {state.playbackStatus === 'soft_paused'
                  ? ` · 检测到插话（${state.fadeOutMs}ms 本地淡出）`
                  : ''}
              </p>
            </div>
          </div>

          <button
            type="button"
            onClick={() => {
              void handleHangUp();
              onClose();
            }}
            className="rounded-lg p-1.5 text-slate-500 hover:bg-slate-100 hover:text-slate-800"
            aria-label="关闭语音通话"
          >
            <X className="h-5 w-5" />
          </button>
        </div>

        {/* 延迟与音色指标栏 */}
        <div className="grid grid-cols-3 gap-3 border-b border-slate-100 bg-slate-50/70 px-5 py-3 text-xs">
          <div className="rounded-lg border border-slate-200/80 bg-white px-3 py-2">
            <div className="flex items-center gap-1 text-slate-500">
              <Activity className="h-3.5 w-3.5" />
              <span>首包延迟 TTFA</span>
            </div>
            <div className="mt-1 text-sm font-semibold text-slate-900">
              {state.metrics.lastTtfaMs !== null ? `${state.metrics.lastTtfaMs} ms` : '--'}
            </div>
          </div>
          <div className="rounded-lg border border-slate-200/80 bg-white px-3 py-2">
            <div className="text-slate-500">端到端延迟 E2E</div>
            <div className="mt-1 text-sm font-semibold text-slate-900">
              {state.metrics.lastE2eMs !== null ? `${state.metrics.lastE2eMs} ms` : '--'}
            </div>
          </div>
          <div className="rounded-lg border border-slate-200/80 bg-white px-3 py-2">
            <div className="text-slate-500">平均 E2E / 轮次</div>
            <div className="mt-1 text-sm font-semibold text-slate-900">
              {state.metrics.avgE2eMs !== null
                ? `${state.metrics.avgE2eMs} ms · ${state.metrics.turnCount} 轮`
                : '--'}
            </div>
          </div>
        </div>

        {/* 免费克隆音色选择 */}
        <div className="border-b border-slate-100 px-5 py-3">
          <div className="mb-2 flex items-center justify-between">
            <span className="text-xs font-medium text-slate-600">克隆音色</span>
            <span className="text-[11px] text-slate-400">
              {state.outputSampleRate / 1000} kHz 实时音频流
            </span>
          </div>
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
            {voices.map((voice) => {
              const selected = voice.id === state.selectedVoiceId;
              return (
                <button
                  key={voice.id}
                  type="button"
                  disabled={isActive}
                  onClick={() => dispatch({ type: 'SELECT_VOICE', voiceId: voice.id })}
                  className={`flex flex-col items-start rounded-xl border px-3 py-2 text-left transition-colors ${
                    selected
                      ? 'border-slate-900 bg-slate-900/5'
                      : 'border-slate-200 bg-white hover:border-slate-300'
                  } disabled:cursor-not-allowed disabled:opacity-60`}
                >
                  <div className="flex w-full items-center justify-between gap-1">
                    <span className="text-xs font-semibold text-slate-900">{voice.name}</span>
                    {voice.is_free ? <PillBadge>免费</PillBadge> : null}
                  </div>
                  <span className="mt-1 line-clamp-1 text-[11px] text-slate-500">
                    {voice.description}
                  </span>
                </button>
              );
            })}
          </div>
        </div>

        {/* 实时字幕与流式回复区 */}
        <div className="flex-1 space-y-3 overflow-y-auto px-5 py-4">
          {state.errorMessage ? (
            <div className="rounded-xl border border-rose-200 bg-rose-50 px-4 py-3 text-xs text-rose-700">
              {state.errorMessage}
            </div>
          ) : null}

          {state.transcripts.length === 0 && !state.partialTranscript && !state.activeAssistantText ? (
            <div className="flex h-44 flex-col items-center justify-center text-center text-sm text-slate-400">
              <Volume2 className="mb-2 h-8 w-8 text-slate-300" />
              <p>选择音色后点击开始通话，支持自然插话与实时字幕</p>
            </div>
          ) : (
            <div className="space-y-2.5">
              {state.transcripts.map((item) => (
                <div
                  key={item.id}
                  className={`flex ${item.role === 'user' ? 'justify-end' : 'justify-start'}`}
                >
                  <div
                    className={`max-w-[80%] rounded-xl px-3.5 py-2 text-sm ${
                      item.role === 'user'
                        ? 'bg-slate-900 text-white'
                        : 'border border-slate-200 bg-slate-50 text-slate-800'
                    }`}
                  >
                    <p>{item.text}</p>
                    {item.cancelled ? (
                      <span className="mt-1 inline-block text-[11px] text-slate-400">
                        已打断
                      </span>
                    ) : null}
                  </div>
                </div>
              ))}

              {state.partialTranscript ? (
                <div className="flex justify-end">
                  <div className="max-w-[80%] rounded-xl bg-slate-700 px-3.5 py-2 text-sm text-slate-100">
                    {state.partialTranscript}
                  </div>
                </div>
              ) : null}

              {state.activeAssistantText ? (
                <div className="flex justify-start">
                  <div className="max-w-[80%] rounded-xl border border-slate-200 bg-white px-3.5 py-2 text-sm text-slate-800">
                    {state.activeAssistantText}
                  </div>
                </div>
              ) : null}
            </div>
          )}
        </div>

        {/* 底部控制栏 */}
        <div className="flex items-center justify-between border-t border-slate-200 bg-slate-50 px-5 py-3.5">
          <div className="flex items-center gap-2 text-xs text-slate-500">
            {state.playbackStatus === 'soft_paused' ? (
              <VolumeX className="h-4 w-4 text-amber-600" />
            ) : (
              <Volume2 className="h-4 w-4 text-slate-400" />
            )}
            <span>
              {state.userSpeaking
                ? `检测到说话（轮次完成度 ${Math.round(state.turnCompleteProb * 100)}%）`
                : '双阶段自然打断已启用'}
            </span>
          </div>

          <div className="flex items-center gap-2.5">
            {isActive ? (
              <>
                <button
                  type="button"
                  onClick={() => void handleToggleMute()}
                  className={`inline-flex items-center gap-1.5 rounded-lg border px-3.5 py-2 text-xs font-medium transition-colors ${
                    state.muted
                      ? 'border-amber-200 bg-amber-50 text-amber-700'
                      : 'border-slate-200 bg-white text-slate-700 hover:bg-slate-100'
                  }`}
                >
                  {state.muted ? <MicOff className="h-4 w-4" /> : <Mic className="h-4 w-4" />}
                  {state.muted ? '取消静音' : '静音'}
                </button>
                <button
                  type="button"
                  onClick={() => void handleHangUp()}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-rose-600 px-4 py-2 text-xs font-medium text-white hover:bg-rose-700"
                >
                  <PhoneOff className="h-4 w-4" />
                  挂断通话
                </button>
              </>
            ) : (
              <button
                type="button"
                onClick={() => void handleStartCall()}
                className="inline-flex items-center gap-1.5 rounded-lg bg-slate-900 px-4 py-2 text-xs font-medium text-white hover:bg-slate-800"
              >
                <PhoneCall className="h-4 w-4" />
                开始通话
              </button>
            )}
          </div>
        </div>
      </div>

      {/* 隐藏远端音频挂载点 */}
      <div ref={audioContainerRef} className="hidden" aria-hidden="true" />
    </div>
  );
}

export default VoiceCallOverlay;
