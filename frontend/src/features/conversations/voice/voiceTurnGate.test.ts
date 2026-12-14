import { describe, expect, it } from 'vitest';
import { VoiceTurnGate } from './voiceTurnGate';

describe('VoiceTurnGate', () => {
  it('accepts frames for the active turn and releases cleanly on onDone', () => {
    const gate = new VoiceTurnGate();
    expect(gate.onTurnStart('t1')).toBe('t1');
    expect(gate.getCurrentTurnId()).toBe('t1');
    expect(gate.shouldAccept('assistant_token', 't1')).toBe(true);
    expect(gate.shouldAccept('soft_pause', 't1')).toBe(true);
    expect(gate.shouldAccept('resume_playback', 't1')).toBe(true);

    expect(gate.onDone('t1')).toEqual({ accepted: true, completedTurnId: 't1' });
    expect(gate.getCurrentTurnId()).toBeUndefined();
  });

  it('blocks stale frames after local interrupt until next onTurnStart', () => {
    const gate = new VoiceTurnGate();
    gate.onTurnStart('t1');
    gate.interrupt();

    expect(gate.isInterrupted()).toBe(true);
    expect(gate.shouldAccept('assistant_token', 't1')).toBe(false);
    expect(gate.shouldAccept('assistant_token', undefined)).toBe(false);
    expect(gate.shouldAccept('soft_pause', 't1')).toBe(false);
    expect(gate.shouldAccept('resume_playback', 't1')).toBe(false);
    expect(gate.onDone('t1')).toEqual({ accepted: false });

    // Next turn unlocks gate while still rejecting zombie frames from t1
    gate.onTurnStart('t2');
    expect(gate.isInterrupted()).toBe(false);
    expect(gate.shouldAccept('assistant_token', 't2')).toBe(true);
    expect(gate.shouldAccept('assistant_token', 't1')).toBe(false);
  });

  it('handles remote hardCancel idempotently and ignores stale hardCancel', () => {
    const gate = new VoiceTurnGate();
    gate.onTurnStart('t2');

    // Stale hardCancel for older turn t1 is ignored
    expect(gate.hardCancel('t1')).toBe(false);
    expect(gate.getCurrentTurnId()).toBe('t2');
    expect(gate.shouldAccept('assistant_token', 't2')).toBe(true);

    // Matching hardCancel cancels t2 and blocks residual frames
    expect(gate.hardCancel('t2')).toBe(true);
    expect(gate.hardCancel('t2')).toBe(false);
    expect(gate.shouldAccept('assistant_token', 't2')).toBe(false);
    expect(gate.onDone('t2')).toEqual({ accepted: false });
  });

  it('never blocks vad_state or transcript_final even while interrupted', () => {
    const gate = new VoiceTurnGate();
    gate.onTurnStart('t1');
    gate.interrupt();

    expect(gate.shouldAccept('vad_state')).toBe(true);
    expect(gate.shouldAccept('transcript_partial', 't1')).toBe(true);
    expect(gate.shouldAccept('transcript_final', 't1')).toBe(true);
    expect(gate.shouldAccept('session_ready')).toBe(true);
    expect(gate.shouldAccept('error', 't1')).toBe(true);
  });
});
