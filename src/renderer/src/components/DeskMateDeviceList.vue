<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { Trash2, Unplug } from 'lucide-vue-next'
import type { DeskMatePairedDevice, DeskMateViewer } from '@shared/deskmate'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Separator } from '@/components/ui/separator'
import { confirm } from '@/composables/useConfirm'
import { useDeskMate } from '@/composables/useDeskMate'

/** 相对时间的刷新间隔（毫秒） */
const CLOCK_INTERVAL = 30_000
const MINUTE = 60_000
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR

const { state, busy, disconnectViewer, removePairedDevice } = useDeskMate()

/** 相对时间基准，定时推进以免文案长期不变 */
const now = ref(Date.now())
let clockTimer: number | undefined

onMounted(() => {
  clockTimer = window.setInterval(() => {
    now.value = Date.now()
  }, CLOCK_INTERVAL)
})

onUnmounted(() => {
  if (clockTimer !== undefined) window.clearInterval(clockTimer)
})

const viewers = computed<DeskMateViewer[]>(() => state.value?.viewers ?? [])
const pairedDevices = computed<DeskMatePairedDevice[]>(
  () => state.value?.pairedDevices ?? []
)
const maxViewers = computed(() => state.value?.maxViewers ?? 0)
const serverActive = computed(
  () =>
    state.value?.server === 'listening' || state.value?.server === 'starting'
)

/** 最近连接时间：相对当前时间，空值显示未连接 */
function relativeTime(timestamp: number): string {
  const elapsed = Math.max(0, now.value - timestamp)
  if (elapsed < MINUTE) return '刚刚'
  if (elapsed < HOUR) return `${Math.floor(elapsed / MINUTE)} 分钟前`
  if (elapsed < DAY) return `${Math.floor(elapsed / HOUR)} 小时前`
  return `${Math.floor(elapsed / DAY)} 天前`
}

function lastSeenText(timestamp: number | null): string {
  return timestamp === null ? '尚未连接' : `最近连接 ${relativeTime(timestamp)}`
}

/** 断开观看端：确认后断开，该设备需重新连接 */
async function handleDisconnect(viewer: DeskMateViewer): Promise<void> {
  const ok = await confirm({
    title: '断开观看端',
    description: `断开「${viewer.name}」后，该设备需要重新连接。`,
    confirmText: '断开'
  })
  if (!ok) return
  await disconnectViewer(viewer.id)
}

/** 移除已配对设备：确认后移除，需重新扫码或输码 */
async function handleRemove(device: DeskMatePairedDevice): Promise<void> {
  const ok = await confirm({
    title: '移除已配对设备',
    description: '移除后该设备需要重新扫码或输入配对码。',
    confirmText: '移除'
  })
  if (!ok) return
  await removePairedDevice(device.id)
}
</script>

<template>
  <section
    v-if="state"
    class="bg-card shadow-soft flex flex-col gap-3 rounded-lg border border-border p-4"
    aria-labelledby="deskmate-devices-heading"
  >
    <h2 id="deskmate-devices-heading" class="text-heading">设备</h2>

    <div class="flex flex-col gap-2">
      <div class="flex items-baseline justify-between gap-2">
        <h3 class="text-caption text-muted-foreground">正在观看</h3>
        <span class="num text-caption text-muted-foreground">
          {{ viewers.length }} / {{ maxViewers }}
        </span>
      </div>

      <p
        v-if="viewers.length === 0"
        class="text-caption text-muted-foreground"
      >
        {{
          serverActive
            ? '还没有设备连接，用平板扫描左侧二维码'
            : '开启服务后可在此管理设备'
        }}
      </p>

      <div v-else class="flex flex-col gap-2">
        <div
          v-for="viewer in viewers"
          :key="viewer.id"
          class="border-border flex min-w-0 flex-col gap-1.5 rounded-md border px-3 py-2"
        >
          <div class="flex min-w-0 items-center gap-2">
            <span class="text-sm min-w-0 flex-1 truncate" :title="viewer.name">
              {{ viewer.name }}
            </span>
            <Badge
              :variant="viewer.mode === 'h264' ? 'default' : 'warning'"
              class="text-micro shrink-0"
            >
              {{ viewer.mode === 'h264' ? 'H.264' : 'JPEG' }}
            </Badge>
            <Button
              variant="ghost"
              size="icon-xs"
              class="shrink-0"
              :disabled="busy !== null"
              :aria-label="`断开 ${viewer.name}`"
              @click="handleDisconnect(viewer)"
            >
              <Unplug aria-hidden="true" />
            </Button>
          </div>
          <div
            class="text-caption text-muted-foreground flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5"
          >
            <span class="num min-w-0 truncate">{{ viewer.address }}</span>
            <span v-if="viewer.rttMs !== null" class="num">
              {{ viewer.rttMs }} ms
            </span>
            <span class="num">{{ viewer.fps }} fps</span>
            <span class="min-w-0 truncate">{{ viewer.quality }}</span>
          </div>
        </div>
      </div>
    </div>

    <Separator />

    <div class="flex flex-col gap-2">
      <div class="flex items-baseline justify-between gap-2">
        <h3 class="text-caption text-muted-foreground">已配对设备</h3>
        <span class="num text-caption text-muted-foreground">
          {{ pairedDevices.length }}
        </span>
      </div>

      <p
        v-if="pairedDevices.length === 0"
        class="text-caption text-muted-foreground"
      >
        暂无已配对设备
      </p>

      <div v-else class="flex flex-col gap-2">
        <div
          v-for="device in pairedDevices"
          :key="device.id"
          class="border-border flex min-w-0 flex-col gap-1 rounded-md border px-3 py-2"
        >
          <div class="flex min-w-0 items-center gap-2">
            <span
              class="size-1.5 shrink-0 rounded-full"
              :class="device.online ? 'bg-success' : 'bg-muted-foreground'"
              aria-hidden="true"
            />
            <span
              class="text-sm min-w-0 flex-1 truncate"
              :title="device.name"
            >
              {{ device.name }}
            </span>
            <Button
              variant="destructive"
              size="icon-xs"
              class="shrink-0"
              :disabled="busy !== null"
              :aria-label="`移除 ${device.name}`"
              @click="handleRemove(device)"
            >
              <Trash2 aria-hidden="true" />
            </Button>
          </div>
          <span class="text-caption text-muted-foreground num truncate">
            {{ lastSeenText(device.lastSeenAt) }}
          </span>
        </div>
      </div>
    </div>
  </section>
</template>
