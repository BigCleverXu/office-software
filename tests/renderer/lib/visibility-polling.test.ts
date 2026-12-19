import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createVisibilityPolling } from '../../../src/renderer/src/lib/visibility-polling'

type Listener = () => void

/** 记录事件监听，便于断言注册 / 移除与手动触发 */
function createListenerMap() {
  const listeners = new Map<string, Set<Listener>>()
  return {
    add(type: string, listener: Listener) {
      const set = listeners.get(type) ?? new Set<Listener>()
      set.add(listener)
      listeners.set(type, set)
    },
    remove(type: string, listener: Listener) {
      listeners.get(type)?.delete(listener)
    },
    emit(type: string) {
      listeners.get(type)?.forEach((listener) => listener())
    },
    count(type: string) {
      return listeners.get(type)?.size ?? 0
    }
  }
}

describe('createVisibilityPolling', () => {
  const docState = {
    visibility: 'visible' as DocumentVisibilityState,
    focused: true
  }
  let docListeners: ReturnType<typeof createListenerMap>
  let winListeners: ReturnType<typeof createListenerMap>
  let setIntervalMock: ReturnType<typeof vi.fn>
  let clearIntervalMock: ReturnType<typeof vi.fn>
  let intervalCallback: (() => void) | null = null
  let timerId = 0

  beforeEach(() => {
    docState.visibility = 'visible'
    docState.focused = true
    docListeners = createListenerMap()
    winListeners = createListenerMap()
    timerId = 0
    intervalCallback = null
    setIntervalMock = vi.fn((callback: () => void) => {
      intervalCallback = callback
      return ++timerId
    })
    clearIntervalMock = vi.fn()
    vi.stubGlobal('document', {
      get visibilityState() {
        return docState.visibility
      },
      hasFocus: () => docState.focused,
      addEventListener: docListeners.add,
      removeEventListener: docListeners.remove
    })
    vi.stubGlobal('window', {
      setInterval: setIntervalMock,
      clearInterval: clearIntervalMock,
      addEventListener: winListeners.add,
      removeEventListener: winListeners.remove
    })
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('可见且聚焦时启动定时器，onStart 只调用一次', () => {
    const onStart = vi.fn()
    const onTick = vi.fn()
    const polling = createVisibilityPolling({
      intervalMs: 1000,
      onStart,
      onTick
    })

    polling.attach()
    polling.setVisible(true)
    polling.sync()

    expect(onStart).toHaveBeenCalledTimes(1)
    expect(setIntervalMock).toHaveBeenCalledTimes(1)

    // 周期回调由控制器注入 canPoll，调用方无需引用 polling 自身
    expect(intervalCallback).not.toBeNull()
    intervalCallback?.()
    expect(onTick).toHaveBeenCalledTimes(1)
    const canPoll = onTick.mock.calls[0][0] as () => boolean
    expect(canPoll()).toBe(true)

    docState.focused = false
    expect(canPoll()).toBe(false)
  })

  it('页面隐藏或窗口失焦时不启动', () => {
    docState.visibility = 'hidden'
    const polling = createVisibilityPolling({
      intervalMs: 1000,
      onStart: vi.fn(),
      onTick: vi.fn()
    })

    polling.setVisible(true)
    expect(setIntervalMock).not.toHaveBeenCalled()

    docState.visibility = 'visible'
    docState.focused = false
    polling.sync()
    expect(setIntervalMock).not.toHaveBeenCalled()
  })

  it('可见性变化或失焦后停止定时器', () => {
    const polling = createVisibilityPolling({
      intervalMs: 1000,
      onStart: vi.fn(),
      onTick: vi.fn()
    })

    polling.attach()
    polling.setVisible(true)
    expect(setIntervalMock).toHaveBeenCalledTimes(1)

    docState.visibility = 'hidden'
    docListeners.emit('visibilitychange')
    expect(clearIntervalMock).toHaveBeenCalledTimes(1)

    docState.visibility = 'visible'
    docListeners.emit('visibilitychange')
    expect(setIntervalMock).toHaveBeenCalledTimes(2)

    docState.focused = false
    winListeners.emit('blur')
    expect(clearIntervalMock).toHaveBeenCalledTimes(2)
  })

  it('attach 注册监听，detach 全部移除', () => {
    const polling = createVisibilityPolling({
      intervalMs: 1000,
      onStart: vi.fn(),
      onTick: vi.fn()
    })

    polling.attach()
    expect(docListeners.count('visibilitychange')).toBe(1)
    expect(winListeners.count('focus')).toBe(1)
    expect(winListeners.count('blur')).toBe(1)

    polling.detach()
    expect(docListeners.count('visibilitychange')).toBe(0)
    expect(winListeners.count('focus')).toBe(0)
    expect(winListeners.count('blur')).toBe(0)
  })

  it('自定义 canPoll 为 false 时不启动', () => {
    const onStart = vi.fn()
    const polling = createVisibilityPolling({
      intervalMs: 1000,
      canPoll: () => false,
      onStart,
      onTick: vi.fn()
    })

    polling.setVisible(true)

    expect(onStart).not.toHaveBeenCalled()
    expect(setIntervalMock).not.toHaveBeenCalled()
  })

  it('停止后再次可见会重新触发 onStart', () => {
    const onStart = vi.fn()
    const polling = createVisibilityPolling({
      intervalMs: 1000,
      onStart,
      onTick: vi.fn()
    })

    polling.setVisible(true)
    polling.setVisible(false)
    polling.setVisible(true)

    expect(onStart).toHaveBeenCalledTimes(2)
    expect(setIntervalMock).toHaveBeenCalledTimes(2)
    expect(clearIntervalMock).toHaveBeenCalledTimes(1)
  })

  it('canPoll 反映可见性与焦点', () => {
    const polling = createVisibilityPolling({
      intervalMs: 1000,
      onStart: vi.fn(),
      onTick: vi.fn()
    })

    expect(polling.canPoll()).toBe(false)

    polling.setVisible(true)
    expect(polling.canPoll()).toBe(true)

    docState.focused = false
    expect(polling.canPoll()).toBe(false)
  })
})
