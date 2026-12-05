import { onMounted, onUnmounted, ref } from 'vue'
import type { Ref } from 'vue'
import { normalizeTaskSnapshot, TASK_REFRESH_INTERVAL_MS } from '@shared/tasks'
import type {
  TaskRefreshScope,
  TaskSnapshot,
  TaskState
} from '@shared/tasks'

export interface UseTasks {
  snapshot: Ref<TaskSnapshot>
  loaded: Ref<boolean>
  refreshing: Ref<boolean>
  lastError: Ref<string | null>
  paused: Ref<boolean>
  setVisible: (visible: boolean) => void
  setScope: (scope: TaskRefreshScope) => void
  refresh: (scope?: TaskRefreshScope) => Promise<void>
  resume: () => void
  pause: () => void
  applySnapshot: (snapshot: TaskSnapshot) => void
}

/** 当前平台标识，用于快照兜底归一化 */
const platform = window.api.update.platform

/** 模块级共享状态：多个入口复用同一份快照与订阅 */
const snapshot = ref<TaskSnapshot>(normalizeTaskSnapshot(undefined, platform))
const loaded = ref(false)
const refreshing = ref(false)
const lastError = ref<string | null>(null)
const paused = ref(false)

let unsubscribe: (() => void) | null = null
let mountedCount = 0
/** 面板是否处于可见状态，由 useElementVisibility 驱动 */
let visible = false
/** 当前页签对应的轮询范围，切换页签时更新 */
let pollScope: TaskRefreshScope = 'all'
let timer: number | null = null

/** 主进程推送 / 操作返回的快照统一走归一化，避免渲染层直接信任 IPC 数据 */
const applySnapshot = (next: TaskSnapshot): void => {
  const normalized = normalizeTaskSnapshot(next, platform)
  // 并发的 getState / refresh 可能乱序返回：已有数据时忽略更旧的快照
  const current = snapshot.value
  if (
    current.updatedAt !== null &&
    (normalized.updatedAt === null || normalized.updatedAt < current.updatedAt)
  ) {
    loaded.value = true
    return
  }
  snapshot.value = normalized
  loaded.value = true
  lastError.value = null
}

/** 主进程事件推送 */
const applyState = (state: TaskState): void => {
  applySnapshot(state.snapshot)
}

/** 轮询前置条件：未暂停、面板可见、页面可见且窗口拥有焦点 */
const canPoll = (): boolean =>
  !paused.value &&
  visible &&
  document.visibilityState === 'visible' &&
  document.hasFocus()

const stopTimer = (): void => {
  if (timer !== null) {
    window.clearInterval(timer)
    timer = null
  }
}

/** 单个轮询周期：上一轮仍未结束时跳过，避免请求叠加 */
const poll = async (): Promise<void> => {
  if (!canPoll() || refreshing.value) {
    return
  }
  await refresh(pollScope)
}

/** 开始轮询：进入可见状态时先做一次全量刷新，之后按当前页签范围定时刷新 */
const startPolling = (): void => {
  if (timer !== null) {
    return
  }
  void refresh('all')
  timer = window.setInterval(() => {
    void poll()
  }, TASK_REFRESH_INTERVAL_MS)
}

/** 按当前可见性与暂停状态启停定时器；条件不满足时立即停止 */
const syncPolling = (): void => {
  if (!canPoll()) {
    stopTimer()
    return
  }
  startPolling()
}

/** 页面可见性与窗口焦点变化都重新评估轮询条件 */
const handleWake = (): void => {
  syncPolling()
}

const attachListeners = (): void => {
  document.addEventListener('visibilitychange', handleWake)
  window.addEventListener('focus', handleWake)
  window.addEventListener('blur', handleWake)
}

const detachListeners = (): void => {
  document.removeEventListener('visibilitychange', handleWake)
  window.removeEventListener('focus', handleWake)
  window.removeEventListener('blur', handleWake)
}

/** 按指定范围拉取快照；失败保留旧数据，只记录最新一条错误 */
const refresh = async (scope: TaskRefreshScope = 'all'): Promise<void> => {
  refreshing.value = true
  try {
    const state = await window.api.tasks.refresh(scope)
    applySnapshot(state.snapshot)
  } catch {
    lastError.value = '任务状态读取失败'
  } finally {
    refreshing.value = false
  }
}

const setVisible = (next: boolean): void => {
  visible = next
  syncPolling()
}

const setScope = (scope: TaskRefreshScope): void => {
  pollScope = scope
}

const pause = (): void => {
  paused.value = true
  stopTimer()
}

const resume = (): void => {
  paused.value = false
  syncPolling()
}

/**
 * 任务状态 composable：封装与主进程的 IPC 交互、订阅与可见性轮询。
 * 仅在面板可见、页面可见、窗口有焦点且未暂停时，按 TASK_REFRESH_INTERVAL_MS
 * 轮询当前页签对应的范围（进程 / 性能），隐藏、失焦或暂停时立即停止。
 */
export function useTasks(): UseTasks {
  onMounted(async () => {
    mountedCount += 1
    if (!unsubscribe) {
      unsubscribe = window.api.tasks.onStateChanged(applyState)
      attachListeners()
    }
    try {
      const state = await window.api.tasks.getState()
      applySnapshot(state.snapshot)
    } catch {
      lastError.value = '任务状态读取失败'
    } finally {
      loaded.value = true
    }
    syncPolling()
  })

  onUnmounted(() => {
    mountedCount = Math.max(0, mountedCount - 1)
    if (mountedCount === 0) {
      visible = false
      stopTimer()
      detachListeners()
      unsubscribe?.()
      unsubscribe = null
    }
  })

  return {
    snapshot,
    loaded,
    refreshing,
    lastError,
    paused,
    setVisible,
    setScope,
    refresh,
    resume,
    pause,
    applySnapshot
  }
}
