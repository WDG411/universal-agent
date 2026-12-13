import { describe, expect, it, vi } from 'vitest';
import { AudioFrameQueuePlayer } from './audioFrameQueuePlayer';

function createFakeAudio(): HTMLAudioElement {
  return {
    volume: 1,
    pause: vi.fn(),
  } as unknown as HTMLAudioElement;
}

describe('AudioFrameQueuePlayer', () => {
  it('plays queued frames sequentially and toggles playing state', async () => {
    const played: string[] = [];
    const playingStates: boolean[] = [];
    const fakeAudio = createFakeAudio();

    const player = new AudioFrameQueuePlayer({
      createAudio: () => fakeAudio,
      unlockAudio: vi.fn(),
      onPlayingChange: (playing) => playingStates.push(playing),
      playBlob: async (_audio, blob) => {
        played.push(await blob.text());
      },
    });

    player.enqueueBlob(new Blob(['first'], { type: 'audio/mpeg' }));
    player.enqueueBlob(new Blob(['second'], { type: 'audio/mpeg' }));

    await vi.waitFor(() => {
      expect(played).toEqual(['first', 'second']);
    });
    expect(playingStates[0]).toBe(true);
    expect(playingStates[playingStates.length - 1]).toBe(false);
  });

  it('aborts in-flight playback and clears queue on stop()', async () => {
    const fakeAudio = createFakeAudio();
    const played: string[] = [];
    let aborted = false;

    const player = new AudioFrameQueuePlayer({
      createAudio: () => fakeAudio,
      unlockAudio: vi.fn(),
      playBlob: (_audio, blob, signal) =>
        new Promise<void>((_resolve, reject) => {
          void blob.text().then((text) => played.push(text));
          signal.addEventListener('abort', () => {
            aborted = true;
            reject(new Error('aborted'));
          });
        }),
    });

    player.enqueueBlob(new Blob(['frame-1'], { type: 'audio/mpeg' }));
    player.enqueueBlob(new Blob(['frame-2'], { type: 'audio/mpeg' }));

    await vi.waitFor(() => {
      expect(played).toEqual(['frame-1']);
    });

    player.stop();
    expect(aborted).toBe(true);
    expect(fakeAudio.volume).toBe(1);
    expect(played).toEqual(['frame-1']);
  });

  it('clamps volume to [0, 1] and reports playback errors', async () => {
    const fakeAudio = createFakeAudio();
    const errors: string[] = [];

    const player = new AudioFrameQueuePlayer({
      createAudio: () => fakeAudio,
      unlockAudio: vi.fn(),
      onError: (msg) => errors.push(msg),
      playBlob: async () => {
        throw new Error('decode failed');
      },
    });

    player.unlock();
    player.setVolume(1.5);
    expect(fakeAudio.volume).toBe(1);
    player.setVolume(-0.2);
    expect(fakeAudio.volume).toBe(0);

    player.enqueueBlob(new Blob(['bad'], { type: 'audio/mpeg' }));
    await vi.waitFor(() => {
      expect(errors).toEqual(['decode failed']);
    });
  });
});
