export const SPEECH_SAMPLE_RATE = 16_000;
export const MAX_UTTERANCE_SECONDS = 45;
export const MIN_SAMPLE_SECONDS = 10;
export const MAX_SAMPLE_SECONDS = 60;

export function computeRms(samples: Float32Array): number {
  if (samples.length === 0) return 0;
  let sum = 0;
  for (let i = 0; i < samples.length; i += 1) {
    sum += samples[i] * samples[i];
  }
  return Math.sqrt(sum / samples.length);
}

export function encodeVoiceWav(samples: Float32Array): Blob {
  const size = samples.length * 2;
  const buffer = new ArrayBuffer(44 + size);
  const view = new DataView(buffer);
  view.setUint32(0, 0x52494646); // RIFF
  view.setUint32(4, 36 + size, true);
  view.setUint32(8, 0x57415645); // WAVE
  view.setUint32(12, 0x666d7420); // fmt
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true); // PCM
  view.setUint16(22, 1, true); // 单声道
  view.setUint32(24, SPEECH_SAMPLE_RATE, true);
  view.setUint32(28, SPEECH_SAMPLE_RATE * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  view.setUint32(36, 0x64617461); // data
  view.setUint32(40, size, true);
  samples.forEach((value, index) => {
    const sample = Math.max(-1, Math.min(1, value));
    view.setInt16(44 + index * 2, Math.round(sample * (sample < 0 ? 0x8000 : 0x7fff)), true);
  });
  return new Blob([buffer], { type: 'audio/wav' });
}

export async function prepareVoiceSample(audio: Blob): Promise<Blob> {
  const decoding = new OfflineAudioContext(1, 1, SPEECH_SAMPLE_RATE);
  const decoded = await decoding.decodeAudioData(await audio.arrayBuffer());
  if (decoded.duration < MIN_SAMPLE_SECONDS || decoded.duration > MAX_SAMPLE_SECONDS) {
    throw new Error(`音色样本须在 ${MIN_SAMPLE_SECONDS}–${MAX_SAMPLE_SECONDS} 秒之间`);
  }
  const rendering = new OfflineAudioContext(1, Math.round(decoded.duration * SPEECH_SAMPLE_RATE), SPEECH_SAMPLE_RATE);
  const source = rendering.createBufferSource();
  source.buffer = decoded;
  source.connect(rendering.destination);
  source.start();
  return encodeVoiceWav((await rendering.startRendering()).getChannelData(0));
}

export async function openVoiceMicrophone(): Promise<MediaStream> {
  if (!navigator.mediaDevices?.getUserMedia) {
    throw new Error('请通过 HTTPS 或本机地址打开页面，才能使用麦克风');
  }
  return navigator.mediaDevices.getUserMedia({
    audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
  });
}

export function stopMicrophone(stream: MediaStream) {
  stream.getTracks().forEach((track) => track.stop());
}

export function microphoneError(error: unknown): string {
  if (error instanceof DOMException) {
    if (error.name === 'NotAllowedError') return '请允许浏览器访问麦克风';
    if (error.name === 'NotFoundError') return '没有找到可用的麦克风';
    if (error.name === 'NotReadableError') return '麦克风暂时无法读取，请检查系统权限或设备占用';
  }
  return error instanceof Error ? error.message : '无法启动麦克风';
}
