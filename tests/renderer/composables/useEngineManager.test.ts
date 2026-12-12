import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type {
  EngineCatalogEntry,
  EngineInstallProgress
} from '../../../src/shared/convert'
import {
  REFRESH_DELAYS,
  resetEngineManagerForTests,
  useEngineManager
} from '../../../src/renderer/src/composables/useEngineManager'

/** 模拟的引擎目录加载，用例内按需覆写返回值 */
const engineCatalogApi = vi.fn<() => Promise<EngineCatalogEntry[]>>()

/** 模拟的安装 / 取消 / 卸载命令 */
const installEngineApi = vi.fn<(engineId: string) => Promise<void>>()
const cancelEngineInstallApi = vi.fn<(engineId: string) => Promise<void>>()
const uninstallEngineApi = vi.fn<(engineId: string) => Promise<void>>()
const openEngineSourceApi = vi.fn<(engineId: string) => Promise<void>>()

/** 捕获 composable 注册的进度回调，供用例主动推送事件 */
let progressListener: ((progress: EngineInstallProgress) => void) | null = null

/** 订阅次数，用于验证模块级只订阅一次 */
let onEngineProgressCalls = 0

/** 构造目录项，未指定字段取默认值 */
function makeEntry(
  patch: Partial<EngineCatalogEntry> = {}
): EngineCatalogEntry {
  return {
    id: 'ffmpeg',
    displayName: 'FFmpeg',
    description: '音视频转换',
    available: false,
    version: null,
    source: 'missing',
    managedVersion: null,
    installedBytes: null,
    packageVersion: 'b6.1.1',
    packageSize: 47_710_208,
    platform: 'darwin-arm64',
    license: 'GPLv3',
    sourceUrl: 'https://github.com/eugeneware/ffmpeg-static',
    installable: true,
    unsupportedReason: null,
    installing: false,
    ...patch
  }
}

/** 三个引擎：内置不可安装、FFmpeg 未安装、ImageMagick 已托管 */
function makeCatalog(): EngineCatalogEntry[] {
  return [
    makeEntry({
      id: 'native',
      displayName: '内置图片引擎',
      description: '内置图片转换',
      available: true,
      source: 'builtin',
      packageVersion: null,
      packageSize: null,
      platform: null,
      license: null,
      sourceUrl: null,
      installable: false,
      unsupportedReason: '内置引擎无需安装'
    }),
    makeEntry(),
    makeEntry({
      id: 'magick',
      displayName: 'ImageMagick',
      available: true,
      version: '7.1.2-37',
      source: 'managed',
      managedVersion: '7.1.2-37',
      installedBytes: 9_542_656,
      packageVersion: '7.1.2-37',
      packageSize: 9_541_632
    })
  ]
}

/** FFmpeg 已安装可用的目录，用于验证刷新后状态变化 */
function makeAvailableCatalog(): EngineCatalogEntry[] {
  return makeCatalog().map((entry) =>
    entry.id === 'ffmpeg'
      ? {
          ...entry,
          available: true,
          version: 'b6.1.1',
          source: 'managed' as const,
          installedBytes: 47_710_208
        }
      : entry
  )
}

/** 构造安装进度载荷，未指定字段取默认值 */
function makeProgress(
  patch: Partial<EngineInstallProgress> = {}
): EngineInstallProgress {
  return {
    engineId: 'ffmpeg',
    phase: 'downloading',
    receivedBytes: 0,
    totalBytes: 47_710_208,
    percent: 0,
    bytesPerSecond: null,
    etaSeconds: null,
    error: null,
    source: null,
    sourceLabel: null,
    attempt: 0,
    ...patch
  }
}

/** 模拟 preload 暴露的 convert 引擎 API */
function stubEngineApi(): void {
  vi.stubGlobal('window', {
    api: {
      convert: {
        engineCatalog: engineCatalogApi,
        installEngine: installEngineApi,
        cancelEngineInstall: cancelEngineInstallApi,
        uninstallEngine: uninstallEngineApi,
        openEngineSource: openEngineSourceApi,
        onEngineProgress: (
          callback: (progress: EngineInstallProgress) => void
        ) => {
          onEngineProgressCalls += 1
          progressListener = callback
          return () => {
            progressListener = null
          }
        }
      }
    }
  })
}

/** 推进 0ms 冲刷微任务，让加载与命令 Promise 落地 */
async function flush(): Promise<void> {
  await vi.advanceTimersByTimeAsync(0)
}

beforeEach(() => {
  vi.useFakeTimers()
  engineCatalogApi.mockReset()
  engineCatalogApi.mockImplementation(async () => makeCatalog())
  installEngineApi.mockReset()
  installEngineApi.mockResolvedValue(undefined)
  cancelEngineInstallApi.mockReset()
  cancelEngineInstallApi.mockResolvedValue(undefined)
  uninstallEngineApi.mockReset()
  uninstallEngineApi.mockResolvedValue(undefined)
  openEngineSourceApi.mockReset()
  openEngineSourceApi.mockResolvedValue(undefined)
  progressListener = null
  onEngineProgressCalls = 0
  resetEngineManagerForTests()
  stubEngineApi()
})

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('useEngineManager 加载与订阅', () => {
  it('首次调用加载引擎目录并结束 loading', async () => {
    const manager = useEngineManager()

    expect(manager.loading.value).toBe(true)
    await flush()

    expect(manager.loading.value).toBe(false)
    expect(manager.error.value).toBe('')
    expect(manager.catalog.value).toEqual(makeCatalog())
    expect(onEngineProgressCalls).toBe(1)
  })

  it('重复调用不重复加载与订阅', async () => {
    useEngineManager()
    await flush()

    useEngineManager()
    await flush()

    expect(engineCatalogApi).toHaveBeenCalledTimes(1)
    expect(onEngineProgressCalls).toBe(1)
  })

  it('加载失败写入后端文案并保持目录为空', async () => {
    engineCatalogApi.mockRejectedValue('引擎目录不可用')

    const manager = useEngineManager()
    await flush()

    expect(manager.error.value).toBe('引擎目录不可用')
    expect(manager.catalog.value).toBeNull()
  })
})

describe('useEngineManager 安装进度', () => {
  it('进度事件写入对应引擎的 progress', async () => {
    const manager = useEngineManager()
    await flush()

    progressListener?.(makeProgress({ phase: 'downloading', percent: 12.5 }))

    expect(manager.progress.value.ffmpeg).toMatchObject({
      phase: 'downloading',
      percent: 12.5
    })
  })

  it('done 阶段清除 busy 并按 0/1s/3s 三次刷新目录', async () => {
    engineCatalogApi
      .mockResolvedValueOnce(makeCatalog())
      .mockResolvedValue(makeAvailableCatalog())

    const manager = useEngineManager()
    await flush()

    await expect(manager.install('ffmpeg')).resolves.toBe(true)
    expect(manager.busy.value.ffmpeg).toBe(true)

    progressListener?.(makeProgress({ phase: 'downloading', percent: 60 }))
    expect(manager.busy.value.ffmpeg).toBe(true)

    progressListener?.(makeProgress({ phase: 'done', percent: 100 }))
    expect(manager.busy.value.ffmpeg).toBe(false)
    expect(engineCatalogApi).toHaveBeenCalledTimes(1)

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[0])
    expect(engineCatalogApi).toHaveBeenCalledTimes(2)

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[1])
    expect(engineCatalogApi).toHaveBeenCalledTimes(3)

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[2])
    expect(engineCatalogApi).toHaveBeenCalledTimes(4)
    expect(
      manager.catalog.value?.find((e) => e.id === 'ffmpeg')?.available
    ).toBe(true)
  })

  it('failed 阶段保留错误文案并按 0/1s/3s 三次刷新目录', async () => {
    const manager = useEngineManager()
    await flush()
    await manager.install('ffmpeg')

    progressListener?.(
      makeProgress({ phase: 'failed', percent: null, error: '安装包校验失败' })
    )

    expect(manager.error.value).toBe('安装包校验失败')
    expect(manager.busy.value.ffmpeg).toBe(false)

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[0])
    expect(engineCatalogApi).toHaveBeenCalledTimes(2)
    // 刷新成功不清除安装失败提示
    expect(manager.error.value).toBe('安装包校验失败')

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[1] + REFRESH_DELAYS[2])
    expect(engineCatalogApi).toHaveBeenCalledTimes(4)
  })

  it('failed 阶段没有错误文案时回退默认提示', async () => {
    const manager = useEngineManager()
    await flush()
    await manager.install('ffmpeg')

    progressListener?.(makeProgress({ phase: 'failed', error: null }))

    expect(manager.error.value).toBe('操作失败，请重试')
  })

  it('cancelled 阶段清除 busy 并按 0/1s/3s 三次刷新目录', async () => {
    const manager = useEngineManager()
    await flush()
    await manager.install('ffmpeg')

    progressListener?.(makeProgress({ phase: 'cancelled', percent: null }))
    expect(manager.busy.value.ffmpeg).toBe(false)

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[0])
    expect(engineCatalogApi).toHaveBeenCalledTimes(2)

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[1])
    expect(engineCatalogApi).toHaveBeenCalledTimes(3)

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[2])
    expect(engineCatalogApi).toHaveBeenCalledTimes(4)
  })

  it('刷新失败时保留旧目录并写入错误，后续刷新成功恢复', async () => {
    engineCatalogApi
      .mockResolvedValueOnce(makeCatalog())
      .mockRejectedValueOnce('引擎目录不可用')
      .mockResolvedValue(makeAvailableCatalog())

    const manager = useEngineManager()
    await flush()
    const before = manager.catalog.value

    progressListener?.(makeProgress({ phase: 'done', percent: 100 }))

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[0])
    expect(engineCatalogApi).toHaveBeenCalledTimes(2)
    expect(manager.catalog.value).toBe(before)
    expect(manager.error.value).toBe('引擎目录不可用')
    expect(manager.loading.value).toBe(false)

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[1])
    expect(engineCatalogApi).toHaveBeenCalledTimes(3)
    expect(
      manager.catalog.value?.find((e) => e.id === 'ffmpeg')?.available
    ).toBe(true)
    expect(manager.error.value).toBe('')
  })

  it('连续两次终态事件清理上一组定时器，刷新次数不叠加', async () => {
    const manager = useEngineManager()
    await flush()
    await manager.install('ffmpeg')

    progressListener?.(makeProgress({ phase: 'done', percent: 100 }))
    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[0])
    expect(engineCatalogApi).toHaveBeenCalledTimes(2)

    // 500ms 后再次收到终态：未执行的 1s/3s 刷新应被清掉
    await vi.advanceTimersByTimeAsync(500)
    progressListener?.(makeProgress({ phase: 'cancelled', percent: null }))
    expect(engineCatalogApi).toHaveBeenCalledTimes(2)

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[0])
    expect(engineCatalogApi).toHaveBeenCalledTimes(3)

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[1])
    expect(engineCatalogApi).toHaveBeenCalledTimes(4)

    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[2])
    expect(engineCatalogApi).toHaveBeenCalledTimes(5)

    // 没有残留定时器：继续推进不再产生请求
    await vi.advanceTimersByTimeAsync(10_000)
    expect(engineCatalogApi).toHaveBeenCalledTimes(5)
  })

  it('resetEngineManagerForTests 清空未执行的刷新定时器', async () => {
    useEngineManager()
    await flush()

    progressListener?.(makeProgress({ phase: 'done', percent: 100 }))
    await vi.advanceTimersByTimeAsync(REFRESH_DELAYS[0])
    expect(engineCatalogApi).toHaveBeenCalledTimes(2)

    resetEngineManagerForTests()

    await vi.advanceTimersByTimeAsync(10_000)
    expect(engineCatalogApi).toHaveBeenCalledTimes(2)
  })
})

describe('useEngineManager 目录刷新', () => {
  it('刷新延迟为 0/1s/3s', () => {
    expect(REFRESH_DELAYS).toEqual([0, 1000, 3000])
  })

  it('reload 期间保留旧目录，完成后替换为最新状态', async () => {
    const manager = useEngineManager()
    await flush()
    const before = manager.catalog.value

    engineCatalogApi.mockResolvedValueOnce(makeAvailableCatalog())

    const pending = manager.reload()
    expect(manager.loading.value).toBe(true)
    expect(manager.catalog.value).toBe(before)

    await pending
    expect(engineCatalogApi).toHaveBeenCalledTimes(2)
    expect(manager.loading.value).toBe(false)
    expect(manager.catalog.value).toEqual(makeAvailableCatalog())
  })
})

describe('useEngineManager 安装', () => {
  it('安装调用后端命令且不立即刷新目录', async () => {
    const manager = useEngineManager()
    await flush()

    await expect(manager.install('ffmpeg')).resolves.toBe(true)

    expect(installEngineApi).toHaveBeenCalledWith('ffmpeg')
    expect(manager.error.value).toBe('')
    expect(engineCatalogApi).toHaveBeenCalledTimes(1)
  })

  it('安装失败写入后端文案并复位 busy', async () => {
    const manager = useEngineManager()
    await flush()

    installEngineApi.mockRejectedValue('已有引擎正在安装')

    await expect(manager.install('ffmpeg')).resolves.toBe(false)

    expect(manager.error.value).toBe('已有引擎正在安装')
    expect(manager.busy.value.ffmpeg).toBe(false)
  })

  it('平台不支持时不调用后端并保留原因', async () => {
    const manager = useEngineManager()
    await flush()

    await expect(manager.install('native')).resolves.toBe(false)

    expect(installEngineApi).not.toHaveBeenCalled()
    expect(manager.error.value).toBe('内置引擎无需安装')
  })

  it('已有安装进行中时忽略其它引擎的安装', async () => {
    const manager = useEngineManager()
    await flush()

    const first = manager.install('ffmpeg')
    await expect(manager.install('magick')).resolves.toBe(false)
    await first

    expect(installEngineApi).toHaveBeenCalledTimes(1)
    expect(installEngineApi).toHaveBeenCalledWith('ffmpeg')
  })
})

describe('useEngineManager 取消与卸载', () => {
  it('取消安装调用后端命令', async () => {
    const manager = useEngineManager()
    await flush()

    await expect(manager.cancelInstall('ffmpeg')).resolves.toBe(true)

    expect(cancelEngineInstallApi).toHaveBeenCalledWith('ffmpeg')
    expect(manager.error.value).toBe('')
  })

  it('取消失败写入后端文案', async () => {
    const manager = useEngineManager()
    await flush()

    cancelEngineInstallApi.mockRejectedValue('没有进行中的安装')

    await expect(manager.cancelInstall('ffmpeg')).resolves.toBe(false)
    expect(manager.error.value).toBe('没有进行中的安装')
  })

  it('卸载成功后重新加载目录', async () => {
    const manager = useEngineManager()
    await flush()

    await expect(manager.uninstall('magick')).resolves.toBe(true)

    expect(uninstallEngineApi).toHaveBeenCalledWith('magick')
    expect(engineCatalogApi).toHaveBeenCalledTimes(2)
    expect(manager.loading.value).toBe(false)
  })

  it('卸载失败写入后端文案且不刷新目录', async () => {
    const manager = useEngineManager()
    await flush()

    uninstallEngineApi.mockRejectedValue('有转换任务正在使用该引擎，请稍后再试')

    await expect(manager.uninstall('magick')).resolves.toBe(false)

    expect(manager.error.value).toBe('有转换任务正在使用该引擎，请稍后再试')
    expect(engineCatalogApi).toHaveBeenCalledTimes(1)
  })
})

describe('useEngineManager 官方页面', () => {
  it('打开官方页面调用后端命令且不产生错误', async () => {
    const manager = useEngineManager()
    await flush()

    await expect(manager.openSource('ffmpeg')).resolves.toBe(true)

    expect(openEngineSourceApi).toHaveBeenCalledWith('ffmpeg')
    expect(manager.error.value).toBe('')
  })

  it('打开官方页面失败写入后端文案', async () => {
    const manager = useEngineManager()
    await flush()

    openEngineSourceApi.mockRejectedValue('该引擎没有可用的官方页面')

    await expect(manager.openSource('ffmpeg')).resolves.toBe(false)

    expect(manager.error.value).toBe('该引擎没有可用的官方页面')
  })
})
