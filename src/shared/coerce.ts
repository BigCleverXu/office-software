// 归一化助手：把来自 IPC / JSON 的 unknown 字段收敛为稳定类型。
// 任务与设备快照共用同一套校验规则，避免两处实现漂移。

/** 字符串字段归一化：非字符串回退为 fallback */
export function asString(value: unknown, fallback = ''): string {
  return typeof value === 'string' ? value : fallback
}

/** 可空字符串字段归一化：非字符串回退为 null */
export function asNullableString(value: unknown): string | null {
  return typeof value === 'string' ? value : null
}

/** 布尔字段归一化：非布尔回退为 false */
export function asBoolean(value: unknown): boolean {
  return typeof value === 'boolean' ? value : false
}

/** 非负有限数：否则返回 null */
export function asNonNegativeNumber(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0
    ? value
    : null
}

/** 非负整数：非有限数或负数返回 null，否则向下取整 */
export function asNonNegativeInteger(value: unknown): number | null {
  const number = asNonNegativeNumber(value)
  return number === null ? null : Math.floor(number)
}

/** 百分比归一化：非有限数回退 0，其余限制在 0–100 */
export function asPercent(value: unknown): number {
  const number = asNonNegativeNumber(value)
  if (number === null) {
    return 0
  }
  return Math.min(100, number)
}
