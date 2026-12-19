import { describe, expect, it } from 'vitest'
import {
  FAILURE_THRESHOLD,
  type MarketSnapshot
} from '../../../src/shared/market'
import {
  statusLabel,
  statusToneClass,
  toneClass
} from '../../../src/renderer/src/lib/market-format'

/** 构造一份行情快照，默认成功且无更新时间 */
function makeSnapshot(overrides: Partial<MarketSnapshot> = {}): MarketSnapshot {
  return {
    status: 'ok',
    trading: true,
    indices: [],
    quotes: [],
    updatedAt: null,
    updatedAtLabel: null,
    failureCount: 0,
    nextOpenAt: null,
    nextOpenLabel: null,
    closedReason: null,
    ...overrides
  }
}

describe('toneClass', () => {
  it('红涨绿跌，平盘与缺失使用中性色', () => {
    expect(toneClass(1.2)).toBe('text-up')
    expect(toneClass(-0.8)).toBe('text-down')
    expect(toneClass(0)).toBe('text-muted-foreground')
    expect(toneClass(null)).toBe('text-muted-foreground')
  })
})

describe('statusLabel', () => {
  it('加载中与刷新中', () => {
    expect(statusLabel(makeSnapshot({ status: 'loading' }))).toBe('加载中…')
    expect(statusLabel(makeSnapshot({ status: 'refreshing' }))).toBe('刷新中…')
  })

  it('成功时拼接更新时间', () => {
    expect(
      statusLabel(makeSnapshot({ status: 'ok', updatedAtLabel: '09:30:15' }))
    ).toBe('已更新 09:30:15')
    expect(statusLabel(makeSnapshot({ status: 'ok' }))).toBe('已更新')
  })

  it('失败时展示上次成功时间，达到阈值追加重试提示', () => {
    expect(
      statusLabel(
        makeSnapshot({
          status: 'failed',
          updatedAtLabel: '09:30:15',
          failureCount: 0
        })
      )
    ).toBe('刷新失败 · 上次成功 09:30:15')

    expect(
      statusLabel(
        makeSnapshot({
          status: 'failed',
          updatedAtLabel: '09:30:15',
          failureCount: FAILURE_THRESHOLD
        })
      )
    ).toBe('刷新失败 · 上次成功 09:30:15（网络异常，重试中）')
  })

  it('失败且无上次成功时间时使用占位符', () => {
    expect(statusLabel(makeSnapshot({ status: 'failed' }))).toBe(
      '刷新失败 · 上次成功 --'
    )
  })

  it('启动即失败显示加载失败', () => {
    expect(statusLabel(makeSnapshot({ status: 'load-failed' }))).toBe('加载失败')
  })

  it('休市时拼接原因与开盘提示', () => {
    expect(
      statusLabel(
        makeSnapshot({
          status: 'closed',
          closedReason: '午间休市',
          nextOpenLabel: '13:00 恢复'
        })
      )
    ).toBe('已休市 · 午间休市 · 13:00 恢复')

    expect(
      statusLabel(
        makeSnapshot({ status: 'closed', closedReason: '已收盘' })
      )
    ).toBe('已休市 · 已收盘')

    expect(statusLabel(makeSnapshot({ status: 'closed' }))).toBe('已休市')
  })

  it('暂停时显示已暂停', () => {
    expect(statusLabel(makeSnapshot({ status: 'paused' }))).toBe('已暂停')
  })
})

describe('statusToneClass', () => {
  it('失败状态使用危险色，其余使用中性色', () => {
    expect(statusToneClass(makeSnapshot({ status: 'failed' }))).toBe(
      'text-destructive'
    )
    expect(statusToneClass(makeSnapshot({ status: 'load-failed' }))).toBe(
      'text-destructive'
    )
    expect(statusToneClass(makeSnapshot({ status: 'ok' }))).toBe(
      'text-muted-foreground'
    )
    expect(statusToneClass(makeSnapshot({ status: 'closed' }))).toBe(
      'text-muted-foreground'
    )
  })
})
