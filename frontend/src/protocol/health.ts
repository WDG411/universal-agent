export interface HealthResponse {
  status: 'ok';
  git_sha: string | null;
  deployed_at: string | null;
}

export interface ReadinessResponse {
  status: 'ok' | 'degraded';
  git_sha: string | null;
  deployed_at: string | null;
  checks: Record<string, string>;
}

export function isHealthResponse(value: unknown): value is HealthResponse {
  if (!value || typeof value !== 'object') {
    return false;
  }
  const obj = value as Record<string, unknown>;
  const shaOk = obj.git_sha === null || typeof obj.git_sha === 'string';
  const deployedOk = obj.deployed_at === null || typeof obj.deployed_at === 'string';
  return obj.status === 'ok' && shaOk && deployedOk;
}

export function isReadinessResponse(value: unknown): value is ReadinessResponse {
  if (!value || typeof value !== 'object') {
    return false;
  }
  const obj = value as Record<string, unknown>;
  const statusOk = obj.status === 'ok' || obj.status === 'degraded';
  const shaOk = obj.git_sha === null || typeof obj.git_sha === 'string';
  const deployedOk = obj.deployed_at === null || typeof obj.deployed_at === 'string';
  if (!statusOk || !shaOk || !deployedOk) {
    return false;
  }
  if (!obj.checks || typeof obj.checks !== 'object' || Array.isArray(obj.checks)) {
    return false;
  }
  return Object.values(obj.checks as Record<string, unknown>).every(
    (entry) => typeof entry === 'string',
  );
}
