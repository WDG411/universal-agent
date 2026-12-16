// 实时语音通话纯状态机 Reducer：
// 统一表达 9 态连接与交互阶段（off > connecting > reconnecting > muted > checking_barge_in >
// speaking > thinking > listening_active > listening_idle）、实时字幕与错误信息，
// 零 DOM / LiveKit 副作用，支持独立单元测试。

export type ActiveVoiceTransport = 'webrtc';

export type VoiceConnectionQuality = 'excellent' | 'good' | 'poor' | 'lost' | 'unknown';

export type VoiceCallConnectionPhase = 'off' | 'connecting' | 'reconnecting' | 'active';

export type VoiceCallPhaseState =
  | 'off'
  | 'connecting'
  | 'reconnecting'
  | 'muted'
  | 'checking_barge_in'
  | 'speaking'
  | 'thinking'
  | 'listening_active'
  | 'listening_idle';

export interface VoiceCallState {
  phase: VoiceCallPhaseState;
  connectionPhase: VoiceCallConnectionPhase;
  transport: ActiveVoiceTransport;
  muted: boolean;
  userSpeaking: boolean;
  aiStreaming: boolean;
  aiPlaying: boolean;
  checkingBargeIn: boolean;
  bargeInHint?: string;
  lastTranscript: string;
  assistantCaption: string;
  connectionQuality?: VoiceConnectionQuality;
  audioPlaybackBlocked: boolean;
  lastTtfaMs?: number;
  lastE2eMs?: number;
  error?: string;
}

export type VoiceCallAction =
  | { type: 'START_CONNECTING'; transport: ActiveVoiceTransport }
  | { type: 'SET_CONNECTION_PHASE'; connectionPhase: VoiceCallConnectionPhase }
  | { type: 'RECONNECTING' }
  | { type: 'RECONNECTED' }
  | { type: 'SET_MUTED'; muted: boolean }
  | { type: 'SET_USER_SPEAKING'; speaking: boolean }
  | { type: 'SET_AI_STREAMING'; streaming: boolean }
  | { type: 'SET_AI_PLAYING'; playing: boolean }
  | { type: 'SOFT_PAUSE'; hint?: string }
  | { type: 'RESUME_PLAYBACK' }
  | { type: 'SET_TRANSCRIPT'; text: string }
  | { type: 'SET_ASSISTANT_CAPTION'; text: string }
  | { type: 'APPEND_ASSISTANT_CAPTION'; chunk: string }
  | { type: 'RESET_CAPTIONS' }
  | { type: 'INTERRUPT'; hint?: string }
  | { type: 'SET_CONNECTION_QUALITY'; quality?: VoiceConnectionQuality }
  | { type: 'SET_AUDIO_PLAYBACK_BLOCKED'; blocked: boolean }
  | { type: 'SET_TURN_METRICS'; ttfaMs?: number; e2eMs?: number }
  | { type: 'SET_ERROR'; error?: string }
  | { type: 'HANG_UP'; error?: string };

export function deriveVoiceCallPhase(
  state: Pick<
    VoiceCallState,
    'connectionPhase' | 'muted' | 'checkingBargeIn' | 'aiPlaying' | 'aiStreaming' | 'userSpeaking'
  >,
): VoiceCallPhaseState {
  if (state.connectionPhase === 'off') return 'off';
  if (state.connectionPhase === 'connecting') return 'connecting';
  if (state.connectionPhase === 'reconnecting') return 'reconnecting';
  if (state.muted) return 'muted';
  if (state.checkingBargeIn) return 'checking_barge_in';
  if (state.aiPlaying) return 'speaking';
  if (state.aiStreaming) return 'thinking';
  if (state.userSpeaking) return 'listening_active';
  return 'listening_idle';
}

function withDerivedPhase(next: Omit<VoiceCallState, 'phase'>): VoiceCallState {
  return {
    ...next,
    phase: deriveVoiceCallPhase(next),
  };
}

export const initialVoiceCallState: VoiceCallState = withDerivedPhase({
  connectionPhase: 'off',
  transport: 'webrtc',
  muted: false,
  userSpeaking: false,
  aiStreaming: false,
  aiPlaying: false,
  checkingBargeIn: false,
  bargeInHint: undefined,
  lastTranscript: '',
  assistantCaption: '',
  connectionQuality: undefined,
  audioPlaybackBlocked: false,
  lastTtfaMs: undefined,
  lastE2eMs: undefined,
  error: undefined,
});

export function voiceCallReducer(
  state: VoiceCallState,
  action: VoiceCallAction,
): VoiceCallState {
  switch (action.type) {
    case 'START_CONNECTING':
      return withDerivedPhase({
        connectionPhase: 'connecting',
        transport: action.transport,
        muted: false,
        userSpeaking: false,
        aiStreaming: false,
        aiPlaying: false,
        checkingBargeIn: false,
        bargeInHint: undefined,
        lastTranscript: '',
        assistantCaption: '',
        connectionQuality: undefined,
        audioPlaybackBlocked: false,
        lastTtfaMs: undefined,
        lastE2eMs: undefined,
        error: undefined,
      });

    case 'SET_CONNECTION_PHASE':
      if (state.connectionPhase === action.connectionPhase) return state;
      if (action.connectionPhase === 'off') {
        return withDerivedPhase({
          ...state,
          connectionPhase: 'off',
          muted: false,
          userSpeaking: false,
          aiStreaming: false,
          aiPlaying: false,
          checkingBargeIn: false,
          bargeInHint: undefined,
        });
      }
      if (action.connectionPhase === 'reconnecting') {
        return withDerivedPhase({
          ...state,
          connectionPhase: 'reconnecting',
          userSpeaking: false,
          aiStreaming: false,
          aiPlaying: false,
          checkingBargeIn: false,
          bargeInHint: undefined,
        });
      }
      return withDerivedPhase({
        ...state,
        connectionPhase: action.connectionPhase,
        ...(action.connectionPhase === 'active' ? { error: undefined } : {}),
      });

    case 'RECONNECTING':
      if (state.connectionPhase === 'off') return state;
      return withDerivedPhase({
        ...state,
        connectionPhase: 'reconnecting',
        userSpeaking: false,
        aiStreaming: false,
        aiPlaying: false,
        checkingBargeIn: false,
        bargeInHint: undefined,
      });

    case 'RECONNECTED':
      if (state.connectionPhase !== 'reconnecting') return state;
      return withDerivedPhase({
        ...state,
        connectionPhase: 'active',
        error: undefined,
      });

    case 'SET_MUTED':
      if (state.muted === action.muted) return state;
      return withDerivedPhase({
        ...state,
        muted: action.muted,
        userSpeaking: action.muted ? false : state.userSpeaking,
      });

    case 'SET_USER_SPEAKING': {
      const nextSpeaking =
        state.connectionPhase !== 'active' || state.muted ? false : action.speaking;
      if (state.userSpeaking === nextSpeaking) return state;
      return withDerivedPhase({
        ...state,
        userSpeaking: nextSpeaking,
      });
    }

    case 'SET_AI_STREAMING': {
      if (state.aiStreaming === action.streaming) return state;
      const aiActive = action.streaming || state.aiPlaying;
      return withDerivedPhase({
        ...state,
        aiStreaming: action.streaming,
        checkingBargeIn: aiActive ? state.checkingBargeIn : false,
        bargeInHint: aiActive ? state.bargeInHint : undefined,
      });
    }

    case 'SET_AI_PLAYING': {
      if (state.aiPlaying === action.playing) return state;
      const aiActive = state.aiStreaming || action.playing;
      return withDerivedPhase({
        ...state,
        aiPlaying: action.playing,
        checkingBargeIn: aiActive ? state.checkingBargeIn : false,
        bargeInHint: aiActive ? state.bargeInHint : undefined,
      });
    }

    case 'SOFT_PAUSE': {
      const aiActive = state.aiStreaming || state.aiPlaying;
      if (state.connectionPhase !== 'active' || !aiActive) return state;
      return withDerivedPhase({
        ...state,
        checkingBargeIn: true,
        bargeInHint: action.hint ?? '已暂停播报',
      });
    }

    case 'RESUME_PLAYBACK':
      if (state.phase !== 'checking_barge_in') return state;
      return withDerivedPhase({
        ...state,
        aiPlaying: true,
        checkingBargeIn: false,
        bargeInHint: undefined,
      });

    case 'SET_TRANSCRIPT':
      if (state.lastTranscript === action.text) return state;
      return withDerivedPhase({
        ...state,
        lastTranscript: action.text,
      });

    case 'SET_ASSISTANT_CAPTION':
      if (state.assistantCaption === action.text) return state;
      return withDerivedPhase({
        ...state,
        assistantCaption: action.text,
      });

    case 'APPEND_ASSISTANT_CAPTION':
      if (!action.chunk) return state;
      return withDerivedPhase({
        ...state,
        assistantCaption: state.assistantCaption + action.chunk,
      });

    case 'RESET_CAPTIONS':
      return withDerivedPhase({
        ...state,
        lastTranscript: '',
        assistantCaption: '',
        error: undefined,
      });

    case 'INTERRUPT':
      return withDerivedPhase({
        ...state,
        userSpeaking: false,
        aiStreaming: false,
        aiPlaying: false,
        checkingBargeIn: false,
        bargeInHint: action.hint,
      });

    case 'SET_CONNECTION_QUALITY':
      if (state.connectionQuality === action.quality) return state;
      return withDerivedPhase({
        ...state,
        connectionQuality: action.quality,
      });

    case 'SET_AUDIO_PLAYBACK_BLOCKED':
      if (state.audioPlaybackBlocked === action.blocked) return state;
      return withDerivedPhase({
        ...state,
        audioPlaybackBlocked: action.blocked,
      });

    case 'SET_TURN_METRICS':
      return withDerivedPhase({
        ...state,
        lastTtfaMs: action.ttfaMs ?? state.lastTtfaMs,
        lastE2eMs: action.e2eMs ?? state.lastE2eMs,
      });

    case 'SET_ERROR':
      if (state.error === action.error) return state;
      return withDerivedPhase({
        ...state,
        error: action.error,
      });

    case 'HANG_UP':
      return withDerivedPhase({
        ...state,
        connectionPhase: 'off',
        muted: false,
        userSpeaking: false,
        aiStreaming: false,
        aiPlaying: false,
        checkingBargeIn: false,
        bargeInHint: undefined,
        connectionQuality: undefined,
        audioPlaybackBlocked: false,
        lastTtfaMs: undefined,
        lastE2eMs: undefined,
        error: action.error,
      });
  }
}
