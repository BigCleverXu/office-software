import { onMounted, onUnmounted, ref } from 'vue'
import type { Ref } from 'vue'
import {
  DEVICE_REFRESH_INTERVAL_MS,
  normalizeDeviceSnapshot
} from '@shared/devices'
import type {
  DeviceRefreshScope,
  DeviceSnapshot,
  DeviceState
} from '@shared/devices'

export interface UseDevices {
  snapshot: Ref<DeviceSnapshot>
  loaded: Ref<boolean>
  refreshing: Ref<boolean>
  lastError: Ref<string | null>
  setVisible: (visible: boolean) => void
  refresh: (scope?: DeviceRefreshScope) => Promise<void>
}

/** 当前平台标识，用于快照兜底归一化 */
const platform = window.api.update.platform

/** 模块级共享状态：多个入口复用同一份快照与订阅 */
const snapshot = ref<DeviceSnapshot>(
  normalizeDeviceSnapshot(undefined, platform)
)
const loaded = ref(false)
const refreshing = ref(false)
const lastError = ref<string | null>(null)

let unsubscribe: (() => void) | null = null
let mountedCount = 0
/** 面板是否处于可见状态，由 useElementVisibility 驱动 */
let visible = false
let timer: number | null = null
/** 是否已完成首次全量刷新，用于建立快照状态后只轮询电量 */
let primed = false

/** 主进程推送的快照统一走归一化，避免渲染层直接信任 IPC 数据 */
const applyState = (state: DeviceState): void => {
  snapshot.value = normalizeDeviceSnapshot(state.snapshot, platform)
}

/** 轮询前置条件：面板可见、页面可见且窗口拥有焦点 */
const canPoll = (): boolean =>
  visible && document.visibilityState === 'visible' && document.hasFocus()

const stopTimer = (): void => {
  if (timer !== null) {
    window.clearInterval(timer)
    timer = null
  }
}

/** 单个电量周期：只刷新外设，上一轮未结束时跳过，避免请求叠加 */
const poll = async (): Promise<void> => {
  if (!canPoll() || refreshing.value) {
    return
  }
  await refresh('peripherals')
}

/** 开始轮询：首次可见先做一次全量刷新建立状态，之后每 5 秒刷新电量 */
const startPolling = (): void => {
  if (timer !== null) {
    return
  }
  if (!primed) {
    primed = true
    void refresh('full')
  }
  timer = window.setInterval(() => {
    void poll()
  }, DEVICE_REFRESH_INTERVAL_MS)
}

/** 按当前可见性启停定时器；任一条件不满足时立即停止，避免隐藏时发请求 */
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
const refresh = async (
  scope: DeviceRefreshScope = 'peripherals'
): Promise<void> => {
  refreshing.value = true
  try {
    const state = await window.api.devices.refresh(scope)
    applyState(state)
    lastError.value = null
  } catch {
    lastError.value = '设备状态读取失败'
  } finally {
    refreshing.value = false
  }
}

const setVisible = (next: boolean): void => {
  visible = next
  syncPolling()
}

/**
 * 设备状态 composable：封装与主进程的 IPC 交互、订阅与可见性轮询。
 * 仅在面板可见、页面可见且窗口有焦点时刷新：首次进入全量建立快照，
 * 之后每 5 秒只刷新 peripherals 电量数据。
 */
export function useDevices(): UseDevices {
  onMounted(async () => {
    mountedCount += 1
    if (!unsubscribe) {
      unsubscribe = window.api.devices.onStateChanged(applyState)
      attachListeners()
    }
    try {
      applyState(await window.api.devices.getState())
    } catch {
      lastError.value = '设备状态读取失败'
    } finally {
      loaded.value = true
    }
    syncPolling()
  })

  onUnmounted(() => {
    mountedCount = Math.max(0, mountedCount - 1)
    if (mountedCount === 0) {
      visible = false
      primed = false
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
    setVisible,
    refresh
  }
}
