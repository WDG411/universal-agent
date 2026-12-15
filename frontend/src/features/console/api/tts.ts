import { useQuery } from '@tanstack/react-query';
import type {
  SwitchTtsEngineRequest,
  SwitchTtsEngineResponse,
  TtsEnginesResponse,
  TtsPowerRequest,
  TtsPowerResponse,
} from '@/protocol/console';
import { voiceConfigKey } from '@/protocol/voice';
import { httpGet, httpPost } from '@/shared/api/http';
import { consoleQueryKeys, useConsoleMutation } from './shared';

export function useConsoleTtsEngines() {
  return useQuery({
    queryKey: consoleQueryKeys.ttsEngines,
    queryFn: ({ signal }) => httpGet<TtsEnginesResponse>('/console/tts/engines', undefined, signal),
    staleTime: 0,
    refetchInterval: (query) => {
      const data = query.state.data;
      if (!data) return false;
      const stopped = data.service_active === false || data.live.status === 'stopped';
      if (stopped) return false;
      const switching = !data.live.loaded || (data.live.engine && data.live.engine !== data.active_engine);
      return switching ? 2500 : false;
    },
  });
}

export function useSwitchTtsEngine() {
  return useConsoleMutation<SwitchTtsEngineRequest, SwitchTtsEngineResponse>({
    mutationFn: (body) =>
      httpPost<SwitchTtsEngineRequest, SwitchTtsEngineResponse>('/console/tts/switch', body),
    invalidate: [consoleQueryKeys.ttsEngines, voiceConfigKey],
  });
}

export function usePowerTtsEngine() {
  return useConsoleMutation<TtsPowerRequest, TtsPowerResponse>({
    mutationFn: (body) =>
      httpPost<TtsPowerRequest, TtsPowerResponse>('/console/tts/power', body),
    invalidate: [consoleQueryKeys.ttsEngines, voiceConfigKey],
  });
}
