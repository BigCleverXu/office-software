import { reactive } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type {
  UpdateDownloadProgress,
  UpdateDownloadResult,
  UpdateDownloadSnapshot
} from '../../../src/shared/update'
import {
  resetUpdateDownloadStateForTests,
  useUpdateDownload
} from '../../../src/renderer/src/composables/useUpdateDownload'

/** 模拟的下载调用，用例内按需覆写返回值 */
const download = vi.fn<(asset: unknown) => Promise<UpdateDownloadResult>>()

/** 模拟的下载状态快照查询，用例内按需覆写返回值 */
const getDownloadState = vi.fn<() => Promise<UpdateDownloadSnapshot>>()

/** 捕获 composable 注册的进度回调，供用例主动推送进度事件 */
let progressListener: ((progress: UpdateDownloadProgress) => void) | null = null

/** 模拟 preload 暴露的 update API */
function stubUpdateApi(): void {
  vi.stubGlobal('window', {
    api: {
      update: {
        download,
        getDownloadState,
        onDownloadProgress: (
          callback: (progress: UpdateDownloadProgress) => void
        ) => {
          progressListener = callback
          return () => {
            progressListener = null
          }
        },
        cancelDownload: async () => undefined,
        openDownloaded: async () => ({ status: 'opened' }),
        showInFolder: async () => undefined
      }
    }
  })
}

/** 当前系统对应的安装包 */
const ASSET = {
  name: 'app-setup.exe',
  size: 1024,
  downloadUrl:
    'https://github.com/BigCleverXu/office-software/releases/download/' +
    'v2.4.0/app-setup.exe'
}

beforeEach(() => {
  download.mockReset()
  getDownloadState.mockReset()
  progressListener = null
  getDownloadState.mockResolvedValue({ status: 'idle' })
  resetUpdateDownloadStateForTests()
  stubUpdateApi()
})

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('useUpdateDownload IPC 参数', () => {
  it('响应式资产转为纯对象后再传给 IPC', async () => {
    download.mockResolvedValue({ status: 'cancelled' })
    const asset = reactive({ ...ASSET, extra: 'ignored' })
    const { start } = useUpdateDownload()

    await start(asset)

    expect(download).toHaveBeenCalledTimes(1)
    const payload = download.mock.calls[0]?.[0]
    expect(payload).toEqual(ASSET)
    // 回归本次根因：Proxy 不能被结构化克隆
    expect(() => structuredClone(payload)).not.toThrow()
  })
})

describe('useUpdateDownload 失败展示', () => {
  it('透传主进程返回的原因与诊断详情', async () => {
    download.mockResolvedValue({
      status: 'failed',
      reason: 'http',
      detail: 'HTTP 404'
    })
    const { start, state, errorText, errorDetail } = useUpdateDownload()

    await start({ ...ASSET })

    expect(state.value).toEqual({
      status: 'failed',
      reason: 'http',
      detail: 'HTTP 404'
    })
    expect(errorText.value).toContain('下载服务器返回异常状态')
    expect(errorDetail.value).toBe('HTTP 404')
  })

  it('IPC 调用自身失败时保留异常信息', async () => {
    download.mockRejectedValue(new Error('An object could not be cloned.'))
    const { start, state, errorDetail } = useUpdateDownload()

    await start({ ...ASSET })

    expect(state.value).toMatchObject({
      status: 'failed',
      reason: 'unknown'
    })
    expect(errorDetail.value).toBe('An object could not be cloned.')
  })
})

describe('useUpdateDownload 从主进程快照恢复', () => {
  it('快照为 downloading 时恢复进度', async () => {
    const progress = {
      fileName: 'app-setup.exe',
      transferred: 512,
      total: 1024,
      percent: 50
    }
    getDownloadState.mockResolvedValue({
      status: 'downloading',
      asset: { ...ASSET },
      progress
    })
    const {
      sync,
      state,
      isDownloading,
      progress: currentProgress
    } = useUpdateDownload()

    await sync()

    expect(state.value).toEqual({ status: 'downloading', progress })
    expect(isDownloading.value).toBe(true)
    expect(currentProgress.value).toEqual(progress)
  })

  it('快照为 completed 且资产同名时恢复完成状态', async () => {
    getDownloadState.mockResolvedValue({
      status: 'completed',
      asset: { ...ASSET },
      fileName: 'app-setup.exe',
      filePath: '/downloads/app-setup.exe'
    })
    const { sync, state } = useUpdateDownload()

    await sync(ASSET)

    expect(state.value).toEqual({
      status: 'completed',
      fileName: 'app-setup.exe',
      filePath: '/downloads/app-setup.exe'
    })
  })

  it('快照为 completed 但资产名不同时保持 idle', async () => {
    getDownloadState.mockResolvedValue({
      status: 'completed',
      asset: { ...ASSET, name: 'other.exe' },
      fileName: 'other.exe',
      filePath: '/downloads/other.exe'
    })
    const { sync, state } = useUpdateDownload()

    await sync(ASSET)

    expect(state.value).toEqual({ status: 'idle' })
  })

  it('查询快照失败时不抛异常且保持已有状态', async () => {
    download.mockResolvedValue({
      status: 'failed',
      reason: 'http',
      detail: 'HTTP 404'
    })
    const { start, sync, state } = useUpdateDownload()
    await start({ ...ASSET })
    expect(state.value.status).toBe('failed')

    getDownloadState.mockRejectedValue(new Error('ipc broken'))

    await expect(sync(ASSET)).resolves.toBeUndefined()
    expect(state.value).toEqual({
      status: 'failed',
      reason: 'http',
      detail: 'HTTP 404'
    })
  })
})

describe('useUpdateDownload 下载状态机', () => {
  it('下载进行中保持 downloading 并接收进度事件', async () => {
    let resolveDownload!: (result: UpdateDownloadResult) => void
    download.mockReturnValue(
      new Promise<UpdateDownloadResult>((resolve) => {
        resolveDownload = resolve
      })
    )
    const { start, state, isDownloading, progress } = useUpdateDownload()

    const task = start({ ...ASSET })

    await vi.waitFor(() => expect(state.value.status).toBe('downloading'))
    expect(isDownloading.value).toBe(true)
    expect(progress.value?.percent).toBe(0)

    const next = {
      fileName: ASSET.name,
      transferred: 512,
      total: 1024,
      percent: 50
    }
    progressListener?.(next)

    expect(progress.value).toEqual(next)
    // 回归点：进度事件到达时不能因返回快照落入 failed
    expect(state.value.status).toBe('downloading')

    resolveDownload({
      status: 'completed',
      fileName: ASSET.name,
      filePath: '/tmp/app-setup.exe'
    })
    await task

    expect(state.value).toEqual({
      status: 'completed',
      fileName: 'app-setup.exe',
      filePath: '/tmp/app-setup.exe'
    })
  })

  it('busy 失败原因透传', async () => {
    download.mockResolvedValue({ status: 'failed', reason: 'busy' })
    const { start, state, errorText } = useUpdateDownload()

    await start({ ...ASSET })

    expect(state.value).toEqual({
      status: 'failed',
      reason: 'busy',
      detail: ''
    })
    expect(errorText.value).toContain('已有下载任务进行中')
  })
})
