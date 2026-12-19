// 异常文案提取：优先使用后端返回的字符串（经 bridge 转为 Error.message）。

/** 操作失败时的兜底提示 */
export const ACTION_ERROR = '操作失败，请重试'

/** 取异常里的中文文案：字符串 / Error.message 优先，否则回退到统一兜底文案 */
export function messageFromError(cause: unknown): string {
  if (typeof cause === 'string' && cause.trim() !== '') {
    return cause
  }
  if (cause instanceof Error && cause.message.trim() !== '') {
    return cause.message
  }
  return ACTION_ERROR
}
