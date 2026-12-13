import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type {
  DeskMateMetrics,
  DeskMateQuality,
  DeskMateSource,
  DeskMateSources,
  DeskMateState
} from '../../../src/shared/deskmate'
import {
  __resetDeskMateForTests,
  useDeskMate
} from '../../../src/renderer/src/composables/useDeskMate'

/** 模拟的加载调用，用例内按需覆写返回值 */
const getStateApi = vi.fn<() => Promise<DeskMateState>>()

/** 模拟的来源枚举调用 */
const listSourcesApi = vi.fn<() => Promise<DeskMateSources>>()

/** 模拟的预览图生成调用 */
const previewSourceApi =
  vi.fn<(source: DeskMateSource, maxWidth?: number) => Promise<string>>()

/** 模拟的写操作命令 */
const prepareApi = vi.fn<() => Promise<DeskMateState>>()
const startApi = vi.fn<
  (source: DeskMateSource, quality?: DeskMateQuality) => Promise<DeskMateState>
>()
const stopApi = vi.fn<() => Promise<DeskMateState>>()
const closeServerApi = vi.fn<() => Promise<DeskMateState>>()
const setQualityApi =
  vi.fn<(quality: DeskMateQuality) => Promise<DeskMateState>>()
const refreshPairingApi = vi.fn<() => Promise<DeskMateState>>()
const disconnectViewerApi = vi.fn<(id: string) => Promise<DeskMateState>>()
const removePairedDeviceApi = vi.fn<(id: string) => Promise<DeskMateState>>()
const openPermissionSettingsApi =
  vi.fn<(kind: 'screen' | 'localNetwork') => Promise<void>>()

/** 捕获 composable 注册的事件回调，供用例主动推送事件 */
let stateListener: ((next: DeskMateState) => void) | null = null
let metricsListener: ((metrics: DeskMateMetrics) => void) | null = null

/** 订阅次数，用于验证模块级只订阅一次 */
let onStateChangedCalls = 0
let onMetricsCalls = 0

/** 构造后端状态，未指定字段取默认值 */
function makeState(patch: Partial<DeskMateState> = {}): DeskMateState {
  const defaults: DeskMateState = {
    server: 'listening',
    port: 47820,
    addresses: ['192.168.1.10'],
    primaryAddress: '192.168.1.10',
    pairingCode: '123456',
    pairingCodeExpiresAt: 1700000000000,
    qrDataUrl: 'data:image/png;base64,AAAA',
    source: {
      kind: 'monitor',
      id: 'display-1',
      label: '内建显示器',
      region: null
    },
    casting: false,
    paused: false,
    quality: 'auto',
    viewers: [],
    pairedDevices: [],
    metrics: null,
    screenPermission: 'granted',
    error: null,
    maxViewers: 4,
    supported: true,
    platform: 'darwin-arm64'
  }
  return { ...defaults, ...patch }
}

/** 待投屏的采集来源 */
const MONITOR_SOURCE: DeskMateSource = {
  kind: 'monitor',
  id: 'display-1',
  label: '内建显示器',
  region: null
}

/** 模拟桥接层暴露的 deskmate API */
function stubDeskMateApi(): void {
  vi.stubGlobal('window', {
    api: {
      deskmate: {
        getState: getStateApi,
        listSources: listSourcesApi,
        previewSource: previewSourceApi,
        prepare: prepareApi,
        start: startApi,
        stop: stopApi,
        closeServer: closeServerApi,
        setQuality: setQualityApi,
        refreshPairing: refreshPairingApi,
        disconnectViewer: disconnectViewerApi,
        removePairedDevice: removePairedDeviceApi,
        openPermissionSettings: openPermissionSettingsApi,
        onStateChanged: (callback: (next: DeskMateState) => void) => {
          onStateChangedCalls += 1
          stateListener = callback
          return () => {
            stateListener = null
          }
        },
        onMetrics: (callback: (metrics: DeskMateMetrics) => void) => {
          onMetricsCalls += 1
          metricsListener = callback
          return () => {
            metricsListener = null
          }
        }
      }
    }
  })
}

beforeEach(() => {
  getStateApi.mockReset()
  getStateApi.mockImplementation(async () => makeState())
  listSourcesApi.mockReset()
  listSourcesApi.mockImplementation(async () => ({ monitors: [], windows: [] }))
  previewSourceApi.mockReset()
  previewSourceApi.mockResolvedValue('data:image/png;base64,BBBB')
  prepareApi.mockReset()
  prepareApi.mockImplementation(async () => makeState())
  startApi.mockReset()
  startApi.mockImplementation(async () => makeState({ casting: true }))
  stopApi.mockReset()
  stopApi.mockImplementation(async () => makeState())
  closeServerApi.mockReset()
  closeServerApi.mockImplementation(async () =>
    makeState({ server: 'stopped', port: null, casting: false })
  )
  setQualityApi.mockReset()
  setQualityApi.mockImplementation(async (quality) =>
    makeState({ quality, casting: true })
  )
  refreshPairingApi.mockReset()
  refreshPairingApi.mockImplementation(async () =>
    makeState({ pairingCode: '654321' })
  )
  disconnectViewerApi.mockReset()
  disconnectViewerApi.mockImplementation(async () => makeState())
  removePairedDeviceApi.mockReset()
  removePairedDeviceApi.mockImplementation(async () => makeState())
  openPermissionSettingsApi.mockReset()
  openPermissionSettingsApi.mockResolvedValue(undefined)
  stateListener = null
  metricsListener = null
  onStateChangedCalls = 0
  onMetricsCalls = 0
  __resetDeskMateForTests()
  stubDeskMateApi()
})

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('useDeskMate 加载与订阅', () => {
  it('首次 refreshState 拉取状态并填充 state', async () => {
    const desk = useDeskMate()
    expect(desk.loading.value).toBe(true)

    await desk.refreshState()

    expect(getStateApi).toHaveBeenCalledTimes(2)
    expect(desk.loading.value).toBe(false)
    expect(desk.error.value).toBe('')
    expect(desk.state.value).toEqual(makeState())
  })

  it('重复调用不重复订阅', async () => {
    const first = useDeskMate()
    await vi.waitFor(() => expect(first.loading.value).toBe(false))

    useDeskMate()
    await Promise.resolve()

    expect(getStateApi).toHaveBeenCalledTimes(1)
    expect(onStateChangedCalls).toBe(1)
    expect(onMetricsCalls).toBe(1)
  })

  it('订阅 deskmate:state-changed 后事件整体替换 state', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))

    const next = makeState({ casting: true, quality: 'high', port: 47825 })
    stateListener?.(next)

    expect(desk.state.value).toEqual(next)
  })

  it('deskmate:metrics 事件只更新 metrics', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))
    const before = desk.state.value

    const metrics: DeskMateMetrics = {
      fps: 24,
      bitrate: 2_500_000,
      encodeMs: 8.2,
      viewers: 1,
      latencyMs: 62,
      droppedFrames: 3
    }
    metricsListener?.(metrics)

    expect(desk.state.value?.metrics).toEqual(metrics)
    expect(desk.state.value?.server).toBe(before?.server)
    expect(desk.state.value?.quality).toBe(before?.quality)
    expect(desk.state.value?.viewers).toBe(before?.viewers)
  })

  it('state 为 null 时收到 metrics 事件不报错', () => {
    // 让首次加载悬置：订阅已建立但状态尚未返回
    getStateApi.mockImplementation(() => new Promise<DeskMateState>(() => {}))
    const desk = useDeskMate()

    expect(desk.state.value).toBeNull()
    expect(() =>
      metricsListener?.({
        fps: 30,
        bitrate: 5_000_000,
        encodeMs: 4,
        viewers: 0,
        latencyMs: null,
        droppedFrames: 0
      })
    ).not.toThrow()
    expect(desk.state.value).toBeNull()
  })
})

describe('useDeskMate 写操作', () => {
  it('openServer 成功替换 state 并返回 true', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))

    const next = makeState({ server: 'starting', port: 47821 })
    prepareApi.mockResolvedValue(next)

    await expect(desk.openServer()).resolves.toBe(true)

    expect(prepareApi).toHaveBeenCalledTimes(1)
    expect(desk.state.value).toEqual(next)
    expect(desk.error.value).toBe('')
  })

  it('openServer 失败保留后端中文错误文案与旧状态', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))
    const before = desk.state.value

    prepareApi.mockRejectedValue(
      new Error('未获得屏幕录制权限，请在系统设置中授权')
    )

    await expect(desk.openServer()).resolves.toBe(false)

    expect(desk.error.value).toBe(
      '未获得屏幕录制权限，请在系统设置中授权'
    )
    expect(desk.state.value).toBe(before)
  })

  it('startCasting 透传 source 与 quality', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))

    await expect(desk.startCasting(MONITOR_SOURCE, 'balanced')).resolves.toBe(
      true
    )

    expect(startApi).toHaveBeenCalledWith(MONITOR_SOURCE, 'balanced')
    expect(desk.state.value?.casting).toBe(true)
  })

  it('startCasting 不传 quality 时由后端使用默认档位', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))

    await desk.startCasting(MONITOR_SOURCE)

    expect(startApi).toHaveBeenCalledWith(MONITOR_SOURCE, undefined)
  })

  it('busy 在操作期间为操作名、结束后为 null', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))

    let resolvePrepare!: (next: DeskMateState) => void
    prepareApi.mockImplementation(
      () =>
        new Promise<DeskMateState>((resolve) => {
          resolvePrepare = resolve
        })
    )

    const task = desk.openServer()
    expect(desk.busy.value).toBe('prepare')

    resolvePrepare(makeState({ server: 'starting' }))
    await expect(task).resolves.toBe(true)

    expect(desk.busy.value).toBeNull()
  })

  it('disconnectViewer 透传 id 并在失败时写入文案', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))

    await expect(desk.disconnectViewer('viewer-1')).resolves.toBe(true)
    expect(disconnectViewerApi).toHaveBeenCalledWith('viewer-1')

    disconnectViewerApi.mockRejectedValue('观看端已断开')
    await expect(desk.disconnectViewer('viewer-2')).resolves.toBe(false)
    expect(desk.error.value).toBe('观看端已断开')
    expect(desk.busy.value).toBeNull()
  })

  it('openPermissionSettings 失败返回 false 并写入后端文案', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))

    openPermissionSettingsApi.mockRejectedValue('无法打开系统设置')

    await expect(desk.openPermissionSettings('screen')).resolves.toBe(false)

    expect(openPermissionSettingsApi).toHaveBeenCalledWith('screen')
    expect(desk.error.value).toBe('无法打开系统设置')
  })
})

describe('useDeskMate 来源与预览', () => {
  it('loadSources 成功填充 sources', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))

    const next: DeskMateSources = {
      monitors: [
        {
          id: 'display-1',
          name: '内建显示器',
          width: 1920,
          height: 1080,
          isPrimary: true,
          scaleFactor: 2
        }
      ],
      windows: []
    }
    listSourcesApi.mockResolvedValue(next)

    await desk.loadSources()

    expect(listSourcesApi).toHaveBeenCalledTimes(1)
    expect(desk.sources.value).toEqual(next)
    expect(desk.error.value).toBe('')
  })

  it('previewSource 默认按 640 宽度请求并返回 data URL', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))

    await expect(desk.previewSource(MONITOR_SOURCE)).resolves.toBe(
      'data:image/png;base64,BBBB'
    )
    expect(previewSourceApi).toHaveBeenCalledWith(MONITOR_SOURCE, 640)

    await expect(desk.previewSource(MONITOR_SOURCE, 320)).resolves.toBe(
      'data:image/png;base64,BBBB'
    )
    expect(previewSourceApi).toHaveBeenLastCalledWith(MONITOR_SOURCE, 320)
  })

  it('previewSource 失败返回空串并写入文案', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))

    previewSourceApi.mockRejectedValue('采集来源不可用')

    await expect(desk.previewSource(MONITOR_SOURCE)).resolves.toBe('')
    expect(desk.error.value).toBe('采集来源不可用')
  })
})

describe('useDeskMate 测试重置', () => {
  it('__resetDeskMateForTests 清空状态与订阅并可重新订阅', async () => {
    const desk = useDeskMate()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))
    expect(onStateChangedCalls).toBe(1)
    const firstListener = stateListener

    __resetDeskMateForTests()

    expect(desk.state.value).toBeNull()
    expect(desk.sources.value).toBeNull()
    expect(desk.error.value).toBe('')
    expect(desk.busy.value).toBeNull()
    expect(stateListener).toBeNull()

    await desk.refreshState()
    await vi.waitFor(() => expect(desk.loading.value).toBe(false))

    expect(onStateChangedCalls).toBe(2)
    expect(onMetricsCalls).toBe(2)
    expect(stateListener).not.toBe(firstListener)
    expect(desk.state.value).toEqual(makeState())
  })
})
