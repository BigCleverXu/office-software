<script setup lang="ts">
import { computed } from 'vue'

const props = withDefaults(
  defineProps<{
    values: number[]
    color?: string
    label: string
    height?: number
  }>(),
  {
    color: 'var(--chart-1)',
    height: 32
  }
)

/** SVG 内部坐标系；宽度拉伸至容器，高度按展示高度等比缩放 */
const WIDTH = 100
const VIEW_HEIGHT = 32
const PADDING = 2
/** 最多绘制 60 个采样点，超出时保留最近数据 */
const MAX_POINTS = 60

interface Point {
  x: number
  y: number
}

/** 只接受非负有限数；空数据不绘制 */
const points = computed<Point[]>(() => {
  const values = props.values
    .filter((value) => Number.isFinite(value) && value >= 0)
    .slice(-MAX_POINTS)
  if (values.length === 0) {
    return []
  }
  const max = Math.max(...values, 1)
  const usableHeight = VIEW_HEIGHT - PADDING * 2
  const step =
    values.length > 1 ? (WIDTH - PADDING * 2) / (values.length - 1) : 0
  return values.map((value, index) => ({
    x: values.length > 1 ? PADDING + index * step : WIDTH / 2,
    y: PADDING + (1 - Math.min(1, value / max)) * usableHeight
  }))
})

const linePath = computed(() =>
  points.value
    .map(
      (point, index) =>
        `${index === 0 ? 'M' : 'L'}${point.x.toFixed(2)} ${point.y.toFixed(2)}`
    )
    .join(' ')
)

const areaPath = computed(() => {
  if (points.value.length === 0) {
    return ''
  }
  const first = points.value[0]
  const last = points.value[points.value.length - 1]
  const bottom = VIEW_HEIGHT - PADDING
  return `${linePath.value} L${last.x.toFixed(2)} ${bottom} L${first.x.toFixed(2)} ${bottom} Z`
})
</script>

<template>
  <svg
    class="w-full"
    :height="height"
    :viewBox="`0 0 ${WIDTH} ${VIEW_HEIGHT}`"
    preserveAspectRatio="none"
    role="img"
    :aria-label="label"
  >
    <path
      v-if="areaPath"
      :d="areaPath"
      :fill="color"
      fill-opacity="0.12"
      stroke="none"
    />
    <path
      v-if="linePath"
      :d="linePath"
      :stroke="color"
      fill="none"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
      vector-effect="non-scaling-stroke"
    />
  </svg>
</template>
