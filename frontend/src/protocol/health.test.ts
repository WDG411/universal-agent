import { describe, expect, it } from 'vitest';
import { isHealthResponse } from './health';

describe('HealthResponse protocol guard', () => {
  it('accepts valid deploy-contract health payloads', () => {
    expect(isHealthResponse({ status: 'ok', git_sha: 'abc1234', deployed_at: null })).toBe(true);
    expect(isHealthResponse({ status: 'ok', git_sha: null, deployed_at: '2026-12-12T00:00:00Z' })).toBe(true);
  });

  it('rejects malformed payloads', () => {
    expect(isHealthResponse({ status: 'degraded', git_sha: null, deployed_at: null })).toBe(false);
    expect(isHealthResponse(null)).toBe(false);
  });
});
