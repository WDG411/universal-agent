const MP3 = 'audio/mpeg';
const SILENT_WAV = 'data:audio/wav;base64,UklGRiYAAABXQVZFZm10IBAAAAABAAEAgD4AAAB9AAACABAAZGF0YQIAAAAAAA==';

// 在用户点击时取得媒体元素的播放权限，随后复用同一个元素播放服务端音频。
export function unlockVoicePlayer(audio: HTMLAudioElement) {
  if (audio.getAttribute('src')) return;
  audio.src = SILENT_WAV;
  void audio.play().catch(() => {});
}

function waitForEvent(target: EventTarget, event: string, signal: AbortSignal): Promise<void> {
  signal.throwIfAborted();
  return new Promise((resolve, reject) => {
    function cleanup() {
      target.removeEventListener(event, success);
      target.removeEventListener('error', failure);
      signal.removeEventListener('abort', abort);
    }
    function success() {
      cleanup();
      resolve();
    }
    function failure() {
      cleanup();
      reject(new Error('浏览器无法解码语音'));
    }
    function abort() {
      cleanup();
      reject(signal.reason);
    }
    target.addEventListener(event, success);
    target.addEventListener('error', failure);
    signal.addEventListener('abort', abort);
  });
}

async function appendAudio(body: ReadableStream<Uint8Array<ArrayBuffer>>, media: MediaSource, signal: AbortSignal) {
  const reader = body.getReader();
  try {
    const buffer = media.addSourceBuffer(MP3);
    for (;;) {
      const { done, value } = await reader.read();
      signal.throwIfAborted();
      if (done) break;
      buffer.appendBuffer(value);
      await waitForEvent(buffer, 'updateend', signal);
    }
    if (media.readyState === 'open') {
      media.endOfStream();
    }
  } finally {
    // 失败或停止时通知 fetch 取消其流，避免继续消耗上游合成。
    void reader.cancel().catch(() => {}).finally(() => {
      try {
        reader.releaseLock();
      } catch {
        // 已释放时忽略
      }
    });
  }
}

export async function playVoiceStream(
  audio: HTMLAudioElement,
  response: Response,
  signal: AbortSignal,
  speed = 1,
) {
  const body = response.body;
  const contentType = response.headers.get('content-type') ?? MP3;
  const isMp3 = contentType.toLowerCase().includes(MP3);
  const useStreaming = isMp3 && body && typeof MediaSource !== 'undefined' && MediaSource.isTypeSupported(MP3);
  const media = useStreaming ? new MediaSource() : null;
  const source = media ?? await response.blob();
  signal.throwIfAborted();
  const url = URL.createObjectURL(source);
  try {
    const opened = media ? waitForEvent(media, 'sourceopen', signal) : undefined;
    audio.src = url;
    const serverApplied = response.headers.get('x-voice-speed-applied')?.toLowerCase() === 'server';
    const rate = !serverApplied && Number.isFinite(speed) && speed > 0 ? speed : 1;
    audio.defaultPlaybackRate = rate;
    audio.playbackRate = rate;
    const playing = audio.play();
    const buffering = media && body && opened ? opened.then(() => appendAudio(body, media, signal)) : undefined;
    await Promise.all([playing, buffering]);
    if (audio.error) throw new Error('浏览器无法解码语音');
    if (!audio.ended) await waitForEvent(audio, 'ended', signal);
  } finally {
    if (audio.getAttribute('src') === url) {
      audio.pause();
    }
    URL.revokeObjectURL(url);
  }
}

export async function playVoiceBlob(
  audio: HTMLAudioElement,
  blob: Blob,
  signal: AbortSignal,
  speed = 1,
) {
  signal.throwIfAborted();
  const url = URL.createObjectURL(blob);
  try {
    audio.src = url;
    const rate = Number.isFinite(speed) && speed > 0 ? speed : 1;
    audio.defaultPlaybackRate = rate;
    audio.playbackRate = rate;
    await audio.play();
    if (audio.error) throw new Error('浏览器无法解码语音');
    if (!audio.ended) await waitForEvent(audio, 'ended', signal);
  } finally {
    if (audio.getAttribute('src') === url) {
      audio.pause();
    }
    URL.revokeObjectURL(url);
  }
}
