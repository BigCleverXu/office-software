import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type {
  ConvertJob,
  ConvertProgress,
  ConvertSettings,
  ConvertState,
  ConvertTargetCheck
} from '../../../src/shared/convert'
import {
  resetConvertStateForTests,
  useConvert
} from '../../../src/renderer/src/composables/useConvert'

/** 模拟的加载调用，用例内按需覆写返回值 */
const getState = vi.fn<() => Promise<ConvertState>>()

/** 模拟的引擎探测调用 */
const detectEnginesApi = vi.fn<() => Promise<ConvertState>>()

/** 模拟的文件选择器调用 */
const pickFilesApi = vi.fn<() => Promise<string[]>>()

/** 模拟的输出目录选择调用 */
const pickOutputDirApi = vi.fn<() => Promise<string | null>>()

/** 模拟的入队调用，用例内按需覆写返回值 */
const enqueueApi =
  vi.fn<(paths: string[], targetFormat: string) => Promise<ConvertJob>>()

/** 模拟的取消调用 */
const cancelItemApi = vi.fn<(jobId: string, itemId: string) => Promise<void>>()

/** 模拟的清理调用 */
const clearFinishedApi = vi.fn<() => Promise<ConvertState>>()

/** 模拟的打开 / 定位调用 */
const openOutputApi = vi.fn<(path: string) => Promise<void>>()
const revealOutputApi = vi.fn<(path: string) => Promise<void>>()

/** 模拟的设置保存调用，用例内按需覆写返回值 */
const updateSettingsApi =
  vi.fn<(patch: Partial<ConvertSettings>) => Promise<ConvertSettings>>()

/** 模拟的目标格式检查调用，用例内按需覆写返回值 */
const checkTargetsApi =
  vi.fn<(paths: string[]) => Promise<ConvertTargetCheck[]>>()

/** 捕获 composable 注册的事件回调，供用例主动推送事件 */
let stateListener: ((state: ConvertState) => void) | null = null
let progressListener: ((progress: ConvertProgress) => void) | null = null

/** 订阅次数，用于验证模块级只订阅一次 */
let onChangedCalls = 0

/** 基础任务状态 */
function makeState(): ConvertState {
  return {
    engines: [
      {
        id: 'native',
        displayName: '内置图片引擎',
        available: true,
        version: null,
        reason: null
      }
    ],
    formats: [
      {
        id: 'jpg',
        displayName: 'JPG',
        category: 'image',
        extensions: ['jpg', 'jpeg'],
        writable: true,
        engineIds: ['native']
      }
    ],
    settings: {
      outputMode: 'source',
      outputDir: null,
      imageQuality: 90,
      downloadSource: 'auto'
    },
    jobs: [
      {
        id: 'job-1',
        targetFormat: 'jpg',
        createdAt: 1700000000000,
        items: [
          {
            id: 'item-a',
            sourcePath: '/tmp/a.png',
            sourceName: 'a.png',
            fromFormat: 'png',
            status: 'running',
            progress: 0.1,
            outputPath: null,
            error: null
          },
          {
            id: 'item-b',
            sourcePath: '/tmp/b.png',
            sourceName: 'b.png',
            fromFormat: 'png',
            status: 'queued',
            progress: 0,
            outputPath: null,
            error: null
          }
        ]
      }
    ]
  }
}

/** 模拟 preload 暴露的 convert API */
function stubConvertApi(): void {
  vi.stubGlobal('window', {
    api: {
      convert: {
        getState,
        detectEngines: detectEnginesApi,
        pickFiles: pickFilesApi,
        pickOutputDir: pickOutputDirApi,
        enqueue: enqueueApi,
        cancelItem: cancelItemApi,
        clearFinished: clearFinishedApi,
        openOutput: openOutputApi,
        revealOutput: revealOutputApi,
        updateSettings: updateSettingsApi,
        checkTargets: checkTargetsApi,
        onChanged: (callback: (state: ConvertState) => void) => {
          onChangedCalls += 1
          stateListener = callback
          return () => {
            stateListener = null
          }
        },
        onProgress: (callback: (progress: ConvertProgress) => void) => {
          progressListener = callback
          return () => {
            progressListener = null
          }
        }
      }
    }
  })
}

beforeEach(() => {
  getState.mockReset()
  getState.mockImplementation(async () => makeState())
  detectEnginesApi.mockReset()
  detectEnginesApi.mockImplementation(async () => makeState())
  pickFilesApi.mockReset()
  pickFilesApi.mockResolvedValue([])
  pickOutputDirApi.mockReset()
  pickOutputDirApi.mockResolvedValue(null)
  enqueueApi.mockReset()
  cancelItemApi.mockReset()
  cancelItemApi.mockResolvedValue(undefined)
  clearFinishedApi.mockReset()
  clearFinishedApi.mockImplementation(async () => makeState())
  openOutputApi.mockReset()
  openOutputApi.mockResolvedValue(undefined)
  revealOutputApi.mockReset()
  revealOutputApi.mockResolvedValue(undefined)
  updateSettingsApi.mockReset()
  checkTargetsApi.mockReset()
  checkTargetsApi.mockResolvedValue([])
  stateListener = null
  progressListener = null
  onChangedCalls = 0
  resetConvertStateForTests()
  stubConvertApi()
})

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('useConvert 加载与订阅', () => {
  it('首次调用加载状态并结束 loading', async () => {
    const { state, loading, error } = useConvert()

    expect(loading.value).toBe(true)
    await vi.waitFor(() => expect(loading.value).toBe(false))

    expect(getState).toHaveBeenCalledTimes(1)
    expect(error.value).toBe('')
    expect(state.value).toEqual(makeState())
  })

  it('重复调用不重复加载与订阅', async () => {
    const first = useConvert()
    await vi.waitFor(() => expect(first.loading.value).toBe(false))

    useConvert()
    await Promise.resolve()

    expect(getState).toHaveBeenCalledTimes(1)
    expect(onChangedCalls).toBe(1)
  })

  it('收到状态事件时整体替换 state', async () => {
    const { state, loading } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    const next = makeState()
    next.jobs = []
    next.settings = {
      outputMode: 'custom',
      outputDir: '/out',
      imageQuality: 80,
      downloadSource: 'mirror'
    }
    stateListener?.(next)

    expect(state.value).toEqual(next)
  })
})

describe('useConvert 进度事件', () => {
  it('只更新对应 item 的进度，其它 item 引用不变', async () => {
    const { state, loading } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    const beforeJob = state.value?.jobs[0]
    const untouched = beforeJob?.items[1]

    progressListener?.({ jobId: 'job-1', itemId: 'item-a', progress: 0.5 })

    const afterJob = state.value?.jobs[0]
    expect(afterJob?.items[0]?.progress).toBe(0.5)
    expect(afterJob?.items[1]).toBe(untouched)
    expect(afterJob?.items[1]?.progress).toBe(0)
    expect(afterJob?.targetFormat).toBe('jpg')
    expect(afterJob?.items[0]?.status).toBe('running')
  })

  it('未知任务或条目的进度事件被忽略', async () => {
    const { state, loading } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))
    const before = state.value

    progressListener?.({
      jobId: 'missing-job',
      itemId: 'item-a',
      progress: 0.9
    })
    progressListener?.({
      jobId: 'job-1',
      itemId: 'missing-item',
      progress: 0.9
    })

    expect(state.value).toBe(before)
  })
})

describe('useConvert enqueue', () => {
  it('成功时返回任务并复位 busy', async () => {
    const { loading, enqueue, busy, error } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    const job: ConvertJob = {
      id: 'job-2',
      targetFormat: 'jpg',
      createdAt: 1700000001000,
      items: []
    }
    enqueueApi.mockResolvedValue(job)

    const task = enqueue(['/tmp/a.png'], 'jpg')
    expect(busy.value).toBe(true)
    await expect(task).resolves.toEqual(job)

    expect(enqueueApi).toHaveBeenCalledWith(['/tmp/a.png'], 'jpg')
    expect(busy.value).toBe(false)
    expect(error.value).toBe('')
  })

  it('失败时设置后端文案并返回 null', async () => {
    const { loading, enqueue, busy, error } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    enqueueApi.mockRejectedValue(
      new Error('暂不支持 png → docx，请更换目标格式')
    )

    await expect(enqueue(['/tmp/a.png'], 'docx')).resolves.toBeNull()

    expect(error.value).toBe('暂不支持 png → docx，请更换目标格式')
    expect(busy.value).toBe(false)
  })

  it('后端直接以字符串抛错时仍透传', async () => {
    const { loading, enqueue, error } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    enqueueApi.mockRejectedValue('文件不存在')

    await expect(enqueue(['/tmp/missing.png'], 'jpg')).resolves.toBeNull()

    expect(error.value).toBe('文件不存在')
  })
})

describe('useConvert pickOutputDir', () => {
  it('成功时返回目录路径且不置错误', async () => {
    const { loading, pickOutputDir, error } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    pickOutputDirApi.mockResolvedValue('/tmp/输出')

    await expect(pickOutputDir()).resolves.toBe('/tmp/输出')
    expect(pickOutputDirApi).toHaveBeenCalledTimes(1)
    expect(error.value).toBe('')
  })

  it('用户取消时返回 null 且不置错误', async () => {
    const { loading, pickOutputDir, error } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    pickOutputDirApi.mockResolvedValue(null)

    await expect(pickOutputDir()).resolves.toBeNull()
    expect(error.value).toBe('')
  })

  it('失败时设置文案并返回 null', async () => {
    const { loading, pickOutputDir, error } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    pickOutputDirApi.mockRejectedValue('无法访问该目录')

    await expect(pickOutputDir()).resolves.toBeNull()
    expect(error.value).toBe('无法访问该目录')
  })
})

describe('useConvert updateSettings', () => {
  it('透传 patch 并更新 state.settings', async () => {
    const { state, loading, updateSettings, busy } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    const next: ConvertSettings = {
      outputMode: 'custom',
      outputDir: '/out',
      imageQuality: 80,
      downloadSource: 'auto'
    }
    updateSettingsApi.mockResolvedValue(next)

    const task = updateSettings({ outputMode: 'custom' })
    expect(busy.value).toBe(true)
    await expect(task).resolves.toEqual(next)

    expect(updateSettingsApi).toHaveBeenCalledWith({ outputMode: 'custom' })
    expect(state.value?.settings).toEqual(next)
    expect(busy.value).toBe(false)
  })
})

describe('useConvert checkTargets', () => {
  it('成功时返回检查结果并清空 error', async () => {
    const { loading, checkTargets, error } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    const checks: ConvertTargetCheck[] = [
      { formatId: 'jpg', supported: true, reason: null },
      { formatId: 'pdf', supported: false, reason: '需安装 LibreOffice' }
    ]
    checkTargetsApi.mockResolvedValue(checks)

    await expect(checkTargets(['/tmp/a.png'])).resolves.toEqual(checks)
    expect(checkTargetsApi).toHaveBeenCalledWith(['/tmp/a.png'])
    expect(error.value).toBe('')
  })

  it('入参复制后再传给后端', async () => {
    const { loading, checkTargets } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    const paths = ['/tmp/a.png']
    await checkTargets(paths)

    const passed = checkTargetsApi.mock.calls[0]?.[0]
    expect(passed).toEqual(['/tmp/a.png'])
    expect(passed).not.toBe(paths)
  })

  it('失败时设置后端文案并返回 null', async () => {
    const { loading, checkTargets, error } = useConvert()
    await vi.waitFor(() => expect(loading.value).toBe(false))

    checkTargetsApi.mockRejectedValue('无法识别格式')

    await expect(checkTargets(['/tmp/x.unknown'])).resolves.toBeNull()
    expect(error.value).toBe('无法识别格式')
  })
})
