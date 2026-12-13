import { describe, expect, it } from 'vitest';
import { getErrorMessage } from './error';
import { ApiError } from './http';

describe('getErrorMessage', () => {
  it('returns ApiError message when present', () => {
    const err = new ApiError('知识库不存在', 404, 'KB_NOT_FOUND');
    expect(getErrorMessage(err, '操作失败')).toBe('知识库不存在');
  });

  it('falls back when ApiError message is empty or error is not ApiError', () => {
    expect(getErrorMessage(new ApiError('', 500), '兜底提示')).toBe('兜底提示');
    expect(getErrorMessage(new TypeError('Failed to fetch'), '网络异常')).toBe('网络异常');
    expect(getErrorMessage('unknown', '未知错误')).toBe('未知错误');
    expect(getErrorMessage(null, '未知错误')).toBe('未知错误');
  });
});
