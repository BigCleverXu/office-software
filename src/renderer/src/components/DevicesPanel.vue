<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { useElementVisibility } from '@vueuse/core'
import { AlertCircle, BatteryWarning, MonitorOff, RefreshCw, X } from 'lucide-vue-next'
import {
  batteryDevicesOf,
  DEVICE_REFRESH_INTERVAL_MS,
  DEVICE_WARNING_UNSUPPORTED
} from '@shared/devices'
import DevicePeripheralCard from '@/components/DevicePeripheralCard.vue'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { useDevices } from '@/composables/useDevices'

const { snapshot, loaded, refreshing, lastError, setVisible, refresh } =
  useDevices()

/** 根节点用于可见性检测：面板常驻挂载，只能靠可见性控制轮询 */
const rootRef = ref<HTMLElement | null>(null)
const visible = useElementVisibility(rootRef)

/** 面板常驻挂载（v-show），可见性变化交由 composable 启停轮询 */
watch(
  visible,
  (value) => {
    setVisible(value)
  },
  { immediate: true, flush: 'post' }
)

/** 卸载时显式停止轮询，避免定时器读取已销毁组件的状态 */
onUnmounted(() => {
  setVisible(false)
})

const handleRefresh = (): void => {
  void refresh()
}

const dismissError = (): void => {
  lastError.value = null
}

/** 已连接且可上报电量的设备，平铺渲染 */
const batteryDevices = computed(() =>
  batteryDevicesOf(snapshot.value.peripherals)
)

/** 顶部状态文案：刷新优先，其次按快照状态与更新时间组合 */
const updatedText = computed(() => {
  if (refreshing.value) {
    return '刷新中…'
  }
  if (!loaded.value) {
    return '加载中…'
  }
  const { status, updatedAtLabel } = snapshot.value
  switch (status) {
    case 'loading':
      return '加载中…'
    case 'partial':
      return updatedAtLabel ? `部分可用 · 已更新 ${updatedAtLabel}` : '部分可用'
    case 'failed':
      return '读取失败'
    default:
      return updatedAtLabel ? `已更新 ${updatedAtLabel}` : '暂无数据'
  }
})

const statusTone = computed(() => {
  switch (snapshot.value.status) {
    case 'failed':
      return 'text-destructive'
    case 'partial':
      return 'text-amber-600 dark:text-amber-400'
    default:
      return 'text-muted-foreground'
  }
})

/** 告警条可关闭，但顶部状态行始终保留「部分可用」提示 */
const warningsDismissed = ref(false)

watch(
  () => snapshot.value.warnings.join('\n'),
  () => {
    warningsDismissed.value = false
  }
)

const showWarnings = computed(
  () => snapshot.value.warnings.length > 0 && !warningsDismissed.value
)

const visibleWarnings = computed(() => snapshot.value.warnings.slice(0, 3))

const extraWarningCount = computed(() =>
  Math.max(0, snapshot.value.warnings.length - 3)
)

const dismissWarnings = (): void => {
  warningsDismissed.value = true
}

const showSkeleton = computed(
  () =>
    !loaded.value ||
    (snapshot.value.status === 'loading' && lastError.value === null)
)

const showFailedEmpty = computed(
  () =>
    !showSkeleton.value &&
    snapshot.value.status === 'failed' &&
    batteryDevices.value.length === 0
)

const FOOTER_TEXT = `数据来源：设备自身上报的电量，每 ${DEVICE_REFRESH_INTERVAL_MS / 1000} 秒自动同步。`
</script>

<template>
  <div ref="rootRef" class="flex h-full flex-col">
    <div class="min-h-0 flex-1 overflow-y-auto scroll-py-2">
      <div class="flex flex-col gap-4 px-6 py-4">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="flex min-w-0 items-center gap-2">
            <h1 class="text-sm font-semibold tracking-tight">设备</h1>
            <span class="truncate text-xs" :class="statusTone">
              {{ updatedText }}
            </span>
          </div>
          <Button
            variant="outline"
            size="sm"
            :disabled="refreshing || !snapshot.supported"
            aria-label="刷新设备电量"
            @click="handleRefresh"
          >
            <RefreshCw
              aria-hidden="true"
              :class="{
                'animate-spin motion-reduce:animate-none': refreshing
              }"
            />
            刷新
          </Button>
        </div>

        <div
          v-if="!snapshot.supported"
          class="bg-card shadow-soft empty-state text-muted-foreground animate-fade-in rounded-2xl border border-border/70 px-6 py-16"
        >
          <span class="empty-state-icon">
            <MonitorOff class="size-6" aria-hidden="true" />
          </span>
          <p class="text-sm">{{ DEVICE_WARNING_UNSUPPORTED }}</p>
        </div>

        <template v-else>
          <div
            v-if="showWarnings"
            class="flex flex-wrap items-start gap-2 rounded-xl border border-amber-500/30 bg-amber-500/5 px-4 py-2 text-xs text-amber-700 dark:text-amber-300"
          >
            <AlertCircle class="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
            <div class="flex min-w-0 flex-1 flex-col gap-0.5">
              <span
                v-for="(warning, index) in visibleWarnings"
                :key="index"
                class="break-words"
              >
                {{ warning }}
              </span>
              <span v-if="extraWarningCount > 0" class="opacity-80">
                等 {{ extraWarningCount }} 项
              </span>
            </div>
            <Button
              variant="ghost"
              size="icon-xs"
              class="shrink-0"
              aria-label="关闭告警提示"
              @click="dismissWarnings"
            >
              <X aria-hidden="true" />
            </Button>
          </div>

          <div
            v-if="lastError"
            class="border-destructive/30 bg-destructive/5 text-destructive flex items-center justify-between gap-2 rounded-xl border px-4 py-2 text-xs"
          >
            <span class="flex min-w-0 items-center gap-2">
              <AlertCircle class="size-3.5 shrink-0" aria-hidden="true" />
              <span class="truncate">{{ lastError }}</span>
            </span>
            <Button
              variant="ghost"
              size="icon-xs"
              class="shrink-0"
              aria-label="关闭错误提示"
              @click="dismissError"
            >
              <X aria-hidden="true" />
            </Button>
          </div>

          <div
            v-if="showSkeleton"
            class="flex flex-col gap-3"
            role="status"
            aria-busy="true"
          >
            <span class="sr-only">正在加载设备电量</span>
            <Card
              v-for="index in 3"
              :key="index"
              class="skeleton-shimmer h-24"
            />
          </div>

          <div
            v-else-if="showFailedEmpty"
            class="bg-card shadow-soft empty-state text-muted-foreground animate-fade-in rounded-2xl border border-border/70 px-6 py-16"
          >
            <span class="empty-state-icon">
              <MonitorOff class="size-6" aria-hidden="true" />
            </span>
            <p class="text-sm">设备信息读取失败</p>
            <p class="text-xs">请检查系统权限后重新扫描</p>
            <Button
              variant="outline"
              size="sm"
              aria-label="重新扫描设备"
              @click="handleRefresh"
            >
              <RefreshCw aria-hidden="true" />
              重新扫描
            </Button>
          </div>

          <section
            v-else
            aria-labelledby="device-battery-heading"
            class="flex flex-col gap-3"
          >
            <div class="flex items-baseline justify-between gap-2">
              <h2 id="device-battery-heading" class="text-sm font-medium">
                设备电量
              </h2>
              <span
                v-if="batteryDevices.length > 0"
                class="text-muted-foreground font-mono text-xs tabular-nums"
              >
                {{ batteryDevices.length }} 个
              </span>
            </div>

            <div
              v-if="batteryDevices.length === 0"
              class="bg-card shadow-soft empty-state text-muted-foreground rounded-2xl border border-border/70 px-6 py-12"
            >
              <span class="empty-state-icon">
                <BatteryWarning class="size-6" aria-hidden="true" />
              </span>
              <p class="text-sm">未发现已连接且可上报电量的设备</p>
              <p class="text-xs">连接可上报电量的蓝牙外设后会自动识别</p>
              <Button
                variant="outline"
                size="sm"
                aria-label="重新扫描设备电量"
                @click="handleRefresh"
              >
                <RefreshCw aria-hidden="true" />
                重新扫描
              </Button>
            </div>

            <div v-else class="flex flex-col gap-3">
              <DevicePeripheralCard
                v-for="(peripheral, index) in batteryDevices"
                :key="`${peripheral.id}-${peripheral.name}-${index}`"
                :peripheral="peripheral"
              />
            </div>
          </section>
        </template>
      </div>
    </div>

    <footer
      class="bg-muted/30 text-muted-foreground border-t px-6 py-2 text-xs"
    >
      {{ FOOTER_TEXT }}
    </footer>
  </div>
</template>
