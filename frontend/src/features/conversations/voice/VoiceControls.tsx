import { lazy, memo, Suspense, useCallback } from 'react';
import { AnimatePresence } from 'motion/react';
import { AudioLines, Settings2 } from 'lucide-react';
import { useLocation, useNavigate } from 'react-router-dom';
import type { ModelSelections } from '@/protocol/api';
import { Button } from '@/shared/components/ui/Button';
import { useVoiceCallController } from './useVoiceCallController';

const VoiceCallOverlay = lazy(() =>
  import('./VoiceCallOverlay').then((m) => ({ default: m.VoiceCallOverlay })),
);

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

export const VoiceControls = memo(function VoiceControls({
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
    isActive,
    voiceLabel,
    transportLabel,
    speed,
    start,
    stop,
    toggleMute,
    interrupt,
    resumeAudioPlayback,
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

  const handleHangUp = useCallback(() => {
    stop();
  }, [stop]);

  return (
    <>
      <div className="flex shrink-0 items-center gap-0.5">
        <Button
          variant="ghost"
          size="icon"
          className="size-8 shrink-0 text-primary hover:bg-primary/12 hover:text-primary"
          title="开启实时语音通话"
          aria-label="开启实时语音通话"
          disabled={isActive || busy}
          onClick={() => void start()}
        >
          <AudioLines className="size-4" />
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
          <Suspense fallback={null}>
            <VoiceCallOverlay
              state={state}
              voiceLabel={voiceLabel}
              transportLabel={transportLabel}
              speed={speed}
              kbCount={kbIds.length}
              onToggleMute={toggleMute}
              onManualInterrupt={interrupt}
              onResumeAudioPlayback={() => void resumeAudioPlayback()}
              onOpenSettings={handleOpenSettings}
              onHangUp={handleHangUp}
            />
          </Suspense>
        )}
      </AnimatePresence>
    </>
  );
});
