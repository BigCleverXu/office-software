import { ref } from 'vue'
import type { Ref } from 'vue'
import type { ShortcutStatus } from '@shared/shortcuts'

/** 设置快捷键失败时的兜底提示 */
const APPLY_ERROR = '快捷键设置失败，请重试'
/** 加载快捷键状态失败时的兜底提示 */
const LOAD_ERROR = '加载快捷键设置失败，请重试'
/** 开始录制失败时的兜底提示 */
const RECORD_ERROR = '开始录制快捷键失败，请重试'
/** 取消录制失败时的兜底提示 */
const CANCEL_ERROR = '取消录制失败，请重试'
/** 打开系统设置失败时的兜底提示 */
const OPEN_SETTINGS_ERROR =
  '打开系统设置失败，请手动前往「隐私与安全性 → 辅助功能」'
/** 重新检测权限失败时的兜底提示 */
const RECHECK_ERROR = '重新检测权限失败，请重试'

// 模块级共享状态：设置分区与快捷键录制入口共用同一份状态
const status = ref<ShortcutStatus | null>(null)
const loading = ref(false)
const applying = ref(false)
const error = ref('')
const checkingPermission = ref(false)

let started = false
let loadingPromise: Promise<void> | null = null

/** 取异常里的中文文案：优先用后端返回的 Error.message 或字符串 */
function messageFromError(cause: unknown, fallback: string): string {
  if (cause instanceof Error && cause.message.trim() !== '') {
    return cause.message
  }
  if (typeof cause === 'string' && cause.trim() !== '') {
    return cause
  }
  return fallback
}

/** 首次调用时拉取快捷键状态，之后的调用复用同一 Promise */
function load(): Promise<void> {
  if (loadingPromise) return loadingPromise
  if (!started) {
    started = true
  }
  loadingPromise = (async () => {
    loading.value = true
    try {
      status.value = await window.api.shortcuts.get()
    } catch (cause) {
      error.value = messageFromError(cause, LOAD_ERROR)
    } finally {
      loading.value = false
    }
  })()
  return loadingPromise
}

/** 执行一条返回状态的命令：成功写入 status，失败保留原 status 并写入错误 */
async function runStatusCommand(
  command: () => Promise<ShortcutStatus>
): Promise<boolean> {
  applying.value = true
  error.value = ''
  try {
    status.value = await command()
    return true
  } catch (cause) {
    // 后端失败时已回滚到旧快捷键，前端不改写 status
    error.value = messageFromError(cause, APPLY_ERROR)
    return false
  } finally {
    applying.value = false
  }
}

/** 应用新快捷键 */
function apply(accelerator: string): Promise<boolean> {
  return runStatusCommand(() => window.api.shortcuts.apply(accelerator))
}

/** 恢复默认快捷键 */
function reset(): Promise<boolean> {
  return runStatusCommand(() => window.api.shortcuts.reset())
}

/** 通知后端开始录制：录制期间后端会临时注销全局快捷键 */
async function beginRecording(): Promise<boolean> {
  error.value = ''
  try {
    await window.api.shortcuts.beginRecording()
    return true
  } catch (cause) {
    error.value = messageFromError(cause, RECORD_ERROR)
    return false
  }
}

/** 取消录制：后端重新注册原快捷键并返回最新状态 */
async function cancelRecording(): Promise<void> {
  error.value = ''
  try {
    status.value = await window.api.shortcuts.cancelRecording()
  } catch (cause) {
    error.value = messageFromError(cause, CANCEL_ERROR)
  }
}

/** 打开系统辅助功能设置页：不改变状态，只在失败时提示 */
async function openAccessibilitySettings(): Promise<void> {
  error.value = ''
  try {
    await window.api.shortcuts.openAccessibilitySettings()
  } catch (cause) {
    error.value = messageFromError(cause, OPEN_SETTINGS_ERROR)
  }
}

/** 重新检测辅助功能权限：成功后用最新状态刷新 status */
async function recheckPermission(): Promise<boolean> {
  checkingPermission.value = true
  error.value = ''
  try {
    status.value = await window.api.shortcuts.recheckPermission()
    return true
  } catch (cause) {
    error.value = messageFromError(cause, RECHECK_ERROR)
    return false
  } finally {
    checkingPermission.value = false
  }
}

interface UseGlobalShortcut {
  /** 快捷键运行状态，加载完成前为 null */
  status: Ref<ShortcutStatus | null>
  /** 是否正在加载状态 */
  loading: Ref<boolean>
  /** 是否正在应用新快捷键 */
  applying: Ref<boolean>
  /** 正在打开系统设置或重新检测权限 */
  checkingPermission: Ref<boolean>
  /** 最近一次失败的中文提示 */
  error: Ref<string>
  /** 应用新快捷键，成功返回 true */
  apply: (accelerator: string) => Promise<boolean>
  /** 恢复默认快捷键，成功返回 true */
  reset: () => Promise<boolean>
  /** 开始录制（后端暂停全局快捷键），成功返回 true */
  beginRecording: () => Promise<boolean>
  /** 取消录制并恢复原快捷键 */
  cancelRecording: () => Promise<void>
  /** 打开系统辅助功能设置；失败写入 error */
  openAccessibilitySettings: () => Promise<void>
  /** 重新检测权限并刷新状态，成功返回 true */
  recheckPermission: () => Promise<boolean>
}

/**
 * 全局快捷键 composable：模块级共享 status / loading / applying / error，
 * 首次调用即拉取一次状态，之后复用同一 Promise，不在组件挂载时重复请求。
 */
export function useGlobalShortcut(): UseGlobalShortcut {
  void load()

  return {
    status,
    loading,
    applying,
    checkingPermission,
    error,
    apply,
    reset,
    beginRecording,
    cancelRecording,
    openAccessibilitySettings,
    recheckPermission
  }
}

/** 仅测试使用：强制清空模块级共享状态与首次加载标记 */
export function resetGlobalShortcutForTests(): void {
  status.value = null
  loading.value = false
  applying.value = false
  checkingPermission.value = false
  error.value = ''
  started = false
  loadingPromise = null
}
