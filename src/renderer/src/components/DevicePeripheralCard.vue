<script setup lang="ts">
import { computed } from 'vue'
import type { Component } from 'vue'
import {
  BatteryCharging,
  Gamepad2,
  Headphones,
  Keyboard,
  Monitor,
  Mouse,
  Speaker,
  Usb
} from 'lucide-vue-next'
import {
  batteryHintOf,
  batteryTierOf,
  batteryUnavailableHintOf,
  DEVICE_CONNECTION_LABELS
} from '@shared/devices'
import type { BatteryTier, DeviceKind, PeripheralInfo } from '@shared/devices'
import { Badge } from '@/components/ui/badge'
import { Card, CardContent } from '@/components/ui/card'
import { Progress } from '@/components/ui/progress'

const props = defineProps<{
  peripheral: PeripheralInfo
}>()

/** 设备类别与图标映射，无法识别的类别统一使用 USB 图标 */
const KIND_ICONS: Record<DeviceKind, Component> = {
  mouse: Mouse,
  keyboard: Keyboard,
  headset: Headphones,
  speaker: Speaker,
  display: Monitor,
  gamepad: Gamepad2,
  other: Usb
}

const icon = computed<Component>(() => KIND_ICONS[props.peripheral.kind])

const displayName = computed(() => props.peripheral.name || '未知设备')

const battery = computed(() => props.peripheral.battery)

const percent = computed(() => battery.value?.percent ?? null)

/** 是否可展示真实电量；null / 非有限数进入「电量暂不可用」降级分支 */
const hasPercent = computed(() => {
  const value = percent.value
  return value !== null && Number.isFinite(value)
})

const percentValue = computed(() =>
  hasPercent.value ? (percent.value ?? 0) : 0
)

const percentText = computed(() =>
  hasPercent.value ? `${Math.round(percent.value ?? 0)}%` : ''
)

const tier = computed<BatteryTier>(() => batteryTierOf(battery.value))

const charging = computed(() => battery.value?.charging ?? false)

/** 仅异常分级展示提示，普通电量不显示冗余文案 */
const showHint = computed(
  () => tier.value === 'critical' || tier.value === 'low'
)

const hint = computed(() => (showHint.value ? batteryHintOf(tier.value) : ''))

/** 连接方式徽标：仅展示蓝牙 / 2.4G / USB，其余连接不额外标注 */
const connectionBadge = computed(() => {
  switch (props.peripheral.connection.type) {
    case 'bluetooth':
      return DEVICE_CONNECTION_LABELS.bluetooth
    case 'wireless_24g':
      return DEVICE_CONNECTION_LABELS.wireless_24g
    case 'usb':
      return DEVICE_CONNECTION_LABELS.usb
    default:
      return ''
  }
})

/** 电量不可用提示：按连接类型说明设备已连接，与 2.4G 降级卡片保持一致 */
const unavailableText = computed(() =>
  batteryUnavailableHintOf(props.peripheral.connection.type)
)

const unavailableTone = computed(() => {
  const type = props.peripheral.connection.type
  return type === 'bluetooth' || type === 'wireless_24g'
    ? 'text-amber-600 dark:text-amber-400'
    : 'text-muted-foreground'
})

/** 电量来自上一轮缓存时，在不干扰主信息的位置补充提示 */
const stale = computed(() => hasPercent.value && battery.value?.stale === true)

/** 百分比文字颜色：严重不足用危险色，偏低用琥珀色 */
const percentTone = computed(() => {
  switch (tier.value) {
    case 'critical':
      return 'text-destructive'
    case 'low':
      return 'text-amber-600 dark:text-amber-400'
    default:
      return 'text-foreground'
  }
})

/** 进度条颜色：覆盖 Progress 默认的 primary 指示条 */
const barClass = computed(() => {
  switch (tier.value) {
    case 'critical':
      return '[&>[data-slot=progress-indicator]]:bg-destructive'
    case 'low':
      return '[&>[data-slot=progress-indicator]]:bg-amber-500'
    default:
      return ''
  }
})

/** 分级文案颜色：仅异常分级着色 */
const hintTone = computed(() => {
  switch (tier.value) {
    case 'critical':
      return 'text-destructive'
    default:
      return 'text-amber-600 dark:text-amber-400'
  }
})
</script>

<template>
  <Card class="shadow-soft min-w-0">
    <CardContent class="flex flex-col gap-3 px-5 py-4">
      <div class="flex min-w-0 items-center gap-3">
        <span
          class="bg-muted text-muted-foreground flex size-9 shrink-0 items-center justify-center rounded-xl"
        >
          <component :is="icon" class="size-4" aria-hidden="true" />
        </span>

        <div class="flex min-w-0 flex-1 items-center gap-2">
          <span
            class="min-w-0 truncate text-sm font-medium"
            :title="displayName"
          >
            {{ displayName }}
          </span>
          <Badge
            v-if="connectionBadge"
            variant="outline"
            class="text-muted-foreground h-4 shrink-0 border-border/60 bg-muted/40 px-1.5 text-[10px] font-normal leading-none"
          >
            {{ connectionBadge }}
          </Badge>
        </div>

        <div v-if="hasPercent" class="flex shrink-0 items-center gap-2">
          <span
            v-if="charging"
            class="text-muted-foreground flex items-center gap-1 text-xs"
          >
            <BatteryCharging class="size-3.5" aria-hidden="true" />
            充电中
          </span>
          <span
            class="font-mono text-xl font-semibold tabular-nums"
            :class="percentTone"
          >
            {{ percentText }}
          </span>
        </div>
      </div>

      <template v-if="hasPercent">
        <Progress
          :model-value="percentValue"
          class="h-1.5"
          :class="barClass"
          :aria-label="`${displayName}电量 ${percentText}`"
        />

        <div
          v-if="showHint || stale"
          class="flex flex-wrap items-center justify-between gap-2"
        >
          <span v-if="showHint" class="text-xs" :class="hintTone">
            {{ hint }}
          </span>
          <span
            v-if="stale"
            class="text-muted-foreground text-[11px]"
            title="电量来自上次读取的缓存值"
          >
            上次读取
          </span>
        </div>
      </template>

      <span v-else class="text-xs" :class="unavailableTone">
        {{ unavailableText }}
      </span>
    </CardContent>
  </Card>
</template>
