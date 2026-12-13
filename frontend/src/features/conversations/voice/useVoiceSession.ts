// 全双工语音通话麦克风与两层智能打断 Hook：
// - AI 空闲时：VAD 检测到完整语段直接走单连接语音对话；
// - AI 思考或播报中：保持 AEC + VAD 监听，先做第一层声学门控（时长 + RMS 能量）滤除短促杂音，
//   再把候选插话送往后端做第二层语义打断判定，期间 AI 仅柔和压低音量不粗暴断流，
//   只有确认有效打断时才终止旧回复并直接用已转写文本开启新轮次。

import { useCallback, useEffect, useRef, type Dispatch } from 'react';
import { computeRms, encodeVoiceWav, microphoneError, SPEECH_SAMPLE_RATE } from './audio';
import { startVoiceMicrophone, type VoiceMicrophone } from './microphone';
import type { VoiceBargeInResponse } from '@/protocol/voice';
import type { VoiceCallAction, VoiceCallConnectionPhase } from './voiceCallReducer';

export type VoiceCallPhase = VoiceCallConnectionPhase;

// 第一层声学门控阈值：AI 播报期间滤掉 < 0.45 秒或低能量杂音/咳嗽/回声残余。
const BARGE_IN_MIN_SECONDS = 0.45;
const BARGE_IN_MIN_RMS = 0.015;
const DUCKED_VOLUME = 0.35;

interface UseVoiceSessionOptions {
  connectionPhase: VoiceCallConnectionPhase;
  muted: boolean;
  aiActive: boolean;
  dispatch: Dispatch<VoiceCallAction>;
  onNormalUtterance: (wav: Blob, signal: AbortSignal) => Promise<void>;
  onBargeInCheck: (wav: Blob, signal: AbortSignal) => Promise<VoiceBargeInResponse>;
  onBargeInConfirmed: (text: string) => void;
  onVolumeChange: (volume: number) => void;
}

export function useVoiceSession({
  connectionPhase,
  muted,
  aiActive,
  dispatch,
  onNormalUtterance,
  onBargeInCheck,
  onBargeInConfirmed,
  onVolumeChange,
}: UseVoiceSessionOptions) {
  const sessionRef = useRef<AbortController | null>(null);
  const bargeInControllerRef = useRef<AbortController | null>(null);
  const microphoneRef = useRef<VoiceMicrophone | null>(null);
  const hintTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const normalInFlightRef = useRef(false);

  const aiActiveRef = useRef(aiActive);
  const mutedRef = useRef(muted);
  const normalCbRef = useRef(onNormalUtterance);
  const bargeInCheckRef = useRef(onBargeInCheck);
  const bargeInConfirmedRef = useRef(onBargeInConfirmed);
  const volumeCbRef = useRef(onVolumeChange);

  useEffect(() => { aiActiveRef.current = aiActive; }, [aiActive]);
  useEffect(() => { mutedRef.current = muted; }, [muted]);
  useEffect(() => { normalCbRef.current = onNormalUtterance; }, [onNormalUtterance]);
  useEffect(() => { bargeInCheckRef.current = onBargeInCheck; }, [onBargeInCheck]);
  useEffect(() => { bargeInConfirmedRef.current = onBargeInConfirmed; }, [onBargeInConfirmed]);
  useEffect(() => { volumeCbRef.current = onVolumeChange; }, [onVolumeChange]);

  const clearHintTimer = useCallback(() => {
    if (hintTimerRef.current) {
      clearTimeout(hintTimerRef.current);
      hintTimerRef.current = null;
    }
  }, []);

  const flashHint = useCallback((text: string) => {
    clearHintTimer();
    dispatch({ type: 'SET_BARGE_IN_HINT', hint: text });
    hintTimerRef.current = setTimeout(() => {
      dispatch({ type: 'SET_BARGE_IN_HINT', hint: undefined });
      hintTimerRef.current = null;
    }, 2200);
  }, [clearHintTimer, dispatch]);

  // 通话激活且未静音时始终保持麦克风与 VAD 开启（支持播报期间随时语义插话）
  useEffect(() => {
    microphoneRef.current?.setEnabled(connectionPhase === 'active' && !muted);
    if (muted) {
      volumeCbRef.current(1);
    }
  }, [connectionPhase, muted]);

  // AI 播报结束时取消任何遗留的插话判定并恢复正常音量
  useEffect(() => {
    if (!aiActive) {
      bargeInControllerRef.current?.abort();
      bargeInControllerRef.current = null;
      volumeCbRef.current(1);
      dispatch({ type: 'SET_CHECKING_BARGE_IN', checking: false });
    }
  }, [aiActive, dispatch]);

  const stop = useCallback(() => {
    clearHintTimer();
    sessionRef.current?.abort();
    bargeInControllerRef.current?.abort();
    sessionRef.current = null;
    bargeInControllerRef.current = null;
    microphoneRef.current = null;
    normalInFlightRef.current = false;
    volumeCbRef.current(1);
  }, [clearHintTimer]);

  useEffect(() => () => {
    clearHintTimer();
    sessionRef.current?.abort();
    bargeInControllerRef.current?.abort();
    microphoneRef.current = null;
  }, [clearHintTimer]);

  const start = useCallback(async (isCurrent: () => boolean) => {
    if (sessionRef.current) return;
    const controller = new AbortController();
    sessionRef.current = controller;
    dispatch({ type: 'SET_ERROR', error: undefined });
    dispatch({ type: 'SET_BARGE_IN_HINT', hint: undefined });

    async function handleBargeInCandidate(samples: Float32Array) {
      const durationSec = samples.length / SPEECH_SAMPLE_RATE;
      const rms = computeRms(samples);
      // 第一层：声学门控，筛掉短促杂音、咳嗽、单字语气词或微弱回声残余
      if (durationSec < BARGE_IN_MIN_SECONDS || rms < BARGE_IN_MIN_RMS) {
        volumeCbRef.current(1);
        return;
      }
      if (bargeInControllerRef.current) {
        bargeInControllerRef.current.abort();
      }
      const checkController = new AbortController();
      bargeInControllerRef.current = checkController;
      dispatch({ type: 'SET_CHECKING_BARGE_IN', checking: true });
      try {
        const wav = encodeVoiceWav(samples);
        const result = await bargeInCheckRef.current(wav, checkController.signal);
        if (checkController.signal.aborted || controller.signal.aborted || !isCurrent()) return;
        volumeCbRef.current(1);
        if (result.action === 'interrupt' && result.text.trim()) {
          flashHint('已切换至你的新问题');
          bargeInConfirmedRef.current(result.text.trim());
        } else if (result.text.trim()) {
          flashHint(`已忽略附和「${result.text.trim().slice(0, 12)}」`);
        }
      } catch {
        if (!checkController.signal.aborted) {
          volumeCbRef.current(1);
        }
      } finally {
        if (bargeInControllerRef.current === checkController) {
          bargeInControllerRef.current = null;
          dispatch({ type: 'SET_CHECKING_BARGE_IN', checking: false });
        }
      }
    }

    async function handleUtterance(samples: Float32Array) {
      if (controller.signal.aborted || mutedRef.current || !isCurrent()) return;
      if (aiActiveRef.current) {
        await handleBargeInCandidate(samples);
        return;
      }
      if (normalInFlightRef.current) return;
      normalInFlightRef.current = true;
      dispatch({ type: 'SET_ERROR', error: undefined });
      try {
        const wav = encodeVoiceWav(samples);
        await normalCbRef.current(wav, controller.signal);
      } catch (err) {
        if (!controller.signal.aborted) {
          dispatch({ type: 'SET_ERROR', error: err instanceof Error ? err.message : '语音请求失败' });
        }
      } finally {
        normalInFlightRef.current = false;
      }
    }

    function onFailure(err: unknown) {
      if (controller.signal.aborted) return;
      stop();
      dispatch({ type: 'HANG_UP', error: microphoneError(err) });
    }

    try {
      const input = await startVoiceMicrophone({
        onSpeaking: (active) => {
          dispatch({ type: 'SET_USER_SPEAKING', speaking: active });
          if (aiActiveRef.current && !mutedRef.current) {
            // 播报期间检测到人声：柔和闪避音量但不停播，等待两层判定结果
            volumeCbRef.current(active ? DUCKED_VOLUME : 1);
          }
        },
        onUtterance: (samples) => void handleUtterance(samples),
        onFailure,
      }, controller.signal);
      if (controller.signal.aborted) return;
      microphoneRef.current = input;
      dispatch({ type: 'SET_CONNECTION_PHASE', connectionPhase: 'active' });
    } catch (err) {
      onFailure(err);
    }
  }, [dispatch, flashHint, stop]);

  return { start, stop };
}
