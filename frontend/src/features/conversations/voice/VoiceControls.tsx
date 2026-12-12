import { useCallback } from 'react';
import { AnimatePresence } from 'motion/react';
import { PhoneCall, Settings2 } from 'lucide-react';
import { useLocation, useNavigate } from 'react-router-dom';
import type { ModelSelections } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { useVoiceCallController } from './useVoiceCallController';
import { VoiceCallOverlay } from './VoiceCallOverlay';

interface VoiceControlsProps {
  accountId: number;
  threadId?: string;
  kbIds?: string[];
  models?: ModelSelections;
  busy: boolean;
  onEnsureThread: () => Promise<string>;
}

const EMPTY_IDS: string[] = [];
const EMPTY_MODELS: ModelSelections = {};

export function VoiceControls({
  accountId,
  threadId,
  kbIds = EMPTY_IDS,
  models = EMPTY_MODELS,
  busy,
  onEnsureThread,
}: VoiceControlsProps) {
  const location = useLocation();
  const navigate = useNavigate();

  const navigateToSettings = useCallback(() => {
    navigate('/settings/voice', {
      state: { returnTo: location.pathname + location.search + location.hash },
    });
  }, [location.hash, location.pathname, location.search, navigate]);

  const {
    state,
    connectionPhase,
    isActive,
    voiceLabel,
    transportLabel,
    speed,
    start,
    stop,
    toggleMute,
    interrupt,
  } = useVoiceCallController({
    accountId,
    threadId,
    kbIds,
    models,
    onEnsureThread,
    onOpenSettings: navigateToSettings,
  });

  const handleOpenSettings = useCallback(() => {
    stop();
    navigateToSettings();
  }, [navigateToSettings, stop]);

  return (
    <>
      <div className="flex shrink-0 items-center gap-0.5">
        <Button
          variant="ghost"
          size="icon"
          className="size-8 shrink-0"
          title="开启实时语音通话"
          aria-label="开启实时语音通话"
          disabled={!isActive && busy}
          onClick={() => void start()}
        >
          <PhoneCall className="size-4" />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          className="hidden size-8 shrink-0 sm:inline-flex"
          title="打开语音设置"
          aria-label="打开语音设置"
          onClick={handleOpenSettings}
        >
          <Settings2 className="size-4" />
        </Button>
      </div>

      <AnimatePresence>
        {isActive && (
          <VoiceCallOverlay
            phase={connectionPhase}
            voiceLabel={voiceLabel}
            transportLabel={transportLabel}
            speed={speed}
            kbCount={kbIds.length}
            muted={state.muted}
            userSpeaking={state.userSpeaking}
            aiStreaming={state.aiStreaming}
            aiPlaying={state.aiPlaying}
            checkingBargeIn={state.checkingBargeIn}
            bargeInHint={state.bargeInHint}
            lastTranscript={state.lastTranscript}
            assistantCaption={state.assistantCaption}
            error={state.error}
            onToggleMute={toggleMute}
            onManualInterrupt={interrupt}
            onOpenSettings={handleOpenSettings}
            onHangUp={() => stop()}
          />
        )}
      </AnimatePresence>
    </>
  );
}
