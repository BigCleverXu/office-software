import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { useTransientMessage } from '../../../src/renderer/src/composables/useTransientMessage'

describe('useTransientMessage', () => {
  beforeEach(() => {
    vi.useFakeTimers()
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('show 后 3 秒自动清空', () => {
    const { message, show } = useTransientMessage()

    show('提示')
    expect(message.value).toBe('提示')

    vi.advanceTimersByTime(2999)
    expect(message.value).toBe('提示')

    vi.advanceTimersByTime(1)
    expect(message.value).toBe('')
  })

  it('重复 show 重置计时', () => {
    const { message, show } = useTransientMessage()

    show('a')
    vi.advanceTimersByTime(2000)
    show('b')

    vi.advanceTimersByTime(2999)
    expect(message.value).toBe('b')

    vi.advanceTimersByTime(1)
    expect(message.value).toBe('')
  })

  it('clear 立即清空，挂起定时器仍会再写空串', () => {
    const { message, show, clear } = useTransientMessage()

    show('a')
    clear()
    expect(message.value).toBe('')

    vi.advanceTimersByTime(3000)
    expect(message.value).toBe('')
  })

  it('支持自定义时长', () => {
    const { message, show } = useTransientMessage(1000)

    show('提示')
    vi.advanceTimersByTime(999)
    expect(message.value).toBe('提示')

    vi.advanceTimersByTime(1)
    expect(message.value).toBe('')
  })
})
