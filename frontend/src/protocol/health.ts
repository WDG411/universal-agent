export interface HealthResponse {
  status: 'ok';
  git_sha: string | null;
  deployed_at: string | null;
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
