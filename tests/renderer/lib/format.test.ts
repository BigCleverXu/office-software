import { describe, expect, it } from 'vitest'
import type { Alarm } from '../../../src/shared/types'
import {
  primaryTimeLabel,
  repeatSummary
} from '../../../src/renderer/src/lib/format'

/** 构造一条提醒，默认单次提醒 */
function makeAlarm(overrides: Partial<Alarm> = {}): Alarm {
  return {
    id: 'a1',
    label: '提醒',
    time: '08:00',
    repeat: 'none',
    weekdays: [],
    intervalValue: 0,
    intervalUnit: 'minutes',
    nextFireAt: null,
    enabled: true,
    createdAt: 0,
    lastFiredAt: null,
    ...overrides
  }
}

describe('repeatSummary', () => {
  it('单次', () => {
    expect(repeatSummary(makeAlarm({ repeat: 'none' }))).toBe('单次')
  })

  it('每天', () => {
    expect(repeatSummary(makeAlarm({ repeat: 'daily' }))).toBe('每天')
  })

  it('工作日', () => {
    expect(repeatSummary(makeAlarm({ repeat: 'weekdays' }))).toBe('工作日')
  })

  it('自定义间隔复用间隔文案', () => {
    expect(
      repeatSummary(
        makeAlarm({
          repeat: 'interval',
          intervalValue: 30,
          intervalUnit: 'minutes'
        })
      )
    ).toBe('每隔 30 分钟')
  })

  it('每周按选中星期拼接短标签', () => {
    expect(
      repeatSummary(makeAlarm({ repeat: 'weekly', weekdays: [1, 3] }))
    ).toBe('每周 一、三')
  })

  it('每周未选中任何星期时只显示每周', () => {
    expect(repeatSummary(makeAlarm({ repeat: 'weekly', weekdays: [] }))).toBe(
      '每周'
    )
  })
})

describe('primaryTimeLabel', () => {
  it('间隔提醒显示下次触发的 HH:mm', () => {
    const nextFireAt = new Date(2026, 2, 2, 9, 5, 0).getTime()
    expect(
      primaryTimeLabel(
        makeAlarm({ repeat: 'interval', nextFireAt, enabled: true })
      )
    ).toBe('09:05')
  })

  it('间隔提醒未启用时显示占位符', () => {
    expect(
      primaryTimeLabel(
        makeAlarm({
          repeat: 'interval',
          nextFireAt: new Date(2026, 2, 2, 9, 5, 0).getTime(),
          enabled: false
        })
      )
    ).toBe('--:--')
  })

  it('间隔提醒缺少下次触发时间时显示占位符', () => {
    expect(
      primaryTimeLabel(
        makeAlarm({ repeat: 'interval', nextFireAt: null, enabled: true })
      )
    ).toBe('--:--')
  })

  it('非间隔提醒直接返回设定时间', () => {
    expect(primaryTimeLabel(makeAlarm({ repeat: 'daily', time: '21:30' }))).toBe(
      '21:30'
    )
  })
})
