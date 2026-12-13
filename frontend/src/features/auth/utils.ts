// 认证表单共享校验常量、类型与输入框状态样式工具函数。

export type AvailabilityStatus = 'idle' | 'checking' | 'available' | 'taken';

export const EMAIL_RE = /^[^@\s]+@[^@\s]+\.[^@\s]+$/;

export function inputToneClass(hasError: boolean, isValid?: boolean): string {
  if (hasError) {
    return 'border-[#DC2626] focus:border-[#DC2626] focus:ring-[#DC2626]/20';
  }
  if (isValid) {
    return 'border-[#10B981] focus:border-[#059669] focus:ring-[#10B981]/20';
  }
  return 'border-[#E2E8F0] focus:border-[#1D4ED8] focus:ring-[#1D4ED8]/20';
}
