<script setup lang="ts">
import { computed } from 'vue'
import { formatMoney, formatPercent, formatSignedMoney } from '@shared/market'
import type { MarketRegion, PositionSummary } from '@shared/market'
import { toneClass } from '@/lib/market-format'

const props = defineProps<{
  summary: PositionSummary
  region: MarketRegion
}>()

interface Metric {
  label: string
  value: string
  tone: string
}

const title = computed(() =>
  props.region === 'us' ? '美股持仓概览' : 'A 股持仓概览'
)

const metrics = computed<Metric[]>(() => [
  {
    label: '今日盈亏',
    value: formatSignedMoney(props.summary.todayPnl),
    tone: toneClass(props.summary.todayPnl)
  },
  {
    label: '累计盈亏',
    value: formatSignedMoney(props.summary.totalPnl),
    tone: toneClass(props.summary.totalPnl)
  },
  {
    label: '持仓市值',
    value: formatMoney(props.summary.marketValue),
    tone: 'text-foreground'
  },
  {
    label: '持仓成本',
    value: formatMoney(props.summary.totalCost),
    tone: 'text-foreground'
  },
  {
    label: '累计收益率',
    value: formatPercent(props.summary.totalPnlPercent),
    tone: toneClass(props.summary.totalPnlPercent)
  }
])
</script>

<template>
  <div class="bg-muted/40 border-border/70 rounded-lg border px-4 py-3">
    <div class="flex items-center justify-between gap-2">
      <span class="text-caption text-muted-foreground">{{ title }}</span>
      <span
        v-if="summary.heldCount > 0"
        class="text-caption text-muted-foreground"
      >
        {{ summary.heldCount }} 只持仓
      </span>
    </div>

    <p
      v-if="summary.heldCount === 0"
      class="text-muted-foreground text-caption py-2"
    >
      填写持仓数量与成本后自动统计盈亏
    </p>

    <div
      v-else
      class="mt-2 grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-5"
    >
      <div
        v-for="metric in metrics"
        :key="metric.label"
        class="flex flex-col gap-0.5"
      >
        <span class="text-caption text-muted-foreground">
          {{ metric.label }}
        </span>
        <span class="num text-sm font-semibold" :class="metric.tone">
          {{ metric.value }}
        </span>
      </div>
    </div>
  </div>
</template>
