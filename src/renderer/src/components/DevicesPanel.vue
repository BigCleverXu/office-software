<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import type { Component } from 'vue'
import { useElementVisibility } from '@vueuse/core'
import {
  AlertCircle,
  BatteryWarning,
  Gamepad2,
  Headphones,
  Keyboard,
  Monitor,
  MonitorOff,
  Mouse,
  RefreshCw,
  Speaker,
  Usb,
  X
} from 'lucide-vue-next'
import {
  batteryDevicesOf,
  DEVICE_REFRESH_INTERVAL_MS,
  DEVICE_WARNING_UNSUPPORTED,
  usbDevicesOf
} from '@shared/devices'
import type { DeviceKind, PeripheralInfo } from '@shared/devices'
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

/** 已连接且需展示的外设：有电量、Razer 降级或蓝牙无电量，平铺渲染 */
const batteryDevices = computed(() =>
  batteryDevicesOf(snapshot.value.peripherals)
)

/** USB 设备类别与图标映射，未知类别统一使用 USB 图标 */
const USB_KIND_ICONS: Record<DeviceKind, Component> = {
  mouse: Mouse,
  keyboard: Keyboard,
  headset: Headphones,
  speaker: Speaker,
  display: Monitor,
  gamepad: Gamepad2,
  other: Usb
}

/** 已连接 USB 设备：去重并按名称排序 */
const usbDevices = computed(() => usbDevicesOf(snapshot.value.peripherals))

/** USB 列表渲染数据：字段缺失时填充占位文案 */
const usbDeviceRows = computed(() =>
  usbDevices.value.map((device: PeripheralInfo, index: number) => ({
    key: `${device.id || device.name}-${index}`,
    name: device.name,
    vendor: device.vendor || '未知厂商',
    id: device.id || '—',
    model: device.model,
    icon: USB_KIND_ICONS[device.kind] ?? Usb
  }))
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

const FOOTER_TEXT = `数据来源：设备自身上报或系统蓝牙属性，每 ${DEVICE_REFRESH_INTERVAL_MS / 1000} 秒自动同步。`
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
            aria-label="刷新外设电量"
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
            <span class="sr-only">正在加载外设电量</span>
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
            aria-labelledby="peripheral-battery-heading"
            class="flex flex-col gap-3"
          >
            <div class="flex items-baseline justify-between gap-2">
              <h2 id="peripheral-battery-heading" class="text-sm font-medium">
                外设电量
              </h2>
              <span
                v-if="batteryDevices.length > 0"
                class="text-muted-foreground font-mono text-xs tabular-nums"
              >
                {{ batteryDevices.length }} 个设备
              </span>
            </div>

            <div
              v-if="batteryDevices.length === 0"
              class="bg-card shadow-soft empty-state text-muted-foreground rounded-2xl border border-border/70 px-6 py-12"
            >
              <span class="empty-state-icon">
                <BatteryWarning class="size-6" aria-hidden="true" />
              </span>
              <p class="text-sm">未发现已连接的蓝牙 / 2.4G 外设</p>
              <p class="text-xs">连接蓝牙鼠标、键盘、耳机或 2.4G 设备后会自动识别</p>
              <Button
                variant="outline"
                size="sm"
                aria-label="重新扫描外设"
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

          <section
            v-if="!showSkeleton && !showFailedEmpty"
            aria-labelledby="usb-devices-heading"
            class="flex flex-col gap-3"
          >
            <div class="flex items-baseline justify-between gap-2">
              <h2 id="usb-devices-heading" class="text-sm font-medium">
                USB 设备
              </h2>
              <span
                class="text-muted-foreground font-mono text-xs tabular-nums"
              >
                {{ usbDevices.length }} 个
              </span>
            </div>

            <div
              v-if="usbDeviceRows.length === 0"
              class="bg-card shadow-soft empty-state text-muted-foreground rounded-2xl border border-border/70 px-6 py-8"
            >
              <span class="empty-state-icon">
                <Usb class="size-6" aria-hidden="true" />
              </span>
              <p class="text-sm">未发现已连接的 USB 设备</p>
              <p class="text-xs">
                通过 USB 连接键盘、鼠标或存储设备后会自动识别
              </p>
            </div>

            <div v-else class="flex flex-col gap-2">
              <Card
                v-for="row in usbDeviceRows"
                :key="row.key"
                class="shadow-soft min-w-0"
              >
                <CardContent class="px-4 py-3">
                  <div
                    class="flex min-w-0 flex-col gap-2 sm:grid sm:grid-cols-[minmax(0,1.5fr)_minmax(0,1fr)_minmax(0,1.2fr)_auto] sm:items-center sm:gap-3"
                  >
                    <div class="flex min-w-0 items-center gap-3">
                      <span
                        class="bg-muted text-muted-foreground flex size-8 shrink-0 items-center justify-center rounded-lg"
                      >
                        <component
                          :is="row.icon"
                          class="size-4"
                          aria-hidden="true"
                        />
                      </span>
                      <div class="flex min-w-0 flex-col">
                        <span
                          class="truncate text-sm font-medium"
                          :title="row.name"
                        >
                          {{ row.name }}
                        </span>
                        <span
                          v-if="row.model"
                          class="text-muted-foreground truncate text-[11px]"
                          :title="`型号 ${row.model}`"
                        >
                          型号 {{ row.model }}
                        </span>
                      </div>
                    </div>

                    <div
                      class="flex min-w-0 items-baseline gap-2 sm:flex-col sm:items-start sm:gap-0.5"
                    >
                      <span
                        class="text-muted-foreground shrink-0 text-[11px] sm:text-[10px]"
                      >
                        厂商
                      </span>
                      <span
                        class="w-full truncate text-xs"
                        :title="row.vendor"
                      >
                        {{ row.vendor }}
                      </span>
                    </div>

                    <div
                      class="flex min-w-0 items-baseline gap-2 sm:flex-col sm:items-start sm:gap-0.5"
                    >
                      <span
                        class="text-muted-foreground shrink-0 text-[11px] sm:text-[10px]"
                      >
                        设备 ID
                      </span>
                      <span
                        class="w-full truncate font-mono text-xs"
                        :title="row.id"
                      >
                        {{ row.id }}
                      </span>
                    </div>

                    <Badge
                      variant="outline"
                      class="text-muted-foreground justify-self-start border-border/60 bg-muted/40 text-[10px] font-normal sm:justify-self-end"
                    >
                      已连接
                    </Badge>
                  </div>
                </CardContent>
              </Card>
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
