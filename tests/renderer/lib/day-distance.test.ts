import { describe, expect, it } from 'vitest'
import { describeDayDistance } from '../../../src/renderer/src/lib/day-distance'

describe('describeDayDistance', () => {
  it('未来日期给出还有的天数', () => {
    expect(describeDayDistance('2026-12-23', '2026-12-11')).toEqual({
      status: 'future',
      days: 12,
      dateLabel: '2026 年 12 月 23 日',
      text: '距离 2026 年 12 月 23 日 还有 12 天'
    })
  })

  it('今天不出现 0 天', () => {
    expect(describeDayDistance('2026-12-11', '2026-12-11')).toEqual({
      status: 'today',
      days: 0,
      dateLabel: '2026 年 12 月 11 日',
      text: '2026 年 12 月 11 日 就是今天'
    })
  })

  it('过去日期给出已过去的天数', () => {
    expect(describeDayDistance('2026-12-01', '2026-12-11')).toEqual({
      status: 'past',
      days: 10,
      dateLabel: '2026 年 12 月 1 日',
      text: '2026 年 12 月 1 日 已过去 10 天'
    })
  })

  it('闰年 2 月 29 日按一天计算', () => {
    const info = describeDayDistance('2024-02-29', '2024-02-28')
    expect(info?.status).toBe('future')
    expect(info?.days).toBe(1)
  })

  it('非法日期返回 null', () => {
    expect(describeDayDistance('2026-02-30', '2026-12-11')).toBeNull()
    expect(describeDayDistance('abc', '2026-12-11')).toBeNull()
  })

  it('不传 todayKey 时按当前时间计算且不产生 NaN', () => {
    const info = describeDayDistance('2026-12-23')
    expect(info).not.toBeNull()
    expect(['future', 'today', 'past']).toContain(info?.status)
    expect(info?.days).toBeGreaterThanOrEqual(0)
    expect(Number.isNaN(info?.days)).toBe(false)
    expect(info?.text).not.toContain('NaN')
  })
})
