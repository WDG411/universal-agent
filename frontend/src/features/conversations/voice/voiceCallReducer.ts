// 实时语音通话纯状态机 Reducer：
// 统一表达连接阶段、活动传输通道、静音/聆听/思考/播报/插话检测状态、实时字幕与错误信息，
// 零 DOM / LiveKit 副作用，支持独立单元测试。

export type ActiveVoiceTransport = 'webrtc' | 'ws';

export type VoiceCallConnectionPhase = 'off' | 'connecting' | 'active';

export type VoiceCallPhaseState =
  | 'off'
  | 'connecting'
  | 'listening'
  | 'thinking'
  | 'speaking'
  | 'checking_barge_in'
  | 'muted';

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
  error?: string;
}

export type VoiceCallAction =
  | { type: 'START_CONNECTING'; transport: ActiveVoiceTransport }
  | { type: 'SET_TRANSPORT'; transport: ActiveVoiceTransport }
  | { type: 'SET_CONNECTION_PHASE'; connectionPhase: VoiceCallConnectionPhase }
  | { type: 'SET_MUTED'; muted: boolean }
  | { type: 'TOGGLE_MUTE' }
  | { type: 'SET_USER_SPEAKING'; speaking: boolean }
  | { type: 'SET_AI_STREAMING'; streaming: boolean }
  | { type: 'SET_AI_PLAYING'; playing: boolean }
  | { type: 'SET_CHECKING_BARGE_IN'; checking: boolean }
  | { type: 'SET_BARGE_IN_HINT'; hint?: string }
  | { type: 'SET_TRANSCRIPT'; text: string }
  | { type: 'SET_ASSISTANT_CAPTION'; text: string }
  | { type: 'APPEND_ASSISTANT_CAPTION'; chunk: string }
  | { type: 'RESET_CAPTIONS' }
  | { type: 'INTERRUPT' }
  | { type: 'SET_ERROR'; error?: string }
  | { type: 'HANG_UP'; error?: string };

export function deriveVoiceCallPhase(
  state: Pick<
    VoiceCallState,
    'connectionPhase' | 'muted' | 'checkingBargeIn' | 'aiPlaying' | 'aiStreaming'
  >,
): VoiceCallPhaseState {
  if (state.connectionPhase === 'off') return 'off';
  if (state.connectionPhase === 'connecting') return 'connecting';
  if (state.muted) return 'muted';
  if (state.checkingBargeIn) return 'checking_barge_in';
  if (state.aiPlaying) return 'speaking';
  if (state.aiStreaming) return 'thinking';
  return 'listening';
}

function withDerivedPhase(next: Omit<VoiceCallState, 'phase'>): VoiceCallState {
  return {
    ...next,
    phase: deriveVoiceCallPhase(next),
  };
}

export const initialVoiceCallState: VoiceCallState = withDerivedPhase({
  connectionPhase: 'off',
  transport: 'ws',
  muted: false,
  userSpeaking: false,
  aiStreaming: false,
  aiPlaying: false,
  checkingBargeIn: false,
  bargeInHint: undefined,
  lastTranscript: '',
  assistantCaption: '',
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
        error: undefined,
      });

    case 'SET_TRANSPORT':
      if (state.transport === action.transport) return state;
      return withDerivedPhase({
        ...state,
        transport: action.transport,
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
      return withDerivedPhase({
        ...state,
        connectionPhase: action.connectionPhase,
      });

    case 'SET_MUTED':
      if (state.muted === action.muted) return state;
      return withDerivedPhase({
        ...state,
        muted: action.muted,
        userSpeaking: action.muted ? false : state.userSpeaking,
      });

    case 'TOGGLE_MUTE': {
      const nextMuted = !state.muted;
      return withDerivedPhase({
        ...state,
        muted: nextMuted,
        userSpeaking: nextMuted ? false : state.userSpeaking,
      });
    }

    case 'SET_USER_SPEAKING': {
      const nextSpeaking = state.muted ? false : action.speaking;
      if (state.userSpeaking === nextSpeaking) return state;
      return withDerivedPhase({
        ...state,
        userSpeaking: nextSpeaking,
      });
    }

    case 'SET_AI_STREAMING':
      if (state.aiStreaming === action.streaming) return state;
      return withDerivedPhase({
        ...state,
        aiStreaming: action.streaming,
        checkingBargeIn: action.streaming || state.aiPlaying ? state.checkingBargeIn : false,
      });

    case 'SET_AI_PLAYING':
      if (state.aiPlaying === action.playing) return state;
      return withDerivedPhase({
        ...state,
        aiPlaying: action.playing,
        checkingBargeIn: state.aiStreaming || action.playing ? state.checkingBargeIn : false,
      });

    case 'SET_CHECKING_BARGE_IN': {
      const nextChecking = state.aiStreaming || state.aiPlaying ? action.checking : false;
      if (state.checkingBargeIn === nextChecking) return state;
      return withDerivedPhase({
        ...state,
        checkingBargeIn: nextChecking,
      });
    }

    case 'SET_BARGE_IN_HINT':
      if (state.bargeInHint === action.hint) return state;
      return withDerivedPhase({
        ...state,
        bargeInHint: action.hint,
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
        aiStreaming: false,
        aiPlaying: false,
        checkingBargeIn: false,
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
        error: action.error,
      });
  }
}
