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
import { createVisibilityPolling } from '@/lib/visibility-polling'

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
/** 是否已完成首次全量刷新，用于建立快照状态后只轮询电量 */
let primed = false

/** 主进程推送的快照统一走归一化，避免渲染层直接信任 IPC 数据 */
const applyState = (state: DeviceState): void => {
  snapshot.value = normalizeDeviceSnapshot(state.snapshot, platform)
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

/** 可见性轮询：首次可见先做一次全量刷新建立状态，之后每 5 秒刷新电量 */
const polling = createVisibilityPolling({
  intervalMs: DEVICE_REFRESH_INTERVAL_MS,
  onStart: () => {
    if (!primed) {
      primed = true
      void refresh('full')
    }
  },
  onTick: (canPoll) => {
    // 单个电量周期：上一轮未结束时跳过，避免请求叠加
    if (!canPoll() || refreshing.value) {
      return
    }
    void refresh('peripherals')
  }
})

const setVisible = (next: boolean): void => {
  polling.setVisible(next)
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
      polling.attach()
    }
    try {
      applyState(await window.api.devices.getState())
    } catch {
      lastError.value = '设备状态读取失败'
    } finally {
      loaded.value = true
    }
    polling.sync()
  })

  onUnmounted(() => {
    mountedCount = Math.max(0, mountedCount - 1)
    if (mountedCount === 0) {
      primed = false
      polling.setVisible(false)
      polling.stop()
      polling.detach()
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
