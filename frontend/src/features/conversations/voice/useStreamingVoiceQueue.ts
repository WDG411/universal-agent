// 流式按句边吐边播引擎：监听流式回复按句切分，边播放当前句边并发预取后续句音频，合规拦截时立即停播清队。

import { useCallback, useEffect, useRef, useState } from 'react';
import { playVoiceStream, unlockVoicePlayer } from './playback';

const MIN_SENTENCE_CHARS = 12;
const MAX_CHUNK_CHARS = 160;
const SENTENCE_END_RE = /[。！？!?；;\n]|\.(?=\s)/g;

/** 清理 Markdown 语法噪声，仅保留适合口语朗读的正文。 */
export function cleanSpokenFragment(raw: string): string {
  return raw
    .replace(/```[\s\S]*?```/g, ' 代码见文字回复。 ')
    .replace(/\[[^\]\n]+\]\(#source-[^)]+\)/g, '')
    .replace(/!?\[([^\]\n]+)\]\([^)]+\)/g, '$1')
    .replace(/^[ \t]{0,3}(?:#{1,6}[ \t]+|>[ \t]?|[*+-][ \t]+)/gm, '')
    .replace(/[*`~_]/g, '')
    .replace(/\s+/g, ' ')
    .trim();
}

/** 从未播报的尾部文本中提取已完整的句子；flush=true 时把剩余尾句一并吐出。 */
export function extractSpeakableSentences(
  fullText: string,
  cursor: number,
  flush: boolean,
): { sentences: string[]; nextCursor: number } {
  // 若正处于未闭合的代码块中，暂不切分，避免朗读源码碎片
  const openFences = (fullText.match(/```/g) ?? []).length;
  if (!flush && openFences % 2 === 1) {
    return { sentences: [], nextCursor: cursor };
  }

  const remaining = fullText.slice(cursor);
  if (!remaining) return { sentences: [], nextCursor: cursor };

  const sentences: string[] = [];
  let consumed = 0;

  SENTENCE_END_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = SENTENCE_END_RE.exec(remaining)) !== null) {
    const endIdx = match.index + match[0].length;
    const rawSlice = remaining.slice(consumed, endIdx);
    const cleaned = cleanSpokenFragment(rawSlice);
    if (cleaned.length >= MIN_SENTENCE_CHARS || (flush && cleaned.length > 0)) {
      sentences.push(cleaned);
      consumed = endIdx;
    }
  }

  // 单句过长且无标点时按长度兜底切分，防止首包久等
  if (!flush && remaining.length - consumed >= MAX_CHUNK_CHARS) {
    const slice = remaining.slice(consumed, consumed + MAX_CHUNK_CHARS);
    const cleaned = cleanSpokenFragment(slice);
    if (cleaned) sentences.push(cleaned);
    consumed += MAX_CHUNK_CHARS;
  }

  if (flush && consumed < remaining.length) {
    const tail = cleanSpokenFragment(remaining.slice(consumed));
    if (tail && /[A-Za-z0-9\u4e00-\u9fa5]/.test(tail)) {
      sentences.push(tail);
    }
    consumed = remaining.length;
  }

  return { sentences, nextCursor: cursor + consumed };
}

interface QueuedSentence {
  text: string;
  speed: number;
  controller: AbortController;
  responsePromise: Promise<Response>;
}

export function useStreamingVoiceQueue() {
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const queueRef = useRef<QueuedSentence[]>([]);
  const drainingRef = useRef(false);
  const drainGenRef = useRef(0);
  const activeControllerRef = useRef<AbortController | null>(null);
  const [isPlaying, setIsPlaying] = useState(false);
  const [error, setError] = useState<string>();

  const unlock = useCallback(() => {
    audioRef.current ??= new Audio();
    unlockVoicePlayer(audioRef.current);
  }, []);

  const clear = useCallback(() => {
    drainGenRef.current += 1;
    activeControllerRef.current?.abort();
    activeControllerRef.current = null;
    for (const item of queueRef.current) {
      item.controller.abort();
    }
    queueRef.current = [];
    drainingRef.current = false;
    setIsPlaying(false);
  }, []);

  const drain = useCallback(async () => {
    if (drainingRef.current) return;
    const gen = drainGenRef.current;
    drainingRef.current = true;
    setIsPlaying(true);
    const audio = audioRef.current ?? new Audio();
    audioRef.current = audio;

    try {
      while (gen === drainGenRef.current && queueRef.current.length > 0) {
        const next = queueRef.current.shift()!;
        if (next.controller.signal.aborted) continue;
        activeControllerRef.current = next.controller;
        try {
          const response = await next.responsePromise;
          if (next.controller.signal.aborted) continue;
          await playVoiceStream(audio, response, next.controller.signal, next.speed);
        } catch (err) {
          if (next.controller.signal.aborted) break;
          const denied = err instanceof DOMException && err.name === 'NotAllowedError';
          setError(denied ? '浏览器阻止了自动播放，请点击朗读或试听' : err instanceof Error ? err.message : '语音播放失败');
          clear();
          return;
        } finally {
          if (activeControllerRef.current === next.controller) {
            activeControllerRef.current = null;
          }
        }
      }
    } finally {
      if (gen === drainGenRef.current) {
        drainingRef.current = false;
        if (queueRef.current.length === 0) {
          setIsPlaying(false);
        }
      }
    }
  }, [clear]);

  const enqueue = useCallback((
    text: string,
    speed: number,
    fetchAudio: (sentence: string, signal: AbortSignal) => Promise<Response>,
  ) => {
    const controller = new AbortController();
    setError(undefined);
    const responsePromise = fetchAudio(text, controller.signal);
    // 防止队列被清空前产生未捕获 Promise rejection
    void responsePromise.catch(() => {});
    queueRef.current.push({ text, speed, controller, responsePromise });
    void drain();
  }, [drain]);

  useEffect(() => () => {
    clear();
    audioRef.current?.pause();
    audioRef.current = null;
  }, [clear]);

  return {
    isPlaying,
    error,
    unlock,
    enqueue,
    clear,
  };
}
