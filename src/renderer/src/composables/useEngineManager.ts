import { ref } from 'vue'
import type { Ref } from 'vue'
import type { EngineCatalogEntry, EngineInstallProgress } from '@shared/convert'

/** 操作失败时的兜底提示 */
const ACTION_ERROR = '操作失败，请重试'
/** 安装终态后逐次刷新目录的延迟（毫秒）：兼顾后端探测与首次启动较慢的引擎 */
export const REFRESH_DELAYS = [0, 1000, 3000] as const

// 模块级共享状态：设置分区与转换面板调用时共用同一份目录与进度
const catalog = ref<EngineCatalogEntry[] | null>(null)
const loading = ref(false)
const error = ref('')
const progress = ref<Record<string, EngineInstallProgress | null>>({})
const busy = ref<Record<string, boolean>>({})

let started = false
let loadingPromise: Promise<void> | null = null
/** 未执行的刷新定时器，新的终态事件或测试重置时清空 */
let reloadTimers: ReturnType<typeof setTimeout>[] = []
/** 上一次目录加载是否失败，用于仅在失败后成功时清除错误 */
let catalogFailed = false

/** 取异常里的中文文案：优先用后端返回的字符串 */
function messageFromError(cause: unknown): string {
  if (typeof cause === 'string' && cause.trim() !== '') {
    return cause
  }
  if (cause instanceof Error && cause.message.trim() !== '') {
    return cause.message
  }
  return ACTION_ERROR
}

/** 是否有安装任务进行中：本地忙碌标记或后端目录标记 */
function isInstallingSomewhere(): boolean {
  if (Object.values(busy.value).some(Boolean)) {
    return true
  }
  return (catalog.value ?? []).some((entry) => entry.installing)
}

/** 清空尚未执行的刷新定时器，避免多次终态事件叠加 */
function clearReloadTimers(): void {
  for (const timer of reloadTimers) {
    clearTimeout(timer)
  }
  reloadTimers = []
}

/** 安装终态后按固定节奏多次重载目录，等后端重新探测完成 */
function scheduleReload(): void {
  clearReloadTimers()
  reloadTimers = REFRESH_DELAYS.map((delay) =>
    setTimeout(() => {
      void reload()
    }, delay)
  )
}

/** 就地写入进度；结束阶段清理忙碌标记并按需刷新目录 */
function applyProgress(next: EngineInstallProgress): void {
  progress.value = { ...progress.value, [next.engineId]: next }
  if (
    next.phase !== 'done' &&
    next.phase !== 'failed' &&
    next.phase !== 'cancelled'
  ) {
    return
  }
  busy.value = { ...busy.value, [next.engineId]: false }
  if (next.phase === 'failed') {
    error.value = messageFromError(next.error)
  }
  scheduleReload()
}

/** 订阅安装进度，模块级只订阅一次 */
function subscribe(): void {
  window.api.convert.onEngineProgress((next) => {
    applyProgress(next)
  })
}

/** 首次调用时拉取引擎目录并订阅进度，之后的调用复用同一 Promise */
function load(): Promise<void> {
  if (loadingPromise) return loadingPromise
  if (!started) {
    started = true
    subscribe()
  }
  loadingPromise = (async () => {
    loading.value = true
    try {
      // 只在成功时覆盖 catalog：刷新失败保留旧数据，避免界面闪烁
      catalog.value = await window.api.convert.engineCatalog()
      // 仅清除上一次目录加载失败留下的提示，保留安装失败等其它错误
      if (catalogFailed) {
        catalogFailed = false
        error.value = ''
      }
    } catch (cause) {
      catalogFailed = true
      error.value = messageFromError(cause)
    } finally {
      loading.value = false
    }
  })()
  return loadingPromise
}

/** 重新拉取引擎目录；失败时设置 error */
async function reload(): Promise<void> {
  loadingPromise = null
  await load()
}

/** 安装引擎：校验平台支持与全局互斥，成功后等待进度事件再刷新 */
async function install(engineId: string): Promise<boolean> {
  if (busy.value[engineId]) {
    return false
  }
  const entry = (catalog.value ?? []).find((item) => item.id === engineId)
  if (entry && !entry.installable) {
    error.value = entry.unsupportedReason || ACTION_ERROR
    return false
  }
  if (isInstallingSomewhere()) {
    return false
  }
  error.value = ''
  busy.value = { ...busy.value, [engineId]: true }
  try {
    await window.api.convert.installEngine(engineId)
    return true
  } catch (cause) {
    busy.value = { ...busy.value, [engineId]: false }
    error.value = messageFromError(cause)
    return false
  }
}

/** 取消进行中的安装，失败时设置 error */
async function cancelInstall(engineId: string): Promise<boolean> {
  error.value = ''
  try {
    await window.api.convert.cancelEngineInstall(engineId)
    return true
  } catch (cause) {
    error.value = messageFromError(cause)
    return false
  }
}

/** 卸载应用内托管的引擎，成功后重新拉取目录 */
async function uninstall(engineId: string): Promise<boolean> {
  error.value = ''
  try {
    await window.api.convert.uninstallEngine(engineId)
    await reload()
    return true
  } catch (cause) {
    error.value = messageFromError(cause)
    return false
  }
}

/** 打开引擎官方页面，失败时设置 error */
async function openSource(engineId: string): Promise<boolean> {
  error.value = ''
  try {
    await window.api.convert.openEngineSource(engineId)
    return true
  } catch (cause) {
    error.value = messageFromError(cause)
    return false
  }
}

interface UseEngineManager {
  /** 引擎目录，加载完成前为 null */
  catalog: Ref<EngineCatalogEntry[] | null>
  /** 是否正在加载或刷新目录 */
  loading: Ref<boolean>
  /** 最近一次失败的中文提示 */
  error: Ref<string>
  /** 每个引擎最近一次的安装进度 */
  progress: Ref<Record<string, EngineInstallProgress | null>>
  /** 每个引擎是否有操作进行中 */
  busy: Ref<Record<string, boolean>>
  /** 重新拉取引擎目录 */
  reload: () => Promise<void>
  /** 安装指定引擎；平台不支持或已有安装进行中时忽略 */
  install: (engineId: string) => Promise<boolean>
  /** 取消进行中的安装 */
  cancelInstall: (engineId: string) => Promise<boolean>
  /** 卸载应用内托管的引擎 */
  uninstall: (engineId: string) => Promise<boolean>
  /** 在系统浏览器中打开引擎官方页面 */
  openSource: (engineId: string) => Promise<boolean>
}

/**
 * 转换引擎管理 composable：模块级共享目录 / 进度 / 忙碌状态，
 * 首次调用即拉取目录并订阅一次安装进度；安装终态后按 0/1s/3s 刷新目录，不轮询；
 * 组件卸载时不取消订阅。
 */
export function useEngineManager(): UseEngineManager {
  void load()

  return {
    catalog,
    loading,
    error,
    progress,
    busy,
    reload,
    install,
    cancelInstall,
    uninstall,
    openSource
  }
}

/** 仅测试使用：强制清空模块级共享状态、未执行的刷新定时器与订阅标记 */
export function resetEngineManagerForTests(): void {
  clearReloadTimers()
  catalog.value = null
  loading.value = false
  error.value = ''
  progress.value = {}
  busy.value = {}
  started = false
  loadingPromise = null
  catalogFailed = false
}
