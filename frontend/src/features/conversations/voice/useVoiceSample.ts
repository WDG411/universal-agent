import { useEffect, useRef, useState } from 'react';
import { MAX_SAMPLE_SECONDS, microphoneError, openVoiceMicrophone, prepareVoiceSample, stopMicrophone } from './audio';

type SamplePhase = 'idle' | 'opening' | 'recording' | 'preparing';

interface Recording {
  stream?: MediaStream;
  recorder?: MediaRecorder;
  timer?: ReturnType<typeof setTimeout>;
  tick?: ReturnType<typeof setInterval>;
}

function releaseRecording(recording: Recording) {
  clearTimeout(recording.timer);
  clearInterval(recording.tick);
  if (recording.stream) stopMicrophone(recording.stream);
}

export function useVoiceSample() {
  const recordingRef = useRef<Recording | null>(null);
  const preparation = useRef<AbortController | null>(null);
  const [phase, setPhase] = useState<SamplePhase>('idle');
  const [sample, setSample] = useState<Blob>();
  const [error, setError] = useState<string>();
  const [seconds, setSeconds] = useState(0);

  useEffect(() => () => {
    const active = recordingRef.current;
    recordingRef.current = null;
    if (active) releaseRecording(active);
    preparation.current?.abort();
  }, []);

  async function prepare(audio: Blob) {
    const work = new AbortController();
    preparation.current?.abort();
    preparation.current = work;
    setPhase('preparing');
    setSample(undefined);
    setError(undefined);
    try {
      if (audio.size > 20 * 1024 * 1024) throw new Error('音频文件须小于 20 MB。');
      const wav = await prepareVoiceSample(audio);
      if (!work.signal.aborted) setSample(wav);
    } catch (err) {
      if (!work.signal.aborted) {
        setError(err instanceof DOMException ? '无法读取这段音频，请试用 WAV 或 MP3 文件。' : microphoneError(err));
      }
    } finally {
      if (!work.signal.aborted) {
        preparation.current = null;
        setPhase('idle');
      }
    }
  }

  async function startRecording() {
    if (recordingRef.current) return;
    const work: Recording = {};
    recordingRef.current = work;
    setSample(undefined);
    setError(undefined);
    setSeconds(0);
    setPhase('opening');
    try {
      if (typeof MediaRecorder === 'undefined') throw new Error('当前浏览器请使用上传音频。');
      const stream = await openVoiceMicrophone();
      work.stream = stream;
      if (recordingRef.current !== work) {
        stopMicrophone(stream);
        return;
      }
      const recorder = new MediaRecorder(stream);
      work.recorder = recorder;
      const chunks: Blob[] = [];
      recorder.ondataavailable = (event) => chunks.push(event.data);
      recorder.onstop = () => {
        releaseRecording(work);
        if (recordingRef.current !== work) return;
        recordingRef.current = null;
        void prepare(new Blob(chunks, { type: recorder.mimeType }));
      };
      recorder.onerror = () => {
        releaseRecording(work);
        if (recordingRef.current !== work) return;
        recordingRef.current = null;
        setError('录音失败，请重新录制或上传文件。');
        setPhase('idle');
      };
      recorder.start();
      const startedAt = performance.now();
      work.tick = setInterval(() => setSeconds(Math.floor((performance.now() - startedAt) / 1000)), 250);
      // 给容器时间戳和解码取整留出余量。
      work.timer = setTimeout(stopRecording, (MAX_SAMPLE_SECONDS - 1) * 1000);
      setPhase('recording');
    } catch (err) {
      releaseRecording(work);
      if (recordingRef.current !== work) return;
      recordingRef.current = null;
      setError(microphoneError(err));
      setPhase('idle');
    }
  }

  function stopRecording() {
    const recorder = recordingRef.current?.recorder;
    if (recorder?.state === 'recording') recorder.stop();
  }

  return { error, phase, sample, seconds, prepare, clear: () => setSample(undefined), startRecording, stopRecording };
}
