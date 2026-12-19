import { describe, expect, it } from 'vitest'
import { snapshotStatusText } from '../../../src/renderer/src/lib/panel-status'

describe('snapshotStatusText', () => {
  it('暂停优先于刷新与快照状态', () => {
    expect(
      snapshotStatusText({
        paused: true,
        refreshing: true,
        loaded: true,
        status: 'ready',
        updatedAtLabel: '10:00'
      })
    ).toBe('已暂停 · 保留最后快照')
  })

  it('刷新中优先于未加载与快照状态', () => {
    expect(
      snapshotStatusText({
        refreshing: true,
        loaded: false,
        status: 'loading',
        updatedAtLabel: null
      })
    ).toBe('刷新中…')
  })

  it('首次加载且未拿到数据时显示加载中', () => {
    expect(
      snapshotStatusText({
        refreshing: false,
        loaded: false,
        status: 'ready',
        updatedAtLabel: '10:00'
      })
    ).toBe('加载中…')
  })

  it('loading 状态显示加载中', () => {
    expect(
      snapshotStatusText({
        refreshing: false,
        loaded: true,
        status: 'loading',
        updatedAtLabel: null
      })
    ).toBe('加载中…')
  })

  it('partial 有更新时间时拼接时间', () => {
    expect(
      snapshotStatusText({
        refreshing: false,
        loaded: true,
        status: 'partial',
        updatedAtLabel: '10:00'
      })
    ).toBe('部分可用 · 已更新 10:00')
  })

  it('partial 无更新时间时只显示部分可用', () => {
    expect(
      snapshotStatusText({
        refreshing: false,
        loaded: true,
        status: 'partial',
        updatedAtLabel: null
      })
    ).toBe('部分可用')
  })

  it('failed 显示读取失败', () => {
    expect(
      snapshotStatusText({
        refreshing: false,
        loaded: true,
        status: 'failed',
        updatedAtLabel: '10:00'
      })
    ).toBe('读取失败')
  })

  it('ready 有更新时间时显示已更新', () => {
    expect(
      snapshotStatusText({
        refreshing: false,
        loaded: true,
        status: 'ready',
        updatedAtLabel: '10:00'
      })
    ).toBe('已更新 10:00')
  })

  it('ready 无更新时间时显示暂无数据', () => {
    expect(
      snapshotStatusText({
        refreshing: false,
        loaded: true,
        status: 'ready',
        updatedAtLabel: null
      })
    ).toBe('暂无数据')
  })
})
