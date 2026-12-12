import { useCallback, useEffect, useRef, useState } from 'react';
import { playVoiceStream, unlockVoicePlayer } from './playback';

export function useVoicePlayback() {
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const request = useRef<AbortController | null>(null);
  const [playingKey, setPlayingKey] = useState<string>();
  const [error, setError] = useState<string>();

  const stopPlayback = useCallback(() => {
    request.current?.abort();
    request.current = null;
    setPlayingKey(undefined);
  }, []);

  const unlockPlayback = useCallback(() => {
    audioRef.current ??= new Audio();
    unlockVoicePlayer(audioRef.current);
  }, []);

  const play = useCallback((key: string, load: (signal: AbortSignal) => Promise<Response>, speed = 1) => {
    const audio = audioRef.current ?? new Audio();
    audioRef.current = audio;
    request.current?.abort();
    const controller = new AbortController();
    request.current = controller;
    setError(undefined);
    setPlayingKey(key);

    void (async () => {
      try {
        await playVoiceStream(audio, await load(controller.signal), controller.signal, speed);
      } catch (err) {
        if (request.current !== controller || controller.signal.aborted) return;
        const denied = err instanceof DOMException && err.name === 'NotAllowedError';
        setError(denied ? '浏览器阻止了自动播放，请点击朗读或试听' : err instanceof Error ? err.message : '语音播放失败');
      } finally {
        controller.abort();
        if (request.current === controller) {
          request.current = null;
          setPlayingKey(undefined);
        }
      }
    })();
  }, []);

  useEffect(() => () => {
    request.current?.abort();
    request.current = null;
    if (audioRef.current) {
      audioRef.current.pause();
      audioRef.current.removeAttribute('src');
      audioRef.current.load();
      audioRef.current = null;
    }
  }, []);

  return { playingKey, error, play, stopPlayback, unlockPlayback };
}
