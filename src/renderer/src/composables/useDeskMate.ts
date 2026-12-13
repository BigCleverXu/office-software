import { ref } from 'vue'
import type { Ref } from 'vue'
import type {
  DeskMateMetrics,
  DeskMateQuality,
  DeskMateSource,
  DeskMateSources,
  DeskMateState
} from '@shared/deskmate'

/** 加载状态失败时的兜底提示 */
const LOAD_ERROR = '加载第二屏状态失败，请重试'
/** 枚举采集来源失败时的兜底提示 */
const SOURCES_ERROR = '枚举采集来源失败，请重试'
/** 生成预览图失败时的兜底提示 */
const PREVIEW_ERROR = '生成画面预览失败，请重试'
/** 写操作失败时的兜底提示 */
const ACTION_ERROR = '操作失败，请重试'
/** 预览图默认最大宽度（像素），与 Rust 端默认值一致 */
const DEFAULT_PREVIEW_WIDTH = 640

/** 打开哪一类系统权限设置 */
type DeskMatePermissionKind = 'screen' | 'localNetwork'

// 模块级共享状态：多个组件调用时只加载与订阅一次
const state = ref<DeskMateState | null>(null)
const sources = ref<DeskMateSources | null>(null)
const loading = ref(false)
const error = ref('')
const busy = ref<string | null>(null)

let started = false
let loadingPromise: Promise<void> | null = null
let unsubscribers: Array<() => void> = []

/** 取异常里的中文文案：优先用后端返回的字符串（经 bridge 转为 Error.message） */
function messageFromError(cause: unknown, fallback: string): string {
  if (typeof cause === 'string' && cause.trim() !== '') {
    return cause
  }
  if (cause instanceof Error && cause.message.trim() !== '') {
    return cause.message
  }
  return fallback
}

/** 合并实时指标：其余字段保持不变；状态未就绪时忽略 */
function applyMetrics(metrics: DeskMateMetrics): void {
  const current = state.value
  if (!current) {
    return
  }
  state.value = { ...current, metrics }
}

/** 订阅主进程广播的状态与指标事件，模块级只订阅一次 */
function subscribe(): void {
  unsubscribers = [
    window.api.deskmate.onStateChanged((next) => {
      state.value = next
    }),
    window.api.deskmate.onMetrics((metrics) => {
      applyMetrics(metrics)
    })
  ]
}

/** 首次调用时拉取状态并订阅变更，之后的调用复用同一 Promise */
function load(): Promise<void> {
  if (loadingPromise) return loadingPromise
  if (!started) {
    started = true
    subscribe()
  }
  loadingPromise = (async () => {
    loading.value = true
    error.value = ''
    try {
      state.value = await window.api.deskmate.getState()
    } catch (cause) {
      error.value = messageFromError(cause, LOAD_ERROR)
    } finally {
      loading.value = false
    }
  })()
  return loadingPromise
}

/** 执行一条返回状态的命令：成功后替换 state，失败保留旧状态与后端文案 */
async function runCommand(
  action: string,
  command: () => Promise<DeskMateState>
): Promise<boolean> {
  busy.value = action
  error.value = ''
  try {
    state.value = await command()
    return true
  } catch (cause) {
    error.value = messageFromError(cause, ACTION_ERROR)
    return false
  } finally {
    busy.value = null
  }
}

interface UseDeskMate {
  /** 第二屏模块整体状态，加载完成前为 null */
  state: Ref<DeskMateState | null>
  /** 最近一次枚举到的采集来源 */
  sources: Ref<DeskMateSources | null>
  /** 是否正在加载状态或枚举来源 */
  loading: Ref<boolean>
  /** 最近一次失败的中文提示 */
  error: Ref<string>
  /** 正在进行的写操作名，空闲为 null */
  busy: Ref<string | null>
  /** 重新拉取状态；失败时设置 error */
  refreshState: () => Promise<void>
  /** 预检权限并分配端口，成功返回 true */
  openServer: () => Promise<boolean>
  /** 开始投屏，成功返回 true */
  startCasting: (
    source: DeskMateSource,
    quality?: DeskMateQuality
  ) => Promise<boolean>
  /** 停止投屏但保留服务与配对，成功返回 true */
  stopCasting: () => Promise<boolean>
  /** 关闭服务并断开全部观看端，成功返回 true */
  closeServer: () => Promise<boolean>
  /** 切换画质档位，成功返回 true */
  changeQuality: (quality: DeskMateQuality) => Promise<boolean>
  /** 重新生成配对码与二维码，成功返回 true */
  refreshPairing: () => Promise<boolean>
  /** 断开指定观看端，成功返回 true */
  disconnectViewer: (id: string) => Promise<boolean>
  /** 移除已配对设备，成功返回 true */
  removePairedDevice: (id: string) => Promise<boolean>
  /** 枚举可采集的显示器与窗口；失败时设置 error */
  loadSources: () => Promise<void>
  /** 生成来源预览图，失败返回空串 */
  previewSource: (source: DeskMateSource, maxWidth?: number) => Promise<string>
  /** 打开系统权限设置，成功返回 true */
  openPermissionSettings: (kind: DeskMatePermissionKind) => Promise<boolean>
}

/**
 * 第二屏 composable：模块级共享 state / sources / loading / error / busy，
 * 首次调用即拉取状态并订阅状态与指标事件，订阅只建立一次。
 */
export function useDeskMate(): UseDeskMate {
  const refreshState = async (): Promise<void> => {
    loadingPromise = null
    await load()
  }

  const openServer = (): Promise<boolean> =>
    runCommand('prepare', () => window.api.deskmate.prepare())

  const startCasting = (
    source: DeskMateSource,
    quality?: DeskMateQuality
  ): Promise<boolean> =>
    runCommand('start', () => window.api.deskmate.start(source, quality))

  const stopCasting = (): Promise<boolean> =>
    runCommand('stop', () => window.api.deskmate.stop())

  const closeServer = (): Promise<boolean> =>
    runCommand('closeServer', () => window.api.deskmate.closeServer())

  const changeQuality = (quality: DeskMateQuality): Promise<boolean> =>
    runCommand('setQuality', () => window.api.deskmate.setQuality(quality))

  const refreshPairing = (): Promise<boolean> =>
    runCommand('refreshPairing', () => window.api.deskmate.refreshPairing())

  const disconnectViewer = (id: string): Promise<boolean> =>
    runCommand('disconnectViewer', () =>
      window.api.deskmate.disconnectViewer(id)
    )

  const removePairedDevice = (id: string): Promise<boolean> =>
    runCommand('removePairedDevice', () =>
      window.api.deskmate.removePairedDevice(id)
    )

  const loadSources = async (): Promise<void> => {
    loading.value = true
    error.value = ''
    try {
      sources.value = await window.api.deskmate.listSources()
    } catch (cause) {
      error.value = messageFromError(cause, SOURCES_ERROR)
    } finally {
      loading.value = false
    }
  }

  const previewSource = async (
    source: DeskMateSource,
    maxWidth: number = DEFAULT_PREVIEW_WIDTH
  ): Promise<string> => {
    error.value = ''
    try {
      return await window.api.deskmate.previewSource(source, maxWidth)
    } catch (cause) {
      error.value = messageFromError(cause, PREVIEW_ERROR)
      return ''
    }
  }

  const openPermissionSettings = async (
    kind: DeskMatePermissionKind
  ): Promise<boolean> => {
    busy.value = 'openPermissionSettings'
    error.value = ''
    try {
      await window.api.deskmate.openPermissionSettings(kind)
      return true
    } catch (cause) {
      error.value = messageFromError(cause, ACTION_ERROR)
      return false
    } finally {
      busy.value = null
    }
  }

  void load()

  return {
    state,
    sources,
    loading,
    error,
    busy,
    refreshState,
    openServer,
    startCasting,
    stopCasting,
    closeServer,
    changeQuality,
    refreshPairing,
    disconnectViewer,
    removePairedDevice,
    loadSources,
    previewSource,
    openPermissionSettings
  }
}

/** 仅测试使用：清空模块级共享状态、首次加载标记与事件订阅 */
export function __resetDeskMateForTests(): void {
  for (const unsubscribe of unsubscribers) {
    unsubscribe()
  }
  unsubscribers = []
  state.value = null
  sources.value = null
  loading.value = false
  error.value = ''
  busy.value = null
  started = false
  loadingPromise = null
}
