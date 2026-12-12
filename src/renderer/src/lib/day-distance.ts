import { describeCountdown, parseDateOnly } from '@shared/calendar'

/** 选中日期相对今天的关系描述 */
export interface DayDistance {
  /** 相对今天的状态 */
  status: 'future' | 'today' | 'past'
  /** 相差的整日数（绝对值，今天为 0） */
  days: number
  /** 中文日期，如 2026 年 12 月 23 日 */
  dateLabel: string
  /** 完整文案：距离 2026 年 12 月 23 日 还有 12 天 */
  text: string
}

/** 把日期格式化为中文年月日，数字两侧带空格（与 CountdownCard 一致） */
function toDateLabel(date: Date): string {
  const year = date.getFullYear()
  const month = date.getMonth() + 1
  return `${year} 年 ${month} 月 ${date.getDate()} 日`
}

/**
 * 解析 todayKey 为本地 00:00 作为基准日。
 * 省略或非法时回退到当前时间，与 describeCountdown 的默认行为一致。
 */
function resolveToday(todayKey?: string): Date {
  if (todayKey) {
    const parsed = parseDateOnly(todayKey)
    if (parsed) {
      return parsed
    }
  }
  return new Date()
}

/** 按状态拼接完整文案 */
function toText(
  status: DayDistance['status'],
  dateLabel: string,
  days: number
): string {
  if (status === 'today') {
    return `${dateLabel} 就是今天`
  }
  if (status === 'future') {
    return `距离 ${dateLabel} 还有 ${days} 天`
  }
  return `${dateLabel} 已过去 ${days} 天`
}

/**
 * 描述某个日期距离今天的天数：日期非法返回 null。
 * 天数由 shared 的 describeCountdown 计算，跨时区与夏令时安全。
 */
export function describeDayDistance(
  date: string,
  todayKey?: string
): DayDistance | null {
  const target = parseDateOnly(date)
  if (!target) {
    return null
  }
  const info = describeCountdown(date, resolveToday(todayKey))
  if (!info) {
    return null
  }
  const dateLabel = toDateLabel(target)
  return {
    status: info.status,
    days: info.days,
    dateLabel,
    text: toText(info.status, dateLabel, info.days)
  }
}
