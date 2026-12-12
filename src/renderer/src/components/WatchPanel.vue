<script setup lang="ts">
import { computed, onUnmounted, ref } from 'vue'
import {
  Bell,
  BellRing,
  LineChart,
  Pencil,
  Plus,
  RefreshCw,
  Trash2
} from 'lucide-vue-next'
import { formatMoney } from '@shared/market'
import type {
  MarketRegion,
  MarketSnapshot,
  PriceAlert,
  Quote,
  WatchItem
} from '@shared/market'
import { Button } from '@/components/ui/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger
} from '@/components/ui/tooltip'
import {
  formatAmount,
  formatPercent,
  formatPrice,
  formatSigned,
  statusLabel,
  toneClass
} from '@/lib/market-format'

const props = defineProps<{
  region: MarketRegion
  quotes: Quote[]
  watchlist: WatchItem[]
  alerts: PriceAlert[]
  snapshot: MarketSnapshot
}>()

const emit = defineEmits<{
  add: []
  remove: [symbol: string]
  'edit-position': [item: WatchItem]
  'edit-alerts': [item: WatchItem]
  retry: []
}>()

/** 表格中中性数值单元与涨跌数值单元的公共样式 */
const MUTED_CELL = 'text-muted-foreground px-2 py-2 text-right tabular-nums'
const TONE_CELL = 'px-2 py-2 text-right tabular-nums'
/** 操作按钮基础类：中性图标、默认降噪，行悬停 / 组内聚焦时恢复可见 */
const ACTION_BUTTON_CLASS =
  'text-muted-foreground opacity-60 transition-opacity group-hover/row:opacity-100 group-focus-within/actions:opacity-100 focus-visible:opacity-100 hover:text-foreground'

/** 持仓股数：整数省略小数位，其余保留两位 */
const formatShares = (value: number): string => {
  const text = formatMoney(value)
  return Number.isInteger(value) ? text.slice(0, -3) : text
}

interface Row {
  item: WatchItem
  missing: boolean
  name: string
  code: string
  price: string
  change: string
  changePercent: string
  shares: string
  cost: string
  open: string
  high: string
  low: string
  amount: string
  time: string
  tone: string
}

const buildRow = (item: WatchItem, quote: Quote | null): Row => {
  const missing = quote === null || quote.missing
  const source = missing ? null : quote
  const held = item.shares > 0
  return {
    item,
    missing,
    name: item.name || quote?.name || item.code,
    code: item.code,
    price: formatPrice(source?.price ?? null),
    change: formatSigned(source?.change ?? null),
    changePercent: formatPercent(source?.changePercent ?? null),
    shares: held ? `${formatShares(item.shares)} 股` : '',
    cost: held ? `成本 ${formatMoney(item.cost)}` : '',
    open: formatPrice(source?.open ?? null),
    high: formatPrice(source?.high ?? null),
    low: formatPrice(source?.low ?? null),
    amount: formatAmount(source?.amount ?? null),
    time: source?.quoteTime ?? '--',
    tone: toneClass(source?.change ?? null)
  }
}

const rows = computed<Row[]>(() =>
  props.watchlist.map((item, index) =>
    buildRow(item, props.quotes[index] ?? null)
  )
)

const statusText = computed(() => statusLabel(props.snapshot))

/** 状态徽章的语义底色：失败用危险色 soft，休市/暂停用次级底，其余中性 */
const statusBadgeClass = computed(() => {
  if (
    props.snapshot.status === 'failed' ||
    props.snapshot.status === 'load-failed'
  ) {
    return 'bg-destructive/10 text-destructive'
  }
  if (
    props.snapshot.status === 'closed' ||
    props.snapshot.status === 'paused'
  ) {
    return 'bg-secondary text-secondary-foreground'
  }
  return 'bg-secondary text-muted-foreground'
})

/** 存在启用中价格提醒的 symbol 集合，用于高亮铃铛图标 */
const activeAlertSymbols = computed(() => {
  const symbols = props.alerts
    .filter((alert) => alert.enabled)
    .map((alert) => alert.symbol)
  return new Set(symbols)
})

/** 各市场差异化的标题与文案 */
const copy = computed(() =>
  props.region === 'us'
    ? {
        title: '美股自选',
        add: '添加美股',
        empty: '还没有美股自选，添加后即可随时查看行情'
      }
    : {
        title: '自选股',
        add: '添加自选股',
        empty: '还没有自选股，添加后即可随时查看行情'
      }
)

/** 休市时在表格上方提示休市与下次开启时间 */
const showClosedHint = computed(() => props.snapshot.status === 'closed')

/** 当前选中时段是否有缓存数据（有则展示缓存，无则提示暂无数据） */
const hasCachedData = computed(() => props.snapshot.updatedAtLabel !== null)

const closedHintText = computed(() =>
  hasCachedData.value
    ? statusText.value
    : `该时段暂无数据 · ${statusText.value}`
)

const deleteLabel = computed(() => `删除${copy.value.title}`)

const highlighted = ref<string | null>(null)
let highlightTimer: ReturnType<typeof setTimeout> | null = null

/** 高亮指定行 2 秒，用于重复添加时的提示 */
const highlight = (symbol: string): void => {
  highlighted.value = symbol
  if (highlightTimer !== null) {
    clearTimeout(highlightTimer)
  }
  highlightTimer = setTimeout(() => {
    highlighted.value = null
    highlightTimer = null
  }, 2000)
}

onUnmounted(() => {
  if (highlightTimer !== null) {
    clearTimeout(highlightTimer)
  }
})

defineExpose({ highlight })
</script>

<template>
  <div class="flex flex-col gap-3">
    <div class="flex items-center justify-between">
      <h2 class="text-sm font-semibold tracking-tight">{{ copy.title }}</h2>
      <div class="flex items-center gap-2">
        <span
          v-if="snapshot.status !== 'closed'"
          class="text-caption num rounded-md px-2 py-0.5"
          :class="statusBadgeClass"
        >
          {{ statusText }}
        </span>
        <Button
          v-if="snapshot.status === 'load-failed'"
          variant="outline"
          size="sm"
          @click="emit('retry')"
        >
          <RefreshCw />
          重试
        </Button>
        <Button size="sm" @click="emit('add')">
          <Plus />
          {{ copy.add }}
        </Button>
      </div>
    </div>

    <div
      v-if="showClosedHint"
      class="bg-muted text-muted-foreground rounded-lg px-3 py-2 text-xs"
    >
      {{ closedHintText }}
    </div>

    <div
      v-if="watchlist.length === 0"
      class="empty-state text-muted-foreground py-16"
    >
      <span class="empty-state-icon"><LineChart class="size-6" /></span>
      <p class="text-sm">{{ copy.empty }}</p>
    </div>

    <div
      v-else
      class="bg-card shadow-soft overflow-hidden rounded-xl border border-border/70"
    >
      <div class="overflow-x-auto">
        <table class="w-full min-w-[880px] text-left text-sm">
          <thead>
            <tr
              class="bg-muted/50 text-micro text-muted-foreground border-border/70 border-b"
            >
              <th class="px-2 py-2 font-medium">名称</th>
              <th class="px-2 py-2 font-medium">代码</th>
              <th class="px-2 py-2 text-right font-medium">现价</th>
              <th class="px-2 py-2 text-right font-medium">涨跌额</th>
              <th class="px-2 py-2 text-right font-medium">涨跌幅</th>
              <th class="px-2 py-2 text-right font-medium">持仓</th>
              <th class="px-2 py-2 text-right font-medium">今开</th>
              <th class="px-2 py-2 text-right font-medium">最高</th>
              <th class="px-2 py-2 text-right font-medium">最低</th>
              <th class="px-2 py-2 text-right font-medium">成交额</th>
              <th class="px-2 py-2 text-right font-medium">更新时间</th>
              <th
                class="bg-muted sticky right-0 z-20 w-[116px] min-w-[116px] px-3 py-2 text-right font-medium shadow-[inset_1px_0_0_var(--border)]"
              >
                操作
              </th>
            </tr>
          </thead>
          <tbody>
            <tr
              v-for="row in rows"
              :key="row.item.symbol"
              class="group/row border-border/70 hover:bg-muted/40 border-b transition-colors last:border-b-0"
              :class="{ 'bg-accent/60': highlighted === row.item.symbol }"
            >
              <td class="px-2 py-2">
                <div class="flex flex-col">
                  <span class="font-medium">{{ row.name }}</span>
                  <span
                    v-if="row.missing"
                    class="text-muted-foreground text-xs"
                  >
                    无数据
                  </span>
                </div>
              </td>
              <td class="text-muted-foreground px-2 py-2 tabular-nums">
                {{ row.code }}
              </td>
              <td :class="[TONE_CELL, row.tone]">{{ row.price }}</td>
              <td :class="[TONE_CELL, row.tone]">{{ row.change }}</td>
              <td :class="[TONE_CELL, row.tone]">{{ row.changePercent }}</td>
              <td class="px-2 py-2 text-right tabular-nums">
                <div v-if="row.shares" class="flex flex-col">
                  <span>{{ row.shares }}</span>
                  <span class="text-muted-foreground text-xs">
                    {{ row.cost }}
                  </span>
                </div>
                <span v-else class="text-muted-foreground">--</span>
              </td>
              <td :class="MUTED_CELL">{{ row.open }}</td>
              <td :class="MUTED_CELL">{{ row.high }}</td>
              <td :class="MUTED_CELL">{{ row.low }}</td>
              <td :class="MUTED_CELL">{{ row.amount }}</td>
              <td :class="MUTED_CELL">{{ row.time }}</td>
              <td
                class="sticky right-0 z-10 px-3 py-2 shadow-[inset_1px_0_0_var(--border)] transition-colors"
                :class="
                  highlighted === row.item.symbol
                    ? 'bg-accent'
                    : 'bg-card group-hover/row:bg-muted'
                "
              >
                <div
                  class="group/actions flex items-center justify-end gap-1 whitespace-nowrap"
                >
                  <Tooltip>
                    <TooltipTrigger as-child>
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        aria-label="价格提醒"
                        :class="
                          activeAlertSymbols.has(row.item.symbol)
                            ? 'bg-primary/10 text-primary hover:bg-primary/15 hover:text-primary'
                            : ACTION_BUTTON_CLASS
                        "
                        @click="emit('edit-alerts', row.item)"
                      >
                        <BellRing
                          v-if="activeAlertSymbols.has(row.item.symbol)"
                        />
                        <Bell v-else />
                      </Button>
                    </TooltipTrigger>
                    <TooltipContent>价格提醒</TooltipContent>
                  </Tooltip>
                  <Tooltip>
                    <TooltipTrigger as-child>
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        aria-label="编辑持仓"
                        :class="ACTION_BUTTON_CLASS"
                        @click="emit('edit-position', row.item)"
                      >
                        <Pencil />
                      </Button>
                    </TooltipTrigger>
                    <TooltipContent>编辑持仓</TooltipContent>
                  </Tooltip>
                  <Tooltip>
                    <TooltipTrigger as-child>
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        :aria-label="deleteLabel"
                        :class="[
                          ACTION_BUTTON_CLASS,
                          'hover:bg-destructive/10 hover:text-destructive'
                        ]"
                        @click="emit('remove', row.item.symbol)"
                      >
                        <Trash2 />
                      </Button>
                    </TooltipTrigger>
                    <TooltipContent>删除</TooltipContent>
                  </Tooltip>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>
  </div>
</template>
