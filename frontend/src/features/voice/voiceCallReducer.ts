import {
  assertNeverVoiceEvent,
  type VoiceSignalingEvent,
} from '@/protocol/voice';

export type VoiceCallPhase =
  | 'idle'
  | 'connecting'
  | 'listening'
  | 'thinking'
  | 'speaking'
  | 'error';

export type PlaybackStatus = 'stopped' | 'playing' | 'soft_paused';

export interface VoiceTranscriptEntry {
  id: string;
  turnId: string;
  role: 'user' | 'assistant';
  text: string;
  timestampMs: number;
  cancelled?: boolean;
}

export interface VoiceLatencyMetrics {
  lastTtfaMs: number | null;
  lastE2eMs: number | null;
  avgE2eMs: number | null;
  turnCount: number;
}

export interface VoiceCallState {
  phase: VoiceCallPhase;
  sessionId: string | null;
  outputSampleRate: number;
  selectedVoiceId: string;
  muted: boolean;
  userSpeaking: boolean;
  vadAmplitude: number;
  turnCompleteProb: number;
  playbackStatus: PlaybackStatus;
  fadeOutMs: number;
  activeTurnId: string | null;
  partialTranscript: string;
  activeAssistantText: string;
  transcripts: VoiceTranscriptEntry[];
  metrics: VoiceLatencyMetrics;
  lastCancelReason: string | null;
  errorMessage: string | null;
  lastSeq: number;
}

export type VoiceCallAction =
  | { type: 'CONNECT_START'; voiceId: string }
  | { type: 'DISCONNECTED' }
  | { type: 'RESET' }
  | { type: 'SELECT_VOICE'; voiceId: string }
  | { type: 'TOGGLE_MUTE' }
  | { type: 'SET_ERROR'; message: string }
  | { type: 'SIGNALING_EVENT'; event: VoiceSignalingEvent };

export const DEFAULT_VOICE_ID = 'cosyvoice2-zh-female-warm';

export const initialVoiceCallState: VoiceCallState = {
  phase: 'idle',
  sessionId: null,
  outputSampleRate: 24_000,
  selectedVoiceId: DEFAULT_VOICE_ID,
  muted: false,
  userSpeaking: false,
  vadAmplitude: 0,
  turnCompleteProb: 0,
  playbackStatus: 'stopped',
  fadeOutMs: 30,
  activeTurnId: null,
  partialTranscript: '',
  activeAssistantText: '',
  transcripts: [],
  metrics: {
    lastTtfaMs: null,
    lastE2eMs: null,
    avgE2eMs: null,
    turnCount: 0,
  },
  lastCancelReason: null,
  errorMessage: null,
  lastSeq: 0,
};

function applySignalingEvent(
  state: VoiceCallState,
  event: VoiceSignalingEvent,
): VoiceCallState {
  if (event.seq > 0 && event.seq < state.lastSeq) {
    return state;
  }

  const nextSeq = Math.max(state.lastSeq, event.seq);

  switch (event.type) {
    case 'session_ready':
      return {
        ...state,
        lastSeq: nextSeq,
        phase: 'listening',
        sessionId: event.payload.session_id,
        outputSampleRate: event.payload.output_sample_rate,
        errorMessage: null,
      };

    case 'vad_state':
      return {
        ...state,
        lastSeq: nextSeq,
        userSpeaking: event.payload.speaking,
        vadAmplitude: event.payload.amplitude,
        turnCompleteProb: event.payload.turn_complete_prob,
      };

    case 'transcript_partial':
      return {
        ...state,
        lastSeq: nextSeq,
        activeTurnId: event.payload.turn_id,
        partialTranscript: event.payload.text,
      };

    case 'transcript_final': {
      const committedText = event.payload.text.trim();
      const nextTranscripts = committedText
        ? [
            ...state.transcripts,
            {
              id: `user-${event.payload.turn_id}-${event.seq}`,
              turnId: event.payload.turn_id,
              role: 'user' as const,
              text: committedText,
              timestampMs: event.timestamp_ms,
            },
          ]
        : state.transcripts;

      return {
        ...state,
        lastSeq: nextSeq,
        phase: 'thinking',
        activeTurnId: event.payload.turn_id,
        partialTranscript: '',
        activeAssistantText: '',
        transcripts: nextTranscripts,
      };
    }

    case 'soft_pause':
      return {
        ...state,
        lastSeq: nextSeq,
        playbackStatus: 'soft_paused',
        fadeOutMs: event.payload.fade_out_ms > 0 ? event.payload.fade_out_ms : 30,
      };

    case 'resume_playback':
      return {
        ...state,
        lastSeq: nextSeq,
        playbackStatus: state.activeAssistantText ? 'playing' : state.playbackStatus,
        phase: state.activeAssistantText ? 'speaking' : state.phase,
      };

    case 'hard_cancel': {
      const partialAssistant = state.activeAssistantText.trim();
      const nextTranscripts = partialAssistant
        ? [
            ...state.transcripts,
            {
              id: `assistant-cancel-${event.payload.turn_id}-${event.seq}`,
              turnId: event.payload.turn_id,
              role: 'assistant' as const,
              text: partialAssistant,
              timestampMs: event.timestamp_ms,
              cancelled: true,
            },
          ]
        : state.transcripts;

      return {
        ...state,
        lastSeq: nextSeq,
        phase: 'listening',
        playbackStatus: 'stopped',
        activeAssistantText: '',
        lastCancelReason: event.payload.reason,
        transcripts: nextTranscripts,
      };
    }

    case 'assistant_token':
      return {
        ...state,
        lastSeq: nextSeq,
        phase: 'speaking',
        playbackStatus: state.playbackStatus === 'soft_paused' ? 'soft_paused' : 'playing',
        activeTurnId: event.payload.turn_id,
        activeAssistantText: state.activeAssistantText + event.payload.text,
      };

    case 'turn_done': {
      const finalAssistant = state.activeAssistantText.trim();
      const nextTranscripts = finalAssistant
        ? [
            ...state.transcripts,
            {
              id: `assistant-${event.payload.turn_id}-${event.seq}`,
              turnId: event.payload.turn_id,
              role: 'assistant' as const,
              text: finalAssistant,
              timestampMs: event.timestamp_ms,
            },
          ]
        : state.transcripts;

      const nextCount = state.metrics.turnCount + 1;
      const prevTotal =
        state.metrics.avgE2eMs !== null
          ? state.metrics.avgE2eMs * state.metrics.turnCount
          : 0;
      const nextAvg = Math.round((prevTotal + event.payload.e2e_ms) / nextCount);

      return {
        ...state,
        lastSeq: nextSeq,
        phase: 'listening',
        playbackStatus: 'stopped',
        activeAssistantText: '',
        transcripts: nextTranscripts,
        metrics: {
          lastTtfaMs: event.payload.ttfa_ms,
          lastE2eMs: event.payload.e2e_ms,
          avgE2eMs: nextAvg,
          turnCount: nextCount,
        },
      };
    }

    case 'error':
      return {
        ...state,
        lastSeq: nextSeq,
        phase: 'error',
        playbackStatus: 'stopped',
        errorMessage: `${event.payload.code}: ${event.payload.message}`,
      };

    default:
      return assertNeverVoiceEvent(event);
  }
}

export function voiceCallReducer(
  state: VoiceCallState,
  action: VoiceCallAction,
): VoiceCallState {
  switch (action.type) {
    case 'CONNECT_START':
      return {
        ...initialVoiceCallState,
        phase: 'connecting',
        selectedVoiceId: action.voiceId,
      };
    case 'DISCONNECTED':
      return {
        ...state,
        phase: 'idle',
        playbackStatus: 'stopped',
        userSpeaking: false,
      };
    case 'RESET':
      return {
        ...initialVoiceCallState,
        selectedVoiceId: state.selectedVoiceId,
      };
    case 'SELECT_VOICE':
      return {
        ...state,
        selectedVoiceId: action.voiceId,
      };
    case 'TOGGLE_MUTE':
      return {
        ...state,
        muted: !state.muted,
      };
    case 'SET_ERROR':
      return {
        ...state,
        phase: 'error',
        playbackStatus: 'stopped',
        errorMessage: action.message,
      };
    case 'SIGNALING_EVENT':
      return applySignalingEvent(state, action.event);
  }
}
