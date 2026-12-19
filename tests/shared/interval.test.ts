import { describe, expect, it } from 'vitest'
import {
  formatIntervalLabel,
  getIntervalMs,
  INTERVAL_LIMITS,
  INTERVAL_UNIT_OPTIONS
} from '../../src/shared/interval'

describe('interval', () => {
  it('分钟与小时的取值范围符合约定', () => {
    expect(INTERVAL_LIMITS.minutes).toEqual({ min: 1, max: 1440 })
    expect(INTERVAL_LIMITS.hours).toEqual({ min: 1, max: 24 })
  })

  it('单位选项顺序与文案固定', () => {
    expect(INTERVAL_UNIT_OPTIONS).toEqual([
      { value: 'minutes', label: '分钟' },
      { value: 'hours', label: '小时' }
    ])
  })

  it('按单位换算毫秒', () => {
    expect(getIntervalMs(30, 'minutes')).toBe(1_800_000)
    expect(getIntervalMs(2, 'hours')).toBe(7_200_000)
    expect(getIntervalMs(0, 'minutes')).toBe(0)
  })

  it('生成可读的间隔描述', () => {
    expect(formatIntervalLabel(30, 'minutes')).toBe('每隔 30 分钟')
    expect(formatIntervalLabel(2, 'hours')).toBe('每隔 2 小时')
  })
})
