<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { Cpu, HardDrive, MemoryStick, MonitorCog, Network } from 'lucide-vue-next'
import {
  TASK_SPARKLINE_POINTS,
  formatBytes,
  formatRate
} from '@shared/tasks'
import type {
  DiskMetric,
  GpuMetric,
  NetworkMetric,
  TaskSnapshot
} from '@shared/tasks'
import { Badge } from '@/components/ui/badge'
import { Card, CardContent } from '@/components/ui/card'
import { Progress } from '@/components/ui/progress'
import TaskSparkline from '@/components/TaskSparkline.vue'

const props = defineProps<{
  snapshot: TaskSnapshot
}>()

/** 平台不可得字段的统一降级文案 */
const UNAVAILABLE = '当前平台不提供'

const metrics = computed(() => props.snapshot.metrics)
const cpu = computed(() => metrics.value?.cpu ?? null)
const memory = computed(() => metrics.value?.memory ?? null)
const swap = computed(() => metrics.value?.swap ?? null)

/** CPU 历史与各设备速率历史：保留最近 TASK_SPARKLINE_POINTS 个采样点 */
const cpuHistory = ref<number[]>([])
const diskReadHistory = reactive<Record<string, number[]>>({})
const diskWriteHistory = reactive<Record<string, number[]>>({})
const networkRxHistory = reactive<Record<string, number[]>>({})
const networkTxHistory = reactive<Record<string, number[]>>({})

function pushHistory(
  map: Record<string, number[]>,
  key: string,
  value: number
): void {
  map[key] = [...(map[key] ?? []), value].slice(-TASK_SPARKLINE_POINTS)
}

/** 移除已消失设备的历史，避免长时间运行后无限增长 */
function pruneHistory(map: Record<string, number[]>, keys: Set<string>): void {
  for (const key of Object.keys(map)) {
    if (!keys.has(key)) {
      delete map[key]
    }
  }
}

const cpuFrequencyLabel = computed(() => {
  const value = cpu.value?.frequencyMhz
  if (value === null || value === undefined) {
    return UNAVAILABLE
  }
  return value >= 1000
    ? `${(value / 1000).toFixed(2)} GHz`
    : `${Math.round(value)} MHz`
})

const loadAverageLabel = computed(() => {
  const value = cpu.value?.loadAverage
  return value ? value.map((item) => item.toFixed(2)).join(' / ') : UNAVAILABLE
})

const memoryUsage = computed(() => memory.value?.usagePercent ?? 0)
const swapUsage = computed(() => {
  const total = swap.value?.totalBytes ?? 0
  if (total <= 0) {
    return 0
  }
  return Math.min(100, ((swap.value?.usedBytes ?? 0) / total) * 100)
})

/** 磁盘使用率：总量为 0 时按 0 处理 */
function diskUsagePercent(disk: DiskMetric): number {
  if (disk.totalBytes <= 0) {
    return 0
  }
  const used = Math.max(0, disk.totalBytes - disk.availableBytes)
  return Math.min(100, (used / disk.totalBytes) * 100)
}

interface DiskCard {
  key: string
  disk: DiskMetric
  usagePercent: number
  readValues: number[]
  writeValues: number[]
}

interface NetworkCard {
  key: string
  network: NetworkMetric
  rxValues: number[]
  txValues: number[]
}

interface GpuCard {
  key: string
  gpu: GpuMetric
}

const diskCards = computed<DiskCard[]>(() =>
  (metrics.value?.disks ?? []).map((disk, index) => {
    const key = `${disk.mountPoint || disk.name}#${index}`
    return {
      key,
      disk,
      usagePercent: diskUsagePercent(disk),
      readValues: diskReadHistory[key] ?? [],
      writeValues: diskWriteHistory[key] ?? []
    }
  })
)

const networkCards = computed<NetworkCard[]>(() =>
  (metrics.value?.networks ?? []).map((network, index) => {
    const key = `${network.interface}#${index}`
    return {
      key,
      network,
      rxValues: networkRxHistory[key] ?? [],
      txValues: networkTxHistory[key] ?? []
    }
  })
)

const gpuCards = computed<GpuCard[]>(() =>
  (metrics.value?.gpus ?? []).map((gpu, index) => ({
    key: `${gpu.name ?? gpu.vendor ?? 'gpu'}#${index}`,
    gpu
  }))
)

/** 快照整体替换时追加一个采样点，并清理消失设备的旧历史 */
watch(
  () => props.snapshot,
  (snapshot) => {
    const current = snapshot.metrics
    if (!current) {
      return
    }
    cpuHistory.value = [...cpuHistory.value, current.cpu.usagePercent].slice(
      -TASK_SPARKLINE_POINTS
    )

    const diskKeys = new Set<string>()
    current.disks.forEach((disk, index) => {
      const key = `${disk.mountPoint || disk.name}#${index}`
      diskKeys.add(key)
      pushHistory(diskReadHistory, key, disk.readBytesPerSec)
      pushHistory(diskWriteHistory, key, disk.writeBytesPerSec)
    })
    pruneHistory(diskReadHistory, diskKeys)
    pruneHistory(diskWriteHistory, diskKeys)

    const networkKeys = new Set<string>()
    current.networks.forEach((network, index) => {
      const key = `${network.interface}#${index}`
      networkKeys.add(key)
      pushHistory(networkRxHistory, key, network.receivedBytesPerSec)
      pushHistory(networkTxHistory, key, network.transmittedBytesPerSec)
    })
    pruneHistory(networkRxHistory, networkKeys)
    pruneHistory(networkTxHistory, networkKeys)
  },
  { immediate: true }
)
</script>

<template>
  <div class="flex h-full flex-col gap-4 overflow-y-auto px-6 pb-6">
    <div
      v-if="!metrics"
      class="bg-card shadow-soft empty-state text-muted-foreground rounded-2xl border border-border/70 px-6 py-16"
    >
      <span class="empty-state-icon">
        <Cpu class="size-6" aria-hidden="true" />
      </span>
      <p class="text-sm">正在等待性能数据</p>
      <p class="text-xs">数据就绪后会自动刷新，无需手动操作</p>
    </div>

    <template v-else>
      <section class="grid gap-3 xl:grid-cols-[minmax(0,1.5fr)_minmax(0,1fr)]">
        <Card class="shadow-soft min-w-0">
          <CardContent class="flex flex-col gap-4 px-5 py-4">
            <div class="flex items-start justify-between gap-3">
              <span class="flex items-center gap-1.5 text-sm font-medium">
                <Cpu class="text-muted-foreground size-4" aria-hidden="true" />
                CPU
              </span>
              <span
                class="font-mono text-3xl leading-none font-semibold tabular-nums"
              >
                {{ (cpu?.usagePercent ?? 0).toFixed(0) }}%
              </span>
            </div>

            <TaskSparkline
              :values="cpuHistory"
              label="CPU 使用率趋势"
              :height="36"
              class="text-primary"
            />

            <div class="grid grid-cols-2 gap-3 text-xs sm:grid-cols-3">
              <div class="flex flex-col gap-0.5">
                <span class="text-muted-foreground">当前频率</span>
                <span class="font-mono tabular-nums">{{ cpuFrequencyLabel }}</span>
              </div>
              <div class="flex flex-col gap-0.5">
                <span class="text-muted-foreground">负载均值</span>
                <span class="font-mono tabular-nums">{{ loadAverageLabel }}</span>
              </div>
              <div class="flex flex-col gap-0.5">
                <span class="text-muted-foreground">逻辑核心</span>
                <span class="font-mono tabular-nums">
                  {{ cpu?.perCore.length ?? 0 }}
                </span>
              </div>
            </div>

            <div
              v-if="(cpu?.perCore.length ?? 0) > 0"
              class="grid grid-cols-2 gap-x-4 gap-y-2 sm:grid-cols-3 lg:grid-cols-4"
            >
              <div
                v-for="core in cpu?.perCore ?? []"
                :key="core.index"
                class="flex flex-col gap-1"
              >
                <div
                  class="text-muted-foreground flex items-center justify-between font-mono text-[11px] tabular-nums"
                >
                  <span>核心 {{ core.index + 1 }}</span>
                  <span>{{ core.usagePercent.toFixed(0) }}%</span>
                </div>
                <Progress :model-value="core.usagePercent" class="h-1.5" />
              </div>
            </div>
            <p v-else class="text-muted-foreground text-xs">
              当前平台不提供每核心数据
            </p>
          </CardContent>
        </Card>

        <div class="flex min-w-0 flex-col gap-3">
          <Card class="shadow-soft min-w-0">
            <CardContent class="flex flex-col gap-3 px-5 py-4">
              <div class="flex items-center justify-between gap-2">
                <span class="flex items-center gap-1.5 text-sm font-medium">
                  <MemoryStick
                    class="text-muted-foreground size-4"
                    aria-hidden="true"
                  />
                  内存
                </span>
                <span class="font-mono text-xs tabular-nums">
                  {{ memoryUsage.toFixed(0) }}%
                </span>
              </div>
              <Progress :model-value="memoryUsage" class="h-1.5" />
              <div
                class="text-muted-foreground flex items-center justify-between font-mono text-xs tabular-nums"
              >
                <span>
                  已用 {{ formatBytes(memory?.usedBytes ?? 0) }}
                </span>
                <span>共 {{ formatBytes(memory?.totalBytes ?? 0) }}</span>
              </div>
              <p class="text-muted-foreground text-xs">
                可用 {{ formatBytes(memory?.availableBytes ?? 0) }}
              </p>
            </CardContent>
          </Card>

          <Card class="shadow-soft min-w-0">
            <CardContent class="flex flex-col gap-3 px-5 py-4">
              <div class="flex items-center justify-between gap-2">
                <span class="text-sm font-medium">交换分区</span>
                <span class="font-mono text-xs tabular-nums">
                  {{ swapUsage.toFixed(0) }}%
                </span>
              </div>
              <template v-if="(swap?.totalBytes ?? 0) > 0">
                <Progress :model-value="swapUsage" class="h-1.5" />
                <div
                  class="text-muted-foreground flex items-center justify-between font-mono text-xs tabular-nums"
                >
                  <span>已用 {{ formatBytes(swap?.usedBytes ?? 0) }}</span>
                  <span>共 {{ formatBytes(swap?.totalBytes ?? 0) }}</span>
                </div>
              </template>
              <p v-else class="text-muted-foreground text-xs">
                当前平台未启用交换分区
              </p>
            </CardContent>
          </Card>
        </div>
      </section>

      <section class="flex flex-col gap-3">
        <div class="flex items-baseline justify-between gap-2">
          <h2 class="flex items-center gap-1.5 text-sm font-medium">
            <HardDrive class="text-muted-foreground size-4" aria-hidden="true" />
            磁盘
          </h2>
          <span class="text-muted-foreground font-mono text-xs tabular-nums">
            {{ diskCards.length }} 个
          </span>
        </div>

        <div
          v-if="diskCards.length > 0"
          class="grid gap-3 md:grid-cols-2 xl:grid-cols-3"
        >
          <Card
            v-for="card in diskCards"
            :key="card.key"
            class="shadow-soft min-w-0"
          >
            <CardContent class="flex flex-col gap-3 px-5 py-4">
              <div class="flex items-center justify-between gap-2">
                <span class="min-w-0 truncate text-sm font-medium">
                  {{ card.disk.name || card.disk.mountPoint || '磁盘' }}
                </span>
                <Badge variant="outline" class="font-mono">
                  {{ card.disk.fileSystem || '未知文件系统' }}
                </Badge>
              </div>
              <p class="text-muted-foreground truncate font-mono text-xs">
                {{ card.disk.mountPoint || '—' }}
              </p>
              <Progress :model-value="card.usagePercent" class="h-1.5" />
              <div
                class="text-muted-foreground flex items-center justify-between font-mono text-xs tabular-nums"
              >
                <span>{{ card.usagePercent.toFixed(0) }}%</span>
                <span>
                  可用 {{ formatBytes(card.disk.availableBytes) }} /
                  {{ formatBytes(card.disk.totalBytes) }}
                </span>
              </div>

              <div class="grid grid-cols-2 gap-3">
                <div class="flex flex-col gap-1">
                  <span class="text-muted-foreground text-xs">读取</span>
                  <span class="font-mono text-xs tabular-nums">
                    {{ formatRate(card.disk.readBytesPerSec) }}
                  </span>
                  <TaskSparkline
                    :values="card.readValues"
                    label="磁盘读取速率趋势"
                    :height="24"
                    class="text-sky-600 dark:text-sky-400"
                  />
                </div>
                <div class="flex flex-col gap-1">
                  <span class="text-muted-foreground text-xs">写入</span>
                  <span class="font-mono text-xs tabular-nums">
                    {{ formatRate(card.disk.writeBytesPerSec) }}
                  </span>
                  <TaskSparkline
                    :values="card.writeValues"
                    label="磁盘写入速率趋势"
                    :height="24"
                    class="text-amber-600 dark:text-amber-400"
                  />
                </div>
              </div>
            </CardContent>
          </Card>
        </div>
        <div
          v-else
          class="bg-card shadow-soft empty-state text-muted-foreground rounded-2xl border border-border/70 px-6 py-10"
        >
          <p class="text-sm">未检测到磁盘信息</p>
        </div>
      </section>

      <section class="flex flex-col gap-3">
        <div class="flex items-baseline justify-between gap-2">
          <h2 class="flex items-center gap-1.5 text-sm font-medium">
            <Network class="text-muted-foreground size-4" aria-hidden="true" />
            网络
          </h2>
          <span class="text-muted-foreground font-mono text-xs tabular-nums">
            {{ networkCards.length }} 个网卡
          </span>
        </div>

        <div
          v-if="networkCards.length > 0"
          class="grid gap-3 md:grid-cols-2 xl:grid-cols-3"
        >
          <Card
            v-for="card in networkCards"
            :key="card.key"
            class="shadow-soft min-w-0"
          >
            <CardContent class="flex flex-col gap-3 px-5 py-4">
              <div class="flex items-center justify-between gap-2">
                <span class="min-w-0 truncate font-mono text-sm font-medium">
                  {{ card.network.interface || '未知网卡' }}
                </span>
              </div>

              <div class="grid grid-cols-2 gap-3">
                <div class="flex flex-col gap-1">
                  <span class="text-muted-foreground text-xs">接收</span>
                  <span class="font-mono text-xs tabular-nums">
                    {{ formatRate(card.network.receivedBytesPerSec) }}
                  </span>
                  <TaskSparkline
                    :values="card.rxValues"
                    label="网络接收速率趋势"
                    :height="24"
                    class="text-emerald-600 dark:text-emerald-400"
                  />
                </div>
                <div class="flex flex-col gap-1">
                  <span class="text-muted-foreground text-xs">发送</span>
                  <span class="font-mono text-xs tabular-nums">
                    {{ formatRate(card.network.transmittedBytesPerSec) }}
                  </span>
                  <TaskSparkline
                    :values="card.txValues"
                    label="网络发送速率趋势"
                    :height="24"
                    class="text-sky-600 dark:text-sky-400"
                  />
                </div>
              </div>

              <div
                class="text-muted-foreground flex flex-col gap-0.5 font-mono text-[11px] tabular-nums"
              >
                <span>
                  累计接收 {{ formatBytes(card.network.totalReceivedBytes) }}
                </span>
                <span>
                  累计发送 {{ formatBytes(card.network.totalTransmittedBytes) }}
                </span>
              </div>
            </CardContent>
          </Card>
        </div>
        <div
          v-else
          class="bg-card shadow-soft empty-state text-muted-foreground rounded-2xl border border-border/70 px-6 py-10"
        >
          <p class="text-sm">未检测到网络接口</p>
        </div>
      </section>

      <section class="flex flex-col gap-3">
        <div class="flex items-baseline justify-between gap-2">
          <h2 class="flex items-center gap-1.5 text-sm font-medium">
            <MonitorCog
              class="text-muted-foreground size-4"
              aria-hidden="true"
            />
            GPU
          </h2>
          <span class="text-muted-foreground font-mono text-xs tabular-nums">
            {{ gpuCards.length }} 个
          </span>
        </div>

        <div
          v-if="gpuCards.length > 0"
          class="grid gap-3 md:grid-cols-2 xl:grid-cols-3"
        >
          <Card
            v-for="card in gpuCards"
            :key="card.key"
            class="shadow-soft min-w-0"
          >
            <CardContent class="flex flex-col gap-3 px-5 py-4">
              <div class="flex items-center justify-between gap-2">
                <span class="min-w-0 truncate text-sm font-medium">
                  {{ card.gpu.name || card.gpu.vendor || 'GPU' }}
                </span>
                <Badge v-if="card.gpu.vendor" variant="outline">
                  {{ card.gpu.vendor }}
                </Badge>
              </div>

              <template v-if="card.gpu.usagePercent !== null">
                <div
                  class="flex items-center justify-between font-mono text-xs tabular-nums"
                >
                  <span class="text-muted-foreground">使用率</span>
                  <span>{{ card.gpu.usagePercent.toFixed(0) }}%</span>
                </div>
                <Progress :model-value="card.gpu.usagePercent" class="h-1.5" />
              </template>
              <p v-else class="text-muted-foreground text-xs">
                使用率：{{ UNAVAILABLE }}
              </p>

              <p
                v-if="
                  card.gpu.memoryTotalBytes !== null &&
                  card.gpu.memoryUsedBytes !== null
                "
                class="text-muted-foreground font-mono text-xs tabular-nums"
              >
                显存 {{ formatBytes(card.gpu.memoryUsedBytes) }} /
                {{ formatBytes(card.gpu.memoryTotalBytes) }}
              </p>
              <p v-else class="text-muted-foreground text-xs">
                显存：{{ UNAVAILABLE }}
              </p>
            </CardContent>
          </Card>
        </div>
        <div
          v-else
          class="bg-card shadow-soft empty-state text-muted-foreground rounded-2xl border border-border/70 px-6 py-10"
        >
          <MonitorCog class="size-6" aria-hidden="true" />
          <p class="text-sm">{{ UNAVAILABLE }} GPU 数据</p>
        </div>
      </section>
    </template>
  </div>
</template>
