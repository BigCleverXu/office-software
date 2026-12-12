import { describe, expect, it, vi } from 'vitest'
import type { Component } from 'vue'
import { lazy } from '../../../src/renderer/src/lib/lazy'

/**
 * 取异步组件内部暴露的加载函数。
 * `defineAsyncComponent` 会把 `__asyncLoader` 挂在组件对象上，但它不在 `Component` 类型中，故在此安全收敛。
 */
function loaderOf(component: unknown): (() => Promise<unknown>) | undefined {
  return (component as { __asyncLoader?: () => Promise<unknown> })
    .__asyncLoader
}

/** 合法组件桩：作为 loader 传入模块的默认导出 */
const inner: Component = { name: 'Probe', setup: () => () => null }

/** 模拟动态 import 返回的模块命名空间对象，Vue 会据 __esModule 解包 default */
const probeModule = { __esModule: true as const, default: inner }

type ProbeModule = typeof probeModule

/** 构造一个可断言的 loader */
const makeLoader = () =>
  vi.fn((): Promise<ProbeModule> => Promise.resolve(probeModule))

describe('lazy', () => {
  it('返回带 __asyncLoader 的异步组件而非普通组件对象', () => {
    const component = lazy(makeLoader()) as { name?: string }

    expect(typeof loaderOf(component)).toBe('function')
    // 异步组件是包装组件，不会直接沿用内部组件的名字
    expect(component.name).not.toBe('Probe')
  })

  it('构造时不立即执行 loader', () => {
    const loader = makeLoader()

    lazy(loader)

    expect(loader).not.toHaveBeenCalled()
  })

  it('__asyncLoader 解析为 loader 传入模块的默认导出', async () => {
    const asyncLoader = loaderOf(lazy(makeLoader()))

    expect(asyncLoader).toBeTypeOf('function')
    await expect(asyncLoader?.()).resolves.toBe(inner)
  })

  it('并发调用两次 __asyncLoader 复用同一个 Promise', () => {
    const loader = makeLoader()
    const asyncLoader = loaderOf(lazy(loader))

    const first = asyncLoader?.()
    const second = asyncLoader?.()

    expect(loader).toHaveBeenCalledTimes(1)
    expect(first).toBe(second)
  })

  it('两次 lazy 生成的组件彼此独立', () => {
    const first = loaderOf(lazy(makeLoader()))
    const second = loaderOf(lazy(makeLoader()))

    expect(first).toBeTypeOf('function')
    expect(second).toBeTypeOf('function')
    expect(first).not.toBe(second)
  })

  it('loader 立即 reject 也不会在构造时同步抛错', () => {
    const loader = (): Promise<{ default: Component }> =>
      Promise.reject(new Error('chunk 加载失败'))

    expect(() => lazy(loader)).not.toThrow()
  })

  it('持续失败时最多重试 2 次，即最多 3 次加载尝试', async () => {
    vi.useFakeTimers()
    try {
      const loader = vi.fn(
        (): Promise<ProbeModule> => Promise.reject(new Error('chunk 加载失败'))
      )
      const settled = loaderOf(lazy(loader))?.().catch((error: Error) => error)

      // 两轮重试各等待一个重试间隔（300ms）
      await vi.advanceTimersByTimeAsync(600)

      await expect(settled).resolves.toBeInstanceOf(Error)
      expect(loader).toHaveBeenCalledTimes(3)
    } finally {
      vi.useRealTimers()
    }
  })
})
