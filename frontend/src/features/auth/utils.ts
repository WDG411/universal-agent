// 认证表单共享校验常量、类型与输入框状态样式工具函数（遵循暖陶土/暖青铜语义令牌）。

export type AvailabilityStatus = 'idle' | 'checking' | 'available' | 'taken';

export const EMAIL_RE = /^[^@\s]+@[^@\s]+\.[^@\s]+$/;

export function inputToneClass(hasError: boolean, isValid?: boolean): string {
  if (hasError) {
    return 'border-error focus:border-error focus:ring-error/20';
  }
  if (isValid) {
    return 'border-success focus:border-success focus:ring-success/20';
  }
  return 'border-outline-variant focus:border-primary focus:ring-primary/20';
}
