<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { AlertCircle, Loader2, MonitorOff, WifiOff, X } from 'lucide-vue-next'
import type {
  DeskMateMonitor,
  DeskMateQuality,
  DeskMateSource
} from '@shared/deskmate'
import { DESKMATE_QUALITY_OPTIONS, formatBitrate } from '@shared/deskmate'
import DeskMateDeviceList from '@/components/DeskMateDeviceList.vue'
import DeskMatePairingCard from '@/components/DeskMatePairingCard.vue'
import DeskMateRegionDialog from '@/components/DeskMateRegionDialog.vue'
import DeskMateSourcePicker from '@/components/DeskMateSourcePicker.vue'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { useDeskMate } from '@/composables/useDeskMate'

/** 状态灯色调 */
type StatusTone = 'muted' | 'success' | 'warning' | 'destructive'

const STATUS_TONE_CLASS: Record<
  StatusTone,
  { dot: string; text: string }
> = {
  muted: { dot: 'bg-muted-foreground', text: 'text-muted-foreground' },
  success: { dot: 'bg-success', text: 'text-success' },
  warning: { dot: 'bg-warning', text: 'text-warning' },
  destructive: { dot: 'bg-destructive', text: 'text-destructive' }
}

const {
  state,
  sources,
  loading,
  error,
  busy,
  refreshState,
  openServer,
  startCasting,
  stopCasting,
  closeServer,
  changeQuality,
  loadSources,
  openPermissionSettings
} = useDeskMate()

/** 当前选中的画面源，与画面源组件双向绑定 */
const selectedSource = ref<DeskMateSource | null>(null)

/** 可关闭提示的本地关闭状态，不持久化 */
const permissionDismissed = ref(false)
const errorDismissed = ref(false)
const networkDismissed = ref(false)

/** 区域框选弹窗 */
const regionDialogOpen = ref(false)
const regionMonitor = ref<DeskMateMonitor | null>(null)

onMounted(() => {
  if (!sources.value) void loadSources()
})

/** 权限状态变化时重新展开提示；授予权限后重新枚举窗口，避免列表停留在空态 */
watch(
  () => state.value?.screenPermission,
  (permission, previous) => {
    permissionDismissed.value = false
    if (permission === 'granted' && previous === 'denied') {
      void loadSources()
    }
  }
)

watch(
  () => state.value?.addresses.length,
  () => {
    networkDismissed.value = false
  }
)

const status = computed<{
  text: string
  tone: StatusTone
  showViewers: boolean
}>(() => {
  const current = state.value
  if (!current) {
    return { text: '未开启服务', tone: 'muted', showViewers: false }
  }
  if (current.server === 'error' || current.error) {
    return { text: '服务异常', tone: 'destructive', showViewers: false }
  }
  switch (current.server) {
    case 'starting':
      return { text: '正在开启…', tone: 'warning', showViewers: false }
    case 'listening':
      if (!current.casting) {
        return { text: '等待设备连接', tone: 'success', showViewers: false }
      }
      if (current.paused) {
        return {
          text: '已暂停采集（无设备观看）',
          tone: 'warning',
          showViewers: false
        }
      }
      return { text: '正在投射', tone: 'success', showViewers: true }
    default:
      return { text: '未开启服务', tone: 'muted', showViewers: false }
  }
})

const toneClass = computed(() => STATUS_TONE_CLASS[status.value.tone])

/** 实时指标：缺失或为零的字段跳过 */
const metricsText = computed(() => {
  const current = state.value
  const metrics = current?.metrics
  if (!current?.casting || !metrics) return ''
  const parts: string[] = []
  if (metrics.fps > 0) parts.push(`${Math.round(metrics.fps)} fps`)
  if (metrics.bitrate > 0) parts.push(formatBitrate(metrics.bitrate))
  if (metrics.encodeMs > 0) parts.push(`编码 ${Math.round(metrics.encodeMs)} ms`)
  if (metrics.latencyMs !== null && metrics.latencyMs > 0) {
    parts.push(`延迟 ${Math.round(metrics.latencyMs)} ms`)
  }
  return parts.join(' · ')
})

/** 错误条文案：后端状态优先，其次是本轮操作失败原因 */
const errorMessage = computed(() => state.value?.error || error.value)

watch(errorMessage, () => {
  errorDismissed.value = false
})

const showPermissionNotice = computed(
  () => state.value?.screenPermission === 'denied' && !permissionDismissed.value
)

const showErrorNotice = computed(
  () => errorMessage.value !== '' && !errorDismissed.value
)

const showNetworkNotice = computed(
  () =>
    state.value?.server === 'listening' &&
    state.value.addresses.length === 0 &&
    !networkDismissed.value
)

const anyBusy = computed(() => busy.value !== null)

const currentQualityLabel = computed(
  () =>
    DESKMATE_QUALITY_OPTIONS.find(
      (option) => option.value === state.value?.quality
    )?.label ?? '自动'
)

function handleOpenServer(): void {
  void openServer()
}

function handleStart(): void {
  const source = selectedSource.value
  if (!source) return
  void startCasting(source)
}

function handleStop(): void {
  void stopCasting()
}

function handleCloseServer(): void {
  void closeServer()
}

function handleQuality(value: DeskMateQuality): void {
  if (!state.value || state.value.quality === value || anyBusy.value) return
  void changeQuality(value)
}

function handleOpenPermission(): void {
  void openPermissionSettings('screen')
}

function dismissPermission(): void {
  permissionDismissed.value = true
}

function dismissError(): void {
  errorDismissed.value = true
  error.value = ''
}

function dismissNetwork(): void {
  networkDismissed.value = true
}

function handleRequestRegion(monitor: DeskMateMonitor): void {
  regionMonitor.value = monitor
  regionDialogOpen.value = true
}

function handleRegionSelect(source: DeskMateSource): void {
  selectedSource.value = source
}

function handleReload(): void {
  void refreshState()
}
</script>

<template>
  <div class="flex h-full flex-col">
    <div class="min-h-0 flex-1 overflow-y-auto px-6 pt-4 pb-6">
      <!-- 平台不支持：整页替换为说明卡片 -->
      <div
        v-if="state && !state.supported"
        class="bg-warning/10 border-warning/25 text-warning empty-state animate-fade-in rounded-lg border px-6 py-16"
      >
        <span class="empty-state-icon">
          <MonitorOff class="size-6" aria-hidden="true" />
        </span>
        <p class="text-caption">
          当前平台暂不支持屏幕采集（支持 macOS 与 Windows）
        </p>
      </div>

      <template v-else>
        <!-- 首行状态与主操作 -->
        <div class="flex flex-wrap items-center justify-between gap-3">
          <div class="flex min-w-0 flex-wrap items-center gap-2">
            <span
              class="flex min-w-0 items-center gap-2"
              role="status"
              aria-live="polite"
            >
              <span
                class="size-2 shrink-0 rounded-full"
                :class="toneClass.dot"
                aria-hidden="true"
              />
              <span class="text-caption truncate" :class="toneClass.text">
                {{ status.text }}
              </span>
              <Badge
                v-if="status.showViewers && state"
                variant="secondary"
                class="text-micro num shrink-0"
              >
                {{ state.viewers.length }} / {{ state.maxViewers }} 台设备
              </Badge>
            </span>
            <span
              v-if="metricsText"
              class="num text-caption text-muted-foreground min-w-0 truncate"
            >
              {{ metricsText }}
            </span>
          </div>

          <div class="flex flex-wrap items-center gap-2">
            <Button
              v-if="!state || state.server === 'stopped' || state.server === 'error'"
              :disabled="anyBusy"
              :aria-busy="busy === 'prepare'"
              @click="handleOpenServer"
            >
              <Loader2
                v-if="busy === 'prepare'"
                class="animate-spin motion-reduce:animate-none"
                aria-hidden="true"
              />
              开启局域网服务
            </Button>

            <template v-if="state?.server === 'listening'">
              <Button
                v-if="!state.casting"
                :disabled="anyBusy || selectedSource === null"
                :aria-busy="busy === 'start'"
                @click="handleStart"
              >
                <Loader2
                  v-if="busy === 'start'"
                  class="animate-spin motion-reduce:animate-none"
                  aria-hidden="true"
                />
                开始投射
              </Button>
              <Button
                v-else
                variant="outline"
                :disabled="anyBusy"
                :aria-busy="busy === 'stop'"
                @click="handleStop"
              >
                停止投射
              </Button>
              <Button
                variant="ghost"
                :disabled="anyBusy"
                :aria-busy="busy === 'closeServer'"
                @click="handleCloseServer"
              >
                关闭服务
              </Button>
            </template>
          </div>
        </div>

        <!-- 权限与错误提示 -->
        <div class="mt-4 flex flex-col gap-2">
          <div
            v-if="showPermissionNotice"
            class="bg-warning/10 border-warning/25 text-warning text-caption animate-fade-in flex flex-wrap items-center justify-between gap-2 rounded-md border px-3 py-2"
            role="status"
          >
            <span class="flex min-w-0 items-center gap-2">
              <AlertCircle class="size-3.5 shrink-0" aria-hidden="true" />
              <span class="min-w-0 break-words">
                macOS 需要「屏幕录制」权限才能采集画面
              </span>
            </span>
            <span class="flex shrink-0 items-center gap-1">
              <Button
                variant="outline"
                size="sm"
                :disabled="anyBusy"
                @click="handleOpenPermission"
              >
                打开系统设置
              </Button>
              <Button
                variant="ghost"
                size="icon-xs"
                aria-label="关闭权限提示"
                @click="dismissPermission"
              >
                <X aria-hidden="true" />
              </Button>
            </span>
          </div>

          <div
            v-if="showErrorNotice"
            class="bg-destructive/10 border-destructive/25 text-destructive text-caption animate-fade-in flex items-center justify-between gap-2 rounded-md border px-3 py-2"
            role="alert"
          >
            <span class="flex min-w-0 items-center gap-2">
              <AlertCircle class="size-3.5 shrink-0" aria-hidden="true" />
              <span class="min-w-0 break-words">{{ errorMessage }}</span>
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
            v-if="showNetworkNotice"
            class="bg-warning/10 border-warning/25 text-warning text-caption animate-fade-in flex items-center justify-between gap-2 rounded-md border px-3 py-2"
            role="status"
          >
            <span class="flex min-w-0 items-center gap-2">
              <WifiOff class="size-3.5 shrink-0" aria-hidden="true" />
              <span class="min-w-0 break-words">
                未检测到局域网，请先连接 Wi-Fi 或网线
              </span>
            </span>
            <Button
              variant="ghost"
              size="icon-xs"
              class="shrink-0"
              aria-label="关闭局域网提示"
              @click="dismissNetwork"
            >
              <X aria-hidden="true" />
            </Button>
          </div>
        </div>

        <div
          v-if="!state"
          class="mt-4 flex flex-col gap-2"
          role="status"
          aria-busy="true"
        >
          <p class="text-caption text-muted-foreground">
            {{ loading ? '正在加载…' : '暂时无法读取状态' }}
          </p>
          <div
            v-for="index in 2"
            :key="index"
            class="bg-muted h-16 animate-pulse rounded-lg motion-reduce:animate-none"
            aria-hidden="true"
          />
          <Button
            v-if="!loading"
            variant="outline"
            size="sm"
            class="w-fit"
            @click="handleReload"
          >
            重新加载
          </Button>
        </div>

        <!-- 主体栅格：窄窗自动单列 -->
        <div
          v-else
          class="mt-4 grid gap-4 xl:grid-cols-[minmax(0,1fr)_minmax(340px,400px)]"
        >
          <div class="flex min-w-0 flex-col gap-4">
            <DeskMateSourcePicker
              v-model:selected="selectedSource"
              @request-region="handleRequestRegion"
            />

            <section
              class="bg-card shadow-soft flex flex-col gap-3 rounded-lg border border-border p-4"
              aria-labelledby="deskmate-quality-heading"
            >
              <div class="flex items-baseline justify-between gap-2">
                <h2 id="deskmate-quality-heading" class="text-heading">画质</h2>
                <span class="text-caption text-muted-foreground num">
                  {{ currentQualityLabel }}
                </span>
              </div>
              <div class="grid grid-cols-2 gap-2 sm:grid-cols-4">
                <button
                  v-for="option in DESKMATE_QUALITY_OPTIONS"
                  :key="option.value"
                  type="button"
                  class="focus-visible:ring-ring flex min-w-0 flex-col gap-0.5 rounded-md border px-2.5 py-2 text-left transition-colors outline-none focus-visible:ring-2 disabled:opacity-50"
                  :class="
                    state.quality === option.value
                      ? 'bg-primary/10 text-primary border-primary'
                      : 'bg-card border-border text-foreground hover:bg-accent'
                  "
                  :aria-pressed="state.quality === option.value"
                  :disabled="anyBusy"
                  @click="handleQuality(option.value)"
                >
                  <span class="text-caption font-medium">{{ option.label }}</span>
                  <span
                    class="text-micro"
                    :class="
                      state.quality === option.value
                        ? 'text-primary'
                        : 'text-muted-foreground'
                    "
                  >
                    {{ option.description }}
                  </span>
                </button>
              </div>
              <p class="text-caption text-muted-foreground">
                自动会根据网络与解码情况在 1080p/720p/540p 之间调整。
              </p>
            </section>

            <section
              class="bg-card shadow-soft flex flex-col gap-3 rounded-lg border border-border p-4"
              aria-labelledby="deskmate-guide-heading"
            >
              <h2 id="deskmate-guide-heading" class="text-heading">
                连接指引
              </h2>
              <ol class="text-caption flex flex-col gap-1.5">
                <li>① 平板与电脑连接同一 Wi-Fi</li>
                <li>② 扫码或输入地址与配对码</li>
                <li>③ 在平板全屏观看</li>
              </ol>
              <details class="min-w-0">
                <summary
                  class="text-caption text-muted-foreground cursor-pointer"
                >
                  常见问题
                </summary>
                <div
                  class="text-caption text-muted-foreground mt-2 flex flex-col gap-1.5"
                >
                  <p class="break-words">
                    <span class="text-foreground">平板打不开地址</span>：确认设备在同一网段，Windows 防火墙允许专用网络，macOS 15 及以上允许「本地网络」。
                  </p>
                  <p class="break-words">
                    <span class="text-foreground">画面卡顿</span>：切换到「流畅 / 均衡」画质，使用 5GHz Wi-Fi，并关闭平板省电模式。
                  </p>
                  <p class="break-words">
                    <span class="text-foreground">没有画面</span>：检查屏幕录制权限，以及所选窗口是否已经关闭。
                  </p>
                  <p class="break-words">
                    平板显示的是所选画面源的实时镜像，不是系统级扩展显示器。
                  </p>
                </div>
              </details>
            </section>
          </div>

          <div class="flex min-w-0 flex-col gap-4">
            <DeskMatePairingCard />
            <DeskMateDeviceList />
          </div>
        </div>
      </template>
    </div>

    <DeskMateRegionDialog
      v-model:open="regionDialogOpen"
      :monitor="regionMonitor"
      @select="handleRegionSelect"
    />
  </div>
</template>
