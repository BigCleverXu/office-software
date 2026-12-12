import { ref } from 'vue'
import type { Ref } from 'vue'
import type {
  ConvertJob,
  ConvertProgress,
  ConvertSettings,
  ConvertState,
  ConvertTargetCheck
} from '@shared/convert'

/** 加载失败时的统一提示 */
const LOAD_ERROR = '加载转换状态失败，请重试'
/** 操作失败时的兜底提示 */
const ACTION_ERROR = '操作失败，请重试'

// 模块级共享状态：多个组件调用时只加载与订阅一次
const state = ref<ConvertState | null>(null)
const loading = ref(false)
const error = ref('')
const busy = ref(false)

let started = false
let loadingPromise: Promise<void> | null = null

/** 取异常里的中文文案：优先用后端返回的字符串（经 bridge 转为 Error.message） */
function messageFromError(cause: unknown): string {
  if (typeof cause === 'string' && cause.trim() !== '') {
    return cause
  }
  if (cause instanceof Error && cause.message.trim() !== '') {
    return cause.message
  }
  return ACTION_ERROR
}

/** 就地更新单项进度：只克隆命中的 job / item，其余引用保持不变 */
function applyProgress(progress: ConvertProgress): void {
  const current = state.value
  if (!current) {
    return
  }
  const jobIndex = current.jobs.findIndex((job) => job.id === progress.jobId)
  const job = current.jobs[jobIndex]
  if (!job) {
    return
  }
  const itemIndex = job.items.findIndex((item) => item.id === progress.itemId)
  const item = job.items[itemIndex]
  if (!item) {
    return
  }
  const items = [...job.items]
  items[itemIndex] = { ...item, progress: progress.progress }
  const jobs = [...current.jobs]
  jobs[jobIndex] = { ...job, items }
  state.value = { ...current, jobs }
}

/** 订阅主进程广播的状态与进度事件，模块级只订阅一次 */
function subscribe(): void {
  window.api.convert.onChanged((next) => {
    state.value = next
  })
  window.api.convert.onProgress((progress) => {
    applyProgress(progress)
  })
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
      state.value = await window.api.convert.getState()
    } catch {
      error.value = LOAD_ERROR
    } finally {
      loading.value = false
    }
  })()
  return loadingPromise
}

interface UseConvert {
  /** 转换模块整体状态，加载完成前为 null */
  state: Ref<ConvertState | null>
  /** 是否正在首次加载 */
  loading: Ref<boolean>
  /** 最近一次失败的中文提示 */
  error: Ref<string>
  /** 是否有写操作（入队 / 保存设置）进行中 */
  busy: Ref<boolean>
  /** 重新拉取状态；失败时设置 error */
  reload: () => Promise<void>
  /** 重新探测引擎，成功返回最新状态 */
  detectEngines: () => Promise<ConvertState | null>
  /** 系统文件选择器，取消或失败返回空数组 */
  pickFiles: () => Promise<string[]>
  /** 系统目录选择器，取消或失败返回 null */
  pickOutputDir: () => Promise<string | null>
  /** 入队并开始转换，成功返回任务，失败返回 null */
  enqueue: (paths: string[], targetFormat: string) => Promise<ConvertJob | null>
  /** 取消单项转换 */
  cancelItem: (jobId: string, itemId: string) => Promise<boolean>
  /** 清理已完成任务，成功返回最新状态 */
  clearFinished: () => Promise<ConvertState | null>
  /** 打开结果文件 */
  openOutput: (path: string) => Promise<boolean>
  /** 在文件管理器中定位结果文件 */
  revealOutput: (path: string) => Promise<boolean>
  /** 保存设置，成功返回最新设置 */
  updateSettings: (
    patch: Partial<ConvertSettings>
  ) => Promise<ConvertSettings | null>
  /** 检查目标格式对给定源文件的可转换性，失败返回 null */
  checkTargets: (paths: string[]) => Promise<ConvertTargetCheck[] | null>
}

/**
 * 转换模块 composable：模块级共享 state / loading / error / busy，
 * 首次调用即拉取状态并订阅变更与进度，组件卸载时不取消订阅。
 */
export function useConvert(): UseConvert {
  const reload = async (): Promise<void> => {
    loadingPromise = null
    await load()
  }

  const detectEngines = async (): Promise<ConvertState | null> => {
    error.value = ''
    try {
      const next = await window.api.convert.detectEngines()
      state.value = next
      return next
    } catch (cause) {
      error.value = messageFromError(cause)
      return null
    }
  }

  const pickFiles = async (): Promise<string[]> => {
    error.value = ''
    try {
      return await window.api.convert.pickFiles()
    } catch (cause) {
      error.value = messageFromError(cause)
      return []
    }
  }

  const pickOutputDir = async (): Promise<string | null> => {
    error.value = ''
    try {
      return await window.api.convert.pickOutputDir()
    } catch (cause) {
      error.value = messageFromError(cause)
      return null
    }
  }

  const enqueue = async (
    paths: string[],
    targetFormat: string
  ): Promise<ConvertJob | null> => {
    busy.value = true
    error.value = ''
    try {
      return await window.api.convert.enqueue([...paths], targetFormat)
    } catch (cause) {
      error.value = messageFromError(cause)
      return null
    } finally {
      busy.value = false
    }
  }

  const cancelItem = async (
    jobId: string,
    itemId: string
  ): Promise<boolean> => {
    error.value = ''
    try {
      await window.api.convert.cancelItem(jobId, itemId)
      return true
    } catch (cause) {
      error.value = messageFromError(cause)
      return false
    }
  }

  const clearFinished = async (): Promise<ConvertState | null> => {
    error.value = ''
    try {
      const next = await window.api.convert.clearFinished()
      state.value = next
      return next
    } catch (cause) {
      error.value = messageFromError(cause)
      return null
    }
  }

  const openOutput = async (path: string): Promise<boolean> => {
    error.value = ''
    try {
      await window.api.convert.openOutput(path)
      return true
    } catch (cause) {
      error.value = messageFromError(cause)
      return false
    }
  }

  const revealOutput = async (path: string): Promise<boolean> => {
    error.value = ''
    try {
      await window.api.convert.revealOutput(path)
      return true
    } catch (cause) {
      error.value = messageFromError(cause)
      return false
    }
  }

  const updateSettings = async (
    patch: Partial<ConvertSettings>
  ): Promise<ConvertSettings | null> => {
    busy.value = true
    error.value = ''
    try {
      const settings = await window.api.convert.updateSettings({ ...patch })
      if (state.value) {
        state.value = { ...state.value, settings }
      }
      return settings
    } catch (cause) {
      error.value = messageFromError(cause)
      return null
    } finally {
      busy.value = false
    }
  }

  const checkTargets = async (
    paths: string[]
  ): Promise<ConvertTargetCheck[] | null> => {
    error.value = ''
    try {
      return await window.api.convert.checkTargets([...paths])
    } catch (cause) {
      error.value = messageFromError(cause)
      return null
    }
  }

  void load()

  return {
    state,
    loading,
    error,
    busy,
    reload,
    detectEngines,
    pickFiles,
    pickOutputDir,
    enqueue,
    cancelItem,
    clearFinished,
    openOutput,
    revealOutput,
    updateSettings,
    checkTargets
  }
}

/** 仅测试使用：强制清空模块级共享状态与订阅标记 */
export function resetConvertStateForTests(): void {
  state.value = null
  loading.value = false
  error.value = ''
  busy.value = false
  started = false
  loadingPromise = null
}
